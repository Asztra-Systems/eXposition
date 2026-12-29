//! One open file: the live document, its autosave and who else may write it.
//!
//! There is one Floem document for a file, whoever edits it. Every edit moves
//! the revision on by one. Saves run on threads of their own and carry the
//! revision they were started for, so a late one can be told apart.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use exposition_workspace::changes::{AppliedChange, ChangeLog, ChangeSet, Proposal, Rejection, Splice, TextSource};
use exposition_workspace::files::{self, ContentHash, FileError, SaveTracker};
use exposition_workspace::history::Author;
use exposition_workspace::history::capture::Save;
use exposition_workspace::runs::{Edit, EditError, Standing};
use exposition_workspace::state::{Lock, PaperId, State, StateError, Typesetting};
use exposition_workspace::tex::Source;
use floem::prelude::*;
use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::line_ending::{LineEnding, LineEndingDetermination};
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

/// Many papers have a file of the same name.
fn in_folder(path: &Path) -> String {
    let folder = path.parent().and_then(Path::file_name);
    folder.map_or_else(|| name_of(path), |folder| format!("{}/{}", folder.to_string_lossy(), name_of(path)))
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{0} is open in another eXposition window.")]
    InUse(String),
    #[error("{0} is too large to be edited here.")]
    TooLarge(String),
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

/// Where a save has come to, for whoever has the file open too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saving {
    Begins,
    Failed,
}

type OnSaving = Box<dyn Fn(Saving)>;
type OnEdit = Box<dyn Fn(&[Splice], &str)>;
type OnWritten = Box<dyn Fn(u64, Arc<str>, ContentHash)>;

/// What this application last read from or wrote to a file. Whoever writes the
/// file holds it.
struct OnDisk {
    path: PathBuf,
    hash: ContentHash,
    revision: u64,
    /// The file is closed, or is just being moved or deleted. Its path may be
    /// something else by now, so nothing is written.
    is_away: bool,
}

pub struct OpenFile {
    path: RefCell<PathBuf>,
    /// The document makes every line end like this.
    pub line_ending: &'static str,
    /// What the file owns lives as long as this scope, whichever views come
    /// and go.
    pub scope: Scope,
    /// Names this document, whose revisions count from zero, to Lemma.
    pub document_id: String,
    document: Rc<TextDocument>,
    bom: Cell<bool>,
    state: Arc<State>,
    /// Keeps Lemma and other windows from writing the file while it is open
    /// here. A file that is only read has none.
    lock: RefCell<Option<Lock>>,

    log: RefCell<ChangeLog>,
    text: RefCell<Rope>,
    pub revision: RwSignal<u64>,
    /// The texts that were on disk, with the revision each one was of. Pages know
    /// the files they were made from by these.
    versions: RefCell<Vec<(ContentHash, u64)>>,
    /// The same for texts that pages were made of before they were on disk.
    drafts: RefCell<Vec<(ContentHash, u64)>>,
    /// The text on the screen, as it was asked for last.
    screen: RefCell<Option<(u64, Source)>>,
    responses: RefCell<Vec<RwSignal<ChangeSet>>>,
    unrecorded: RefCell<Option<Unrecorded>>,
    /// Who edits just now, and who did since the last save began.
    editing: Cell<Author>,
    edited_by: RefCell<Vec<Author>>,
    on_edit: RefCell<Option<OnEdit>>,
    on_saving: RefCell<Option<OnSaving>>,
    on_written: RefCell<Option<OnWritten>>,

