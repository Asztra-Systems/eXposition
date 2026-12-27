//! A Lean file in Floem's editor, with what Lean adds to it: marks under what
//! is wrong, an explanation under the pointer, names that fit what is typed,
//! and symbols for their abbreviations.
//!
//! The marks are painted behind the text and are no part of it. Everything
//! that changes the text is an ordinary edit, which can be undone.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::time::Duration;

use exposition_workspace::changes::Splice;
use exposition_workspace::lean::abbreviations::{self, Step};
use exposition_workspace::lean::names;
use exposition_workspace::lean::session::{Asked, Asker, Completion, Message, Query, Reply, Severity};
use floem::context::PaintCx;
use floem::kurbo::{BezPath, Point, Rect, Size, Stroke};
use floem::prelude::*;
use floem::views::editor::Editor;
use floem::views::editor::command::{Command, CommandExecuted};
use floem::views::editor::core::command::EditCommand;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::mode::Mode;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::WrapMethod;
use floem::views::scroll::{ScrollClass, ScrollCustomStyle, ScrollHandleClass};

use crate::glow::Glow;
use crate::hover;
use crate::lean::{Lean, LeanFile};
use crate::lean_style::LeanStyle;
use crate::source::{self, Place, bring_into_view, is_there};
use crate::theme::{self, StyleExt};
use crate::undo;
use crate::widgets::keep_caret;

/// How long the pointer rests before it asks.
const HOVER: Duration = Duration::from_millis(350);
/// How long the pointer may take from a word to what is said about it.
const CROSSING: Duration = Duration::from_millis(180);
/// How long typing pauses before Lean is asked for names.
const TYPING: Duration = Duration::from_millis(70);
/// Shorter beginnings fit tens of thousands of names.
const ENOUGH: usize = 3;
const ROWS: usize = 9;
const MENU_ROW: f64 = 24.0;

/// Names that fit what is typed.
#[derive(Clone, PartialEq)]
struct Menu {
    /// The name being typed.
    word: Range<usize>,
    /// What Lean gave, for what was typed then.
    all: Vec<Completion>,
    /// What still fits.
    items: Vec<Completion>,
    selected: usize,
}

/// What is said about a part of the text.
#[derive(Clone, PartialEq)]
struct Card {
    about: Range<usize>,
    messages: Vec<Message>,
    /// Markdown.
    text: String,
}

/// The numbers of the questions that still count.
#[derive(Default)]
struct Waiting {
    names: Option<i64>,
    hover: Option<(i64, Range<usize>)>,
    definition: Option<i64>,
}

pub struct LeanView {
    file: Weak<LeanFile>,
    lean: Weak<Lean>,
    editor: RefCell<Option<Editor>>,
    pub caret: RwSignal<usize>,
    /// The corner of the pane in the window.
    origin: RwSignal<Point>,
    /// The edit made last, until it was looked at.
    edit: RefCell<Option<Vec<Splice>>>,
    /// The document's own count of its states when it was last looked at.
    seen: Cell<u64>,
    /// An abbreviation that is being typed, from its backslash on.
    abbreviation: RwSignal<Option<Range<usize>>>,
    menu: RwSignal<Option<Menu>>,
    card: RwSignal<Option<Card>>,
    /// The word under the pointer.
    over: RefCell<Option<Range<usize>>>,
    on_card: Cell<bool>,
    waiting: RefCell<Waiting>,
    /// Tell timers whether what they were set for still matters.
    typing: Cell<u64>,
    pointing: Cell<u64>,
    place: Rc<Place>,
    pointed_out: Glow<usize>,
}

fn insert(caret: usize) -> Cursor {
    Cursor::new(CursorMode::Insert(Selection::caret(caret, CursorAffinity::Backward)), None, None)
}

