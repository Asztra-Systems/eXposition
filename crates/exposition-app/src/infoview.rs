//! InfoView: the goals of the proof at the caret, those of a place that was pinned, and
//! what Lean says about the file.
//!
//! The first follows the researcher's caret in the Lean file that was used last of those
//! that can be seen. The second stays with the place it was put on, wherever the caret
//! goes. Each asks for itself. An answer is shown only if it is the one waited for, so one
//! about an earlier place, text or session never gets here.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use exposition_workspace::changes::ChangeLog;
use exposition_workspace::lean::rich::Rich;
use exposition_workspace::lean::session::{Asked, Asker, Query, Reply, Severity};
use exposition_workspace::lean::tokens::Gap;
use floem::Clipboard;
use floem::kurbo::Point;
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::taffy::Overflow;
use floem::ui_events::keyboard::Modifiers;

use crate::inspect;
use crate::layout::{Arrangement, Placement};
use crate::lean::{Lean, LeanFile, Status};
use crate::lean_style::EXPECTED;
use crate::menu::Menu;
use crate::sheet::{self, Gesture, Sheet};
use crate::theme::{self, StyleExt, Tone};
use crate::widgets::{Emphasis, button, icon, icon_button, icon_of, press_button, quiet_scroll, text};

/// The caret rests this long before Lean is asked.
const AFTER_A_MOVE: Duration = Duration::from_millis(25);
const AFTER_AN_EDIT: Duration = Duration::from_millis(110);
/// An answer that takes no longer replaces the one before without a word.
const PATIENCE: Duration = Duration::from_millis(180);
/// More messages than this are counted and not listed.
const LISTED: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    /// No Lean file is in front.
    Nothing,
    /// The file belongs to a package and is only read.
    Foreign,
    Starting,
    Checking,
    /// The caret is not in a proof.
    NoGoal,
    /// The proof is complete here.
    Complete,
    Goals(usize),
    /// Lean could not say, for this reason.
    Refused(String),
    Unavailable(String),
    /// What was pinned is not there any more.
    Gone,
}

/// The two questions about one place. What one of them comes to has nothing to do with
/// the other.
struct Pending {
    /// Every server counts its questions from the start.
    file: PathBuf,
    goals: Part,
    term: Part,
}

impl Pending {
    fn part(&mut self, asked: &Asked) -> Option<&mut Part> {
        [&mut self.goals, &mut self.term].into_iter().find(|part| part.id == asked.id && self.file == asked.file)
    }
}

struct Part {
    id: i64,
    reply: Option<Reply>,
}

/// The goals of one place, and everything to keep them right.
pub struct Board {
    asker: Asker,
    pub shown: RwSignal<Shown>,
    /// Goals and expected type.
    pub sheet: Rc<Sheet>,
    /// The place that is shown, such as `Order.lean · Ln 9, Col 5`.
    place: RwSignal<String>,
    /// That what is shown cannot be looked into, with this Lean.
    is_plain: RwSignal<bool>,
    /// The file and the offset that the goals are of.
    of: RefCell<Option<(Weak<LeanFile>, usize)>>,
    pending: RefCell<Option<Pending>>,
    /// The file and revision looked at last.
    last: RefCell<Option<(PathBuf, u64)>>,
    /// Tells a timer whether the place is another by now.
    turn: Cell<u64>,
    /// Look once more, though nothing moved.
    again: Trigger,
}

/// A place that was pinned: some letters of a file, and how far in it is.
struct Pinned {
    file: Weak<LeanFile>,
    range: Range<usize>,
    within: usize,
    /// What the letters were, and in which revision.
    text: String,
    revision: u64,
}

pub struct InfoView {
    layout: RwSignal<Arrangement>,
    is_open: Memo<bool>,
    pub caret: Board,
    pub pin: Board,
    pinned: RefCell<Option<Pinned>>,
    pub is_pinned: RwSignal<bool>,
    /// How high it is.
    room: RwSignal<f64>,
}

impl Board {
    fn new(scope: Scope, asker: Asker) -> Self {
        Self {
            asker,
            shown: scope.create_rw_signal(Shown::Nothing),
            sheet: Sheet::new(scope),
            place: scope.create_rw_signal(String::new()),
            is_plain: scope.create_rw_signal(false),
            of: RefCell::default(),
            pending: RefCell::default(),
            last: RefCell::default(),
            turn: Cell::new(0),
            again: scope.create_trigger(),
        }
    }

    fn show(&self, shown: Shown, sheet: Rich) {
        Effect::batch(|| {
            // Parts that say the same are kept as long as Lean knows them, with whatever
            // was selected or is looked into.
            let is_current = |rich: &Rc<Rich>| {
                let file = self.of.borrow().as_ref().and_then(|(file, _)| file.upgrade());
                let known = |part: &exposition_workspace::lean::rich::Part| {
                    file.as_ref().is_some_and(|file| file.workspace.is_current(&part.handle, &file.file.path()))
                };
                rich.text == sheet.text && rich.parts.len() == sheet.parts.len() && rich.parts.first().is_none_or(known)
            };
            if !self.sheet.rich.with_untracked(is_current) {
                self.sheet.rich.set(Rc::new(sheet));
            }
            if self.shown.with_untracked(|now| *now != shown) {
                self.shown.set(shown);
            }
        });
    }

    /// The file and the offset that what is shown is about.
    fn subject(&self) -> Option<(Rc<LeanFile>, usize)> {
        let of = self.of.borrow();
        let (file, offset) = of.as_ref()?;
        Some((file.upgrade()?, *offset))
    }

    fn stop(&self) {
        self.turn.set(self.turn.get() + 1);
        self.pending.take();
        self.last.take();
        self.of.take();
        self.show(Shown::Nothing, Rich::default());
    }
}

impl InfoView {
    pub fn new(scope: Scope, layout: RwSignal<Arrangement>) -> Self {
        Self {
            layout,
            is_open: scope.enter(|| Memo::new(move |_| layout.with(|layout| layout.info))),
            caret: Board::new(scope, Asker::InfoView),
            pin: Board::new(scope, Asker::Pin),
            pinned: RefCell::default(),
            is_pinned: scope.create_rw_signal(false),
            room: scope.create_rw_signal(400.0),
        }
    }

