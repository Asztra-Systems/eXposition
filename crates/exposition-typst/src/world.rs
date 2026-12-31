//! The files, fonts and packages that a paper is typeset from.
//!
//! A text that is open in the desktop comes with the question. Everything else is
//! read from the disk, below the folder of the project only. A package has to be
//! there already: nothing is ever fetched.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use sha2::{Digest, Sha256};
use typst::diag::{FileError, FileResult, PackageError, Severity, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::package::PackageSpec;
use typst::syntax::{DiagSpan, FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World, WorldExt};
use typst_kit::fonts::{self, FontStore};

use crate::since_1970;
use crate::wire::{File, Problem, Question};

pub const TYPST: &str = "0.15.1";

/// A file that is larger is not read again while its size and date stay the same.
const LARGE: u64 = 1 << 20;
/// So many files are looked through for fonts, and so deep.
const LOOKED_THROUGH: usize = 4000;
const DEPTH: usize = 6;

/// A file as it was when it was read last.
struct Held {
    /// The question it was read for.
    question: u64,
    content: FileResult<Bytes>,
    /// Nothing for a text that came with a question.
    hash: Option<[u8; 32]>,
    stamp: Option<(u64, SystemTime)>,
    source: Option<Source>,
}

pub struct Paper {
    root: PathBuf,
    /// The same without links in it.
    real: PathBuf,
    main: FileId,
    library: LazyHash<Library>,
    fonts: FontStore,
    /// The files of the project that fonts are from, by the number of the font.
    own_fonts: HashMap<usize, PathBuf>,
    font_files: Vec<(PathBuf, Option<(u64, SystemTime)>)>,
    packages: Vec<PathBuf>,
    texts: HashMap<String, (String, String)>,
    question: u64,
    /// Read large files again, whatever their stamps say.
    is_fresh: bool,
    held: Mutex<HashMap<FileId, Held>>,
    now: SystemTime,
    ahead: i32,
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a path is compared by: to Windows two names in other capitals are one.
fn folded(path: &str) -> String {
    let path = path.replace('\\', "/");
    if cfg!(windows) { path.to_lowercase() } else { path }
}

/// The way from a folder to a file in it, whatever the capitals of the folder.
fn below(folder: &Path, path: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    let is_same = |one: Component, other: Component| {
        folded(&one.as_os_str().to_string_lossy()) == folded(&other.as_os_str().to_string_lossy())
    };
    folder.components().all(|part| parts.next().is_some_and(|other| is_same(part, other))).then(|| parts.collect())
}

/// Whether a file is of a package that is only on this computer.
fn is_private(id: FileId) -> bool {
    matches!(id.root(), VirtualRoot::Package(package) if package.namespace != "preview")
}

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let about = fs::metadata(path).ok()?;
    Some((about.len(), about.modified().ok()?))
}

impl Paper {
    pub fn new(root: &str) -> io::Result<Self> {
        let root = PathBuf::from(root);
        let real = fs::canonicalize(&root)?;
        let below = |variable: &str, usual: &[&str]| match std::env::var_os(variable) {
            Some(named) => Some(PathBuf::from(named)),
            None => usual
                .iter()
                .find_map(|home| Some(PathBuf::from(std::env::var_os(home)?).join("typst").join("packages"))),
        };
        // The folders of Typst's own program, and the variables that name others.
        let packages = [
            below("TYPST_PACKAGE_PATH", &["APPDATA", "XDG_DATA_HOME"]),
            below("TYPST_PACKAGE_CACHE_PATH", &["LOCALAPPDATA", "XDG_CACHE_HOME"]),
        ];
        Ok(Self {
            root,
            real,
            main: id("main.typ").expect("a plain name"),
            library: LazyHash::new(Library::default()),
            fonts: FontStore::new(),
            own_fonts: HashMap::new(),
            font_files: Vec::new(),
            packages: packages.into_iter().flatten().collect(),
            texts: HashMap::new(),
            question: 0,
            is_fresh: false,
            held: Mutex::default(),
            now: SystemTime::now(),
            ahead: 0,
        })
    }

    pub fn is_in(&self, root: &str) -> bool {
        self.root == Path::new(root)
    }

    /// Take the texts of a question. What is read from now on is read for it.
    pub fn ask(&mut self, question: Question) -> io::Result<()> {
        self.question += 1;
        (self.now, self.ahead, self.is_fresh) = (SystemTime::now(), question.ahead, question.is_fresh);
        self.texts = question.texts.into_iter().map(|(path, text)| (folded(&path), (path, text))).collect();
        let main = below(&self.root, Path::new(&question.main)).and_then(|path| id(&path.to_string_lossy()));
        self.main = main.ok_or_else(|| io::Error::other("the main document is not in the project"))?;
        if self.fonts.source(0).is_none()
            || question.is_fresh
            || self.font_files.iter().any(|(path, was)| stamp(path) != *was)
        {
            self.look_for_fonts();
        }
        Ok(())
    }

    // Fonts

    /// The fonts that Typst has with it, those of the project, and those of the
    /// system. The names of the first are the same everywhere.
    fn look_for_fonts(&mut self) {
        let mut found = Vec::new();
        font_files(&self.root, DEPTH, &mut LOOKED_THROUGH.clone(), &mut found);
        let found: Vec<_> = found.into_iter().map(|path| (path.clone(), stamp(&path))).collect();
        if self.fonts.source(0).is_some() && found == self.font_files {
            return;
        }
        let mut store = FontStore::new();
        store.extend(fonts::embedded());
        let mut count = (0..).take_while(|index| store.source(*index).is_some()).count();
        self.own_fonts.clear();
        for (path, _) in &found {
            let Ok(bytes) = fs::read(path) else { continue };
            for font in Font::iter(Bytes::new(bytes)) {
                let info = font.info().clone();
                store.push((font, info));
                self.own_fonts.insert(count, path.clone());
                count += 1;
            }
        }
        store.extend(fonts::system());
        (self.fonts, self.font_files) = (store, found);
    }

    /// The file of the project that a font is from.
    pub fn is_own_font(&self, font: &Font) -> Option<&Path> {
        let mut own = self.own_fonts.iter();
        own.find(|(index, _)| self.fonts.font(**index).as_ref() == Some(font)).map(|(_, path)| path.as_path())
    }

    /// Note that a file of the project went into the pages without the compiler
    /// asking for it by name.
    pub fn note(&self, path: &Path) {
        let name = path.strip_prefix(&self.root).ok().and_then(|path| id(&path.to_string_lossy()));
        if let Some(id) = name {
            let _ = self.file(id);
        }
    }

    // Files

    fn path_of(&self, id: FileId) -> FileResult<PathBuf> {
        match id.root() {
            VirtualRoot::Project => id.vpath().realize(&self.root).map_err(FileError::Realize),
            VirtualRoot::Package(package) => id.vpath().realize(&self.folder_of(package)?).map_err(FileError::Realize),
        }
    }

    fn folder_of(&self, package: &PackageSpec) -> FileResult<PathBuf> {
        let version = package.version.to_string();
        let name: PathBuf = [package.namespace.as_str(), &package.name, &version].iter().collect();
        let mut folders = self.packages.iter().map(|folder| folder.join(&name));
        folders.find(|folder| folder.is_dir()).ok_or(FileError::Package(PackageError::NotFound(package.clone())))
    }

    /// The path of a file as the desktop knows it.
    fn name_of(&self, id: FileId) -> Option<String> {
        if !matches!(id.root(), VirtualRoot::Project) {
            return None;
        }
        let path = self.path_of(id).ok()?.to_string_lossy().into_owned();
        Some(self.texts.get(&folded(&path)).map_or(path, |(path, _)| path.clone()))
    }

    /// Have a file as it is for this question.
    fn hold<T>(&self, id: FileId, act: impl FnOnce(&mut Held) -> T) -> T {
        let mut held = lock(&self.held);
        let known = held.get(&id).map(|held| (held.question, held.stamp, held.content.is_ok()));
        if known.is_none_or(|(question, ..)| question != self.question) {
            let (content, hash, stamp) =
                self.load(id, known.and_then(|(_, stamp, is_there)| stamp.filter(|_| is_there && !self.is_fresh)));
            let now = held.entry(id).or_insert_with(|| Held {
                question: 0,
                content: Err(FileError::AccessDenied),
                hash: None,
                stamp: None,
                source: None,
            });
            now.question = self.question;
            // Without content it is what it was.
            if let Some(content) = content {
                // The same bytes may be many. One of them is enough.
                if now.content.as_ref().ok() != content.as_ref().ok() || content.is_err() {
                    now.content = content;
                }
                (now.hash, now.stamp) = (hash, stamp);
            }
        }
        act(held.get_mut(&id).expect("it was put there"))
    }

    /// Read a file, unless it is large and still has the stamp from before.
    #[allow(clippy::type_complexity)]
    fn load(
        &self,
        id: FileId,
        before: Option<(u64, SystemTime)>,
    ) -> (Option<FileResult<Bytes>>, Option<[u8; 32]>, Option<(u64, SystemTime)>) {
        let path = match self.path_of(id) {
            Ok(path) => path,
            Err(error) => return (Some(Err(error)), None, None),
        };
        let is_own = matches!(id.root(), VirtualRoot::Project);
        if is_own && let Some((_, text)) = self.texts.get(&folded(&path.to_string_lossy())) {
            return (Some(Ok(Bytes::from_string(text.clone()))), None, None);
        }
        let now = stamp(&path);
        if before.is_some() && before == now && now.is_some_and(|(length, _)| length > LARGE) {
            return (None, None, None);
        }
        let name = PathBuf::from(id.vpath().get_without_slash());
        let read = || {
            // A link can lead out of the project.
            if is_own && !fs::canonicalize(&path)?.starts_with(&self.real) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if path.is_dir() {
                return Ok(Err(FileError::IsDirectory));
            }
            fs::read(&path).map(Ok)
        };
        match read() {
            Ok(Ok(bytes)) => {
                let hash = (is_own || is_private(id)).then(|| Sha256::digest(&bytes).into());
                (Some(Ok(Bytes::new(bytes))), hash, now)
            }
            Ok(Err(error)) => (Some(Err(error)), None, None),
            Err(error) => (Some(Err(FileError::from_io(error, &name))), None, None),
        }
    }

    /// The files of the project that were read for this question or looked for, and
    /// the packages. Of a package that nobody else can get, its files as well.
    pub fn read(&self) -> (Vec<File>, Vec<String>) {
        let held = lock(&self.held);
        let mut packages = BTreeSet::new();
        let mut files = Vec::new();
        for (id, held) in held.iter().filter(|(_, held)| held.question == self.question) {
            match id.root() {
                VirtualRoot::Package(package) => {
                    packages.insert(package.to_string());
                    let is_named = is_private(*id) && held.hash.is_some();
                    let path = is_named.then(|| self.path_of(*id).ok()).flatten();
                    files.extend(path.map(|path| File {
                        path: path.to_string_lossy().into_owned(),
                        hash: held.hash,
                        is_missing: false,
                    }));
                }
                VirtualRoot::Project => {
                    let Some(path) = self.name_of(*id) else { continue };
                    let is_given = self.texts.contains_key(&folded(&path));
                    // What is there and cannot be read has no hash either.
                    let is_missing = matches!(held.content, Err(FileError::NotFound(_))) && !is_given;
                    files.push(File { path, hash: held.hash.filter(|_| held.content.is_ok()), is_missing });
                }
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        drop(held);
        // By their place in this list the pages and the problems name them.
        (files, packages.into_iter().collect())
    }

    /// The numbers that the answer has for the files.
    pub fn numbers(&self) -> HashMap<FileId, u32> {
        let (files, _) = self.read();
        let held = lock(&self.held);
        let own = held.keys().filter_map(|id| Some((*id, self.name_of(*id)?)));
        let number = |path: &str| files.iter().position(|file| file.path == path).map(|at| at as u32);
        own.filter_map(|(id, path)| Some((id, number(&path)?))).collect()
    }

    // What is wrong

    /// A problem as the answer has it, with the numbers of its files.
    pub fn problem(&self, said: &SourceDiagnostic, numbers: &HashMap<FileId, u32>) -> Problem {
        let place = |span: DiagSpan| {
            let id = span.id()?;
            let range = self.range(span)?;
            Some((*numbers.get(&id)?, range.start as u32, range.end as u32))
        };
        // What goes wrong inside a package is about the place that used it.
        let used = || said.trace.iter().find_map(|point| place(point.span.into()));
        let mut hints: Vec<String> = said.hints.iter().map(|hint| hint.v.to_string()).collect();
        if said.message.contains("package not found") {
            hints
                .push("packages are not fetched by eXposition. Compile once with Typst itself to have it here.".into());
        }
        Problem {
            is_error: said.severity == Severity::Error,
            text: said.message.to_string(),
            hints,
            place: place(said.span).or_else(used),
        }
    }
}

fn id(path: &str) -> Option<FileId> {
    let path = VirtualPath::new(path.replace('\\', "/")).ok()?;
    Some(RootedPath::new(VirtualRoot::Project, path).intern())
}

/// The fonts in a project, wherever they are. Links are not followed.
fn font_files(folder: &Path, depth: usize, left: &mut usize, found: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().collect();
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        if *left == 0 {
            return;
        }
        *left -= 1;
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().to_lowercase());
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && depth > 0 && !name.starts_with('.') && name != "node_modules" {
            font_files(&path, depth - 1, left, found);
        } else if kind.is_file() && [".otf", ".ttf", ".otc", ".ttc"].iter().any(|end| name.ends_with(end)) {
            found.push(path);
        }
    }
}

fn decoded(bytes: &[u8]) -> FileResult<&str> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    std::str::from_utf8(bytes).map_err(|_| FileError::InvalidUtf8)
}

