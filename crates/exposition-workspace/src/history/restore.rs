//! Bringing an earlier version back.
//!
//! What would be done is planned first and shown. Before anything is written, the
//! project is looked at again; if the plan is another one by then, it has to be
//! agreed to again. What is replaced is a version of its own before the first file
//! changes, and the plan is on record, so that a restore that was cut short is
//! known the next time.
//!
//! Only files that are kept are replaced, and missing ones are made where nothing
//! is. Nothing is deleted and nothing unrelated is overwritten. A version that
//! would need that can only be brought back into a folder of its own.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::capture::{Authors, Entry};
use super::policy::Omitted;
use super::{Author, HistoryError, Kept, Origin, Reason, Timeline, Tree, Version, begin, fold, held, tree_of};
use crate::arrange::{check_name, new_place};
use crate::files::{self, ContentHash, FileError, retry};
use crate::rehearsal::Hold;
use crate::state::Lock;

/// What to bring back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Project,
    File(String),
    /// What a restore that was cut short had written.
    Files(Vec<String>),
}

/// One file that is written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub path: String,
    /// What is there now, or nothing.
    pub before: Option<ContentHash>,
    pub after: ContentHash,
}

/// Why a file keeps the project from being what it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Obstacle {
    /// It came later, and would have to go.
    Later,
    /// It is elsewhere now.
    MovedTo(String),
    /// Another file has its place.
    Taken,
    /// The place is a link, or lies outside of the project.
    Unsafe(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub version: i64,
    pub scope: Scope,
    pub steps: Vec<Step>,
    pub obstacles: Vec<(String, Obstacle)>,
    /// Files of the version that are not kept in it, as far as they matter here.
    pub omitted: Vec<Omitted>,
    /// Whose later work is replaced.
    pub by: Vec<Author>,
    /// The file is elsewhere now, and stays there too.
    pub also_at: Option<String>,
    /// Files that the version does not have, among those that were asked for. They
    /// are not deleted.
    pub staying: Vec<String>,
}

impl Plan {
    /// Whether it can be done where the project is.
    pub fn is_possible(&self) -> bool {
        self.obstacles.is_empty()
    }

    /// Whether everything is like that already.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.obstacles.is_empty()
    }
}

/// A restore that did not come to its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interrupted {
    pub number: i64,
    /// What the project was before, and what it was to become.
    pub before: i64,
    pub target: i64,
    /// Files that are what they were to become.
    pub written: Vec<String>,
    /// Those of them that were not there before.
    pub made: Vec<String>,
    /// Those that are what they were.
    pub waiting: Vec<String>,
    /// Something else wrote these since.
    pub other: Vec<String>,
    /// They cannot be read now, so nobody knows whether they were written.
    pub unread: Vec<String>,
    pub trouble: Option<String>,
}

