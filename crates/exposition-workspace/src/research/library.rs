//! Which PDF a citation stands for, and what a researcher marked in it.
//!
//! This is in a file of its own beside the version history. It is the only place
//! where a note is, so nothing that is kept to be fast shares it, and nothing here is
//! taken away to save room. A PDF is never written, and nothing is put beside it.
//!
//! Four things are told apart: the entry of a bibliography, the work it was about when
//! it was linked, the file on this computer, and the bytes that a mark was made in. A
//! mark says where it is only for bytes it was seen in. For others there is its quote.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::files::ContentHash;
use crate::history::fold;

/// What was removed can be brought back for so long, in milliseconds.
const KEPT: u64 = 24 * 60 * 60 * 1000;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS projects (
        number INTEGER PRIMARY KEY AUTOINCREMENT,
        folder TEXT NOT NULL UNIQUE,
        path TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS papers (
        number INTEGER PRIMARY KEY AUTOINCREMENT,
        project INTEGER NOT NULL,
        file TEXT NOT NULL,
        path TEXT NOT NULL,
        hash TEXT NOT NULL,
        UNIQUE (project, file)
    );
    CREATE INDEX IF NOT EXISTS papers_with_a_hash ON papers (hash);
    CREATE TABLE IF NOT EXISTS citations (
        project INTEGER NOT NULL,
        bibliography TEXT NOT NULL,
        key TEXT NOT NULL,
        paper INTEGER NOT NULL,
        about TEXT NOT NULL,
        PRIMARY KEY (project, bibliography, key)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS marks (
        number INTEGER PRIMARY KEY AUTOINCREMENT,
        paper INTEGER NOT NULL,
        kind TEXT NOT NULL,
        note TEXT NOT NULL,
        made INTEGER NOT NULL,
        changed INTEGER NOT NULL,
        revision INTEGER NOT NULL DEFAULT 1,
        is_gone INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS marks_of_a_paper ON marks (paper, number);
    CREATE TABLE IF NOT EXISTS anchors (
        mark INTEGER NOT NULL,
        hash TEXT NOT NULL,
        made INTEGER NOT NULL,
        body TEXT NOT NULL,
        PRIMARY KEY (mark, hash)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS settled (folder TEXT PRIMARY KEY) WITHOUT ROWID;
";

/// Whether a paper is known by the bytes `?2`: those it was confirmed to be, or those
/// that something was marked in.
const KNOWN_BY: &str = "(papers.hash = ?2 OR EXISTS (SELECT 1 FROM marks JOIN anchors ON anchors.mark = marks.number
    WHERE marks.paper = papers.number AND marks.is_gone = 0 AND anchors.hash = ?2))";

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("The notes on papers cannot be read or written: {0}.")]
    Sql(#[from] rusqlite::Error),
    #[error("The notes on papers are not readable: {0}.")]
    Json(#[from] serde_json::Error),
    #[error("The notes on papers cannot be read or written: {0}.")]
    Io(#[from] std::io::Error),
    #[error("This was changed in another window.")]
    Changed,
    #[error("This is no longer there.")]
    Gone,
    #[error("These are not the same PDF.")]
    Differs,
}

pub type Result<T> = std::result::Result<T, LibraryError>;

/// The project that notes belong to, or none for a PDF that is read by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope(Option<PathBuf>);

/// A PDF on this computer, as one project knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paper {
    pub number: i64,
    pub path: PathBuf,
    /// Its bytes when it was last confirmed to be the paper that is meant.
    pub hash: ContentHash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    /// Marked text.
    Passage,
    /// A page, or a height on it. It needs no text.
    Page,
}

impl MarkKind {
    fn name(self) -> &'static str {
        match self {
            Self::Passage => "passage",
            Self::Page => "page",
        }
    }
}

/// The part of a mark that is on one page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub page: usize,
    /// The first glyph and the one after the last.
    pub from: usize,
    pub to: usize,
    /// In points from the top left corner, as left, top, right and bottom.
    pub rects: Vec<[f64; 4]>,
}

/// Where a mark is in certain bytes, and what is written there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub parts: Vec<Part>,
    /// As a researcher reads it.
    pub quote: String,
    /// The same as it is compared, and what is before and after it on its pages. The
    /// letters are those of `reader::anchor` in the desktop.
    #[serde(default)]
    pub letters: String,
    pub before: String,
    pub after: String,
}

impl Anchor {
    /// A place on a page, whether it has text or not.
    pub fn of_page(page: usize, y: f64) -> Self {
        let part = Part { page, from: 0, to: 0, rects: vec![[0.0, y, 0.0, y]] };
        Self { parts: vec![part], ..Self::default() }
    }

    pub fn page(&self) -> usize {
        self.parts.first().map_or(0, |part| part.page)
    }

