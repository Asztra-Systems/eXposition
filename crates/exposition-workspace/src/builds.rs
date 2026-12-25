//! Which build runs next, and which results still count.
//!
//! One build runs at a time and one waits. A newer request replaces the waiting
//! one and makes the running one superseded: whatever it produces, pages,
//! mappings and diagnostics alike, is dropped.
//!
//! Every build is written down with what went into it. The generated files are
//! those of the newest one, so only that one can be used again.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::files::ContentHash;
use crate::rehearsal::trace;
use crate::state::{PaperId, State, StateError};
use crate::tex::Diagnostic;

/// Orders builds: by the revision they compile, then by when they started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticket {
    pub revision: u64,
    run: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finished {
    Built,
    Failed,
    /// The inputs changed while it ran, or it was cancelled.
    Discarded,
}

/// What to do with a finished build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Show its pages.
    Show,
    /// Keep the pages on screen and show its diagnostics.
    Report,
    Ignore,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BuildQueue {
    runs: u64,
    running: Option<Ticket>,
    waiting: Option<u64>,
    shown: Option<Ticket>,
    failed: Option<Ticket>,
}

impl BuildQueue {
    /// Ask for a build of `revision`. Returns the ticket to start now; when
    /// there is none, a build is running and should be cancelled.
    pub fn request(&mut self, revision: u64) -> Option<Ticket> {
        if self.running.is_some() {
            self.waiting = Some(self.waiting.unwrap_or(0).max(revision));
            return None;
        }
        Some(self.start(revision))
    }

    fn start(&mut self, revision: u64) -> Ticket {
        self.runs += 1;
        let ticket = Ticket { revision, run: self.runs };
        self.running = Some(ticket);
        ticket
    }

    /// Judge the result of `ticket`, and say which build to start next.
    pub fn finished(&mut self, ticket: Ticket, result: Finished) -> (Verdict, Option<Ticket>) {
        let superseded = self.waiting.is_some() || self.running != Some(ticket);
        let newest = self.shown.max(self.failed).is_none_or(|known| ticket > known);
        let verdict = match result {
            _ if superseded || !newest => Verdict::Ignore,
            Finished::Built => {
                self.shown = Some(ticket);
                self.failed = None;
                Verdict::Show
            }
            Finished::Failed => {
                self.failed = Some(ticket);
                Verdict::Report
            }
            Finished::Discarded => Verdict::Ignore,
        };
        let mut next = None;
        if self.running == Some(ticket) {
            self.running = None;
            next = self.waiting.take().map(|revision| self.start(revision));
        }
        (verdict, next)
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// The revision whose pages are shown.
    pub fn shown_revision(&self) -> Option<u64> {
        self.shown.map(|ticket| ticket.revision)
    }

    /// Whether the newest judged build failed.
    pub fn has_failed(&self) -> bool {
        self.failed.is_some()
    }
}

/// How a recorded build ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildOutcome {
    Built { warnings: Vec<Diagnostic> },
    Failed(Vec<Diagnostic>),
    Discarded,
}

/// A file besides the paper that a build read from the paper's folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    path: PathBuf,
    /// Its size and time of change, or nothing when it is not there.
    stamp: Option<(u64, u128)>,
}

impl Input {
    pub fn of(path: &Path) -> Self {
        Self { path: path.to_path_buf(), stamp: stamp(path) }
    }
}

fn stamp(path: &Path) -> Option<(u64, u128)> {
    let data = std::fs::metadata(path).ok()?;
    Some((data.len(), data.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos()))
}

/// Records older than this many builds of a paper are dropped.
const KEPT: i64 = 500;

