//! One open paper: the live document, its autosave and its builds.
//!
//! There is one Floem document for a file, whoever edits it. Every edit moves
//! the revision on by one. Saves and builds run on threads of their own and
//! carry the revision they were started for, so a late one can be told apart.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use exposition_workspace::builds::{BuildQueue, Finished, Ticket, Verdict};
use exposition_workspace::changes::{ChangeLog, ChangeSet, Proposal, Rejection, Splice, TextSource};
use exposition_workspace::files::{self, ContentHash, FileError, SaveTracker};
use exposition_workspace::tex::{Build, CancelFlag, Diagnostic, Engine, Job, Outcome, Toolchain};
use floem::prelude::*;
use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::{SelRegion, Selection};
use floem::views::editor::core::xi_rope::delta::DeltaElement;
use floem::views::editor::core::xi_rope::{Rope, RopeDelta};
use floem::views::editor::text::Document;
use floem::views::editor::text_document::TextDocument;

/// How long typing pauses before the text is saved, and how long a save is put
/// off while typing goes on.
const SAVE_AFTER: Duration = Duration::from_millis(400);
const SAVE_AT_LEAST_EVERY: Duration = Duration::from_millis(1600);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveState {
    Saved,
    Unsaved,
    /// Something else wrote the file. Nothing is saved until the researcher
    /// chooses which version stays.
    ChangedOnDisk,
    Failed(String),
}

/// How the newest build ended.
#[derive(Clone, Debug, PartialEq)]
pub enum BuildState {
    NoToolchain,
    NotBuilt,
    Built,
    Failed(Rc<Vec<Diagnostic>>),
}

pub struct Paper {
    pub path: PathBuf,
    pub name: String,
    pub line_ending: &'static str,
    /// What the paper owns lives as long as this scope, whichever views come
    /// and go.
    pub scope: Scope,
    document: Rc<TextDocument>,
    bom: bool,

    log: RefCell<ChangeLog>,
    text: RefCell<Rope>,
    pub revision: RwSignal<u64>,
    responses: RefCell<Vec<RwSignal<ChangeSet>>>,

    saves: RefCell<SaveTracker>,
    /// What this application last read from or wrote to the file. Whoever
    /// writes the file holds this.
    on_disk: Arc<Mutex<ContentHash>>,
    autosave: Cell<Option<(Timer, Instant)>>,
    pub save_state: RwSignal<SaveState>,

    engine: Option<Arc<Engine>>,
    queue: RefCell<BuildQueue>,
    job: RefCell<Option<Job>>,
    cancel: RefCell<CancelFlag>,
    pub building: RwSignal<bool>,
    pub build_state: RwSignal<BuildState>,
    /// The newest successful build.
    pub build: RwSignal<Option<Arc<Build>>>,
}

impl Paper {
    /// Open a file and build it. `output` is where its generated files go.
    pub fn open(path: &Path, output: PathBuf) -> Result<Rc<Self>, FileError> {
        let file = files::load(path)?;
        let scope = Scope::new();
        let document = scope.enter(|| Rc::new(TextDocument::new(scope, file.text.as_str())));
        let text = document.text();
        let engine = Toolchain::discover().map(|toolchain| Arc::new(Engine::new(toolchain, output)));
        let build_state = if engine.is_some() { BuildState::NotBuilt } else { BuildState::NoToolchain };
        let paper = Rc::new(Self {
            path: path.to_path_buf(),
            name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            line_ending: if file.text.contains("\r\n") { "\r\n" } else { "\n" },
            scope,
            document: document.clone(),
            bom: file.bom,
            log: RefCell::default(),
            text: RefCell::new(text),
            revision: scope.create_rw_signal(0),
            responses: RefCell::default(),
            saves: RefCell::default(),
            on_disk: Arc::new(Mutex::new(file.hash)),
            autosave: Cell::default(),
            save_state: scope.create_rw_signal(SaveState::Saved),
            engine,
            queue: RefCell::default(),
            job: RefCell::default(),
            cancel: RefCell::default(),
            building: scope.create_rw_signal(false),
            build_state: scope.create_rw_signal(build_state),
            build: scope.create_rw_signal(None),
        });
        let weak = Rc::downgrade(&paper);
        document.add_on_update(move |update| {
            if let Some(paper) = weak.upgrade() {
                Effect::batch(|| update.deltas().for_each(|delta| paper.edited(delta)));
            }
        });
        paper.request_build(Job {
            revision: 0,
            path: paper.path.clone(),
            source: Arc::from(file.text),
            hash: file.hash,
        });
        Ok(paper)
    }

    pub fn document(&self) -> Rc<TextDocument> {
        self.document.clone()
    }

    /// The current text.
    pub fn text(&self) -> String {
        String::from(&*self.text.borrow())
    }