    fn board(&self, asker: &Asker) -> &Board {
        if *asker == Asker::Pin { &self.pin } else { &self.caret }
    }

    /// Where the pin is in the text as it is now. `None` once it was changed itself.
    fn pinned_at(&self) -> Option<(Rc<LeanFile>, Option<usize>)> {
        let mut pinned = self.pinned.borrow_mut();
        let pin = pinned.as_mut()?;
        let file = pin.file.upgrade()?;
        let now = still_there(&file.file.log(), &file.file.text(), pin.range.clone(), pin.revision, &pin.text);
        let place = now.map(|now| {
            let at = now.start + pin.within;
            (pin.range, pin.revision) = (now, file.file.log().revision());
            at
        });
        Some((file, place))
    }

    pub fn unpin(&self) {
        let pinned = self.pinned.take();
        if let Some(file) = pinned.and_then(|pinned| pinned.file.upgrade()) {
            file.workspace.forget(&Asker::Pin);
        }
        self.is_pinned.set(false);
        self.pin.stop();
    }

    /// The tab of a file is closed. Opened again it is another one.
    pub fn closed(&self, file: &Rc<LeanFile>) {
        let is_its = |pinned: &Pinned| pinned.file.upgrade().is_none_or(|pinned| Rc::ptr_eq(&pinned, file));
        let is_its = self.pinned.borrow().as_ref().is_some_and(is_its);
        if is_its {
            self.unpin();
        }
    }
}

/// Where some letters of an earlier text are now. `None` once any of them was changed,
/// also if the same ones were written there again.
fn still_there(log: &ChangeLog, text: &str, range: Range<usize>, revision: u64, was: &str) -> Option<Range<usize>> {
    log.translate(range, revision).ok().filter(|now| text.get(now.clone()) == Some(was))
}

/// The letters that a pin holds on to: the word at a place or, between words, the
/// nearest one of the line.
fn held(text: &str, offset: usize) -> Option<Range<usize>> {
    let start = text[..offset].rfind('\n').map_or(0, |end| end + 1);
    let end = text[offset..].find('\n').map_or(text.len(), |len| offset + len);
    let words = |line: Range<usize>| {
        let is_space = |c: char| c.is_whitespace();
        let first = text[line.clone()].trim_end().len();
        let end = line.start + first;
        let start = text[line.start..end].rfind(is_space).map_or(line.start, |at| line.start + at + 1);
        (start < end).then_some(start..end)
    };
    if text[offset..end].starts_with(|c: char| !c.is_whitespace()) {
        let from = text[start..offset].rfind(char::is_whitespace).map_or(start, |at| start + at + 1);
        let to = text[offset..end].find(char::is_whitespace).map_or(end, |len| offset + len);
        return Some(from..to);
    }
    words(start..offset).or_else(|| {
        let after = text[offset..end].len() - text[offset..end].trim_start().len() + offset;
        let to = text[after..end].find(char::is_whitespace).map_or(end, |len| after + len);
        (after < to).then_some(after..to)
    })
}

/// Pin the place of the caret, in place of any other.
pub fn pin(lean: &Rc<Lean>) {
    let Some(file) = Effect::untrack(|| lean.seen_file()).filter(|file| !file.is_foreign()) else { return };
    let (text, caret) = (file.file.text(), file.view.caret.get_untracked());
    let caret = text.floor_char_boundary(caret);
    let Some(range) = held(&text, caret) else {
        return lean.trouble.set(Some("There is nothing on this line that could be pinned.".into()));
    };
    let info = &lean.info;
    info.unpin();
    info.pinned.replace(Some(Pinned {
        file: Rc::downgrade(&file),
        within: caret.clamp(range.start, range.end) - range.start,
        text: text[range.clone()].to_owned(),
        revision: file.file.log().revision(),
        range,
    }));
    info.is_pinned.set(true);
    if !info.is_open.get_untracked() {
        info.layout.update(|layout| layout.info = true);
    }
    info.pin.again.notify();
}

/// Go to what is pinned.
pub fn reveal_pin(lean: &Rc<Lean>) {
    if let Some((file, Some(offset))) = lean.info.pinned_at() {
        lean.go_to(&file, offset);
    }
}

/// Look again whenever the caret, the text, the file in front or the server
/// changes.
pub fn follow(lean: &Rc<Lean>, scope: Scope) {
    let weak = Rc::downgrade(lean);
    scope.create_effect(move |_| {
        let Some(lean) = weak.upgrade() else { return };
        lean.info.caret.again.track();
        let open = lean.info.is_open.get();
        let file = lean.seen_file();
        if let Some(file) = &file {
            file.file.revision.track();
            file.view.caret.track();
            file.workspace.status.track();
        }
        Effect::untrack(|| {
            let place = file.filter(|_| open).map(|file| (file.view.caret.get(), file));
            look(&lean, &lean.info.caret, place.map(|(caret, file)| (file, Some(caret))));
        });
    });
    let weak = Rc::downgrade(lean);
    scope.create_effect(move |_| {
        let Some(lean) = weak.upgrade() else { return };
        lean.info.pin.again.track();
        let is_shown = lean.info.is_open.get() && lean.info.is_pinned.get();
        let file = lean.info.pinned.borrow().as_ref().and_then(|pinned| pinned.file.upgrade());
        if let Some(file) = &file {
            file.file.revision.track();
            file.workspace.status.track();
        }
        Effect::untrack(|| look(&lean, &lean.info.pin, lean.info.pinned_at().filter(|_| is_shown)));
    });
}

