//! What a researcher marks in a paper by someone else: passages, pages and notes.
//!
//! Nothing is written into the PDF or beside it. A mark is painted only on the bytes it
//! was made in, or on those it was attached to by the researcher. When a file has
//! changed, the marks from before are listed with what they were on, and where the same
//! words are now is offered to be looked at.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use exposition_workspace::files::ContentHash;
use exposition_workspace::research::library::{self, Anchor, Library, LibraryError, Mark, MarkKind, Paper};
use exposition_workspace::state::State;
use exposition_workspace::tex::{PagePoint, PageRect, PageSpan};
use floem::kurbo::{Point, Rect};
use floem::prelude::*;
use floem::views::editor::text::Document as _;
use floem::views::editor::text_document::TextDocument;

use super::anchor::{self, Places, Sought};
use super::{Document, Panel, Reader};

/// How long nothing has to be typed before a note is saved.
const PAUSE: Duration = Duration::from_millis(500);
/// How long it is offered to take back what was done.
const OFFERED: Duration = Duration::from_secs(8);

/// Where marks are kept, and for whom: a project, or reading by itself.
#[derive(Clone)]
pub struct Keep {
    pub state: Arc<State>,
    pub scope: library::Scope,
}

impl Keep {
    fn library(&self) -> library::Result<Arc<Library>> {
        self.state.library()
    }
}

/// A mark as it is on a page of what is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub number: i64,
    pub kind: MarkKind,
    pub rects: Vec<PageRect>,
    /// It begins here, so this is where its signs are.
    pub is_first: bool,
    pub has_note: bool,
}

/// The note that is open.
#[derive(Clone)]
pub struct Card {
    pub number: i64,
    /// What it is beside, in the pane.
    pub around: Rect,
    pub text: Rc<TextDocument>,
    /// Whether it is to have the keyboard.
    pub is_asked: bool,
    scope: Scope,
}

impl Card {
    /// Grows with everything that is typed.
    pub fn revision(&self) -> RwSignal<u64> {
        self.text.cache_rev()
    }

