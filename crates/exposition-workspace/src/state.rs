//! What the desktop and Lemma share on disk, outside the paper's folder.
//!
//! One SQLite file holds the conversation, the record of Lemma's edits and the
//! builds. Lock files say who has a paper open and who is building it. The
//! system lets go of a lock when its process ends, so a lock that can be taken
//! proves that its last holder is gone; a dropped connection proves nothing.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::files::{self, ContentHash};
use crate::history::capture::Save;
use crate::history::{self, History, HistoryError, Timeline};
use crate::proofs::Proofs;
use crate::research::library::{self, Library};
use crate::tex::Compiler;

/// Names the folder of the shared state. The desktop passes it on to Lemma.
pub const FOLDER_VARIABLE: &str = "EXPOSITION_STATE";

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS runs (
        number INTEGER PRIMARY KEY,
        id TEXT NOT NULL UNIQUE,
        paper TEXT NOT NULL,
        ended INTEGER NOT NULL,
        body TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS edits (
        run TEXT PRIMARY KEY,
        paper TEXT NOT NULL,
        standing TEXT NOT NULL,
        body TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS builds (
        number INTEGER PRIMARY KEY,
        paper TEXT NOT NULL,
        source TEXT NOT NULL,
        engine TEXT NOT NULL,
        process INTEGER NOT NULL,
        launches INTEGER NOT NULL DEFAULT 0,
        outcome TEXT,
        inputs TEXT
    );
    CREATE INDEX IF NOT EXISTS builds_of_a_paper ON builds (paper, number);
    CREATE TABLE IF NOT EXISTS notes (name TEXT PRIMARY KEY, value TEXT NOT NULL);
";

#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("the record of the conversation: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("the record of the conversation is not readable: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the folder for the conversation: {0}")]
    Io(#[from] io::Error),
}

pub struct State {
    folder: PathBuf,
    db: Mutex<Connection>,
    history: Mutex<Option<Arc<History>>>,
    library: Mutex<Option<Arc<Library>>>,
    proofs: Mutex<Option<Arc<Proofs>>>,
    /// The project whose files this process has open.
    project: Mutex<Option<(PathBuf, Option<Arc<Timeline>>)>>,
    gap: Mutex<Gap>,
}

/// The history cannot be written. This is said once, until it can be again.
#[derive(Default)]
struct Gap {
    is_said: bool,
    hear: Option<Box<dyn Fn(String) + Send>>,
}

impl State {
    /// The folder the environment names. Only the desktop has another to fall
    /// back on, so that no test can end up in the researcher's own.
    pub fn named_folder() -> Option<PathBuf> {
        std::env::var_os(FOLDER_VARIABLE).map(PathBuf::from)
    }

    pub fn open(folder: &Path) -> Result<Arc<Self>, StateError> {
        crate::fence::check(folder)?;
        fs::create_dir_all(folder.join("papers"))?;
        // Every process must see the same name for it.
        let folder = std::path::absolute(folder)?;
        let db = Connection::open(folder.join("state.db"))?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(crate::lemma::receipts::SCHEMA)?;
        crate::rehearsal::trace_into(&folder);
        Ok(Arc::new(Self {
            folder,
            db: Mutex::new(db),
            history: Mutex::default(),
            library: Mutex::default(),
            proofs: Mutex::default(),
            project: Mutex::default(),
            gap: Mutex::default(),
        }))
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub(crate) fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // What files were like before

    /// The versions of all projects. As long as they cannot be opened, this is
    /// tried again.
    pub fn history(&self) -> history::Result<Arc<History>> {
        let mut history = held(&self.history);
        if history.is_none() {
            *history = Some(History::open(&self.folder)?);
        }
        history.clone().ok_or(HistoryError::NoVersion)
    }

    /// The notes on papers. As long as they cannot be opened, this is tried again.
    pub fn library(&self) -> library::Result<Arc<Library>> {
        let mut library = held(&self.library);
        if let Some(library) = &*library {
            return Ok(library.clone());
        }
        let opened = Library::open(&self.folder)?;
        *library = Some(opened.clone());
        Ok(opened)
    }

    /// Which proofs the statements of papers are linked to. This is tried again, too.
    pub fn proofs(&self) -> library::Result<Arc<Proofs>> {
        let mut proofs = held(&self.proofs);
        if let Some(proofs) = &*proofs {
            return Ok(proofs.clone());
        }
        let opened = Proofs::open(&self.folder)?;
        *proofs = Some(opened.clone());
        Ok(opened)
    }

    pub fn timeline(&self, root: &Path) -> history::Result<Timeline> {
        self.history()?.timeline(root)
    }

    /// Keep the history of this project from now on, or of none.
    pub fn track(&self, root: Option<&Path>) {
        *held(&self.project) = root.map(|root| (root.to_path_buf(), None));
        self.tracked();
    }

    /// The history of the project that is open.
    pub fn tracked(&self) -> Option<Arc<Timeline>> {
        let mut project = held(&self.project);
        let (root, timeline) = project.as_mut()?;
        if timeline.is_none() {
            *timeline = self.note_gap(self.timeline(root)).map(Arc::new);
        }
        timeline.clone()
    }

    /// Call `hear` when the history cannot be written, once for each time.
    pub fn on_gap(&self, hear: impl Fn(String) + Send + 'static) {
        held(&self.gap).hear = Some(Box::new(hear));
    }

    /// What was saved last is not in the history.
    pub fn has_gap(&self) -> bool {
        held(&self.gap).is_said
    }

    /// Say that the history has a gap, if this is an error. Files are saved all the
    /// same.
    pub fn note_gap<T>(&self, result: history::Result<T>) -> Option<T> {
        let mut gap = held(&self.gap);
        match result {
            Ok(value) => {
                gap.is_said = false;
                Some(value)
            }
            Err(error) => {
                crate::rehearsal::trace("no history", &error.to_string());
                if !std::mem::replace(&mut gap.is_said, true)
                    && let Some(hear) = &gap.hear
                {
                    hear(error.to_string());
                }
                None
            }
        }
    }

    /// Write a text, with what was there and what is there now kept in the history.
    pub fn save_kept<E>(
        &self,
        timeline: Option<&Timeline>,
        save: &Save,
        (text, bom): (&str, bool),
        write: impl FnOnce() -> Result<ContentHash, E>,
    ) -> Result<ContentHash, E> {
        let Some(timeline) = timeline else { return write() };
        self.note_gap(timeline.announce(save));
        let written = write();
        self.note_gap(match &written {
            Ok(_) => timeline.confirm(save, &files::encode(text, bom)),
            // It may be on disk all the same, if only the record of it failed.
            Err(_) => match files::encode(text, bom) {
                bytes if fs::read(&save.path).is_ok_and(|there| there == bytes) => timeline.confirm(save, &bytes),
                _ => timeline.withdraw(save),
            },
        });
        written
    }

    /// Where the generated files of a paper go.
    pub fn output(&self, paper: &PaperId) -> PathBuf {
        self.folder.join("papers").join(&paper.key)
    }

    /// Where the files of the last good build of a paper are kept. No folder that
    /// a paper includes files from is called this.
    pub fn good_output(&self, paper: &PaperId) -> PathBuf {
        self.output(paper).join(".good")
    }

    /// The list of the files that its last good build read, for a paper whose builds
    /// are too many to record each of them.
    pub(crate) fn read_by(&self, paper: &PaperId) -> PathBuf {
        self.good_output(paper).join("read.json")
    }

    /// Where copies of its pages for other programs go.
    pub fn copies(&self, paper: &PaperId) -> PathBuf {
        self.folder.join("papers").join(format!("{}-pages", paper.key))
    }

    /// Held by the process that may write the paper: the desktop for as long
    /// as the paper is open in it, Lemma for the moment of one write.
    pub fn paper_lock(&self, paper: &PaperId) -> PathBuf {
        self.folder.join("papers").join(format!("{}.open", paper.key))
    }

    /// Held by the process that builds the paper.
    pub(crate) fn build_lock(&self, paper: &PaperId) -> PathBuf {
        self.folder.join("papers").join(format!("{}.build", paper.key))
    }

    /// Held by Lemma for as long as it runs.
    pub fn lemma_lock(&self) -> PathBuf {
        self.folder.join("lemma.running")
    }

    pub fn note(&self, name: &str) -> Result<Option<String>, StateError> {
        let value = self.db().query_row("SELECT value FROM notes WHERE name = ?1", [name], |row| row.get(0));
        Ok(value.optional()?)
    }

    /// What all the notes say whose names begin like this.
    pub fn notes(&self, prefix: &str) -> Result<Vec<String>, StateError> {
        let db = self.db();
        let mut all = db.prepare("SELECT value FROM notes WHERE substr(name, 1, length(?1)) = ?1")?;
        let values = all.query_map([prefix], |row| row.get(0))?;
        Ok(values.collect::<Result<_, _>>()?)
    }

    pub fn set_note(&self, name: &str, value: &str) -> Result<(), StateError> {
        self.db().execute("INSERT OR REPLACE INTO notes (name, value) VALUES (?1, ?2)", params![name, value])?;
        Ok(())
    }

    /// What was chosen for a paper, or what is usual if that cannot be read.
    pub fn typesetting(&self, paper: &PaperId) -> Typesetting {
        let note = self.note(&format!("typesetting {}", paper.key)).ok().flatten();
        note.and_then(|note| serde_json::from_str(&note).ok()).unwrap_or_default()
    }

    pub fn set_typesetting(&self, paper: &PaperId, wanted: Typesetting) -> Result<(), StateError> {
        self.set_note(&format!("typesetting {}", paper.key), &serde_json::to_string(&wanted)?)
    }
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How the researcher wants a paper typeset. Both processes go by it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Typesetting {
    /// Otherwise the one its main document names, or the usual one.
    pub compiler: Option<Compiler>,
    /// Compile when asked to, and not after each save.
    pub by_hand: bool,
}

/// A paper as both processes know it, however its path was written.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PaperId {
    pub key: String,
}

impl PaperId {
    pub fn of(path: &Path) -> Self {
        // The folder is looked up and the file is not, since a save replaces it.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let folder = path.parent().and_then(|folder| fs::canonicalize(folder).ok());
        let real = folder.zip(path.file_name()).map_or_else(|| path.clone(), |(folder, name)| folder.join(name));
        let name = real.to_string_lossy();
        let name = if cfg!(windows) { name.to_lowercase() } else { name.into_owned() };
        Self { key: ContentHash::of(name.as_bytes()).to_string()[..20].to_owned() }
    }
}

/// A lock that other processes see. It ends with this value or this process.
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

impl Lock {
    pub fn try_take(path: &Path) -> io::Result<Option<Self>> {
        let file = File::options().create(true).truncate(false).write(true).open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// Wait for the lock until told to give up.
    pub fn wait(path: &Path, mut give_up: impl FnMut() -> bool) -> io::Result<Option<Self>> {
        loop {
            if let Some(lock) = Self::try_take(path)? {
                return Ok(Some(lock));
            }
            if give_up() {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paper_is_one_paper_however_its_path_is_written() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("Paper")).unwrap();
        let path = dir.path().join("Paper").join("main.tex");
        fs::write(&path, "x").unwrap();
        let id = PaperId::of(&path);
        assert_eq!(PaperId::of(&dir.path().join("Paper").join(".").join("main.tex")), id);
        if cfg!(windows) {
            assert_eq!(PaperId::of(&dir.path().join("paper").join("MAIN.tex")), id);
        }
        // Saving replaces the file; the paper stays the same one.
        fs::remove_file(&path).unwrap();
        assert_eq!(PaperId::of(&path), id);
    }

    #[test]
    fn a_lock_is_free_again_when_its_holder_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lock");
        let held = Lock::try_take(&path).unwrap().unwrap();
        assert!(Lock::try_take(&path).unwrap().is_none());
        assert!(Lock::wait(&path, || true).unwrap().is_none());
        drop(held);
        assert!(Lock::try_take(&path).unwrap().is_some());
    }
}
