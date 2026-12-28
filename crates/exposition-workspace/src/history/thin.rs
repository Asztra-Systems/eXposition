//! Taking away the versions that nobody misses.
//!
//! The more time has passed, the fewer points of it are needed: each five minutes
//! of the last day, each hour of the last week, each day of three months, and each
//! week before. A version with a name, the newest one, what the last restore
//! replaced and whatever is in use always stay. If the file still grows beyond its
//! ceiling, the oldest go first.

use std::collections::HashSet;

use rusqlite::Connection;

use super::capture::changes_between;
use super::{
    Author, Change, Happened, History, Reason, Result, Timeline, Version, begin, fold, held, release, tree_of,
};

/// So much of the disk the versions of all projects may take. A paper with its
/// figures needs a hundredth of it for a year.
pub const CEILING: u64 = 512 << 20;

const HOUR: u64 = 60 * 60 * 1000;
const DAY: u64 = 24 * HOUR;

/// How much the history holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    /// All files of all versions, as if each were a copy.
    pub logical: u64,
    /// The contents that differ, before and after they are packed.
    pub distinct: u64,
    pub packed: u64,
    /// The file, without the room in it that is free again.
    pub on_disk: u64,
    pub ceiling: u64,
}

impl Usage {
    /// What may not be taken away is more than there is room for.
    pub fn is_over(&self) -> bool {
        self.on_disk > self.ceiling
    }
}

/// The stretch of time that keeps only one version. None in the last day.
fn stretch(made: u64, now: u64) -> Option<(u64, u64)> {
    let length = match now.saturating_sub(made) {
        age if age < DAY => return None,
        age if age < 7 * DAY => HOUR,
        age if age < 90 * DAY => DAY,
        _ => 7 * DAY,
    };
    Some((length, made / length))
}

fn size(db: &Connection) -> Result<u64> {
    let ask = |name: &str| db.query_row(&format!("PRAGMA {name}"), [], |row| row.get::<_, u64>(0));
    Ok((ask("page_count")? - ask("freelist_count")?) * ask("page_size")?)
}