    pub fn length(&self) -> usize {
        self.text.text().len()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Saving {
    #[default]
    Done,
    /// Something was typed.
    Soon,
    Failed(String),
    /// Another window wrote something else there.
    Changed,
}

impl Saving {
    /// Whether it is not saved, and does not come to be by itself.
    pub fn is_trouble(&self) -> bool {
        matches!(self, Self::Failed(_) | Self::Changed)
    }
}

/// What can be taken back.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Added(i64),
    Removed(i64),
}

pub struct Marks {
    reader: Weak<Reader>,
    scope: Scope,
    keep: RefCell<Keep>,
    path: PathBuf,
    /// This PDF as it is known, once something is noted about it.
    pub paper: RwSignal<Option<Paper>>,
    pub all: RwSignal<Rc<Vec<Mark>>>,
    /// What is shown now.
    pub hash: Memo<Option<ContentHash>>,
    /// The marks of each page.
    pub drawn: Memo<Rc<HashMap<usize, Vec<Drawn>>>>,
    pub card: RwSignal<Option<Card>>,
    pub saving: RwSignal<Saving>,
    /// The mark as it was when its note was opened or saved last. What is typed is a
    /// change to that, whatever has been read since.
    base: RefCell<Option<Mark>>,
    typed: Cell<u64>,
    /// A note on a page that was begun just now, until it is put away.
    blank: Cell<Option<i64>>,
    done: RefCell<Vec<Act>>,
    /// Something was done that can be taken back.
    pub told: RwSignal<Option<(&'static str, i64)>>,
    tellings: Cell<u64>,
    pub trouble: RwSignal<Option<String>>,
    /// Where the marks from before may be now, for each of them.
    pub places: RwSignal<Rc<HashMap<i64, Places>>>,
    /// Which of its places is looked at.
    pub looked: RwSignal<HashMap<i64, usize>>,
    /// The place that was shown last. It stays in sight while the list is open.
    pub offered: RwSignal<Option<PageSpan>>,
    /// Counts the searches. A late one is dropped.
    search: Arc<AtomicU64>,
    /// A PDF with these bytes that is not where it was.
    pub lost: RwSignal<Option<Paper>>,
    /// The version for which the researcher closed what was said about it.
    pub dismissed: RwSignal<Option<ContentHash>>,
}

fn hash_of(document: &Document) -> Option<ContentHash> {
    ContentHash::try_from(document.fingerprint.clone()).ok()
}

/// A passage as the marks have it.
fn span_of(anchor: &Anchor) -> Option<PageSpan> {
    let (first, last) = (anchor.parts.first()?, anchor.parts.last()?);
    let end = PagePoint { page: last.page, slot: last.to };
    Some(PageSpan { start: PagePoint { page: first.page, slot: first.from }, end })
}

fn drawn(marks: &[Mark], hash: ContentHash) -> HashMap<usize, Vec<Drawn>> {
    let mut pages: HashMap<usize, Vec<Drawn>> = HashMap::new();
    for mark in marks {
        let Some(anchor) = mark.anchor(hash) else { continue };
        for (index, part) in anchor.parts.iter().enumerate() {
            pages.entry(part.page).or_default().push(Drawn {
                number: mark.number,
                kind: mark.kind,
                rects: part.rects.iter().map(|r| PageRect::new(r[0], r[1], r[2], r[3])).collect(),
                is_first: index == 0,
                has_note: !mark.note.trim().is_empty(),
            });
        }
    }
    pages
}

impl Marks {
    fn new(reader: &Rc<Reader>, keep: Keep) -> Rc<Self> {
        let scope = reader.scope;
        let shown = reader.shown;
        let all = scope.create_rw_signal(Rc::new(Vec::<Mark>::new()));
        let hash = scope.create_memo(move |_| shown.with(|shown| shown.as_ref().and_then(|s| hash_of(&s.document))));
        let drawn = scope
            .create_memo(move |_| Rc::new(hash.get().map(|hash| all.with(|all| drawn(all, hash))).unwrap_or_default()));
        Rc::new(Self {
            reader: Rc::downgrade(reader),
            scope,
            keep: RefCell::new(keep),
            path: reader.path.clone(),
            paper: scope.create_rw_signal(None),
            all,
            hash,
            drawn,
            card: scope.create_rw_signal(None),
            saving: scope.create_rw_signal(Saving::Done),
            base: RefCell::default(),
            typed: Cell::default(),
            blank: Cell::default(),
            done: RefCell::default(),
            told: scope.create_rw_signal(None),
            tellings: Cell::default(),
            trouble: scope.create_rw_signal(None),
            places: scope.create_rw_signal(Rc::default()),
            offered: scope.create_rw_signal(None),
            looked: scope.create_rw_signal(HashMap::new()),
            search: Arc::default(),
            lost: scope.create_rw_signal(None),
            dismissed: scope.create_rw_signal(None),
        })
    }

    pub fn mark(&self, number: i64) -> Option<Mark> {
        self.all.with(|all| all.iter().find(|mark| mark.number == number).cloned())
    }