/// Show the goals of a place. Without an offset, the place was changed itself.
fn look(lean: &Rc<Lean>, board: &Board, place_now: Option<(Rc<LeanFile>, Option<usize>)>) {
    let turn = board.turn.get() + 1;
    board.turn.set(turn);
    // Whatever was asked is about another place now.
    board.pending.take();
    let Some((file, offset)) = place_now else {
        if let Some((file, _)) = board.subject() {
            file.workspace.forget(&board.asker);
        }
        return board.stop();
    };
    let still = match file.workspace.status.get_untracked() {
        _ if file.is_foreign() => Some(Shown::Foreign),
        _ if offset.is_none() => Some(Shown::Gone),
        Status::Unavailable(reason) => Some(Shown::Unavailable(reason)),
        Status::Off | Status::Starting => Some(Shown::Starting),
        Status::Running => None,
    };
    file.workspace.forget(&board.asker);
    let now = (file.file.path(), file.file.revision.get_untracked());
    let before = board.last.replace(Some(now.clone()));
    let offset = offset.unwrap_or(0);
    if let Some(still) = still {
        if still != Shown::Gone {
            board.place.set(place(&file, offset));
        }
        return board.show(still, Rich::default());
    }
    let same_file = before.as_ref().is_some_and(|before| before.0 == now.0);
    if !same_file || !matches!(board.shown.get_untracked(), Shown::Goals(_) | Shown::Complete | Shown::NoGoal) {
        // What is shown is about something else entirely.
        board.place.set(place(&file, offset));
        board.show(Shown::Checking, Rich::default());
    }
    let wait = if before.is_some_and(|before| before == now) { AFTER_A_MOVE } else { AFTER_AN_EDIT };
    let asking = (lean.clone(), file.clone(), board.asker.clone());
    Timer::after(wait, move || {
        let (lean, file, asker) = asking;
        if lean.info.board(&asker).turn.get() == turn {
            ask(&lean, lean.info.board(&asker), &file, offset, file.workspace.has_parts());
        }
    });
    let (lean, asker) = (lean.clone(), board.asker.clone());
    Timer::after(wait + PATIENCE, move || {
        let board = lean.info.board(&asker);
        if board.turn.get() == turn && board.pending.borrow().is_some() && !settle(board, &file, offset, false) {
            board.place.set(place(&file, offset));
            board.show(Shown::Checking, Rich::default());
        }
    });
}

fn ask(lean: &Rc<Lean>, board: &Board, file: &Rc<LeanFile>, offset: usize, has_parts: bool) {
    let path = file.file.path();
    let ask = |query| {
        let id = lean.ask(&file.workspace, query, board.asker.clone(), &path, offset)?;
        Some(Part { id, reply: None })
    };
    let (goals, term) = if has_parts { (Query::Parts, Query::TermParts) } else { (Query::Goals, Query::Term) };
    if let (Some(goals), Some(term)) = (ask(goals), ask(term)) {
        board.pending.replace(Some(Pending { file: path, goals, term }));
        board.of.replace(Some((Rc::downgrade(file), offset)));
        board.is_plain.set(!has_parts);
    }
}

/// Take an answer that was asked for from here. Without a reply the text has
/// changed since, and the look at the new one is on its way or is made now.
pub fn answered(lean: &Rc<Lean>, asked: &Asked, reply: Option<Reply>) {
    let board = lean.info.board(&asked.by);
    let mut pending = board.pending.borrow_mut();
    let Some(waiting) = pending.as_mut() else { return };
    let Some(part) = waiting.part(asked) else { return };
    let without_parts = match &reply {
        Some(Reply::Refused(refusal)) if matches!(asked.query, Query::Parts | Query::TermParts) => {
            refusal.has_no_parts()
        }
        _ => None,
    };
    let subject = board.subject();
    if let Some((is_always, (file, offset))) = without_parts.zip(subject.as_ref()) {
        // There is still the plain text of the goals.
        if is_always {
            file.workspace.give_up_parts();
        }
        pending.take();
        drop(pending);
        return ask(lean, board, file, *offset, false);
    }
    let Some(reply) = reply else {
        pending.take();
        drop(pending);
        return board.again.notify();
    };
    part.reply = Some(reply);
    let is_all = waiting.goals.reply.is_some() && waiting.term.reply.is_some();
    drop(pending);
    if let Some((file, offset)) = subject.filter(|_| is_all) {
        settle(board, &file, offset, true);
    }
}

/// Show what there is of the answers. Returns whether that is anything.
fn settle(board: &Board, file: &LeanFile, offset: usize, is_all: bool) -> bool {
    let pending = board.pending.borrow();
    let Some(waiting) = pending.as_ref() else { return false };
    let term = match &waiting.term.reply {
        Some(Reply::Term(Some(term))) => Some(Rich::plain(term.as_str())),
        Some(Reply::TermParts(Some(term))) => Some(term.laid_out()),
        _ => None,
    };
    let (shown, goals) = match &waiting.goals.reply {
        Some(Reply::Goals(Some(goals))) => (None, goals.iter().map(|goal| Rich::plain(goal.as_str())).collect()),
        Some(Reply::Parts(Some(goals))) => (None, goals.iter().map(|goal| goal.laid_out()).collect::<Vec<_>>()),
        Some(Reply::Refused(refusal)) => (Some(Shown::Refused(refusal.to_string())), Vec::new()),
        Some(_) => (Some(Shown::NoGoal), Vec::new()),
        None if term.is_some() => (Some(Shown::Checking), Vec::new()),
        None => return false,
    };
    let shown = shown.unwrap_or(match goals.len() {
        0 => Shown::Complete,
        count => Shown::Goals(count),
    });
    drop(pending);
    if is_all {
        board.pending.take();
    }
    board.place.set(place(file, offset));
    board.show(shown, sheet(&goals, term.as_ref()));
    true
}

/// A place in a file, for a header.
fn place(file: &LeanFile, offset: usize) -> String {
    let (line, column) = line_and_column(&file.file.text(), offset);
    format!("{} · Ln {line}, Col {column}", name(file))
}

/// An offset from before an edit can lie inside a letter of the text after it.
fn line_and_column(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..text.floor_char_boundary(offset)];
    let column = before.rsplit('\n').next().unwrap_or_default().chars().count() + 1;
    (before.matches('\n').count() + 1, column)
}

/// The name of a file, or the path of one that belongs to a package.
fn name(file: &LeanFile) -> String {
    let path = file.file.path().to_string_lossy().replace('\\', "/");
    match path.split_once("/packages/") {
        Some((_, path)) if file.is_foreign() => path.to_owned(),
        _ => file.file.name(),
    }
}