    pub fn log(&self) -> std::cell::Ref<'_, ChangeLog> {
        self.log.borrow()
    }

    /// The lines of a range, such as `line 4` or `lines 4–9`.
    pub fn lines(&self, range: &std::ops::Range<usize>) -> String {
        let text = self.text.borrow();
        let line = |offset: usize| text.line_of_offset(offset.min(text.len())) + 1;
        match (line(range.start), line(range.end)) {
            (first, last) if first == last => format!("line {first}"),
            (first, last) => format!("lines {first}–{last}"),
        }
    }

    // Editing

    fn edited(self: &Rc<Self>, delta: &RopeDelta) {
        let splices = splices(delta);
        let after = delta.apply(&self.text.borrow());
        self.text.replace(after.clone());
        let revision = self.log.borrow_mut().record(splices.clone());
        for response in self.responses.borrow().iter() {
            response.update(|changes| changes.follow(&splices, &RopeSource(&after)));
        }
        self.saves.borrow_mut().edited(revision);
        self.revision.set(revision);
        if self.save_state.get_untracked() != SaveState::ChangedOnDisk {
            self.save_state.set(SaveState::Unsaved);
            self.schedule_save();
        }
    }

    /// Apply a proposal, one undo group for each of its edits, and record it
    /// under `response`. Nothing is written unless every target still reads as
    /// it did.
    pub fn apply(&self, proposal: &Proposal, response: RwSignal<ChangeSet>) -> Result<(), Rejection> {
        let located = proposal.locate(&self.log.borrow(), &RopeSource(&self.text.borrow()))?;
        let revision = self.revision.get_untracked();
        self.responses.borrow_mut().push(response);
        for (edit, range) in proposal.edits.iter().zip(located) {
            // An edit made just now may have moved the next target.
            let range = self.log.borrow().translate(range, revision).expect("the targets do not overlap");
            let selection = Selection::region(range.start, range.end, CursorAffinity::Backward);
            self.document.edit_single(selection, &edit.after, EditType::Other);
            response.update(|changes| changes.applied(edit, range.start..range.start + edit.after.len()));
        }
        Ok(())
    }

    /// Reverse what still stands of a response, as one edit. Does nothing at
    /// all, and so keeps what can be redone, when nothing stands.
    pub fn undo_remaining(&self, response: RwSignal<ChangeSet>) -> usize {
        let remaining = response.with_untracked(|changes| changes.remaining(&RopeSource(&self.text.borrow())));
        if remaining.is_empty() {
            return 0;
        }
        let edits: Vec<(Selection, &str)> = remaining
            .iter()
            .map(|(range, before)| {
                let mut selection = Selection::new();
                selection.add_region(SelRegion::new(range.start, range.end, CursorAffinity::Backward, None));
                (selection, before.as_str())
            })
            .collect();
        self.document.edit(&mut edits.into_iter(), EditType::Other);
        remaining.len()
    }

    // Saving

    fn schedule_save(self: &Rc<Self>) {
        let now = Instant::now();
        let waiting_since = match self.autosave.take() {
            Some((timer, since)) if now - since > SAVE_AT_LEAST_EVERY => {
                self.autosave.set(Some((timer, since)));
                return;
            }
            Some((timer, since)) => {
                timer.cancel();
                since
            }
            None => now,
        };
        let paper = self.clone();
        let timer = Timer::after(SAVE_AFTER, move || {
            paper.autosave.take();
            paper.save();
        });
        self.autosave.set(Some((timer, waiting_since)));
    }

    /// Write the current text, unless a save is running; that one is followed
    /// by another when it ends.
    pub fn save(self: &Rc<Self>) {
        if self.save_state.get_untracked() == SaveState::ChangedOnDisk {
            return;
        }
        if let Some((timer, _)) = self.autosave.take() {
            timer.cancel();
        }
        let Some(revision) = self.saves.borrow_mut().begin() else { return };
        let (path, text, bom) = (self.path.clone(), self.text.borrow().clone(), self.bom);
        let on_disk = self.on_disk.clone();
        let paper = self.clone();
        let finished = self.scope.create_sender(move |result| paper.saved(revision, result));
        std::thread::spawn(move || {
            let text: Arc<str> = Arc::from(String::from(&text));
            let result = write(&path, &text, bom, &mut lock(&on_disk));
            finished(result.map(|hash| (text, hash)));
        });
    }

    fn saved(self: &Rc<Self>, revision: u64, result: Result<(Arc<str>, ContentHash), FileError>) {
        let more = self.saves.borrow_mut().finished(revision, result.is_ok());
        match result {
            Ok((source, hash)) => {
                self.save_state.set(if more { SaveState::Unsaved } else { SaveState::Saved });
                self.request_build(Job { revision, path: self.path.clone(), source, hash });
                if more && self.autosave.get().is_none() {
                    self.schedule_save();
                }
            }
            Err(FileError::ChangedOnDisk(_)) => self.save_state.set(SaveState::ChangedOnDisk),
            Err(error) => self.save_state.set(SaveState::Failed(error.to_string())),
        }
    }

    /// Save what is not on disk yet before the window closes. Returns whether
    /// everything is on disk.
    pub fn save_before_closing(&self) -> bool {
        if self.saves.borrow().is_saved() {
            return true;
        }
        // Waits for a save that is running.
        write(&self.path, &self.text(), self.bom, &mut lock(&self.on_disk)).is_ok()
    }

    /// Settle a change something else made to the file. Taking the version on
    /// disk is an ordinary edit, which can be undone.
    pub fn resolve_disk_change(self: &Rc<Self>, take_theirs: bool) {
        let file = match files::load(&self.path) {
            Ok(file) => file,
            Err(error) => return self.save_state.set(SaveState::Failed(error.to_string())),
        };
        *lock(&self.on_disk) = file.hash;
        self.save_state.set(SaveState::Unsaved);
        if take_theirs {
            let len = self.text.borrow().len();
            self.document.edit_single(Selection::region(0, len, CursorAffinity::Backward), &file.text, EditType::Other);
        }
        self.save();
    }

    // Building

    /// Build what was saved last once more.
    pub fn rebuild(self: &Rc<Self>) {
        self.save();
        let job = self.job.borrow().clone();
        if let Some(job) = job {
            self.request_build(job);
        }
    }

    fn request_build(self: &Rc<Self>, job: Job) {
        if self.engine.is_none() {
            return;
        }
        let revision = job.revision;
        self.job.replace(Some(job));
        let ticket = self.queue.borrow_mut().request(revision);
        match ticket {
            Some(ticket) => self.start_build(ticket),
            None => self.cancel.borrow().cancel(),
        }
    }

    fn start_build(self: &Rc<Self>, ticket: Ticket) {
        let (Some(engine), Some(job)) = (self.engine.clone(), self.job.borrow().clone()) else { return };
        let cancel = CancelFlag::default();
        self.cancel.replace(cancel.clone());
        self.building.set(true);
        let paper = self.clone();
        let finished = self.scope.create_sender(move |outcome| paper.built(ticket, outcome));
        std::thread::spawn(move || finished(engine.run(&job, &cancel)));
    }

    fn built(self: &Rc<Self>, ticket: Ticket, outcome: Outcome) {
        let result = match outcome {
            Outcome::Built(_) => Finished::Built,
            Outcome::Failed(_) => Finished::Failed,
            Outcome::Discarded => Finished::Discarded,
        };
        let (verdict, next) = self.queue.borrow_mut().finished(ticket, result);
        match (verdict, outcome) {
            (Verdict::Show, Outcome::Built(build)) => {
                self.build_state.set(BuildState::Built);
                self.build.set(Some(build));
            }
            (Verdict::Report, Outcome::Failed(errors)) => self.build_state.set(BuildState::Failed(Rc::new(errors))),
            _ => {}
        }
        match next {
            Some(next) => self.start_build(next),
            None => self.building.set(self.queue.borrow().is_busy()),
        }
    }
}