impl LeanView {
    pub fn new(scope: Scope, file: Weak<LeanFile>, lean: Weak<Lean>) -> Rc<Self> {
        Rc::new(Self {
            file,
            lean,
            editor: RefCell::default(),
            caret: scope.create_rw_signal(0),
            origin: scope.create_rw_signal(Point::ZERO),
            edit: RefCell::default(),
            seen: Cell::new(0),
            abbreviation: scope.create_rw_signal(None),
            menu: scope.create_rw_signal(None),
            card: scope.create_rw_signal(None),
            over: RefCell::default(),
            on_card: Cell::new(false),
            waiting: RefCell::default(),
            typing: Cell::new(0),
            pointing: Cell::new(0),
            place: Rc::default(),
            pointed_out: Glow::new(scope),
        })
    }

    fn editor(&self) -> Option<Editor> {
        self.editor.borrow().clone().filter(is_there)
    }

    fn ask(&self, query: Query, offset: usize) -> Option<i64> {
        let file = self.file.upgrade().filter(|file| !file.is_foreign())?;
        file.workspace.ask(query, Asker::Editor, &file.file.path(), offset)
    }

    /// Give this view the keyboard once it is on the screen.
    pub fn focus(self: &Rc<Self>) {
        let view = Rc::downgrade(self);
        Timer::after(Duration::from_millis(40), move || {
            let id = view.upgrade().and_then(|view| view.editor()?.editor_view_id.get_untracked());
            if let Some(id) = id {
                id.request_focus();
            }
        });
    }

    /// Put the caret at a place and point its line out.
    pub fn reveal(self: &Rc<Self>, offset: usize) {
        let view = Rc::downgrade(self);
        // The editor needs its size before it can scroll.
        Timer::after(Duration::from_millis(40), move || {
            let Some(view) = view.upgrade() else { return };
            let Some(editor) = view.editor() else { return };
            view.place.leave();
            // The text may have changed since the place was noted.
            let offset = view.file.upgrade().map_or(0, |file| file.file.text().floor_char_boundary(offset));
            editor.cursor.set(insert(offset));
            bring_into_view(editor.clone(), offset..offset, 4);
            if let Some(id) = editor.editor_view_id.get_untracked() {
                id.request_focus();
            }
            view.pointed_out.show(vec![offset]);
        });
    }

    // Edits and moves

    pub fn note_edit(&self, splices: &[Splice]) {
        self.edit.replace(Some(splices.to_vec()));
    }

    /// See to what follows from an edit or a move of the caret.
    fn settle(self: &Rc<Self>) {
        let (Some(editor), Some(file)) = (self.editor(), self.file.upgrade()) else { return };
        let caret = editor.cursor.with_untracked(Cursor::offset);
        let state = editor.doc().cache_rev().get_untracked();
        let same = self.seen.replace(state) == state;
        let edit = self.edit.take();
        // The caret moves a moment before an edit is told. That is no move.
        if edit.is_none() && !same {
            return;
        }
        let stayed = self.caret.get_untracked() == caret;
        if !stayed {
            self.caret.set(caret);
        }
        match edit {
            Some(splices) => self.edited(&file.file.text(), &splices, caret),
            None if stayed => {}
            None => self.moved(&file.file.text(), caret),
        }
    }

    fn moved(self: &Rc<Self>, text: &str, caret: usize) {
        // Names still on their way are for the place left as well.
        self.close_menu();
        let left = self.abbreviation.get_untracked().filter(|typed| !(typed.start < caret && caret <= typed.end));
        if let Some(typed) = left {
            self.finish_abbreviation(text, typed, caret);
        }
    }

    fn edited(self: &Rc<Self>, text: &str, splices: &[Splice], caret: usize) {
        self.dismiss_card();
        let single = if let [splice] = splices { Some(splice) } else { None };
        let inserted = single
            .filter(|splice| splice.range.is_empty())
            .map(|splice| &text[splice.range.start..splice.range.start + splice.new_len]);
        let typed = single.and_then(|splice| match self.abbreviation.get_untracked() {
            Some(typed) if typed.start < splice.range.start && splice.range.end <= typed.end => {
                Some(typed.start..typed.end - splice.range.len() + splice.new_len)
            }
            _ if inserted == Some("\\") => Some(splice.range.start..splice.range.start + 1),
            _ => None,
        });
        self.abbreviation.set(typed.clone());
        if let Some(typed) = typed {
            self.close_menu();
            let name = &text[typed.start + 1..typed.end];
            if !name.is_empty() {
                self.abbreviate(typed.start, name, abbreviations::step(name, false), caret);
            }
            return;
        }
        let mut characters = inserted.unwrap_or_default().chars();
        let typing = matches!((characters.next(), characters.next()), (Some(c), None) if names::is_part(c));
        let deleting = single.is_some_and(|splice| splice.new_len == 0) && self.menu.with_untracked(Option::is_some);
        if typing || deleting { self.suggest(text, caret, false) } else { self.close_menu() }
    }