impl State {
    /// The outcome of the newest build, if it was of this source with this
    /// engine and nothing it read has changed since.
    pub(crate) fn known_build(
        &self,
        paper: &PaperId,
        source: ContentHash,
        engine: &str,
    ) -> Result<Option<BuildOutcome>, StateError> {
        let row = |row: &rusqlite::Row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        };
        let query = "SELECT source, engine, outcome, inputs FROM builds WHERE paper = ?1 ORDER BY number DESC LIMIT 1";
        let newest = self.db().query_row(query, [&paper.key], row).optional()?;
        let Some((built, with, Some(outcome), Some(inputs))) = newest else { return Ok(None) };
        let inputs: Vec<Input> = serde_json::from_str(&inputs)?;
        let same = built == source.to_string()
            && with == engine
            && inputs.iter().all(|input| stamp(&input.path) == input.stamp);
        Ok(if same { Some(serde_json::from_str(&outcome)?) } else { None })
    }

    /// Note that a build starts, which makes the files of the last one stale.
    pub(crate) fn build_started(&self, paper: &PaperId, source: ContentHash, engine: &str) -> Result<i64, StateError> {
        let db = self.db();
        db.execute(
            "INSERT INTO builds (paper, source, engine, process) VALUES (?1, ?2, ?3, ?4)",
            params![paper.key, source.to_string(), engine, std::process::id()],
        )?;
        let number = db.last_insert_rowid();
        db.execute("DELETE FROM builds WHERE paper = ?1 AND number <= ?2", params![paper.key, number - KEPT])?;
        trace("build started", &format!("{number} {source:?}"));
        Ok(number)
    }

    pub(crate) fn build_ended(
        &self,
        number: i64,
        launches: u32,
        outcome: &BuildOutcome,
        inputs: &[Input],
    ) -> Result<(), StateError> {
        self.db().execute(
            "UPDATE builds SET launches = ?2, outcome = ?3, inputs = ?4 WHERE number = ?1",
            params![number, launches, serde_json::to_string(outcome)?, serde_json::to_string(inputs)?],
        )?;
        let how = match outcome {
            BuildOutcome::Built { .. } => "built",
            BuildOutcome::Failed(_) => "failed",
            BuildOutcome::Discarded => "discarded",
        };
        trace("build ended", &format!("{number} {how} after {launches} launches"));
        Ok(())
    }

    /// How many builds of this source ran to an end, and how often the
    /// compiler was started for them.
    pub fn count_builds(&self, paper: &PaperId, source: ContentHash) -> Result<(u32, u32), StateError> {
        let query = "SELECT COUNT(*), COALESCE(SUM(launches), 0) FROM builds
                     WHERE paper = ?1 AND source = ?2 AND outcome IS NOT NULL AND outcome <> '\"Discarded\"'";
        let row = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?));
        Ok(self.db().query_row(query, params![paper.key, source.to_string()], row)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_during_a_build_coalesce_into_one() {
        let mut queue = BuildQueue::default();
        let first = queue.request(1).unwrap();
        assert_eq!(queue.request(2), None);
        assert_eq!(queue.request(3), None);
        assert_eq!(queue.request(4), None);
        let (verdict, next) = queue.finished(first, Finished::Built);
        assert_eq!(verdict, Verdict::Ignore, "superseded pages are dropped");
        let latest = next.unwrap();
        assert_eq!(latest.revision, 4);
        assert_eq!(queue.finished(latest, Finished::Built), (Verdict::Show, None));
        assert_eq!((queue.shown_revision(), queue.is_busy()), (Some(4), false));
    }

    #[test]
    fn a_failure_keeps_the_pages_and_a_later_success_clears_it() {
        let mut queue = BuildQueue::default();
        let good = queue.request(1).unwrap();
        queue.finished(good, Finished::Built);
        let broken = queue.request(2).unwrap();
        assert_eq!(queue.finished(broken, Finished::Failed), (Verdict::Report, None));
        assert_eq!((queue.shown_revision(), queue.has_failed()), (Some(1), true));
        let fixed = queue.request(3).unwrap();
        assert_eq!(queue.finished(fixed, Finished::Built), (Verdict::Show, None));
        assert_eq!((queue.shown_revision(), queue.has_failed()), (Some(3), false));
    }

    #[test]
    fn a_late_result_never_replaces_a_newer_one() {
        let mut queue = BuildQueue::default();
        let broken = queue.request(5).unwrap();
        queue.request(6);
        let (_, next) = queue.finished(broken, Finished::Discarded);
        let fixed = next.unwrap();
        queue.finished(fixed, Finished::Built);
        // The old run reports again after the newer pages are shown.
        assert_eq!(queue.finished(broken, Finished::Failed), (Verdict::Ignore, None));
        assert_eq!(queue.finished(broken, Finished::Built), (Verdict::Ignore, None));
        assert_eq!((queue.shown_revision(), queue.has_failed()), (Some(6), false));
    }

    #[test]
    fn a_late_result_does_not_disturb_the_running_build() {
        let mut queue = BuildQueue::default();
        let old = queue.request(1).unwrap();
        queue.request(2);
        let running = queue.finished(old, Finished::Discarded).1.unwrap();
        assert_eq!(queue.finished(old, Finished::Failed), (Verdict::Ignore, None));
        assert!(queue.is_busy());
        assert_eq!(queue.finished(running, Finished::Built).0, Verdict::Show);
    }
}