    saves: RefCell<SaveTracker>,
    on_disk: Arc<Mutex<OnDisk>>,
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
        let lock = lock.ok_or_else(|| OpenError::InUse(in_folder(path)))?;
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
            path: RefCell::new(path.to_path_buf()),
            // What the document makes of every line that is put into it.
            line_ending: LineEndingDetermination::determine(&text).unwrap_or(LineEnding::Lf).get_chars(),
            scope,
            document_id: format!("{}-{}-{}", std::process::id(), PaperId::of(path).key, next_number()),
            document: document.clone(),
            bom: Cell::new(file.bom),
            state,
            lock: RefCell::new(lock),
            log: RefCell::default(),
            text: RefCell::new(text),
            revision: scope.create_rw_signal(0),
            versions: RefCell::new(vec![(file.hash, 0)]),
            drafts: RefCell::default(),
            screen: RefCell::default(),
            responses: RefCell::default(),
            unrecorded: RefCell::default(),
            editing: Cell::new(Author::You),
            edited_by: RefCell::default(),
            on_edit: RefCell::default(),
            on_saving: RefCell::default(),
            on_written: RefCell::default(),
            saves: RefCell::default(),
            on_disk: Arc::new(Mutex::new(OnDisk {
                path: path.to_path_buf(),
                hash: file.hash,
                revision: 0,
                is_away: false,
            })),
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

    /// Call `saving` before a changed text is written, and when it could not be.
    pub fn on_saving(&self, saving: impl Fn(Saving) + 'static) {
        self.on_saving.replace(Some(Box::new(saving)));
    }

    /// Call `written` with each text that reaches the disk, and its revision.
    pub fn on_written(&self, written: impl Fn(u64, Arc<str>, ContentHash) + 'static) {
        self.on_written.replace(Some(Box::new(written)));
    }

    /// What the file holds on disk, as far as this application knows.
    pub fn hash(&self) -> ContentHash {
        lock(&self.on_disk).hash
    }

    /// The revision that had this content, on disk or on the screen. `None` when it
    /// was never seen here.
    pub fn revision_of(&self, hash: ContentHash) -> Option<u64> {
        let find = |known: &RefCell<Vec<(ContentHash, u64)>>| {
            known.borrow().iter().rev().find(|(known, _)| *known == hash).map(|(_, revision)| *revision)
        };
        find(&self.versions).max(find(&self.drafts))
    }

    /// The text on the screen, with what it would be on disk. Pages are made of it
    /// whether it is saved or not, and its places can be followed from then on.
    pub fn on_screen(&self) -> Source {
        /// Pages stay up for as long as nothing newer can be typeset, and their text
        /// has to be known as long as they do.
        const MOST: usize = 10_000;
        let revision = self.log.borrow().revision();
        if let Some((_, source)) = self.screen.borrow().as_ref().filter(|(of, _)| *of == revision) {
            return Source { path: self.path(), ..source.clone() };
        }
        let text = self.text();
        let hash = ContentHash::of(&files::encode(&text, self.bom.get()));
        let source = Source { path: self.path(), text: Arc::from(text), hash };
        self.screen.replace(Some((revision, source.clone())));
        let mut drafts = self.drafts.borrow_mut();
        drafts.push((hash, revision));
        let extra = drafts.len().saturating_sub(MOST);
        drafts.drain(..extra);
        source
    }

    /// Let others write the file again. The caller has saved it. After this
    /// nothing here writes to its path, not even a save that has begun.
    pub fn close(&self) {
        if let Some((timer, _)) = self.autosave.take() {
            timer.cancel();
        }
        self.on_edit.take();
        self.on_saving.take();
        self.on_written.take();
        self.forget_responses();
        lock(&self.on_disk).is_away = true;
        self.lock.take();
    }

    // Moving

    pub fn path(&self) -> PathBuf {
        self.path.borrow().clone()
    }

    pub fn name(&self) -> String {
        name_of(&self.path.borrow())
    }

    /// Whether anything was edited since the file was opened, which can be undone
    /// for as long as it stays open.
    pub fn has_history(&self) -> bool {
        self.revision.get_untracked() > 0
    }

    /// Get hold of the path that the file will have, so that no other window
    /// opens it there meanwhile. Nothing if it is the same for the system.
    pub fn reserve(&self, to: &Path) -> Result<Option<Lock>, OpenError> {
        let id = PaperId::of(to);
        if id == PaperId::of(&self.path.borrow()) {
            return Ok(None);
        }
        let lock = Lock::try_take(&self.state.paper_lock(&id)).map_err(StateError::from)?;
        lock.map(Some).ok_or_else(|| OpenError::InUse(in_folder(to)))
    }

