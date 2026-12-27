//! Finding a phrase in the paper.
//!
//! The paper is searched a few pages at a time, from the page being read
//! onward, so that the first match shows at once. Each piece carries the number
//! of its search, and one that belongs to an older search is dropped.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use exposition_workspace::tex::{PagePoint, PageSpan};
use floem::prelude::*;

use super::Reader;
use super::document::Document;
use super::text::Phrase;

/// How long one piece of a search takes before it reports.
const PIECE_MS: u128 = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Progress {
    #[default]
    Idle,
    Searching,
    Done,
}

pub struct Find {
    pub is_open: RwSignal<bool>,
    pub typed: RwSignal<String>,
    /// All matches so far, in the order of the paper.
    pub matches: RwSignal<Rc<Vec<PageSpan>>>,
    pub active: RwSignal<Option<PageSpan>>,
    pub progress: RwSignal<Progress>,
    /// How many pages have no text that could be searched.
    pub silent: RwSignal<usize>,
    turn: Cell<u64>,
    /// Where the search began: a place in the text, or the top of the view.
    from: Cell<PagePoint>,
    /// Whether this search has already left the place it began at.
    pub has_left: Cell<bool>,
    /// What was looked for last, as it was typed.
    pub sought: RefCell<String>,
    phrase: RefCell<Option<Phrase>>,
}

/// What a piece of a search found.
struct Piece {
    turn: u64,
    /// How many pages are done, counted from the first one searched.
    done: usize,
    matches: Vec<PageSpan>,
    silent: usize,
}

impl Find {
    pub fn new(scope: Scope) -> Self {
        Self {
            is_open: scope.create_rw_signal(false),
            typed: scope.create_rw_signal(String::new()),
            matches: scope.create_rw_signal(Rc::default()),
            active: scope.create_rw_signal(None),
            progress: scope.create_rw_signal(Progress::Idle),
            silent: scope.create_rw_signal(0),
            turn: Cell::new(0),
            from: Cell::new(PagePoint { page: 0, slot: 0 }),
            has_left: Cell::new(false),
            sought: RefCell::default(),
            phrase: RefCell::default(),
        }
    }

    /// The number of the active match, from one, and of all.
    pub fn position(&self) -> (Option<usize>, usize) {
        let active = self.active.get();
        self.matches.with(|matches| {
            let at = active.and_then(|active| matches.binary_search_by_key(&active.start, |span| span.start).ok());
            (at.map(|at| at + 1), matches.len())
        })
    }
}

/// The match to start with: the first at or after a place, going round.
fn first_from(matches: &[PageSpan], from: PagePoint) -> Option<PageSpan> {
    matches.iter().find(|span| span.start >= from).or_else(|| matches.first()).copied()
}

/// The match after or before another place, going round.
fn beside(matches: &[PageSpan], place: PagePoint, forward: bool) -> Option<PageSpan> {
    if forward {
        matches.iter().find(|span| span.start > place).or_else(|| matches.first()).copied()
    } else {
        matches.iter().rev().find(|span| span.start < place).or_else(|| matches.last()).copied()
    }
}

fn search(document: &Document, phrase: &Phrase, turn: u64, first: usize, done: usize) -> Piece {
    let pages = document.sizes.len();
    let started = Instant::now();
    let mut piece = Piece { turn, done, matches: Vec::new(), silent: 0 };
    while piece.done < pages && started.elapsed().as_millis() < PIECE_MS {
        let page = (first + piece.done) % pages;
        let text = document.load(page);
        piece.silent += usize::from(text.is_empty());
        let span = |found: std::ops::Range<usize>| PageSpan {
            start: PagePoint { page, slot: found.start },
            end: PagePoint { page, slot: found.end },
        };
        piece.matches.extend(text.find(phrase).into_iter().map(span));
        piece.done += 1;
    }
    piece
}

impl Reader {
    pub fn open_find(self: &Rc<Self>) {
        if !self.find.is_open.get_untracked() {
            self.find.from.set(self.top_of_view());
            self.find.has_left.set(false);
            self.find.typed.set(String::new());
            self.find.sought.replace(String::new());
            self.find.phrase.replace(None);
            self.find.is_open.set(true);
        }
        self.panel.set(None);
        self.find_asked.notify();
    }

    pub fn close_find(self: &Rc<Self>) {
        self.stop_search();
        self.find.is_open.set(false);
        self.find.has_left.set(false);
        self.focus();
    }

    pub(super) fn stop_search(&self) {
        self.find.turn.set(self.find.turn.get() + 1);
        Effect::batch(|| {
            self.find.matches.set(Rc::default());
            self.find.active.set(None);
            self.find.progress.set(Progress::Idle);
            self.find.silent.set(0);
        });
    }

    /// Look for what was typed, from the place where the search began.
    pub fn search(self: &Rc<Self>, typed: &str) {
        self.find.sought.replace(typed.to_owned());
        let phrase = Phrase::of(typed);
        self.find.phrase.replace(phrase);
        self.search_again(true);
    }

