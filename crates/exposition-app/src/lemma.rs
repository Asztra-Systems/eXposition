//! The conversation with Lemma as it is shown: questions, responses with
//! their edits, and the composer.

use std::rc::Rc;

use exposition_workspace::changes::{AppliedChange, ChangeState};
use exposition_workspace::runs::{self, Cause, Check, End, Inspection, Run, Stage};
use floem::Clipboard;
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::text::{Attrs, AttrsList};
use floem::views::editor::command::CommandExecuted;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{SimpleStyling, WrapMethod};

use crate::conversation::{Conversation, Message, Response};
use crate::link::Status;
use crate::session::{Panes, Session};
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, chip, file_icon, icon, icon_button, icon_button_of, icon_of, keep_caret, maybe, press_button,
    prose, quiet_scroll, spacer, text, with_tip,
};

const COLUMN: f64 = 760.0;
/// The pause control is for rehearsing the demo.
const DEVELOPMENT: bool = cfg!(debug_assertions);

pub fn view(session: Rc<Session>) -> impl IntoView {
    let panes = session.panes;
    let content = Stack::vertical().children((messages(&session), composer(&session))).style(move |s| {
        let s = s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0);
        s.apply_if(is_folded(panes), |s| s.hide())
    });
    Stack::vertical().children((header(&session), content)).style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

/// Below a Lean file or a reference only Lemma's header is there until it is
/// opened.
pub fn is_folded(panes: Panes) -> bool {
    panes.source.get() && panes.front.with(Option::is_some) && !panes.dock.get()
}

fn header(session: &Rc<Session>) -> impl IntoView + use<> {
    let panes = session.panes;
    let open = panes.source;
    let conversation = session.conversation.clone();
    let folding = session.conversation.clone();
    let busy = session.conversation.busy;
    let working = Label::new("Working…").style(move |s| {
        let s = s.color(theme::SUBTLE).font_size(12.0);
        s.apply_if(!busy.get() || !is_folded(panes), |s| s.hide())
    });
    let fold = Stack::new()
        .children(icon_button_of(
            move || if panes.dock.get() { icon::CHEVRON_DOWN } else { icon::CHEVRON_UP },
            "Show or fold the conversation (Ctrl+J)",
            move || {
                panes.dock.update(|open| *open = !*open);
                if panes.dock.get_untracked() {
                    folding.focus_composer();
                }
            },
        ))
        .style(move |s| s.apply_if(!open.get() || panes.front.with(Option::is_none), |s| s.hide()));
    let hold = conversation.hold;
    let pill =
        Stack::horizontal().children((icon(icon::BOT, 14.0, || theme::ACCENT_TEXT), Label::new("Lemma"))).style(|s| {
            s.height(26.0)
                .gap(6.0)
                .padding_horiz(10.0)
                .items_center()
                .border_radius(7.0)
                .background(theme::ACCENT_STRONG)
                .color(theme::ACCENT_TEXT)
                .font_size(12.5)
                .medium()
        });
    // The pane may be too narrow for every label.
    let roomy = RwSignal::new(true);
    let hold_control = DEVELOPMENT.then(|| {
        let toggle = press_button()
            .children((
                icon(icon::PAUSE, 14.0, move || if hold.get() { theme::WARNING.text } else { theme::SUBTLE }),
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
                    .color(if hold.get() { theme::WARNING.text } else { theme::MUTED })
                    .apply_if(hold.get(), |s| s.background(theme::WARNING.plane))
                    .hover(|s| s.background(if hold.get() { theme::WARNING.border } else { theme::HOVER }))
                    .focus_ring()
            });
        with_tip(toggle, "Hold edits (development only): keep prepared edits waiting")
    });
    Stack::horizontal()
        .children((
            pill,
            Label::new("Scripted demo").style(|s| s.color(theme::WARNING.text).font_size(12.0).medium()),
            working,
            spacer(),
        ))
        .children(maybe(hold_control))
        .children(fold)
        .children(move || {
            if open.get() {
                icon_button(icon::MAXIMIZE, "Expand Lemma (Ctrl+E)", move || open.set(false)).into_any()
            } else {
                button(Some(icon::CODE), || "Show source".into(), Emphasis::Quiet, || true, move || open.set(true))
                    .into_any()
            }
        })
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
    let list = conversation.messages;
    // The newest message stays in view until the researcher scrolls away.
    let to_end = Trigger::new();
    let at_end = RwSignal::new(true);
    let (height, top) = (RwSignal::new(0.0), RwSignal::new(0.0));
    Effect::new(move |_| {
        list.track();
        at_end.set(true);
        to_end.notify();
    });
    let shown = session.clone();
    let column = Stack::vertical()
        .keyed_children(
            move || list.get(),
            |(id, _)| *id,
            move |(_, message)| match message {
                Message::Question { prompt, passage } => question(prompt, passage).into_any(),
                Message::Response(response) => response_view(shown.clone(), response).into_any(),
            },
        )
        .style(|s| s.width_full().max_width(COLUMN).gap(16.0));
    let empty = {
        let session = session.clone();
        Stack::vertical()
            .children((
                Label::new("Ask Lemma about the paper").style(|s| s.semibold().font_size(15.0)),
                Label::new("Select a passage on the page, then ask about it.").style(|s| s.color(theme::MUTED)),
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
            height.set(e.new_box.height());
            if at_end.get_untracked() {
                to_end.notify();
            }
        })
        .style(|s| s.width_full().items_center().padding_horiz(16.0).padding_top(12.0).padding_bottom(20.0));
    quiet_scroll(Scroll::new(content))
        .on_scroll(move |view| {
            // Floem rounds the offset to whole pixels except at the end.
            if (view.y0 - top.get_untracked()).abs() > 1.0 {
                top.set(view.y0);
                at_end.set(view.y1 >= height.get_untracked() - 8.0);
            } else if at_end.get_untracked() {
                to_end.notify();
            }
        })
        .scroll_to(move || {
            to_end.track();
            list.with_untracked(|list| !list.is_empty()).then_some(floem::kurbo::Point::new(0.0, 1e7))
        })
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0))
}

