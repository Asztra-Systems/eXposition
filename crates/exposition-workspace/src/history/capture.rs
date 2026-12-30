//! Keeping what is saved, and what a save, a move or another program replaces.
//!
//! A save is announced before the file is written, with who changed what, and
//! confirmed afterwards. Between the two nobody knows which contents are on disk;
//! whoever looks next finds out from the file. What was saved since the newest
//! version waits beside it, and becomes a version of its own when some minutes of
//! writing are full, when the project is left, and around each edit of Lemma's.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::policy::{self, LARGEST_SOURCE, Omitted, Survey, Why};
use super::{
    Author, Body, COLUMNS, Change, Context, Happened, HistoryError, Kept, Origin, Packed, Reason, Result, Timeline,
    Tree, Version, begin, fold, held, read_version, release, store,
};
use crate::files::{ContentHash, retry};
use crate::project::is_within;

/// So long is written into one version.
pub const GROUP: u64 = 5 * 60 * 1000;

/// A write of a file by this application.
#[derive(Clone, Debug)]
pub struct Save {
    pub path: PathBuf,
    pub before: ContentHash,
    pub after: ContentHash,
    pub by: Vec<Author>,
    /// The request to Lemma that a change came from.
    pub run: Option<String>,
}

/// What was saved to a file since the newest version.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Saved {
    pub(super) by: Vec<Author>,
    runs: Vec<String>,
    /// Of the write that is announced.
    next_by: Vec<Author>,
    next_runs: Vec<String>,
    began: u64,
    updated: u64,
}

pub(super) struct Row {
    pub(super) path: String,
    content: Option<(i64, ContentHash, u64)>,
    is_gone: bool,
    next: Option<ContentHash>,
    pub(super) saved: Saved,
}

impl Row {
    /// Whether it says anything that is certain.
    pub(super) fn is_known(&self) -> bool {
        self.is_gone || self.content.is_some()
    }
}

fn join<T: Ord + Clone>(into: &mut Vec<T>, more: &[T]) {
    into.extend_from_slice(more);
    into.sort();
    into.dedup();
}

/// What goes into a new version besides its files.
pub(super) struct Entry {
    pub made: u64,
    pub reason: Reason,
    pub origin: Option<Origin>,
    pub runs: Vec<String>,
    pub omitted: Option<Vec<Omitted>>,
    /// Make a version even if no file changed.
    pub always: bool,
}

impl Entry {
    pub fn at(made: u64) -> Self {
        Self { made, reason: Reason::Changed, origin: None, runs: Vec::new(), omitted: None, always: false }
    }
}

pub(super) type Authors = HashMap<String, Vec<Author>>;

impl Timeline {
    // Files that this application writes

    /// Whether what this file was before is kept when it is saved.
    pub fn keeps(&self, path: &Path) -> bool {
        self.name(path).is_some_and(|name| policy::is_kept(&self.root, &name))
    }

    /// Say that a file is about to be written. What is in it now is kept first,
    /// if it is not kept yet.
    pub fn announce(&self, save: &Save) -> Result<()> {
        let Some(name) = self.name(&save.path).filter(|name| policy::is_kept(&self.root, name)) else { return Ok(()) };
        let key = fold(&name);
        let now = self.history.now();
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        let row = self.row(&transaction, &name)?;
        let read = || -> Result<Option<Packed>> {
            let bytes = match retry(|| fs::read(&save.path)) {
                // It is about to be made again.
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                read => read?,
            };
            // If it is not what is to be replaced, the write will find out too.
            Ok((ContentHash::of(&bytes) == save.before).then(|| Packed::of(&bytes)).transpose()?)
        };
        match self.newest(&transaction)? {
            None => {
                if row.as_ref().is_none_or(|row| !row.is_known())
                    && let Some(before) = read()?
                {
                    self.add_original(&transaction, &name, &before)?;
                }
            }
            Some((_, tree)) => {
                let content = row.as_ref().and_then(|row| row.content).map(|(_, hash, _)| hash);
                let is_gone = row.as_ref().is_some_and(|row| row.is_gone);
                let known = content.or_else(|| tree.get(&key).filter(|_| !is_gone).map(|kept| kept.hash));
                let was_next = row.as_ref().is_some_and(|row| row.next == Some(save.before));
                if known != Some(save.before)
                    && let Some(before) = read()?
                {
                    if was_next {
                        self.settle(&transaction, &name, &before, now)?;
                    } else {
                        // It changed, and nothing here did it.
                        self.close_group(&transaction)?;
                        let by = self.author_of(&key, save.before);
                        let mut next = self.tree_now(&transaction)?;
                        self.put(&transaction, &mut next, &name, &before)?;
                        self.publish(&transaction, &next, &Authors::from([(key.clone(), by)]), Entry::at(now))?;
                    }
                }
            }
        }
        let is_full = self.began(&transaction)?.is_some_and(|began| began + GROUP <= now);
        if save.run.is_some() || is_full {
            self.close_group(&transaction)?;
        }
        let row = self.row(&transaction, &name)?;
        let mut saved = row.as_ref().map(|row| row.saved.clone()).unwrap_or_default();
        saved.next_by.clone_from(&save.by);
        saved.next_runs = save.run.iter().cloned().collect();
        let row = Row {
            path: name,
            content: row.as_ref().and_then(|row| row.content),
            is_gone: row.is_some_and(|row| row.is_gone),
            next: Some(save.after),
            saved,
        };
        self.set_row(&transaction, &row)?;
        self.commit(transaction)
    }