fn lock(on_disk: &Mutex<ContentHash>) -> MutexGuard<'_, ContentHash> {
    on_disk.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Write the text if the file still is what it was when `on_disk` was taken.
fn write(path: &Path, text: &str, bom: bool, on_disk: &mut ContentHash) -> Result<ContentHash, FileError> {
    *on_disk = files::save(path, text, bom, *on_disk)?;
    Ok(*on_disk)
}

/// The replacements of a delta, in the coordinates of the text before it.
fn splices(delta: &RopeDelta) -> Vec<Splice> {
    let mut splices: Vec<Splice> = Vec::new();
    // Old text up to here is accounted for; new text waits to be placed.
    let (mut at, mut inserted) = (0, 0);
    let mut close = |from: usize, to: usize, inserted: &mut usize| {
        if from != to || *inserted != 0 {
            splices.push(Splice::new(from..to, std::mem::take(inserted)));
        }
    };
    for element in &delta.els {
        match element {
            DeltaElement::Copy(from, to) => {
                close(at, *from, &mut inserted);
                at = *to;
            }
            DeltaElement::Insert(text) => inserted += text.len(),
        }
    }
    close(at, delta.base_len, &mut inserted);
    splices
}

struct RopeSource<'a>(&'a Rope);

impl TextSource for RopeSource<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn slice(&self, range: std::ops::Range<usize>) -> Option<String> {
        let inside = range.start <= range.end && range.end <= self.0.len();
        let whole = inside && [range.start, range.end].iter().all(|at| self.0.is_codepoint_boundary(*at));
        whole.then(|| self.0.slice_to_cow(range).into_owned())
    }
}
