//! The pages of an earlier version.
//!
//! They are typeset from the files of that version alone, in a folder that is
//! thrown away, with a record of its own. The project, its pages and its generated
//! files are never touched, and nothing that the version lacks is looked for
//! there.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::policy::Omitted;
use super::{Kept, Result, Timeline, Version, held};
use crate::arrange::check_name;
use crate::builds::Input;
use crate::files::ContentHash;
use crate::project::{is_within, relative};
use crate::state::{Lock, PaperId, State};
use crate::tex::{CancelFlag, Diagnostic, Effort, Engine, Job, Taken, Toolchain, Typesetter, toolchain};
use crate::typst;

/// Pages to look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pages {
    pub pdf: Arc<Vec<u8>>,
    /// They are the very pages that were there then.
    pub is_exact: bool,
    /// What the pages lack, or have from today.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preview {
    Pages(Pages),
    /// There are none, for this reason. The files can still be read.
    None(String),
    /// Something else was asked for meanwhile.
    Discarded,
}

/// So many previews are kept at hand.
const RECENT: usize = 4;

/// The last few previews, by what they are made from and what they lack.
#[derive(Default)]
pub struct Recent {
    known: std::sync::Mutex<Vec<(ContentHash, Pages)>>,
}

impl Recent {
    fn find(&self, key: ContentHash) -> Option<Pages> {
        held(&self.known).iter().find(|(known, _)| *known == key).map(|(_, pages)| pages.clone())
    }

    fn keep(&self, key: ContentHash, pages: &Pages) {
        let mut known = held(&self.known);
        known.retain(|(other, _)| *other != key);
        known.push((key, pages.clone()));
        let count = known.len();
        known.drain(..count.saturating_sub(RECENT));
    }
}

/// A folder that goes with this value. If this process ends before, the next one
/// removes it.
struct Workplace {
    folder: PathBuf,
    lock: Option<Lock>,
}

impl Workplace {
    fn new(previews: &Path) -> io::Result<Self> {
        fs::create_dir_all(previews)?;
        // Short, since Windows does not like long paths.
        let name = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        let lock = Lock::try_take(&previews.join(format!("{name}.lock")))?;
        let folder = previews.join(name);
        fs::create_dir(&folder)?;
        Ok(Self { folder, lock })
    }
}

impl Drop for Workplace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
        self.lock.take();
        let _ = fs::remove_file(self.folder.with_extension("lock"));
    }
}

fn previews(folder: &Path) -> PathBuf {
    folder.join("previews")
}

/// Remove what a process that has ended left behind.
pub fn clean(state: &Path) {
    let entries = fs::read_dir(previews(state)).into_iter().flatten().flatten();
    for path in entries.map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|kind| kind == "lock")) {
        // Whoever holds it is still at work.
        if let Ok(Some(lock)) = Lock::try_take(&path) {
            let _ = fs::remove_dir_all(path.with_extension(""));
            drop(lock);
            let _ = fs::remove_file(path);
        }
    }
}

