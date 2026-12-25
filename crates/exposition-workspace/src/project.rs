//! The files of a project folder, as the explorer lists them.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// Files the typesetter or this application leaves behind.
const BYPRODUCTS: &[&str] =
    &["aux", "log", "out", "toc", "lof", "lot", "fls", "fdb_latexmk", "gz", "synctex", "saving", "blg"];

/// The visible contents of `dir`, folders first, by name.
pub fn list(dir: &Path) -> Vec<Entry> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut listed: Vec<Entry> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let is_dir = path.is_dir();
            let byproduct =
                !is_dir && path.extension().and_then(OsStr::to_str).is_some_and(|e| BYPRODUCTS.contains(&e));
            (!name.starts_with('.') && !byproduct).then_some(Entry { name, path, is_dir })
        })
        .collect();
    listed.sort_by_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
    listed
}

/// The paper to open when a folder is opened: `main.tex`, or the only file
/// that starts a document.
pub fn main_file(dir: &Path) -> Option<PathBuf> {
    let main = dir.join("main.tex");
    if main.is_file() {
        return Some(main);
    }
    let mut papers = list(dir).into_iter().filter(|entry| {
        !entry.is_dir
            && entry.path.extension().is_some_and(|e| e == "tex")
            && fs::read_to_string(&entry.path).is_ok_and(|text| text.contains("\\documentclass"))
    });
    let first = papers.next()?;
    papers.next().is_none().then_some(first.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_and_byproducts_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("figures")).unwrap();
        for name in ["notes.md", "main.tex", "main.aux", "main.log", ".hidden"] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        let names: Vec<String> = list(dir.path()).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["figures", "main.tex", "notes.md"]);
        assert_eq!(main_file(dir.path()), Some(dir.path().join("main.tex")));
    }
}
