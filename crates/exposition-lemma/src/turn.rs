//! One request from its acceptance to its end.
//!
//! Each step is written down before anyone is told, and the researcher's wish
//! to stop is checked before each one.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use exposition_workspace::builds::BuildOutcome;
use exposition_workspace::changes::Rejection;
use exposition_workspace::files::{self, ContentHash, FileError};
use exposition_workspace::history::Author;
use exposition_workspace::history::capture::Save;
use exposition_workspace::rehearsal::Hold;
use exposition_workspace::runs::{Cause, Check, Edit, EditError, End, Plan, Run, Stage, Standing};
use exposition_workspace::state::{Lock, PaperId};
use exposition_workspace::tex::{CancelFlag, Effort, Engine, Job, Toolchain};
use exposition_workspace::typst;
use exposition_workspace::wire::{Applied, Ask};

use crate::runtime::Runtime;
use crate::script::{self, Question, Reply};

/// The script takes a moment, as a model would.
const THINKING: Duration = Duration::from_millis(700);
const EDITING: Duration = Duration::from_millis(1100);
/// A window that closes lets go of the paper a little after its connection.
const LEAVING: Duration = Duration::from_millis(1500);
/// How often a paper that changes during its build is tried again.
const TRIES: u32 = 20;

pub fn take(runtime: &Runtime, ask: &Ask, cancel: CancelFlag) {
    let turn = Turn { runtime, id: &ask.run.id, path: &ask.run.paper, paper: PaperId::of(&ask.run.paper), cancel };
    let end = turn.work(ask).unwrap_or_else(|end| end);
    turn.update(|run| run.end = Some(end));
    runtime.turn_ended();
}

struct Turn<'a> {
    runtime: &'a Runtime,
    id: &'a str,
    path: &'a Path,
    paper: PaperId,
    cancel: CancelFlag,
}

fn trouble(error: impl std::fmt::Display) -> End {
    End::Failed(format!("Lemma had to stop here: {error}"))
}