    /// Those that are where they were made, or were attached here, in the order of the
    /// paper.
    pub fn here(&self) -> Vec<(Mark, usize)> {
        let Some(hash) = self.hash.get() else { return Vec::new() };
        let place = |mark: &Mark| mark.anchor(hash).map(|anchor| (anchor.page(), anchor.top()));
        let mut here: Vec<_> =
            self.all.with(|all| all.iter().filter_map(|mark| Some((place(mark)?, mark.clone()))).collect());
        here.sort_by(|a: &((usize, f64), Mark), b| a.0.0.cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
        here.into_iter().map(|((page, _), mark)| (mark, page)).collect()
    }

    /// The page a mark is on in what is shown.
    pub fn page_of(&self, mark: &Mark) -> Option<usize> {
        mark.anchor(self.hash.get()?).map(Anchor::page)
    }

    /// Those from another version of the file.
    pub fn earlier(&self) -> Vec<Mark> {
        let Some(hash) = self.hash.get() else { return Vec::new() };
        self.all.with(|all| all.iter().filter(|mark| mark.anchor(hash).is_none()).cloned().collect())
    }

    /// Whether the file is not the one it was confirmed to be.
    pub fn has_changed(&self) -> bool {
        self.paper.get().zip(self.hash.get()).is_some_and(|(paper, hash)| paper.hash != hash)
    }

    pub fn dismiss(&self) {
        self.dismissed.set(self.hash.get_untracked());
    }

    pub fn is_dismissed(&self) -> bool {
        self.dismissed.get() == self.hash.get()
    }

    fn replace(&self, mark: Mark) {
        let mut all = (*self.all.get_untracked()).clone();
        match all.iter_mut().find(|one| one.number == mark.number) {
            Some(one) => *one = mark,
            None => all.push(mark),
        }
        self.all.set(Rc::new(all));
    }

    fn without(&self, number: i64) {
        let all = self.all.get_untracked().iter().filter(|mark| mark.number != number).cloned().collect();
        self.all.set(Rc::new(all));
    }

    /// Do something with what is kept, or say why that cannot be done.
    fn with_library<T>(&self, act: impl FnOnce(&Library, &library::Scope) -> library::Result<T>) -> Option<T> {
        let keep = self.keep.borrow().clone();
        match keep.library().and_then(|library| act(&library, &keep.scope)) {
            Ok(value) => {
                self.trouble.set(None);
                Some(value)
            }
            Err(error) => {
                self.trouble.set(Some(error.to_string()));
                None
            }
        }
    }

    /// Read what is kept about this PDF. A note in which something was typed stays as it
    /// is.
    pub fn read(self: &Rc<Self>) {
        let Some(hash) = self.hash.get_untracked() else { return };
        let read = self.with_library(|library, scope| {
            let paper = library.paper(scope, &self.path)?;
            let marks = paper.as_ref().map(|paper| library.marks(paper.number)).transpose()?.unwrap_or_default();
            // Whether it was moved here is only asked where nothing is known.
            let lost = if paper.is_none() { library.missing(scope, hash)?.into_iter().next() } else { None };
            Ok((paper, marks, lost))
        });
        let Some((paper, marks, lost)) = read else { return };
        Effect::batch(|| {
            self.paper.set(paper);
            self.all.set(Rc::new(marks));
            self.lost.set(lost);
        });
        self.read_card();
        self.look_for_earlier();
    }

    /// Show an open note as it is now, if nothing was typed that is not saved.
    fn read_card(self: &Rc<Self>) {
        let Some((card, base)) = self.card.get_untracked().zip(self.base.borrow().clone()) else { return };
        if String::from(&card.text.text()) != base.note {
            return;
        }
        match Effect::untrack(|| self.mark(card.number)) {
            Some(mark) if mark.note == base.note => _ = self.base.replace(Some(mark)),
            Some(mark) => self.show_card(&mark, card.around, card.is_asked, &mark.note),
            None => self.drop_card(),
        }
    }

    /// Look where the marks from before may be now.
    fn look_for_earlier(self: &Rc<Self>) {
        let turn = self.search.fetch_add(1, Ordering::Relaxed) + 1;
        Effect::batch(|| {
            self.places.set(Rc::default());
            self.offered.set(None);
            self.looked.set(HashMap::new());
        });
        let Some(shown) = self.reader.upgrade().and_then(|reader| reader.shown.get_untracked()) else { return };
        let earlier = Effect::untrack(|| self.earlier());
        let sought: Vec<_> = earlier.iter().filter_map(|mark| Some(Sought::new(mark.number, mark.latest()?))).collect();
        if sought.is_empty() {
            return;
        }
        let (this, document, now) = (Rc::downgrade(self), shown.document.clone(), self.search.clone());
        let found = self.scope.create_sender(move |found: Vec<(i64, Places)>| {
            if let Some(this) = this.upgrade().filter(|this| this.search.load(Ordering::Relaxed) == turn) {
                this.places.set(Rc::new(found.into_iter().collect()));
            }
        });
        std::thread::spawn(move || {
            let is_unwanted = || now.load(Ordering::Relaxed) != turn;
            if let Some(places) = anchor::find(&document, &sought, &is_unwanted) {
                found(places);
            }
        });
    }

    fn add(self: &Rc<Self>, document: &Document, kind: MarkKind, anchor: &Anchor) -> Option<i64> {
        let hash = hash_of(document)?;
        let (paper, mark) =
            self.with_library(|library, scope| library.add(scope, (&self.path, hash), kind, anchor, ""))?;
        let number = mark.number;
        self.done.borrow_mut().push(Act::Added(number));
        Effect::batch(|| {
            self.paper.set(Some(paper));
            self.replace(mark);
        });
        Some(number)
    }

    pub fn remove(self: &Rc<Self>, number: i64) {
        // What is typed is part of what can be brought back.
        if self.card.with_untracked(|card| card.as_ref().is_some_and(|card| card.number == number))
            && !self.close_card()
        {
            return;
        }
        let Some(mark) = Effect::untrack(|| self.mark(number)) else { return };
        let kept = self.keep.borrow().library().and_then(|library| library.remove(number, mark.revision));
        match kept {
            Ok(()) | Err(LibraryError::Gone) => {
                self.without(number);
                self.done.borrow_mut().push(Act::Removed(number));
                let what = match mark.kind {
                    MarkKind::Passage => "Highlight removed",
                    MarkKind::Page if mark.note.trim().is_empty() => "Bookmark removed",
                    MarkKind::Page => "Note removed",
                };
                self.tell(what, number);
            }
            Err(LibraryError::Changed) => {
                self.read();
                self.trouble.set(Some("This was changed in another window. Look at it again first.".into()));
            }
            Err(error) => self.trouble.set(Some(error.to_string())),
        }
    }

    fn tell(self: &Rc<Self>, what: &'static str, number: i64) {
        let count = self.tellings.get() + 1;
        self.tellings.set(count);
        self.told.set(Some((what, number)));
        let this = self.clone();
        Timer::after(OFFERED, move || {
            if this.tellings.get() == count {
                this.told.set(None);
            }
        });
    }

    /// Take back what was marked or removed last. Returns whether there was something.
    pub fn undo(self: &Rc<Self>) -> bool {
        let Some(act) = self.done.borrow_mut().pop() else { return false };
        self.told.set(None);
        match act {
            Act::Removed(number) => {
                if !self.restore(number) {
                    self.done.borrow_mut().push(act);
                }
            }
            Act::Added(number) => {
                self.remove(number);
                // What was taken back is not itself taken back by the next one.
                self.done.borrow_mut().retain(|one| *one != Act::Removed(number));
            }
        }
        true
    }

    fn restore(self: &Rc<Self>, number: i64) -> bool {
        let Some(mark) = self.with_library(|library, _| library.bring_back(number)) else { return false };
        self.replace(mark);
        self.look_for_earlier();
        true
    }

    /// Bring back the mark that the message is about, whatever was done since.
    pub fn bring_back(self: &Rc<Self>) {
        let Some((_, number)) = self.told.get_untracked() else { return };
        self.told.set(None);
        if self.restore(number) {
            let mut done = self.done.borrow_mut();
            let count = done.len();
            done.retain(|act| *act != Act::Removed(number));
            // It had been taken back right after it was made, so it can be again.
            if done.len() == count {
                done.push(Act::Added(number));
            }
        }
    }

    // The note

    /// Save what is typed. Returns whether nothing would be lost now. Where another window
    /// wrote something else, only the researcher can say what stays.
    pub fn save(self: &Rc<Self>) -> bool {
        let Some((card, base)) = self.card.get_untracked().zip(self.base.borrow().clone()) else { return true };
        let text = String::from(&card.text.text());
        if text == base.note {
            // What another window wrote is shown, now that nothing is against it.
            let was_changed = self.saving.get_untracked() == Saving::Changed;
            self.saving.set(Saving::Done);
            if was_changed {
                self.read_card();
            }
            return true;
        }
        if self.saving.get_untracked() == Saving::Changed {
            return false;
        }
        let library = match self.keep.borrow().library() {
            Ok(library) => library,
            Err(error) => return self.fail(Saving::Failed(error.to_string())),
        };
        let mut at = base.revision;
        for _ in 0..3 {
            let now = match library.write_note(card.number, at, &text) {
                Ok(mark) => {
                    self.base.replace(Some(mark.clone()));
                    let was_known = Effect::untrack(|| self.mark(card.number)).is_some();
                    self.replace(mark);
                    self.saving.set(Saving::Done);
                    if !was_known {
                        self.look_for_earlier();
                    }
                    return true;
                }
                Err(LibraryError::Changed) => library.mark(card.number),
                // Removed in another window. What is typed here is worth more.
                Err(LibraryError::Gone) => library.bring_back(card.number),
                Err(error) => Err(error),
            };
            match now {
                // Something changed that is no matter for the text.
                Ok(now) if now.note == base.note || now.note == text => at = now.revision,
                Ok(now) => {
                    self.replace(now);
                    return self.fail(Saving::Changed);
                }
                Err(error) => return self.fail(Saving::Failed(error.to_string())),
            }
        }
        self.fail(Saving::Failed("It could not be saved.".into()))
    }

    fn fail(&self, why: Saving) -> bool {
        self.saving.set(why);
        false
    }

    /// Both what another window wrote and what is typed here.
    pub fn keep_both(self: &Rc<Self>) {
        let Some(card) = self.card.get_untracked() else { return };
        let typed = String::from(&card.text.text());
        let now = self.keep.borrow().library().and_then(|library| library.mark(card.number));
        match now {
            Ok(mark) => {
                let both = format!("{}\n\n{typed}", mark.note.trim_end());
                self.show_card(&mark, card.around, true, &both);
            }
            Err(LibraryError::Gone) => self.saving.set(Saving::Soon),
            Err(error) => {
                self.fail(Saving::Failed(error.to_string()));
                return;
            }
        }
        self.save();
    }

    fn save_soon(self: &Rc<Self>) {
        let count = self.typed.get() + 1;
        self.typed.set(count);
        if !self.saving.with_untracked(Saving::is_trouble) {
            self.saving.set(Saving::Soon);
        }
        let this = self.clone();
        Timer::after(PAUSE, move || {
            // What another window wrote is not written over by typing on.
            if this.typed.get() == count && this.saving.get_untracked() != Saving::Changed {
                this.save();
            }
        });
    }

    /// Open the note of a mark, with this text in it.
    fn show_card(self: &Rc<Self>, mark: &Mark, around: Rect, is_asked: bool, note: &str) {
        self.drop_card();
        self.base.replace(Some(mark.clone()));
        let number = mark.number;
        let scope = self.scope.create_child();
        let text = scope.enter(|| Rc::new(TextDocument::new(scope, note)));
        let (this, revision) = (Rc::downgrade(self), text.cache_rev());
        scope.create_effect(move |was: Option<()>| {
            revision.track();
            if was.is_some()
                && let Some(this) = this.upgrade()
            {
                Effect::untrack(|| this.save_soon());
            }
        });
        Effect::batch(|| {
            self.saving.set(Saving::Done);
            self.card.set(Some(Card { number, around, text, is_asked, scope }));
        });
    }

    fn drop_card(&self) {
        self.typed.set(self.typed.get() + 1);
        if let Some(card) = self.card.get_untracked() {
            self.card.set(None);
            // Its views go first.
            Timer::next_frame(move || card.scope.dispose());
        }
    }

    /// Put the note away once it is saved. One that cannot be stays open.
    pub fn close_card(self: &Rc<Self>) -> bool {
        if !self.save() {
            return false;
        }
        self.drop_card();
        self.leave_out_blank();
        true
    }

    /// A note on a page in which nothing was written is none, and no bookmark either.
    fn leave_out_blank(&self) {
        let Some(number) = self.blank.take() else { return };
        let Some(mark) = Effect::untrack(|| self.mark(number)).filter(|mark| mark.note.trim().is_empty()) else {
            return;
        };
        if self.keep.borrow().library().and_then(|library| library.remove(number, mark.revision)).is_ok() {
            self.without(number);
            self.done.borrow_mut().retain(|act| *act != Act::Added(number));
        }
    }
}

impl Reader {
    /// Let what is marked in this paper be kept.
    pub fn keep_marks(self: &Rc<Self>, keep: Keep) {
        let marks = Marks::new(self, keep);
        let (reading, shown) = (Rc::downgrade(&marks), self.shown);
        if self.marks.set(marks).is_err() {
            return;
        }
        self.scope.create_effect(move |_| {
            shown.track();
            if let Some(marks) = reading.upgrade() {
                Effect::untrack(|| marks.read());
            }
        });
    }