#[derive(Debug)]
pub enum Outcome {
    /// It is the version that this made of the project.
    Done(i64),
    /// Something changed since the plan was shown.
    Changed(Plan),
    /// Nothing was written.
    Refused(String),
    Stopped(Interrupted),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Journal {
    before: i64,
    target: i64,
    steps: Vec<Step>,
    trouble: Option<String>,
    /// An earlier restore had replaced the version before, too.
    #[serde(default)]
    was_marked: bool,
}

/// The versions that a restore still needs.
pub(super) fn used(db: &Connection, timeline: i64) -> super::Result<Vec<i64>> {
    let mut statement = db.prepare("SELECT body FROM restores WHERE timeline = ?1 AND ended IS NULL")?;
    let bodies = statement.query_map([timeline], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    let mut used = Vec::new();
    for body in bodies {
        let journal: Journal = serde_json::from_str(&body)?;
        used.extend([journal.before, journal.target]);
    }
    Ok(used)
}

impl Timeline {
    /// See what bringing a version back would do. The caller has saved everything
    /// and looked at the project.
    pub fn plan(&self, version: i64, scope: &Scope) -> super::Result<Plan> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        let plan = self.plan_in(&transaction, version, scope)?;
        self.commit(transaction)?;
        Ok(plan)
    }

    fn plan_in(&self, db: &Connection, version: i64, scope: &Scope) -> super::Result<Plan> {
        let source = self.read(db, version)?;
        let (then, now) = (tree_of(db, version)?, self.tree_now(db)?);
        let is_meant = |key: &str| match scope {
            Scope::Project => true,
            Scope::File(path) => fold(path) == key,
            Scope::Files(paths) => paths.iter().any(|path| fold(path) == key),
        };
        let places: HashMap<i64, &Kept> = now.values().map(|kept| (kept.file, kept)).collect();
        let (mut steps, mut obstacles, mut also_at) = (Vec::new(), Vec::new(), None);
        for (key, kept) in then.iter().filter(|(key, _)| is_meant(key)) {
            let current = now.get(key);
            let elsewhere = places.get(&kept.file).filter(|there| fold(&there.path) != *key);
            let is_whole = matches!(scope, Scope::Project);
            if let Some(there) = elsewhere.filter(|_| is_whole) {
                obstacles.push((kept.path.clone(), Obstacle::MovedTo(there.path.clone())));
                continue;
            }
            match current {
                Some(current) if current.hash == kept.hash => continue,
                Some(current) if current.file != kept.file => {
                    obstacles.push((kept.path.clone(), Obstacle::Taken));
                    continue;
                }
                _ => {}
            }
            if let Err(why) = check_target(&self.root, &kept.path, current.is_some()) {
                obstacles.push((kept.path.clone(), why));
                continue;
            }
            also_at = also_at.or_else(|| elsewhere.map(|there| there.path.clone()));
            steps.push(Step { path: kept.path.clone(), before: current.map(|current| current.hash), after: kept.hash });
        }
        if matches!(scope, Scope::Project) {
            let had: HashSet<i64> = then.values().map(|kept| kept.file).collect();
            let later = now.iter().filter(|(key, kept)| !then.contains_key(*key) && !had.contains(&kept.file));
            obstacles.extend(later.map(|(_, kept)| (kept.path.clone(), Obstacle::Later)));
        }
        let written: HashSet<String> = steps.iter().map(|step| fold(&step.path)).collect();
        let omitted = match scope {
            Scope::Project => source.omitted.clone(),
            _ => Vec::new(),
        };
        let staying = match scope {
            Scope::Files(paths) => {
                let stays = |path: &&String| now.contains_key(&fold(path)) && !then.contains_key(&fold(path));
                paths.iter().filter(stays).cloned().collect()
            }
            _ => Vec::new(),
        };
        let by = self.authors_since(db, version, &written)?;
        Ok(Plan { version, scope: scope.clone(), steps, obstacles, omitted, by, also_at, staying })
    }

    /// Everyone who changed one of these files after a version.
    fn authors_since(&self, db: &Connection, version: i64, keys: &HashSet<String>) -> super::Result<Vec<Author>> {
        let query = format!("SELECT {} FROM versions WHERE timeline = ?1 AND number > ?2", super::COLUMNS);
        let mut statement = db.prepare(&query)?;
        let later = statement.query_map([self.number, version], super::read_version)?;
        let is_meant = |path: &str| keys.contains(&fold(path));
        // What was written last may not be in a version yet.
        let rows = self.rows(db)?;
        let mut by: Vec<Author> =
            rows.into_iter().filter(|row| row.is_known() && is_meant(&row.path)).flat_map(|row| row.saved.by).collect();
        for later in later {
            let later: Version = later??;
            by.extend(later.changes.iter().filter(|change| is_meant(&change.path)).flat_map(|c| c.by.clone()));
        }
        by.sort();
        by.dedup();
        Ok(by)
    }

    /// Bring back what was agreed to. `write` puts contents into a file that holds
    /// `before`, or where there is none. `state` is where holds and locks are.
    pub fn restore(
        &self,
        plan: &Plan,
        inputs: &[PathBuf],
        mut write: impl FnMut(&Path, &Step, &[u8]) -> Result<(), FileError>,
    ) -> Outcome {
        let refuse = |error: HistoryError| Outcome::Refused(sentence(&error.to_string()));
        let _alone = match Lock::try_take(&self.restoring_lock()) {
            Ok(Some(lock)) => lock,
            Ok(None) => {
                return Outcome::Refused("Another window is restoring something. Try again when it is done.".into());
            }
            Err(error) => return refuse(error.into()),
        };
        // As it is now, and not as it was when the plan was made.
        let fresh = match self.observe(inputs, || false).and_then(|_| self.plan(plan.version, &plan.scope)) {
            Ok(fresh) => fresh,
            Err(error) => return refuse(error),
        };
        if fresh != *plan {
            return Outcome::Changed(fresh);
        }
        let _arranging = held(&self.arranging);
        let (source, tree) = match self.version(plan.version).and_then(|v| Ok((v, self.tree(plan.version)?))) {
            Ok(found) => found,
            Err(error) => return refuse(error),
        };
        let kept: Result<Vec<(&Kept, Vec<u8>)>, HistoryError> = plan
            .steps
            .iter()
            .map(|step| {
                let kept = tree.get(&fold(&step.path)).ok_or_else(|| HistoryError::Damaged(step.path.clone()))?;
                Ok((kept, self.history.bytes(kept)?))
            })
            .collect();
        let kept = match kept {
            Ok(kept) => kept,
            Err(error) => return refuse(error),
        };
        let (number, before) = match self.begin_restore(plan) {
            Ok(begun) => begun,
            Err(error) => {
                let why = "What is there now could not be secured, so nothing was changed.";
                return Outcome::Refused(format!("{why} {}", sentence(&error.to_string())));
            }
        };
        let mut done = Vec::new();
        for (step, (kept, bytes)) in plan.steps.iter().zip(&kept) {
            let path = self.path(&step.path);
            let checked = check_target(&self.root, &step.path, step.before.is_some());
            let written = match checked {
                Ok(()) => write(&path, step, bytes).map_err(|error| error.to_string()),
                Err(Obstacle::Unsafe(why)) => Err(why),
                Err(_) => Err(format!("Something else is at {} now.", step.path)),
            };
            if let Err(error) = written {
                return self.stop_restore(number, &done, &sentence(&error));
            }
            done.push((step, *kept));
            if done.len() == 1 {
                Hold::Restore.wait(self.history.folder(), &step.path, || false);
            }
        }
        match self.end_restore(number, before, &source, &done, true) {
            Ok(version) => Outcome::Done(version),
            // Every file is there, and the next look at the project says so.
            Err(error) => Outcome::Stopped(self.interrupted_as(number, Some(sentence(&error.to_string())))),
        }
    }

    fn restoring_lock(&self) -> PathBuf {
        self.history.folder().join("restoring")
    }

    /// Mark the newest version as what is replaced, and write the plan down.
    fn begin_restore(&self, plan: &Plan) -> super::Result<(i64, i64)> {
        let mut db = self.history.db();
        // Files are overwritten next, so this has to outlast a power failure.
        db.pragma_update(None, "synchronous", "FULL")?;
        let begun = self.begin_restore_in(&mut db, plan);
        let _ = db.pragma_update(None, "synchronous", "NORMAL");
        begun
    }

    fn begin_restore_in(&self, db: &mut Connection, plan: &Plan) -> super::Result<(i64, i64)> {
        let transaction = begin(db)?;
        self.close_group(&transaction)?;
        let (before, tree) = self.newest(&transaction)?.ok_or(HistoryError::NoVersion)?;
        for step in &plan.steps {
            let known = tree.get(&fold(&step.path)).map(|kept| kept.hash);
            if known != step.before {
                return Err(HistoryError::Io(io::Error::other(format!("{} has just changed", step.path))));
            }
        }
        let was_marked = self.read(&transaction, before)?.is_before_restore;
        transaction.execute("UPDATE versions SET before_restore = 1 WHERE number = ?1", [before])?;
        let journal = Journal { before, target: plan.version, steps: plan.steps.clone(), trouble: None, was_marked };
        transaction.execute(
            "INSERT INTO restores (timeline, body) VALUES (?1, ?2)",
            params![self.number, serde_json::to_string(&journal)?],
        )?;
        let number = transaction.last_insert_rowid();
        self.commit(transaction)?;
        crate::rehearsal::trace("restore", &format!("{number} of {} files", plan.steps.len()));
        Ok((number, before))
    }

    /// Put what was written on record as a version, and end the restore.
    fn end_restore(
        &self,
        number: i64,
        before: i64,
        source: &Version,
        done: &[(&Step, &Kept)],
        is_whole: bool,
    ) -> super::Result<i64> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        let mut next = self.tree_now(&transaction)?;
        let mut by = Authors::new();
        for (step, kept) in done {
            self.put_back(&transaction, &mut next, &mut by, &step.path, kept)?;
        }
        let entry = Entry {
            reason: Reason::Restored,
            origin: Some(Origin { version: source.number, made: source.made, name: source.name.clone() }),
            ..Entry::at(self.history.now())
        };
        let made = self.publish(&transaction, &next, &by, entry)?;
        let ended = if is_whole { "done" } else { "stopped" };
        transaction.execute("UPDATE restores SET ended = ?2 WHERE number = ?1", params![number, ended])?;
        self.commit(transaction)?;
        crate::rehearsal::trace("restored", &format!("{number} {ended}"));
        Ok(made.unwrap_or(before))
    }