    /// How far down its page it begins.
    pub fn top(&self) -> f64 {
        let tops = self.parts.first().into_iter().flat_map(|part| &part.rects).map(|rect| rect[1]);
        tops.reduce(f64::min).unwrap_or(0.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub number: i64,
    pub kind: MarkKind,
    pub note: String,
    pub made: u64,
    pub changed: u64,
    /// Grows with every change. Who writes says which one was read.
    pub revision: i64,
    /// For each state of the PDF it was seen in, the first one first.
    pub anchors: Vec<(ContentHash, Anchor)>,
}

impl Mark {
    /// Where it is in these bytes, if that is known.
    pub fn anchor(&self, hash: ContentHash) -> Option<&Anchor> {
        self.anchors.iter().find(|(seen, _)| *seen == hash).map(|(_, anchor)| anchor)
    }

    /// The words that it was put on last. In a version that has not been looked at, these
    /// are the ones to look for.
    pub fn latest(&self) -> Option<&Anchor> {
        self.anchors.last().map(|(_, anchor)| anchor)
    }
}

/// What an entry was about when a PDF was linked to it. A key can be given to
/// another work later.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub title: String,
    pub doi: String,
    pub eprint: String,
}

fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

impl About {
    /// Whether both are about one work, as far as they say.
    pub fn is_same_work(&self, other: &Self) -> bool {
        let both = |one: &str, other: &str| !one.is_empty() && !other.is_empty();
        if both(&self.doi, &other.doi) {
            return self.doi.eq_ignore_ascii_case(&other.doi);
        }
        if both(&self.eprint, &other.eprint) {
            return self.eprint.eq_ignore_ascii_case(&other.eprint);
        }
        let (one, two) = (letters(&self.title), letters(&other.title));
        one == two || !both(&one, &two)
    }

    /// Whether both say so much that it is certain that they are about one work.
    pub fn is_surely(&self, other: &Self) -> bool {
        let told = [(&self.doi, &other.doi), (&self.eprint, &other.eprint), (&self.title, &other.title)];
        told.iter().any(|(one, two)| !one.is_empty() && !two.is_empty()) && self.is_same_work(other)
    }
}

/// An entry of a bibliography in a project.
#[derive(Clone, Copy, Debug)]
pub struct Cited<'a> {
    pub bibliography: &'a Path,
    pub key: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub paper: Paper,
    pub about: About,
}

/// A path that is one for one file, whatever way leads to it. The file need not be
/// there.
fn real(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let found = path.ancestors().find_map(|part| Some((part, std::fs::canonicalize(part).ok()?)));
    match found {
        Some((part, real)) => path.strip_prefix(part).map_or_else(
            |_| real.clone(),
            |rest| if rest.as_os_str().is_empty() { real.clone() } else { real.join(rest) },
        ),
        None => path,
    }
}

fn key_of(path: &Path) -> String {
    fold(&real(path).to_string_lossy())
}

impl Scope {
    pub fn project(root: &Path) -> Self {
        Self(Some(root.to_path_buf()))
    }

    pub(crate) fn folder(&self) -> String {
        self.0.as_deref().map(key_of).unwrap_or_default()
    }

    /// How a file is written down, for comparing and for reading. In a project it is
    /// from its folder, so that this may be moved.
    pub(crate) fn name(&self, path: &Path) -> (String, String) {
        if let Some(root) = &self.0 {
            let (root, path) = (real(root), real(path));
            let (folded, inside) = (fold(&root.to_string_lossy()), path.to_string_lossy().replace('\\', "/"));
            let rest = fold(&inside).strip_prefix(&folded).and_then(|rest| Some(rest.strip_prefix('/')?.to_owned()));
            if let Some(rest) = rest {
                let kept: Vec<_> = path.components().skip(root.components().count()).collect();
                let kept = kept.iter().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>();
                return (rest, kept.join("/"));
            }
        }
        let shown = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        (key_of(path), shown.to_string_lossy().into_owned())
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        match &self.0 {
            // An absolute one stays what it is.
            Some(root) => name.split('/').fold(root.clone(), |path, part| path.join(part)),
            None => PathBuf::from(name),
        }
    }
}

/// A project with notes whose folder is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lost {
    pub root: PathBuf,
    /// Those of its papers that were inside it, from its folder.
    pub papers: Vec<(PathBuf, ContentHash)>,
    /// The entries that stood for a PDF: the bibliography from its folder, the key and what
    /// it was about.
    pub cited: Vec<(PathBuf, String, About)>,
}

