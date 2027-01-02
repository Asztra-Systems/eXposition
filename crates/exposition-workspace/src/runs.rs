//! What was asked of Lemma and what became of it, as it is written down.
//!
//! A run is one request and its response. Its record holds the current state,
//! not a history: every change replaces it and raises `seq`, so a reader keeps
//! the record with the highest number and can neither miss nor repeat a part.
//! A run that ended never changes again.
//!
//! The record of an edit is separate, because the process that writes the file
//! writes it: first that it is about to, then that it did. If it dies in
//! between, the file itself tells which of the two happened.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::changes::{AppliedChange, Proposal};
use crate::files::{ContentHash, FileError};
use crate::rehearsal::{Hold, trace};
use crate::state::{Lock, PaperId, State, StateError};
use crate::tex::Diagnostic;

/// The two prompts Lemma's script knows.
pub const QUESTION: &str = "Is this true?";
pub const REQUEST: &str = "Add the missing hypothesis and correct the proof.";

/// Text selected on the page when the question was asked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passage {
    pub file: String,
    /// As it reads on the page.
    pub text: String,
    /// Where it was, such as `main.tex · line 96`.
    pub place: String,
    /// Its LaTeX source, by which it can be found again.
    pub source: Option<String>,
}

/// How far a run got. This is kept when the run ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Stage {
    /// Written down by the desktop. Lemma has not confirmed it.
    Sent,
    /// Lemma wrote it down and works on it.
    Accepted,
    /// The edits are ready to be applied.
    Prepared,
    /// The edits wait for a window that has the paper open but does not answer.
    Paused,
    /// The edits are in the file, which is being compiled.
    Checking,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum End {
    /// Paragraphs; `$…$` marks mathematics.
    Answered(Vec<String>),
    Corrected,
    /// This part had changed, so nothing was applied.
    Withheld(String),
    /// The file holds something that is neither the text before the edit nor
    /// the text after it.
    Unclear,
    /// The researcher stopped it.
    Stopped,
    Interrupted(Cause),
    /// It could not be done, for this reason.
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cause {
    LemmaEnded,
    Quit,
    NeverReceived,
    /// The window that was to look something up is gone.
    WindowLeft,
}

/// The edits Lemma prepared.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub intent: String,
    pub done: String,
    /// The open document whose revision the proposal counts by.
    pub document: String,
    pub proposal: Proposal,
}

/// The goal of a proof as Lean reported it, passed on by the desktop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inspection {
    pub declaration: String,
    /// Where it was read, such as `Demo/Order.lean · line 12`.
    pub place: String,
    /// The tactic that the goals are open at.
    pub tactic: String,
    /// `None` where Lean knows of no proof, and none where it is complete.
    pub goals: Option<Vec<String>>,
}

/// How the paper compiled with the edits in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Check {
    Built,
    Failed(Vec<Diagnostic>),
    /// For this reason it was not compiled.
    Skipped(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub seq: u64,
    pub paper: PathBuf,
    /// The folder whose history the edits belong to.
    #[serde(default)]
    pub project: Option<PathBuf>,
    pub prompt: String,
    pub passage: Option<Passage>,
    pub stage: Stage,
    pub plan: Option<Plan>,
    pub check: Option<Check>,
    #[serde(default)]
    pub inspection: Option<Inspection>,
    pub end: Option<End>,
    /// Joined in when the run is read.
    #[serde(default)]
    pub edit: Option<Edit>,
}