    // Abbreviations

    /// Whatever was typed after the backslash is all there will be.
    fn finish_abbreviation(self: &Rc<Self>, text: &str, typed: Range<usize>, caret: usize) {
        self.abbreviation.set(None);
        let name = &text[typed.start + 1..typed.end];
        if !name.is_empty() {
            self.abbreviate(typed.start, name, abbreviations::step(name, true), caret);
        }
    }

    /// Put a symbol in the place of the backslash at `start` and the name after
    /// it. The step before it can be brought back with one undo.
    fn abbreviate(self: &Rc<Self>, start: usize, name: &str, step: Step, caret: usize) {
        let (typed, before, after) = match step {
            Step::Wait => return,
            Step::Stop => return self.abbreviation.set(None),
            Step::Replace { typed, before, after } => (typed, before, after),
        };
        self.abbreviation.set(None);
        let Some(editor) = self.editor() else { return };
        let end = start + 1 + typed;
        let selection = Selection::region(start, end, CursorAffinity::Backward);
        editor.doc().edit_single(selection, &format!("{before}{after}"), EditType::Completion);
        // Between brackets, or behind everything that was typed.
        let caret = if typed == name.len() && caret == end {
            start + before.len()
        } else if caret >= end {
            caret - (end - start) + before.len() + after.len()
        } else {
            return;
        };
        editor.cursor.set(insert(caret));
    }

    // Names

    /// Offer names that fit the one before the caret.
    fn suggest(self: &Rc<Self>, text: &str, caret: usize, asked_for: bool) {
        let word = names::before(text, caret);
        let name = &text[word.clone()];
        let typed = names::typed(name);
        let number = name.starts_with(|c: char| c.is_ascii_digit());
        let enough = typed.chars().count() >= ENOUGH || (name.len() > typed.len() && name.len() > 1);
        if number || !(enough || asked_for) {
            return self.close_menu();
        }
        // Until Lean answers, the names that are there already will do.
        let around = name.len() - typed.len();
        self.menu.update(|menu| {
            let start = word.start;
            let goes_on = |menu: &Menu| menu.word.start == start && menu.word.end - start >= around;
            *menu = menu.take().filter(goes_on).and_then(|menu| {
                let items = names::narrow(&menu.all, typed);
                (!items.is_empty()).then(|| Menu { word: word.clone(), items, selected: 0, all: menu.all })
            });
        });
        let turn = self.typing.get() + 1;
        self.typing.set(turn);
        let (view, typed) = (Rc::downgrade(self), typed.to_owned());
        Timer::after(if asked_for { Duration::ZERO } else { TYPING }, move || {
            if let Some(view) = view.upgrade().filter(|view| view.typing.get() == turn) {
                let id = view.ask(Query::Completions { typed }, caret);
                view.waiting.borrow_mut().names = id;
            }
        });
    }

    fn close_menu(&self) {
        self.typing.set(self.typing.get() + 1);
        self.waiting.borrow_mut().names = None;
        if self.menu.with_untracked(Option::is_some) {
            self.menu.set(None);
        }
    }

    fn offer(&self, found: Vec<Completion>) {
        let Some(file) = self.file.upgrade() else { return };
        let (text, caret) = (file.file.text(), self.caret.get_untracked());
        let word = names::before(&text, caret);
        let name = &text[word.clone()];
        // There is nothing to complete about a name that is all there.
        let whole = |item: &Completion| item.label == name || item.label == names::typed(name);
        let menu = Menu { word, all: found.clone(), items: found, selected: 0 };
        self.menu.set((!menu.items.first().is_none_or(whole)).then_some(menu));
    }

