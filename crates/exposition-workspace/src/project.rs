//! The files of a project folder: what the explorer lists, and which of them is
//! the main document.
//!
//! A project is the folder that was chosen and what lies in it. Links that lead
//! out of it are shown and never followed.

use std::cmp::Ordering;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

/// What an entry is to this application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    /// LaTeX, with its styles and classes.
    Tex,
    Lean,
    Pdf,
    /// Plain text that can be edited.
    Text,
    /// Something this application does not open.
    Other,
    /// A link or a junction to somewhere else.
    Link,
}

impl Kind {
    /// By the name of a file.
    pub fn of(path: &Path) -> Self {
        match extension(path).as_str() {
            "tex" | "ltx" | "sty" | "cls" => Self::Tex,
            "lean" => Self::Lean,
            "pdf" => Self::Pdf,
            "md" | "txt" | "bib" => Self::Text,
            _ => Self::Other,
        }
    }

    /// Whether it is edited here as a source beside the main document.
    pub fn is_source(self) -> bool {
        matches!(self, Self::Tex | Self::Text)
    }
}

fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub kind: Kind,
}

impl Entry {
    pub fn is_folder(&self) -> bool {
        self.kind == Kind::Folder
    }
}

/// Files the typesetter or this application leaves behind.
const BYPRODUCTS: &[&str] = &[
    "aux",
    "log",
    "out",
    "toc",
    "lof",
    "lot",
    "fls",
    "fdb_latexmk",
    "synctex",
    "saving",
    "blg",
    "bcf",
    "nav",
    "snm",
    "vrb",
];

/// Whether the explorer leaves a file of this name out.
pub fn is_hidden(name: &str) -> bool {
    let lower = name.to_lowercase();
    name.starts_with('.')
        || lower.ends_with(".synctex.gz")
        || lower.ends_with(".run.xml")
        || lower.rsplit_once('.').is_some_and(|(_, extension)| BYPRODUCTS.contains(&extension))
}

/// The visible contents of `folder`: folders first, then by name, with numbers
/// by their size.
pub fn list(folder: &Path) -> io::Result<Vec<Entry>> {
    let mut listed: Vec<Entry> = fs::read_dir(folder)?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            // This does not follow a link, and a junction counts as one.
            let kind = match entry.file_type().ok()? {
                kind if kind.is_symlink() => Kind::Link,
                kind if kind.is_dir() => Kind::Folder,
                _ => Kind::of(&path),
            };
            let hidden = if kind == Kind::Folder { name.starts_with('.') } else { is_hidden(&name) };
            (!hidden).then_some(Entry { name, path, kind })
        })
        .collect();
    listed.sort_by(|a, b| b.is_folder().cmp(&a.is_folder()).then_with(|| by_name(&a.name, &b.name)));
    Ok(listed)
}

/// `Chapter 2` comes before `chapter 10`.
fn by_name(a: &str, b: &str) -> Ordering {
    let (low_a, low_b) = (a.to_lowercase(), b.to_lowercase());
    let (mut rest_a, mut rest_b) = (low_a.as_str(), low_b.as_str());
    let digits = |text: &str| text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    loop {
        let (Some(first_a), Some(first_b)) = (rest_a.chars().next(), rest_b.chars().next()) else {
            return rest_a.len().cmp(&rest_b.len()).then_with(|| a.cmp(b));
        };
        let (length_a, length_b) = (digits(rest_a), digits(rest_b));
        if length_a > 0 && length_b > 0 {
            let (number_a, number_b) = (&rest_a[..length_a], &rest_b[..length_b]);
            let (plain_a, plain_b) = (number_a.trim_start_matches('0'), number_b.trim_start_matches('0'));
            let order = plain_a.len().cmp(&plain_b.len()).then_with(|| plain_a.cmp(plain_b));
            if order != Ordering::Equal {
                return order;
            }
            (rest_a, rest_b) = (&rest_a[length_a..], &rest_b[length_b..]);
        } else if first_a == first_b {
            (rest_a, rest_b) = (&rest_a[first_a.len_utf8()..], &rest_b[first_b.len_utf8()..]);
        } else {
            return first_a.cmp(&first_b);
        }
    }
}