/// The goals below each other, and below them the type that the term at the caret
/// should have. What the goals say already is not said again.
fn sheet(goals: &[Rich], term: Option<&Rich>) -> Rich {
    let mut sheet = Rich::default();
    for goal in goals {
        if !sheet.text.is_empty() {
            sheet.push("\n\n");
        }
        sheet.append(goal);
    }
    if let Some(term) = term {
        let first = goals.first().map(|goal| goal.text.as_str()).unwrap_or_default();
        let is_known = |line: &str| !line.starts_with('⊢') && first.lines().any(|other| other == line);
        if !sheet.text.is_empty() {
            sheet.push("\n\n");
        }
        sheet.push(EXPECTED);
        // The type may take several lines, so everything from it on is kept.
        let target = term.text.find('⊢').unwrap_or(0);
        let mut at = 0;
        for line in term.text[..target].lines() {
            if !is_known(line) {
                sheet.push("\n");
                sheet.append(&term.cut(at..at + line.len()));
            }
            at += line.len() + 1;
        }
        sheet.push("\n");
        sheet.append(&term.cut(target..term.text.len()));
    }
    sheet
}

// The view

/// The least that the goals at the caret and the messages get, however much there is of the others, unless InfoView is
/// too low for both.
const GOALS: f64 = 48.0;
const MESSAGES: f64 = 72.0;
/// What the rows with names, and a sentence about the caret, take of it.
const NAMES: f64 = 150.0;

fn share_of(room: RwSignal<f64>, least: f64) -> f64 {
    least * ((room.get() - NAMES) / (GOALS + MESSAGES)).clamp(0.0, 1.0)
}

/// Opens a menu at a place of the window.
pub type OpenMenu = Rc<dyn Fn(Menu, Point)>;

/// `now` is where it is, and `has_choice` tells whether it could be elsewhere.
pub fn view(
    lean: Rc<Lean>,
    now: Memo<Placement>,
    has_choice: Memo<bool>,
    open_menu: OpenMenu,
    hide: impl Fn() + 'static,
) -> impl IntoView {
    let origin = RwSignal::new(Point::ZERO);
    let room = lean.info.room;
    Stack::vertical()
        .children((
            pinned(&lean, &open_menu),
            header(&lean, now, has_choice, hide),
            notice(&lean, |lean| &lean.info.caret),
            goals(&lean, |lean| &lean.info.caret, &open_menu),
            unfinished(&lean),
            messages(&lean),
            inspect::view(&lean, origin),
        ))
        .on_event_cont(listener::VisualChanged, move |_, change| origin.set(change.visual_window_origin()))
        .on_event_cont(listener::LayoutChanged, move |_, change| room.set(change.new_box.height()))
        // Whatever there is no room for, the line below InfoView stays free. Hidden both ways: with one alone Floem cuts by
        // a shape without an end, and then the names in it are not drawn.
        .style(|s| {
            let s = s.size_full().min_width(0.0).min_height(0.0);
            s.overflow_x(Overflow::Hidden).overflow_y(Overflow::Hidden)
        })
}

/// The goals of the place that was pinned, over those of the caret.
fn pinned(lean: &Rc<Lean>, open_menu: &OpenMenu) -> impl IntoView + use<> {
    let (is_pinned, board) = (lean.info.is_pinned, &lean.info.pin);
    let (place, sheet, height) = (board.place, board.sheet.clone(), board.sheet.height);
    let (reveal, unpin) = (lean.clone(), lean.clone());
    let to_place = press_button()
        .children(text(move || place.get()).style(|s| s.min_width(0.0).text_ellipsis()))
        .on_click(move |_| reveal_pin(&reveal))
        .semantics(move |node| node.set_label(format!("Go to the pinned place, {}", place.get())))
        .style(|s| {
            s.min_width(0.0)
                .flex_basis(0.0)
                .flex_grow(1.0)
                .justify_start()
                .padding_horiz(4.0)
                .height(22.0)
                .items_center()
                .border_radius(4.0)
                .color(theme::subtle())
                .font_size(12.0)
                .hover(|s| s.background(theme::hover()).color(theme::text()))
                .focus_ring()
        });
    let header = Stack::horizontal()
        .children((
            icon(icon::PIN, 13.0, theme::muted),
            Label::new("Pinned").style(|s| s.semibold().font_size(12.5).flex_shrink(0.0)),
            state(board),
            to_place,
            icon_button(icon::X, "Unpin", move || unpin.info.unpin()),
        ))
        .style(|s| {
            s.height(theme::PANE_HEADER - 4.0)
                .width_full()
                .flex_shrink(0.0)
                .gap(8.0)
                .padding_left(16.0)
                .padding_right(6.0)
                .items_center()
        });
    let below = goals(lean, |lean| &lean.info.pin, open_menu).style(move |s| {
        // As much as it needs, and never so much that the caret has no goals.
        s.flex_grow(0.0)
            .flex_shrink(1.0)
            .min_height(0.0)
            .flex_basis(height.get() + 4.0)
            .margin_top(0.0)
            .apply_if(sheet.is_empty(), |s| s.hide())
    });
    Stack::vertical().children((header, notice(lean, |lean| &lean.info.pin), below)).style(move |s| {
        s.width_full()
            .max_height(45.pct())
            // All that is above and below the goals at the caret gives way before anything is covered.
            .min_height(theme::PANE_HEADER)
            .flex_shrink(1.0)
            .padding_bottom(6.0)
            .border_bottom(1.0)
            .border_color(theme::border_subtle())
            .background(theme::sunken())
            .apply_if(!is_pinned.get(), |s| s.hide())
    })
}