    fn accept(&self, index: usize) {
        let (Some(menu), Some(editor)) = (self.menu.get_untracked(), self.editor()) else { return };
        self.close_menu();
        let Some(item) = menu.items.get(index) else { return };
        let name = String::from(&editor.text())[menu.word.clone()].to_owned();
        let start = menu.word.start + names::replaced(&name, &item.label);
        let selection = Selection::region(start, menu.word.end, CursorAffinity::Backward);
        editor.doc().edit_single(selection, &item.label, EditType::Completion);
        editor.cursor.set(insert(start + item.label.len()));
        if let Some(id) = editor.editor_view_id.get_untracked() {
            id.request_focus();
        }
    }

    /// Use a key for the open list.
    fn menu_key(&self, key: &Key) -> bool {
        let Some((selected, count)) =
            self.menu.with_untracked(|menu| menu.as_ref().map(|menu| (menu.selected, menu.items.len())))
        else {
            return false;
        };
        let select = |selected: usize| {
            self.menu.update(|menu| {
                if let Some(menu) = menu {
                    menu.selected = selected;
                }
            });
        };
        match key {
            Key::Named(NamedKey::ArrowDown) => select((selected + 1) % count),
            Key::Named(NamedKey::ArrowUp) => select((selected + count - 1) % count),
            Key::Named(NamedKey::PageDown) => select((selected + ROWS).min(count - 1)),
            Key::Named(NamedKey::PageUp) => select(selected.saturating_sub(ROWS)),
            Key::Named(NamedKey::Enter | NamedKey::Tab) => self.accept(selected),
            Key::Named(NamedKey::Escape) => self.close_menu(),
            _ => return false,
        }
        true
    }

    // The pointer

    fn dismiss_card(&self) {
        self.pointing.set(self.pointing.get() + 1);
        self.waiting.borrow_mut().hover = None;
        self.on_card.set(false);
        if self.card.with_untracked(Option::is_some) {
            self.card.set(None);
        }
    }

    /// The offset at a point of the pane, if there is text.
    fn offset_at(&self, point: Point) -> Option<usize> {
        let editor = self.editor()?;
        let text = editor.window_origin.get_untracked() - self.origin.get_untracked().to_vec2();
        let view = editor.viewport.get_untracked();
        let point = point - text.to_vec2();
        let below = f64::from(editor.last_vline().get() as u32 + 1) * f64::from(editor.line_height(0));
        let point = Point::new(point.x + view.x0, point.y + view.y0);
        if point.x < 0.0 || point.y > below {
            return None;
        }
        let (offset, inside, _) = editor.offset_of_point(Mode::Insert, point);
        inside.then_some(offset)
    }

    fn pointer_moved(self: &Rc<Self>, point: Point, pressed: bool) {
        let Some(file) = self.file.upgrade() else { return };
        let text = file.file.text();
        let over = if pressed { None } else { self.offset_at(point) };
        let over = over.map(|offset| (offset, names::around(&text, offset))).filter(|(_, word)| !word.is_empty());
        let word = over.as_ref().map(|(_, word)| word.clone());
        if *self.over.borrow() == word {
            return;
        }
        self.over.replace(word);
        self.waiting.borrow_mut().hover = None;
        let turn = self.pointing.get() + 1;
        self.pointing.set(turn);
        let still = {
            let view = Rc::downgrade(self);
            move || view.upgrade().filter(|view| view.pointing.get() == turn)
        };
        let gone = still.clone();
        Timer::after(CROSSING, move || {
            if let Some(view) = gone().filter(|view| !view.on_card.get()) {
                view.card.set(None);
            }
        });
        if let Some((offset, word)) = over {
            Timer::after(HOVER, move || {
                if let Some(view) = still().filter(|view| view.menu.with_untracked(Option::is_none)) {
                    view.explain(&file, offset, word);
                }
            });
        }
    }