impl World for Paper {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        self.hold(id, |held| {
            let content = held.content.clone()?;
            let text = decoded(&content)?;
            match &mut held.source {
                Some(source) if source.text() == text => {}
                // Reads only what is new.
                Some(source) => _ = source.replace(text),
                None => held.source = Some(Source::new(id, text.to_owned())),
            }
            Ok(held.source.clone().expect("it was just made"))
        })
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.hold(id, |held| held.content.clone())
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }

    fn today(&self, offset: Option<Duration>) -> Option<Datetime> {
        let ahead = offset.map_or(self.ahead, |offset| (offset.seconds() / 60.0) as i32);
        let (year, month, day) = date(self.now, ahead)?;
        Datetime::from_ymd(year, month, day)
    }
}

/// The date at a time, so many minutes ahead of UTC.
pub fn date(time: SystemTime, ahead: i32) -> Option<(i32, u8, u8)> {
    let minutes = i64::try_from(since_1970(time).as_secs() / 60).ok()? + i64::from(ahead);
    // Of the calendar that repeats every 400 years, beginning in March.
    let days = minutes.div_euclid(24 * 60) + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    Some((i32::try_from(year).ok()?, u8::try_from(month).ok()?, u8::try_from(day).ok()?))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_day_begins_when_the_clock_on_the_wall_says_so() {
        let at = |seconds: u64, ahead: i32| date(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds), ahead).unwrap();
        assert_eq!(at(0, 0), (1970, 1, 1));
        assert_eq!(at(0, -60), (1969, 12, 31));
        assert_eq!(at(951_782_400, 0), (2000, 2, 29));
        assert_eq!(at(1_798_416_000 - 1, 0), (2026, 12, 27));
        assert_eq!(at(1_798_416_000 - 1, 60), (2026, 12, 28));
    }

    #[test]
    fn a_package_that_nobody_else_can_get_is_named_file_by_file() {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("paper/main.typ", "#import \"@local/own:0.1.0\": *\n#import \"@preview/known:0.1.0\": *\n#a #b\n"),
            (
                "local/own/0.1.0/typst.toml",
                "[package]\nname = \"own\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n",
            ),
            ("local/own/0.1.0/lib.typ", "#let a = [mine]\n"),
            (
                "preview/known/0.1.0/typst.toml",
                "[package]\nname = \"known\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n",
            ),
            ("preview/known/0.1.0/lib.typ", "#let b = [theirs]\n"),
        ] {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let root = dir.path().join("paper").to_string_lossy().into_owned();
        let mut paper = Paper::new(&root).unwrap();
        paper.packages = vec![dir.path().to_path_buf()];
        let main = Path::new(&root).join("main.typ").to_string_lossy().into_owned();
        paper.ask(Question { number: 1, root, main, texts: Vec::new(), ahead: 0, is_fresh: true }).unwrap();
        let done = typst::compile::<typst_layout::PagedDocument>(&paper);
        assert!(done.output.is_ok(), "{:?}", done.output.err());
        let (files, packages) = paper.read();
        assert_eq!(packages, ["@local/own:0.1.0", "@preview/known:0.1.0"]);
        let own = Path::new("local").join("own");
        let named = |name: &str| files.iter().filter(|file| file.path.contains(name)).count();
        assert_eq!((named(&own.to_string_lossy()), named("known"), named("main.typ")), (2, 0, 1), "{files:?}");
    }
}