    pub fn marks(&self) -> Option<&Rc<Marks>> {
        self.marks.get()
    }

    /// The marks belong to another project now, or to one that was moved.
    pub fn keep_marks_in(&self, scope: library::Scope) {
        if let Some(marks) = self.marks() {
            marks.keep.borrow_mut().scope = scope;
            marks.read();
        }
    }

    /// Save the note that is open. Returns whether nothing would be lost now.
    pub fn settle_notes(&self) -> bool {
        self.marks().is_none_or(Marks::save)
    }

    /// Mark the selected text, and have a note written about it if that is wanted.
    pub fn highlight(self: &Rc<Self>, has_note: bool) {
        let Some(marks) = self.marks() else { return };
        let Some((document, span)) = self.selected() else { return self.say("Select some text first") };
        let Some(anchor) = anchor::of_passage(&document, &span) else { return };
        if let Some(number) = marks.add(&document, MarkKind::Passage, &anchor) {
            self.clear_selection();
            if has_note {
                self.open_note(number, true);
            }
        }
    }

    /// Write about what is selected, or about the page that is read.
    pub fn write_note(self: &Rc<Self>) {
        if let Some(card) = self.marks().and_then(|marks| marks.card.get_untracked()) {
            // It is open already, and may only want the keyboard.
            return self.open_note(card.number, true);
        }
        if self.selected().is_some() { self.highlight(true) } else { self.note_page(self.page.get_untracked(), None) }
    }