/// How the goals of a place stand.
fn state(board: &Board) -> impl IntoView + use<> {
    let shown = board.shown;
    let label = move || {
        match shown.get() {
            Shown::Nothing | Shown::NoGoal | Shown::Foreign => "",
            Shown::Starting => "Starting Lean",
            Shown::Checking => "Checking",
            Shown::Complete => "No goals",
            Shown::Goals(1) => "1 goal",
            Shown::Goals(count) => return format!("{count} goals"),
            Shown::Refused(_) => "No answer",
            Shown::Unavailable(_) => "Lean unavailable",
            Shown::Gone => "Changed",
        }
        .to_owned()
    };
    let tone = move || match shown.get() {
        Shown::Goals(_) => {
            Tone { text: theme::accent_text(), plane: theme::accent_subtle(), border: theme::accent_strong() }
        }
        Shown::Unavailable(_) => theme::danger(),
        Shown::Refused(_) | Shown::Gone => theme::warning(),
        _ => theme::neutral(),
    };
    Label::new(label).style(move |s| {
        s.height(20.0)
            .padding_horiz(8.0)
            .items_center()
            .min_width(0.0)
            .text_ellipsis()
            // The place beside it gives way first.
            .apply_if(!matches!(shown.get(), Shown::Unavailable(_)), |s| s.flex_shrink(0.0))
            .border_radius(4.0)
            .font_size(12.0)
            .medium()
            .color(tone().text)
            .background(tone().plane)
            .ring(tone().border)
            .apply_if(matches!(shown.get(), Shown::Nothing | Shown::NoGoal | Shown::Foreign), |s| s.hide())
    })
}

