//! The conversation with Lemma as it is shown: questions, responses with
//! their edits, and the composer.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use exposition_workspace::changes::{AppliedChange, ChangeState};
use exposition_workspace::runs::{self, Cause, Check, End, Inspection, Run, Stage};
use floem::Clipboard;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::text::{Attrs, AttrsList};
use floem::views::editor::command::CommandExecuted;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{SimpleStyling, WrapMethod};

use crate::bubble::{LEAST, Side, bubble};
use crate::conversation::{Conversation, Enlarged, Message, Response};
use crate::link::Status;
use crate::mascot::{self, Mascot};
use crate::prose::{copied_text, prose};
use crate::reply::Room;
use crate::session::Session;
use crate::shell::Shell;
use crate::theme::{self, StyleExt, Tone};
use crate::widgets::{
    Emphasis, button, chip, file_icon, icon, icon_button, icon_button_of, icon_of, keep_caret, maybe, press_button,
    quiet_scroll, spacer, text, with_live_tip, with_tip,
};

/// The width of the conversation between its margins.
const COLUMN: f64 = 705.0;
/// The room above the first message.
const TOP: f64 = 18.0;
/// The pause control is for rehearsing the demo.
const DEVELOPMENT: bool = cfg!(debug_assertions);

pub fn view(shell: &Rc<Shell>, session: Rc<Session>) -> impl IntoView + use<> {
    let enlarged = session.conversation.enlarged;
    let view = Stack::vertical().children(header(shell, &session));
    #[cfg(debug_assertions)]
    let view = view.children(maybe(crate::staged::controls(&session)));
    let view = view.children((messages(&session), composer(&session)));
    // Escape leads back to the conversation from wherever the keyboard is here,
    // also from the composer.
    view.on_event_with_config(
        listener::KeyDown,
        EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
        move |_, e| {
            if e.event.key != Key::Named(NamedKey::Escape) || enlarged.with_untracked(Option::is_none) {
                return EventPropagation::Continue;
            }
            enlarged.set(None);
            EventPropagation::Stop
        },
    )
    .style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

fn header(shell: &Rc<Shell>, session: &Rc<Session>) -> impl IntoView + use<> {
    let conversation = session.conversation.clone();
    let (panes, expand, hide) = (session.panes, shell.clone(), shell.clone());
    let is_expanded = Memo::new(move |_| panes.is_lemma_expanded());
    let hold = conversation.hold;
    let pill =
        Stack::horizontal().children((icon(icon::BOT, 14.0, theme::accent_text), Label::new("Lemma"))).style(|s| {
            s.height(26.0)
                .gap(6.0)
                .padding_horiz(10.0)
                .items_center()
                .border_radius(7.0)
                .background(theme::accent_strong())
                .color(theme::accent_text())
                .font_size(12.5)
                .medium()
        });
    // The pane may be too narrow for every label.
    let roomy = RwSignal::new(true);
    let hold_control = DEVELOPMENT.then(|| {
        let toggle = press_button()
            .children((
                icon(icon::PAUSE, 14.0, move || if hold.get() { theme::warning().text } else { theme::subtle() }),
                Label::new("Hold edits").style(move |s| s.apply_if(!roomy.get(), |s| s.hide())),
            ))
            .on_click(move |_| conversation.set_hold(!hold.get_untracked()))
            .accessible_label("Hold edits")
            .style(move |s| {
                s.height(26.0)
                    .gap(6.0)
                    .padding_horiz(8.0)
                    .items_center()
                    .border_radius(7.0)
                    .font_size(12.0)
                    .medium()
                    .color(if hold.get() { theme::warning().text } else { theme::muted() })
                    .apply_if(hold.get(), |s| s.background(theme::warning().plane))
                    .hover(|s| s.background(if hold.get() { theme::warning().border } else { theme::hover() }))
                    .focus_ring()
            });
        with_tip(toggle, "Hold edits (development only): keep prepared edits waiting")
    });
    Stack::horizontal()
        .children((
            pill,
            Label::new("Scripted demo").style(|s| s.color(theme::warning().text).font_size(12.0).medium()),
            spacer(),
        ))
        .children(maybe(hold_control))
        .children((
            icon_button_of(
                move || if is_expanded.get() { icon::MINIMIZE } else { icon::MAXIMIZE },
                move || if is_expanded.get() { "Back to the tabs (Ctrl+E)" } else { "Expand Lemma (Ctrl+E)" },
                move || expand.toggle_lemma_expanded(),
            ),
            icon_button(icon::X, "Hide Lemma (Ctrl+J)", move || hide.toggle_dock()),
        ))
        .on_event_cont(listener::LayoutChanged, move |_, e| roomy.set(e.new_box.width() >= 420.0))
        .style(|s| {
            s.height(theme::PANE_HEADER)
                .width_full()
                .flex_shrink(0.0)
                .gap(10.0)
                .padding_left(8.0)
                .padding_right(6.0)
                .items_center()
        })
}

fn messages(session: &Rc<Session>) -> impl IntoView + use<> {
    let conversation = session.conversation.clone();
    let (list, enlarged) = (conversation.messages, conversation.enlarged);
    let room = Room::new();
    // The newest answer stays in view as it grows, until its question is at the
    // top or the researcher scrolls away. Its beginning is never scrolled out.
    let to_answer = Trigger::new();
    let at_end = RwSignal::new(true);
    let (height, top) = (RwSignal::new(0.0), RwSignal::new(0.0));
    // The last question and where it is among the messages, and where they are.
    let asked = RwSignal::new((0, 0.0));
    let messages_top = RwSignal::new(0.0);
    // Where the reader is: a message, and how much of it is above the margin at
    // the top of the view. This stays when text wraps anew, and while the pane
    // is hidden, which looks like a pane without any size.
    let rows: Rc<RefCell<BTreeMap<usize, (f64, f64)>>> = Rc::default();
    let place = RwSignal::new((0, 0.0));
    let to_place = Trigger::new();
    let (is_hidden, is_moving) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    // The messages tell one after the other where they are now, so each does this.
    let keep_place = {
        let is_moving = is_moving.clone();
        Rc::new(move |begins: bool| {
            if begins && !is_moving.replace(true) {
                let is_moving = is_moving.clone();
                Timer::next_frame(move || is_moving.set(false));
            }
            if is_moving.get() {
                if at_end.get_untracked() { to_answer.notify() } else { to_place.notify() }
            }
        })
    };
    Effect::new({
        let keep_place = keep_place.clone();
        move |was: Option<f32>| {
            let size = theme::chat_size();
            if was.is_some_and(|was| was != size) {
                keep_place(true);
            }
            size
        }
    });
    let target = move || messages_top.get_untracked() + asked.get_untracked().1 - TOP;
    let follow = move || {
        if at_end.get_untracked() && top.get_untracked() < target() {
            to_answer.notify();
        }
    };
    Effect::new(move |_| {
        list.track();
        at_end.set(true);
        to_answer.notify();
    });
    let shown = session.clone();
    let (known, keep) = (rows.clone(), keep_place.clone());
    let column = Stack::vertical()
        .keyed_children(
            move || list.get(),
            |(id, _)| *id,
            move |(id, message)| {
                let is_question = matches!(message, Message::Question { .. });
                let (known, keep) = (known.clone(), keep.clone());
                let row = match message {
                    Message::Question { prompt, passage } => question(prompt, passage, room).into_any(),
                    Message::Response(response) => response_view(shown.clone(), response, id, room).into_any(),
                    #[cfg(debug_assertions)]
                    Message::Staged(reply) => crate::staged::view(&shown, reply, room).into_any(),
                };
                Stack::vertical()
                    .children(row)
                    .on_event_cont(listener::LayoutChanged, move |_, e| {
                        if e.new_box.height() == 0.0 {
                            return;
                        }
                        known.borrow_mut().insert(id, (e.new_box.y0, e.new_box.height()));
                        keep(false);
                        if is_question && id >= asked.get_untracked().0 {
                            asked.set((id, e.new_box.y0));
                            follow();
                        }
                    })
                    .style(|s| s.width_full().min_width(0.0))
            },
        )
        .on_event_cont(listener::LayoutChanged, move |_, e| {
            if e.new_box.height() > 0.0 {
                messages_top.set(e.new_box.y0);
                follow();
            }
        })
        .style(|s| s.width_full().max_width(COLUMN).gap(18.0));
    let empty = {
        let session = session.clone();
        Stack::vertical()
            .children((
                Label::new("Ask Lemma about the paper").style(|s| s.semibold().font_size(15.0)),
                Label::new("Select a passage on the page, then ask about it.").style(|s| s.color(theme::muted())),
                Stack::vertical()
                    .children((suggestion(&session, runs::QUESTION), suggestion(&session, runs::REQUEST)))
                    .style(|s| s.gap(6.0).margin_top(8.0).items_start()),
            ))
            .style(move |s| {
                s.width_full().max_width(COLUMN).gap(4.0).apply_if(list.with(|list| !list.is_empty()), |s| s.hide())
            })
    };
    let content = Stack::vertical()
        .children((empty, column))
        .on_event_cont(listener::LayoutChanged, move |_, e| {
            if e.new_box.width() == 0.0 {
                return is_hidden.set(true);
            }
            let is_first = height.get_untracked() == 0.0;
            height.set(e.new_box.height());
            if room.set(e.new_box.width()) | is_hidden.replace(false) && !is_first {
                keep_place(true);
            }
            follow();
        })
        // A mark that hops needs some room above it.
        .style(move |s| s.width_full().items_center().padding_horiz(room.side()).padding_top(TOP).padding_bottom(26.0));
    let placed = rows.clone();
    let scroll = quiet_scroll(Scroll::new(content))
        .on_scroll(move |view| {
            if view.height() == 0.0 {
                return;
            }
            let seen = view.y0 + TOP - messages_top.get_untracked();
            let rows = rows.borrow();
            let at = rows.iter().rev().find(|(_, (y, _))| *y <= seen + 1.0).or(rows.iter().next());
            if let Some((id, (y, height))) = at.filter(|_| !is_moving.get() || at_end.get_untracked()) {
                place.set((*id, (seen - y) / height.max(1.0)));
            }
            // Floem rounds the offset to whole pixels except at the end.
            if (view.y0 - top.get_untracked()).abs() > 1.0 {
                top.set(view.y0);
                if !is_moving.get() {
                    at_end.set(view.y1 >= height.get_untracked() - 8.0);
                }
            } else {
                follow();
            }
        })
        .scroll_to(move || {
            to_answer.track();
            list.with_untracked(|list| !list.is_empty()).then(|| floem::kurbo::Point::new(0.0, target().max(0.0)))
        })
        .scroll_to(move || {
            to_place.track();
            let (id, part) = place.get_untracked();
            let (y, height) = *placed.borrow().get(&id)?;
            Some(floem::kurbo::Point::new(0.0, (messages_top.get_untracked() + y + part * height - TOP).max(0.0)))
        })
        // What is covered cannot be used.
        .style(move |s| s.size_full().set_disabled(enlarged.with(Option::is_some)));
    let cover =
        Stack::vertical().children(move || maybe(enlarged.get().map(|Enlarged(view)| view()))).style(move |s| {
            s.absolute()
                .inset(0.0)
                .size_full()
                .background(theme::conversation())
                .apply_if(enlarged.with(Option::is_none), |s| s.hide())
        });
    Stack::new().children((scroll, cover)).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0))
}

