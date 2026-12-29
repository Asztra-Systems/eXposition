//! Which build runs next, and which results still count.
//!
//! One build runs at a time and one waits. A newer request replaces the waiting
//! one and makes the running one superseded: whatever it produces, pages,
//! mappings and diagnostics alike, is dropped.
//!
//! Every build is written down with what went into it. The generated files are
//! those of the newest one, so only that one can be used again.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::files::ContentHash;
use crate::rehearsal::trace;
use crate::state::{PaperId, State, StateError};
use crate::tex::Diagnostic;

/// Orders builds: by the request they answer, then by when they started. Any
/// saved file of the manuscript makes a request, so the revision of the main
/// document says nothing about the order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticket {
    pub request: u64,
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
    /// Ask for a build of what is saved now. Requests are numbered as they are
    /// made. Returns the ticket to start now; when there is none, a build is
    /// running and should be cancelled.
    pub fn request(&mut self, request: u64) -> Option<Ticket> {
        if self.running.is_some() {
            self.waiting = Some(self.waiting.unwrap_or(0).max(request));
            return None;
        }
        Some(self.start(request))
    }

    fn start(&mut self, request: u64) -> Ticket {
        self.runs += 1;
        let ticket = Ticket { request, run: self.runs };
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
            next = self.waiting.take().map(|request| self.start(request));
        }
        (verdict, next)
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// The request whose pages are shown.
    pub fn shown_request(&self) -> Option<u64> {
        self.shown.map(|ticket| ticket.request)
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

/// A file besides the main document that a build read, or looked for in vain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    path: PathBuf,
    /// Its size and time of change, or nothing when it is not there.
    stamp: Option<(u64, u128)>,
    /// Two files can have the same size and time, and trade places. Large ones,
    /// such as figures, are only told apart by those.
    #[serde(default)]
    content: Option<ContentHash>,
}

const LARGE: u64 = 4 * 1024 * 1024;

impl Input {
    pub fn of(path: &Path) -> Self {
        let stamp = stamp(path);
        let is_read = stamp.is_some_and(|(size, _)| size <= LARGE);
        let content = is_read.then(|| std::fs::read(path).ok()).flatten().map(|bytes| ContentHash::of(&bytes));
        Self { path: path.to_path_buf(), stamp, content }
    }

    /// A file that was read and held this then. Nothing if it is another by now.
    pub fn known(path: &Path, hash: ContentHash) -> Option<Self> {
        let input = Self::of(path);
        (input.hash() == Some(hash)).then_some(input)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_there(&self) -> bool {
        self.stamp.is_some()
    }

    /// What was in it when it was read, or is in it now if that is all that is known.
    pub fn hash(&self) -> Option<ContentHash> {
        self.content.or_else(|| Some(ContentHash::of(&std::fs::read(&self.path).ok()?)))
    }

    /// Whether it was certainly last changed before `time`. The clock that files
    /// are dated by is less exact than the one that is asked for the time.
    pub fn is_older_than(&self, time: SystemTime) -> bool {
        const INEXACT: Duration = Duration::from_millis(50);
        let time = (time - INEXACT).duration_since(UNIX_EPOCH).map_or(0, |time| time.as_nanos());
        self.stamp.is_some_and(|(_, changed)| changed < time)
    }
}

pub(crate) fn stamp(path: &Path) -> Option<(u64, u128)> {
    let data = std::fs::metadata(path).ok()?;
    Some((data.len(), data.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos()))
}

/// What a list of files says, or nothing if there is none.
pub(crate) fn read_paths(list: &Path) -> Vec<PathBuf> {
    std::fs::read(list).ok().and_then(|list| serde_json::from_slice(&list).ok()).unwrap_or_default()
}

/// Records older than this many builds of a paper are dropped.
const KEPT: i64 = 500;

/// A build that has ended.
pub(crate) struct Known {
    pub number: i64,
    pub outcome: BuildOutcome,
    pub inputs: Vec<Input>,
}

impl State {
    /// The outcome of the newest build with what it read, if it was of this
    /// source with this engine and nothing it read has changed since.
    pub(crate) fn known_build(
        &self,
        paper: &PaperId,
        source: ContentHash,
        engine: &str,
    ) -> Result<Option<Known>, StateError> {
        let row = |row: &rusqlite::Row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
            ))
        };
        let query =
            "SELECT source, engine, outcome, inputs, number FROM builds WHERE paper = ?1 ORDER BY number DESC LIMIT 1";
        let newest = self.db().query_row(query, [&paper.key], row).optional()?;
        let Some((built, with, Some(outcome), Some(inputs), number)) = newest else { return Ok(None) };
        let inputs: Vec<Input> = serde_json::from_str(&inputs)?;
        let same = built == source.to_string()
            && with == engine
            && inputs.iter().all(|input| Input::of(&input.path) == *input);
        let outcome: BuildOutcome = serde_json::from_str(&outcome)?;
        Ok((same && outcome != BuildOutcome::Discarded).then_some(Known { number, outcome, inputs }))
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

    /// What the last good build of a paper read, or looked for in vain.
    pub(crate) fn last_good_inputs(&self, paper: &PaperId) -> Result<Vec<Input>, StateError> {
        let query =
            "SELECT inputs FROM builds WHERE paper = ?1 AND outcome LIKE '{\"Built\"%' ORDER BY number DESC LIMIT 1";
        let inputs: Option<String> = self.db().query_row(query, [&paper.key], |row| row.get(0)).optional()?;
        Ok(inputs.map(|inputs| serde_json::from_str(&inputs)).transpose()?.unwrap_or_default())
    }

    /// The files that a paper is made of as far as builds know, without the main
    /// document.
    pub fn inputs_of(&self, paper: &PaperId) -> Vec<PathBuf> {
        let inputs = self.last_good_inputs(paper).unwrap_or_default();
        let recorded = inputs.into_iter().filter(Input::is_there).map(|input| input.path);
        recorded.chain(read_paths(&self.read_by(paper)).into_iter().filter(|path| path.is_file())).collect()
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
        assert_eq!(latest.request, 4);
        assert_eq!(queue.finished(latest, Finished::Built), (Verdict::Show, None));
        assert_eq!((queue.shown_request(), queue.is_busy()), (Some(4), false));
    }

    #[test]
    fn a_failure_keeps_the_pages_and_a_later_success_clears_it() {
        let mut queue = BuildQueue::default();
        let good = queue.request(1).unwrap();
        queue.finished(good, Finished::Built);
        let broken = queue.request(2).unwrap();
        assert_eq!(queue.finished(broken, Finished::Failed), (Verdict::Report, None));
        assert_eq!((queue.shown_request(), queue.has_failed()), (Some(1), true));
        let fixed = queue.request(3).unwrap();
        assert_eq!(queue.finished(fixed, Finished::Built), (Verdict::Show, None));
        assert_eq!((queue.shown_request(), queue.has_failed()), (Some(3), false));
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
        assert_eq!((queue.shown_request(), queue.has_failed()), (Some(6), false));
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