    /// Write nothing until the file has `arrived` or `stays`. The caller has
    /// saved it. This waits for a save that is running. Edits meanwhile are
    /// saved later.
    pub fn leave(&self) {
        lock(&self.on_disk).is_away = true;
    }

    /// It is where it was. One that was closed meanwhile stays closed.
    pub fn stay(&self) {
        if !self.is_read_only() {
            lock(&self.on_disk).is_away = false;
        }
    }

    /// The file is at another path now. Text, caret, history and revisions go on.
    pub fn arrived(&self, to: &Path, reserved: Option<Lock>) {
        let from = self.path.replace(to.to_path_buf());
        // How it is typeset goes with a main document.
        let (from, to_id) = (PaperId::of(&from), PaperId::of(to));
        let typesetting = self.state.typesetting(&from);
        for (paper, wanted) in [(to_id, typesetting), (from, Typesetting::default())] {
            if self.state.typesetting(&paper) != wanted {
                let _ = self.state.set_typesetting(&paper, wanted);
            }
        }
        if let Some(reserved) = reserved {
            self.lock.replace(Some(reserved));
            // As when a file is opened: whatever is on record for this path.
            let _ = self.state.settle_edits(&PaperId::of(to), to);
        }
        let mut disk = lock(&self.on_disk);
        disk.path = to.to_path_buf();
        disk.is_away = false;
    }

    /// Follow no response any more. Their conversation is closed.
    pub fn forget_responses(&self) {
        self.responses.take();
        self.unrecorded.take();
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
        self.edited_by_also(&[self.editing.get()]);
        if let Some(edited) = &*self.on_edit.borrow() {
            edited(&splices, &String::from(&after));
        }
        self.revision.set(revision);
        if self.save_state.get_untracked() != SaveState::ChangedOnDisk {
            self.save_state.set(SaveState::Unsaved);
            self.schedule_save();
        }
    }

    /// Make edits that are not the researcher's.
    fn edit_as(&self, author: Author, edit: impl FnOnce()) {
        let before = self.editing.replace(author);
        edit();
        self.editing.set(before);
    }

