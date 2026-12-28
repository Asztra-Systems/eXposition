//! What a project was like before: its versions, kept outside of it.
//!
//! A version is the saved state of all files of a project that are worth keeping,
//! opened or not. It names each file with its contents, and the same contents are
//! stored once, so a version costs little more than what changed. Every version
//! stands by itself: taking one away changes nothing in the others.
//!
//! * [`policy`] says which files are kept, and which are left out and why.
//! * [`capture`] keeps what is about to be overwritten, and what was saved.
//! * [`thin`] takes away what is no longer needed.
//! * [`restore`] puts earlier contents back, or into a folder of their own.
//! * [`preview`] typesets a version away from the project.
//! * [`compare`] tells the lines of two texts apart.
//!
//! All of it is in `history.db` in the folder of the state, apart from the
//! conversations. If it cannot be used, files are edited and saved all the same.

pub mod capture;
pub mod compare;
pub mod policy;
pub mod preview;
pub mod restore;
#[cfg(test)]
mod tests;
pub mod thin;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::files::ContentHash;
use crate::state::Typesetting;
use policy::Omitted;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS timelines (
        number INTEGER PRIMARY KEY,
        folder TEXT NOT NULL UNIQUE,
        path TEXT NOT NULL,
        began INTEGER NOT NULL,
        files INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS contents (
        number INTEGER PRIMARY KEY,
        hash TEXT NOT NULL UNIQUE,
        size INTEGER NOT NULL,
        packed BLOB NOT NULL
    );
    CREATE TABLE IF NOT EXISTS versions (
        number INTEGER PRIMARY KEY AUTOINCREMENT,
        timeline INTEGER NOT NULL,
        made INTEGER NOT NULL,
        name TEXT,
        before_restore INTEGER NOT NULL DEFAULT 0,
        pdf INTEGER,
        body TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS versions_of_a_timeline ON versions (timeline, number);
    CREATE TABLE IF NOT EXISTS files (
        version INTEGER NOT NULL,
        path TEXT NOT NULL,
        file INTEGER NOT NULL,
        content INTEGER NOT NULL,
        PRIMARY KEY (version, path)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS files_with_a_content ON files (content);
    CREATE TABLE IF NOT EXISTS saves (
        timeline INTEGER NOT NULL,
        path TEXT NOT NULL,
        content INTEGER,
        is_gone INTEGER NOT NULL DEFAULT 0,
        next TEXT,
        body TEXT NOT NULL,
        PRIMARY KEY (timeline, path)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS originals (
        timeline INTEGER NOT NULL,
        path TEXT NOT NULL,
        content INTEGER NOT NULL,
        PRIMARY KEY (timeline, path)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS restores (
        number INTEGER PRIMARY KEY,
        timeline INTEGER NOT NULL,
        ended TEXT,
        body TEXT NOT NULL
    );
";

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("The version history cannot be read or written: {0}.")]
    Sql(#[from] rusqlite::Error),
    #[error("The version history is not readable: {0}.")]
    Json(#[from] serde_json::Error),
    #[error("The version history cannot be read or written: {0}.")]
    Io(#[from] io::Error),
    #[error("This version is no longer kept.")]
    NoVersion,
    #[error("The kept contents of {0} are missing or damaged.")]
    Damaged(String),
}

pub type Result<T> = std::result::Result<T, HistoryError>;

/// Who changed a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Author {
    You,
    Lemma,
    /// Another program.
    External,
    /// It was put back from an earlier version.
    Restored,
    Unknown,
}

impl Author {
    pub fn name(self) -> &'static str {
        match self {
            Self::You => "You",
            Self::Lemma => "Lemma",
            Self::External => "Another program",
            Self::Restored => "Restored",
            Self::Unknown => "Unknown",
        }
    }
}

/// What happened to a file since the version before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Happened {
    Added,
    Modified,
    Moved {
        from: String,
        #[serde(default)]
        modified: bool,
    },
    Deleted,
    /// It is there, and is not kept any more.
    LeftOut,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub happened: Happened,
    pub by: Vec<Author>,
}

/// Why there is a version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    /// The project as it was found.
    Original,
    #[default]
    Changed,
    Restored,
    /// It was given a name while the version before had one and nothing changed.
    Named,
}

/// The version that a restored one was taken from. It may be gone by now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub version: i64,
    pub made: u64,
    pub name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Body {
    reason: Reason,
    /// The main document, below the project.
    main: Option<String>,
    typesetting: Typesetting,
    changes: Vec<Change>,
    /// The requests to Lemma that changes came from.
    runs: Vec<String>,
    omitted: Vec<Omitted>,
    origin: Option<Origin>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub number: i64,
    /// In milliseconds since 1970.
    pub made: u64,
    pub name: Option<String>,
    /// It is what a restore replaced.
    pub is_before_restore: bool,
    /// Its pages were kept.
    pub has_pdf: bool,
    pub reason: Reason,
    pub main: Option<String>,
    pub typesetting: Typesetting,
    /// Since the version before.
    pub changes: Vec<Change>,
    pub runs: Vec<String>,
    /// Files that belong to it and are not in it.
    pub omitted: Vec<Omitted>,
    pub origin: Option<Origin>,
}

impl Version {
    /// Everyone who changed something since the version before.
    pub fn authors(&self) -> Vec<Author> {
        let mut authors: Vec<Author> = self.changes.iter().flat_map(|change| change.by.iter().copied()).collect();
        authors.sort();
        authors.dedup();
        authors
    }
}

/// A file of a version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub path: String,
    /// Tells a file from another one that had the same path before or later. It
    /// stays when the file is moved.
    file: i64,
    content: i64,
    pub hash: ContentHash,
    pub size: u64,
}

impl Kept {
    /// Whether it is another state of the same file, wherever that was.
    pub fn is_same_file(&self, other: &Self) -> bool {
        self.file != 0 && self.file == other.file
    }
}

/// The files of a version by their paths, however these are written.
pub type Tree = BTreeMap<String, Kept>;

/// One path is one file, whatever its letters look like to Windows.
pub fn fold(path: &str) -> String {
    let path = path.replace('\\', "/");
    if cfg!(windows) { path.to_lowercase() } else { path }
}

/// The versions of all projects.
pub struct History {
    folder: PathBuf,
    db: Mutex<Connection>,
    /// For tests. Zero is the clock of the system.
    clock: AtomicU64,
    /// Versions that something here still needs.
    in_use: Mutex<HashSet<i64>>,
    /// How much may be on disk before old versions go.
    ceiling: AtomicU64,
    /// The newest version of each timeline with its files.
    newest: Mutex<HashMap<i64, (i64, Arc<Tree>)>>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl History {
    /// Open it in the folder of the state.
    pub fn open(folder: &Path) -> Result<Arc<Self>> {
        crate::fence::check(folder)?;
        let db = Connection::open(folder.join("history.db"))?;
        db.busy_timeout(Duration::from_secs(5))?;
        // Only counts for a new file. What is taken away gives its room back.
        db.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // After a power failure the last points may be missing, never damaged.
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(SCHEMA)?;
        Ok(Arc::new(Self {
            folder: folder.to_path_buf(),
            db: Mutex::new(db),
            clock: AtomicU64::new(0),
            in_use: Mutex::default(),
            ceiling: AtomicU64::new(thin::CEILING),
            newest: Mutex::default(),
        }))
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        held(&self.db)
    }

    /// Now, in milliseconds since 1970.
    pub fn now(&self) -> u64 {
        match self.clock.load(Ordering::Relaxed) {
            0 => SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64),
            set => set,
        }
    }

    /// Let it be another time, for tests.
    pub fn set_clock(&self, now: u64) {
        self.clock.store(now, Ordering::Relaxed);
    }

    /// Keep a version for as long as something shows or uses it.
    pub fn hold(&self, version: i64) {
        held(&self.in_use).insert(version);
    }

    pub fn let_go(&self, version: i64) {
        held(&self.in_use).remove(&version);
    }

    /// The timeline of a project, which begins now if there was none.
    pub fn timeline(self: &Arc<Self>, root: &Path) -> Result<Timeline> {
        let root = std::path::absolute(root)?;
        let folder = folder_key(&root);
        let db = self.db();
        db.execute(
            "INSERT OR IGNORE INTO timelines (folder, path, began) VALUES (?1, ?2, ?3)",
            params![folder, root.to_string_lossy(), self.now()],
        )?;
        let number = db.query_row("SELECT number FROM timelines WHERE folder = ?1", [folder], |row| row.get(0))?;
        drop(db);
        Ok(Timeline::new(self.clone(), number, root))
    }

    /// The contents of a kept file, exactly as they were.
    pub fn bytes(&self, file: &Kept) -> Result<Vec<u8>> {
        self.unpack(file.content, &file.path)
    }

    fn unpack(&self, content: i64, name: &str) -> Result<Vec<u8>> {
        let damaged = || HistoryError::Damaged(name.to_owned());
        let query = "SELECT hash, size, packed FROM contents WHERE number = ?1";
        let row =
            |row: &rusqlite::Row| Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?, row.get::<_, Vec<u8>>(2)?));
        let (hash, size, packed) = self.db().query_row(query, [content], row).optional()?.ok_or_else(damaged)?;
        let mut bytes = Vec::new();
        // No more than it says, whatever is in there.
        ZlibDecoder::new(&packed[..]).take(size + 1).read_to_end(&mut bytes).map_err(|_| damaged())?;
        if ContentHash::of(&bytes).to_string() == hash { Ok(bytes) } else { Err(damaged()) }
    }
}

