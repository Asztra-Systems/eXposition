//! One open file: the live document, its autosave and who else may write it.
//!
//! There is one Floem document for a file, whoever edits it. Every edit moves
//! the revision on by one. Saves run on threads of their own and carry the
//! revision they were started for, so a late one can be told apart.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use exposition_workspace::changes::{AppliedChange, ChangeLog, ChangeSet, Proposal, Rejection, Splice, TextSource};
use exposition_workspace::files::{self, ContentHash, FileError, SaveTracker};
use exposition_workspace::runs::{Edit, EditError, Standing};
use exposition_workspace::state::{Lock, PaperId, State, StateError};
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
/// How long Lemma may take to finish a write before a file can be opened.
pub const LAST_WRITE: Duration = Duration::from_secs(3);

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{0} is open in another eXposition window.")]
    InUse(String),
    #[error(transparent)]
    State(#[from] StateError),
}

/// Edits of Lemma's in the document that the record does not have yet. The
/// save that puts them on disk writes it.
struct Unrecorded {
    run: String,
    changes: RwSignal<ChangeSet>,
    /// Told once how the save went.
    saved: Option<OnSaved>,
}

type OnSaved = Box<dyn FnOnce(Result<(), String>)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveState {
    Saved,
    Unsaved,
    /// Something else wrote the file. Nothing is saved until the researcher
    /// chooses which version stays.
    ChangedOnDisk,
    Failed(String),
}

type OnEdit = Box<dyn Fn(&[Splice], &str)>;
type OnWritten = Box<dyn Fn(u64, Arc<str>, ContentHash)>;

pub struct OpenFile {
    pub path: PathBuf,
    pub name: String,
    pub line_ending: &'static str,
    /// What the file owns lives as long as this scope, whichever views come
    /// and go.
    pub scope: Scope,
    /// Names this document, whose revisions count from zero, to Lemma.
    pub document_id: String,
    document: Rc<TextDocument>,
    bom: bool,
    state: Arc<State>,
    /// Keeps Lemma and other windows from writing the file while it is open
    /// here. A file that is only read has none.
    lock: RefCell<Option<Lock>>,

    log: RefCell<ChangeLog>,
    text: RefCell<Rope>,
    pub revision: RwSignal<u64>,
    responses: RefCell<Vec<RwSignal<ChangeSet>>>,
    unrecorded: RefCell<Option<Unrecorded>>,
    on_edit: RefCell<Option<OnEdit>>,
    on_written: RefCell<Option<OnWritten>>,

    saves: RefCell<SaveTracker>,
    /// What this application last read from or wrote to the file. Whoever
    /// writes the file holds this.
    on_disk: Arc<Mutex<ContentHash>>,
    autosave: Cell<Option<(Timer, Instant)>>,
    pub save_state: RwSignal<SaveState>,
}

impl OpenFile {
    /// Open a file to edit it. No other window and no Lemma writes it until it
    /// is closed. Someone else's last write may take up to `patience`.
    pub fn open(state: Arc<State>, path: &Path, patience: Duration) -> Result<Rc<Self>, OpenError> {
        let id = PaperId::of(path);
        let since = Instant::now();
        let lock = Lock::wait(&state.paper_lock(&id), || since.elapsed() > patience).map_err(StateError::from)?;
        let lock = lock.ok_or_else(|| OpenError::InUse(name_of(path)))?;
        // Whoever was writing the file is gone or done. What came of it is
        // settled before the text is read, and so before it can be saved.
        state.settle_edits(&id, path)?;
        Self::load(state, path, Some(lock))
    }

    /// Open a file that is only read.
    pub fn read(state: Arc<State>, path: &Path) -> Result<Rc<Self>, OpenError> {
        Self::load(state, path, None)
    }

    fn load(state: Arc<State>, path: &Path, lock: Option<Lock>) -> Result<Rc<Self>, OpenError> {
        let file = files::load(path)?;
        let scope = Scope::new();
        let document = scope.enter(|| Rc::new(TextDocument::new(scope, file.text.as_str())));
        let text = document.text();
        let open = Rc::new(Self {
            path: path.to_path_buf(),
            name: name_of(path),
            line_ending: if file.text.contains("\r\n") { "\r\n" } else { "\n" },
            scope,
            document_id: format!("{}-{}", std::process::id(), PaperId::of(path).key),
            document: document.clone(),
            bom: file.bom,
            state,
            lock: RefCell::new(lock),
            log: RefCell::default(),
            text: RefCell::new(text),
            revision: scope.create_rw_signal(0),
            responses: RefCell::default(),
            unrecorded: RefCell::default(),
            on_edit: RefCell::default(),
            on_written: RefCell::default(),
            saves: RefCell::default(),
            on_disk: Arc::new(Mutex::new(file.hash)),
            autosave: Cell::default(),
            save_state: scope.create_rw_signal(SaveState::Saved),
        });
        let weak = Rc::downgrade(&open);
        document.add_on_update(move |update| {
            if let Some(file) = weak.upgrade() {
                Effect::batch(|| update.deltas().for_each(|delta| file.edited(delta)));
            }
        });
        Ok(open)
    }

    /// Call `edited` with each edit and the text after it.
    pub fn on_edit(&self, edited: impl Fn(&[Splice], &str) + 'static) {
        self.on_edit.replace(Some(Box::new(edited)));
    }

    /// Call `written` with each text that reaches the disk, and its revision.
    pub fn on_written(&self, written: impl Fn(u64, Arc<str>, ContentHash) + 'static) {
        self.on_written.replace(Some(Box::new(written)));
    }

    /// What the file holds on disk, as far as this application knows.
    pub fn hash(&self) -> ContentHash {
        *lock(&self.on_disk)
    }