impl History {
    pub fn set_ceiling(&self, bytes: u64) {
        self.ceiling.store(bytes, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn usage(&self) -> Result<Usage> {
        let db = self.db();
        let ask = |query: &str| db.query_row(query, [], |row| row.get::<_, u64>(0));
        Ok(Usage {
            logical: ask(
                "SELECT COALESCE(SUM(contents.size), 0) FROM files JOIN contents ON contents.number = files.content",
            )?,
            distinct: ask("SELECT COALESCE(SUM(size), 0) FROM contents")?,
            packed: ask("SELECT COALESCE(SUM(LENGTH(packed)), 0) FROM contents")?,
            on_disk: size(&db)?,
            ceiling: self.ceiling.load(std::sync::atomic::Ordering::Relaxed),
        })
    }

    /// Take away what is not needed any more. Returns how many versions went.
    pub fn thin(&self) -> Result<usize> {
        let now = self.now();
        let ceiling = self.ceiling.load(std::sync::atomic::Ordering::Relaxed);
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        let timelines: Vec<i64> = transaction
            .prepare("SELECT number FROM timelines")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut count = 0;
        // What may go if there is no room, the oldest first.
        let mut spare: Vec<(u64, i64, i64)> = Vec::new();
        for timeline in timelines {
            let versions = versions(&transaction, timeline)?;
            let needed = self.needed(&transaction, timeline, &versions)?;
            let mut taken = HashSet::new();
            let mut gone = Vec::new();
            for version in versions.iter().rev() {
                let stretch = stretch(version.made, now);
                let is_first = stretch.is_none_or(|stretch| taken.insert(stretch));
                if needed.contains(&version.number) {
                    continue;
                }
                if is_first || version.reason == Reason::Original {
                    spare.push((version.made, timeline, version.number));
                } else {
                    gone.push(version.number);
                }
            }
            // From the oldest on, so that each is taken up by one that stays.
            for version in gone.into_iter().rev() {
                remove(&transaction, timeline, version)?;
                count += 1;
            }
        }
        if size(&transaction)? > ceiling {
            spare.sort();
            for (_, timeline, version) in spare {
                remove(&transaction, timeline, version)?;
                count += 1;
                if size(&transaction)? <= ceiling {
                    break;
                }
            }
        }
        transaction.commit()?;
        if count > 0 {
            held(&self.newest).clear();
            // Give the room back. Another process may be reading; then it is later.
            for step in ["PRAGMA incremental_vacuum", "PRAGMA wal_checkpoint(TRUNCATE)"] {
                // It goes on only for as long as it is asked for the next row.
                let _ = db.prepare(step).and_then(|mut step| {
                    let mut rows = step.query([])?;
                    while rows.next()?.is_some() {}
                    Ok(())
                });
            }
            crate::rehearsal::trace("versions thinned", &count.to_string());
        }
        Ok(count)
    }

    /// The versions of a project that have to stay.
    fn needed(&self, db: &Connection, timeline: i64, versions: &[Version]) -> Result<HashSet<i64>> {
        let mut needed = held(&self.in_use).clone();
        needed.extend(versions.iter().filter(|version| version.name.is_some()).map(|version| version.number));
        needed.extend(versions.last().map(|version| version.number));
        needed.extend(versions.iter().rev().find(|version| version.is_before_restore).map(|version| version.number));
        needed.extend(super::restore::used(db, timeline)?);
        Ok(needed)
    }
}

/// The versions of a project, the oldest first.
fn versions(db: &Connection, timeline: i64) -> Result<Vec<Version>> {
    let query = format!("SELECT {} FROM versions WHERE timeline = ?1 ORDER BY number", super::COLUMNS);
    let mut statement = db.prepare(&query)?;
    statement.query_map([timeline], super::read_version)?.map(|version| version?).collect()
}

/// Take a version away. The next one then tells of the changes of both.
fn remove(db: &Connection, timeline: i64, number: i64) -> Result<()> {
    let near = |query: &str| db.query_row(query, [timeline, number], |row| row.get::<_, Option<i64>>(0));
    let before = near("SELECT MAX(number) FROM versions WHERE timeline = ?1 AND number < ?2")?;
    let after = near("SELECT MIN(number) FROM versions WHERE timeline = ?1 AND number > ?2")?;
    if let (Some(before), Some(after)) = (before, after) {
        let query = format!("SELECT {} FROM versions WHERE number = ?1", super::COLUMNS);
        let gone = db.query_row(&query, [number], super::read_version)??;
        let next = db.query_row(&query, [after], super::read_version)??;
        let all: Vec<&Change> = gone.changes.iter().chain(&next.changes).collect();
        let by = |key: &str| {
            let names = |change: &Change| {
                let from = match &change.happened {
                    Happened::Moved { from, .. } => Some(fold(from)),
                    _ => None,
                };
                fold(&change.path) == key || from.is_some_and(|from| from == key)
            };
            // Who changed a file before it was moved is under its old path.
            let own: Vec<&&Change> = all.iter().filter(|change| names(change)).collect();
            let earlier = own.iter().filter_map(|change| match &change.happened {
                Happened::Moved { from, .. } => Some(fold(from)),
                _ => None,
            });
            let earlier: Vec<String> = earlier.collect();
            let more = all.iter().filter(|change| earlier.contains(&fold(&change.path)));
            let mut by: Vec<Author> = own.into_iter().chain(more).flat_map(|change| change.by.clone()).collect();
            by.sort();
            by.dedup();
            by
        };
        let changes = changes_between(&tree_of(db, before)?, &tree_of(db, after)?, by);
        let mut runs = [gone.runs, next.runs].concat();
        runs.sort();
        runs.dedup();
        let body: String = db.query_row("SELECT body FROM versions WHERE number = ?1", [after], |row| row.get(0))?;
        let mut body: super::Body = serde_json::from_str(&body)?;
        (body.changes, body.runs) = (changes, runs);
        db.execute(
            "UPDATE versions SET body = ?2 WHERE number = ?1",
            rusqlite::params![after, serde_json::to_string(&body)?],
        )?;
    }
    let query = "SELECT content FROM files WHERE version = ?1 UNION SELECT pdf FROM versions WHERE number = ?1 AND pdf IS NOT NULL";
    let contents: Vec<i64> =
        db.prepare(query)?.query_map([number], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
    db.execute("DELETE FROM files WHERE version = ?1", [number])?;
    db.execute("DELETE FROM versions WHERE number = ?1", [number])?;
    contents.into_iter().try_for_each(|content| release(db, content))
}

impl Timeline {
    /// Give up the pages that were kept with a version.
    pub fn drop_pdf(&self, version: i64) -> Result<()> {
        let mut db = self.history.db();
        let transaction = begin(&mut db)?;
        let query = "SELECT pdf FROM versions WHERE timeline = ?1 AND number = ?2 AND pdf IS NOT NULL";
        let content: Vec<i64> = transaction
            .prepare(query)?
            .query_map([self.number, version], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        transaction.execute("UPDATE versions SET pdf = NULL WHERE number = ?1", [version])?;
        content.into_iter().try_for_each(|content| release(&transaction, content))?;
        self.commit(transaction)
    }
}
