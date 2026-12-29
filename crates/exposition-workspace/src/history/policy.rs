//! Which files of a project are kept in its history.
//!
//! What a person writes is kept: every file that can be edited here, and the few
//! others that LaTeX, Typst and Lean projects are written in. A figure or a table of data
//! is kept if a manuscript uses it and it is small, and so is any other text. What programs generate or
//! install is not, nor is anything behind a link, hidden, or that looks like it
//! holds a password.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::fold;
use crate::files::{ContentHash, retry};
use crate::project::{self, Kind, is_within, relative};
use crate::typst::syntax::Parsed;

/// Whatever can be edited here can be recovered.
pub const LARGEST_SOURCE: u64 = 16 << 20;
/// Of a figure, or of anything else that a manuscript only uses.
pub const LARGEST_ASSET: u64 = 8 << 20;
/// Of all of these in one version.
pub const MOST_ASSETS: u64 = 128 << 20;
/// So many files are looked at.
const MOST_FILES: usize = 20_000;

/// A file that belongs to a version and is not in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Omitted {
    pub path: String,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Why {
    TooLarge,
    /// The figures before it were as much as is kept.
    TooMuch,
    /// It may hold a password.
    Private,
    /// A program, an archive or something else that is no part of a text.
    Kind,
    Unreadable,
    /// The paper reads it from another folder.
    Outside,
}

impl Why {
    pub fn text(self) -> &'static str {
        match self {
            Self::TooLarge => "too large to keep",
            Self::TooMuch => "beyond what is kept of figures",
            Self::Private => "may hold a password",
            Self::Kind => "not a kind of file that is kept",
            Self::Unreadable => "could not be read",
            Self::Outside => "outside the project",
        }
    }
}

/// Further kinds of files that people write for LaTeX.
const WRITTEN: [&str; 11] = ["bst", "bbx", "cbx", "lbx", "clo", "def", "tikz", "pgf", "dtx", "ins", "ist"];
/// What says how a Lean project is built.
const LEAN: [&str; 3] = ["lakefile.toml", "lean-toolchain", "lake-manifest.json"];
const GRAPHICS: [&str; 10] = ["pdf", "png", "jpg", "jpeg", "eps", "svg", "ps", "gif", "bmp", "webp"];
/// What a manuscript lists or draws from.
const USED: [&str; 30] = [
    "csv", "tsv", "dat", "data", "json", "xml", "yaml", "yml", "toml", "py", "jl", "r", "m", "c", "h", "cpp", "hpp",
    "rs", "js", "ts", "java", "hs", "sh", "sql", "gp", "asy", "bbl", "otf", "ttf", "ttc",
];