    /// Say what is known about a word: first what is wrong with it, then what
    /// Lean answers.
    fn explain(&self, file: &LeanFile, offset: usize, word: Range<usize>) {
        let messages: Vec<Message> = file.messages.with_untracked(|messages| {
            let there = |message: &&Message| {
                message.range.start <= offset && offset < message.range.end.max(message.range.start + 1)
            };
            messages.iter().filter(there).cloned().collect()
        });
        if !messages.is_empty() {
            self.card.set(Some(Card { about: word.clone(), messages, text: String::new() }));
        }
        let id = self.ask(Query::Hover, offset);
        self.waiting.borrow_mut().hover = id.map(|id| (id, word));
    }

    /// Follow the name at an offset to where it is defined.
    fn follow(&self, offset: usize) {
        self.waiting.borrow_mut().definition = self.ask(Query::Definition, offset);
    }

    // Answers

    pub fn answered(self: &Rc<Self>, asked: &Asked, reply: Reply) {
        let mut waiting = self.waiting.borrow_mut();
        match reply {
            Reply::Completions(found) if waiting.names == Some(asked.id) => {
                waiting.names = None;
                drop(waiting);
                self.offer(found);
            }
            Reply::Hover(found) if waiting.hover.as_ref().is_some_and(|(id, _)| *id == asked.id) => {
                let about = waiting.hover.take().map(|(_, word)| word).unwrap_or_default();
                drop(waiting);
                let Some(text) = found else { return };
                let known = self.card.get_untracked().filter(|card| card.about == about);
                let messages = known.map(|card| card.messages).unwrap_or_default();
                self.card.set(Some(Card { about, messages, text }));
            }
            Reply::Definition(places) if waiting.definition == Some(asked.id) => {
                waiting.definition = None;
                drop(waiting);
                match (places.first(), self.lean.upgrade()) {
                    (Some(place), Some(lean)) => lean.go(place),
                    _ => {
                        let caret = self.caret.get_untracked();
                        let text = "Lean knows no definition for this.".to_owned();
                        self.card.set(Some(Card { about: caret..caret, messages: Vec::new(), text }));
                    }
                }
            }
            _ => {}
        }
    }

    // Keys

    fn key(self: &Rc<Self>, pressed: &KeypressKey) -> bool {
        let (control, alt) = (pressed.modifiers.ctrl(), pressed.modifiers.alt());
        if !control && !alt && self.menu_key(&pressed.key) {
            return true;
        }
        match &pressed.key {
            Key::Named(NamedKey::Escape) if self.card.with_untracked(Option::is_some) => self.dismiss_card(),
            Key::Named(NamedKey::Tab | NamedKey::Escape) if self.abbreviation.with_untracked(Option::is_some) => {
                let (Some(file), Some(typed)) = (self.file.upgrade(), self.abbreviation.get_untracked()) else {
                    return false;
                };
                if pressed.key == Key::Named(NamedKey::Tab) {
                    self.finish_abbreviation(&file.file.text(), typed, self.caret.get_untracked());
                } else {
                    self.abbreviation.set(None);
                }
            }
            Key::Named(NamedKey::F12) => self.follow(self.caret.get_untracked()),
            Key::Named(NamedKey::ArrowLeft) if alt && !control => {
                if let Some(lean) = self.lean.upgrade() {
                    lean.go_back();
                }
            }
            Key::Character(c) if control && c == " " => {
                if let Some(file) = self.file.upgrade() {
                    self.suggest(&file.file.text(), self.caret.get_untracked(), true);
                }
            }
            _ => return false,
        }
        true
    }

    // Painting

