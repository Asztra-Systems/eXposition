//! InfoView: the goals of the proof at the caret, and what Lean says about the
//! file.
//!
//! It follows the researcher's caret in the file in front and nothing else. An
//! answer is shown only if it is the one waited for, so one about an earlier
//! place, text or session never gets here.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use exposition_workspace::lean::session::{Asked, Asker, Query, Reply, Severity};
use floem::Clipboard;
use floem::kurbo::Vec2;
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::views::editor::Editor;
use floem::views::editor::text::{Document, WrapMethod};
use floem::views::editor::text_document::TextDocument;
use floem::views::scroll::{ScrollClass, ScrollHandleClass};

use crate::layout::{Arrangement, Placement};
use crate::lean::{Lean, LeanFile, Status};
use crate::lean_style::{EXPECTED, GoalStyle};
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
}

/// The two questions about one place.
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

pub struct InfoView {
    layout: RwSignal<Arrangement>,
    is_open: Memo<bool>,
    pub shown: RwSignal<Shown>,
    /// Goals and expected type, as they can be selected and copied.
    sheet: RwSignal<String>,
    /// The place that is shown, such as `Order.lean · Ln 9, Col 5`.
    place: RwSignal<String>,
    pending: RefCell<Option<Pending>>,
    /// The file and revision looked at last.
    last: RefCell<Option<(PathBuf, u64)>>,
    /// Tells a timer whether the caret has moved on.
    turn: Cell<u64>,
    /// Look once more, though nothing moved.
    again: Trigger,
}

impl InfoView {
    pub fn new(scope: Scope, layout: RwSignal<Arrangement>) -> Self {
        Self {
            layout,
            is_open: scope.enter(|| Memo::new(move |_| layout.with(|layout| layout.info))),
            shown: scope.create_rw_signal(Shown::Nothing),
            sheet: scope.create_rw_signal(String::new()),
            place: scope.create_rw_signal(String::new()),
            pending: RefCell::default(),
            last: RefCell::default(),
            turn: Cell::new(0),
            again: scope.create_trigger(),
        }
    }

    fn show(&self, shown: Shown, sheet: String) {
        Effect::batch(|| {
            if self.sheet.with_untracked(|now| *now != sheet) {
                self.sheet.set(sheet);
            }
            if self.shown.with_untracked(|now| *now != shown) {
                self.shown.set(shown);
            }
        });
    }
}

/// Look again whenever the caret, the text, the file in front or the server
/// changes.
pub fn follow(lean: &Rc<Lean>, scope: Scope) {
    let lean = Rc::downgrade(lean);
    scope.create_effect(move |_| {
        let Some(lean) = lean.upgrade() else { return };
        lean.info.again.track();
        let open = lean.info.is_open.get();
        let file = lean.front_file();
        if let Some(file) = &file {
            file.file.revision.track();
            file.view.caret.track();
            file.workspace.status.track();
        }
        Effect::untrack(|| look(&lean, file.filter(|_| open)));
    });
}

fn look(lean: &Rc<Lean>, file: Option<Rc<LeanFile>>) {
    let info = &lean.info;
    let turn = info.turn.get() + 1;
    info.turn.set(turn);
    // Whatever was asked is about another place now.
    info.pending.take();
    let Some(file) = file else {
        info.last.take();
        return info.show(Shown::Nothing, String::new());
    };
    let still = match file.workspace.status.get_untracked() {
        _ if file.is_foreign() => Some(Shown::Foreign),
        Status::Unavailable(reason) => Some(Shown::Unavailable(reason)),
        Status::Off | Status::Starting => Some(Shown::Starting),
        Status::Running => None,
    };
    file.workspace.forget(&Asker::InfoView);
    let now = (file.file.path.clone(), file.file.revision.get_untracked());
    let before = info.last.replace(Some(now.clone()));
    if let Some(still) = still {
        info.place.set(place(&file));
        return info.show(still, String::new());
    }
    let same_file = before.as_ref().is_some_and(|before| before.0 == now.0);
    if !same_file || !matches!(info.shown.get_untracked(), Shown::Goals(_) | Shown::Complete | Shown::NoGoal) {
        // What is shown is about something else entirely.
        info.place.set(place(&file));
        info.show(Shown::Checking, String::new());
    }
    let wait = if before.is_some_and(|before| before == now) { AFTER_A_MOVE } else { AFTER_AN_EDIT };
    let asking = (lean.clone(), file.clone());
    Timer::after(wait, move || {
        let (lean, file) = asking;
        if lean.info.turn.get() == turn {
            ask(&lean, &file);
        }
    });
    let lean = lean.clone();
    Timer::after(wait + PATIENCE, move || {
        if lean.info.turn.get() == turn && lean.info.pending.borrow().is_some() {
            lean.info.place.set(place(&file));
            lean.info.show(Shown::Checking, String::new());
        }
    });
}