fn header<H: Fn() + 'static>(
    lean: &Rc<Lean>,
    now: Memo<Placement>,
    has_choice: Memo<bool>,
    hide: H,
) -> impl IntoView + use<H> {
    let info = &lean.info;
    let (sheet, place, layout) = (info.caret.sheet.clone(), info.caret.place, info.layout);
    let state = state(&info.caret);
    let copied = sheet.clone();
    let copy = icon_button(icon::COPY, "Copy the goals", move || {
        let _ = Clipboard::set_contents(copied.copied());
    });
    let pinning = lean.clone();
    let pin_here = icon_button(icon::PIN, "Pin this place (Ctrl+Shift+P)", move || pin(&pinning));
    let shown = info.caret.shown;
    let can_pin = move || !matches!(shown.get(), Shown::Nothing | Shown::Foreign);
    let turn = move || {
        let other = if now.get_untracked() == Placement::Below { Placement::Right } else { Placement::Below };
        layout.update(|layout| layout.info_placement = Some(other));
    };
    let restart = lean.clone();
    let restart = move || {
        if let Some(file) = Effect::untrack(|| restart.seen_file()) {
            restart.restart(&file.workspace);
        }
    };
    let buttons = Stack::horizontal()
        .children((
            Stack::new().children(copy).style(move |s| s.apply_if(sheet.is_empty(), |s| s.hide())),
            Stack::new().children(pin_here).style(move |s| s.apply_if(!can_pin(), |s| s.hide())),
            Stack::new()
                .children(icon_button(icon::PANEL_RIGHT, "Move beside the source", turn))
                .style(move |s| s.apply_if(now.get() == Placement::Right || !has_choice.get(), |s| s.hide())),
            Stack::new()
                .children(icon_button(icon::PANEL_BOTTOM, "Move below the source", turn))
                .style(move |s| s.apply_if(now.get() == Placement::Below, |s| s.hide())),
            icon_button(icon::REFRESH, "Restart Lean", restart),
            icon_button(icon::X, "Hide InfoView (Ctrl+I)", hide),
        ))
        .style(|s| s.flex_shrink(0.0).items_center());
    Stack::horizontal()
        .children((
            Label::new("InfoView").style(|s| s.semibold().font_size(13.0).flex_shrink(0.0)),
            state,
            text(move || place.get()).style(|s| {
                // Takes what the state leaves.
                s.color(theme::subtle()).font_size(12.0).min_width(0.0).flex_basis(0.0).flex_grow(1.0).text_ellipsis()
            }),
            buttons,
        ))
        .style(|s| {
            s.height(theme::PANE_HEADER)
                .width_full()
                .flex_shrink(0.0)
                .gap(8.0)
                .padding_left(16.0)
                .padding_right(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(theme::border_subtle())
        })
}

/// What there is to say when there are no goals to show.
fn notice(lean: &Rc<Lean>, of: fn(&Lean) -> &Board) -> impl IntoView + use<> {
    let (shown, is_plain) = (of(lean).shown, of(lean).is_plain);
    let said = move || match shown.get() {
        Shown::Goals(_) if is_plain.get() => {
            Some("This Lean gives goals as text only. Their parts cannot be looked into.".into())
        }
        Shown::Nothing | Shown::Goals(_) => None,
        Shown::Gone => Some("The pinned place was changed. Pin another one, or this one again.".into()),
        Shown::Foreign => {
            Some("This file belongs to a package. It is here to be read, and Lean is not asked about it.".into())
        }
        Shown::Starting => {
            Some("Starting Lean and reading the project’s imports. The first time can take a minute.".into())
        }
        Shown::Checking => Some("Checking…".into()),
        Shown::NoGoal => Some("No goal at this position.".into()),
        Shown::Complete => Some("No goals remaining.".into()),
        Shown::Refused(reason) => Some(reason),
        Shown::Unavailable(reason) => Some(format!("{reason} You can go on editing.")),
    };
    let said = Memo::new(move |_| said());
    let broken = move || matches!(shown.get(), Shown::Unavailable(_));
    let retry = {
        let lean = lean.clone();
        button(
            Some(icon::REFRESH),
            || "Try again".into(),
            Emphasis::Plain,
            || true,
            move || {
                if let Some(file) = Effect::untrack(|| lean.seen_file()) {
                    lean.restart(&file.workspace);
                }
            },
        )
    };
    Stack::vertical()
        .children((
            text(move || said.get().unwrap_or_default()).style(|s| {
                s.width_full().min_width(0.0).text_wrap().line_height(1.5).color(theme::muted()).selectable(true)
            }),
            Stack::new().children(retry).style(move |s| s.apply_if(!broken(), |s| s.hide())),
        ))
        .style(move |s| {
            s.width_full()
                .flex_shrink(0.0)
                .gap(10.0)
                .items_start()
                .padding_horiz(16.0)
                .padding_vert(12.0)
                .apply_if(said.with(Option::is_none), |s| s.hide())
        })
}

/// Goals and expected type. Any part of them can be looked into.
fn goals(lean: &Rc<Lean>, of: fn(&Lean) -> &Board, open_menu: &OpenMenu) -> Stack {
    let (sheet, room) = (of(lean).sheet.clone(), lean.info.room);
    let (weak, open_menu, shown) = (Rc::downgrade(lean), open_menu.clone(), sheet.clone());
    let on = move |gesture| {
        let Some(lean) = weak.upgrade() else { return };
        let Some((file, offset)) = of(&lean).subject() else { return };
        let look = |letter: usize| lean.card.look_into(&lean, (&file, offset), &shown, letter, true);
        match gesture {
            Gesture::Over(letter) => lean.card.point(&lean, (&file, offset), &shown, letter),
            Gesture::Press(letter) => {
                if !look(letter) {
                    lean.card.close();
                }
            }
            Gesture::Follow(letter) => {
                if look(letter) {
                    lean.card.follow(&lean);
                }
            }
            Gesture::Menu(letter, at) => open_menu(sheet_menu(&lean, of, letter), at),
        }
    };
    let (weak, keyed) = (Rc::downgrade(lean), sheet.clone());
    let keys = move |pressed: &floem::views::editor::keypress::KeypressKey| {
        let Some(lean) = weak.upgrade() else { return false };
        let Some((file, offset)) = of(&lean).subject() else { return false };
        if pressed.modifiers.is_empty() && lean.card.key(&lean, &pressed.key) {
            return true;
        }
        let look = || lean.card.look_into(&lean, (&file, offset), &keyed, keyed.caret(), true);
        match &pressed.key {
            Key::Named(NamedKey::Enter) => _ = look(),
            Key::Named(NamedKey::F12) if pressed.modifiers.is_empty() => {
                if look() {
                    lean.card.follow(&lean);
                }
            }
            Key::Named(NamedKey::ArrowLeft) if pressed.modifiers == Modifiers::ALT => lean.go_back(),
            Key::Named(NamedKey::Escape) => {
                if let Some(front) = Effect::untrack(|| lean.seen_file()) {
                    front.view.focus();
                }
            }
            _ => return false,
        }
        true
    };
    let is_shown = sheet.clone();
    Stack::new()
        .children(
            sheet::view(&sheet, "Goals", on, keys)
                .style(|s| s.absolute().inset_left(16.0).inset_right(2.0).inset_top(0.0).inset_bottom(0.0)),
        )
        .style(move |s| {
            s.width_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_height(share_of(room, GOALS))
                .margin_top(10.0)
                .apply_if(is_shown.is_empty(), |s| s.hide())
        })
}

/// What can be done with a part of the goals.
fn sheet_menu(lean: &Rc<Lean>, of: fn(&Lean) -> &Board, letter: Option<usize>) -> Menu {
    let mut menu = Menu::default();
    let sheet = of(lean).sheet.clone();
    // What is chosen is about this text, and not about one that comes meanwhile.
    let rich = sheet.rich.get_untracked();
    if let Some(letter) = letter.filter(|letter| !rich.parts_at(*letter).is_empty()) {
        let act = |follow: bool| {
            let (lean, sheet, rich) = (Rc::downgrade(lean), sheet.clone(), rich.clone());
            move |_: &Rc<crate::shell::Shell>| {
                let Some(lean) = lean.upgrade().filter(|_| Rc::ptr_eq(&rich, &sheet.rich.get_untracked())) else {
                    return;
                };
                let Some((file, offset)) = of(&lean).subject() else { return };
                if lean.card.look_into(&lean, (&file, offset), &sheet, letter, true) && follow {
                    lean.card.follow(&lean);
                }
            }
        };
        menu = menu.row("What this is", "Enter", act(false)).row("Go to definition", "F12", act(true)).rule();
        let part = rich.text[rich.parts_at(letter)[0].range.clone()].to_owned();
        menu = menu.row("Copy this part", "", move |_| _ = Clipboard::set_contents(part.clone()));
    }
    if let Some(selected) = sheet.selected() {
        menu = menu.row("Copy the selection", "Ctrl+C", move |_| _ = Clipboard::set_contents(selected.clone()));
    }
    let all = rich.text.clone();
    menu = menu.row("Copy all goals", "", move |_| _ = Clipboard::set_contents(all.clone())).rule();
    if of(lean).asker == Asker::Pin {
        menu.row("Go to the pinned place", "", |shell| reveal_pin(&shell.lean))
            .row("Unpin", "", |shell| shell.lean.info.unpin())
    } else {
        menu.row("Pin this place", "Ctrl+Shift+P", |shell| pin(&shell.lean))
    }
}

/// What is not finished in the file, one line for each.
fn unfinished(lean: &Rc<Lean>) -> impl IntoView + use<> {
    const FEW: usize = 40;
    let of = lean.clone();
    let rows = Memo::new(move |_| {
        let Some(file) = of.seen_file() else { return Vec::new() };
        let found = file.unfinished.get();
        if found.is_empty() {
            return Vec::new();
        }
        let text = file.file.text();
        let mut line = (1, 0);
        // The text can be newer than what was found in it, for a moment.
        let row = |one: &exposition_workspace::lean::tokens::Unfinished| {
            let before = text.get(line.1..one.range.start)?;
            line = (line.0 + before.matches('\n').count(), one.range.start);
            Some((line.0, one.range.start, one.gap))
        };
        found.iter().take(FEW).filter_map(row).collect()
    });
    let title = {
        let lean = lean.clone();
        text(move || {
            let Some(file) = lean.seen_file() else { return String::new() };
            let count = file.unfinished.with(|found| found.len());
            let first = if count > FEW { format!(" · first {FEW}") } else { String::new() };
            let is_checked = !file.is_checking.get() && file.workspace.status.get() == Status::Running;
            let so_far = if is_checked { "" } else { " so far" };
            format!("Unfinished · {count}{so_far}{first}")
        })
    };
    let go = lean.clone();
    let row = move |(line, start, gap): (usize, usize, Gap)| {
        let lean = go.clone();
        let what = match gap {
            Gap::Sorry => "sorry",
            Gap::Admit => "admit",
            Gap::Stop => "stop leaves out the rest of the proof",
            Gap::Exit => "#exit leaves out the rest of the file",
            Gap::Unwritten => "uses sorry, which is not written here",
        };
        press_button()
            .children((
                Label::new(format!("Ln {line}")).style(|s| s.min_width(40.0).color(theme::subtle()).font_size(12.0)),
                Label::new(what)
                    .style(|s| s.min_width(0.0).text_ellipsis().font_family(theme::MONO.to_owned()).font_size(12.0)),
            ))
            .on_click(move |_| {
                if let Some(file) = Effect::untrack(|| lean.seen_file()) {
                    file.view.reveal(start);
                }
            })
            .accessible_label(format!("Line {line}: {what}"))
            .style(|s| {
                s.width_full()
                    .height(22.0)
                    .gap(6.0)
                    .padding_horiz(10.0)
                    .items_center()
                    .justify_start()
                    .border_radius(5.0)
                    .hover(|s| s.background(theme::hover()))
                    .focus_ring()
            })
    };
    let list = Stack::vertical()
        .keyed_children(move || rows.get(), Clone::clone, row)
        .style(|s| s.width_full().padding_horiz(6.0).padding_bottom(6.0));
    Stack::vertical()
        .children((
            title.style(|s| {
                s.color(theme::subtle()).font_size(12.0).padding_horiz(16.0).padding_top(8.0).padding_bottom(4.0)
            }),
            quiet_scroll(Scroll::new(list)).style(|s| s.width_full().min_height(0.0).flex_shrink(1.0)),
        ))
        .style(move |s| {
            // This is also in the text, so it gives way first.
            s.width_full()
                .min_height(0.0)
                .max_height(120.0)
                .flex_shrink(4.0)
                .overflow_x(Overflow::Hidden)
                .overflow_y(Overflow::Hidden)
                .border_top(1.0)
                .border_color(theme::border_subtle())
                .apply_if(rows.with(Vec::is_empty), |s| s.hide())
        })
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Row {
    severity: Severity,
    line: usize,
    start: usize,
    end: usize,
    text: String,
    /// Whether the caret is on the line.
    here: bool,
}

fn messages(lean: &Rc<Lean>) -> impl IntoView + use<> {
    let (sheet, of, room) = (lean.info.caret.sheet.clone(), lean.clone(), lean.info.room);
    let rows = Memo::new(move |_| {
        let Some(file) = of.seen_file() else { return Vec::new() };
        let found = file.messages.get();
        if found.is_empty() {
            return Vec::new();
        }
        let text = file.file.text();
        let line = |offset: usize| line_and_column(&text, offset).0;
        let caret = line(file.view.caret.get());
        let row = |message: &exposition_workspace::lean::session::Message| Row {
            severity: message.severity,
            line: line(message.range.start),
            start: message.range.start,
            end: message.range.end,
            text: message.text.clone(),
            here: (line(message.range.start)..=line(message.range.end)).contains(&caret),
        };
        found.iter().take(LISTED).map(row).collect()
    });
    let count = {
        let lean = lean.clone();
        text(move || {
            let count = lean.seen_file().map_or(0, |file| file.messages.with(|messages| messages.len()));
            if count > LISTED {
                format!("Messages · first {LISTED} of {count}")
            } else {
                format!("Messages · {count}")
            }
        })
    };
    let go = lean.clone();
    let list = Stack::vertical()
        .keyed_children(move || rows.get(), Row::clone, move |row| message(&go, row))
        .style(|s| s.width_full().padding_horiz(6.0).padding_bottom(6.0).gap(1.0));
    Stack::vertical()
        .children((
            count.style(|s| {
                s.color(theme::subtle()).font_size(12.0).padding_horiz(16.0).padding_top(8.0).padding_bottom(4.0)
            }),
            quiet_scroll(Scroll::new(list)).style(|s| s.width_full().min_height(0.0).flex_shrink(1.0)),
        ))
        .style(move |s| {
            let s = s
                .width_full()
                .min_height(share_of(room, MESSAGES))
                .border_top(1.0)
                .border_color(theme::border_subtle());
            let s = if sheet.is_empty() {
                s.flex_grow(1.0).flex_basis(0.0)
            } else {
                s.max_height(45.pct()).flex_shrink(1.0).margin_top(6.0)
            };
            s.apply_if(rows.with(Vec::is_empty), |s| s.hide())
        })
}

pub fn severity_icon(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => icon::CIRCLE_X,
        Severity::Warning => icon::WARNING,
        Severity::Note => icon::INFO,
    }
}

pub fn severity_tone(severity: Severity) -> Tone {
    match severity {
        Severity::Error => theme::danger(),
        Severity::Warning => theme::warning(),
        Severity::Note => theme::info(),
    }
}

fn message(lean: &Rc<Lean>, row: Row) -> impl IntoView + use<> {
    let severity = row.severity;
    let (fixed, about) = (lean.clone(), row.start..row.end);
    // Lean says so when it has something to put in the place of what was written.
    let has_fix = row.text.starts_with("Try this") || row.text.starts_with("Try these");
    let use_it = has_fix.then(|| {
        button(
            None,
            || "Use…".into(),
            Emphasis::Quiet,
            || true,
            move || {
                if let Some(file) = Effect::untrack(|| fixed.seen_file()) {
                    file.view.ask_for_fixes(Some(about.clone()));
                }
            },
        )
    });
    let (lean, start) = (lean.clone(), row.start);
    let link = press_button()
        .children(Label::new(format!("Ln {}", row.line)))
        .on_click(move |_| {
            if let Some(file) = Effect::untrack(|| lean.seen_file()) {
                file.view.reveal(start);
            }
        })
        .accessible_label(format!("Go to line {}", row.line))
        .style(|s| {
            s.min_width(40.0)
                .flex_shrink(0.0)
                .justify_start()
                .padding_horiz(4.0)
                .border_radius(4.0)
                .color(theme::subtle())
                .font_size(12.0)
                .line_height(1.5)
                .hover(|s| s.background(theme::hover()).color(theme::text()))
                .focus_ring()
        });
    Stack::horizontal()
        .children((
            Stack::new()
                .children(icon(severity_icon(row.severity), 14.0, move || severity_tone(severity).text))
                .style(|s| s.padding_top(3.0).flex_shrink(0.0)),
            link,
            Label::new(row.text).style(|s| {
                s.flex_grow(1.0)
                    .flex_basis(0.0)
                    .min_width(0.0)
                    .text_wrap()
                    .selectable(true)
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.0)
                    .line_height(1.5)
            }),
        ))
        .children(crate::widgets::maybe(use_it))
        .style(move |s| {
            s.width_full()
                .gap(6.0)
                .items_start()
                .padding_horiz(10.0)
                .padding_vert(4.0)
                .border_radius(6.0)
                .apply_if(row.here, |s| s.background(theme::raised()))
        })
}