    /// What lies behind the text: the line pointed out, the lines at work, and
    /// marks under messages and under an abbreviation.
    fn paint(&self, cx: &mut PaintCx, size: Size) {
        let (Some(editor), Some(file)) = (self.editor(), self.file.upgrade()) else { return };
        let view = editor.viewport.get();
        let left = editor.window_origin.get().x - self.origin.get().x - view.x0;
        file.file.revision.track();
        let (marks, strength) = (self.pointed_out.marks(), self.pointed_out.strength());
        let marked: Vec<usize> = marks.into_iter().map(|offset| editor.line_of_offset(offset)).collect();
        let checking = file.checking.get();
        let messages = file.messages.get();
        let abbreviation = self.abbreviation.get();
        let row = f64::from(editor.line_height(0));
        editor.screen_lines.with(|lines| {
            for info in lines.iter_line_info() {
                let (line, interval) = (info.vline_info.rvline.line, info.vline_info.interval);
                let y = info.vline_y - view.y0;
                if marked.contains(&line) {
                    let band = Rect::new(0.0, y, size.width, y + row);
                    cx.fill(&band, theme::accent_strong().with_alpha(strength), 0.0);
                }
                // Up to the last character of the row, not the line's ending.
                let last = interval.end.min(editor.offset_of_line_col(line, editor.line_end_col(line, true)));
                let span = |range: &Range<usize>| {
                    let (start, end) = (range.start.max(interval.start), range.end.min(last));
                    let touches = start <= last && range.end >= interval.start && start <= end;
                    let whole = range.start >= interval.start || end > start;
                    (touches && whole).then(|| {
                        let from = editor.line_point_of_offset(start, CursorAffinity::Forward).x;
                        let to = editor.line_point_of_offset(end, CursorAffinity::Backward).x;
                        (left + from, left + to.max(from + 7.0))
                    })
                };
                let mut worst = None;
                for message in messages.iter().rev() {
                    let color = match message.severity {
                        Severity::Error => theme::danger().text,
                        Severity::Warning => theme::warning().text,
                        Severity::Note => continue,
                    };
                    let Some((from, to)) = span(&message.range) else { continue };
                    worst = worst.min(Some(message.severity)).or(Some(message.severity));
                    cx.stroke(&wave(from, to, y + row - 2.5), color, &Stroke::new(1.0));
                }
                if let Some((from, to)) = abbreviation.as_ref().and_then(span) {
                    cx.fill(&Rect::new(from, y + row - 2.0, to, y + row - 1.0), theme::accent_line(), 0.0);
                }
                let busy = checking.iter().any(|lines| lines.contains(&(line as u32)));
                let color = match worst {
                    _ if busy => Some(theme::accent_line().with_alpha(0.7)),
                    Some(Severity::Error) => Some(theme::danger().text),
                    Some(_) => Some(theme::warning().text),
                    None => None,
                };
                if let Some(color) = color {
                    cx.fill(&Rect::new(0.0, y, 3.0, y + row), color, 0.0);
                }
            }
        });
    }

    /// Where in the pane a popup of this size goes for a part of the text: below
    /// it, or above when there is no room in the window.
    fn beside(&self, about: usize, width: f64, height: f64) -> Point {
        let (Some(editor), Some(lean)) = (self.editor(), self.lean.upgrade()) else { return Point::ZERO };
        let (above, below) = editor.points_of_offset(about, CursorAffinity::Forward);
        let to_window = editor.window_origin.get() - editor.viewport.get().origin();
        let (above, below) = (above + to_window, below + to_window);
        let window = lean.window.get();
        let y = if below.y + height + 8.0 > window.height { above.y - height - 2.0 } else { below.y + 2.0 };
        // Floem places a popup from the corner of the pane it belongs to.
        Point::new(above.x.min(window.width - width - 12.0).max(8.0), y.max(8.0)) - self.origin.get().to_vec2()
    }
}

/// A wavy line from one place to another.
fn wave(from: f64, to: f64, y: f64) -> BezPath {
    const HALF: f64 = 2.5;
    let mut path = BezPath::new();
    path.move_to((from, y));
    let mut x = from;
    let mut up = true;
    while x < to {
        let next = x + HALF;
        path.quad_to((x + HALF / 2.0, if up { y - 2.4 } else { y + 2.4 }), (next, y));
        (x, up) = (next, !up);
    }
    path
}

/// `shown` tells whether the file is in sight.
pub fn view(file: Rc<LeanFile>, shown: Memo<bool>) -> impl IntoView {
    let view = file.view.clone();
    let painted = view.clone();
    let origin = view.origin;
    Stack::vertical()
        .children((
            source::conflict(&file.file),
            Stack::new()
                .children((
                    Canvas::new(move |cx, size| painted.paint(cx, size)).style(|s| s.absolute().size_full()),
                    editor(&file, shown),
                    menu(&view),
                    card(&view),
                ))
                .on_event_cont(listener::VisualChanged, move |_, change| origin.set(change.visual_window_origin()))
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_height(0.0).width_full()),
        ))
        .style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