    /// Take what a restore wrote into a tree.
    pub(super) fn put_back(
        &self,
        db: &Connection,
        next: &mut Tree,
        by: &mut Authors,
        path: &str,
        kept: &Kept,
    ) -> super::Result<()> {
        let key = fold(path);
        by.insert(key.clone(), vec![Author::Restored]);
        let is_elsewhere = next.iter().any(|(other, one)| one.file == kept.file && *other != key);
        let file = match next.get(&key) {
            Some(known) => known.file,
            // It is the same file again, unless that one goes by another name.
            None if !is_elsewhere => kept.file,
            None => self.fresh(db)?,
        };
        next.insert(key, Kept { file, ..kept.clone() });
        Ok(())
    }

    /// Something could not be written. What was before stays a version, and what
    /// is there now is looked at the next time.
    fn stop_restore(&self, number: i64, done: &[(&Step, &Kept)], trouble: &str) -> Outcome {
        crate::rehearsal::trace("restore stopped", &format!("{number} after {}", done.len()));
        if done.is_empty() {
            // The first file is as it was, whether it can be read or not.
            let _ = self.end_stopped(number, true);
            return Outcome::Refused(format!("{trouble} Nothing was changed."));
        }
        let note = || -> super::Result<()> {
            let db = self.history.db();
            let body: String = db.query_row("SELECT body FROM restores WHERE number = ?1", [number], |r| r.get(0))?;
            let mut journal: Journal = serde_json::from_str(&body)?;
            journal.trouble = Some(trouble.to_owned());
            db.execute(
                "UPDATE restores SET body = ?2 WHERE number = ?1",
                params![number, serde_json::to_string(&journal)?],
            )?;
            Ok(())
        };
        let _ = note();
        Outcome::Stopped(self.interrupted_as(number, Some(trouble.to_owned())))
    }