/// One folder is one project, however its path was written.
fn folder_key(root: &Path) -> String {
    let real = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let name = real.to_string_lossy();
    if cfg!(windows) { name.to_lowercase() } else { name.into_owned() }
}

/// Takes the write lock at once, so what is read stays true until the write.
fn begin(db: &mut Connection) -> Result<Transaction<'_>> {
    Ok(db.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

/// Contents ready to be stored, which takes the time.
pub(crate) struct Packed {
    hash: ContentHash,
    size: u64,
    packed: Vec<u8>,
}

impl Packed {
    pub(crate) fn of(bytes: &[u8]) -> io::Result<Self> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(4));
        encoder.write_all(bytes)?;
        Ok(Self { hash: ContentHash::of(bytes), size: bytes.len() as u64, packed: encoder.finish()? })
    }
}

fn stored(db: &Connection, hash: ContentHash) -> Result<Option<i64>> {
    let query = "SELECT number FROM contents WHERE hash = ?1";
    Ok(db.query_row(query, [hash.to_string()], |row| row.get(0)).optional()?)
}

/// Store contents, unless they are there.
fn store(db: &Connection, packed: &Packed) -> Result<i64> {
    if let Some(known) = stored(db, packed.hash)? {
        return Ok(known);
    }
    db.execute(
        "INSERT INTO contents (hash, size, packed) VALUES (?1, ?2, ?3)",
        params![packed.hash.to_string(), packed.size, packed.packed],
    )?;
    Ok(db.last_insert_rowid())
}