fn editor(file: &Rc<LeanFile>, shown: Memo<bool>) -> impl IntoView + use<> {
    let view = file.view.clone();
    let keys = KeypressMap::default();
    let pressed = view.clone();
    let editor = TextEditor::with_key_handler("", move |editor, key: &KeypressKey| {
        if pressed.key(key) {
            return CommandExecuted::Yes;
        }
        match &key.key {
            // Ctrl+Shift+Z as well as Ctrl+Y.
            Key::Character(c) if key.modifiers.ctrl() && key.modifiers.shift() && c.eq_ignore_ascii_case("z") => {
                let editor = editor.get_untracked();
                editor.doc().run_command(&editor, &Command::Edit(EditCommand::Redo), None, key.modifiers)
            }
            _ => keys.handle_keypress(editor, key),
        }
    })
    .use_doc(file.file.document())
    .styling(LeanStyle::new(file.file.document()))
    .editor_style(|s| {
        s.gutter_dim_color(theme::subtle())
            .gutter_accent_color(theme::text())
            .gutter_left_padding(12.0)
            .gutter_right_padding(16.0)
            .cursor_color(theme::text())
            .selection_color(theme::selection())
            .current_line_color(theme::line())
            .gutter_current_color(theme::line())
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_surrounding_lines(1)
            .scroll_beyond_last_line(true)
            .smart_tab(true)
    });
    let editor = if file.is_foreign() { editor.read_only() } else { editor };
    let text = editor.editor().clone();
    view.editor.replace(Some(text.clone()));
    let document = file.file.document();
    view.place.keep(text.clone(), &document, shown);
    source::follow_settings(&text, &view.place, move || Rc::new(LeanStyle::new(document.clone())));
    undo::by_place(&text, &file.file.document());
    let (revision, settled, scrolled) = (file.file.revision, view.clone(), view.clone());
    Effect::new(move |_| {
        text.cursor.track();
        revision.track();
        Effect::untrack(|| settled.settle());
    });
    let viewport = editor.editor().viewport;
    Effect::new(move |before: Option<Point>| {
        let top = viewport.get().origin();
        if before.is_some_and(|before| before != top) {
            Effect::untrack(|| {
                scrolled.dismiss_card();
                scrolled.close_menu();
            });
        }
        top
    });
    let (moved, left, clicked) = (view.clone(), view.clone(), view);
    keep_caret(editor)
        .accessible_label("Lean source")
        .on_event_cont(listener::PointerMove, move |_, e| {
            moved.pointer_moved(e.current.logical_point(), !e.current.buttons.is_empty());
        })
        .on_event_cont(listener::PointerLeave, move |_, _| left.pointer_moved(Point::new(-1.0, -1.0), false))
        .on_event_cont(listener::PointerDown, move |_, e| {
            clicked.dismiss_card();
            if e.state.modifiers.ctrl()
                && let Some(offset) = clicked.offset_at(e.state.logical_point())
            {
                clicked.follow(offset);
            }
        })
        .style(|s| {
            s.absolute()
                .size_full()
                .color(theme::text())
                // As in the LaTeX source: lines wrap, so nothing is beside them.
                .class(ScrollClass, |s| {
                    s.scrollbar_width(6.0).custom(|s: ScrollCustomStyle| s.horizontal_bar_inset(-24.0))
                })
                .class(ScrollHandleClass, |s| s.background(theme::scrollbar()).border_radius(3.0))
        })
}

/// What kind of thing a name stands for, by the protocol's number.
fn kind(number: u8) -> &'static str {
    match number {
        2 | 3 => "def",
        4 => "constructor",
        5 => "field",
        6 => "variable",
        7 => "class",
        9 => "namespace",
        13 => "inductive",
        14 => "keyword",
        20 => "constructor",
        21 => "constant",
        22 => "structure",
        23 => "theorem",
        _ => "",
    }
}