impl Run {
    pub fn new(paper: &Path, prompt: String, passage: Option<Passage>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            seq: 0,
            paper: paper.to_path_buf(),
            project: None,
            prompt,
            passage,
            stage: Stage::Sent,
            plan: None,
            check: None,
            inspection: None,
            end: None,
            edit: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Standing {
    /// About to be written. After a crash, nobody knows yet whether it was.
    Writing,
    Written,
    /// It cannot be told whether the text in the file is Lemma's.
    Unclear,
}

/// Lemma's edit of a file, recorded by the process that wrote it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub run: String,
    pub standing: Standing,
    /// The file before and after the write.
    pub before: ContentHash,
    pub after: ContentHash,
    /// Where each change is in the file after the write.
    pub changes: Vec<AppliedChange>,
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    State(#[from] StateError),
}

impl State {
    /// Write a request down before it is sent.
    pub fn add_run(&self, run: &Run) -> Result<(), StateError> {
        insert(&self.db(), run)
    }

    /// Take a request on. Only the first delivery of it returns true.
    pub fn accept(&self, run: &Run) -> Result<bool, StateError> {
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        let first = match read(&transaction, &run.id)? {
            None => {
                insert(&transaction, &Run { stage: Stage::Accepted, seq: 1, ..run.clone() })?;
                true
            }
            Some(known) if known.stage == Stage::Sent && known.end.is_none() => {
                replace(&transaction, &Run { stage: Stage::Accepted, seq: known.seq + 1, ..known })?;
                true
            }
            Some(_) => false,
        };
        transaction.commit()?;
        trace(if first { "accepted" } else { "repeated" }, &run.id);
        Ok(first)
    }

    /// Change the record of a run and return the new one. A run that ended
    /// stays as it is.
    pub fn change_run(&self, id: &str, change: impl FnOnce(&mut Run)) -> Result<Option<Run>, StateError> {
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        let Some(mut run) = read(&transaction, id)? else { return Ok(None) };
        if run.end.is_none() {
            change(&mut run);
            run.seq += 1;
            replace(&transaction, &run)?;
            transaction.commit()?;
            let end = run.end.as_ref().map(|end| format!(" {end:?}")).unwrap_or_default();
            trace("run", &format!("{id} {} {:?}{}", run.seq, run.stage, end.chars().take(60).collect::<String>()));
        }
        Ok(Some(run))
    }

    pub fn run(&self, id: &str) -> Result<Option<Run>, StateError> {
        read(&self.db(), id)
    }

    /// The conversation about a paper, oldest first.
    pub fn runs(&self, paper: &PaperId) -> Result<Vec<Run>, StateError> {
        self.read_runs("SELECT id FROM runs WHERE paper = ?1 ORDER BY number", &paper.key)
    }

    fn read_runs(&self, query: &str, parameter: &str) -> Result<Vec<Run>, StateError> {
        let db = self.db();
        let ids = db.prepare(query)?.query_map([parameter], |row| row.get(0))?.collect::<Result<Vec<String>, _>>()?;
        ids.iter().filter_map(|id| read(&db, id).transpose()).collect()
    }

    /// Whether Lemma is at work on something in this folder.
    pub fn is_worked_on(&self, folder: &Path) -> Result<bool, StateError> {
        // Taking Lemma's lock proves that it is not running.
        if let Ok(Some(_ended)) = Lock::try_take(&self.lemma_lock()) {
            self.end_abandoned_runs()?;
        }
        let open = self.read_runs("SELECT id FROM runs WHERE ended = 0 AND ?1 = ''", "")?;
        Ok(open.iter().any(|run| run.stage != Stage::Sent && crate::project::is_within(folder, &run.paper)))
    }

    /// End the runs that nobody works on any more. The caller holds Lemma's
    /// lock, which proves it. Requests that never reached Lemma are left to
    /// the desktop, which may just be sending one.
    pub fn end_abandoned_runs(&self) -> Result<(), StateError> {
        for run in self.read_runs("SELECT id FROM runs WHERE ended = 0 AND ?1 = ''", "")? {
            if run.stage != Stage::Sent {
                self.change_run(&run.id, |run| run.end = Some(End::Interrupted(Cause::LemmaEnded)))?;
            }
        }
        Ok(())
    }

    /// Write a file that has Lemma's edit in it, and the record of that.
    pub fn save_edit(
        &self,
        edit: &Edit,
        save: impl FnOnce() -> Result<ContentHash, FileError>,
    ) -> Result<ContentHash, EditError> {
        self.put_edit(edit)?;
        let hash = match save() {
            Ok(hash) => hash,
            Err(error) => {
                self.drop_edit(&edit.run)?;
                return Err(error.into());
            }
        };
        Hold::Written.wait(self.folder(), &edit.run, || false);
        self.put_edit(&Edit { standing: Standing::Written, after: hash, ..edit.clone() })?;
        Ok(hash)
    }

    fn put_edit(&self, edit: &Edit) -> Result<(), StateError> {
        let standing = format!("{:?}", edit.standing);
        self.db().execute(
            "INSERT OR REPLACE INTO edits (run, paper, standing, body)
             VALUES (?1, (SELECT paper FROM runs WHERE id = ?1), ?2, ?3)",
            params![edit.run, standing, serde_json::to_string(edit)?],
        )?;
        trace("edit", &format!("{} {standing} {:?} to {:?}", edit.run, edit.before, edit.after));
        Ok(())
    }

    fn drop_edit(&self, run: &str) -> Result<(), StateError> {
        self.db().execute("DELETE FROM edits WHERE run = ?1", [run])?;
        trace("edit", &format!("{run} not written"));
        Ok(())
    }

    /// Find out what became of every write to this paper that was announced
    /// and never confirmed. The caller holds the paper's lock, so nobody is
    /// writing it now.
    pub fn settle_edits(&self, paper: &PaperId, path: &Path) -> Result<(), StateError> {
        let query = "SELECT run FROM edits WHERE paper = ?1 AND standing = 'Writing'";
        for run in self.read_runs(query, &paper.key)? {
            let Some(edit) = run.edit else { continue };
            let bytes = fs::read(path)?;
            let now = ContentHash::of(&bytes);
            let text = String::from_utf8_lossy(&bytes);
            let untouched = run.plan.is_some_and(|plan| plan.proposal.find(&text).is_ok());
            if now == edit.after {
                self.put_edit(&Edit { standing: Standing::Written, ..edit })?;
            } else if now == edit.before || untouched {
                self.drop_edit(&edit.run)?;
            } else {
                self.put_edit(&Edit { standing: Standing::Unclear, ..edit })?;
            }
        }
        Ok(())
    }
}

/// Takes the write lock at once, so what is read stays true until the write.
fn begin(db: &mut Connection) -> Result<Transaction<'_>, StateError> {
    Ok(db.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

fn insert(db: &Connection, run: &Run) -> Result<(), StateError> {
    db.execute(
        "INSERT INTO runs (id, paper, ended, body) VALUES (?1, ?2, ?3, ?4)",
        params![run.id, PaperId::of(&run.paper).key, run.end.is_some(), body(run)?],
    )?;
    Ok(())
}

fn replace(db: &Connection, run: &Run) -> Result<(), StateError> {
    db.execute("UPDATE runs SET ended = ?2, body = ?3 WHERE id = ?1", params![run.id, run.end.is_some(), body(run)?])?;
    Ok(())
}

fn body(run: &Run) -> Result<String, StateError> {
    Ok(serde_json::to_string(&Run { edit: None, ..run.clone() })?)
}

fn read(db: &Connection, id: &str) -> Result<Option<Run>, StateError> {
    let query = "SELECT runs.body, edits.body FROM runs LEFT JOIN edits ON edits.run = runs.id WHERE runs.id = ?1";
    let row = |row: &rusqlite::Row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?));
    let Some((run, edit)) = db.query_row(query, [id], row).optional()? else { return Ok(None) };
    let mut run: Run = serde_json::from_str(&run)?;
    run.edit = edit.map(|edit| serde_json::from_str(&edit)).transpose()?;
    Ok(Some(run))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::changes::{ChangeState, ProposedEdit};
    use crate::files;

    struct Desk {
        state: Arc<State>,
        path: PathBuf,
        run: Run,
        /// Last, so that what is open in it is closed first.
        _dir: tempfile::TempDir,
    }

    const BEFORE: &str = "A claim.\nA proof.\n";
    const AFTER: &str = "A true claim.\nA proof.\n";

    /// A paper, and an accepted request with a prepared edit of it.
    fn desk() -> Desk {
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(&dir.path().join("state")).unwrap();
        let path = dir.path().join("main.tex");
        fs::write(&path, BEFORE).unwrap();
        let run = Run::new(&path, "Correct this.".into(), None);
        assert!(state.accept(&run).unwrap());
        let edits = vec![ProposedEdit {
            label: "Claim".into(),
            target: 2..7,
            before: "claim".into(),
            after: "true claim".into(),
        }];
        let plan = Plan {
            intent: String::new(),
            done: String::new(),
            document: String::new(),
            proposal: Proposal { revision: 0, edits },
        };
        let run = state.change_run(&run.id, |run| run.plan = Some(plan)).unwrap().unwrap();
        Desk { _dir: dir, state, path, run }
    }

    impl Desk {
        fn edit(&self) -> Edit {
            let change = AppliedChange {
                label: "Claim".into(),
                before: "claim".into(),
                after: "true claim".into(),
                range: 2..12,
                state: ChangeState::Applied,
                near: None,
            };
            Edit {
                run: self.run.id.clone(),
                standing: Standing::Writing,
                before: ContentHash::of(BEFORE.as_bytes()),
                after: ContentHash::of(AFTER.as_bytes()),
                changes: vec![change],
            }
        }

        /// What the record says after someone found an unconfirmed write.
        fn settled(&self) -> Option<Standing> {
            self.state.settle_edits(&PaperId::of(&self.path), &self.path).unwrap();
            self.state.run(&self.run.id).unwrap().unwrap().edit.map(|edit| edit.standing)
        }
    }

    #[test]
    fn a_request_is_taken_on_once() {
        let desk = desk();
        let Desk { state, run, path, .. } = &desk;
        assert!(!state.accept(run).unwrap(), "the same request again");
        let sent = Run::new(path, "Another.".into(), None);
        state.add_run(&sent).unwrap();
        assert!(state.accept(&sent).unwrap(), "the desktop wrote it down before it was sent");
        assert!(!state.accept(&sent).unwrap());
        let ids: Vec<_> = state.runs(&PaperId::of(path)).unwrap().into_iter().map(|run| run.id).collect();
        assert_eq!(ids, [run.id.clone(), sent.id]);
    }

    #[test]
    fn a_run_that_ended_never_changes_again() {
        let desk = desk();
        let Desk { state, run, .. } = &desk;
        let ended = state.change_run(&run.id, |run| run.end = Some(End::Stopped)).unwrap().unwrap();
        let late = state.change_run(&run.id, |run| run.end = Some(End::Corrected)).unwrap().unwrap();
        assert_eq!((late.seq, late.end), (ended.seq, Some(End::Stopped)));
        assert!(!state.accept(run).unwrap());
    }

    #[test]
    fn abandoned_runs_end_with_the_progress_they_made() {
        let desk = desk();
        let Desk { state, run, path, .. } = &desk;
        state.change_run(&run.id, |run| run.stage = Stage::Prepared).unwrap();
        let sent = Run::new(path, "Being sent.".into(), None);
        state.add_run(&sent).unwrap();
        state.end_abandoned_runs().unwrap();
        let run = state.run(&run.id).unwrap().unwrap();
        assert_eq!((run.stage, run.end), (Stage::Prepared, Some(End::Interrupted(Cause::LemmaEnded))));
        assert_eq!(state.run(&sent.id).unwrap().unwrap().end, None);
    }

    #[test]
    fn a_folder_is_worked_on_until_the_run_in_it_ends() {
        let desk = desk();
        let Desk { state, run, path, .. } = &desk;
        let (folder, other) = (path.parent().unwrap(), path.with_file_name("other"));
        // Somebody holds the lock of Lemma, so it is there.
        let lemma = Lock::try_take(&state.lemma_lock()).unwrap().unwrap();
        state.change_run(&run.id, |run| run.stage = Stage::Prepared).unwrap();
        assert!(state.is_worked_on(folder).unwrap() && !state.is_worked_on(&other).unwrap());
        // It is gone, and its run with it.
        drop(lemma);
        assert!(!state.is_worked_on(folder).unwrap());
        assert_eq!(state.run(&run.id).unwrap().unwrap().end, Some(End::Interrupted(Cause::LemmaEnded)));
    }

    #[test]
    fn an_edit_is_recorded_around_the_write() {
        let desk = desk();
        let edit = desk.edit();
        let save = || {
            let run = desk.state.run(&desk.run.id).unwrap().unwrap();
            assert_eq!(run.edit.unwrap().standing, Standing::Writing, "announced before the file changes");
            files::save(&desk.path, AFTER, false, edit.before)
        };
        assert_eq!(desk.state.save_edit(&edit, save).unwrap(), edit.after);
        assert_eq!(desk.settled(), Some(Standing::Written));
        // A write that fails leaves no claim behind.
        assert!(desk.state.save_edit(&edit, || files::save(&desk.path, BEFORE, false, edit.before)).is_err());
        assert_eq!(desk.settled(), None);
    }

    #[test]
    fn the_file_tells_what_became_of_an_unconfirmed_write() {
        let desk = desk();
        // The process died after it replaced the file.
        desk.state.put_edit(&desk.edit()).unwrap();
        fs::write(&desk.path, AFTER).unwrap();
        assert_eq!(desk.settled(), Some(Standing::Written));
        // It died before.
        desk.state.put_edit(&desk.edit()).unwrap();
        fs::write(&desk.path, BEFORE).unwrap();
        assert_eq!(desk.settled(), None);
        // Before, and something else changed the file elsewhere since.
        desk.state.put_edit(&desk.edit()).unwrap();
        fs::write(&desk.path, format!("New.\n{BEFORE}")).unwrap();
        assert_eq!(desk.settled(), None);
        // The text is there, but who wrote this file is not known.
        desk.state.put_edit(&desk.edit()).unwrap();
        fs::write(&desk.path, format!("New.\n{AFTER}")).unwrap();
        assert_eq!(desk.settled(), Some(Standing::Unclear));
    }
}