/// How the file in front stands, for the status bar.
pub fn summary(lean: &Rc<Lean>) -> impl IntoView + use<> {
    let state = {
        let lean = lean.clone();
        Memo::new(move |_| {
            let Some(file) = lean.seen_file() else { return (icon::LOADER, theme::neutral().text, String::new()) };
            let name = &file.file.name();
            let (errors, warnings) = (file.count(Severity::Error), file.count(Severity::Warning));
            let some = |count: usize, one: &str| format!("{count} {one}{}", if count == 1 { "" } else { "s" });
            match file.workspace.status.get() {
                _ if file.is_foreign() => (icon::INFO, theme::muted(), format!("{name}: read only")),
                Status::Off | Status::Starting => (icon::LOADER, theme::muted(), "Starting Lean".into()),
                Status::Unavailable(_) => (icon::CIRCLE_X, theme::danger().text, "Lean unavailable".into()),
                Status::Running if errors > 0 => {
                    (icon::CIRCLE_X, theme::danger().text, format!("{name}: {}", some(errors, "error")))
                }
                Status::Running if file.is_checking.get() => (icon::LOADER, theme::muted(), format!("Checking {name}")),
                Status::Running if warnings > 0 => {
                    (icon::WARNING, theme::warning().text, format!("{name}: {}", some(warnings, "warning")))
                }
                Status::Running => (icon::CHECK, theme::muted(), format!("{name}: no errors or warnings")),
            }
        })
    };
    Stack::horizontal()
        .children((
            icon_of(move || state.get().0, 14.0, move || state.get().1),
            text(move || state.get().2).style(move |s| s.color(state.get().1).medium()),
        ))
        .style(|s| s.gap(4.0).items_center())
}