    fn edited_by_also(&self, authors: &[Author]) {
        let mut by = self.edited_by.borrow_mut();
        by.extend(authors);
        by.sort();
        by.dedup();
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
            self.edit_as(Author::Lemma, || self.document.edit_single(selection, &edit.after, EditType::Other));
            response.update(|changes| changes.applied(edit, range.start..range.start + edit.after.len()));
        }
        Ok(())
    }

    /// Write something into the text that the researcher asked for, as one edit. Its
    /// editor need not be on the screen.
    pub fn write_in(&self, edits: &[(std::ops::Range<usize>, String)]) {
        let mut edits = edits
            .iter()
            .map(|(range, text)| (Selection::region(range.start, range.end, CursorAffinity::Backward), text.as_str()));
        self.document.edit(&mut edits, EditType::Other);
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
            self.report_edit(Err(format!("{} changed on disk, so it is not saved yet.", self.name())));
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
        self.announce(Saving::Begins);
        let (text, bom) = (self.text.borrow().clone(), self.bom.get());
        let by = self.edited_by.take();
        let on_disk = self.on_disk.clone();
        let (state, edit) = (self.state.clone(), self.edit_to_record());
        let recorded = edit.is_some();
        let file = self.clone();
        let own = by.clone();
        let finished = self.scope.create_sender(move |result| {
            if !matches!(result, Some(Ok(_))) {
                file.edited_by_also(&own);
            }
            file.saved(revision, recorded, result);
        });
        std::thread::spawn(move || {
            let text: Arc<str> = Arc::from(String::from(&text));
            let mut disk = lock(&on_disk);
            let is_late = disk.is_away || disk.revision > revision;
            let result = (!is_late).then(|| write(&state, (&text, bom), &mut disk, revision, by, edit));
            drop(disk);
            finished(result.map(|result| result.map(|hash| (text, hash))));
        });
    }

    fn announce(&self, step: Saving) {
        if let Some(saving) = &*self.on_saving.borrow() {
            saving(step);
        }
    }

    /// A save ended. Without a result it came too late to write anything.
    fn saved(
        self: &Rc<Self>,
        revision: u64,
        recorded: bool,
        result: Option<Result<(Arc<str>, ContentHash), FileError>>,
    ) {
        let more = self.saves.borrow_mut().finished(revision, matches!(result, Some(Ok(_))));
        match result {
            Some(Ok((text, hash))) => self.reached_disk(revision, text, hash, recorded),
            Some(Err(error)) => return self.not_saved(&error),
            None => {}
        }
        if more && self.unrecorded.borrow().is_some() {
            // Lemma waits for these.
            self.save();
        } else if !self.saves.borrow().is_saved() && self.autosave.get().is_none() {
            self.schedule_save();
        }
    }

    fn reached_disk(&self, revision: u64, text: Arc<str>, hash: ContentHash, recorded: bool) {
        self.versions.borrow_mut().push((hash, revision));
        // Edits made while an older text was being saved wait for the next.
        if recorded {
            self.report_edit(Ok(()));
        }
        // Another save may have been faster to say so.
        if revision < self.saves.borrow().saved_revision() {
            return;
        }
        let is_saved = self.saves.borrow().is_saved();
        self.save_state.set(if is_saved { SaveState::Saved } else { SaveState::Unsaved });
        if let Some(written) = &*self.on_written.borrow() {
            written(revision, text, hash);
        }
    }

    fn not_saved(&self, error: &FileError) {
        self.report_edit(Err(error.to_string()));
        self.save_state.set(match error {
            FileError::ChangedOnDisk(_) => SaveState::ChangedOnDisk,
            error => SaveState::Failed(error.to_string()),
        });
        self.announce(Saving::Failed);
    }

    /// Save what is not on disk yet and wait for it, before the file is closed,
    /// moved or handed over. Returns whether everything is on disk.
    pub fn settle(&self) -> bool {
        if self.saves.borrow().is_saved() {
            return true;
        }
        if self.save_state.get_untracked() == SaveState::ChangedOnDisk {
            return false;
        }
        if let Some((timer, _)) = self.autosave.take() {
            timer.cancel();
        }
        let (revision, text) = (self.revision.get_untracked(), self.text());
        let edit = self.edit_to_record();
        let recorded = edit.is_some();
        self.announce(Saving::Begins);
        // Waits for a save that is running.
        let by = self.edited_by.take();
        let result = write(&self.state, (&text, self.bom.get()), &mut lock(&self.on_disk), revision, by.clone(), edit);
        match result {
            Ok(hash) => {
                self.saves.borrow_mut().settled(revision);
                self.reached_disk(revision, Arc::from(text), hash, recorded);
                true
            }
            Err(error) => {
                self.edited_by_also(&by);
                self.not_saved(&error);
                false
            }
        }
    }

    /// See whether something else wrote the file, before the next save would find
    /// out. One that is gone is no version to choose.
    pub fn look_at_disk(self: &Rc<Self>) {
        if self.is_read_only() || self.save_state.get_untracked() == SaveState::ChangedOnDisk {
            return;
        }
        let file = self.clone();
        let changed = self.scope.create_sender(move |known: ContentHash| {
            if lock(&file.on_disk).hash == known {
                file.save_state.set(SaveState::ChangedOnDisk);
            }
        });
        let on_disk = self.on_disk.clone();
        std::thread::spawn(move || {
            // Held, so that no save of ours is taken for another's.
            let disk = lock(&on_disk);
            let known = disk.hash;
            let is_other =
                !disk.is_away && std::fs::read(&disk.path).is_ok_and(|bytes| ContentHash::of(&bytes) != known);
            drop(disk);
            if is_other {
                changed(known);
            }
        });
    }

    /// Settle a change something else made to the file. Taking the version on
    /// disk is an ordinary edit, which can be undone.
    pub fn resolve_disk_change(self: &Rc<Self>, take_theirs: bool) {
        let file = match files::load(&self.path()) {
            Ok(file) => file,
            Err(error) => return self.save_state.set(SaveState::Failed(error.to_string())),
        };
        lock(&self.on_disk).hash = file.hash;
        self.saves.borrow_mut().replaced();
        self.save_state.set(SaveState::Unsaved);
        if take_theirs {
            let len = self.text.borrow().len();
            let all = Selection::region(0, len, CursorAffinity::Backward);
            self.edit_as(Author::External, || self.document.edit_single(all, &file.text, EditType::Other));
        }
        self.save();
    }

    /// Take over what a restore wrote, as one edit that can be undone. The caller
    /// had the file `leave` before. False if this document cannot become that text,
    /// because its lines end otherwise; then the file has to be opened again.
    pub fn restored(self: &Rc<Self>, bytes: &[u8]) -> bool {
        let Some(file) = files::decode(bytes.to_vec()) else { return false };
        let before = self.text();
        let (range, new) = difference(&before, &file.text);
        let other =
            if self.line_ending == "\n" { new.contains('\r') } else { new.replace("\r\n", "").contains(['\r', '\n']) };
        if other {
            return false;
        }
        if range.start != range.end || !new.is_empty() {
            let selection = Selection::region(range.start, range.end, CursorAffinity::Backward);
            self.edit_as(Author::Restored, || self.document.edit_single(selection, new, EditType::Other));
        }
        if let Some((timer, _)) = self.autosave.take() {
            timer.cancel();
        }
        let revision = self.revision.get_untracked();
        {
            let mut disk = lock(&self.on_disk);
            (disk.hash, disk.revision, disk.is_away) = (file.hash, revision, false);
        }
        self.bom.set(file.bom);
        self.edited_by.take();
        self.saves.borrow_mut().settled(revision);
        self.versions.borrow_mut().push((file.hash, revision));
        self.save_state.set(SaveState::Saved);
        true
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Tells apart what is opened one after another.
pub fn next_number() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed)
}