/// Everything below `root` that the explorer would show, folder by folder, or
/// the first `limit` of it. `give_up` is asked before each folder.
pub fn walk(root: &Path, limit: usize, mut give_up: impl FnMut() -> bool) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut waiting = std::collections::VecDeque::from([root.to_path_buf()]);
    while let Some(folder) = waiting.pop_front() {
        if give_up() || found.len() >= limit {
            break;
        }
        let entries = list(&folder).unwrap_or_default();
        waiting.extend(entries.iter().filter(|entry| entry.is_folder()).map(|entry| entry.path.clone()));
        found.extend(entries);
    }
    found.truncate(limit);
    found
}

/// Whether a file starts a document of its own. A part of a manuscript that can
/// also be compiled alone with `subfiles` does not count.
pub fn is_document(path: &Path) -> bool {
    /// The class comes near the start of a file.
    const ENOUGH: u64 = 64 * 1024;
    let mut start = Vec::new();
    let read = fs::File::open(path).and_then(|file| file.take(ENOUGH).read_to_end(&mut start));
    read.is_ok()
        && String::from_utf8_lossy(&start).lines().any(|line| {
            let code = line.split('%').next().unwrap_or_default();
            code.contains("\\documentclass") && !code.contains("{subfiles}")
        })
}

/// What a folder offers as its main document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Main {
    /// `main.tex`, or the only file at the top that starts a document.
    One(PathBuf),
    Several(Vec<PathBuf>),
    None,
}

/// Look only at the top of the folder. Nothing is compiled to find out.
pub fn main_document(folder: &Path) -> Main {
    let entries = list(folder).unwrap_or_default();
    let tex = entries.into_iter().filter(|entry| entry.kind == Kind::Tex && extension(&entry.path) == "tex");
    let tex: Vec<Entry> = tex.collect();
    if let Some(main) = tex.iter().find(|entry| entry.name.eq_ignore_ascii_case("main.tex")) {
        return Main::One(main.path.clone());
    }
    let mut documents: Vec<PathBuf> =
        tex.into_iter().map(|entry| entry.path).filter(|path| is_document(path)).collect();
    match documents.len() {
        0 => Main::None,
        1 => Main::One(documents.remove(0)),
        _ => Main::Several(documents),
    }
}

/// A path as it is shown below its project, such as `chapters/proof.tex`.
pub fn relative(root: &Path, path: &Path) -> String {
    let is_same = |one: Component, other: Component| {
        let (one, other) = (one.as_os_str(), other.as_os_str());
        one == other || cfg!(windows) && one.to_string_lossy().to_lowercase() == other.to_string_lossy().to_lowercase()
    };
    let mut parts = path.components();
    let is_below = root.components().all(|folder| parts.next().is_some_and(|part| is_same(folder, part)));
    let below = parts.as_path();
    let below = if !is_below || below.as_os_str().is_empty() { path } else { below };
    below.to_string_lossy().replace('\\', "/")
}

/// Whether `path` is `folder` or lies in it, as far as their names tell.
pub fn is_within(folder: &Path, path: &Path) -> bool {
    let plain = |path: &Path| -> Option<Vec<String>> {
        let path = std::path::absolute(path).ok()?;
        let inside = |part: &Component| !matches!(part, Component::ParentDir);
        path.components().all(|part| inside(&part)).then(|| {
            let name = |part: Component| part.as_os_str().to_string_lossy().into_owned();
            path.components().map(name).map(|n| if cfg!(windows) { n.to_lowercase() } else { n }).collect()
        })
    };
    plain(folder).zip(plain(path)).is_some_and(|(folder, path)| path.starts_with(&folder))
}