/// A prompt of the script, which goes into the composer.
fn suggestion(session: &Rc<Session>, prompt: &'static str) -> impl IntoView + use<> {
    let conversation = session.conversation.clone();
    button(Some(icon::PENCIL), move || prompt.into(), Emphasis::Plain, || true, move || conversation.suggest(prompt))
}

fn question(prompt: String, passage: Option<runs::Passage>, room: Room) -> Stack {
    let quoted = passage.map(|passage| {
        let soft = Color::WHITE.with_alpha(0.78);
        Stack::vertical()
            .children((
                Label::new(passage.text)
                    .style(move |s| s.color(soft).font_size(theme::chat_size() - 1.5).line_height(1.4).text_wrap()),
                Label::new(passage.place).style(move |s| s.color(soft).font_size(11.5)),
            ))
            .style(|s| {
                s.gap(4.0)
                    .padding_left(10.0)
                    .border_left(2.0)
                    .border_color(Color::WHITE.with_alpha(0.45))
                    .min_width(0.0)
            })
    });
    let content = Stack::vertical()
        .children(maybe(quoted))
        .children(
            Label::new(prompt)
                .label_style(|s| s.selectable(true).selection_color(Color::WHITE.with_alpha(0.28)))
                .style(|s| s.font_size(theme::chat_size()).line_height(20.0 / 14.5).text_wrap()),
        )
        .style(|s| s.gap(8.0).min_width(0.0).padding_horiz(13.0).padding_vert(9.0));
    let bubble = bubble(Side::Researcher, content).style(move |s| s.max_width(room.text(465.0)));
    Stack::horizontal().children(bubble).style(|s| s.width_full().justify_end())
}