/// Take contents away if nothing refers to them any more.
fn release(db: &Connection, content: i64) -> Result<()> {
    db.execute(
        "DELETE FROM contents WHERE number = ?1
           AND NOT EXISTS (SELECT 1 FROM files WHERE content = ?1)
           AND NOT EXISTS (SELECT 1 FROM saves WHERE content = ?1)
           AND NOT EXISTS (SELECT 1 FROM originals WHERE content = ?1)
           AND NOT EXISTS (SELECT 1 FROM versions WHERE pdf = ?1)",
        [content],
    )?;
    Ok(())
}

/// The versions of one project.
pub struct Timeline {
    pub history: Arc<History>,
    pub(crate) number: i64,
    pub root: PathBuf,
    /// What the next version is typeset from. A process that does not know leaves
    /// it as it was.
    context: Mutex<Option<Context>>,
    /// What files were like when they were looked at last, so that they need not
    /// be read again.
    seen: Mutex<HashMap<String, policy::Seen>>,
    /// What was written here and could not be kept.
    unkept: Mutex<HashMap<String, (ContentHash, Vec<Author>)>>,
    /// Held while files are moved, deleted or put back, so that nobody takes that
    /// for the work of another program.
    arranging: Mutex<()>,
}

/// How the paper of a project is typeset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub main: Option<String>,
    pub typesetting: Typesetting,
}

const COLUMNS: &str = "number, made, name, before_restore, pdf IS NOT NULL, body";

fn read_version(row: &rusqlite::Row) -> rusqlite::Result<Result<Version>> {
    let body: String = row.get(5)?;
    let (number, made, name) = (row.get(0)?, row.get(1)?, row.get(2)?);
    let (is_before_restore, has_pdf) = (row.get(3)?, row.get(4)?);
    Ok(serde_json::from_str::<Body>(&body).map_err(HistoryError::from).map(|body| Version {
        number,
        made,
        name,
        is_before_restore,
        has_pdf,
        reason: body.reason,
        main: body.main,
        typesetting: body.typesetting,
        changes: body.changes,
        runs: body.runs,
        omitted: body.omitted,
        origin: body.origin,
    }))
}

fn tree_of(db: &Connection, version: i64) -> Result<Tree> {
    let query = "SELECT files.path, files.file, files.content, contents.hash, contents.size
                 FROM files LEFT JOIN contents ON contents.number = files.content WHERE files.version = ?1";
    let mut statement = db.prepare_cached(query)?;
    let mut rows = statement.query([version])?;
    let mut tree = Tree::new();
    while let Some(row) = rows.next()? {
        let path: String = row.get(0)?;
        let hash = row.get::<_, Option<String>>(3)?.and_then(|hash| ContentHash::try_from(hash).ok());
        let hash = hash.ok_or_else(|| HistoryError::Damaged(path.clone()))?;
        let kept = Kept { file: row.get(1)?, content: row.get(2)?, hash, size: row.get(4)?, path };
        tree.insert(fold(&kept.path), kept);
    }
    Ok(tree)
}