    fn interrupted_as(&self, number: i64, trouble: Option<String>) -> Interrupted {
        let known = self.interrupted_in(number).ok().flatten();
        let nothing = Interrupted {
            number,
            before: 0,
            target: 0,
            written: Vec::new(),
            made: Vec::new(),
            waiting: Vec::new(),
            other: Vec::new(),
            unread: Vec::new(),
            trouble: None,
        };
        Interrupted { trouble, ..known.unwrap_or(nothing) }
    }

    /// The restore that was cut short in this project, if there is one that nobody
    /// is working on.
    pub fn interrupted(&self) -> super::Result<Option<Interrupted>> {
        let Some(_alone) = Lock::try_take(&self.restoring_lock())? else { return Ok(None) };
        let query = "SELECT number FROM restores WHERE timeline = ?1 AND ended IS NULL ORDER BY number DESC LIMIT 1";
        let number = self.history.db().query_row(query, [self.number], |row| row.get(0)).optional()?;
        number.map_or(Ok(None), |number| self.interrupted_in(number))
    }

    fn interrupted_in(&self, number: i64) -> super::Result<Option<Interrupted>> {
        let query = "SELECT body FROM restores WHERE number = ?1";
        let body: Option<String> = self.history.db().query_row(query, [number], |row| row.get(0)).optional()?;
        let Some(body) = body else { return Ok(None) };
        let Journal { before, target, steps, trouble, .. } = serde_json::from_str(&body)?;
        let (mut written, mut made, mut waiting, mut other) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut unread = Vec::new();
        for step in steps {
            // The files say how far it came, whatever was written down.
            let place = match look_at(&self.path(&step.path)) {
                There::Unread => &mut unread,
                There::File(now) if now == step.after => {
                    if step.before.is_none() {
                        made.push(step.path.clone());
                    }
                    &mut written
                }
                There::File(now) if Some(now) == step.before => &mut waiting,
                There::Nothing if step.before.is_none() => &mut waiting,
                _ => &mut other,
            };
            place.push(step.path);
        }
        Ok(Some(Interrupted { number, before, target, written, made, waiting, other, unread, trouble }))
    }