#[cfg(test)]
mod tests {
    use exposition_workspace::changes::Splice;

    use super::*;

    #[test]
    fn the_expected_type_says_only_what_the_goal_does_not() {
        let sheet = |goals: &[&str], term: Option<&str>| {
            let goals: Vec<_> = goals.iter().map(|goal| Rich::plain(*goal)).collect();
            super::sheet(&goals, term.map(Rich::plain).as_ref()).text
        };
        let goal = "x y : ℝ\nh : x ≤ y\n⊢ 0 ≤ y - x";
        let term = "x y : ℝ\nh : x ≤ y\nz : ℝ\n⊢ x ≤\n    y";
        let expected = format!("{goal}\n\nExpected type\nz : ℝ\n⊢ x ≤\n    y");
        assert_eq!(sheet(&[goal], Some(term)), expected);
        assert_eq!(sheet(&[goal, "⊢ 1"], None), format!("{goal}\n\n⊢ 1"));
        assert_eq!(sheet(&[], Some("n : ℕ\n⊢ ℕ")), "Expected type\nn : ℕ\n⊢ ℕ");
        assert_eq!(sheet(&[], None), "");
    }

    /// The text is there a moment before the caret has followed an edit.
    #[test]
    fn a_caret_from_before_an_edit_may_be_inside_a_letter() {
        let before = "(x : ℝ)";
        let caret = before.find('ℝ').unwrap();
        assert_eq!(line_and_column(before, caret), (1, 6));
        assert_eq!(line_and_column("(x :ℝ)", caret), (1, 5));
        assert_eq!(line_and_column("a\nb", 9), (2, 2));
    }

    #[test]
    fn an_answer_counts_for_the_file_it_is_about() {
        let asked = |file: &str, id| Asked {
            id,
            query: Query::Goals,
            by: Asker::InfoView,
            file: file.into(),
            version: 0,
            opening: 0,
            position: Default::default(),
        };
        let part = |id| Part { id, reply: None };
        let mut pending = Pending { file: "P2/B.lean".into(), goals: part(2), term: part(3) };
        assert!(pending.part(&asked("P1/A.lean", 2)).is_none(), "another session counts from the start too");
        assert_eq!(pending.part(&asked("P2/B.lean", 3)).map(|part| part.id), Some(3));
        assert!(pending.part(&asked("P2/B.lean", 4)).is_none());
    }

    #[test]
    fn a_pin_goes_with_its_word_and_not_to_another_that_reads_the_same() {
        let mut log = ChangeLog::default();
        let mut text = "exact pivot n\nexact pivot n".to_owned();
        let mut edit = |log: &mut ChangeLog, range: Range<usize>, new: &str| {
            text.replace_range(range.clone(), new);
            log.record(vec![Splice::new(range, new.len())]);
            still_there(log, &text, 20..25, 0, "pivot")
        };
        assert_eq!(edit(&mut log, 0..0, "-- 𝔽\n"), Some(28..33), "a line above");
        assert_eq!(edit(&mut log, 28..33, ""), None, "it is deleted");
        assert_eq!(edit(&mut log, 28..28, "pivot"), None, "and written again");
    }

    #[test]
    fn a_pin_holds_on_to_a_word_of_its_line() {
        let text = "  exact pivot n  \n\n  · simp";
        let at = |offset: usize| held(text, offset).map(|range| &text[range]);
        assert_eq!(
            [0, 2, 5, 7, 8, 16, 17].map(at),
            [Some("exact"), Some("exact"), Some("exact"), Some("exact"), Some("pivot"), Some("n"), Some("n")]
        );
        assert_eq!(at(18), None);
        assert_eq!(at(19), Some("·"));
    }
}