/// A row that Lemma answers in: its mark, and one bubble that holds the dots
/// first and then the answer. The row, the mark and the bubble's corner stay
/// where they are. `aside` is shown beside the dots, `below` under the bubble.
pub fn incoming(
    mascot: Mascot,
    room: Room,
    is_waiting: Memo<bool>,
    is_wide: Memo<bool>,
    content: impl IntoView + 'static,
    aside: impl IntoView + 'static,
    below: Option<floem::AnyView>,
) -> Stack {
    Effect::new(move |was: Option<bool>| {
        let waiting = is_waiting.get();
        if was != Some(waiting) {
            mascot.set_waiting(waiting);
        }
        waiting
    });
    let dots = Stack::new().children(mascot::dots()).style(move |s| s.apply_if(!is_waiting.get(), |s| s.hide()));
    let content = Stack::vertical()
        .children(content)
        .style(move |s| s.width_full().min_width(0.0).apply_if(is_waiting.get(), |s| s.hide()));
    let bubble =
        bubble(Side::Lemma, Stack::vertical().children((dots, content)).style(|s| s.min_width(0.0))).style(move |s| {
            let s = s.flex_shrink(1.0);
            match (is_waiting.get(), is_wide.get()) {
                (true, _) => s.flex_shrink(0.0),
                (false, true) => s.flex_grow(1.0).flex_basis(0.0),
                (false, false) => s.max_width(room.text(COLUMN)),
            }
        });
    let aside = Stack::horizontal().children(aside).style(move |s| {
        s.height(LEAST)
            .flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .items_center()
            .padding_left(12.0)
            .apply_if(!is_waiting.get(), |s| s.hide())
    });
    // The mark is 33 wide in a square of 38.
    let mark = Stack::new()
        .children(mascot::view(mascot))
        .style(move |s| s.flex_shrink(0.0).margin_left(-2.5).margin_right(if room.is_narrow() { 7.5 } else { 11.5 }));
    Stack::horizontal()
        .children((mark, bubble, aside))
        .children(maybe(below))
        .style(|s| s.width_full().min_width(0.0).items_start())
}