    /// Leave a restore that was cut short as it is. If it replaced nothing, or that
    /// was taken back, the version before it is one like any other again. Returns
    /// false, and changes nothing, while a file cannot be read: what it replaced and
    /// which files it wrote is still needed then.
    pub fn dismiss(&self, number: i64) -> super::Result<bool> {
        let Some(stopped) = self.interrupted_in(number)? else { return Ok(true) };
        if !stopped.unread.is_empty() {
            return Ok(false);
        }
        self.end_stopped(number, stopped.written.is_empty() && stopped.other.is_empty())?;
        Ok(true)
    }

    fn end_stopped(&self, number: i64, has_replaced_nothing: bool) -> super::Result<()> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        transaction.execute("UPDATE restores SET ended = 'stopped' WHERE number = ?1", [number])?;
        if has_replaced_nothing {
            let query = "SELECT body FROM restores WHERE number = ?1";
            let body: String = transaction.query_row(query, [number], |row| row.get(0))?;
            let journal: Journal = serde_json::from_str(&body)?;
            if !journal.was_marked {
                transaction.execute("UPDATE versions SET before_restore = 0 WHERE number = ?1", [journal.before])?;
            }
        }
        self.commit(transaction)
    }

    /// What a restore that was cut short was writing, by path.
    pub(super) fn being_restored(&self, db: &Connection) -> super::Result<Tree> {
        let mut statement = db.prepare("SELECT body FROM restores WHERE timeline = ?1 AND ended IS NULL")?;
        let bodies =
            statement.query_map([self.number], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        let mut files = Tree::new();
        for body in bodies {
            let journal: Journal = serde_json::from_str(&body)?;
            let mut target = tree_of(db, journal.target)?;
            files.extend(journal.steps.iter().filter_map(|step| target.remove_entry(&fold(&step.path))));
        }
        Ok(files)
    }

    /// Put a version into a folder of its own in `place`. It appears there whole or
    /// not at all.
    pub fn recover(&self, version: i64, place: &Path, name: &str) -> Result<PathBuf, String> {
        let tree = self.tree(version).map_err(|error| sentence(&error.to_string()))?;
        check_name(name).map_err(|error| error.to_string())?;
        let new = new_place(place, name).map_err(|error| error.to_string())?;
        let draft = place.join(format!(".{name}.{}.recovering", std::process::id()));
        let io = |error: io::Error| format!("The folder could not be made, so nothing was recovered: {error}");
        fs::create_dir(&draft).map_err(io)?;
        let written = tree.values().try_for_each(|kept| {
            let bytes = self.history.bytes(kept).map_err(|error| sentence(&error.to_string()))?;
            let path = kept.path.split('/').try_fold(draft.clone(), |path, part| {
                check_name(part).map(|()| path.join(part)).map_err(|error| error.to_string())
            })?;
            fs::create_dir_all(path.parent().unwrap_or(&draft)).map_err(io)?;
            fs::File::create_new(&path)
                .and_then(|mut file| {
                    io::Write::write_all(&mut file, &bytes)?;
                    file.sync_all()
                })
                .map_err(io)
        });
        let arrived = written.and_then(|()| retry(|| crate::os::move_without_replacing(&draft, &new)).map_err(io));
        if let Err(error) = arrived {
            // Only what was just made here goes again.
            let _ = fs::remove_dir_all(&draft);
            return Err(error);
        }
        crate::rehearsal::trace("recovered", &tree.len().to_string());
        Ok(new)
    }
}