fn extension(name: &str) -> String {
    Path::new(name).extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// Whether a file begins like a text. What programs run and pack does not.
fn is_text(path: &Path) -> bool {
    let mut head = Vec::new();
    let read = fs::File::open(path).and_then(|file| file.take(8192).read_to_end(&mut head));
    let is_utf8 = std::str::from_utf8(&head).map_or_else(|error| error.error_len().is_none(), |_| true);
    read.is_ok() && is_utf8 && !head.contains(&0)
}

/// Whether a file of this name is kept for what it is.
pub fn is_written(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    let kind = Kind::of(Path::new(file));
    (kind.is_source() || kind == Kind::Lean || WRITTEN.contains(&&*extension(file)) || LEAN.contains(&file))
        && !project::is_hidden(file)
        && !is_private(file)
}

/// By its name. Something that is written in LaTeX or Typst is a text, whatever it is
/// called.
fn is_private(name: &str) -> bool {
    const NAMES: [&str; 11] = [
        "credential",
        "credentials",
        "secret",
        "secrets",
        "token",
        "tokens",
        "password",
        "passwords",
        "apikey",
        "api_key",
        "api-key",
    ];
    const KINDS: [&str; 6] = ["pem", "key", "pfx", "p12", "kdbx", "env"];
    let lower = name.to_lowercase();
    let stem = lower.split('.').next().unwrap_or_default();
    KINDS.contains(&&*extension(&lower)) || !Kind::of(Path::new(&lower)).is_manuscript() && NAMES.contains(&stem)
}

/// Folders that a program made or installed.
fn is_built(folder: &Path) -> bool {
    const NAMES: [&str; 4] = ["node_modules", "__pycache__", "site-packages", "lake-packages"];
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    NAMES.contains(&&*name) || ["CACHEDIR.TAG", "pyvenv.cfg"].iter().any(|mark| folder.join(mark).is_file())
}

/// Whether a file that is edited here is one that is kept.
pub fn is_kept(root: &Path, name: &str) -> bool {
    let mut folder = root.to_path_buf();
    let is_hidden = |part: &str| {
        folder.push(part);
        part.starts_with('.') || is_built(&folder)
    };
    let folders = name.rsplit_once('/').map_or("", |(folders, _)| folders);
    is_written(name) && !folders.split('/').filter(|part| !part.is_empty()).any(is_hidden)
}

/// What a file was like when it was read last.
#[derive(Clone, Debug)]
pub struct Seen {
    stamp: (u64, u128),
    hash: ContentHash,
    /// What stands in its braces or quotes: other files may be among it.
    names: Vec<String>,
}

/// A file that is kept, as it is on disk now.
#[derive(Clone, Debug)]
pub struct Found {
    pub path: String,
    pub hash: ContentHash,
}

/// Everything that is kept of a project as it is now.
#[derive(Clone, Debug, Default)]
pub struct Survey {
    pub files: BTreeMap<String, Found>,
    pub omitted: Vec<Omitted>,
}

struct Listed {
    path: String,
    full: PathBuf,
    stamp: (u64, u128),
}

/// A file that a build read although the explorer leaves its kind out, such as the
/// output of a program that a paper prints. Not one that is hidden, installed or
/// behind a link.
fn unlisted(root: &Path, path: &Path) -> Option<Listed> {
    let name = relative(root, path);
    let mut at = root.to_path_buf();
    for part in name.split('/') {
        at.push(part);
        let about = fs::symlink_metadata(&at).ok()?;
        if part.starts_with('.') || about.is_symlink() || about.is_dir() && is_built(&at) {
            return None;
        }
    }
    let stamp = crate::builds::stamp(&at).filter(|_| at.is_file())?;
    Some(Listed { path: name, full: at, stamp })
}

/// Every file below the project that can be reached without a link, by its path.
fn list(root: &Path, mut give_up: impl FnMut() -> bool) -> io::Result<Option<BTreeMap<String, Listed>>> {
    let mut found = BTreeMap::new();
    let mut waiting = VecDeque::from([root.to_path_buf()]);
    let mut is_first = true;
    while let Some(folder) = waiting.pop_front() {
        if give_up() {
            return Ok(None);
        }
        let entries = match project::list(&folder) {
            Ok(entries) => entries,
            // Without the folder itself nobody can say what is gone.
            Err(error) if is_first => return Err(error),
            Err(_) => continue,
        };
        is_first = false;
        for entry in entries {
            match entry.kind {
                Kind::Folder if !is_built(&entry.path) => waiting.push_back(entry.path),
                Kind::Folder | Kind::Link => {}
                _ if found.len() < MOST_FILES => {
                    let path = relative(root, &entry.path);
                    let Some(stamp) = crate::builds::stamp(&entry.path) else { continue };
                    found.insert(fold(&path), Listed { path, full: entry.path, stamp });
                }
                _ => {}
            }
        }
    }
    Ok(Some(found))
}

/// Read a file, unless it is what was seen last.
fn look(file: &Listed, seen: &mut HashMap<String, Seen>, with: &mut dyn FnMut(&str, &[u8])) -> io::Result<Seen> {
    let key = fold(&file.path);
    if let Some(known) = seen.get(&key).filter(|known| known.stamp == file.stamp) {
        return Ok(known.clone());
    }
    let bytes = retry(|| fs::read(&file.full))?;
    let names = match Kind::of(&file.full) {
        Kind::Tex => braces(&String::from_utf8_lossy(&bytes)),
        Kind::Typst => quotes(&String::from_utf8_lossy(&bytes)),
        _ => Vec::new(),
    };
    let now = Seen { stamp: file.stamp, hash: ContentHash::of(&bytes), names };
    with(&file.path, &bytes);
    // What was changed just now may change again within the same tick of the clock.
    let is_settled = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .is_ok_and(|now| file.stamp.1 + 50_000_000 < now.as_nanos());
    if is_settled && crate::builds::stamp(&file.full) == Some(file.stamp) {
        seen.insert(key, now.clone());
    }
    Ok(now)
}

/// Go through a project. `inputs` are files that a build read. `with` gets each
/// file that had to be read. Nothing if it was given up.
pub(super) fn survey(
    root: &Path,
    inputs: &[PathBuf],
    seen: &mut HashMap<String, Seen>,
    with: &mut dyn FnMut(&str, &[u8]),
    mut give_up: impl FnMut() -> bool,
) -> io::Result<Option<Survey>> {
    let Some(mut listed) = list(root, &mut give_up)? else { return Ok(None) };
    for input in inputs.iter().filter(|input| is_within(root, input)) {
        let key = fold(&relative(root, input));
        if !listed.contains_key(&key)
            && let Some(file) = unlisted(root, input)
        {
            listed.insert(key, file);
        }
    }
    let mut survey = Survey::default();
    let omit = |survey: &mut Survey, path: &str, why| {
        survey.omitted.push(Omitted { path: path.to_owned(), why });
    };
    let mut used: Vec<(String, String)> = Vec::new();
    for (key, file) in listed.iter().filter(|(_, file)| is_written(&file.path)) {
        if give_up() {
            return Ok(None);
        }
        if file.stamp.0 > LARGEST_SOURCE {
            omit(&mut survey, &file.path, Why::TooLarge);
            continue;
        }
        match look(file, seen, with) {
            Ok(now) => {
                let folder = file.path.rsplit_once('/').map_or("", |(folder, _)| folder);
                used.extend(now.names.iter().map(|name| (folder.to_owned(), name.clone())));
                survey.files.insert(key.clone(), Found { path: file.path.clone(), hash: now.hash });
            }
            Err(_) => omit(&mut survey, &file.path, Why::Unreadable),
        }
    }

    // What the texts name, and what a build is known to have read.
    let folders: Vec<String> = {
        let starts = used.iter().filter(|(_, name)| name == "document").map(|(folder, _)| folder.clone());
        let mut folders: Vec<String> = std::iter::once(String::new()).chain(starts).collect();
        folders.sort();
        folders.dedup();
        folders
    };
    let shelves: Vec<String> =
        used.iter().filter(|(_, name)| name.ends_with('/')).map(|(_, name)| name.clone()).collect();
    let mut assets: BTreeMap<String, &Listed> = BTreeMap::new();
    for (folder, name) in &used {
        let bases = folders.iter().chain([folder]);
        let places = bases.flat_map(|base| {
            std::iter::once(join(base, name)).chain(shelves.iter().map(|shelf| join(&join(base, shelf), name)))
        });
        for place in places {
            let endings = GRAPHICS.iter().map(|ending| format!("{place}.{ending}"));
            for path in std::iter::once(place.clone()).chain(endings) {
                if let Some((key, file)) = listed.get_key_value(&fold(&path)) {
                    assets.insert(key.clone(), file);
                }
            }
        }
    }
    for input in inputs {
        if !is_within(root, input) {
            omit(&mut survey, &input.to_string_lossy().replace('\\', "/"), Why::Outside);
        } else if let Some((key, file)) = listed.get_key_value(&fold(&relative(root, input))) {
            assets.insert(key.clone(), file);
        }
    }
    let mut total = 0;
    for (key, file) in assets {
        if survey.files.contains_key(&key) || survey.omitted.iter().any(|one| one.path == file.path) {
            continue;
        }
        if give_up() {
            return Ok(None);
        }
        let kind = extension(&file.path);
        let is_known = GRAPHICS.contains(&&*kind) || USED.contains(&&*kind) || is_written(&file.path);
        let is_private = is_private(file.path.rsplit('/').next().unwrap_or_default());
        let why = match file.stamp.0 {
            _ if is_private => Some(Why::Private),
            size if size > LARGEST_ASSET => Some(if is_known { Why::TooLarge } else { Why::Kind }),
            // A paper may print any text, such as a Makefile or the output of a program.
            _ if !is_known && !is_text(&file.full) => Some(Why::Kind),
            size if total + size > MOST_ASSETS => Some(Why::TooMuch),
            _ => None,
        };
        match why.map_or_else(|| look(file, seen, with).map_err(|_| Why::Unreadable), Err) {
            Ok(now) => {
                total += file.stamp.0;
                survey.files.insert(key, Found { path: file.path.clone(), hash: now.hash });
            }
            Err(why) => omit(&mut survey, &file.path, why),
        }
    }
    seen.retain(|key, _| listed.contains_key(key));
    Ok(Some(survey))
}

/// A path below `folder` without dots in it. One that leads out of the project
/// leads nowhere.
fn join(folder: &str, name: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for part in Path::new(folder).join(name).components() {
        match part {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir if parts.pop().is_some() => {}
            _ => return "?".into(),
        }
    }
    parts.join("/")
}

/// What stands in quotes and could be the name of a file. One that begins with a
/// slash is found from the top of the project, where every name is looked for.
fn quotes(text: &str) -> Vec<String> {
    let strings = Parsed::of(text).strings().into_iter();
    let names = strings.map(|name| name.trim_start_matches('/').to_owned());
    let mut names: Vec<String> = names.filter(|name| name.contains('.') && name.len() <= 200).collect();
    names.sort();
    names.dedup();
    names
}

/// What stands between braces and could be the name of a file.
fn braces(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        rest = &rest[start + 1..];
        let end = rest.find(['{', '}', '\n']).unwrap_or(rest.len());
        let name = rest[..end].trim().trim_matches('"');
        let is_name = rest[end..].starts_with('}') && !name.is_empty() && name.len() <= 200;
        if is_name && !name.contains(['\\', '#', '$', '|', '<', '>', '?', '*', ':']) {
            names.push(name.to_owned());
        }
        rest = &rest[end..];
    }
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn survey_of(root: &Path, inputs: &[PathBuf]) -> Survey {
        survey(root, inputs, &mut HashMap::new(), &mut |_, _| {}, || false).unwrap().unwrap()
    }

    fn make(root: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    #[test]
    fn what_a_typst_paper_reads_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let chapter = "#image(\"near.png\")\n#image(\"/plots/curve.svg\")\n#let rows = csv(\"../data.csv\")\n\
                       #read(\"../code/Makefile\")\n#read(\"../graph.dot\")\n#plugin(\"../fast.wasm\")\n";
        let files = [
            ("main.typ", "#include \"a/one.typ\""),
            ("a/one.typ", chapter),
            ("a/near.png", "near"),
            ("plots/curve.svg", "<svg/>"),
            ("plots/other.svg", "<svg/>"),
            ("data.csv", "1,2"),
            ("tokens.typ", "On tokens"),
            ("code/Makefile", "all:"),
            ("graph.dot", "digraph {}"),
            ("fast.wasm", "\0asm"),
        ];
        make(dir.path(), &files);
        let found = survey_of(dir.path(), &[]);
        let names: Vec<&str> = found.files.values().map(|file| &*file.path).collect();
        let kept = [
            "a/near.png",
            "a/one.typ",
            "code/Makefile",
            "data.csv",
            "graph.dot",
            "main.typ",
            "plots/curve.svg",
            "tokens.typ",
        ];
        assert_eq!(names, kept);
        assert_eq!(found.omitted, [Omitted { path: "fast.wasm".into(), why: Why::Kind }]);

        // What a build read is part of the paper, although the explorer leaves it out.
        make(dir.path(), &[("run.log", "42"), ("other.log", "x"), (".env.log", "KEY=1"), (".git/x.log", "x")]);
        let read = ["run.log", ".env.log", ".git/x.log", "gone.log"].map(|name| dir.path().join(name));
        let more = survey_of(dir.path(), &read);
        let new: Vec<&str> = more.files.values().map(|file| &*file.path).filter(|path| !kept.contains(path)).collect();
        assert_eq!(new, ["run.log"]);
    }

    #[test]
    fn what_a_person_wrote_is_kept_and_what_a_program_made_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let tex = "\\documentclass{article}\\graphicspath{{plots/}}\\begin{document}\\input{a/proof}\n\
                   \\includegraphics[width=3cm]{curve}\\lstinputlisting{code/run.py}\\includegraphics{figures/map.pdf}\n\
                   \\verbatiminput{tools/tool.exe}\\input{tokens.txt}\\end{document}";
        make(
            root,
            &[
                ("main.tex", tex),
                ("a/proof.tex", "\\includegraphics{near}"),
                ("a/near.png", "near"),
                ("b/proof.tex", "x"),
                ("refs.bib", "@book{x}"),
                ("house.sty", ""),
                ("house.bst", ""),
                ("notes.md", "n"),
                ("Proof.lean", ""),
                ("lakefile.toml", ""),
                ("plots/curve.png", "png"),
                ("figures/map.pdf", "pdf"),
                ("code/run.py", "print()"),
                ("code/other.py", "print()"),
                ("tools/tool.exe", "MZ\0"),
                ("tokens.txt", "secret"),
                ("tokens.tex", "On tokens"),
                ("main.pdf", "the paper"),
                ("main.aux", ""),
                ("main.log", ""),
                ("data.csv", "1,2"),
                (".git/config", ""),
                (".env", "KEY=1"),
                (".vscode/notes.md", ""),
                ("node_modules/x/readme.md", ""),
                ("venv/pyvenv.cfg", ""),
                ("venv/lib/notes.txt", ""),
            ],
        );
        let found = survey_of(root, &[]);
        let names: Vec<&str> = found.files.values().map(|file| &*file.path).collect();
        let kept = [
            "a/near.png",
            "a/proof.tex",
            "b/proof.tex",
            "code/run.py",
            "figures/map.pdf",
            "house.bst",
            "house.sty",
            "lakefile.toml",
            "main.tex",
            "notes.md",
            "plots/curve.png",
            "Proof.lean",
            "refs.bib",
            "tokens.tex",
        ];
        assert_eq!(names, kept);
        let omitted: Vec<_> = found.omitted.iter().map(|one| (&*one.path, one.why)).collect();
        assert_eq!(omitted, [("tokens.txt", Why::Private), ("tools/tool.exe", Why::Kind)]);

        // Only a build knows that it reads these.
        let outside = dir.path().parent().unwrap().join("shared.tex");
        let found = survey_of(root, &[root.join("data.csv"), outside]);
        assert!(found.files.contains_key("data.csv"));
        assert!(found.omitted.iter().any(|one| one.why == Why::Outside && one.path.ends_with("/shared.tex")));
    }

    #[test]
    fn what_is_too_large_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), &[("main.tex", "\\includegraphics{scan}\\input{data/all.csv}")]);
        fs::create_dir(dir.path().join("data")).unwrap();
        for (name, size) in
            [("scan.png", LARGEST_ASSET + 1), ("data/all.csv", 3 << 30), ("huge.tex", LARGEST_SOURCE + 1)]
        {
            fs::File::create(dir.path().join(name)).unwrap().set_len(size).unwrap();
        }
        let mut read = Vec::new();
        let since = std::time::Instant::now();
        let found = survey(dir.path(), &[], &mut HashMap::new(), &mut |path, _| read.push(path.to_owned()), || false);
        let found = found.unwrap().unwrap();
        assert_eq!(read, ["main.tex"]);
        assert!(since.elapsed().as_secs() < 2);
        assert_eq!(found.omitted.iter().filter(|one| one.why == Why::TooLarge).count(), 3);
    }

    #[test]
    fn what_did_not_change_is_not_read_again() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), &[("main.tex", "\\input{b.csv}"), ("b.csv", "1"), ("c.md", "c")]);
        let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        for name in ["main.tex", "b.csv", "c.md"] {
            fs::File::options().write(true).open(dir.path().join(name)).unwrap().set_modified(earlier).unwrap();
        }
        let mut seen = HashMap::new();
        let look = |seen: &mut HashMap<String, Seen>| {
            let mut read = Vec::new();
            survey(dir.path(), &[], seen, &mut |path, _| read.push(path.to_owned()), || false).unwrap().unwrap();
            read
        };
        assert_eq!(look(&mut seen), ["c.md", "main.tex", "b.csv"]);
        assert_eq!(look(&mut seen), [""; 0]);
        fs::write(dir.path().join("c.md"), "longer").unwrap();
        assert_eq!(look(&mut seen), ["c.md"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        make(&root, &[("main.tex", "x")]);
        make(dir.path(), &[("elsewhere/secret.tex", "x")]);
        let mut link = std::process::Command::new("cmd");
        link.args(["/c", "mklink", "/J"]).arg(root.join("link")).arg(dir.path().join("elsewhere"));
        assert!(link.output().unwrap().status.success());
        assert_eq!(survey_of(&root, &[]).files.len(), 1);
    }

    #[test]
    fn names_are_read_from_braces() {
        let text = "\\input{ a/b } {\\bf x} \\includegraphics{\"two words\"} {\n} \\graphicspath{{p/}{../q/}} {un";
        assert_eq!(braces(text), ["../q/", "a/b", "p/", "two words"]);
        assert_eq!(join("a/b", "../c/./d.png"), "a/c/d.png");
        assert_eq!(join("a", "../../x"), "?");
    }
}