/// Copies an answer. It lies in the gap below the bubble, and shows for the
/// newest answer and while the pointer or the keyboard is at the row.
fn copy_button(
    is_ready: Memo<bool>,
    is_shown: impl Fn() -> bool + 'static,
    room: Room,
    content: impl Fn() -> String + 'static,
) -> impl IntoView {
    let (copied, focused) = (RwSignal::new(false), RwSignal::new(false));
    let is_shown = Memo::new(move |_| is_ready.get() && (is_shown() || focused.get() || copied.get()));
    let color = move || if is_shown.get() { theme::subtle() } else { Color::TRANSPARENT };
    let button = press_button()
        .children(icon_of(move || if copied.get() { icon::CHECK } else { icon::COPY }, 13.0, color))
        .on_click(move |_| {
            let _ = Clipboard::set_contents(content());
            copied.set(true);
            Timer::after(std::time::Duration::from_secs(2), move || copied.set(false));
        })
        .on_event_cont(listener::FocusGained, move |_, _| focused.set(true))
        .on_event_cont(listener::FocusLost, move |_, _| focused.set(false))
        .semantics(move |node| node.set_label(if copied.get() { "Copied" } else { "Copy the answer" }))
        .style(|s| {
            s.size(24.0, 20.0)
                .items_center()
                .justify_center()
                .border_radius(6.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    let tip = move || if copied.get() { "Copied" } else { "Copy" }.into();
    Stack::new().children(with_live_tip(button, tip)).style(move |s| {
        s.absolute()
            .inset_left(if room.is_narrow() { 51.0 } else { 55.0 })
            .inset_bottom(-21.0)
            .apply_if(!is_ready.get(), |s| s.hide())
    })
}

fn response_view(session: Rc<Session>, response: Rc<Response>, id: usize, room: Room) -> impl IntoView {
    let (run, changes_made) = (response.run, response.changes);
    // The ranges of the changes move with every edit; only whether there are
    // any matters here.
    let edited = Memo::new(move |_| changes_made.with(|set| !set.changes().is_empty()));
    let is_open = Memo::new(move |_| run.with(|run| run.end.is_none()));
    let said = Memo::new(move |_| paragraphs(&run.get(), edited.get()));
    let is_waiting =
        Memo::new(move |_| is_open.get() && said.with(Vec::is_empty) && run.with(|run| run.inspection.is_none()));
    let mascot = Mascot::new();
    // An answer that begins here is greeted. One that was stopped or failed is
    // not, nor one that was there before.
    Effect::new(move |was: Option<bool>| {
        let waiting = is_waiting.get();
        let answers = run.with_untracked(|run| matches!(run.end, None | Some(End::Answered(_) | End::Corrected)));
        if was == Some(true) && !waiting && answers {
            mascot.hop();
        }
        waiting
    });
    let body = Stack::vertical()
        .children(move || {
            said.get().into_iter().map(|p| prose(p, theme::chat_size, theme::reply_text).into_any()).collect::<Vec<_>>()
        })
        .style(move |s| s.width_full().gap(9.0).apply_if(said.with(Vec::is_empty), |s| s.hide()));
    let goal = Stack::vertical()
        .children(move || maybe(run.with(|run| run.inspection.clone()).map(|found| inspection(&found))))
        .style(move |s| s.width_full().apply_if(run.with(|run| run.inspection.is_none()), |s| s.hide()));
    let card = {
        let (session, response) = (session.clone(), response.clone());
        Stack::vertical()
            .children(move || maybe(edited.get().then(|| changes(&session, &response))))
            .style(move |s| s.width_full().apply_if(!edited.get(), |s| s.hide()))
    };
    let has_state = {
        let (conversation, response) = (session.conversation.clone(), response.clone());
        Memo::new(move |_| {
            run.with(|run| match &run.end {
                None => true,
                Some(End::Corrected) => run.check.is_some(),
                Some(End::Interrupted(_) | End::Failed(_)) if !edited.get() => conversation.is_last(&response),
                Some(End::Interrupted(_)) => {
                    matches!(conversation.link_status.get(), Status::Lost | Status::Connecting)
                }
                _ => false,
            })
        })
    };
    let state = {
        let (conversation, response) = (session.conversation.clone(), response.clone());
        Stack::vertical()
            .children(move || {
                let run = run.get();
                match (&run.end, &run.check) {
                    (None, _) => vec![progress_row(&conversation, &response, &run).into_any()],
                    (Some(End::Corrected), Some(check)) => vec![check_row(check).into_any()],
                    (Some(End::Interrupted(_) | End::Failed(_)), _) if !edited.get() => {
                        vec![recovery_row(&conversation, &response).into_any()]
                    }
                    (Some(End::Interrupted(_)), _) => vec![reconnect_button(&conversation).into_any()],
                    _ => Vec::new(),
                }
            })
            .style(move |s| s.width_full().apply_if(!has_state.get(), |s| s.hide()))
    };
    let content = Stack::vertical()
        .children((body, goal, card, state))
        .style(|s| s.width_full().min_width(0.0).gap(6.0).padding_horiz(13.0).padding_vert(9.0));
    let aside = {
        let (conversation, response) = (session.conversation.clone(), response.clone());
        Stack::horizontal()
            .children(move || maybe(is_waiting.get().then(|| progress_row(&conversation, &response, &run.get()))))
            .style(|s| s.width_full().min_width(0.0))
    };
    let is_wide = Memo::new(move |_| edited.get() || is_open.get() || run.with(|run| run.inspection.is_some()));
    let hovered = RwSignal::new(false);
    let conversation = session.conversation.clone();
    let copy = copy_button(
        Memo::new(move |_| !is_open.get()),
        move || hovered.get() || conversation.is_newest(id),
        room,
        move || {
            let mut text = said.get_untracked().iter().map(|p| copied_text(p)).collect::<Vec<_>>().join("\n\n");
            if let Some(found) = run.with_untracked(|run| run.inspection.clone()) {
                text = format!("{text}\n\n{}\n\n{}", where_found(&found), goals_of(&found));
            }
            text
        },
    );
    incoming(mascot, room, is_waiting, is_wide, content, aside, Some(copy.into_any()))
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
}

fn where_found(found: &Inspection) -> String {
    format!("{} · before `{}`", found.place, found.tactic)
}

fn goals_of(found: &Inspection) -> String {
    match found.goals.as_deref() {
        None => "No goal at this position.".into(),
        Some([]) => "No goals remaining.".into(),
        Some(goals) => goals.join("\n\n"),
    }
}

/// A goal as Lean reported it, with the place it was read at.
fn inspection(found: &Inspection) -> impl IntoView + use<> {
    let goals = Label::new(goals_of(found)).style(|s| {
        s.width_full()
            .min_width(0.0)
            .text_wrap()
            .selectable(true)
            .font_family(theme::MONO.to_owned())
            .font_size(13.0 * theme::chat_scale() as f32)
            .line_height(1.55)
            .color(theme::text())
    });
    let place = Stack::horizontal()
        .children((
            file_icon("a.lean"),
            Label::new(found.place.clone()).style(|s| s.medium().flex_shrink(0.0)),
            Label::new(format!("before {}", found.tactic)).style(|s| {
                s.color(theme::subtle())
                    .font_family(theme::MONO.to_owned())
                    .font_size(11.5)
                    .min_width(0.0)
                    .text_ellipsis()
            }),
        ))
        .style(|s| {
            s.width_full()
                .height(32.0)
                .gap(8.0)
                .items_center()
                .padding_horiz(12.0)
                .font_size(12.5)
                .border_bottom(1.0)
                .border_color(theme::border_subtle())
        });
    Stack::vertical()
        .children((
            place,
            Stack::new()
                .children(goals)
                .style(|s| s.width_full().min_width(0.0).padding_horiz(12.0).padding_vert(10.0)),
        ))
        .style(|s| s.width_full().margin_top(4.0).border_radius(10.0).background(theme::plane()).ring(theme::border()))
}

/// What a response says. `edited` tells whether the paper has edits of it.
fn paragraphs(run: &Run, edited: bool) -> Vec<String> {
    let plan = |text: fn(&runs::Plan) -> &String| run.plan.as_ref().map(text).cloned().into_iter().collect::<Vec<_>>();
    let one = |text: &str| vec![text.to_owned()];
    let Some(end) = &run.end else { return plan(|plan| &plan.intent) };
    // How far it got, for a run that did not reach its end.
    let progress = match run.stage {
        _ if edited => "The changes below are in the paper. Whether it compiles with them was not checked.",
        Stage::Sent => "Nothing was changed.",
        Stage::Accepted => "It had read your request. Nothing was changed.",
        Stage::Prepared | Stage::Paused | Stage::Checking => {
            "Its edits were ready but not applied. Nothing was changed."
        }
    };
    match end {
        End::Answered(paragraphs) => paragraphs.clone(),
        End::Corrected => plan(|plan| &plan.done),
        End::Withheld(part) => vec![
            format!(
                "The {} changed while I was working, so I left your text as it is and applied neither edit.",
                part.to_lowercase()
            ),
            "Select the passage again on the current pages if you still want a correction.".to_owned(),
        ],
        End::Unclear => vec![
            "I was interrupted while I saved the edits, and the file has changed since. I cannot tell which text is \
             mine, so I left everything as it is."
                .to_owned(),
            "Read the theorem and its proof before you go on. There is nothing to undo from here.".to_owned(),
        ],
        End::Stopped if edited => {
            one("Stopped. The changes below were already saved, and they are still in the paper.")
        }
        End::Stopped => one("Stopped. Nothing was changed."),
        End::Interrupted(Cause::NeverReceived) => one("Lemma never received this request. Nothing was changed."),
        End::Interrupted(Cause::LemmaEnded) => vec![format!("Lemma ended before it was done. {progress}")],
        End::Interrupted(Cause::WindowLeft) => one(
            "The window closed while I was reading the goal, so the inspection was interrupted. Nothing was changed.",
        ),
        End::Interrupted(Cause::Quit) => vec![format!("You quit eXposition while Lemma was working. {progress}")],
        End::Failed(reason) => one(reason),
    }
}

/// What an open run is doing, with the ways to go on or to stop.
fn progress_row(conversation: &Rc<Conversation>, response: &Rc<Response>, run: &Run) -> impl IntoView + use<> {
    let (hold, stopping) = (conversation.hold, response.stopping);
    let (stage, about_text) = (run.stage, run.passage.is_some());
    let held = move || stage == Stage::Prepared && hold.get() && !stopping.get();
    let doing = move || {
        match stage {
            _ if stopping.get() => "Stopping…",
            Stage::Sent => "Waiting for Lemma to confirm the request…",
            Stage::Accepted if about_text => "Reading the passage…",
            Stage::Accepted => "Reading your question…",
            Stage::Prepared if hold.get() => "2 edits are ready and held. You can keep typing.",
            Stage::Prepared => "Applying 2 edits…",
            Stage::Paused => "2 edits wait for the window that has the paper open.",
            Stage::Checking => "Compiling the paper with the changes…",
        }
        .into()
    };
    let release = conversation.clone();
    let stop = {
        let (conversation, response) = (conversation.clone(), response.clone());
        button(
            Some(icon::SQUARE),
            || "Stop".into(),
            Emphasis::Plain,
            move || !stopping.get(),
            move || conversation.stop(&response),
        )
    };
    Stack::horizontal()
        .children((
            icon_of(move || if held() { icon::PAUSE } else { icon::LOADER }, 14.0, theme::subtle),
            text(doing).style(|s| s.color(theme::muted()).font_size(13.0).min_width(0.0).text_wrap()),
            spacer(),
        ))
        .children(move || {
            let conversation = release.clone();
            maybe(held().then(|| {
                button(
                    Some(icon::PLAY),
                    || "Release edits".into(),
                    Emphasis::Plain,
                    || true,
                    move || conversation.set_hold(false),
                )
            }))
        })
        .children(stop)
        .style(|s| s.width_full().gap(8.0).min_height(28.0).items_center())
}

fn check_row(check: &Check) -> impl IntoView + use<> {
    let (svg, tone, text): (_, fn() -> Tone, _) = match check {
        Check::Built => (icon::CIRCLE_CHECK, theme::success, "The paper compiled with the changes.".to_owned()),
        Check::Failed(errors) => {
            let first = errors.first().map(|error| format!(" {}", error.message)).unwrap_or_default();
            (icon::CIRCLE_X, theme::warning, format!("The paper as it is saved does not compile.{first}"))
        }
        Check::Skipped(reason) => (icon::WARNING, theme::warning, format!("Not compiled. {reason}")),
    };
    Stack::horizontal()
        .children((
            icon(svg, 14.0, move || tone().text),
            Label::new(text).style(|s| s.color(theme::muted()).font_size(13.0).min_width(0.0).text_wrap()),
        ))
        .style(|s| s.width_full().gap(8.0).min_height(28.0).items_center())
}

/// The ways on from a run that did nothing. Both are the researcher's choice.
fn recovery_row(conversation: &Rc<Conversation>, response: &Rc<Response>) -> impl IntoView + use<> {
    let busy = conversation.busy;
    let (again, asked) = (conversation.clone(), response.clone());
    let last = {
        let (conversation, response) = (conversation.clone(), response.clone());
        Memo::new(move |_| conversation.is_last(&response))
    };
    Stack::horizontal()
        .children((
            reconnect_button(conversation),
            button(
                Some(icon::REFRESH),
                || "Try again".into(),
                Emphasis::Plain,
                move || !busy.get(),
                move || again.retry(&asked),
            ),
        ))
        .style(move |s| s.width_full().gap(8.0).min_height(28.0).items_center().apply_if(!last.get(), |s| s.hide()))
}

/// Shown after Lemma was lost, until it is there again.
fn reconnect_button(conversation: &Rc<Conversation>) -> impl IntoView + use<> {
    let status = conversation.link_status;
    let conversation = conversation.clone();
    let label = move || if status.get() == Status::Connecting { "Reconnecting…" } else { "Reconnect" }.into();
    let button = button(
        Some(icon::PLAY),
        label,
        Emphasis::Plain,
        move || status.get() == Status::Lost,
        move || conversation.reconnect(),
    );
    let tip = "Start Lemma again. Your request is not sent again.";
    Stack::horizontal()
        .children(with_tip(button, tip))
        .style(move |s| s.apply_if(!matches!(status.get(), Status::Lost | Status::Connecting), |s| s.hide()))
}

/// The edits of a response and the way back from them.
fn changes(session: &Rc<Session>, response: &Rc<Response>) -> impl IntoView + use<> {
    let set = response.changes;
    // Which changes stand, without the ranges, which move with every edit.
    let states = Memo::new(move |_| set.with(|set| set.changes().iter().map(|c| c.state).collect::<Vec<_>>()));
    let count = move |state: ChangeState| states.with(|states| states.iter().filter(|s| **s == state).count());
    let label = move || {
        let (applied, undone, edited) =
            (count(ChangeState::Applied), count(ChangeState::Undone), count(ChangeState::Edited));
        match (applied, undone, edited) {
            (0, _, 0) => "Changes undone",
            (0, ..) => "Nothing left to undo",
            (_, 0, 0) => "Undo changes",
            _ => "Undo remaining changes",
        }
        .to_owned()
    };
    let undo = {
        let (session, response) = (session.clone(), response.clone());
        let stands = move || count(ChangeState::Applied) > 0;
        let color = move || if stands() { theme::text() } else { theme::subtle() };
        press_button()
            .children((icon_of(move || if stands() { icon::UNDO } else { icon::CHECK }, 14.0, color), text(label)))
            // Always answers a click. With nothing left, it writes nothing.
            .on_click(move |_| session.conversation.undo_remaining(&response))
            .semantics(move |node| node.set_label(label()))
            .style(move |s| {
                s.height(28.0)
                    .gap(6.0)
                    .padding_horiz(10.0)
                    .items_center()
                    .flex_shrink(0.0)
                    .border_radius(7.0)
                    .font_size(12.5)
                    .medium()
                    .color(color())
                    .focus_ring()
                    .apply_if(stands(), |s| {
                        s.background(theme::raised())
                            .ring(theme::border_strong().with_alpha(0.55))
                            .hover(|s| s.background(theme::hover()))
                            .active(|s| s.background(theme::active()))
                    })
            })
    };
    let list = set.with_untracked(|set| set.changes().to_vec());
    let title = format!("{} edits in {}", list.len(), session.paper.name());
    let rows: Vec<_> = list
        .iter()
        .enumerate()
        .map(|(index, change)| {
            change_row(session, response, index, change, Memo::new(move |_| states.with(|s| s[index])))
        })
        .collect();
    Stack::vertical()
        .children(
            Stack::horizontal()
                .children((Label::new(title).style(|s| s.semibold().font_size(13.0)), spacer(), undo))
                .style(|s| s.width_full().items_center().padding_left(12.0).padding_right(6.0).height(40.0)),
        )
        .children(rows)
        .style(|s| s.width_full().margin_top(6.0).border_radius(10.0).background(theme::plane()).ring(theme::border()))
}

fn change_row(
    session: &Rc<Session>,
    response: &Rc<Response>,
    index: usize,
    change: &AppliedChange,
    state: Memo<ChangeState>,
) -> impl IntoView + use<> {
    let set = response.changes;
    let open = RwSignal::new(false);
    let session = session.clone();
    let paper = session.paper.clone();
    let place = text(move || {
        paper.revision.track();
        set.with(|set| paper.lines(&set.changes()[index].range))
    });
    let name = change.label.clone();
    let link = press_button()
        .children((
            Label::new(name.clone()).style(|s| s.medium().color(theme::text())),
            place.style(|s| s.color(theme::subtle())),
        ))
        .on_click(move |_| {
            let range = set.with_untracked(|set| set.changes()[index].range.clone());
            session.reveal(range, session.paper.revision.get_untracked());
        })
        .accessible_label(format!("Show {} in the source", name.to_lowercase()))
        .style(|s| {
            s.gap(8.0)
                .items_center()
                .padding_horiz(6.0)
                .padding_vert(3.0)
                .border_radius(4.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    let status = chip(
        move || match state.get() {
            ChangeState::Applied => icon::CHECK,
            ChangeState::Undone => icon::UNDO,
            ChangeState::Edited => icon::PENCIL,
        },
        move || {
            match state.get() {
                ChangeState::Applied => "Applied",
                ChangeState::Undone => "Undone",
                ChangeState::Edited => "Edited since",
            }
            .into()
        },
        move || match state.get() {
            ChangeState::Applied => theme::success(),
            ChangeState::Undone => theme::neutral(),
            ChangeState::Edited => theme::info(),
        },
    );
    let toggle = press_button()
        .children(icon_of(
            move || if open.get() { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT },
            14.0,
            theme::muted,
        ))
        .on_click(move |_| open.update(|open| *open = !*open))
        .accessible_label(format!("Compare {}", name.to_lowercase()))
        .style(|s| {
            s.size(22.0, 22.0)
                .items_center()
                .justify_center()
                .border_radius(4.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    let kept = text(|| "You edited this passage afterwards, so your version stays.".into()).style(move |s| {
        s.width_full()
            .min_width(0.0)
            .text_wrap()
            .color(theme::muted())
            .font_size(12.0)
            .padding_left(32.0)
            .apply_if(state.get() != ChangeState::Edited, |s| s.hide())
    });
    let (removed, added) = compare(&change.before, &change.after);
    Stack::vertical()
        .children((
            Stack::horizontal()
                .children((toggle, link, spacer(), status))
                .style(|s| s.width_full().gap(4.0).items_center().font_size(13.0)),
            kept,
            Stack::vertical()
                .children((diff_side("−", removed, theme::danger), diff_side("+", added, theme::success)))
                .style(move |s| s.width_full().margin_bottom(4.0).apply_if(!open.get(), |s| s.hide())),
        ))
        .style(|s| {
            s.width_full()
                .gap(6.0)
                .padding_left(8.0)
                .padding_right(8.0)
                .padding_vert(6.0)
                .border_top(1.0)
                .border_color(theme::border_subtle())
        })
}

/// A stretch of text and whether the other side has it too.
type Stretch = (String, bool);

fn diff_side(sign: &'static str, runs: Vec<Stretch>, tone: fn() -> Tone) -> impl IntoView + use<> {
    let family = theme::families(theme::MONO);
    let set = move || {
        let plain = Attrs::new().family(&family).font_size(12.0).color(theme::muted()).line_height(1.5.into());
        let mut attrs = AttrsList::new(plain.clone());
        let mut text = String::new();
        for (run, shared) in &runs {
            let start = text.len();
            text.push_str(run);
            if !shared {
                attrs.add_span(start..text.len(), plain.clone().color(tone().text));
            }
        }
        (text, attrs)
    };
    Stack::horizontal()
        .children((
            Label::new(sign).style(move |s| {
                s.color(tone().text)
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.0)
                    .line_height(1.5)
                    .width(16.0)
                    .flex_shrink(0.0)
            }),
            RichText::new(set).style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).text_wrap()),
        ))
        .style(move |s| s.width_full().items_start().padding_horiz(8.0).padding_vert(5.0).background(tone().plane))
}

/// Both texts word by word, marking what they share.
fn compare(before: &str, after: &str) -> (Vec<Stretch>, Vec<Stretch>) {
    let a: Vec<&str> = before.split_whitespace().collect();
    let b: Vec<&str> = after.split_whitespace().collect();
    // Length of the longest common run of words from each pair of positions.
    let mut common = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i][j] = if a[i] == b[j] { common[i + 1][j + 1] + 1 } else { common[i + 1][j].max(common[i][j + 1]) };
        }
    }
    let (mut left, mut right): (Vec<Stretch>, Vec<Stretch>) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            push(&mut left, a[i], true);
            push(&mut right, b[j], true);
            i += 1;
            j += 1;
        } else if j == b.len() || (i < a.len() && common[i + 1][j] >= common[i][j + 1]) {
            push(&mut left, a[i], false);
            i += 1;
        } else {
            push(&mut right, b[j], false);
            j += 1;
        }
    }
    (left, right)
}

fn push(runs: &mut Vec<Stretch>, word: &str, shared: bool) {
    let space = !runs.is_empty();
    match runs.last_mut() {
        Some((run, last)) if *last == shared => {
            run.push(' ');
            run.push_str(word);
        }
        _ => {
            if space && let Some((run, _)) = runs.last_mut() {
                run.push(' ');
            }
            runs.push((word.to_owned(), shared));
        }
    }
}

fn composer(session: &Rc<Session>) -> impl IntoView + use<> {
    let conversation = session.conversation.clone();
    // Below a Lean file the answer needs the room more.
    let (panes, main) = (session.panes, session.source.file.number);
    let small = Memo::new(move |_| !panes.is_lemma_expanded() && !panes.is_in_front(main));
    let (attached, refused) = (conversation.attached, conversation.refused);
    let busy = conversation.busy;
    let keys = KeypressMap::default();
    let send = session.clone();
    // As large as the messages, of which this will be one.
    let size = Memo::new(|_| (14.0 * theme::chat_scale()).round());
    let styling = move || {
        let mut styling = SimpleStyling::builder();
        styling.font_family(theme::families(theme::SANS)).font_size(size.get() as usize).line_height(1.5);
        styling.build()
    };
    let editor = TextEditor::with_key_handler("", move |editor, pressed: &KeypressKey| {
        if pressed.key == Key::Named(NamedKey::Enter) && !pressed.modifiers.shift() {
            send.send();
            return CommandExecuted::Yes;
        }
        keys.handle_keypress(editor, pressed)
    })
    .use_doc(conversation.draft.clone())
    .styling(Effect::untrack(styling))
    .placeholder("Ask Lemma…")
    .editor_style(|s| {
        s.hide_gutter(true)
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_color(theme::text())
            .selection_color(theme::selection())
            .placeholder_color(theme::subtle())
            .current_line_color(Color::TRANSPARENT)
            .scroll_beyond_last_line(false)
    });
    let ed = editor.editor().clone();
    conversation.composer.replace(Some(ed.clone()));
    let styled = ed.clone();
    Effect::new(move |was: Option<()>| {
        let styling = styling();
        if was.is_some() {
            Effect::untrack(|| styled.update_styling(Rc::new(styling)));
        }
    });
    let draft = conversation.draft.clone();
    let rows = {
        use floem::views::editor::text::Document;
        let draft = draft.clone();
        Memo::new(move |_| {
            draft.cache_rev().track();
            ed.viewport.track();
            ed.last_vline().get() + 1
        })
    };
    let has_text = {
        use floem::views::editor::text::Document;
        Memo::new(move |_| {
            draft.cache_rev().track();
            !draft.text().is_empty()
        })
    };
    let focused = RwSignal::new(false);
    let field = keep_caret(editor)
        .accessible_label("Message to Lemma")
        // An Enter that is still held from what opened this pane sends nothing.
        .on_event_with_config(listener::KeyDown, EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET }, |_, e| {
            let sends = e.event.key == Key::Named(NamedKey::Enter) && !e.event.modifiers.shift();
            if sends && e.event.repeat { EventPropagation::Stop } else { EventPropagation::Continue }
        })
        .style(move |s| {
            let rows = rows.get().clamp(if small.get() { 1 } else { 2 }, 7);
            s.width_full().height(rows as f64 * (1.5 * size.get()).round()).color(theme::text())
        });
    let context = {
        let conversation = conversation.clone();
        let paper = session.paper.clone();
        Stack::horizontal()
            .children(move || {
                if let Some(reason) = refused.get() {
                    return vec![
                        Stack::horizontal()
                            .children((
                                icon(icon::INFO, 14.0, theme::subtle),
                                Label::new(reason).style(|s| s.color(theme::muted()).min_width(0.0).text_ellipsis()),
                                icon_button(icon::X, "Dismiss", move || refused.set(None)),
                            ))
                            .style(|s| {
                                s.gap(7.0).height(28.0).min_width(0.0).padding_left(8.0).items_center().font_size(12.5)
                            }),
                    ];
                }
                let Some(passage) = attached.get() else { return Vec::new() };
                paper.revision.track();
                let place = conversation.place(&passage);
                vec![
                    Stack::horizontal()
                        .children((
                            icon(icon::TEXT_SELECT, 14.0, theme::accent_text),
                            Label::new(place).style(|s| s.medium().flex_shrink(0.0)),
                            Label::new(passage.text).style(|s| s.color(theme::muted()).min_width(0.0).text_ellipsis()),
                            icon_button(icon::X, "Remove the passage", move || attached.set(None)),
                        ))
                        .style(|s| {
                            s.gap(7.0)
                                .height(28.0)
                                .min_width(0.0)
                                .max_width_full()
                                .padding_left(8.0)
                                .items_center()
                                .border_radius(7.0)
                                .font_size(12.5)
                                .background(theme::accent_subtle())
                        }),
                ]
            })
            .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0))
    };
    let send = session.clone();
    let send = button(
        Some(icon::ARROW_UP),
        || "Send".into(),
        Emphasis::Primary,
        move || has_text.get() && !busy.get(),
        move || {
            send.send();
            send.conversation.focus_composer();
        },
    );
    let field = field
        .on_event_cont(listener::FocusGained, move |_, _| focused.set(true))
        .on_event_cont(listener::FocusLost, move |_, _| focused.set(false));
    let sheet = Stack::vertical()
        .children((
            field,
            Stack::horizontal().children((context, send)).style(|s| s.width_full().items_center().gap(8.0)),
        ))
        .style(move |s| {
            s.width_full()
                .max_width(COLUMN + 40.0)
                .gap(8.0)
                .padding_horiz(12.0)
                .padding_top(10.0)
                .padding_bottom(8.0)
                .border_radius(14.0)
                .background(theme::raised())
                .ring(if focused.get() { theme::focus() } else { theme::border() })
                .floating()
        });
    Stack::vertical()
        .children((
            sheet,
            Stack::horizontal()
                .children((
                    spacer(),
                    Label::new("Enter to send · Shift+Enter for a new line")
                        .style(|s| s.color(theme::subtle()).font_size(11.5)),
                ))
                .style(move |s| {
                    let s = s.width_full().max_width(COLUMN + 40.0).padding_horiz(4.0);
                    s.apply_if(small.get(), |s| s.hide())
                }),
        ))
        .style(|s| s.width_full().flex_shrink(0.0).items_center().gap(6.0).padding_horiz(12.0).padding_bottom(8.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comparison_marks_only_what_differs() {
        let (removed, added) = compare("on a nonempty\nmetric space", "on a nonempty compact metric space");
        assert_eq!(removed, [("on a nonempty metric space".to_owned(), true)]);
        assert_eq!(
            added,
            [("on a nonempty ".to_owned(), true), ("compact ".to_owned(), false), ("metric space".to_owned(), true)]
        );
    }
}