impl Turn<'_> {
    fn work(&self, ask: &Ask) -> Result<End, End> {
        Hold::Accepted.wait(self.runtime.state.folder(), self.id, || self.cancel.is_cancelled());
        // This is what confirms the request.
        if let Ok(Some(run)) = self.runtime.state.run(self.id) {
            self.runtime.tell(&run);
        }
        self.pause(THINKING)?;
        let reply = script::reply(&Question {
            prompt: &ask.run.prompt,
            source: &ask.source,
            revision: ask.revision,
            passage: ask.passage.clone(),
        });
        let (intent, done, proposal) = match reply {
            Reply::Answer(paragraphs) => {
                return Ok(End::Answered(paragraphs.into_iter().map(str::to_owned).collect()));
            }
            Reply::Inspect(declaration) => return self.inspect(&declaration),
            Reply::Edits { intent, done, proposal } => (intent.to_owned(), done.to_owned(), proposal),
        };
        let plan = Plan { intent, done, document: ask.document.clone(), proposal };
        self.update(|run| {
            run.stage = Stage::Prepared;
            run.plan = Some(plan.clone());
        });
        self.pause(EDITING)?;
        Hold::Edits.wait(self.runtime.state.folder(), self.id, || self.cancel.is_cancelled());
        let unsaved = self.edit(&plan)?;
        self.update(|run| run.stage = Stage::Checking);
        self.go_on()?;
        let check = match unsaved {
            Some(reason) => Check::Skipped(reason),
            None => self.check()?,
        };
        self.update(|run| run.check = Some(check));
        Ok(End::Corrected)
    }

    /// Have the window look up a goal. It holds the text as the researcher has
    /// it and the conversation with Lean, so without a window there is nothing
    /// to ask.
    fn inspect(&self, declaration: &str) -> Result<End, End> {
        let result = self.runtime.inspect_in_window(&self.paper, self.id, declaration);
        self.go_on()?;
        let found = result.ok_or(End::Interrupted(Cause::WindowLeft))?.map_err(End::Failed)?;
        let said = script::inspected(&found);
        self.update(|run| run.inspection = Some(found));
        Ok(End::Answered(vec![said]))
    }

    /// Write a change of the run down, then tell the windows.
    fn update(&self, change: impl FnOnce(&mut Run)) {
        // A record that cannot be written leaves the last confirmed state, and
        // the next start finds the run there.
        if let Ok(Some(run)) = self.runtime.state.change_run(self.id, change) {
            self.runtime.tell(&run);
        }
    }

    /// An error once the researcher wants this to stop.
    fn go_on(&self) -> Result<(), End> {
        match (self.cancel.is_cancelled(), self.runtime.is_quitting()) {
            (false, _) => Ok(()),
            (true, false) => Err(End::Stopped),
            (true, true) => Err(End::Interrupted(Cause::Quit)),
        }
    }

    fn pause(&self, length: Duration) -> Result<(), End> {
        let started = Instant::now();
        while started.elapsed() < length {
            self.go_on()?;
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }

    /// Make the edits, through the window that has the paper open or, when no
    /// process has it open, in the file. Returns why the file does not have
    /// them yet, if it does not.
    fn edit(&self, plan: &Plan) -> Result<Option<String>, End> {
        let mut kept_from = None;
        let mut paused = false;
        loop {
            self.go_on()?;
            // A window that went away may have made them before it did.
            if self.is_written()? {
                return Ok(None);
            }
            match self.runtime.apply_in_window(&self.paper, self.id, plan) {
                Some(Applied::Saved) => return Ok(None),
                Some(Applied::NotSaved(reason)) => return Ok(Some(reason)),
                Some(Applied::Withheld(part)) => return Err(End::Withheld(part)),
                Some(Applied::Declined) => {
                    self.go_on()?;
                    return Err(End::Stopped);
                }
                None => {}
            }
            let lock = Lock::try_take(&self.runtime.state.paper_lock(&self.paper)).map_err(trouble)?;
            if let Some(lock) = lock {
                if self.write(plan, &lock)? {
                    return Ok(None);
                }
                continue;
            }
            // A window has it open and may hold text that is not saved. It
            // connects again, or it ends.
            let since = *kept_from.get_or_insert_with(Instant::now);
            if !paused && since.elapsed() > LEAVING {
                paused = true;
                self.update(|run| run.stage = Stage::Paused);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// Whether the record says that the edits are in the file.
    fn is_written(&self) -> Result<bool, End> {
        let edit = self.runtime.state.run(self.id).map_err(trouble)?.and_then(|run| run.edit);
        match edit.map(|edit| edit.standing) {
            Some(Standing::Written) => Ok(true),
            Some(Standing::Unclear) => Err(End::Unclear),
            Some(Standing::Writing) | None => Ok(false),
        }
    }

    /// Make the edits in the saved file, which nobody has open while `_lock` is
    /// held. False when something else changed the file at the same moment.
    fn write(&self, plan: &Plan, _lock: &Lock) -> Result<bool, End> {
        let state = &self.runtime.state;
        // A window may have been about to write them when it went away.
        state.settle_edits(&self.paper, self.path).map_err(trouble)?;
        if self.is_written()? {
            return Ok(true);
        }
        let file = files::load(self.path).map_err(trouble)?;
        let located = plan.proposal.find(&file.text).map_err(|rejection| match rejection {
            Rejection::TargetChanged(part) => End::Withheld(part),
            Rejection::EditsOverlap => End::Withheld("passage".into()),
        })?;
        let (text, set) = plan.proposal.apply_to(&file.text, &located);
        let edit = Edit {
            run: self.id.to_owned(),
            standing: Standing::Writing,
            before: file.hash,
            after: ContentHash::of(&files::encode(&text, file.bom)),
            changes: set.changes().to_vec(),
        };
        self.go_on()?;
        let project = state.run(self.id).ok().flatten().and_then(|run| run.project);
        let timeline = project.and_then(|project| state.note_gap(state.timeline(&project)));
        let save = Save {
            path: self.path.to_path_buf(),
            before: edit.before,
            after: edit.after,
            by: vec![Author::Lemma],
            run: Some(self.id.to_owned()),
        };
        let write = || state.save_edit(&edit, || files::save(self.path, &text, file.bom, file.hash));
        match state.save_kept(timeline.as_ref(), &save, (&text, file.bom), write) {
            Ok(_) => Ok(true),
            Err(EditError::File(FileError::ChangedOnDisk(_))) => Ok(false),
            Err(error) => Err(trouble(error)),
        }
    }

    /// How the paper compiles as it is saved now.
    fn check(&self) -> Result<Check, End> {
        if typst::is_document(self.path) {
            // The window typesets it as soon as it hears of the change.
            return Ok(Check::Skipped("Lemma does not compile Typst itself.".into()));
        }
        let Some(toolchain) = Toolchain::discover() else {
            return Ok(Check::Skipped("No LaTeX toolchain was found.".into()));
        };
        let engine = Engine::new(toolchain, self.runtime.state.clone(), self.path);
        for _ in 0..TRIES {
            let file = files::load(self.path).map_err(trouble)?;
            let source = Arc::from(file.text);
            let job = Job {
                revision: 0,
                path: self.path.to_path_buf(),
                source,
                hash: file.hash,
                effort: Effort::Known,
                texts: Vec::new(),
            };
            let outcome = engine.check(&job, &self.cancel);
            self.go_on()?;
            match outcome {
                BuildOutcome::Built { .. } => return Ok(Check::Built),
                BuildOutcome::Failed(errors) => return Ok(Check::Failed(errors)),
                // The paper was saved again meanwhile.
                BuildOutcome::Discarded => self.pause(Duration::from_millis(150))?,
            }
        }
        Ok(Check::Skipped("The paper kept changing.".into()))
    }
}