fn ask(lean: &Rc<Lean>, file: &Rc<LeanFile>) {
    let caret = file.view.caret.get_untracked();
    let path = file.file.path.clone();
    let ask = |query| {
        let id = file.workspace.ask(query, Asker::InfoView, &path, caret)?;
        Some(Part { id, reply: None })
    };
    if let (Some(goals), Some(term)) = (ask(Query::Goals), ask(Query::Term)) {
        lean.info.pending.replace(Some(Pending { file: path, goals, term }));
    }
}

/// Take an answer that was asked for from here. Without a reply the text has
/// changed since, and the look at the new one is on its way or is made now.
pub fn answered(lean: &Rc<Lean>, asked: &Asked, reply: Option<Reply>) {
    let info = &lean.info;
    let mut pending = info.pending.borrow_mut();
    let Some(waiting) = pending.as_mut() else { return };
    let Some(part) = waiting.part(asked) else { return };
    let Some(reply) = reply else {
        pending.take();
        drop(pending);
        return info.again.notify();
    };
    part.reply = Some(reply);
    let (Some(goals), Some(term)) = (&waiting.goals.reply, &waiting.term.reply) else { return };
    let term = match term {
        Reply::Term(term) => term.as_deref(),
        _ => None,
    };
    let (shown, sheet) = match goals {
        Reply::Goals(None) => (Shown::NoGoal, sheet(&[], term)),
        Reply::Goals(Some(goals)) if goals.is_empty() => (Shown::Complete, sheet(&[], term)),
        Reply::Goals(Some(goals)) => (Shown::Goals(goals.len()), sheet(goals, term)),
        Reply::Refused(reason) => (Shown::Refused(reason.clone()), String::new()),
        _ => (Shown::NoGoal, String::new()),
    };
    pending.take();
    drop(pending);
    if let Some(file) = Effect::untrack(|| lean.front_file()) {
        info.place.set(place(&file));
    }
    info.show(shown, sheet);
}

/// Where the caret is, for the header.
fn place(file: &LeanFile) -> String {
    let (line, column) = line_and_column(&file.file.text(), file.view.caret.get_untracked());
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
    let path = file.file.path.to_string_lossy().replace('\\', "/");
    match path.split_once("/packages/") {
        Some((_, path)) if file.is_foreign() => path.to_owned(),
        _ => file.file.name.clone(),
    }
}

/// The goals as text, and below them the type that the term at the caret
/// should have. What the goals say already is not said again.
fn sheet(goals: &[String], term: Option<&str>) -> String {
    let mut text = goals.join("\n\n");
    if let Some(term) = term {
        let first = goals.first().map(String::as_str).unwrap_or_default();
        let known = |line: &str| !line.starts_with('⊢') && first.lines().any(|other| other == line);
        // The type may take several lines, so everything from it on is kept.
        let target = term.find("⊢").unwrap_or(0);
        let new = term[..target].lines().filter(|line| !known(line)).chain(term[target..].lines());
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(EXPECTED);
        for line in new {
            text.push('\n');
            text.push_str(line);
        }
    }
    text
}

// The view

