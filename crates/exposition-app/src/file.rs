//! One open file: the live document, its autosave and who else may write it.
//!
//! There is one Floem document for a file, whoever edits it. Every edit moves
//! the revision on by one. Saves run on threads of their own and carry the
//! revision they were started for, so a late one can be told apart.

use std::cell::{Cell, RefCell};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use exposition_workspace::changes::{AppliedChange, ChangeLog, ChangeSet, ProposedEdit, Splice, TextSource};
use exposition_workspace::files::{self, ContentHash, FileError, LoadedFile, SaveTracker};
use exposition_workspace::history::Author;
use exposition_workspace::history::capture::Save;
use exposition_workspace::lemma::desk::Part;
use exposition_workspace::state::{Lock, PaperId, State, StateError, Typesetting};
use exposition_workspace::tex::Source;
use exposition_workspace::unsaved::{self, Unsaved};
use exposition_workspace::{export, fence};
use floem::prelude::*;
use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::line_ending::{LineEnding, LineEndingDetermination};
use floem::views::editor::core::rope::delta::DeltaElement;
use floem::views::editor::core::rope::{Rope, RopeDelta};
use floem::views::editor::core::selection::{SelRegion, Selection};
use floem::views::editor::text::Document;
use floem::views::editor::text_document::TextDocument;

use crate::differences::Differences;
use crate::sources::PARTING;

/// How long typing pauses before the text is saved, and how long a save is put
/// off while typing goes on.
const SAVE_AFTER: Duration = Duration::from_millis(400);
const SAVE_AT_LEAST_EVERY: Duration = Duration::from_millis(1600);
/// How long after a save that failed the next one comes. Each time it is twice as
/// long.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(2);
const TRY_AGAIN_AT_LEAST_EVERY: Duration = Duration::from_secs(30);
/// Another program may be at writing a file, or about to put a new one in its place.
/// What is there counts once it was the same for so long.
const REST: Duration = Duration::from_millis(100);
const LOOKS: u32 = 20;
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

/// Names an edit of Lemma's by its receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub engine: String,
    pub operation: String,
    pub run: String,
}

/// An edit of Lemma's in the document whose receipt does not say yet that it is on
/// disk. The save that puts it there writes that.
struct Unrecorded {
    made: Made,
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
    /// The file is gone. Nothing is saved until it is back or the researcher wants
    /// it written again.
    Missing,
    Failed(String),
}

/// Where a save has come to, for whoever has the file open too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saving {
    Begins,
    Failed,
}

/// What the window has to hear of a file.
pub enum Report {
    /// The first save will change how its lines end.
    OldLineEnds,
    /// Another program wrote it, and its text was taken over.
    Followed,
    /// Another program wrote it, and its lines end otherwise. This document cannot
    /// become that text, so the file has to be opened again.
    OtherLineEnds,
    /// Its text is in another file too, which has these words for it.
    Copied(String),
    Trouble(String),
}

/// Returns whether that was seen to.
type OnReport = Rc<dyn Fn(Report) -> bool>;
/// Makes an edit that comes from elsewhere, and leaves the view where it is. It is
/// told where each place of the text is afterwards.
type OnReplace = Rc<dyn Fn(&dyn Fn(), &dyn Fn(usize) -> usize)>;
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
    /// It is gone, and the researcher wants it written again.
    is_wanted: bool,
}

/// What is at the path of a file.
#[derive(PartialEq)]
enum Found {
    /// What this application knows of.
    Known,
    Other(Vec<u8>),
    Nothing,
    /// Another program holds it just now.
    Unreadable,
}

pub struct OpenFile {
    /// Names this document as long as it is open. Opened again it has another one.
    pub number: u64,
    /// It is never disposed. That would take along whatever still follows it, and names are shown by what outlives
    /// a file.
    path: RwSignal<PathBuf>,
    /// Names the path, and still does when its folder is gone.
    id: RefCell<PaperId>,
    /// The document makes every line end like this.
    pub line_ending: &'static str,
    /// The file has lines that end with a single `\r`. No document holds those, so the
    /// first save makes others of them.
    has_old_line_ends: bool,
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
    unrecorded: RefCell<Vec<Unrecorded>>,
    /// Who edits just now, and who did since the last save began.
    editing: Cell<Author>,
    edited_by: RefCell<Vec<Author>>,
    on_edit: RefCell<Option<OnEdit>>,
    on_saving: RefCell<Option<OnSaving>>,
    on_written: RefCell<Option<OnWritten>>,
    on_report: RefCell<Option<OnReport>>,
    on_replace: RefCell<Option<OnReplace>>,