    pub fn note_page_in_view(self: &Rc<Self>) {
        self.note_page(self.page.get_untracked(), None);
    }

    /// Write a note about a page, at this height or at what is in view of it.
    pub fn note_page(self: &Rc<Self>, page: usize, y: Option<f64>) {
        let (Some(marks), Some(shown)) = (self.marks(), self.shown.get_untracked()) else { return };
        let y = y.unwrap_or_else(|| self.top_on(page));
        let anchor = anchor::of_page(&shown.document, page, y);
        if let Some(number) = marks.add(&shown.document, MarkKind::Page, &anchor) {
            self.open_note(number, true);
            marks.blank.set(Some(number));
        }
    }

    /// How far down a page the view begins, in points.
    fn top_on(&self, page: usize) -> f64 {
        let placement = self.placement.get_untracked();
        let top = placement.to_page(self.offset()).filter(|(on, ..)| *on == page).map_or(0.0, |(.., y)| y);
        top.clamp(0.0, placement.pages.get(page).map_or(0.0, |rect| rect.height() / placement.scale))
    }

    /// Bookmark the page that is read, or take its bookmark away. A note on the page is
    /// something else.
    pub fn bookmark(self: &Rc<Self>) {
        let (Some(marks), Some(shown)) = (self.marks(), self.shown.get_untracked()) else { return };
        let page = self.page.get_untracked();
        let there = marks.drawn.get_untracked();
        let is_bookmark = |mark: &&Drawn| mark.kind == MarkKind::Page && !mark.has_note;
        let there = there.get(&page).into_iter().flatten().find(is_bookmark);
        match there {
            Some(mark) => marks.remove(mark.number),
            None => {
                let anchor = anchor::of_page(&shown.document, page, self.top_on(page));
                marks.add(&shown.document, MarkKind::Page, &anchor);
            }
        }
    }

