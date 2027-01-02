//! A Lean file in Floem's editor, with what Lean adds to it: marks under what
//! is wrong, an explanation under the pointer, names that fit what is typed,
//! and symbols for their abbreviations.
//!
//! The marks are painted behind the text and are no part of it. Everything
//! that changes the text is an ordinary edit, which can be undone.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::changes::Splice;
use exposition_workspace::lean::abbreviations::{self, Step};
use exposition_workspace::lean::names;
use exposition_workspace::lean::session::{Asked, Asker, Completion, Message, Query, Reply, Severity};
use floem::context::PaintCx;
use floem::kurbo::{Point, Rect, Size, Stroke};
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::ui_events::keyboard::Modifiers;
use floem::ui_events::pointer::PointerButton;
use floem::views::editor::Editor;
use floem::views::editor::command::{Command, CommandExecuted};
use floem::views::editor::core::command::EditCommand;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::WrapMethod;
use floem::views::editor::view::EditorViewClass;
use floem::views::scroll::{ScrollClass, ScrollCustomStyle, ScrollHandleClass};

use crate::glow::Glow;
use crate::hover;
use crate::lean::{Lean, LeanFile};
use crate::lean_fixes::{self, Fixes};
use crate::lean_style::{LeanStyle, Words};
use crate::popup::{self, wave};
use crate::shell;
use crate::source::{self, Left, Place, bring_into_view, is_there};
use crate::theme::{self, StyleExt};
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
/// How long a name of the list is chosen before Lean is asked about it.
const RESTING: Duration = Duration::from_millis(120);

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

/// What Lean says of the name that is chosen in the list.
#[derive(Clone, PartialEq)]
struct Described {
    item: Arc<str>,
    kind: Option<String>,
    /// Markdown.
    words: Option<String>,
}