impl Timeline {
    /// Keep the pages of a paper with a version, if they are made of just that.
    /// Returns whether they are.
    pub fn keep_pages(&self, version: i64, taken: &Taken) -> Result<bool> {
        let (known, tree) = (self.version(version)?, self.tree(version)?);
        let kept = |name: &str| tree.get(&super::fold(name)).map(|kept| kept.hash);
        let is_main = known.main.as_deref().and_then(kept) == Some(taken.main);
        // What is not kept in it is named with the version.
        let is_same = |input: &Input| {
            self.name(input.path()).and_then(|name| kept(&name)).is_none_or(|hash| input.hash() == Some(hash))
        };
        match &taken.pages {
            Some(pages) if taken.errors.is_empty() && is_main && taken.inputs.iter().all(is_same) => {
                self.keep_pdf(version, pages)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// The pages of a version: those that were kept with it, or new ones.
    pub fn preview(&self, version: &Version, recent: &Recent, cancel: &CancelFlag) -> Preview {
        match self.make_preview(version, recent, cancel) {
            Ok(preview) => preview,
            Err(error) => Preview::None(error.to_string()),
        }
    }

    fn make_preview(&self, version: &Version, recent: &Recent, cancel: &CancelFlag) -> Result<Preview> {
        if let Some(pdf) = self.pdf(version.number)? {
            return Ok(Preview::Pages(Pages { pdf: Arc::new(pdf), is_exact: true, notes: Vec::new() }));
        }
        let none = |why: &str| Ok(Preview::None(why.to_owned()));
        let Some(main) = &version.main else { return none("There was no main document at that time.") };
        let tree = self.tree(version.number)?;
        let Some(kept) = tree.get(&super::fold(main)) else {
            return Ok(Preview::None(format!("Its main document, {main}, is not in this version.")));
        };
        let is_typst = typst::is_document(Path::new(main));
        let toolchain = Toolchain::discover().filter(|_| !is_typst);
        let program = if is_typst { typst::locate() } else { toolchain.as_ref().map(|found| found.bin_dir.clone()) };
        let Some(program) = program else {
            return none(if is_typst { typst::GUIDANCE } else { toolchain::GUIDANCE });
        };
        let key = {
            let files = tree.values().map(|kept| format!("{} {}", kept.path, kept.hash)).collect::<Vec<_>>().join("\n");
            // The same files can lack something else, or be in another project.
            let place = (self.number, version.typesetting.compiler, &program, &version.omitted);
            let with = format!("{main} {place:?}\n{files}");
            ContentHash::of(with.as_bytes())
        };
        if let Some(pages) = recent.find(key) {
            return Ok(Preview::Pages(pages));
        }
        if cancel.is_cancelled() {
            return Ok(Preview::Discarded);
        }

        let place = Workplace::new(&previews(self.history.folder()))?;
        let root = place.folder.join("t");
        for kept in tree.values() {
            if cancel.is_cancelled() {
                return Ok(Preview::Discarded);
            }
            write_into(&root, kept, &self.history.bytes(kept)?)?;
        }
        let path = root.join(kept.path.split('/').collect::<PathBuf>());
        let bytes = self.history.bytes(kept)?;
        let text = String::from_utf8_lossy(&bytes);
        let source: Arc<str> = Arc::from(text.trim_start_matches('\u{feff}'));
        let state = State::open(&place.folder.join("s")).map_err(|error| io::Error::other(error.to_string()))?;
        state
            .set_typesetting(&PaperId::of(&path), version.typesetting)
            .map_err(|error| io::Error::other(error.to_string()))?;
        let engine: Box<dyn Typesetter> = match toolchain {
            Some(toolchain) => Box::new(Engine::new(toolchain, state, &path)),
            None => Box::new(typst::Engine::new(program, &state, Some(&root), &path)),
        };
        let job = Job { revision: 0, path, source, hash: kept.hash, effort: Effort::Fresh, texts: Vec::new() };
        crate::rehearsal::trace("preview", &format!("of version {}", version.number));
        let Some(taken) = engine.take(&job, cancel)? else { return Ok(Preview::Discarded) };

        // An absolute path can lead back into the project, where files are of today.
        let live = taken.inputs.iter().find(|input| is_within(&self.root, input.path()));
        if let Some(live) = live {
            let name = relative(&self.root, live.path());
            return Ok(Preview::None(format!(
                "It reads {name} by its full path, and would show that file as it is today."
            )));
        }
        let lacks = |omitted: &Omitted| format!("{} is not in this version: {}.", omitted.path, omitted.why.text());
        if let Some(error) = taken.errors.first() {
            let mut why = format!("It does not compile. {}", described(error, &root));
            let missing = version.omitted.iter().filter(|omitted| {
                let name = omitted.path.rsplit('/').next().unwrap_or(&omitted.path);
                taken.errors.iter().any(|error| error.message.contains(name.split('.').next().unwrap_or(name)))
            });
            for omitted in missing {
                why = format!("{why} {}", lacks(omitted));
            }
            return Ok(Preview::None(why));
        }
        let Some(pdf) = taken.pages else { return none("It made no pages.") };
        let mut notes: Vec<String> = version.omitted.iter().map(lacks).collect();
        let outside: Vec<&Input> =
            taken.inputs.iter().filter(|input| !is_within(&place.folder, input.path())).collect();
        notes.extend(outside.iter().map(|input| format!("{} is read as it is today.", input.path().display())));
        let unresolved = taken.warnings.iter().filter(|warning| warning.is_unresolved);
        notes.extend(unresolved.map(|warning| described(warning, &root)));
        let pages = Pages { pdf: Arc::new(pdf), is_exact: false, notes };
        // What is read as it is today may be something else the next time.
        if outside.is_empty() {
            recent.keep(key, &pages);
        }
        Ok(Preview::Pages(pages))
    }
}

/// What the compiler said, with the names that the files have in the project.
fn described(problem: &Diagnostic, root: &Path) -> String {
    let place = match (&problem.file, problem.line) {
        (Some(file), Some(line)) => format!("{}:{line}: ", relative(root, file)),
        (None, Some(line)) => format!("Line {line}: "),
        _ => String::new(),
    };
    let end = if problem.message.ends_with(['.', '!', '?']) { "" } else { "." };
    format!("{place}{}{end}", problem.message)
}

fn write_into(root: &Path, kept: &Kept, bytes: &[u8]) -> io::Result<()> {
    let mut path = root.to_path_buf();
    for part in kept.path.split('/') {
        check_name(part).map_err(|error| io::Error::other(error.to_string()))?;
        path.push(part);
    }
    fs::create_dir_all(path.parent().unwrap_or(root))?;
    fs::write(path, bytes)
}