/// What is at the place of a file.
enum There {
    Nothing,
    File(ContentHash),
    /// A folder, for one.
    Other,
    /// Something is or may be there, and it cannot be read.
    Unread,
}

fn look_at(path: &Path) -> There {
    match retry(|| fs::read(path)) {
        Ok(bytes) => There::File(ContentHash::of(&bytes)),
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => There::Nothing,
        Err(_) if path.is_dir() => There::Other,
        Err(_) => There::Unread,
    }
}

/// See that a file can be written there: below the project, by its own name, and
/// not by way of a link.
pub(super) fn check_target(root: &Path, name: &str, is_there: bool) -> Result<(), Obstacle> {
    let refuse = |why: String| Err(Obstacle::Unsafe(why));
    crate::fence::check(&root.join(name)).map_err(|error| Obstacle::Unsafe(error.to_string()))?;
    let parts: Vec<Component> = Path::new(name).components().collect();
    let mut at = root.to_path_buf();
    for (index, part) in parts.iter().enumerate() {
        let Component::Normal(part) = part else { return refuse(format!("{name} is not in this project.")) };
        if let Err(error) = check_name(&part.to_string_lossy()) {
            return refuse(format!("{name}: {error}"));
        }
        at.push(part);
        let is_last = index + 1 == parts.len();
        match fs::symlink_metadata(&at) {
            Ok(data) if data.file_type().is_symlink() => {
                return refuse(format!("{name} is reached by a link to another place."));
            }
            Ok(data) if is_last && !(is_there && data.is_file()) => return Err(Obstacle::Taken),
            Ok(data) if !is_last && !data.is_dir() => return Err(Obstacle::Taken),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound && !(is_there && is_last) => {}
            Err(error) => return refuse(format!("{name}: {error}")),
        }
    }
    // Windows knows some files by a second, shorter name.
    let real = |path: &Path| fs::canonicalize(path).ok().map(|path| fold(&path.to_string_lossy()));
    if is_there
        && let (Some(root), Some(path)) = (real(root), real(&at))
        && path != format!("{}/{}", root.trim_end_matches('/'), fold(name))
    {
        return refuse(format!("{name} is another name of a file."));
    }
    Ok(())
}

/// Write a file that nothing here has open.
pub fn write_file(path: &Path, step: &Step, bytes: &[u8]) -> Result<(), FileError> {
    match step.before {
        Some(before) => files::replace(path, bytes, before).map(|_| ()),
        None => {
            let folder = path.parent().unwrap_or(path);
            let made = fs::create_dir_all(folder);
            made.map_err(|source| FileError::Io { path: folder.to_path_buf(), source })?;
            files::create(path, bytes).map(|_| ())
        }
    }
}

fn sentence(text: &str) -> String {
    let mut signs = text.chars();
    let first = signs.next().map(|sign| sign.to_uppercase().collect::<String>()).unwrap_or_default();
    let end = if text.ends_with('.') { "" } else { "." };
    format!("{first}{}{end}", signs.as_str())
}