fn menu(view: &Rc<LeanView>) -> impl IntoView + use<> {
    const WIDTH: f64 = 420.0;
    let menu = view.menu;
    // Only as much of the list as fits, around what is selected.
    let shown = Memo::new(move |_| {
        menu.with(|menu| {
            let Some(menu) = menu else { return Vec::new() };
            let first = (menu.selected + 1).saturating_sub(ROWS.div_ceil(2) + 1);
            let first = first.min(menu.items.len().saturating_sub(ROWS));
            let rows = menu.items.iter().enumerate().skip(first).take(ROWS);
            rows.map(|(index, item)| (index, item.clone(), index == menu.selected)).collect::<Vec<_>>()
        })
    });
    let chosen = view.clone();
    let rows = Stack::vertical()
        .children(move || {
            let row = |(index, item, selected): (usize, Completion, bool)| {
                let view = chosen.clone();
                Stack::horizontal()
                    .children((
                        Label::new(item.label.clone()).style(move |s| {
                            let color = if item.deprecated { theme::disabled() } else { theme::text() };
                            s.font_family(theme::MONO.to_owned())
                                .font_size(12.5)
                                .color(color)
                                .flex_grow(1.0)
                                .flex_basis(0.0)
                                .min_width(0.0)
                                .text_ellipsis()
                        }),
                        Label::new(kind(item.kind))
                            .style(|s| s.color(theme::subtle()).font_size(11.5).flex_shrink(0.0)),
                    ))
                    .on_event_stop(listener::PointerDown, move |_, _| view.accept(index))
                    .style(move |s| {
                        s.width_full()
                            .height(MENU_ROW)
                            .gap(10.0)
                            .padding_horiz(8.0)
                            .items_center()
                            .border_radius(5.0)
                            .apply_if(selected, |s| s.background(theme::accent_strong()))
                            .apply_if(!selected, |s| s.hover(|s| s.background(theme::hover())))
                    })
            };
            shown.get().into_iter().map(row).collect::<Vec<_>>()
        })
        .style(|s| s.width_full());
    let place = view.clone();
    Overlay::new().children(rows.style(move |s| {
        let s = s.absolute().width(WIDTH).padding(4.0).border_radius(9.0).background(theme::raised());
        let s = s.ring(theme::border_strong().with_alpha(0.45)).floating().font_family(theme::SANS.to_owned());
        let Some(start) = menu.with(|menu| menu.as_ref().map(|menu| menu.word.start)) else { return s.hide() };
        let height = shown.with(Vec::len) as f64 * MENU_ROW + 10.0;
        let at = place.beside(start, WIDTH, height);
        s.inset_left(at.x - 12.0).inset_top(at.y)
    }))
}

fn card(view: &Rc<LeanView>) -> impl IntoView + use<> {
    let card = view.card;
    let height = RwSignal::new(120.0);
    let content = Stack::vertical()
        .children(move || {
            let Some(card) = card.get() else { return Vec::new() };
            let messages = card.messages.iter().map(hover::message);
            let ruled = !card.messages.is_empty() && !card.text.is_empty();
            messages.chain(ruled.then(hover::rule)).chain(hover::view(&card.text)).collect()
        })
        .on_event_cont(listener::LayoutChanged, move |_, e| height.set(e.new_box.height()))
        .style(|s| s.width_full().gap(8.0).padding(12.0));
    let (entered, left, place) = (view.clone(), view.clone(), view.clone());
    let framed = crate::widgets::quiet_scroll(Scroll::new(content))
        .on_event_cont(listener::PointerEnter, move |_, _| entered.on_card.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| {
            left.on_card.set(false);
            left.dismiss_card();
        })
        .style(move |s| {
            let s = s.absolute().width(hover::WIDTH).max_height(hover::HEIGHT).border_radius(9.0);
            let s = s.background(theme::raised()).ring(theme::border_strong().with_alpha(0.45)).floating();
            let Some(about) = card.with(|card| card.as_ref().map(|card| card.about.start)) else { return s.hide() };
            let at = place.beside(about, hover::WIDTH, height.get().min(hover::HEIGHT));
            s.inset_left(at.x).inset_top(at.y)
        });
    Overlay::new().children(framed)
}