/// A prompt of the script, which goes into the composer.
fn suggestion(session: &Rc<Session>, prompt: &'static str) -> impl IntoView + use<> {
    let conversation = session.conversation.clone();
    button(Some(icon::PENCIL), move || prompt.into(), Emphasis::Plain, || true, move || conversation.suggest(prompt))
}

fn question(prompt: String, passage: Option<runs::Passage>) -> impl IntoView {
    let quoted = passage.map(|passage| {
        Stack::vertical()
            .children((
                Label::new(passage.text).style(|s| s.color(theme::MUTED).font_size(13.0).line_height(1.45).text_wrap()),
                Label::new(passage.place).style(|s| s.color(theme::SUBTLE).font_size(11.5)),
            ))
            .style(|s| {
                s.gap(4.0)
                    .padding_left(10.0)
                    .border_left(2.0)
                    .border_color(theme::ACCENT_LINE.with_alpha(0.7))
                    .min_width(0.0)
            })
    });
    Stack::vertical()
        .children((
            Label::new("You").style(|s| s.color(theme::MUTED).font_size(12.0).medium().margin_right(2.0)),
            Stack::vertical()
                .children(maybe(quoted))
                .children(Label::new(prompt).style(|s| s.font_size(14.0).line_height(1.5).text_wrap().selectable(true)))
                .style(|s| {
                    s.gap(8.0)
                        .max_width(82.pct())
                        .min_width(0.0)
                        .padding_horiz(14.0)
                        .padding_vert(10.0)
                        .border_radius(14.0)
                        .background(theme::ACTIVE)
                }),
        ))
        .style(|s| s.width_full().items_end().gap(6.0))
}