    /// Say that it was written. These are its bytes.
    pub fn confirm(&self, save: &Save, bytes: &[u8]) -> Result<()> {
        let kept = self.keep_saved(save, bytes);
        if kept.is_err()
            && let Some(name) = self.name(&save.path)
        {
            held(&self.unkept).insert(fold(&name), (save.after, save.by.clone()));
        }
        kept
    }

    fn keep_saved(&self, save: &Save, bytes: &[u8]) -> Result<()> {
        let Some(name) = self.name(&save.path).filter(|name| policy::is_kept(&self.root, name)) else { return Ok(()) };
        if bytes.len() as u64 > LARGEST_SOURCE {
            return self.withdraw(save);
        }
        let packed = Packed::of(bytes)?;
        let now = self.history.now();
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        if self.row(&transaction, &name)?.is_none() {
            // It was announced before the history could be used again.
            let saved =
                Saved { next_by: save.by.clone(), next_runs: save.run.iter().cloned().collect(), ..Saved::default() };
            self.set_row(&transaction, &Row { path: name.clone(), content: None, is_gone: false, next: None, saved })?;
        }
        self.settle(&transaction, &name, &packed, now)?;
        if save.run.is_some() {
            self.close_group(&transaction)?;
        }
        self.commit(transaction)
    }

    /// Say that it could not be written.
    pub fn withdraw(&self, save: &Save) -> Result<()> {
        let Some(name) = self.name(&save.path) else { return Ok(()) };
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        if let Some(mut row) = self.row(&transaction, &name)? {
            row.next = None;
            (row.saved.next_by, row.saved.next_runs) = Default::default();
            if row.is_known() { self.set_row(&transaction, &row)? } else { self.drop_row(&transaction, &row.path)? }
        }
        self.commit(transaction)
    }

    /// These contents are on disk, as was announced.
    fn settle(&self, db: &Connection, name: &str, packed: &Packed, now: u64) -> Result<()> {
        let Some(mut row) = self.row(db, name)? else { return Ok(()) };
        let old = row.content;
        let content = store(db, packed)?;
        row.content = Some((content, packed.hash, packed.size));
        row.is_gone = false;
        row.next = None;
        let (by, runs) = (std::mem::take(&mut row.saved.next_by), std::mem::take(&mut row.saved.next_runs));
        join(&mut row.saved.by, &by);
        join(&mut row.saved.runs, &runs);
        if row.saved.began == 0 {
            row.saved.began = now;
        }
        row.saved.updated = now;
        self.set_row(db, &row)?;
        match old {
            Some((old, ..)) if old != content => release(db, old),
            _ => Ok(()),
        }
    }

    /// Whoever wrote these contents, if that is known.
    fn author_of(&self, key: &str, hash: ContentHash) -> Vec<Author> {
        let unkept = held(&self.unkept);
        let own = unkept.get(key).filter(|(known, _)| *known == hash);
        own.map_or_else(|| vec![Author::External], |(_, by)| by.clone())
    }

    // Files that are made, moved and deleted here

    /// A file was made.
    pub fn made(&self, path: &Path) -> Result<()> {
        let Some(name) = self.name(path).filter(|name| policy::is_kept(&self.root, name)) else { return Ok(()) };
        let packed = Packed::of(&fs::read(path)?)?;
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        self.note_made(&transaction, &name, &packed)?;
        self.commit(transaction)
    }

    fn note_made(&self, db: &Connection, name: &str, packed: &Packed) -> Result<()> {
        let saved = Saved { next_by: vec![Author::You], ..Saved::default() };
        self.set_row(db, &Row { path: name.to_owned(), content: None, is_gone: false, next: None, saved })?;
        self.settle(db, name, packed, self.history.now())
    }