    /// Look for the same phrase in what is shown now. Without `goes` the
    /// reader stays where they are.
    pub(super) fn search_again(self: &Rc<Self>, goes: bool) {
        self.stop_search();
        let (Some(shown), Some(phrase)) = (self.shown.get_untracked(), self.find.phrase.borrow().clone()) else {
            return;
        };
        if !self.find.is_open.get_untracked() || shown.document.sizes.is_empty() {
            return;
        }
        self.find.progress.set(Progress::Searching);
        let first = self.find.from.get().page.min(shown.document.sizes.len() - 1);
        self.search_on(shown.document.clone(), phrase, first, 0, goes);
    }

    fn search_on(self: &Rc<Self>, document: Arc<Document>, phrase: Phrase, first: usize, done: usize, goes: bool) {
        let (this, turn) = (self.clone(), self.find.turn.get());
        let (next, wanted) = (document.clone(), phrase.clone());
        let found = self.scope.create_sender(move |piece: Piece| {
            let (find, done) = (&this.find, piece.done);
            if piece.turn != find.turn.get() {
                return;
            }
            let is_done = done >= next.sizes.len();
            Effect::batch(|| {
                if !piece.matches.is_empty() {
                    let mut matches = (*find.matches.get_untracked()).clone();
                    matches.extend(piece.matches);
                    matches.sort_unstable_by_key(|span| span.start);
                    find.matches.set(Rc::new(matches));
                }
                find.silent.update(|silent| *silent += piece.silent);
                if is_done {
                    find.progress.set(Progress::Done);
                }
            });
            this.choose_first(first, done, goes);
            if !is_done {
                this.search_on(next, wanted, first, done, goes);
            }
        });
        std::thread::spawn(move || found(search(&document, &phrase, turn, first, done)));
    }

    /// Make a match the active one as soon as it is certain to be the first
    /// after the place where the search began.
    fn choose_first(self: &Rc<Self>, first: usize, done: usize, goes: bool) {
        if self.find.active.get_untracked().is_some() {
            return;
        }
        let matches = self.find.matches.get_untracked();
        let from = self.find.from.get();
        let is_whole = self.find.progress.get_untracked() == Progress::Done;
        let ahead = matches.iter().find(|span| span.start >= from).copied();
        let wrapped = first + done > self.placement.with_untracked(|placement| placement.pages.len());
        let Some(chosen) = ahead.or_else(|| first_from(&matches, from).filter(|_| is_whole || wrapped)) else { return };
        self.find.active.set(Some(chosen));
        if goes {
            self.reveal_match(chosen);
        }
    }

    /// Go to the next match, or to the one before.
    pub fn find_next(self: &Rc<Self>, forward: bool) {
        if !self.find.is_open.get_untracked() {
            return self.open_find();
        }
        let matches = self.find.matches.get_untracked();
        let place = self.find.active.get_untracked().map_or(self.find.from.get(), |active| active.start);
        let Some(chosen) = beside(&matches, place, forward) else { return };
        self.find.from.set(chosen.start);
        self.find.active.set(Some(chosen));
        self.reveal_match(chosen);
    }
}

#[cfg(test)]
mod tests {
    use super::super::document::tests::linked;
    use super::*;

    fn span(page: usize, slot: usize) -> PageSpan {
        PageSpan { start: PagePoint { page, slot }, end: PagePoint { page, slot: slot + 5 } }
    }

    #[test]
    fn matches_go_round_both_ways() {
        let matches = [span(7, 3), span(15, 40), span(83, 9)];
        let from = PagePoint { page: 8, slot: 0 };
        assert_eq!(first_from(&matches, from), Some(matches[1]));
        assert_eq!(beside(&matches, matches[1].start, true), Some(matches[2]));
        assert_eq!(beside(&matches, matches[2].start, true), Some(matches[0]));
        assert_eq!(beside(&matches, matches[0].start, false), Some(matches[2]));
        assert_eq!(first_from(&matches, PagePoint { page: 89, slot: 0 }), Some(matches[0]));
        assert_eq!((first_from(&[], from), beside(&[], from, true)), (None, None));
    }

    #[test]
    fn a_search_starts_at_the_page_being_read_and_counts_pages_without_text() {
        let document = Document::open(linked()).unwrap();
        let phrase = Phrase::of("least period").unwrap();
        let mut piece = search(&document, &phrase, 1, 1, 0);
        while piece.done < 4 {
            let next = search(&document, &phrase, 1, 1, piece.done);
            piece.matches.extend(next.matches);
            (piece.done, piece.silent) = (next.done, piece.silent + next.silent);
        }
        let pages: Vec<_> = piece.matches.iter().map(|span| span.start.page).collect();
        assert_eq!((pages, piece.silent), (vec![1, 0], 2));
    }
}