fn response_view(session: Rc<Session>, response: Rc<Response>) -> impl IntoView {
    let (run, changes_made) = (response.run, response.changes);
    // The ranges of the changes move with every edit; only whether there are
    // any matters here.
    let edited = Memo::new(move |_| changes_made.with(|set| !set.changes().is_empty()));
    let copied = RwSignal::new(false);
    let head = Stack::horizontal()
        .children((
            Label::new("Lemma").style(|s| s.color(theme::MUTED).font_size(12.0).medium()),
            spacer(),
            button(
                Some(icon::COPY),
                move || if copied.get() { "Copied" } else { "Copy" }.into(),
                Emphasis::Quiet,
                move || run.with(|run| run.end.is_some()),
                move || {
                    let run = run.get_untracked();
                    let mut text = paragraphs(&run, edited.get_untracked()).join("\n\n");
                    if let Some(found) = &run.inspection {
                        text = format!("{text}\n\n{}\n\n{}", where_found(found), goals_of(found));
                    }
                    let _ = Clipboard::set_contents(text.replace('$', ""));
                    copied.set(true);
                    Timer::after(std::time::Duration::from_secs(2), move || copied.set(false));
                },
            ),
        ))
        .style(|s| s.width_full().height(28.0).items_center());
    let body = {
        Stack::vertical()
            .children(move || {
                let text = paragraphs(&run.get(), edited.get());
                text.into_iter().map(|p| prose(&p, 14.0, theme::TEXT).into_any()).collect::<Vec<_>>()
            })
            .style(move |s| {
                let empty = paragraphs(&run.get(), edited.get()).is_empty();
                s.width_full().gap(10.0).apply_if(empty, |s| s.hide())
            })
    };
    let goal = Stack::vertical()
        .children(move || maybe(run.with(|run| run.inspection.clone()).map(|found| inspection(&found))))
        .style(move |s| s.width_full().apply_if(run.with(|run| run.inspection.is_none()), |s| s.hide()));
    let card = {
        let (session, response) = (session.clone(), response.clone());
        Stack::vertical()
            .children(move || maybe(edited.get().then(|| changes(&session, &response))))
            .style(move |s| s.width_full().apply_if(!edited.get(), |s| s.hide()))
    };
    let state = {
        let conversation = session.conversation.clone();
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
            .style(|s| s.width_full())
    };
    Stack::vertical().children((head, body, goal, card, state)).style(|s| {
        s.width_full()
            .gap(6.0)
            .padding_horiz(14.0)
            .padding_top(6.0)
            .padding_bottom(14.0)
            .border_radius(10.0)
            .background(theme::SURFACE)
            .ring(theme::BORDER_SUBTLE)
    })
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
    let mono = |text: String, size: f32, color: Color| {
        Label::new(text).style(move |s| {
            s.width_full()
                .min_width(0.0)
                .text_wrap()
                .selectable(true)
                .font_family(theme::MONO.to_owned())
                .font_size(size)
                .line_height(1.55)
                .color(color)
        })
    };
    let place = Stack::horizontal()
        .children((
            file_icon("a.lean"),
            Label::new(found.place.clone()).style(|s| s.medium().flex_shrink(0.0)),
            Label::new(format!("before {}", found.tactic)).style(|s| {
                s.color(theme::SUBTLE)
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
                .border_color(theme::BORDER_SUBTLE)
        });
    Stack::vertical()
        .children((
            place,
            Stack::new()
                .children(mono(goals_of(found), 13.0, theme::TEXT))
                .style(|s| s.width_full().min_width(0.0).padding_horiz(12.0).padding_vert(10.0)),
        ))
        .style(|s| s.width_full().margin_top(4.0).border_radius(10.0).background(theme::PLANE).ring(theme::BORDER))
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
            icon_of(move || if held() { icon::PAUSE } else { icon::LOADER }, 14.0, || theme::SUBTLE),
            text(doing).style(|s| s.color(theme::MUTED).font_size(13.0).min_width(0.0).text_ellipsis()),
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
    let (svg, tone, text) = match check {
        Check::Built => (icon::CIRCLE_CHECK, theme::SUCCESS, "The paper compiled with the changes.".to_owned()),
        Check::Failed(errors) => {
            let first = errors.first().map(|error| format!(" {}", error.message)).unwrap_or_default();
            (icon::CIRCLE_X, theme::WARNING, format!("The paper as it is saved does not compile.{first}"))
        }
        Check::Skipped(reason) => (icon::WARNING, theme::WARNING, format!("Not compiled. {reason}")),
    };
    Stack::horizontal()
        .children((
            icon(svg, 14.0, move || tone.text),
            Label::new(text).style(|s| s.color(theme::MUTED).font_size(13.0).min_width(0.0).text_wrap()),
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
        let color = move || if stands() { theme::TEXT } else { theme::SUBTLE };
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
                        s.background(theme::RAISED)
                            .ring(theme::BORDER_STRONG.with_alpha(0.55))
                            .hover(|s| s.background(theme::HOVER))
                            .active(|s| s.background(theme::ACTIVE))
                    })
            })
    };
    let list = set.with_untracked(|set| set.changes().to_vec());
    let title = format!("{} edits in {}", list.len(), session.paper.name);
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
        .style(|s| s.width_full().margin_top(6.0).border_radius(10.0).background(theme::PLANE).ring(theme::BORDER))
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
            Label::new(name.clone()).style(|s| s.medium().color(theme::TEXT)),
            place.style(|s| s.color(theme::SUBTLE)),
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
                .hover(|s| s.background(theme::HOVER))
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
            ChangeState::Applied => theme::SUCCESS,
            ChangeState::Undone => theme::NEUTRAL,
            ChangeState::Edited => theme::INFO,
        },
    );
    let toggle = press_button()
        .children(icon_of(
            move || if open.get() { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT },
            14.0,
            || theme::MUTED,
        ))
        .on_click(move |_| open.update(|open| *open = !*open))
        .accessible_label(format!("Compare {}", name.to_lowercase()))
        .style(|s| {
            s.size(22.0, 22.0)
                .items_center()
                .justify_center()
                .border_radius(4.0)
                .hover(|s| s.background(theme::HOVER))
                .focus_ring()
        });
    let kept = text(|| "You edited this passage afterwards, so your version stays.".into()).style(move |s| {
        s.width_full()
            .min_width(0.0)
            .text_wrap()
            .color(theme::MUTED)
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
                .children((diff_side("−", removed, theme::DANGER), diff_side("+", added, theme::SUCCESS)))
                .style(move |s| s.width_full().margin_bottom(4.0).apply_if(!open.get(), |s| s.hide())),
        ))
        .style(|s| {
            s.width_full()
                .gap(6.0)
                .padding_left(8.0)
                .padding_right(8.0)
                .padding_vert(6.0)
                .border_top(1.0)
                .border_color(theme::BORDER_SUBTLE)
        })
}