    fn note_gone(&self, db: &Connection, name: &str) -> Result<()> {
        let now = self.history.now();
        let saved = Saved { by: vec![Author::You], began: now, updated: now, ..Saved::default() };
        self.set_row(db, &Row { path: name.to_owned(), content: None, is_gone: true, next: None, saved })
    }

    /// Something has another path now. Its files are the same ones.
    pub fn moved(&self, from: &Path, to: &Path) -> Result<()> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        let now = self.history.now();
        if self.newest(&transaction)?.is_none() {
            // The project is still being gone through, by its old paths or by its new.
            for path in files_below(to) {
                let (Some(new), Ok(bytes)) = (self.name(&path), fs::read(&path)) else { continue };
                let old = self.name(&moved_back(&path, from, to)).unwrap_or_default();
                let packed = Packed::of(&bytes)?;
                if policy::is_kept(&self.root, &old) {
                    self.add_original(&transaction, &old, &packed)?;
                    self.note_gone(&transaction, &old)?;
                }
                if policy::is_kept(&self.root, &new) {
                    self.note_made(&transaction, &new, &packed)?;
                }
            }
            return self.commit(transaction);
        }
        self.close_group(&transaction)?;
        let before = self.tree_now(&transaction)?;
        let (mut next, mut by) = (Tree::new(), Authors::new());
        for (key, kept) in before {
            let path = self.path(&kept.path);
            if !is_within(from, &path) {
                next.insert(key, kept);
                continue;
            }
            let below: PathBuf = path.components().skip(from.components().count()).collect();
            let path = if below.as_os_str().is_empty() { to.to_path_buf() } else { to.join(below) };
            let name = self.name(&path).filter(|name| policy::is_written(name) || !policy::is_written(&kept.path));
            by.insert(key, vec![Author::You]);
            if let Some(name) = name {
                by.insert(fold(&name), vec![Author::You]);
                next.insert(fold(&name), Kept { path: name, ..kept });
            }
        }
        self.publish(&transaction, &next, &by, Entry::at(now))?;
        self.commit(transaction)
    }

    /// Something was deleted.
    pub fn removed(&self, path: &Path) -> Result<()> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        let is_complete = self.newest(&transaction)?.is_some();
        self.close_group(&transaction)?;
        let mut names: Vec<String> = self.tree_now(&transaction)?.into_values().map(|kept| kept.path).collect();
        if !is_complete {
            let mut statement = transaction.prepare("SELECT path FROM originals WHERE timeline = ?1")?;
            let originals = statement.query_map([self.number], |row| row.get(0))?;
            names.extend(originals.collect::<rusqlite::Result<Vec<String>>>()?);
        }
        for name in names.iter().filter(|name| is_within(path, &self.path(name))) {
            self.note_gone(&transaction, name)?;
        }
        self.close_group(&transaction)?;
        self.commit(transaction)
    }

    // The files as they are on disk

    /// Go through the project, and keep what is not kept yet: all of it the first
    /// time, and later what other programs changed. `inputs` are files that a build
    /// read. Returns whether it came to an end.
    pub fn observe(&self, inputs: &[PathBuf], mut give_up: impl FnMut() -> bool) -> Result<bool> {
        let (is_complete, had_earlier, mut wanted) = {
            let db = self.history.db();
            let newest = self.newest(&db)?;
            let query = "SELECT COUNT(*) FROM originals WHERE timeline = ?1";
            let had_earlier = db.query_row(query, [self.number], |row| row.get::<_, i64>(0))? > 0;
            // What was kept once is kept on, whether it is still used or not.
            let known = newest.iter().flat_map(|(_, tree)| tree.values()).map(|kept| self.path(&kept.path)).collect();
            (newest.is_some(), had_earlier, known)
        };
        let wanted = {
            let wanted: &mut Vec<PathBuf> = &mut wanted;
            wanted.extend_from_slice(inputs);
            wanted
        };
        let mut trouble = None;
        let mut keep = |name: &str, bytes: &[u8]| {
            if !is_complete && trouble.is_none() {
                trouble = self.keep_original(name, bytes).err();
            }
        };
        let survey = policy::survey(&self.root, wanted, &mut held(&self.seen), &mut keep, &mut give_up)?;
        if let Some(trouble) = trouble {
            return Err(trouble);
        }
        let Some(survey) = survey else { return Ok(false) };
        let arranging = held(&self.arranging);
        if !is_complete {
            self.found(&survey, had_earlier)?;
        }
        self.compare(&survey)?;
        drop(arranging);
        Ok(true)
    }

    /// Wait until nothing is being moved, deleted or put back, and keep it so.
    pub fn arrange(&self) -> impl Drop + '_ {
        held(&self.arranging)
    }

    fn keep_original(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let packed = Packed::of(bytes)?;
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        // One that came by a save or a move was not there at first.
        if self.row(&transaction, name)?.is_none_or(|row| !row.is_known()) {
            self.add_original(&transaction, name, &packed)?;
        }
        self.commit(transaction)
    }

    /// Keep what a file was like at first. What is kept already is older.
    fn add_original(&self, db: &Connection, name: &str, packed: &Packed) -> Result<()> {
        let query = "SELECT path FROM originals WHERE timeline = ?1";
        let known: Vec<String> =
            db.prepare_cached(query)?.query_map([self.number], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
        if known.iter().any(|known| fold(known) == fold(name)) {
            return Ok(());
        }
        let content = store(db, packed)?;
        db.execute(
            "INSERT INTO originals (timeline, path, content) VALUES (?1, ?2, ?3)",
            params![self.number, name, content],
        )?;
        Ok(())
    }

    /// Everything was gone through, so this is the first version.
    fn found(&self, survey: &Survey, had_earlier: bool) -> Result<()> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        if self.newest(&transaction)?.is_some() {
            return Ok(());
        }
        let known = self.originals(&transaction)?;
        let rows = self.rows(&transaction)?;
        for file in survey.files.values() {
            let key = fold(&file.path);
            // A file that came by a save or a move was not there at first.
            let is_new = rows.iter().any(|row| fold(&row.path) == key && row.is_known());
            if !known.contains_key(&key) && !is_new {
                self.add_original(&transaction, &file.path, &Packed::of(&retry(|| fs::read(self.path(&file.path)))?)?)?;
            }
        }
        let tree = self.originals(&transaction)?;
        let query = "SELECT began FROM timelines WHERE number = ?1";
        let began: u64 = transaction.query_row(query, [self.number], |row| row.get(0))?;
        // If an earlier session did not come to an end with it, some of this is
        // from today.
        let made = if had_earlier { self.history.now() } else { began };
        let first = rows.iter().filter(|row| row.saved.began > 0).map(|row| row.saved.began).min();
        let entry = Entry {
            reason: Reason::Original,
            omitted: Some(survey.omitted.clone()),
            always: true,
            ..Entry::at(first.map_or(made, |first| made.min(first)))
        };
        self.publish(&transaction, &tree, &Authors::new(), entry)?;
        transaction.execute("DELETE FROM originals WHERE timeline = ?1", [self.number])?;
        self.commit(transaction)
    }

    fn originals(&self, db: &Connection) -> Result<Tree> {
        let query = "SELECT originals.path, originals.content, contents.hash, contents.size
                     FROM originals JOIN contents ON contents.number = originals.content WHERE timeline = ?1";
        let mut statement = db.prepare(query)?;
        let row =
            |row: &rusqlite::Row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get::<_, String>(2)?, row.get(3)?));
        let mut tree = Tree::new();
        for row in statement.query_map([self.number], row)? {
            let (path, content, hash, size) = row?;
            let hash = ContentHash::try_from(hash).map_err(|_| HistoryError::Damaged(path.clone()))?;
            tree.insert(fold(&path), Kept { path, file: 0, content, hash, size });
        }
        Ok(tree)
    }

    /// Take over what is on disk and not known. Every difference is looked at once
    /// more, while nobody can announce a write.
    fn compare(&self, survey: &Survey) -> Result<()> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        let now = self.history.now();
        let Some((number, _)) = self.newest(&transaction)? else { return Ok(()) };
        let version = self.read(&transaction, number)?;
        let known = self.tree_now(&transaction)?;
        let rows: HashMap<String, Row> =
            self.rows(&transaction)?.into_iter().map(|row| (fold(&row.path), row)).collect();
        let next_of = |key: &str| rows.get(key).and_then(|row| row.next);
        let restored = self.being_restored(&transaction)?;

        // What is known and only cannot be read for a moment is neither gone nor left out.
        let is_shut = |one: &Omitted| one.why == Why::Unreadable && known.contains_key(&fold(&one.path));
        let omitted: Vec<Omitted> = survey.omitted.iter().filter(|one| !is_shut(one)).cloned().collect();

        let (mut changed, mut late) = (Vec::new(), Vec::new());
        for (key, file) in &survey.files {
            if known.get(key).is_some_and(|kept| kept.hash == file.hash) {
                continue;
            }
            let path = self.path(&file.path);
            let Ok(bytes) = retry(|| fs::read(&path)) else { continue };
            let hash = ContentHash::of(&bytes);
            if known.get(key).is_some_and(|kept| kept.hash == hash) {
                continue;
            }
            let packed = Packed::of(&bytes)?;
            if next_of(key) == Some(hash) {
                // It was announced, and it is there.
                self.settle(&transaction, &file.path, &packed, now)?;
                continue;
            }
            let since = appeared(&path);
            if !known.contains_key(key) && !policy::is_written(&file.path) && since <= version.made {
                late.push((file.path.clone(), packed, since));
            } else {
                changed.push((key.clone(), file.path.clone(), packed));
            }
        }
        let gone: Vec<String> = known
            .iter()
            .filter(|(key, kept)| {
                let is_out = omitted.iter().any(|one| fold(&one.path) == **key);
                !survey.files.contains_key(*key) && (is_out || !exists(&self.path(&kept.path)))
            })
            .map(|(key, _)| key.clone())
            .collect();

        // A figure that was there all along, and only now is known to be used. It was
        // as it is in every version since.
        if !late.is_empty() || version.omitted != omitted {
            for (path, packed, since) in &late {
                let (content, file) = (store(&transaction, packed)?, self.fresh(&transaction)?);
                transaction.execute(
                    "INSERT OR IGNORE INTO files (version, path, file, content)
                     SELECT number, ?3, ?4, ?5 FROM versions WHERE timeline = ?1 AND made >= ?2",
                    params![self.number, since, path, file, content],
                )?;
                let mut has_it = transaction.prepare("SELECT version FROM files WHERE file = ?1")?;
                let versions = has_it.query_map([file], |row| row.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
                for version in versions {
                    self.change_body(&transaction, version, |body| body.omitted.retain(|one| one.path != *path))?;
                }
            }
            if changed.is_empty() && gone.is_empty() {
                self.change_body(&transaction, number, |body| body.omitted.clone_from(&omitted))?;
            }
            held(&self.history.newest).remove(&self.number);
        }
        if !changed.is_empty() || !gone.is_empty() {
            self.close_group(&transaction)?;
            let mut next = self.tree_now(&transaction)?;
            let mut by = Authors::new();
            for (key, path, packed) in &changed {
                if let Some(kept) = restored.get(key).filter(|kept| kept.hash == packed.hash) {
                    self.put_back(&transaction, &mut next, &mut by, path, kept)?;
                    continue;
                }
                // Something may have been being written when this application ended.
                let was_writing = next_of(key).is_some();
                let author = if was_writing { vec![Author::Unknown] } else { self.author_of(key, packed.hash) };
                by.insert(key.clone(), author);
                self.put(&transaction, &mut next, path, packed)?;
            }
            for key in &gone {
                by.insert(key.clone(), vec![Author::External]);
                next.remove(key);
            }
            let entry = Entry { omitted: Some(omitted), ..Entry::at(now) };
            self.publish(&transaction, &next, &by, entry)?;
        }
        self.commit(transaction)
    }

    /// Make a version of what was saved since the newest one.
    pub fn close(&self) -> Result<Option<i64>> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        let made = self.close_group(&transaction)?;
        self.commit(transaction)?;
        Ok(made)
    }

    /// The version that is the project as it is now, once everything is saved and
    /// was looked at. A paper that is made from another document since is another
    /// version, although no file changed.
    pub fn current(&self) -> Result<Option<Version>> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        self.close_group(&transaction)?;
        let Some((number, tree)) = self.newest(&transaction)? else { return Ok(None) };
        let version = self.read(&transaction, number)?;
        let context = held(&self.context).clone();
        let is_other = context
            .is_some_and(|now| now.main != version.main || now.typesetting.compiler != version.typesetting.compiler);
        let number = if is_other {
            let entry = Entry { always: true, ..Entry::at(self.history.now()) };
            self.publish(&transaction, &tree, &Authors::new(), entry)?.unwrap_or(number)
        } else {
            number
        };
        let version = self.read(&transaction, number)?;
        self.commit(transaction)?;
        Ok(Some(version))
    }

    /// Give the project as it is now a name. A name that it has already stays with
    /// the version it was given to.
    pub fn keep_as(&self, name: &str) -> Result<Option<i64>> {
        let Some(version) = self.current()? else { return Ok(None) };
        let mut number = version.number;
        if version.name.is_some_and(|before| before != name) {
            let mut db = self.history.db();
            let transaction = begin(&mut db)?;
            if let Some((newest, tree)) = self.newest(&transaction)?.filter(|(newest, _)| *newest == number) {
                let entry = Entry { always: true, reason: Reason::Named, ..Entry::at(self.history.now()) };
                number = self.publish(&transaction, &tree, &Authors::new(), entry)?.unwrap_or(newest);
            }
            self.commit(transaction)?;
        }
        self.set_name(number, Some(name))?;
        Ok(Some(number))
    }

    /// The files as they are now, as far as is known, and what changed since the
    /// newest version.
    pub fn today(&self) -> Result<(Tree, Vec<Change>)> {
        let db = self.history.db();
        let now = self.tree_now(&db)?;
        let Some((_, before)) = self.newest(&db)? else { return Ok((now, Vec::new())) };
        let by: Authors = self.rows(&db)?.into_iter().map(|row| (fold(&row.path), row.saved.by)).collect();
        let changes = changes_between(&before, &now, |key| by.get(key).cloned().unwrap_or_default());
        Ok((now, changes))
    }

    // The record

    pub(super) fn commit(&self, transaction: rusqlite::Transaction) -> Result<()> {
        let done = transaction.commit();
        if done.is_err() {
            // It may hold what never came to be.
            held(&self.history.newest).remove(&self.number);
        }
        Ok(done?)
    }

    fn row(&self, db: &Connection, name: &str) -> Result<Option<Row>> {
        let key = fold(name);
        Ok(self.rows(db)?.into_iter().find(|row| fold(&row.path) == key))
    }

    pub(super) fn rows(&self, db: &Connection) -> Result<Vec<Row>> {
        let query = "SELECT saves.path, saves.content, contents.hash, contents.size, is_gone, next, body
                     FROM saves LEFT JOIN contents ON contents.number = saves.content WHERE timeline = ?1";
        let mut statement = db.prepare_cached(query)?;
        let mut rows = statement.query([self.number])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let hash = |text: Option<String>| text.and_then(|text| ContentHash::try_from(text).ok());
            let content = match (row.get(1)?, hash(row.get(2)?), row.get(3)?) {
                (Some(content), Some(hash), Some(size)) => Some((content, hash, size)),
                _ => None,
            };
            let saved = serde_json::from_str(&row.get::<_, String>(6)?)?;
            found.push(Row { path: row.get(0)?, content, is_gone: row.get(4)?, next: hash(row.get(5)?), saved });
        }
        Ok(found)
    }

    fn set_row(&self, db: &Connection, row: &Row) -> Result<()> {
        db.prepare_cached(
            "INSERT OR REPLACE INTO saves (timeline, path, content, is_gone, next, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            self.number,
            row.path,
            row.content.map(|(content, ..)| content),
            row.is_gone,
            row.next.map(|next| next.to_string()),
            serde_json::to_string(&row.saved)?
        ])?;
        Ok(())
    }

    fn drop_row(&self, db: &Connection, path: &str) -> Result<()> {
        db.execute("DELETE FROM saves WHERE timeline = ?1 AND path = ?2", params![self.number, path])?;
        Ok(())
    }

    /// When the first of what was saved since the newest version was.
    fn began(&self, db: &Connection) -> Result<Option<u64>> {
        Ok(self.rows(db)?.iter().filter(|row| row.is_known()).map(|row| row.saved.began).min())
    }

    /// The files as far as they are known: the newest version, with what was saved
    /// since. Each is the file that it would be in a version made of it now. One
    /// that was never here before has no number (0) until then.
    pub(super) fn tree_now(&self, db: &Connection) -> Result<Tree> {
        let before = self.newest(db)?.map(|(_, tree)| tree).unwrap_or_default();
        let mut tree = (*before).clone();
        for row in self.rows(db)? {
            let key = fold(&row.path);
            if row.is_gone {
                tree.remove(&key);
            } else if let Some((content, hash, size)) = row.content {
                let (file, path) = tree.get(&key).map_or((0, row.path), |known| (known.file, known.path.clone()));
                tree.insert(key, Kept { path, file, content, hash, size });
            }
        }
        // Only now is it known which files are gone.
        let came: Vec<String> = tree.iter().filter(|(_, kept)| kept.file == 0).map(|(key, _)| key.clone()).collect();
        for key in &came {
            let file = self.number_at(db, &tree, &tree[key].path)?;
            tree.entry(key.clone()).and_modify(|kept| kept.file = file);
        }
        if !came.is_empty() {
            find_moves(&before, &mut tree);
        }
        Ok(tree)
    }

    pub(super) fn close_group(&self, db: &Connection) -> Result<Option<i64>> {
        if self.newest(db)?.is_none() {
            return Ok(None);
        }
        let rows = self.rows(db)?;
        if !rows.iter().any(Row::is_known) {
            return Ok(None);
        }
        let next = self.tree_now(db)?;
        let (mut by, mut runs, mut made) = (Authors::new(), Vec::new(), 0);
        for row in rows.iter().filter(|row| row.is_known()) {
            by.insert(fold(&row.path), row.saved.by.clone());
            join(&mut runs, &row.saved.runs);
            made = made.max(row.saved.updated);
        }
        let version = self.publish(db, &next, &by, Entry { runs, ..Entry::at(made) })?;
        for row in rows {
            // Something may still be on its way to the disk.
            if row.next.is_some() {
                let saved = Saved { next_by: row.saved.next_by, next_runs: row.saved.next_runs, ..Saved::default() };
                self.set_row(db, &Row { path: row.path, content: None, is_gone: false, next: row.next, saved })?;
            } else {
                self.drop_row(db, &row.path)?;
            }
            if let Some((content, ..)) = row.content {
                release(db, content)?;
            }
        }
        Ok(version)
    }

    /// A number for a file that was not there before.
    pub(super) fn fresh(&self, db: &Connection) -> Result<i64> {
        let query = "UPDATE timelines SET files = files + 1 WHERE number = ?1 RETURNING files";
        Ok(db.query_row(query, [self.number], |row| row.get(0))?)
    }

    /// The number of a file that comes to a place where none is now. The one that was there last goes on, as after it was
    /// deleted and written again, unless that one goes by another name by now. Otherwise it has none (0) yet.
    fn number_at(&self, db: &Connection, tree: &Tree, path: &str) -> Result<i64> {
        let query = "SELECT files.file FROM versions JOIN files ON files.version = versions.number
                     WHERE versions.timeline = ?1 AND files.path = ?2 ORDER BY versions.number DESC LIMIT 1";
        let last: Option<i64> =
            db.prepare_cached(query)?.query_row(params![self.number, path], |row| row.get(0)).optional()?;
        Ok(last.filter(|last| tree.values().all(|kept| kept.file != *last)).unwrap_or(0))
    }

    /// Put contents into a tree, as another version of the file or as a new one.
    pub(super) fn put(&self, db: &Connection, tree: &mut Tree, name: &str, packed: &Packed) -> Result<()> {
        let key = fold(name);
        let (file, path) = match tree.get(&key) {
            Some(known) => (known.file, known.path.clone()),
            None => (self.number_at(db, tree, name)?, name.to_owned()),
        };
        let content = store(db, packed)?;
        tree.insert(key, Kept { path, file, content, hash: packed.hash, size: packed.size });
        Ok(())
    }

    /// Put a version and everything it names on record. Nothing if it would be the
    /// same as the newest one.
    pub(super) fn publish(&self, db: &Connection, next: &Tree, by: &Authors, entry: Entry) -> Result<Option<i64>> {
        let newest = self.newest(db)?;
        let nothing = Arc::new(Tree::new());
        let before = newest.as_ref().map_or(&nothing, |(_, tree)| tree);
        let mut next = next.clone();
        let mut changes = Vec::new();
        if entry.reason != Reason::Original {
            find_moves(before, &mut next);
            let omitted = entry.omitted.as_deref().unwrap_or_default();
            changes = changes_between(before, &next, |key| by.get(key).cloned().unwrap_or_default());
            for change in changes.iter_mut().filter(|change| change.happened == Happened::Deleted) {
                if omitted.iter().any(|one| fold(&one.path) == fold(&change.path)) {
                    change.happened = Happened::LeftOut;
                }
            }
            if changes.is_empty() && !entry.always {
                return Ok(None);
            }
        }
        for kept in next.values_mut().filter(|kept| kept.file == 0) {
            kept.file = self.fresh(db)?;
        }
        let last = newest.map(|(number, _)| self.read(db, number)).transpose()?;
        let context = held(&self.context)
            .clone()
            .or_else(|| last.as_ref().map(|last| Context { main: last.main.clone(), typesetting: last.typesetting }));
        let context = context.unwrap_or_default();
        let omitted = entry.omitted.or_else(|| last.map(|last| last.omitted)).unwrap_or_default();
        let body = Body {
            reason: entry.reason,
            main: context.main,
            typesetting: context.typesetting,
            changes,
            runs: entry.runs,
            omitted,
            origin: entry.origin,
        };
        db.execute(
            "INSERT INTO versions (timeline, made, body) VALUES (?1, ?2, ?3)",
            params![self.number, entry.made, serde_json::to_string(&body)?],
        )?;
        let number = db.last_insert_rowid();
        let mut insert =
            db.prepare_cached("INSERT INTO files (version, path, file, content) VALUES (?1, ?2, ?3, ?4)")?;
        for kept in next.values() {
            insert.execute(params![number, kept.path, kept.file, kept.content])?;
        }
        held(&self.history.newest).insert(self.number, (number, Arc::new(next)));
        crate::rehearsal::trace("version", &format!("{number} {:?} {}", entry.reason, body.changes.len()));
        Ok(Some(number))
    }

    pub(super) fn read(&self, db: &Connection, number: i64) -> Result<Version> {
        let query = format!("SELECT {COLUMNS} FROM versions WHERE number = ?1");
        db.query_row(&query, [number], read_version).optional()?.ok_or(HistoryError::NoVersion)?
    }

    pub(super) fn change_body(&self, db: &Connection, number: i64, change: impl FnOnce(&mut Body)) -> Result<()> {
        let query = "SELECT body FROM versions WHERE number = ?1";
        let body: String = db.query_row(query, [number], |row| row.get(0))?;
        let mut body: Body = serde_json::from_str(&body)?;
        change(&mut body);
        db.execute("UPDATE versions SET body = ?2 WHERE number = ?1", params![number, serde_json::to_string(&body)?])?;
        Ok(())
    }
}