/// `now` is where it is, and `has_choice` tells whether it could be elsewhere.
pub fn view(lean: Rc<Lean>, now: Memo<Placement>, has_choice: Memo<bool>, hide: impl Fn() + 'static) -> impl IntoView {
    Stack::vertical()
        .children((header(&lean, now, has_choice, hide), notice(&lean), goals(&lean), messages(&lean)))
        .style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

fn header<H: Fn() + 'static>(
    lean: &Rc<Lean>,
    now: Memo<Placement>,
    has_choice: Memo<bool>,
    hide: H,
) -> impl IntoView + use<H> {
    let info = &lean.info;
    let (shown, sheet, place, layout) = (info.shown, info.sheet, info.place, info.layout);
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
        }
        .to_owned()
    };
    let tone = move || match shown.get() {
        Shown::Goals(_) => {
            Tone { text: theme::accent_text(), plane: theme::accent_subtle(), border: theme::accent_strong() }
        }
        Shown::Unavailable(_) => theme::danger(),
        Shown::Refused(_) => theme::warning(),
        _ => theme::neutral(),
    };
    let state = Label::new(label).style(move |s| {
        s.height(20.0)
            .padding_horiz(8.0)
            .items_center()
            .min_width(0.0)
            .text_ellipsis()
            .border_radius(4.0)
            .font_size(12.0)
            .medium()
            .color(tone().text)
            .background(tone().plane)
            .ring(tone().border)
            .apply_if(matches!(shown.get(), Shown::Nothing | Shown::NoGoal | Shown::Foreign), |s| s.hide())
    });
    let copy = icon_button(icon::COPY, "Copy the goals", move || {
        let _ = Clipboard::set_contents(sheet.get_untracked());
    });
    let turn = move || {
        let other = if now.get_untracked() == Placement::Below { Placement::Right } else { Placement::Below };
        layout.update(|layout| layout.info_placement = Some(other));
    };
    let restart = lean.clone();
    let restart = move || {
        if let Some(file) = Effect::untrack(|| restart.front_file()) {
            restart.restart(&file.workspace);
        }
    };
    let buttons = Stack::horizontal()
        .children((
            Stack::new().children(copy).style(move |s| s.apply_if(sheet.with(String::is_empty), |s| s.hide())),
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
fn notice(lean: &Rc<Lean>) -> impl IntoView + use<> {
    let shown = lean.info.shown;
    let said = move || match shown.get() {
        Shown::Nothing | Shown::Goals(_) => None,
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
                if let Some(file) = Effect::untrack(|| lean.front_file()) {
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

/// Goals and expected type in an editor that is only read, so that any part of
/// them can be selected and copied.
fn goals(lean: &Rc<Lean>) -> impl IntoView + use<> {
    let sheet = lean.info.sheet;
    let editor = TextEditor::new("").read_only().editor_style(|s| {
        s.hide_gutter(true)
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_color(Color::TRANSPARENT)
            .selection_color(theme::selection())
            .scroll_beyond_last_line(false)
    });
    show(editor.editor().clone(), sheet);
    Stack::new()
        .children(editor.accessible_label("Goals").style(|s| {
            s.absolute()
                .inset_left(16.0)
                .inset_right(2.0)
                .inset_top(0.0)
                .inset_bottom(0.0)
                .color(theme::text())
                .class(ScrollClass, |s| s.scrollbar_width(6.0))
                .class(ScrollHandleClass, |s| s.background(theme::scrollbar()).border_radius(3.0))
        }))
        .style(move |s| {
            s.width_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_height(0.0)
                .margin_top(10.0)
                .apply_if(sheet.with(String::is_empty), |s| s.hide())
        })
}

/// Show a text in an editor, each time as a new document.
fn show(editor: Editor, sheet: RwSignal<String>) {
    let owner = Scope::current();
    // What still listens to a document ends with it, and the editor's own view
    // is among that until it has seen the next one. So the last few are kept.
    const KEPT: usize = 3;
    let shown = RefCell::new(VecDeque::<Scope>::new());
    Effect::new(move |_| {
        let sheet = sheet.get();
        // The colours belong to the document's style.
        theme::appearance();
        Effect::untrack(|| {
            let scope = owner.create_child();
            let document: Rc<dyn Document> = scope.enter(|| Rc::new(TextDocument::new(scope, sheet)));
            editor.update_doc(document.clone(), Some(Rc::new(GoalStyle::new(document))));
            editor.scroll_to.set(Some(Vec2::ZERO));
            let mut shown = shown.borrow_mut();
            shown.push_back(scope);
            if shown.len() > KEPT
                && let Some(old) = shown.pop_front()
            {
                old.dispose();
            }
        });
    });
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Row {
    severity: Severity,
    line: usize,
    start: usize,
    text: String,
    /// Whether the caret is on the line.
    here: bool,
}

fn messages(lean: &Rc<Lean>) -> impl IntoView + use<> {
    let (sheet, of) = (lean.info.sheet, lean.clone());
    let rows = Memo::new(move |_| {
        let Some(file) = of.front_file() else { return Vec::new() };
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
            text: message.text.clone(),
            here: (line(message.range.start)..=line(message.range.end)).contains(&caret),
        };
        found.iter().take(LISTED).map(row).collect()
    });
    let count = {
        let lean = lean.clone();
        text(move || {
            let count = lean.front_file().map_or(0, |file| file.messages.with(|messages| messages.len()));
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
            let s = s.width_full().min_height(0.0).border_top(1.0).border_color(theme::border_subtle());
            let s = if sheet.with(String::is_empty) {
                s.flex_grow(1.0).flex_basis(0.0)
            } else {
                s.max_height(45.pct()).flex_shrink(0.0).margin_top(6.0)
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
    let (lean, start) = (lean.clone(), row.start);
    let link = press_button()
        .children(Label::new(format!("Ln {}", row.line)))
        .on_click(move |_| {
            if let Some(file) = Effect::untrack(|| lean.front_file()) {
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
            let Some(file) = lean.front_file() else { return (icon::LOADER, theme::neutral().text, String::new()) };
            let name = &file.file.name;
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
                Status::Running => (icon::CHECK, theme::muted(), format!("{name}: no messages")),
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
    use super::*;

    #[test]
    fn the_expected_type_says_only_what_the_goal_does_not() {
        let goal = "x y : ℝ\nh : x ≤ y\n⊢ 0 ≤ y - x".to_owned();
        let term = "x y : ℝ\nh : x ≤ y\nz : ℝ\n⊢ x ≤\n    y";
        let expected = format!("{goal}\n\nExpected type\nz : ℝ\n⊢ x ≤\n    y");
        assert_eq!(sheet(std::slice::from_ref(&goal), Some(term)), expected);
        assert_eq!(sheet(&[goal.clone(), "⊢ 1".into()], None), format!("{goal}\n\n⊢ 1"));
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
            position: Default::default(),
        };
        let part = |id| Part { id, reply: None };
        let mut pending = Pending { file: "P2/B.lean".into(), goals: part(2), term: part(3) };
        assert!(pending.part(&asked("P1/A.lean", 2)).is_none(), "another session counts from the start too");
        assert_eq!(pending.part(&asked("P2/B.lean", 3)).map(|part| part.id), Some(3));
        assert!(pending.part(&asked("P2/B.lean", 4)).is_none());
    }

    #[test]
    fn an_editor_goes_on_showing_a_text_that_changes() {
        Scope::new().enter(|| {
            let editor = TextEditor::new("").editor().clone();
            editor.viewport.set(floem::kurbo::Rect::new(0.0, 0.0, 500.0, 200.0));
            // As a view does, which paints itself again.
            let painted = RwSignal::new(0);
            let lines = editor.screen_lines;
            Effect::new(move |_| painted.set(lines.with(|lines| lines.iter_lines_y().count())));
            let sheet = RwSignal::new("⊢ z".to_owned());
            show(editor, sheet);
            for (text, count) in [("x : y\n⊢ z", 2), ("", 1), ("a\nb\nc", 3), ("a", 1), ("a\nb", 2), ("⊢ z", 1)] {
                sheet.set(text.into());
                assert_eq!(painted.get_untracked(), count, "{text:?}");
            }
        });
    }
}