/// Opens a menu for a file, at a place of the window.
pub type OpenMenu = Rc<dyn Fn(&Rc<LeanFile>, Point)>;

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
    /// Whoever follows the editor hears here that there is another one.
    is_shown: Trigger,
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
    described: RwSignal<Option<Described>>,
    card: RwSignal<Option<Card>>,
    pub fixes: Fixes,
    /// The keywords that Lean knows of.
    words: Words,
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
            is_shown: scope.create_trigger(),
            caret: scope.create_rw_signal(0),
            origin: scope.create_rw_signal(Point::ZERO),
            edit: RefCell::default(),
            seen: Cell::new(0),
            abbreviation: scope.create_rw_signal(None),
            menu: scope.create_rw_signal(None),
            described: scope.create_rw_signal(None),
            fixes: Fixes::new(scope),
            words: Words::default(),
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

    pub fn editor(&self) -> Option<Editor> {
        self.editor.borrow().clone().filter(is_there)
    }

    pub fn left(&self) -> Left {
        self.place.left(self.caret.get_untracked())
    }

    /// What is selected, or the caret.
    pub fn selected(&self) -> Range<usize> {
        let caret = self.caret.get_untracked();
        let region = |cursor: &Cursor| match &cursor.mode {
            CursorMode::Insert(selection) => selection.last_inserted().map(|region| region.min()..region.max()),
            _ => None,
        };
        self.editor().and_then(|editor| editor.cursor.with_untracked(region)).unwrap_or(caret..caret)
    }

    /// Follow the caret and what is selected.
    pub fn moves(&self) {
        self.is_shown.track();
        if let Some(editor) = self.editor() {
            editor.cursor.track();
        }
    }

    /// Put the caret and the view where the file was left.
    pub fn start_at(&self, left: Left) {
        self.caret.set(left.caret);
        self.place.start_at(left);
        if let Some(editor) = self.editor() {
            editor.cursor.set(insert(left.caret));
            self.place.go_back(&editor, 8);
        }
    }

    pub fn file(&self) -> Option<Rc<LeanFile>> {
        self.file.upgrade()
    }

    pub fn lean(&self) -> Option<Rc<Lean>> {
        self.lean.upgrade()
    }

    /// Say something at the caret.
    pub fn say(&self, text: &str) {
        let caret = self.caret.get_untracked();
        self.card.set(Some(Card { about: caret..caret, messages: Vec::new(), text: text.to_owned() }));
    }

    /// Close whatever lies over the text.
    pub fn dismiss(&self) {
        self.dismiss_card();
        self.close_menu();
        self.fixes.close();
    }

    pub fn put_caret(&self, offset: usize) {
        if let Some(editor) = self.editor() {
            editor.cursor.set(insert(offset));
        }
    }

    pub fn take_keyboard(&self) {
        if let Some(id) = self.editor().and_then(|editor| editor.editor_view_id.get_untracked()) {
            id.request_focus();
        }
    }

    pub fn run(&self, command: EditCommand) {
        if let Some(editor) = self.editor() {
            editor.doc().run_command(&editor, &Command::Edit(command), None, Modifiers::empty());
            self.take_keyboard();
        }
    }

    /// Show the words that Lean knows as keywords.
    pub fn colour(&self, keywords: HashMap<String, Vec<Range<usize>>>) {
        if *self.words.borrow() == keywords {
            return;
        }
        self.words.replace(keywords);
        let (Some(editor), Some(file)) = (self.editor(), self.file()) else { return };
        let style = LeanStyle::new(file.file.document(), self.words.clone());
        self.place.hold(&editor, || editor.update_styling(Rc::new(style)));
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
        self.fixes.close();
        let left = self.abbreviation.get_untracked().filter(|typed| !(typed.start < caret && caret <= typed.end));
        if let Some(typed) = left {
            self.finish_abbreviation(text, typed, caret);
        }
    }

    fn edited(self: &Rc<Self>, text: &str, splices: &[Splice], caret: usize) {
        self.dismiss_card();
        self.fixes.close();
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

    /// As if Lean had given these.
    #[cfg(test)]
    pub fn offer_names(&self, names: &[&str]) {
        let named = |name: &&str| Completion { label: (*name).into(), kind: 23, deprecated: false, item: "{}".into() };
        self.offer(names.iter().map(named).collect());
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

    /// Ask about the name that is chosen, once it is for a moment.
    fn describe_soon(self: &Rc<Self>, item: Arc<str>) {
        let view = Rc::downgrade(self);
        Timer::after(RESTING, move || {
            let Some(view) = view.upgrade().filter(|view| view.chosen().as_ref() == Some(&item)) else { return };
            let (Some(file), Some(lean)) = (view.file(), view.lean()) else { return };
            let can = file.workspace.session(|session| session.capabilities().describes_completions);
            if can != Some(true) {
                return;
            }
            let (asked, caret) = (Rc::downgrade(&view), view.caret.get_untracked());
            lean.ask_then(&file, Query::Describe { item: item.clone() }, caret, move |_, reply| {
                if let (Some(view), Some(Reply::Described { kind, words })) = (asked.upgrade(), reply)
                    && view.chosen().as_ref() == Some(&item)
                {
                    view.described.set(Some(Described { item, kind, words }));
                }
            });
        });
    }

    fn chosen(&self) -> Option<Arc<str>> {
        self.menu.with_untracked(|menu| {
            let menu = menu.as_ref()?;
            Some(menu.items.get(menu.selected)?.item.clone())
        })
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
        popup::offset_at(&self.editor()?, self.origin.get_untracked(), point)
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

    pub fn follow_caret(&self) {
        self.follow(self.caret.get_untracked());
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
        if !control && !alt && (self.fixes_key(&pressed.key) || self.menu_key(&pressed.key)) {
            shell::spend(&pressed.key);
            return true;
        }
        match &pressed.key {
            Key::Named(NamedKey::Escape) if self.card.with_untracked(Option::is_some) => self.dismiss_card(),
            Key::Named(NamedKey::Tab | NamedKey::Escape) if self.abbreviation.with_untracked(Option::is_some) => {
                let (Some(file), Some(typed)) = (self.file.upgrade(), self.abbreviation.get_untracked()) else {
                    return false;
                };
                shell::spend(&pressed.key);
                if pressed.key == Key::Named(NamedKey::Tab) {
                    self.finish_abbreviation(&file.file.text(), typed, self.caret.get_untracked());
                } else {
                    self.abbreviation.set(None);
                }
            }
            Key::Named(NamedKey::F12) if pressed.modifiers.is_empty() => self.follow(self.caret.get_untracked()),
            Key::Named(NamedKey::ArrowLeft) if alt && !control => {
                if let Some(lean) = self.lean.upgrade() {
                    lean.go_back();
                }
            }
            Key::Character(c) if pressed.modifiers == Modifiers::CONTROL && c == "." => self.ask_for_fixes(None),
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
        file.file.revision.track();
        let (marks, strength) = (self.pointed_out.marks(), self.pointed_out.strength());
        let marked: Vec<usize> = marks.into_iter().map(|offset| editor.line_of_offset(offset)).collect();
        let checking = file.checking.get();
        let messages = file.messages.get();
        let abbreviation = self.abbreviation.get();
        let replaced = self.fixes.marks();
        popup::each_row(&editor, self.origin.get(), |row| {
            for (from, to) in replaced.iter().filter_map(|range| row.span(range)) {
                cx.fill(&row.rect(from - 1.0, to + 1.0).to_rounded_rect(3.0), theme::accent_subtle(), 0.0);
            }
            if marked.contains(&row.line) {
                cx.fill(&row.rect(0.0, size.width), theme::accent_strong().with_alpha(strength), 0.0);
            }
            let mut worst = None;
            for message in messages.iter().rev() {
                let color = match message.severity {
                    Severity::Error => theme::danger().text,
                    Severity::Warning => theme::warning().text,
                    Severity::Note => continue,
                };
                let Some((from, to)) = row.span(&message.range) else { continue };
                worst = worst.min(Some(message.severity)).or(Some(message.severity));
                cx.stroke(&wave(from, to, row.y + row.height - 2.5), color, &Stroke::new(1.0));
            }
            if let Some((from, to)) = abbreviation.as_ref().and_then(|range| row.span(range)) {
                let foot = row.y + row.height;
                cx.fill(&Rect::new(from, foot - 2.0, to, foot - 1.0), theme::accent_line(), 0.0);
            }
            let busy = checking.iter().any(|lines| lines.contains(&(row.line as u32)));
            let color = match worst {
                _ if busy => Some(theme::accent_line().with_alpha(0.7)),
                Some(Severity::Error) => Some(theme::danger().text),
                Some(_) => Some(theme::warning().text),
                None => None,
            };
            if let Some(color) = color {
                cx.fill(&row.rect(0.0, 3.0), color, 0.0);
            }
        });
    }

    pub fn beside(&self, about: usize, width: f64, height: f64) -> Point {
        let (Some(editor), Some(lean)) = (self.editor(), self.lean.upgrade()) else { return Point::ZERO };
        popup::beside(&editor, about, self.origin.get(), lean.window.get(), Size::new(width, height))
    }
}

/// `shown` tells whether the file is in sight.
pub fn view(file: Rc<LeanFile>, shown: Memo<bool>, open_menu: OpenMenu) -> impl IntoView {
    let view = file.view.clone();
    let painted = view.clone();
    let origin = view.origin;
    Stack::vertical()
        .children((
            source::conflict(&file.file),
            Stack::new()
                .children((
                    Canvas::new(move |cx, size| painted.paint(cx, size)).style(|s| s.absolute().size_full()),
                    editor(&file, shown, open_menu),
                    menu(&view),
                    lean_fixes::view(&view),
                    card(&view),
                ))
                .on_event_cont(listener::VisualChanged, move |_, change| origin.set(change.visual_window_origin()))
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_height(0.0).width_full()),
        ))
        .style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

fn editor(file: &Rc<LeanFile>, shown: Memo<bool>, open_menu: OpenMenu) -> impl IntoView + use<> {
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
    .styling(LeanStyle::new(file.file.document(), view.words.clone()))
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
    text.cursor.set(insert(view.caret.get_untracked()));
    view.editor.replace(Some(text.clone()));
    view.is_shown.notify();
    let (document, words) = (file.file.document(), view.words.clone());
    view.place.keep(text.clone(), &document, shown);
    let (carried, place) = (text.clone(), view.place.clone());
    file.file.on_replace(move |change, after| place.carry(&carried, change, after));
    source::follow_settings(&text, &view.place, move || Rc::new(LeanStyle::new(document.clone(), words.clone())));
    xvc_core::undo_by_place(&text);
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
            Effect::untrack(|| scrolled.dismiss());
        }
        top
    });
    let editor = source::heed_wheel(keep_caret(editor), &view.place);
    let (moved, left, clicked) = (view.clone(), view.clone(), view);
    editor
        .accessible_label("Lean source")
        .on_event_cont(listener::PointerMove, move |_, e| {
            moved.pointer_moved(e.current.logical_point(), !e.current.buttons.is_empty());
        })
        .on_event_cont(listener::PointerLeave, move |_, _| left.pointer_moved(Point::new(-1.0, -1.0), false))
        .on_event_cont(listener::PointerDown, move |_, e| {
            clicked.dismiss_card();
            if e.button == Some(PointerButton::Secondary) {
                if let Some(file) = clicked.file() {
                    let at = clicked.origin.get_untracked() + e.state.logical_point().to_vec2();
                    let open_menu = open_menu.clone();
                    // The caret goes there first.
                    Timer::next_frame(move || open_menu(&file, at));
                }
            } else if e.state.modifiers.ctrl()
                && let Some(offset) = clicked.offset_at(e.state.logical_point())
            {
                clicked.follow(offset);
            }
        })
        .style(|s| {
            s.absolute()
                .size_full()
                .color(theme::text())
                // As in the LaTeX source: lines wrap, so nothing is beside them, and
                // no letter is under the bar.
                .class(ScrollClass, |s| {
                    s.scrollbar_width(6.0)
                        .border_right(6.0)
                        .border_color(Color::TRANSPARENT)
                        .custom(|s: ScrollCustomStyle| s.vertical_bar_inset(-6.0).horizontal_bar_inset(-24.0))
                })
                .class(EditorViewClass, |s| s.max_width_full())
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
    let (asking, described) = (view.clone(), view.described);
    let item = Memo::new(move |_| {
        menu.with(|menu| menu.as_ref().and_then(|menu| Some(menu.items.get(menu.selected)?.item.clone())))
    });
    Effect::new(move |_| {
        if let Some(item) = item.get() {
            Effect::untrack(|| asking.describe_soon(item));
        }
    });
    // Below the list, so that its rows stay where they are.
    let about = Memo::new(move |_| described.get().filter(|described| Some(&described.item) == item.get().as_ref()));
    let has_about =
        move || about.with(|about| about.as_ref().is_some_and(|it| it.kind.is_some() || it.words.is_some()));
    let about = Stack::vertical()
        .children(move || {
            let Some(described) = about.get() else { return Vec::new() };
            let kind = described.kind.map(|kind| {
                Label::new(kind)
                    .style(|s| {
                        s.width_full()
                            .text_wrap()
                            .font_family(theme::MONO.to_owned())
                            .font_size(12.5)
                            .line_height(1.5)
                            .color(theme::text())
                    })
                    .into_any()
            });
            kind.into_iter().chain(described.words.as_deref().map(hover::view).unwrap_or_default()).collect::<Vec<_>>()
        })
        .style(|s| s.width_full().gap(6.0).padding_horiz(8.0).padding_vert(7.0));
    let about = crate::widgets::quiet_scroll(Scroll::new(about)).style(move |s| {
        s.width_full()
            .max_height(168.0)
            .margin_top(4.0)
            .border_top(1.0)
            .border_color(theme::border_subtle())
            .apply_if(!has_about(), |s| s.hide())
    });
    let rows = Stack::vertical().children((rows, about)).on_event_stop(listener::PointerDown, |_, _| {});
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
            let messages = card.messages.iter().map(|message| hover::message(message.severity, &message.text));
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