    /// Let others write the file again. The caller has saved it.
    pub fn close(&self) {
        if let Some((timer, _)) = self.autosave.take() {
            timer.cancel();
        }
        self.on_edit.take();
        self.on_written.take();
        self.lock.take();
    }

    pub fn is_read_only(&self) -> bool {
        self.lock.borrow().is_none()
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
        if let Some(edited) = &*self.on_edit.borrow() {
            edited(&splices, &String::from(&after));
        }
        self.revision.set(revision);
        if self.save_state.get_untracked() != SaveState::ChangedOnDisk {
            self.save_state.set(SaveState::Unsaved);
            self.schedule_save();
        }
    }

    /// Keep the changes of a response up to date with every edit from now on.
    pub fn follow(&self, response: RwSignal<ChangeSet>) {
        self.responses.borrow_mut().push(response);
    }

    /// Apply a proposal, one undo group for each of its edits, and record it
    /// under `response`. Nothing is written unless every target still reads as
    /// it did.
    pub fn apply(&self, document: &str, proposal: &Proposal, response: RwSignal<ChangeSet>) -> Result<(), Rejection> {
        let located = if document == self.document_id {
            proposal.locate(&self.log.borrow(), &RopeSource(&self.text.borrow()))?
        } else {
            // It was made for a window that has closed, whose revisions mean
            // nothing here.
            proposal.find(&self.text())?
        };
        let revision = self.revision.get_untracked();
        self.follow(response);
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
        let file = self.clone();
        let timer = Timer::after(SAVE_AFTER, move || {
            file.autosave.take();
            file.save();
        });
        self.autosave.set(Some((timer, waiting_since)));
    }

    /// Save now, with a record that the changes are those of `run`. `saved` is
    /// told whether they are on disk. If they are not, the record is written
    /// by the save that succeeds later.
    pub fn save_edit(
        self: &Rc<Self>,
        run: &str,
        changes: RwSignal<ChangeSet>,
        saved: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let saved: Box<dyn FnOnce(_)> = Box::new(saved);
        self.unrecorded.replace(Some(Unrecorded { run: run.to_owned(), changes, saved: Some(saved) }));
        self.save();
        if self.save_state.get_untracked() == SaveState::ChangedOnDisk {
            self.report_edit(Err(format!("{} changed on disk, so it is not saved yet.", self.name)));
        }
    }

    fn report_edit(&self, result: Result<(), String>) {
        let saved = self.unrecorded.borrow_mut().as_mut().and_then(|edit| edit.saved.take());
        if result.is_ok() {
            self.unrecorded.take();
        }
        if let Some(saved) = saved {
            saved(result);
        }
    }

    /// What the next save has to put on record.
    fn edit_to_record(&self) -> Option<(String, Vec<AppliedChange>)> {
        let unrecorded = self.unrecorded.borrow();
        let edit = unrecorded.as_ref()?;
        Some((edit.run.clone(), edit.changes.with_untracked(|changes| changes.changes().to_vec())))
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
        let (state, edit) = (self.state.clone(), self.edit_to_record());
        let recorded = edit.is_some();
        let file = self.clone();
        let finished = self.scope.create_sender(move |result| file.saved(revision, recorded, result));
        std::thread::spawn(move || {
            let text: Arc<str> = Arc::from(String::from(&text));
            let result = write(&state, &path, &text, bom, &mut lock(&on_disk), edit);
            finished(result.map(|hash| (text, hash)));
        });
    }

    fn saved(self: &Rc<Self>, revision: u64, recorded: bool, result: Result<(Arc<str>, ContentHash), FileError>) {
        let more = self.saves.borrow_mut().finished(revision, result.is_ok());
        match &result {
            // Edits made while an older text was being saved wait for the next.
            Ok(_) if recorded => self.report_edit(Ok(())),
            Ok(_) => {}
            Err(error) => self.report_edit(Err(error.to_string())),
        }
        match result {
            Ok((source, hash)) => {
                self.save_state.set(if more { SaveState::Unsaved } else { SaveState::Saved });
                if let Some(written) = &*self.on_written.borrow() {
                    written(revision, source, hash);
                }
                if more && self.unrecorded.borrow().is_some() {
                    // Lemma waits for these.
                    self.save();
                } else if more && self.autosave.get().is_none() {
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
        let mut on_disk = lock(&self.on_disk);
        write(&self.state, &self.path, &self.text(), self.bom, &mut on_disk, self.edit_to_record()).is_ok()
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
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn lock(on_disk: &Mutex<ContentHash>) -> MutexGuard<'_, ContentHash> {
    on_disk.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Write the text if the file still is what it was when `on_disk` was taken,
/// and put the edit of Lemma's that it holds on record.
fn write(
    state: &State,
    path: &Path,
    text: &str,
    bom: bool,
    on_disk: &mut ContentHash,
    edit: Option<(String, Vec<AppliedChange>)>,
) -> Result<ContentHash, FileError> {
    let before = *on_disk;
    let save = || files::save(path, text, bom, before);
    let Some((run, changes)) = edit else {
        *on_disk = save()?;
        return Ok(*on_disk);
    };
    let after = ContentHash::of(&files::encode(text, bom));
    let edit = Edit { run, standing: Standing::Writing, before, after, changes };
    *on_disk = match state.save_edit(&edit, save) {
        Ok(hash) => hash,
        Err(EditError::File(error)) => return Err(error),
        // Without a record the text is saved all the same.
        Err(EditError::State(_)) if files::load(path).is_ok_and(|file| file.hash == after) => after,
        Err(EditError::State(_)) => save()?,
    };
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