/// A file that is gone and one that came with the same contents are one file, if
/// there is no doubt which.
fn find_moves(before: &Tree, next: &mut Tree) {
    let lives_on: HashSet<i64> = next.values().map(|kept| kept.file).collect();
    let mut gone: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for kept in before.values().filter(|kept| !lives_on.contains(&kept.file) && kept.size > 0) {
        gone.entry(kept.hash.to_string()).or_default().push(kept.file);
    }
    let had: HashSet<i64> = before.values().map(|kept| kept.file).collect();
    let mut came: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, kept) in next.iter().filter(|(_, kept)| !had.contains(&kept.file)) {
        came.entry(kept.hash.to_string()).or_default().push(key.clone());
    }
    for (hash, keys) in came {
        if let ([key], Some([file])) = (&keys[..], gone.get(&hash).map(|files| &files[..]))
            && let Some(kept) = next.get_mut(key)
        {
            kept.file = *file;
        }
    }
}

/// What makes one tree of another.
pub(super) fn changes_between(before: &Tree, after: &Tree, by: impl Fn(&str) -> Vec<Author>) -> Vec<Change> {
    let places: HashMap<i64, &Kept> = before.values().map(|kept| (kept.file, kept)).collect();
    let stays: HashSet<i64> = after.values().map(|kept| kept.file).collect();
    let mut changes = Vec::new();
    for (key, kept) in after {
        let happened = match (places.get(&kept.file), before.get(key)) {
            (Some(old), _) if old.path == kept.path && old.hash == kept.hash => continue,
            (Some(old), _) if old.path == kept.path => Happened::Modified,
            (Some(old), _) => Happened::Moved { from: old.path.clone(), modified: old.hash != kept.hash },
            // Another file took its place.
            (None, _) => Happened::Added,
        };
        changes.push(Change { path: kept.path.clone(), happened, by: by(key) });
    }
    for (key, kept) in before.iter().filter(|(_, kept)| !stays.contains(&kept.file)) {
        changes.push(Change { path: kept.path.clone(), happened: Happened::Deleted, by: by(key) });
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes
}

fn exists(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

/// When a file came to be what it is, in milliseconds since 1970. A copy keeps the
/// time of the change, and has its own time of birth.
fn appeared(path: &Path) -> u64 {
    let Ok(data) = fs::metadata(path) else { return u64::MAX };
    let times = [data.modified(), data.created()].into_iter().flatten();
    let times = times.filter_map(|time| time.duration_since(UNIX_EPOCH).ok());
    times.map(|time| time.as_millis() as u64).max().unwrap_or(u64::MAX)
}

fn files_below(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return vec![path.to_path_buf()];
    }
    let entries = crate::project::walk(path, 20_000, || false);
    entries.into_iter().filter(|entry| !entry.is_folder()).map(|entry| entry.path).collect()
}

/// Where `path` was before `from` went to `to`.
fn moved_back(path: &Path, from: &Path, to: &Path) -> PathBuf {
    let below: PathBuf = path.components().skip(to.components().count()).collect();
    if below.as_os_str().is_empty() { from.to_path_buf() } else { from.join(below) }
}