    /// Open the note of a mark that is in view.
    pub fn open_note(self: &Rc<Self>, number: i64, is_asked: bool) {
        let Some(marks) = self.marks() else { return };
        let Some(mark) = Effect::untrack(|| marks.mark(number)) else { return };
        let is_open = marks.card.with_untracked(|card| card.as_ref().is_some_and(|card| card.number == number));
        let around = self.around(number).unwrap_or_default();
        if is_open {
            if is_asked {
                marks.card.update(|card| {
                    if let Some(card) = card {
                        card.is_asked = true;
                    }
                });
            }
            return;
        }
        if marks.close_card() {
            marks.show_card(&mark, around, is_asked, &mark.note);
        }
    }

    /// Put the open note away and give the keyboard to the pages.
    pub fn close_note(self: &Rc<Self>) {
        if self.marks().is_some_and(Marks::close_card) {
            self.focus();
        }
    }

    /// What a mark covers in the pane, as far as it is in view.
    fn around(&self, number: i64) -> Option<Rect> {
        let (placement, offset) = (self.placement.get_untracked(), self.offset().to_vec2());
        let pane = self.pane.get_untracked().to_rect();
        let drawn = self.marks()?.drawn.get_untracked();
        let mut around: Option<Rect> = None;
        for page in placement.in_view(self.view_rect()) {
            for mark in drawn.get(&page).into_iter().flatten().filter(|mark| mark.number == number) {
                let areas = mark.rects.iter().map(|r| placement.rect_on_sheet(page, r.x0, r.y0, r.x1, r.y1) - offset);
                for area in areas {
                    // A page is marked at a height only, and its sign is at the right.
                    let right = placement.pages[page].x1 - offset.x;
                    let area = if mark.kind == MarkKind::Page {
                        Rect::new(right - 40.0, area.y0, right, area.y0 + 20.0)
                    } else {
                        area
                    };
                    if area.y1 >= pane.y0 && area.y0 <= pane.y1 {
                        around = Some(around.map_or(area, |around| around.union(area)));
                    }
                }
            }
        }
        around.map(|around| around.intersect(pane))
    }