/// For files that are open side by side, the least that tells each from others
/// of the same name: the folder it is in, or more of them. A file whose name is
/// the only one has nothing.
pub fn tell_apart(paths: &[PathBuf]) -> Vec<Option<String>> {
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let folders = |path: &Path| -> Vec<String> {
        let parts = path.parent().into_iter().flat_map(Path::components);
        parts
            .filter(|part| matches!(part, Component::Normal(_)))
            .map(|p| p.as_os_str().to_string_lossy().into_owned())
            .collect()
    };
    let end = |parts: &[String], count: usize| parts[parts.len().saturating_sub(count)..].join("/");
    paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let same = |(at, other): &(usize, &PathBuf)| *at != index && name(other) == name(path);
            let others: Vec<_> = paths.iter().enumerate().filter(same).map(|(_, other)| folders(other)).collect();
            if others.is_empty() {
                return None;
            }
            let own = folders(path);
            let count =
                (1..=own.len()).find(|count| others.iter().all(|other| end(other, *count) != end(&own, *count)));
            Some(end(&own, count.unwrap_or(own.len())))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_and_byproducts_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["figures", ".git", ".lake", "out"] {
            fs::create_dir(dir.path().join(folder)).unwrap();
        }
        let files = [
            "notes.md",
            "main.tex",
            "main.aux",
            "main.log",
            ".hidden",
            "main.synctex.gz",
            "data.tar.gz",
            "Chapter 10.tex",
            "chapter 2.tex",
            "chapter 02b.tex",
        ];
        for name in files {
            fs::write(dir.path().join(name), "").unwrap();
        }
        let names: Vec<String> = list(dir.path()).unwrap().into_iter().map(|e| e.name).collect();
        let expected = [
            "figures",
            "out",
            "chapter 2.tex",
            "chapter 02b.tex",
            "Chapter 10.tex",
            "data.tar.gz",
            "main.tex",
            "notes.md",
        ];
        assert_eq!(names, expected);
        assert_eq!(main_document(dir.path()), Main::One(dir.path().join("main.tex")));
    }

    #[test]
    fn the_only_document_at_the_top_is_the_main_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        };
        file("chapters/one.tex", "\\documentclass{article}");
        file("intro.tex", "% \\documentclass{article}\nHello");
        file("part.tex", "\\documentclass[main]{subfiles}");
        assert_eq!(main_document(dir.path()), Main::None);
        let paper = file("paper.tex", "% A paper\n\\documentclass{article}");
        assert_eq!(main_document(dir.path()), Main::One(paper.clone()));
        let supplement = file("supplement.tex", "\\documentclass{article}");
        assert_eq!(main_document(dir.path()), Main::Several(vec![paper, supplement]));
    }

    #[test]
    fn files_of_one_name_are_told_apart_by_the_least_that_does() {
        let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        let said =
            |names: &[&str]| tell_apart(&paths(names)).into_iter().map(Option::unwrap_or_default).collect::<Vec<_>>();
        assert_eq!(said(&["p/open/proof.tex", "p/closed/proof.tex", "p/main.tex"]), ["open", "closed", ""]);
        assert_eq!(said(&["p/a/x/proof.tex", "p/b/x/Proof.tex"]), ["a/x", "b/x"]);
        assert_eq!(said(&["p/proof.tex", "p/a/proof.tex", "p/b/a/proof.tex"]), ["p", "p/a", "b/a"]);
    }

    #[test]
    fn a_walk_stays_in_the_folder_and_ends_at_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["a/b", "c", ".lake/packages"] {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
            fs::write(dir.path().join(folder).join("x.tex"), "").unwrap();
        }
        let all: Vec<_> = walk(dir.path(), 100, || false).iter().map(|e| relative(dir.path(), &e.path)).collect();
        assert_eq!(all, ["a", "c", "a/b", "c/x.tex", "a/b/x.tex"]);
        assert_eq!(walk(dir.path(), 3, || false).len(), 3);
        assert!(
            is_within(dir.path(), &dir.path().join("a")) && !is_within(&dir.path().join("a"), &dir.path().join("ab"))
        );
        assert!(!is_within(dir.path(), &dir.path().join("a/../../x")));
    }
}