/// A stretch of text and whether the other side has it too.
type Stretch = (String, bool);

fn diff_side(sign: &'static str, runs: Vec<Stretch>, tone: theme::Tone) -> impl IntoView + use<> {
    let family = theme::families(theme::MONO);
    let plain = Attrs::new().family(&family).font_size(12.0).color(theme::MUTED).line_height(1.5.into());
    let mut attrs = AttrsList::new(plain.clone());
    let mut text = String::new();
    for (run, shared) in runs {
        let start = text.len();
        text.push_str(&run);
        if !shared {
            attrs.add_span(start..text.len(), plain.clone().color(tone.text));
        }
    }
    Stack::horizontal()
        .children((
            Label::new(sign).style(move |s| {
                s.color(tone.text)
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.0)
                    .line_height(1.5)
                    .width(16.0)
                    .flex_shrink(0.0)
            }),
            RichText::new(move || (text.clone(), attrs.clone()))
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).text_wrap()),
        ))
        .style(move |s| s.width_full().items_start().padding_horiz(8.0).padding_vert(5.0).background(tone.plane))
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
    let panes = session.panes;
    let small = Memo::new(move |_| panes.source.get() && panes.front.with(Option::is_some));
    let attached = conversation.attached;
    let busy = conversation.busy;
    let keys = KeypressMap::default();
    let send = session.clone();
    let mut styling = SimpleStyling::builder();
    styling.font_family(theme::families(theme::SANS)).font_size(14).line_height(1.5);
    let editor = TextEditor::with_key_handler("", move |editor, pressed: &KeypressKey| {
        if pressed.key == Key::Named(NamedKey::Enter) && !pressed.modifiers.shift() {
            send.send();
            return CommandExecuted::Yes;
        }
        keys.handle_keypress(editor, pressed)
    })
    .use_doc(conversation.draft.clone())
    .styling(styling.build())
    .placeholder("Ask Lemma…")
    .editor_style(|s| {
        s.hide_gutter(true)
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_color(theme::TEXT)
            .selection_color(theme::SELECTION)
            .placeholder_color(theme::SUBTLE)
            .current_line_color(Color::TRANSPARENT)
            .scroll_beyond_last_line(false)
    });
    let ed = editor.editor().clone();
    conversation.composer.replace(Some(ed.clone()));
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
    let field = keep_caret(editor).accessible_label("Message to Lemma").style(move |s| {
        s.width_full().height(rows.get().clamp(if small.get() { 1 } else { 2 }, 7) as f64 * 21.0).color(theme::TEXT)
    });
    let context = {
        let conversation = conversation.clone();
        let paper = session.paper.clone();
        Stack::horizontal()
            .children(move || {
                let Some(passage) = attached.get() else { return Vec::new() };
                paper.revision.track();
                let place = conversation.place(&passage);
                vec![
                    Stack::horizontal()
                        .children((
                            icon(icon::TEXT_SELECT, 14.0, || theme::ACCENT_TEXT),
                            Label::new(place).style(|s| s.medium().flex_shrink(0.0)),
                            Label::new(passage.text).style(|s| s.color(theme::MUTED).min_width(0.0).text_ellipsis()),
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
                                .background(theme::ACCENT_SUBTLE)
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
                .max_width(COLUMN + 20.0)
                .gap(8.0)
                .padding_horiz(12.0)
                .padding_top(10.0)
                .padding_bottom(8.0)
                .border_radius(14.0)
                .background(theme::RAISED)
                .ring(if focused.get() { theme::FOCUS } else { theme::BORDER })
                .floating()
        });
    Stack::vertical()
        .children((
            sheet,
            Stack::horizontal()
                .children((
                    spacer(),
                    Label::new("Enter to send · Shift+Enter for a new line")
                        .style(|s| s.color(theme::SUBTLE).font_size(11.5)),
                ))
                .style(move |s| {
                    let s = s.width_full().max_width(COLUMN + 20.0).padding_horiz(4.0);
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