    /// The mark at a point of the pane. Of several it is the smallest.
    pub(super) fn mark_at(&self, at: Point) -> Option<i64> {
        let marks = self.marks()?;
        let (placement, offset) = (self.placement.get_untracked(), self.offset().to_vec2());
        let (page, x, y) = placement.to_page(at + offset)?;
        let drawn = marks.drawn.get_untracked();
        let here = drawn.get(&page)?;
        let sheet = placement.pages[page] - offset;
        let by_sign =
            here.iter().find(|mark| super::margin::signs(mark, sheet, placement.scale).any(|sign| sign.contains(at)));
        let size = |mark: &Drawn| mark.rects.iter().map(|r| r.width() * r.height()).sum::<f64>();
        let by_text = || {
            let on = here.iter().filter(|mark| mark.rects.iter().any(|rect| rect.contains(x, y)));
            on.min_by(|a, b| size(a).total_cmp(&size(b)))
        };
        by_sign.or_else(by_text).map(|mark| mark.number)
    }

    /// Whether a point is on the sign of a mark, which is not part of the paper.
    pub(super) fn is_on_sign(&self, at: Point) -> bool {
        let Some(marks) = self.marks() else { return false };
        let (placement, offset) = (self.placement.get_untracked(), self.offset().to_vec2());
        let drawn = marks.drawn.get_untracked();
        placement.in_view(self.view_rect()).any(|page| {
            let sheet = placement.pages[page] - offset;
            let mut here = drawn.get(&page).into_iter().flatten();
            here.any(|mark| super::margin::signs(mark, sheet, placement.scale).any(|sign| sign.contains(at)))
        })
    }

    /// Go to a mark, with a way back if that is elsewhere, and show its note.
    pub fn go_to_mark(self: &Rc<Self>, number: i64) {
        let Some(marks) = self.marks() else { return };
        let found = Effect::untrack(|| marks.mark(number).zip(marks.hash.get()));
        let Some((mark, hash)) = found else { return };
        let Some(anchor) = mark.anchor(hash) else { return };
        let (page, top) = (anchor.page(), anchor.top());
        if page >= self.placement.with_untracked(|placement| placement.pages.len()) {
            return;
        }
        let (left, right) = anchor.parts[0].rects.first().map_or((0.0, 0.0), |rect| (rect[0], rect[2]));
        let rect =
            self.placement.with_untracked(|placement| placement.rect_on_sheet(page, left, top, right, top + 12.0));
        if let Some((to, page)) = self.way_to_rect(rect, page) {
            self.leave();
            self.stop();
            self.arrive(to, page);
        }
        if mark.kind == MarkKind::Passage {
            self.point_out(span_of(anchor).into_iter().collect());
        }
        if !mark.note.trim().is_empty() {
            self.open_note(number, false);
        }
    }

    // Marks from an earlier version