fn lock(on_disk: &Mutex<OnDisk>) -> MutexGuard<'_, OnDisk> {
    on_disk.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The one stretch in which two texts differ, and what the second has there.
fn difference<'a>(before: &str, after: &'a str) -> (std::ops::Range<usize>, &'a str) {
    let pairs = |(one, other): &(char, char)| one == other;
    let same = |pairs: &mut dyn Iterator<Item = (char, char)>| pairs.map(|(sign, _)| sign.len_utf8()).sum::<usize>();
    let mut start = same(&mut before.chars().zip(after.chars()).take_while(pairs));
    if before[..start].ends_with('\r') {
        start -= 1;
    }
    let (old, new) = (&before[start..], &after[start..]);
    let mut end = same(&mut old.chars().rev().zip(new.chars().rev()).take_while(pairs));
    if old[old.len() - end..].starts_with('\n') {
        end -= 1;
    }
    (start..before.len() - end, &new[..new.len() - end])
}

/// Write the text if the file still is what it was when `on_disk` was taken,
/// put the edit of Lemma's that it holds on record, and keep both texts in the
/// history.
fn write(
    state: &State,
    (text, bom): (&str, bool),
    on_disk: &mut OnDisk,
    revision: u64,
    mut by: Vec<Author>,
    edit: Option<(String, Vec<AppliedChange>)>,
) -> Result<ContentHash, FileError> {
    let (path, before) = (on_disk.path.clone(), on_disk.hash);
    let save = || files::save(&path, text, bom, before);
    let after = ContentHash::of(&files::encode(text, bom));
    if by.is_empty() {
        by.push(Author::You);
    }
    let run = edit.as_ref().map(|(run, _)| run.clone());
    let kept = Save { path: path.clone(), before, after, by, run };
    on_disk.hash = state.save_kept(state.tracked().as_deref(), &kept, (text, bom), || {
        let Some((run, changes)) = edit else { return save() };
        let edit = Edit { run, standing: Standing::Writing, before, after, changes };
        match state.save_edit(&edit, save) {
            Ok(hash) => Ok(hash),
            Err(EditError::File(error)) => Err(error),
            // Without a record the text is saved all the same.
            Err(EditError::State(_)) if files::load(&path).is_ok_and(|file| file.hash == after) => Ok(after),
            Err(EditError::State(_)) => save(),
        }
    })?;
    on_disk.revision = revision;
    Ok(on_disk.hash)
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