pub struct Library {
    db: Mutex<Connection>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

fn hash_of(text: String) -> rusqlite::Result<ContentHash> {
    ContentHash::try_from(text).map_err(|_| rusqlite::Error::InvalidQuery)
}

fn begin(db: &mut Connection) -> Result<Transaction<'_>> {
    Ok(db.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

fn project_of(db: &Connection, scope: &Scope) -> Result<Option<i64>> {
    let query = "SELECT number FROM projects WHERE folder = ?1";
    Ok(db.query_row(query, [scope.folder()], |row| row.get(0)).optional()?)
}

fn project_for(db: &Connection, scope: &Scope) -> Result<i64> {
    let path = scope.0.as_deref().map(|root| root.to_string_lossy().into_owned()).unwrap_or_default();
    db.execute("INSERT OR IGNORE INTO projects (folder, path) VALUES (?1, ?2)", params![scope.folder(), path])?;
    project_of(db, scope)?.ok_or(LibraryError::Gone)
}

fn paper_in(scope: &Scope, row: &Row) -> rusqlite::Result<Paper> {
    let path: String = row.get("path")?;
    Ok(Paper { number: row.get("number")?, path: scope.path(&path), hash: hash_of(row.get("hash")?)? })
}

fn paper_at(db: &Connection, scope: &Scope, project: i64, path: &Path) -> Result<Option<Paper>> {
    let query = "SELECT number, path, hash FROM papers WHERE project = ?1 AND file = ?2";
    Ok(db.query_row(query, params![project, scope.name(path).0], |row| paper_in(scope, row)).optional()?)
}

fn paper_for(db: &Connection, scope: &Scope, path: &Path, hash: ContentHash) -> Result<Paper> {
    let project = project_for(db, scope)?;
    let (file, shown) = scope.name(path);
    db.execute(
        "INSERT OR IGNORE INTO papers (project, file, path, hash) VALUES (?1, ?2, ?3, ?4)",
        params![project, file, shown, hash.to_string()],
    )?;
    paper_at(db, scope, project, path)?.ok_or(LibraryError::Gone)
}

fn mark_at(db: &Connection, number: i64) -> Result<Mark> {
    let query = "SELECT number, kind, note, made, changed, revision FROM marks WHERE number = ?1 AND is_gone = 0";
    let mark = db.query_row(query, [number], mark_in).optional()?;
    with_anchors(db, mark.ok_or(LibraryError::Gone)?)
}

fn mark_in(row: &Row) -> rusqlite::Result<Mark> {
    let kind: String = row.get("kind")?;
    Ok(Mark {
        number: row.get("number")?,
        kind: if kind == "page" { MarkKind::Page } else { MarkKind::Passage },
        note: row.get("note")?,
        made: row.get("made")?,
        changed: row.get("changed")?,
        revision: row.get("revision")?,
        anchors: Vec::new(),
    })
}

fn with_anchors(db: &Connection, mut mark: Mark) -> Result<Mark> {
    let mut query = db.prepare_cached("SELECT hash, body FROM anchors WHERE mark = ?1 ORDER BY made, hash")?;
    let rows = query.query_map([mark.number], |row| Ok((hash_of(row.get(0)?)?, row.get::<_, String>(1)?)))?;
    for row in rows {
        let (hash, body) = row?;
        mark.anchors.push((hash, serde_json::from_str(&body)?));
    }
    Ok(mark)
}

/// Whether a change was made. If not, someone else was there first.
fn is_done(db: &Connection, number: i64, changed: usize) -> Result<()> {
    if changed > 0 {
        return Ok(());
    }
    mark_at(db, number)?;
    Err(LibraryError::Changed)
}

impl Library {
    /// Open it in the folder of the state.
    pub fn open(folder: &Path) -> Result<Arc<Self>> {
        crate::fence::check(folder)?;
        let db = Connection::open(folder.join("references.db"))?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // A note that was said to be saved is there after a power failure too.
        db.pragma_update(None, "synchronous", "FULL")?;
        db.execute_batch(SCHEMA)?;
        let old = now().saturating_sub(KEPT);
        db.execute("DELETE FROM marks WHERE is_gone = 1 AND changed < ?1", [old])?;
        db.execute("DELETE FROM anchors WHERE mark NOT IN (SELECT number FROM marks)", [])?;
        Ok(Arc::new(Self { db: Mutex::new(db) }))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // Papers

    /// What is known of a PDF in a project. Asking writes nothing.
    pub fn paper(&self, scope: &Scope, path: &Path) -> Result<Option<Paper>> {
        let db = self.db();
        project_of(&db, scope)?.map_or(Ok(None), |project| paper_at(&db, scope, project, path))
    }

    /// PDFs with these bytes that are no longer where they were. One of them may have
    /// been moved here. A copy of one that is still there is another paper.
    pub fn missing(&self, scope: &Scope, hash: ContentHash) -> Result<Vec<Paper>> {
        let known = {
            let db = self.db();
            let Some(project) = project_of(&db, scope)? else { return Ok(Vec::new()) };
            let query = format!("SELECT number, path, hash FROM papers WHERE project = ?1 AND {KNOWN_BY}");
            let mut query = db.prepare(&query)?;
            let known = query.query_map(params![project, hash.to_string()], |row| paper_in(scope, row))?;
            known.collect::<rusqlite::Result<Vec<_>>>()?
        };
        // A drive may be slow to answer, and nothing else should wait for it.
        Ok(known.into_iter().filter(|paper| !paper.path.exists()).collect())
    }

    /// Say where a PDF is now. The bytes there have to be ones it is known by. What is
    /// noted about a paper that is known there already stays, and this joins it.
    pub fn reconnect(&self, scope: &Scope, number: i64, path: &Path, hash: ContentHash) -> Result<Paper> {
        let mut db = self.db();
        let tx = begin(&mut db)?;
        let is_known = format!("SELECT {KNOWN_BY} FROM papers WHERE number = ?1");
        let is_known = tx.query_row(&is_known, params![number, hash.to_string()], |row| row.get::<_, bool>(0));
        if !is_known.optional()?.ok_or(LibraryError::Gone)? {
            return Err(LibraryError::Differs);
        }
        place(&tx, scope, number, path, Some(hash))?;
        let project = project_for(&tx, scope)?;
        let paper = paper_at(&tx, scope, project, path)?.ok_or(LibraryError::Gone)?;
        tx.commit()?;
        Ok(paper)
    }

    /// A PDF was moved here, so it is certain that it is the same.
    pub fn moved(&self, scope: &Scope, from: &Path, to: &Path) -> Result<()> {
        let mut db = self.db();
        let tx = begin(&mut db)?;
        let Some(project) = project_of(&tx, scope)? else { return Ok(()) };
        let (old, new) = (scope.name(from).0, scope.name(to));
        let below = format!("{old}/");
        let papers = {
            let mut query = tx.prepare("SELECT number, file, path, hash FROM papers WHERE project = ?1")?;
            let row = |row: &Row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, hash_of(row.get(3)?)?))
            };
            query.query_map([project], row)?.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (number, file, path, hash) in papers {
            if file == old {
                place(&tx, scope, number, to, Some(hash))?;
            } else if file.starts_with(&below) {
                // The end of a path has as many parts, whatever its letters are.
                let parts: Vec<&str> = path.split('/').collect();
                let kept = file[below.len()..].split('/').count();
                let inside =
                    parts[parts.len().saturating_sub(kept)..].iter().fold(to.to_path_buf(), |to, part| to.join(part));
                place(&tx, scope, number, &inside, Some(hash))?;
            }
        }
        // A bibliography, or the folder it is in.
        let books = {
            let mut query = tx.prepare("SELECT DISTINCT bibliography FROM citations WHERE project = ?1")?;
            query.query_map([project], |row| row.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for book in books {
            let rest = if book == old { Some("") } else { book.strip_prefix(&below).map(|_| &book[old.len()..]) };
            let Some(rest) = rest else { continue };
            tx.execute(
                "UPDATE OR REPLACE citations SET bibliography = ?3 WHERE project = ?1 AND bibliography = ?2",
                params![project, book, format!("{}{rest}", new.0)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The folder of a project is now another one. If something is noted there already,
    /// both are kept together. An entry that is linked there stays as it is.
    pub fn project_moved(&self, from: &Path, to: &Path) -> Result<()> {
        let (old, new) = (Scope::project(from), Scope::project(to));
        if old.folder() == new.folder() {
            return Ok(());
        }
        let mut db = self.db();
        let tx = begin(&mut db)?;
        let Some(project) = project_of(&tx, &old)? else { return Ok(()) };
        if let Some(there) = project_of(&tx, &new)? {
            let papers = {
                let mut query = tx.prepare("SELECT number, path, hash FROM papers WHERE project = ?1")?;
                // From the new folder, if they were inside the old one.
                query.query_map([project], |row| paper_in(&new, row))?.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for paper in papers {
                place(&tx, &new, paper.number, &paper.path, None)?;
            }
            tx.execute("UPDATE OR IGNORE citations SET project = ?2 WHERE project = ?1", [project, there])?;
            tx.execute("DELETE FROM citations WHERE project = ?1", [project])?;
            tx.execute("DELETE FROM projects WHERE number = ?1", [project])?;
        } else {
            let change = "UPDATE projects SET folder = ?2, path = ?3 WHERE number = ?1";
            tx.execute(change, params![project, new.folder(), to.to_string_lossy()])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Whether the researcher said that this is a project of its own.
    pub fn is_settled(&self, scope: &Scope) -> Result<bool> {
        let query = "SELECT EXISTS (SELECT 1 FROM settled WHERE folder = ?1)";
        Ok(self.db().query_row(query, [scope.folder()], |row| row.get(0))?)
    }

    /// This is a project of its own, whatever other projects are gone.
    pub fn settle(&self, scope: &Scope) -> Result<()> {
        self.db().execute("INSERT OR IGNORE INTO settled (folder) VALUES (?1)", [scope.folder()])?;
        Ok(())
    }

    /// Projects with notes whose folders are gone. One of them may have been renamed outside
    /// of the application.
    pub fn lost_projects(&self) -> Result<Vec<Lost>> {
        let all = {
            let db = self.db();
            let mut query = db.prepare("SELECT number, path FROM projects WHERE folder != ''")?;
            let rows = query.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
            let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            let known = |(number, path): (i64, String)| {
                let mut query = db.prepare_cached("SELECT path, hash FROM papers WHERE project = ?1")?;
                let papers = query.query_map([number], |row| Ok((row.get::<_, String>(0)?, hash_of(row.get(1)?)?)))?;
                let papers = papers.collect::<rusqlite::Result<Vec<_>>>()?.into_iter();
                let papers = papers.map(|(path, hash)| (PathBuf::from(path), hash));
                let mut query =
                    db.prepare_cached("SELECT bibliography, key, about FROM citations WHERE project = ?1")?;
                let cited = query.query_map([number], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
                let cited = cited.collect::<rusqlite::Result<Vec<(String, String, String)>>>()?.into_iter();
                let cited =
                    cited.map(|(book, key, about)| Ok((PathBuf::from(book), key, serde_json::from_str(&about)?)));
                let root = PathBuf::from(path);
                let papers = papers.filter(|(path, _)| !path.is_absolute()).collect();
                Ok(Lost { root, papers, cited: cited.collect::<Result<_>>()? })
            };
            rows.into_iter().map(known).collect::<Result<Vec<_>>>()?
        };
        // A drive may be slow to answer, and nothing else should wait for it.
        Ok(all.into_iter().filter(|lost| !lost.root.exists()).collect())
    }

    // Citations

    /// Let an entry stand for a PDF, in place of any other it stood for.
    pub fn link(&self, scope: &Scope, cited: Cited, path: &Path, hash: ContentHash, about: &About) -> Result<Paper> {
        let mut db = self.db();
        let tx = begin(&mut db)?;
        let paper = Paper { hash, ..paper_for(&tx, scope, path, hash)? };
        // Who links these bytes says that they are the paper.
        tx.execute("UPDATE papers SET hash = ?2 WHERE number = ?1", params![paper.number, hash.to_string()])?;
        let project = project_for(&tx, scope)?;
        tx.execute(
            "INSERT OR REPLACE INTO citations (project, bibliography, key, paper, about) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project, scope.name(cited.bibliography).0, cited.key, paper.number, serde_json::to_string(about)?],
        )?;
        tx.commit()?;
        Ok(paper)
    }

    pub fn linked(&self, scope: &Scope, cited: Cited) -> Result<Option<Link>> {
        let db = self.db();
        let Some(project) = project_of(&db, scope)? else { return Ok(None) };
        let query = "SELECT number, path, hash, about FROM citations JOIN papers ON papers.number = citations.paper
            WHERE citations.project = ?1 AND bibliography = ?2 AND key = ?3";
        let row = |row: &Row| Ok((paper_in(scope, row)?, row.get::<_, String>("about")?));
        let key = params![project, scope.name(cited.bibliography).0, cited.key];
        let Some((paper, about)) = db.query_row(query, key, row).optional()? else { return Ok(None) };
        Ok(Some(Link { paper, about: serde_json::from_str(&about)? }))
    }

    /// Every entry of a project that stands for a PDF: its key, the PDF and what it was about.
    pub fn citations(&self, scope: &Scope) -> Result<Vec<(String, Link)>> {
        let db = self.db();
        let Some(project) = project_of(&db, scope)? else { return Ok(Vec::new()) };
        let query =
            "SELECT key, number, path, hash, about FROM citations JOIN papers ON papers.number = citations.paper
            WHERE citations.project = ?1 ORDER BY key";
        let row = |row: &Row| Ok((row.get::<_, String>("key")?, paper_in(scope, row)?, row.get::<_, String>("about")?));
        let rows = db.prepare(query)?.query_map([project], row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(key, paper, about)| Ok((key, Link { paper, about: serde_json::from_str(&about)? })))
            .collect()
    }

    /// The entry no longer stands for a PDF. What is noted in that stays.
    pub fn unlink(&self, scope: &Scope, cited: Cited) -> Result<()> {
        let db = self.db();
        let Some(project) = project_of(&db, scope)? else { return Ok(()) };
        let key = params![project, scope.name(cited.bibliography).0, cited.key];
        db.execute("DELETE FROM citations WHERE project = ?1 AND bibliography = ?2 AND key = ?3", key)?;
        Ok(())
    }

    /// The researcher says that these bytes are the paper now.
    pub fn confirm(&self, number: i64, hash: ContentHash) -> Result<()> {
        let done =
            self.db().execute("UPDATE papers SET hash = ?2 WHERE number = ?1", params![number, hash.to_string()])?;
        if done > 0 { Ok(()) } else { Err(LibraryError::Gone) }
    }

    // Marks

    pub fn mark(&self, number: i64) -> Result<Mark> {
        mark_at(&self.db(), number)
    }

    pub fn marks(&self, paper: i64) -> Result<Vec<Mark>> {
        let db = self.db();
        let query = "SELECT number, kind, note, made, changed, revision FROM marks
            WHERE paper = ?1 AND is_gone = 0 ORDER BY number";
        let mut query = db.prepare_cached(query)?;
        let marks = query.query_map([paper], mark_in)?.collect::<rusqlite::Result<Vec<_>>>()?;
        marks.into_iter().map(|mark| with_anchors(&db, mark)).collect()
    }

    /// Mark something in a PDF with these bytes.
    pub fn add(
        &self,
        scope: &Scope,
        (path, hash): (&Path, ContentHash),
        kind: MarkKind,
        anchor: &Anchor,
        note: &str,
    ) -> Result<(Paper, Mark)> {
        let mut db = self.db();
        let tx = begin(&mut db)?;
        let paper = paper_for(&tx, scope, path, hash)?;
        let now = now();
        tx.execute(
            "INSERT INTO marks (paper, kind, note, made, changed) VALUES (?1, ?2, ?3, ?4, ?4)",
            params![paper.number, kind.name(), note, now],
        )?;
        let number = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO anchors (mark, hash, made, body) VALUES (?1, ?2, ?3, ?4)",
            params![number, hash.to_string(), now, serde_json::to_string(anchor)?],
        )?;
        let mark = mark_at(&tx, number)?;
        tx.commit()?;
        Ok((paper, mark))
    }

    /// Write a note over the one that was read. If it was changed since then, nothing
    /// is written.
    pub fn write_note(&self, number: i64, revision: i64, note: &str) -> Result<Mark> {
        let mut db = self.db();
        let tx = begin(&mut db)?;
        let done = tx.execute(
            "UPDATE marks SET note = ?3, changed = ?4, revision = revision + 1
                WHERE number = ?1 AND revision = ?2 AND is_gone = 0",
            params![number, revision, note, now()],
        )?;
        is_done(&tx, number, done)?;
        let mark = mark_at(&tx, number)?;
        tx.commit()?;
        Ok(mark)
    }

    /// The researcher says where the mark is in these bytes. What it was made in stays
    /// written down.
    pub fn attach(&self, number: i64, revision: i64, hash: ContentHash, anchor: &Anchor) -> Result<Mark> {
        let mut db = self.db();
        let tx = begin(&mut db)?;
        let now = now();
        let done = tx.execute(
            "UPDATE marks SET changed = ?3, revision = revision + 1 WHERE number = ?1 AND revision = ?2 AND is_gone = 0",
            params![number, revision, now],
        )?;
        is_done(&tx, number, done)?;
        tx.execute(
            "INSERT INTO anchors (mark, hash, made, body) VALUES (?1, ?2, ?3, ?4)
                ON CONFLICT (mark, hash) DO UPDATE SET body = excluded.body",
            params![number, hash.to_string(), now, serde_json::to_string(anchor)?],
        )?;
        let mark = mark_at(&tx, number)?;
        tx.commit()?;
        Ok(mark)
    }

    /// Take a mark away, unless it was changed since it was read.
    pub fn remove(&self, number: i64, revision: i64) -> Result<()> {
        let mut db = self.db();
        let tx = begin(&mut db)?;
        let done = tx.execute(
            "UPDATE marks SET is_gone = 1, changed = ?3, revision = revision + 1
                WHERE number = ?1 AND revision = ?2 AND is_gone = 0",
            params![number, revision, now()],
        )?;
        is_done(&tx, number, done)?;
        tx.commit()?;
        Ok(())
    }

    /// Bring back what was taken away.
    pub fn bring_back(&self, number: i64) -> Result<Mark> {
        let mut db = self.db();
        let tx = begin(&mut db)?;
        let change = "UPDATE marks SET is_gone = 0, changed = ?2, revision = revision + 1 WHERE number = ?1";
        tx.execute(change, params![number, now()])?;
        let mark = mark_at(&tx, number)?;
        tx.commit()?;
        Ok(mark)
    }
}

/// Let a paper be at another path. One that is there already takes what is noted, and
/// is known by these bytes then, if they are given.
fn place(tx: &Transaction, scope: &Scope, number: i64, path: &Path, hash: Option<ContentHash>) -> Result<()> {
    let project = project_for(tx, scope)?;
    let (file, shown) = scope.name(path);
    match paper_at(tx, scope, project, path)? {
        Some(there) if there.number != number => {
            tx.execute("UPDATE marks SET paper = ?2 WHERE paper = ?1", [number, there.number])?;
            tx.execute("UPDATE citations SET paper = ?2 WHERE paper = ?1", [number, there.number])?;
            tx.execute("DELETE FROM papers WHERE number = ?1", [number])?;
            let change = "UPDATE papers SET hash = ?2 WHERE number = ?1";
            tx.execute(change, params![there.number, hash.unwrap_or(there.hash).to_string()])?;
        }
        _ => {
            let change = "UPDATE papers SET project = ?2, file = ?3, path = ?4 WHERE number = ?1";
            tx.execute(change, params![number, project, file, shown])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Desk {
        folder: tempfile::TempDir,
        library: Arc<Library>,
        scope: Scope,
    }

    const OLD: &[u8] = b"%PDF old";
    const NEW: &[u8] = b"%PDF new";

    impl Desk {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            for part in ["state", "project/papers", "elsewhere"] {
                std::fs::create_dir_all(folder.path().join(part)).unwrap();
            }
            let library = Library::open(&folder.path().join("state")).unwrap();
            let scope = Scope::project(&folder.path().join("project"));
            Self { library, scope, folder }
        }

        fn path(&self, name: &str) -> PathBuf {
            name.split('/').fold(self.folder.path().to_path_buf(), |path, part| path.join(part))
        }

        fn pdf(&self, name: &str) -> PathBuf {
            std::fs::write(self.path(name), OLD).unwrap();
            self.path(name)
        }

        fn mark(&self, path: &Path, note: &str) -> (Paper, Mark) {
            let rects = vec![[10.0, 20.5, 30.0, 40.0]];
            let parts = vec![Part { page: 2, from: 5, to: 9, rects }];
            let (quote, letters) = ("Let x ∈ X".to_owned(), "Let x∈X".to_owned());
            let anchor = Anchor { parts, quote, letters, before: "Proof.".into(), after: "then".into() };
            self.library.add(&self.scope, (path, ContentHash::of(OLD)), MarkKind::Passage, &anchor, note).unwrap()
        }

        fn notes(&self, path: &Path) -> Vec<String> {
            let paper = self.library.paper(&self.scope, path).unwrap();
            let marks = paper.map(|paper| self.library.marks(paper.number).unwrap()).unwrap_or_default();
            marks.into_iter().map(|mark| mark.note).collect()
        }

        fn again(&mut self) {
            self.library = Library::open(&self.path("state")).unwrap();
        }
    }

    #[test]
    fn a_note_is_there_after_a_restart_with_all_that_was_marked() {
        let mut desk = Desk::new();
        let path = desk.pdf("project/papers/gauss.pdf");
        assert_eq!(desk.library.paper(&desk.scope, &path).unwrap(), None);
        let (paper, mark) = desk.mark(&path, "Here x is fixed.\nWhy?");
        desk.again();
        // Other letters lead to the same file on Windows.
        let same = if cfg!(windows) { desk.path("Project/Papers/GAUSS.pdf") } else { path.clone() };
        assert_eq!(desk.library.paper(&desk.scope, &same).unwrap().unwrap().number, paper.number);
        assert_eq!(desk.library.marks(paper.number).unwrap(), std::slice::from_ref(&mark));
        assert_eq!(mark.anchor(ContentHash::of(OLD)).unwrap().quote, "Let x ∈ X");
        assert_eq!(mark.anchor(ContentHash::of(NEW)), None);
        assert_eq!(std::fs::read(&path).unwrap(), OLD);
    }

    #[test]
    fn projects_and_reading_by_itself_have_their_own_notes() {
        let desk = Desk::new();
        let path = desk.pdf("elsewhere/shared.pdf");
        desk.mark(&path, "For this project");
        for other in [Scope::default(), Scope::project(&desk.path("elsewhere"))] {
            assert_eq!(desk.library.paper(&other, &path).unwrap(), None);
            assert_eq!(desk.library.missing(&other, ContentHash::of(OLD)).unwrap(), []);
        }
    }

    #[test]
    fn who_writes_over_what_was_not_read_is_told() {
        let desk = Desk::new();
        let (paper, mark) = desk.mark(&desk.pdf("project/a.pdf"), "");
        let other = Library::open(&desk.path("state")).unwrap();
        let newer = other.write_note(mark.number, mark.revision, "From the other window").unwrap();
        let late = desk.library.write_note(mark.number, mark.revision, "Late");
        assert!(matches!(late, Err(LibraryError::Changed)));
        assert!(matches!(desk.library.remove(mark.number, mark.revision), Err(LibraryError::Changed)));
        let attached = desk.library.attach(mark.number, mark.revision, ContentHash::of(NEW), &Anchor::default());
        assert!(matches!(attached, Err(LibraryError::Changed)));
        assert_eq!(desk.library.marks(paper.number).unwrap(), std::slice::from_ref(&newer));
        other.remove(newer.number, newer.revision).unwrap();
        assert!(matches!(desk.library.write_note(mark.number, 3, "Late"), Err(LibraryError::Gone)));
        assert_eq!(desk.library.marks(paper.number).unwrap(), []);
        assert_eq!(desk.library.bring_back(mark.number).unwrap().note, "From the other window");
    }

    #[test]
    fn a_mark_that_is_attached_again_keeps_where_it_was() {
        let desk = Desk::new();
        let (_, mark) = desk.mark(&desk.pdf("project/a.pdf"), "n");
        let moved = Anchor { quote: "Let y ∈ Y".into(), ..Anchor::of_page(7, 12.0) };
        // Of two that are made in one moment, none is the later one.
        std::thread::sleep(Duration::from_millis(2));
        let mark = desk.library.attach(mark.number, mark.revision, ContentHash::of(NEW), &moved).unwrap();
        assert_eq!(mark.latest(), Some(&moved));
        assert_eq!(mark.anchor(ContentHash::of(NEW)), Some(&moved));
        assert_eq!((moved.page(), moved.top()), (7, 12.0));
        assert_eq!(mark.anchor(ContentHash::of(OLD)).unwrap().top(), 20.5);
    }

    #[test]
    fn a_citation_leads_to_its_paper_and_an_other_key_does_not() {
        let desk = Desk::new();
        let (path, book) = (desk.pdf("project/papers/n.pdf"), desk.path("project/refs.bib"));
        let cited = |key| Cited { bibliography: &book, key };
        let about =
            About { title: "Equilibrium points".into(), doi: "10.1073/pnas.36.1.48".into(), ..About::default() };
        assert_eq!(desk.library.linked(&desk.scope, cited("Nash")).unwrap(), None);
        let paper = desk.library.link(&desk.scope, cited("Nash"), &path, ContentHash::of(OLD), &about).unwrap();
        let link = desk.library.linked(&desk.scope, cited("Nash")).unwrap().unwrap();
        assert_eq!((link.paper.number, link.about.clone()), (paper.number, about));
        assert_eq!(link.paper.path, path);
        assert_eq!(desk.library.linked(&desk.scope, cited("nash")).unwrap(), None);
        // Two keys may stand for one paper. What is noted is there for both.
        desk.library.link(&desk.scope, cited("Nash50"), &path, ContentHash::of(OLD), &link.about).unwrap();
        assert_eq!(desk.library.linked(&desk.scope, cited("Nash50")).unwrap().unwrap().paper.number, paper.number);
        desk.library.unlink(&desk.scope, cited("Nash")).unwrap();
        assert_eq!(desk.library.linked(&desk.scope, cited("Nash")).unwrap(), None);
        let other = About { title: "Non-cooperative games".into(), ..About::default() };
        assert!(!link.about.is_same_work(&other));
        assert!(link.about.is_same_work(&About { title: "Equilibrium Points".into(), ..About::default() }));
        assert!(!link.about.is_same_work(&About { doi: "10.1/x".into(), ..link.about.clone() }));
    }

    #[test]
    fn a_moved_pdf_can_be_reconnected_and_a_copy_is_another_paper() {
        let desk = Desk::new();
        let path = desk.pdf("project/a.pdf");
        let (paper, _) = desk.mark(&path, "mine");
        let copy = desk.pdf("project/copy.pdf");
        assert_eq!(desk.library.missing(&desk.scope, ContentHash::of(OLD)).unwrap(), []);
        assert_eq!(desk.notes(&copy), [""; 0]);
        std::fs::remove_file(&path).unwrap();
        let missing = desk.library.missing(&desk.scope, ContentHash::of(OLD)).unwrap();
        assert_eq!(missing.iter().map(|paper| paper.number).collect::<Vec<_>>(), [paper.number]);
        let wrong = desk.library.reconnect(&desk.scope, paper.number, &copy, ContentHash::of(NEW));
        assert!(matches!(wrong, Err(LibraryError::Differs)));
        // Something is noted in the copy meanwhile. Both are kept.
        desk.mark(&copy, "in the copy");
        desk.library.reconnect(&desk.scope, paper.number, &copy, ContentHash::of(OLD)).unwrap();
        assert_eq!(desk.notes(&copy), ["mine", "in the copy"]);
        assert_eq!(desk.notes(&path), [""; 0]);
    }

    #[test]
    fn what_is_moved_here_takes_its_notes_along() {
        let desk = Desk::new();
        let path = desk.pdf("project/papers/A.pdf");
        let book = desk.path("project/papers/refs.bib");
        desk.mark(&path, "mine");
        let cited = Cited { bibliography: &book, key: "k" };
        desk.library.link(&desk.scope, cited, &path, ContentHash::of(OLD), &About::default()).unwrap();
        let (from, to) = (desk.path("project/papers"), desk.path("project/Read"));
        std::fs::rename(&from, &to).unwrap();
        desk.library.moved(&desk.scope, &from, &to).unwrap();
        assert_eq!(desk.notes(&to.join("A.pdf")), ["mine"]);
        let book = to.join("refs.bib");
        let link = desk.library.linked(&desk.scope, Cited { bibliography: &book, key: "k" }).unwrap().unwrap();
        assert_eq!(link.paper.path, to.join("A.pdf"));
        // One file by itself, and out of the project.
        let out = desk.path("elsewhere/B.pdf");
        std::fs::rename(to.join("A.pdf"), &out).unwrap();
        desk.library.moved(&desk.scope, &to.join("A.pdf"), &out).unwrap();
        assert_eq!(desk.notes(&out), ["mine"]);
    }

    #[test]
    fn a_renamed_project_keeps_its_notes() {
        let mut desk = Desk::new();
        desk.mark(&desk.pdf("project/a.pdf"), "mine");
        let (from, to) = (desk.path("project"), desk.path("Thesis"));
        std::fs::rename(&from, &to).unwrap();
        let lost = desk.library.lost_projects().unwrap();
        let papers = vec![(PathBuf::from("a.pdf"), ContentHash::of(OLD))];
        assert_eq!(lost, [Lost { root: from.clone(), papers, cited: Vec::new() }]);
        desk.library.project_moved(&from, &to).unwrap();
        desk.scope = Scope::project(&to);
        assert_eq!(desk.notes(&to.join("a.pdf")), ["mine"]);
        assert_eq!(desk.library.lost_projects().unwrap(), []);
    }

    #[test]
    fn notes_that_were_made_before_a_renamed_project_was_brought_along_join_the_others() {
        let mut desk = Desk::new();
        let shared = desk.pdf("elsewhere/shared.pdf");
        desk.mark(&desk.pdf("project/a.pdf"), "before");
        desk.mark(&shared, "shared, before");
        let about = |title: &str| About { title: title.into(), ..About::default() };
        let link = |desk: &Desk, root: &Path, key: &str, title: &str| {
            let book = root.join("refs.bib");
            let cited = Cited { bibliography: &book, key };
            desk.library.link(&desk.scope, cited, &shared, ContentHash::of(OLD), &about(title)).unwrap();
        };
        let (from, to) = (desk.path("project"), desk.path("Thesis"));
        link(&desk, &from, "a", "Old");
        link(&desk, &from, "b", "Only there");
        std::fs::rename(&from, &to).unwrap();
        assert_eq!(desk.library.lost_projects().unwrap()[0].cited.len(), 2, "what is outside is told by who cites it");

        // It was put off, and something was written meanwhile.
        desk.scope = Scope::project(&to);
        assert!(!desk.library.is_settled(&desk.scope).unwrap());
        desk.mark(&to.join("a.pdf"), "after");
        link(&desk, &to, "a", "New");
        assert!(!desk.library.is_settled(&desk.scope).unwrap(), "to write a note is no answer");

        desk.library.project_moved(&from, &to).unwrap();
        assert_eq!(desk.notes(&to.join("a.pdf")), ["before", "after"]);
        assert_eq!(desk.notes(&shared), ["shared, before"]);
        let book = to.join("refs.bib");
        let title = |key| desk.library.linked(&desk.scope, Cited { bibliography: &book, key }).unwrap().unwrap().about;
        assert_eq!((title("a"), title("b")), (about("New"), about("Only there")));
        assert_eq!(desk.library.lost_projects().unwrap(), []);

        desk.library.settle(&desk.scope).unwrap();
        assert!(desk.library.is_settled(&desk.scope).unwrap());
    }

    #[test]
    fn a_paper_is_known_by_the_bytes_that_something_was_marked_in() {
        let desk = Desk::new();
        let path = desk.pdf("project/a.pdf");
        desk.mark(&path, "in the first version");
        let new = ContentHash::of(NEW);
        let anchor = Anchor::of_page(0, 1.0);
        desk.library.add(&desk.scope, (&path, new), MarkKind::Page, &anchor, "in the second").unwrap();
        std::fs::remove_file(&path).unwrap();
        let there = desk.path("elsewhere/b.pdf");
        std::fs::write(&there, NEW).unwrap();
        let missing = desk.library.missing(&desk.scope, new).unwrap();
        assert_eq!(missing.iter().map(|paper| paper.path.clone()).collect::<Vec<_>>(), [path]);
        desk.library.reconnect(&desk.scope, missing[0].number, &there, new).unwrap();
        assert_eq!(desk.notes(&there), ["in the first version", "in the second"]);

        // A link says which version is meant.
        let book = desk.path("project/refs.bib");
        let cited = Cited { bibliography: &book, key: "k" };
        assert_eq!(desk.library.link(&desk.scope, cited, &there, new, &About::default()).unwrap().hash, new);
        assert_eq!(desk.library.paper(&desk.scope, &there).unwrap().unwrap().hash, new);
    }

    #[test]
    fn two_entries_are_surely_one_work_only_if_something_says_so() {
        let about = |title: &str, doi: &str| About { title: title.into(), doi: doi.into(), eprint: String::new() };
        assert!(about("On bounds", "").is_surely(&about("On Bounds.", "")));
        assert!(!about("On bounds", "").is_surely(&about("On knots", "")));
        assert!(!about("", "").is_surely(&about("On bounds", "")), "nothing is said against it, and nothing for it");
    }
}