    saves: RefCell<SaveTracker>,
    on_disk: Arc<Mutex<OnDisk>>,
    /// The next save, and since when it is waited for.
    autosave: Cell<Option<(Timer, Instant)>>,
    /// How long after the next save that fails another one comes.
    try_again_after: Cell<Duration>,
    pub save_state: RwSignal<SaveState>,

    /// Text of this file from an earlier time that was never saved. The researcher
    /// has yet to say what becomes of it.
    pub never_saved: RwSignal<Option<Unsaved>>,
    /// Whether text of now is in the state folder, and the revision it is of.
    is_kept: Cell<bool>,
    kept_revision: Cell<Option<u64>>,
    /// Counts what is kept and let go. A late one can be told apart.
    turn: Cell<u64>,
    /// The turn that the state folder has.
    kept_turn: Arc<Mutex<u64>>,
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
        let file = Self::load(state, path, true)?;
        file.lock.replace(Some(lock));
        Ok(file)
    }

    /// Open a file that is only read.
    pub fn read(state: Arc<State>, path: &Path) -> Result<Rc<Self>, OpenError> {
        Self::load(state, path, false)
    }

    /// Open the file again, for a document that takes the place of this one. This one writes nothing from then on, and
    /// nobody else gets to write the file in between. If the file cannot be read, this one goes on as it was.
    pub fn read_anew(&self) -> Result<Rc<Self>, OpenError> {
        let path = self.path();
        // Held, so that no save comes between.
        let mut disk = lock(&self.on_disk);
        self.state.settle_edits(&self.id.borrow(), &path)?;
        let new = Self::load(self.state.clone(), &path, true)?;
        disk.is_away = true;
        new.lock.replace(self.lock.take());
        Ok(new)
    }

    /// The caller has the lock of a file that is edited, and gives it to it.
    fn load(state: Arc<State>, path: &Path, is_edited: bool) -> Result<Rc<Self>, OpenError> {
        let file = files::load(path)?;
        let id = PaperId::of(path);
        let scope = Scope::new();
        let document = scope.enter(|| Rc::new(TextDocument::new(scope, file.text.as_str())));
        let text = document.text();
        // What the document makes of every line that is put into it.
        let line_ending = LineEndingDetermination::determine(&text).unwrap_or(LineEnding::Lf).get_chars();
        // A file that is only read is not written, so nothing is brought back into it.
        let kept = is_edited.then(|| unsaved::find(&state, &id)).flatten();
        let never_saved = kept.clone().and_then(|kept| unless_there(kept, &String::from(&text), line_ending));
        if kept.is_some() && never_saved.is_none() {
            // It got there after all.
            let _ = unsaved::keep(&state, &id, None);
        }
        let number = xvc_core::next_id();
        let open = Rc::new(Self {
            number,
            path: Scope::new().create_rw_signal(path.to_path_buf()),
            line_ending,
            has_old_line_ends: file.text != String::from(&text),
            scope,
            document_id: format!("{}-{}-{number}", std::process::id(), id.key),
            id: RefCell::new(id),
            document: document.clone(),
            bom: Cell::new(file.bom),
            state,
            lock: RefCell::default(),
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
            on_report: RefCell::default(),
            on_replace: RefCell::default(),
            saves: RefCell::default(),
            on_disk: Arc::new(Mutex::new(OnDisk {
                path: path.to_path_buf(),
                hash: file.hash,
                revision: 0,
                is_away: false,
                is_wanted: false,
            })),
            autosave: Cell::default(),
            try_again_after: Cell::new(TRY_AGAIN_AFTER),
            save_state: scope.create_rw_signal(SaveState::Saved),
            never_saved: scope.create_rw_signal(never_saved),
            is_kept: Cell::default(),
            kept_revision: Cell::default(),
            turn: Cell::default(),
            kept_turn: Arc::default(),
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

    /// Call `reported` with what the window has to hear, some of it at once. It
    /// returns whether that was seen to.
    pub fn on_report(self: &Rc<Self>, reported: impl Fn(&Rc<Self>, Report) -> bool + 'static) {
        let this = Rc::downgrade(self);
        let reported = move |report| this.upgrade().is_some_and(|file| reported(&file, report));
        self.on_report.replace(Some(Rc::new(reported)));
        if self.has_old_line_ends {
            self.report(Report::OldLineEnds);
        }
    }

    fn report(&self, report: Report) -> bool {
        let reported = self.on_report.borrow().clone();
        reported.is_some_and(|reported| reported(report))
    }

    /// Have `replaced` make the edits that come from elsewhere.
    pub fn on_replace(&self, replaced: impl Fn(&dyn Fn(), &dyn Fn(usize) -> usize) + 'static) {
        self.on_replace.replace(Some(Rc::new(replaced)));
    }

    /// What the file holds on disk, as far as this application knows.
    pub fn hash(&self) -> ContentHash {
        lock(&self.on_disk).hash
    }

    /// What it was when it was opened, as its first revision.
    pub fn opened(&self) -> ContentHash {
        self.versions.borrow().first().map_or_else(|| self.hash(), |(hash, _)| *hash)
    }

    /// Whether all of it is on disk.
    pub fn is_saved(&self) -> bool {
        self.is_on_disk()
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
        self.on_report.take();
        self.on_replace.take();
        self.forget_responses();
        if self.is_on_disk() {
            self.forget_unsaved();
        }
        lock(&self.on_disk).is_away = true;
        self.lock.take();
    }

    /// Close it, and free what it owned once nothing moves in its views any more.
    pub fn let_go(&self) {
        self.close();
        let scope = self.scope;
        Timer::after(PARTING, move || scope.dispose());
    }

    // Moving

    pub fn path(&self) -> PathBuf {
        self.path.get_untracked()
    }

    /// The path for what shows it, and has to show another one once the file moves.
    pub fn follow_path(&self) -> PathBuf {
        self.path.get()
    }

    pub fn name(&self) -> String {
        self.path.with_untracked(|path| name_of(path))
    }

    /// The same for a name.
    pub fn follow_name(&self) -> String {
        self.path.with(|path| name_of(path))
    }

    /// By this its text is kept, also once its folder is gone.
    pub fn id(&self) -> PaperId {
        self.id.borrow().clone()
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
        if id == PaperId::of(&self.path()) {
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
        // How it is typeset goes with a main document.
        let (from, to_id) = (PaperId::of(&self.path()), PaperId::of(to));
        let was = self.id.replace(to_id.clone());
        // What is offered goes along.
        if let Ok(kept) = unsaved::carry(&self.state, self.never_saved.get_untracked(), &was, to) {
            self.never_saved.set(kept.and_then(|kept| unless_there(kept, &self.text(), self.line_ending)));
        }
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
        {
            let mut disk = lock(&self.on_disk);
            disk.path = to.to_path_buf();
            disk.is_away = false;
        }
        self.path.set(to.to_path_buf());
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

    /// What the file would be if it was saved now.
    pub fn bytes(&self) -> Vec<u8> {
        files::encode(&self.text(), self.bom.get())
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
        if !self.is_paused() {
            self.save_state.set(SaveState::Unsaved);
        }
        // While nothing is saved, that is when the text is kept.
        self.schedule_save();
    }

    /// Make one edit of these, which can be undone. Whatever shows the text stays
    /// where it is in it.
    fn replace(&self, differences: &Differences, author: Author) {
        if differences.stretches.is_empty() {
            return;
        }
        let edit = || {
            let mut edits = differences
                .stretches
                .iter()
                .map(|(range, new)| (Selection::region(range.start, range.end, CursorAffinity::Backward), *new));
            self.edit_as(author, || self.document.edit(&mut edits, EditType::Other));
        };
        let replaced = self.on_replace.borrow().clone();
        match replaced {
            Some(replaced) => replaced(&edit, &|place| differences.place(place)),
            None => edit(),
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

    /// Make an edit of Lemma's that was worked out for the text as it is now, all of
    /// it as one step that can be undone. What it changed is followed from then on.
    pub fn make(&self, label: &str, parts: &[Part]) -> RwSignal<ChangeSet> {
        let mut edits = parts
            .iter()
            .map(|part| (Selection::region(part.range.start, part.range.end, CursorAffinity::Backward), &*part.new));
        self.edit_as(Author::Lemma, || self.document.edit(&mut edits, EditType::Other));
        let mut changes = ChangeSet::default();
        for part in parts {
            let edit = ProposedEdit {
                label: label.to_owned(),
                target: part.range.clone(),
                before: part.old.clone(),
                after: part.new.clone(),
            };
            changes.applied(&edit, part.after.clone());
        }
        let changes = self.scope.create_rw_signal(changes);
        self.follow(changes);
        changes
    }

    /// Put back what was undone of a response, where its surroundings are as they were.
    pub fn redo_undone(&self, response: RwSignal<ChangeSet>) -> usize {
        let undone = response.with_untracked(|changes| changes.undone(&RopeSource(&self.text.borrow())));
        if !undone.is_empty() {
            self.write_in(&undone);
        }
        undone.len()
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
                since.min(now)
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

    /// Save now, and have the receipt of an edit say that it is on disk. `saved` is
    /// told whether it got there. If it did not, its receipt is no longer waited for:
    /// whoever asked for the edit takes it back.
    pub fn save_edit(
        self: &Rc<Self>,
        made: Made,
        changes: RwSignal<ChangeSet>,
        saved: impl FnOnce(Result<(), String>) + 'static,
    ) {
        self.unrecorded.borrow_mut().push(Unrecorded { made, changes, saved: Some(Box::new(saved)) });
        self.save();
        let reason = match self.save_state.get_untracked() {
            SaveState::ChangedOnDisk => "changed on disk",
            SaveState::Missing => "is no longer on disk",
            _ => return,
        };
        self.report_edits(None, &Err(format!("{} {reason}, so it is not saved yet.", self.name())));
    }

    /// Say how it went for these edits, or for all that wait.
    fn report_edits(&self, which: Option<&[Made]>, result: &Result<(), String>) {
        let is_meant = |edit: &mut Unrecorded| which.is_none_or(|which| which.contains(&edit.made));
        let reported: Vec<Unrecorded> = self.unrecorded.borrow_mut().extract_if(.., is_meant).collect();
        for saved in reported.into_iter().filter_map(|edit| edit.saved) {
            saved(result.clone());
        }
    }

    /// What the next save has to put on record.
    fn edits_to_record(&self) -> Vec<Recorded> {
        let text = self.text();
        let record = |edit: &Unrecorded| Recorded {
            made: edit.made.clone(),
            changes: edit.changes.with_untracked(|changes| changes.noted(&*text)),
        };
        self.unrecorded.borrow().iter().map(record).collect()
    }

    /// Whether the researcher has to say first what becomes of the file.
    fn is_paused(&self) -> bool {
        self.save_state.with_untracked(|state| matches!(state, SaveState::ChangedOnDisk | SaveState::Missing))
    }

    /// Whether the file holds this text, as far as this application knows.
    fn is_on_disk(&self) -> bool {
        self.saves.borrow().is_saved() && self.save_state.with_untracked(|state| *state != SaveState::Missing)
    }

    /// Whether the file is gone and nothing was written here since it was there. Then
    /// nothing is lost if it is closed, or if another version takes its place.
    pub fn is_only_gone(&self) -> bool {
        self.save_state.get_untracked() == SaveState::Missing
            && self.saves.borrow().saved_revision() == self.revision.get_untracked()
    }

    fn cancel_autosave(&self) {
        if let Some((timer, _)) = self.autosave.take() {
            timer.cancel();
        }
    }

    /// Write the current text, unless a save is running; that one is followed
    /// by another when it ends. As long as nothing can be saved, the text is kept
    /// elsewhere.
    pub fn save(self: &Rc<Self>) {
        self.save_and(|| self.announce(Saving::Begins));
    }

    fn save_and(self: &Rc<Self>, announce: impl FnOnce()) {
        self.cancel_autosave();
        if self.is_read_only() {
            // It was closed meanwhile.
            return;
        }
        if self.is_paused() {
            self.keep_unsaved();
            return self.look_whether_it_is_back();
        }
        let Some(revision) = self.saves.borrow_mut().begin() else { return };
        announce();
        let (text, bom) = (self.text.borrow().clone(), self.bom.get());
        let by = self.edited_by.take();
        let on_disk = self.on_disk.clone();
        let (state, edits) = (self.state.clone(), self.edits_to_record());
        let recorded: Vec<Made> = edits.iter().map(|edit| edit.made.clone()).collect();
        let file = self.clone();
        let own = by.clone();
        let finished = self.scope.create_sender(move |result| {
            if !matches!(result, Some(Ok(_))) {
                file.edited_by_also(&own);
            }
            file.saved(revision, &recorded, result);
        });
        std::thread::spawn(move || {
            let text: Arc<str> = Arc::from(String::from(&text));
            let mut disk = lock(&on_disk);
            let is_late = disk.is_away || disk.revision > revision;
            let result = (!is_late).then(|| write(&state, (&text, bom), &mut disk, revision, by, &edits));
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
        recorded: &[Made],
        result: Option<Result<(Arc<str>, ContentHash), FileError>>,
    ) {
        let more = self.saves.borrow_mut().finished(revision, matches!(result, Some(Ok(_))));
        match result {
            Some(Ok((text, hash))) => self.reached_disk(revision, text, hash, recorded),
            // That is what the researcher was asked about, and has answered since this save began.
            Some(Err(error)) if is_asked_about(&error) && lock(&self.on_disk).is_wanted => return self.save(),
            Some(Err(error)) => return self.not_saved(&error),
            None => {}
        }
        if more && !self.unrecorded.borrow().is_empty() {
            // Lemma waits for these.
            self.save();
        } else if !self.saves.borrow().is_saved() && self.autosave.get().is_none() {
            self.schedule_save();
        }
    }

    fn reached_disk(&self, revision: u64, text: Arc<str>, hash: ContentHash, recorded: &[Made]) {
        self.versions.borrow_mut().push((hash, revision));
        // Edits made while an older text was being saved wait for the next.
        self.report_edits(Some(recorded), &Ok(()));
        // Another save may have been faster to say so.
        if revision < self.saves.borrow().saved_revision() {
            return;
        }
        self.try_again_after.set(TRY_AGAIN_AFTER);
        let is_saved = self.saves.borrow().is_saved();
        self.save_state.set(if is_saved { SaveState::Saved } else { SaveState::Unsaved });
        if is_saved {
            self.forget_unsaved();
        }
        self.tell_written(revision, text, hash);
    }

    fn tell_written(&self, revision: u64, text: Arc<str>, hash: ContentHash) {
        if let Some(written) = &*self.on_written.borrow() {
            written(revision, text, hash);
        }
    }

    fn not_saved(self: &Rc<Self>, error: &FileError) {
        self.report_edits(None, &Err(error.to_string()));
        self.save_state.set(match error {
            FileError::ChangedOnDisk(_) => SaveState::ChangedOnDisk,
            FileError::Io { source, .. } if source.kind() == ErrorKind::NotFound => SaveState::Missing,
            // Its name is enough here. A long path would leave no room for what can be done.
            error => SaveState::Failed(error.to_string().replace(&self.path().display().to_string(), &self.name())),
        });
        self.announce(Saving::Failed);
        self.keep_unsaved();
        if self.is_paused() {
            self.look_whether_it_is_back();
        } else {
            self.try_again_later();
        }
    }

    /// A program that puts a new file in the place of another may take it away first.
    fn look_whether_it_is_back(self: &Rc<Self>) {
        if self.save_state.get_untracked() == SaveState::Missing {
            self.look_at_disk();
        }
    }

    /// Save once more after a while, unless an edit has brought that about already.
    fn try_again_later(self: &Rc<Self>) {
        if self.autosave.get().is_some() {
            return;
        }
        let wait = self.try_again_after.get();
        self.try_again_after.set((2 * wait).min(TRY_AGAIN_AT_LEAST_EVERY));
        let file = self.clone();
        let timer = Timer::after(wait, move || {
            file.autosave.take();
            // Nobody makes way for it. What is on disk has to be typeset meanwhile.
            file.save_and(|| {});
        });
        // As if it was waited for only then, so that an edit is saved as soon as ever.
        self.autosave.set(Some((timer, Instant::now() + wait)));
    }

    /// Save what is not on disk yet and wait for it, before the file is closed,
    /// moved or handed over. Returns whether everything is on disk.
    pub fn settle(self: &Rc<Self>) -> bool {
        if self.is_on_disk() {
            return true;
        }
        if self.is_paused() {
            return false;
        }
        self.cancel_autosave();
        let (revision, text) = (self.revision.get_untracked(), self.text());
        let edits = self.edits_to_record();
        let recorded: Vec<Made> = edits.iter().map(|edit| edit.made.clone()).collect();
        self.announce(Saving::Begins);
        // Waits for a save that is running.
        let by = self.edited_by.take();
        let result =
            write(&self.state, (&text, self.bom.get()), &mut lock(&self.on_disk), revision, by.clone(), &edits);
        match result {
            Ok(hash) => {
                self.saves.borrow_mut().settled(revision);
                self.reached_disk(revision, Arc::from(text), hash, &recorded);
                true
            }
            Err(error) => {
                self.edited_by_also(&by);
                self.not_saved(&error);
                false
            }
        }
    }

    // What other programs write

    /// See whether something else wrote the file, before the next save would find
    /// out. If nothing here is unsaved, the text follows it.
    pub fn look_at_disk(self: &Rc<Self>) {
        let state = self.save_state.get_untracked();
        if self.is_read_only() || state == SaveState::ChangedOnDisk {
            return;
        }
        let file = self.clone();
        let seen = self.scope.create_sender(move |(known, found)| file.found(known, found));
        let on_disk = self.on_disk.clone();
        std::thread::spawn(move || {
            if let Some((known, found)) = look_until_at_rest(&on_disk)
                && (found != Found::Known || state == SaveState::Missing)
            {
                seen((known, found));
            }
        });
    }

    /// Something was found where this application knew of `known`. Meanwhile
    /// anything may have happened here.
    fn found(self: &Rc<Self>, known: ContentHash, found: Found) {
        let is_wanted = {
            let disk = lock(&self.on_disk);
            if disk.is_away || disk.hash != known {
                return;
            }
            disk.is_wanted
        };
        let state = self.save_state.get_untracked();
        match found {
            _ if state == SaveState::ChangedOnDisk => {}
            // It is back as it was.
            Found::Known if state == SaveState::Missing && self.saves.borrow().is_saved() => {
                self.save_state.set(SaveState::Saved);
                self.forget_unsaved();
            }
            Found::Known if state == SaveState::Missing => {
                self.save_state.set(SaveState::Unsaved);
                self.save();
            }
            Found::Known | Found::Unreadable => {}
            // It is about to be written there.
            Found::Nothing if is_wanted => {}
            Found::Nothing => {
                self.save_state.set(SaveState::Missing);
                self.keep_unsaved();
            }
            Found::Other(bytes) => {
                let is_clean =
                    state == SaveState::Saved && self.saves.borrow().is_at_rest() && self.autosave.get().is_none();
                let theirs = is_clean.then(|| files::decode(bytes)).flatten();
                if !theirs.is_some_and(|theirs| self.follow_disk(&theirs)) {
                    self.save_state.set(SaveState::ChangedOnDisk);
                    self.keep_unsaved();
                }
            }
        }
    }

    /// Settle a change something else made to the file. Taking the version on
    /// disk is an ordinary edit, which can be undone, unless its lines end otherwise.
    pub fn resolve_disk_change(self: &Rc<Self>, take_theirs: bool) {
        let path = self.path();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.save_state.set(SaveState::Missing);
                return self.keep_unsaved();
            }
            Err(error) => {
                self.report(Report::Trouble(format!("{} cannot be read now. {error}", self.name())));
                return;
            }
        };
        if !take_theirs {
            lock(&self.on_disk).hash = ContentHash::of(&bytes);
            self.saves.borrow_mut().replaced();
            self.save_state.set(SaveState::Unsaved);
            return self.save();
        }
        match files::decode(bytes) {
            Some(theirs) => _ = self.follow_disk(&theirs),
            None => _ = self.report(Report::Trouble(FileError::NotUtf8(path).to_string())),
        }
    }

    /// Have the text that something else wrote. Whoever hears of what is saved hears
    /// of it. False if it could not be done.
    fn follow_disk(self: &Rc<Self>, theirs: &LoadedFile) -> bool {
        if !self.take_over(theirs, Author::External) {
            // What is open next would offer it.
            self.forget_unsaved();
            let is_seen_to = self.report(Report::OtherLineEnds);
            if !is_seen_to {
                self.keep_unsaved();
            }
            return is_seen_to;
        }
        self.tell_written(self.revision.get_untracked(), Arc::from(theirs.text.as_str()), theirs.hash);
        self.report(Report::Followed);
        true
    }

    /// Take over what something else put on disk, as one edit that can be undone.
    /// Nothing is written. False if this document cannot become that text, because
    /// its lines end otherwise; then the file has to be opened again.
    pub fn take_over(self: &Rc<Self>, theirs: &LoadedFile, author: Author) -> bool {
        let before = self.text();
        let differences = Differences::between(&before, &theirs.text);
        let is_other = |new: &str| {
            if self.line_ending == "\n" { new.contains('\r') } else { new.replace("\r\n", "").contains(['\r', '\n']) }
        };
        if differences.stretches.iter().any(|(_, new)| is_other(new)) {
            return false;
        }
        self.replace(&differences, author);
        self.cancel_autosave();
        let revision = self.revision.get_untracked();
        {
            let mut disk = lock(&self.on_disk);
            (disk.hash, disk.revision, disk.is_away, disk.is_wanted) = (theirs.hash, revision, false, false);
        }
        self.bom.set(theirs.bom);
        self.edited_by.take();
        // An edit of Lemma's that never got there is not what is saved next.
        self.report_edits(None, &Err(format!("{} changed on disk, so it was not saved.", self.name())));
        self.saves.borrow_mut().settled(revision);
        self.versions.borrow_mut().push((theirs.hash, revision));
        self.save_state.set(SaveState::Saved);
        self.forget_unsaved();
        true
    }

    /// Write a file that is gone to where it was. One that came back meanwhile is
    /// not replaced.
    pub fn write_again(self: &Rc<Self>) {
        if self.save_state.get_untracked() != SaveState::Missing {
            return;
        }
        lock(&self.on_disk).is_wanted = true;
        self.saves.borrow_mut().replaced();
        self.save_state.set(SaveState::Unsaved);
        self.save();
    }

    /// Write the text to another place too, which the researcher chose.
    pub fn save_copy(self: &Rc<Self>, to: PathBuf) {
        if PaperId::of(&to) == *self.id.borrow() {
            return self.write_again();
        }
        let bytes = files::encode(&self.text(), self.bom.get());
        let (file, copy) = (self.clone(), to.display().to_string());
        let written = self.scope.create_sender(move |written: io::Result<()>| {
            file.report(match written {
                Ok(()) => Report::Copied(format!("A copy of {} is saved as {copy}.", file.name())),
                Err(error) => Report::Trouble(format!("The copy was not saved. {error}")),
            });
        });
        std::thread::spawn(move || written(export::save(&to, &bytes)));
    }

    // What cannot be saved

    /// Keep the text in the state folder while the file cannot have it.
    fn keep_unsaved(self: &Rc<Self>) {
        let revision = self.revision.get_untracked();
        if self.is_read_only() || self.is_on_disk() || self.kept_revision.get() == Some(revision) {
            return;
        }
        self.is_kept.set(true);
        self.kept_revision.set(Some(revision));
        let file = self.clone();
        let failed = self.scope.create_sender(move |()| {
            if file.kept_revision.get() == Some(revision) {
                file.kept_revision.set(None);
            }
        });
        let (text, path, bom) = (self.text.borrow().clone(), self.path().display().to_string(), self.bom.get());
        let earlier = self.never_saved.get_untracked().map(Box::new);
        let (state, id, on_disk) = (self.state.clone(), self.id.borrow().clone(), self.on_disk.clone());
        let (turn, kept_turn) = (self.next_turn(), self.kept_turn.clone());
        std::thread::spawn(move || {
            let base = lock(&on_disk).hash;
            let kept = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64);
            let text = Unsaved { path, text: String::from(&text), bom, base, kept, earlier };
            let mut last = lock(&kept_turn);
            if *last > turn {
                return;
            }
            match unsaved::keep(&state, &id, Some(&text)) {
                Ok(()) => *last = turn,
                Err(_) => failed(()),
            }
        });
    }

    fn next_turn(&self) -> u64 {
        self.turn.set(self.turn.get() + 1);
        self.turn.get()
    }

    /// The text is on disk, or nobody wants it any more. One from an earlier time
    /// stays until the researcher has decided about it.
    pub fn forget_unsaved(&self) {
        if self.is_kept.replace(false) {
            self.keep_never_saved();
        }
    }

    /// Keep what was offered and has no answer yet, and nothing else.
    fn keep_never_saved(&self) {
        self.kept_revision.set(None);
        // Waits for one that is just being written, which would come after this.
        let mut last = lock(&self.kept_turn);
        *last = self.next_turn();
        let _ = self.never_saved.with_untracked(|text| unsaved::keep(&self.state, &self.id.borrow(), text.as_ref()));
    }

    /// Put text that was never saved into the document, as one edit that can be
    /// undone. It stays in the state folder until it is on disk.
    pub fn bring_back(self: &Rc<Self>) {
        let Some(text) = self.never_saved.get_untracked() else { return };
        let before = self.text();
        let after = brought_into(&before, &text.text, self.line_ending);
        let differences = Differences::between(&before, &after);
        if differences.stretches.is_empty() {
            return self.discard_never_saved();
        }
        self.never_saved.set(text.earlier.map(|earlier| *earlier));
        self.is_kept.set(true);
        self.replace(&differences, Author::You);
    }

    /// The researcher does not want the text that was never saved.
    pub fn discard_never_saved(self: &Rc<Self>) {
        let Some(text) = self.never_saved.get_untracked() else { return };
        self.never_saved.set(text.earlier.map(|earlier| *earlier));
        if self.is_kept.get() {
            // It is kept with what is not saved now.
            self.kept_revision.set(None);
            self.keep_unsaved();
        } else {
            self.keep_never_saved();
        }
    }
}

/// See what is at the path of a file, unless it is closed or just being moved.
fn look(on_disk: &Mutex<OnDisk>) -> Option<(ContentHash, Found)> {
    // Held, so that no save of ours is taken for another's.
    let disk = lock(on_disk);
    if disk.is_away {
        return None;
    }
    let found = match std::fs::read(&disk.path) {
        Ok(bytes) if ContentHash::of(&bytes) == disk.hash => Found::Known,
        Ok(bytes) => Found::Other(bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => Found::Nothing,
        Err(_) => Found::Unreadable,
    };
    Some((disk.hash, found))
}

fn look_until_at_rest(on_disk: &Mutex<OnDisk>) -> Option<(ContentHash, Found)> {
    let mut last = look(on_disk)?;
    for _ in 0..LOOKS {
        if last.1 == Found::Known {
            break;
        }
        std::thread::sleep(REST);
        let next = look(on_disk)?;
        let is_at_rest = next == last && next.1 != Found::Unreadable;
        last = next;
        if is_at_rest {
            break;
        }
    }
    Some(last)
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The text as a document has it whose lines end like this.
fn with_line_ends(text: &str, line_ending: &str) -> String {
    let text = text.replace("\r\n", "\n");
    if line_ending == "\n" { text } else { text.replace('\n', line_ending) }
}

/// A text that is kept, as a document that has `before` now can take it. What is the same
/// in both stays as it is, however its lines end. The rest gets the line ends of the
/// document.
fn brought_into(before: &str, kept: &str, line_ending: &str) -> String {
    let (mut after, mut done) = (String::with_capacity(kept.len()), 0);
    for (range, new) in Differences::between(before, kept).stretches {
        after += &before[done..range.start];
        after += &with_line_ends(new, line_ending);
        done = range.end;
    }
    after + &before[done..]
}

/// What is kept, without what a document with this text has already.
fn unless_there(kept: Unsaved, text: &str, line_ending: &str) -> Option<Unsaved> {
    kept.unless(&|kept| brought_into(text, kept, line_ending) == text)
}

/// Write a file that is gone. One that came back meanwhile is replaced only if it is
/// what it was.
fn write_anew(path: &Path, text: &str, bom: bool, before: ContentHash) -> Result<ContentHash, FileError> {
    let folder = path.parent().unwrap_or(path);
    fence::check(path)
        .and_then(|()| std::fs::create_dir_all(folder))
        .map_err(|source| FileError::Io { path: path.to_path_buf(), source })?;
    match files::create(path, &files::encode(text, bom)) {
        Err(FileError::Io { source, .. }) if source.kind() == ErrorKind::AlreadyExists => {
            files::save(path, text, bom, before)
        }
        made => made,
    }
}

/// An edit of Lemma's with where its parts are in the text that is written.
struct Recorded {
    made: Made,
    changes: Vec<AppliedChange>,
}

/// Write the text if the file still is what it was when `on_disk` was taken,
/// have the receipts of Lemma's edits in it say so, and keep both texts in the
/// history. A receipt knows what is about to be written before it is, so whoever
/// finds it after a crash can tell. Where that cannot be noted, nothing is written.
fn write(
    state: &State,
    (text, bom): (&str, bool),
    on_disk: &mut OnDisk,
    revision: u64,
    mut by: Vec<Author>,
    edits: &[Recorded],
) -> Result<ContentHash, FileError> {
    let (path, before, is_wanted) = (on_disk.path.clone(), on_disk.hash, on_disk.is_wanted);
    let save = || if is_wanted { write_anew(&path, text, bom, before) } else { files::save(&path, text, bom, before) };
    let after = ContentHash::of(&files::encode(text, bom));
    if by.is_empty() {
        by.push(Author::You);
    }
    let run = edits.first().map(|edit| edit.made.run.clone());
    let kept = Save { path: path.clone(), before, after, by, run };
    let written = state.save_kept(state.tracked().as_deref(), &kept, (text, bom), || {
        for Recorded { made, changes } in edits {
            state.announce_text(&made.engine, &made.operation, (before, after), changes.clone()).map_err(|error| {
                FileError::Io { path: path.clone(), source: io::Error::other(format!("Nothing can be noted: {error}")) }
            })?;
        }
        let hash = save()?;
        for Recorded { made, .. } in edits {
            // If this fails, the receipt still says enough to find out later.
            let _ = state.complete_receipt(&made.engine, &made.operation);
        }
        Ok(hash)
    });
    // Windows also says that there is no file when it does not let this application write one.
    let is_there = |source: &io::Error| source.kind() == ErrorKind::NotFound && path.try_exists().unwrap_or_default();
    let written = written.map_err(|error| match error {
        FileError::Io { path, source } if is_there(&source) => FileError::Io { path, source: io::Error::other(source) },
        error => error,
    });
    // It is asked about again, unless this is only tried once more.
    on_disk.is_wanted = is_wanted && written.as_ref().is_err_and(|error| !is_asked_about(error));
    (on_disk.hash, on_disk.revision) = (written?, revision);
    Ok(on_disk.hash)
}

/// Whether the researcher has to say what becomes of a file that could not be saved for this reason.
fn is_asked_about(error: &FileError) -> bool {
    matches!(error, FileError::ChangedOnDisk(_))
        || matches!(error, FileError::Io { source, .. } if source.kind() == ErrorKind::NotFound)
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

#[cfg(test)]
mod tests;