impl Timeline {
    fn new(history: Arc<History>, number: i64, root: PathBuf) -> Self {
        Self {
            history,
            number,
            root,
            context: Mutex::default(),
            seen: Mutex::default(),
            unkept: Mutex::default(),
            arranging: Mutex::default(),
        }
    }

    /// Say what the paper is typeset from.
    pub fn set_context(&self, context: Context) {
        held(&self.context).replace(context);
    }

    /// A path below the project as it is kept. Nothing if it is elsewhere.
    pub fn name(&self, path: &Path) -> Option<String> {
        let is_inside = crate::project::is_within(&self.root, path);
        is_inside
            .then(|| crate::project::relative(&self.root, path))
            .filter(|name| fold(name) != fold(&self.root.to_string_lossy()))
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.root.join(name.split('/').collect::<PathBuf>())
    }

    /// All versions, the newest first.
    pub fn versions(&self) -> Result<Vec<Version>> {
        let db = self.history.db();
        let query = format!("SELECT {COLUMNS} FROM versions WHERE timeline = ?1 ORDER BY number DESC");
        let mut statement = db.prepare(&query)?;
        statement.query_map([self.number], read_version)?.map(|version| version?).collect()
    }

    pub fn version(&self, number: i64) -> Result<Version> {
        let db = self.history.db();
        let query = format!("SELECT {COLUMNS} FROM versions WHERE timeline = ?1 AND number = ?2");
        db.query_row(&query, [self.number, number], read_version).optional()?.ok_or(HistoryError::NoVersion)?
    }

    /// The files of a version.
    pub fn tree(&self, version: i64) -> Result<Tree> {
        self.version(version)?;
        tree_of(&self.history.db(), version)
    }

    /// The pages that were kept with a version.
    pub fn pdf(&self, version: i64) -> Result<Option<Vec<u8>>> {
        let query = "SELECT pdf FROM versions WHERE timeline = ?1 AND number = ?2";
        let content: Option<Option<i64>> =
            self.history.db().query_row(query, [self.number, version], |row| row.get(0)).optional()?;
        let content = content.ok_or(HistoryError::NoVersion)?;
        content.map(|content| self.history.unpack(content, "the PDF")).transpose()
    }

    /// Give a version a name, which also keeps it. Without one it is kept like any
    /// other.
    pub fn set_name(&self, version: i64, name: Option<&str>) -> Result<()> {
        let name = name.map(str::trim).filter(|name| !name.is_empty());
        let query = "UPDATE versions SET name = ?3 WHERE timeline = ?1 AND number = ?2";
        match self.history.db().execute(query, params![self.number, version, name])? {
            0 => Err(HistoryError::NoVersion),
            _ => Ok(()),
        }
    }

    /// Keep the pages of a version with it.
    pub fn keep_pdf(&self, version: i64, pdf: &[u8]) -> Result<()> {
        let packed = Packed::of(pdf)?;
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        let content = store(&transaction, &packed)?;
        let query = "UPDATE versions SET pdf = ?3 WHERE timeline = ?1 AND number = ?2";
        if transaction.execute(query, params![self.number, version, content])? == 0 {
            return Err(HistoryError::NoVersion);
        }
        Ok(transaction.commit()?)
    }

    fn newest_number(&self, db: &Connection) -> Result<Option<i64>> {
        Ok(db.query_row("SELECT MAX(number) FROM versions WHERE timeline = ?1", [self.number], |row| row.get(0))?)
    }

    /// The newest version with its files, if the project has one yet.
    fn newest(&self, db: &Connection) -> Result<Option<(i64, Arc<Tree>)>> {
        let Some(number) = self.newest_number(db)? else { return Ok(None) };
        let mut newest = held(&self.history.newest);
        if let Some(known) = newest.get(&self.number).filter(|(known, _)| *known == number) {
            return Ok(Some(known.clone()));
        }
        let tree = Arc::new(tree_of(db, number)?);
        newest.insert(self.number, (number, tree.clone()));
        Ok(Some((number, tree)))
    }

    /// Whether the project was gone through once, so that there is a first
    /// version to go back to.
    pub fn is_complete(&self) -> Result<bool> {
        Ok(self.newest_number(&self.history.db())?.is_some())
    }
}