    /// Show the next place where a mark from before may be.
    pub fn look_at_place(self: &Rc<Self>, number: i64) {
        let Some(marks) = self.marks() else { return };
        let places = marks.places.get_untracked();
        let Some(places) = places.get(&number).filter(|places| !places.best.is_empty()) else { return };
        let looked = marks.looked.with_untracked(|looked| looked.get(&number).copied());
        let next = looked.map_or(0, |at| (at + 1) % places.best.len());
        let is_first = marks.looked.with_untracked(HashMap::is_empty);
        marks.looked.update(|looked| _ = looked.insert(number, next));
        let span = places.best[next].span;
        if let Some(shown) = self.shown.get_untracked() {
            // Its page may not have been read yet.
            (span.start.page..=span.end.page).for_each(|page| _ = shown.document.load(page));
        }
        // To look through the places is one way, not one for each.
        if let Some((to, page)) = self.way_to(span) {
            if is_first {
                self.leave();
            }
            self.stop();
            self.arrive(to, page);
        }
        marks.offered.set(Some(span));
    }

    /// The researcher says that a mark from before belongs where they look.
    pub fn attach_to_place(self: &Rc<Self>, number: i64) {
        let Some(marks) = self.marks() else { return };
        let at = marks.looked.with_untracked(|looked| looked.get(&number).copied()).unwrap_or(0);
        let span = marks.places.with_untracked(|places| Some(places.get(&number)?.best.get(at)?.span));
        if let Some(span) = span {
            self.attach(number, span);
        }
    }

    pub fn attach_to_selection(self: &Rc<Self>, number: i64) {
        match self.selected() {
            Some((_, span)) => {
                self.attach(number, span);
                self.clear_selection();
            }
            None => self.say("Select the passage first, then open this list again"),
        }
    }

    pub fn attach_to_page(self: &Rc<Self>, number: i64) {
        let Some(shown) = self.shown.get_untracked() else { return };
        let page = self.page.get_untracked();
        self.attach_anchor(number, &shown.document, &anchor::of_page(&shown.document, page, self.top_on(page)));
    }

    fn attach(self: &Rc<Self>, number: i64, span: PageSpan) {
        let (Some(marks), Some(shown)) = (self.marks(), self.shown.get_untracked()) else { return };
        let Some(mark) = Effect::untrack(|| marks.mark(number)) else { return };
        let document = &shown.document;
        document.load(span.start.page);
        let anchor = match mark.kind {
            MarkKind::Passage => anchor::of_passage(document, &span),
            MarkKind::Page => {
                let top = document.span_rects(&span, span.start.page).first().map_or(0.0, |rect| rect.y0);
                Some(anchor::of_page(document, span.start.page, top))
            }
        };
        if let Some(anchor) = anchor {
            self.attach_anchor(number, document, &anchor);
        }
    }

    fn attach_anchor(self: &Rc<Self>, number: i64, document: &Document, anchor: &Anchor) {
        let (Some(marks), Some(hash)) = (self.marks(), hash_of(document)) else { return };
        // To save the note makes another revision of the mark.
        if !marks.save() {
            return;
        }
        let Some(mark) = Effect::untrack(|| marks.mark(number)) else { return };
        let attached = marks.with_library(|library, _| {
            let mark = library.attach(number, mark.revision, hash, anchor)?;
            // Who attaches a mark here says that this is the paper.
            if let Some(paper) = marks.paper.get_untracked() {
                library.confirm(paper.number, hash)?;
            }
            Ok(mark)
        });
        if let Some(mark) = attached {
            Effect::batch(|| {
                marks.replace(mark);
                marks.paper.update(|paper| {
                    if let Some(paper) = paper {
                        paper.hash = hash;
                    }
                });
            });
        }
    }

    /// The researcher says that the changed file is still the paper that is meant.
    pub fn confirm_paper(&self) {
        let Some(marks) = self.marks() else { return };
        let Some((paper, hash)) = marks.paper.get_untracked().zip(marks.hash.get_untracked()) else { return };
        if marks.with_library(|library, _| library.confirm(paper.number, hash)).is_some() {
            marks.paper.set(Some(Paper { hash, ..paper }));
        }
    }

    /// Take over what is noted about the same bytes that were elsewhere.
    pub fn take_over_marks(&self) {
        let Some(marks) = self.marks() else { return };
        let Some((lost, hash)) = marks.lost.get_untracked().zip(marks.hash.get_untracked()) else { return };
        if marks.with_library(|library, scope| library.reconnect(scope, lost.number, &marks.path, hash)).is_some() {
            marks.read();
        }
    }

    pub fn open_marks(self: &Rc<Self>) {
        if self.marks().is_some() {
            self.toggle_panel(Panel::Marks);
        }
    }
}
