//! One question and what has come of it: the words, what was done on the way, what
//! waits for the researcher, and how it ended.
//!
//! While Lemma works, one quiet line says at what. Afterwards that line says what it
//! was all about, and opens to the details. What a model says, what a program printed
//! and what a check has accepted are never mixed up.

use std::cell::RefCell;
use std::rc::Rc;

use exposition_workspace::lemma::Engine;
use exposition_workspace::lemma::said::{Approval, Count, Deed, Did, Exchange, Limits, Part, Stands, Wants, bytes};
use floem::AnyView;
use floem::Clipboard;
use floem::kurbo::Rect;
use floem::prelude::*;
use serde_json::Value;

use crate::assistant::choices::{Leave, Web, amount};
use crate::assistant::thread::{Asked, Notice, Thread};
use crate::assistant::{Assistant, Enlarged, can_resume};
use crate::bubble::{LEAST, Side, bubble};
use crate::edits::{self, comparison, plane};
use crate::evidence;
use crate::mascot::{self, Mascot};
use crate::menu::{Menu, menu_button};
use crate::reply::Room;
use crate::shell::Shell;
use crate::theme::{self, StyleExt, Tone};
use crate::widgets::{Emphasis, button, file_icon, icon, icon_of, maybe, press_button, spacer, text, with_live_tip};
use crate::written::{is_plain, written};

/// The width of the conversation between its margins.
pub const COLUMN: f64 = 705.0;

// The question

/// A file that a question went with.
fn given(name: &str) -> AnyView {
    Stack::horizontal()
        .children((file_icon(name), Label::new(name.to_owned()).style(|s| s.min_width(0.0).text_ellipsis())))
        .style(|s| s.min_width(0.0).max_width(240.0).gap(5.0).items_center().font_size(12.0))
        .into_any()
}

pub fn question(asked: &Asked, room: Room) -> Stack {
    let soft = Color::WHITE.with_alpha(0.78);
    let quoted = asked.quote.clone().map(|quote| {
        Stack::vertical()
            .children((
                Label::new(shortened(&level(&quote.text), 420))
                    .style(move |s| s.color(soft).font_size(theme::chat_size() - 1.5).line_height(1.4).wrapped()),
                Label::new(quote.place).style(move |s| s.color(soft).font_size(11.5)),
            ))
            .style(|s| {
                s.gap(4.0)
                    .padding_left(10.0)
                    .border_left(2.0)
                    .border_color(Color::WHITE.with_alpha(0.45))
                    .min_width(0.0)
            })
    });
    let given: Vec<AnyView> =
        asked.turn.borrow().iter().flat_map(|turn| &turn.given).map(|one| given(&one.name)).collect();
    let files = (!given.is_empty()).then(|| {
        Stack::horizontal().children(given).style(|s| s.min_width(0.0).flex_wrap(floem::taffy::FlexWrap::Wrap).gap(9.0))
    });
    let content = Stack::vertical()
        .children(maybe(quoted))
        .children(maybe(files))
        .children(
            Label::new(asked.question.clone())
                .label_style(|s| s.selectable(true).selection_color(Color::WHITE.with_alpha(0.28)))
                .style(|s| s.font_size(theme::chat_size()).line_height(20.0 / 14.5).wrapped()),
        )
        .style(|s| s.gap(8.0).min_width(0.0).padding_horiz(13.0).padding_vert(9.0));
    let bubble = bubble(Side::Researcher, content).style(move |s| s.max_width(room.text(465.0)));
    Stack::horizontal().children(bubble).style(|s| s.width_full().justify_end())
}

/// A passage without the space that all its lines after the first begin with. It was
/// selected from within a line.
fn level(text: &str) -> String {
    let rest = || text.lines().skip(1).filter(|line| !line.trim().is_empty());
    let space = |line: &str| line.len() - line.trim_start().len();
    let common = rest().map(space).min().unwrap_or(0);
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default().trim_start().to_owned();
    std::iter::once(first)
        .chain(lines.map(|line| line.get(common..).unwrap_or("").to_owned()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn shortened(text: &str, most: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= most {
        return text.to_owned();
    }
    format!("{}…", text.chars().take(most).collect::<String>().trim_end())
}

// The row of an answer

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
    let mark = Stack::new().children(mascot::view(mascot)).style(move |s| {
        s.flex_shrink(0.0)
            .margin_left(-2.5)
            .margin_right(if room.is_narrow() { 7.5 } else { 11.5 })
            .apply_if(room.is_slim(), |s| s.hide())
    });
    Stack::horizontal()
        .children((mark, bubble, aside))
        .children(maybe(below))
        .style(|s| s.width_full().min_width(0.0).items_start())
}

/// What can be done with an answer. It lies in the gap below the bubble, and shows for
/// the newest answer and while the pointer or the keyboard is at the row.
fn below(
    is_ready: Memo<bool>,
    is_shown: impl Fn() -> bool + 'static,
    room: Room,
    content: impl Fn() -> String + 'static,
    can_review: Memo<bool>,
    review: impl Fn() + 'static,
) -> impl IntoView {
    let (copied, focused) = (RwSignal::new(false), RwSignal::new(false));
    let is_shown = Memo::new(move |_| is_ready.get() && (is_shown() || focused.get() || copied.get()));
    let color = move || if is_shown.get() { theme::subtle() } else { Color::TRANSPARENT };
    let small = move |button: Button| {
        button
            .on_event_cont(listener::FocusGained, move |_, _| focused.set(true))
            .on_event_cont(listener::FocusLost, move |_, _| focused.set(false))
            .style(|s| {
                s.size(24.0, 20.0)
                    .items_center()
                    .justify_center()
                    .border_radius(6.0)
                    .hover(|s| s.background(theme::hover()))
                    .focus_ring()
            })
    };
    let copy = press_button()
        .children(icon_of(move || if copied.get() { icon::CHECK } else { icon::COPY }, 13.0, color))
        .on_click(move |_| {
            let _ = Clipboard::set_contents(content());
            copied.set(true);
            Timer::after(std::time::Duration::from_secs(2), move || copied.set(false));
        })
        .semantics(move |node| node.set_label(if copied.get() { "Copied" } else { "Copy the answer" }));
    let look = press_button()
        .children(icon_of(|| icon::SEARCH_CHECK, 14.0, color))
        .on_click(move |_| review())
        .accessible_label("Have somebody look for errors");
    let copy = with_live_tip(small(copy), move || if copied.get() { "Copied" } else { "Copy" }.into());
    let look = with_live_tip(small(look), || "Have somebody look for errors (/verify)".into());
    let look = Stack::new().children(look).style(move |s| s.apply_if(!can_review.get(), |s| s.hide()));
    Stack::horizontal().children((copy, look)).style(move |s| {
        s.absolute()
            .inset_left(if room.is_slim() {
                9.0
            } else if room.is_narrow() {
                51.0
            } else {
                55.0
            })
            .inset_bottom(-21.0)
            .gap(2.0)
            .apply_if(!is_ready.get(), |s| s.hide())
    })
}

/// What the words of an answer are, with what the researcher has added where it was
/// added. An attempt that another one has replaced is not in here.
fn words(said: &Exchange, adding: Option<&str>) -> String {
    let added = |text: &str| format!("> **You added:** {}", text.split_whitespace().collect::<Vec<_>>().join(" "));
    let parts = said.parts.iter().filter_map(|part| match part {
        Part::Text { text, attempt } if !said.is_earlier(*attempt) => Some(text.clone()),
        Part::Added(text) => Some(added(text)),
        _ => None,
    });
    parts.chain(adding.map(added)).collect::<Vec<_>>().join("\n\n")
}

pub fn view(shell: &Rc<Shell>, thread: &Rc<Thread>, asked: Rc<Asked>, room: Room) -> impl IntoView + use<> {
    let (said, number) = (asked.said, asked.number);
    let room = {
        let (assistant, asked) = (shell.assistant.clone(), asked.clone());
        room.leading(move |page| assistant.follow_page(&asked, page))
    };
    let assistant = shell.assistant.clone();
    let adding = asked.adding;
    let words = Memo::new(move |_| said.with(|said| adding.with(|adding| words(said, adding.as_deref()))));
    let has_words = Memo::new(move |_| words.with(|words| !words.trim().is_empty()));
    let stands = Memo::new(move |_| said.with(|said| said.stands.clone()));
    let is_active = Memo::new(move |_| matches!(stands.get(), Stands::Active | Stands::Sent));
    let wants = Memo::new(move |_| said.with(|said| said.approval.clone()));
    let has_changes = {
        let changes = asked.changes;
        Memo::new(move |_| changes.with(|all| !all.is_empty()))
    };
    let unsure = asked.is_unsure;
    let is_waiting = Memo::new(move |_| {
        is_active.get() && !has_words.get() && !has_changes.get() && wants.with(Option::is_none) && !unsure.get()
    });
    let mascot = Mascot::new();
    // An answer that begins here is greeted. One that was stopped or failed is
    // not, nor one that was there before.
    Effect::new(move |was: Option<bool>| {
        let waiting = is_waiting.get();
        if was == Some(true) && !waiting && Effect::untrack(|| has_words.get() || has_changes.get()) {
            mascot.hop();
        }
        waiting
    });
    let body = Stack::vertical()
        .children(written(move || words.get(), room))
        .style(move |s| s.width_full().min_width(0.0).apply_if(!has_words.get(), |s| s.hide()));
    let in_card = move |s: floem::style::Style| s.width_full().min_width(0.0).padding_horiz(room.inset());
    let provisional = {
        let text = asked.provisional;
        Stack::vertical()
            .children(move || {
                let Some(found) = text.get() else { return Vec::new() };
                let note = "Worked out before it was cut short. Nobody has called this an answer.";
                vec![
                    label_line(icon::WARNING, theme::warning, note.into()).style(in_card).into_any(),
                    written(move || found.clone(), room).into_any(),
                ]
            })
            .style(move |s| s.width_full().min_width(0.0).gap(4.0).apply_if(text.with(Option::is_none), |s| s.hide()))
    };
    let left = evidence::left(shell, thread, &asked, room);
    let approval = {
        let (assistant, one) = (assistant.clone(), asked.clone());
        let card = Stack::vertical()
            .children(move || maybe(wants.get().map(|wants| approval_card(&assistant, &one, wants, room))))
            .style(move |s| in_card(s).apply_if(wants.with(Option::is_none), |s| s.hide()));
        let (id, brought) = (card.id(), RefCell::new(String::new()));
        // What waits for a decision comes into view once, its beginning if it is long.
        card.on_event_cont(listener::LayoutChanged, move |_, e| {
            let (size, view) = (e.new_box.size(), room.height.get_untracked());
            let new = wants.with_untracked(|wants| wants.as_ref().map(|wants| wants.name.clone()));
            let Some(new) = new.filter(|new| size.height > 0.0 && view > 0.0 && *new != *brought.borrow()) else {
                return;
            };
            *brought.borrow_mut() = new;
            if room.follows.get_untracked() {
                let shown = Rect::new(0.0, -8.0, size.width, (size.height + 8.0).min(view - 8.0));
                Timer::next_frame(move || id.scroll_to(Some(shown)));
            }
        })
    };
    let card = {
        let (shell, one) = (shell.clone(), asked.clone());
        Stack::vertical()
            .children(move || maybe(has_changes.get().then(|| edits::card(&shell, &one))))
            .style(move |s| in_card(s).apply_if(!has_changes.get(), |s| s.hide()))
    };
    let state = {
        let (shell, one, thread) = (shell.clone(), asked.clone(), thread.clone());
        let has_state = {
            let one = asked.clone();
            Memo::new(move |_| {
                one.trouble.with(Option::is_some)
                    || one.is_unsure.get()
                    || match stands.get() {
                        Stands::Active | Stands::Sent => false,
                        Stands::Finished(end) => end.reason != "answered" || !has_words.get(),
                        _ => true,
                    }
            })
        };
        Stack::vertical()
            .children(move || standing(&shell, &thread, &one, &stands.get(), has_words.get()))
            .style(move |s| in_card(s).gap(6.0).apply_if(!has_state.get(), |s| s.hide()))
    };
    let working = {
        let row = progress_row(&assistant, &asked);
        Stack::vertical()
            .children(row)
            .style(move |s| in_card(s).apply_if(!is_active.get() || is_waiting.get(), |s| s.hide()))
    };
    let summary = details(shell, thread, &asked, is_active, room);
    let cited = Stack::vertical()
        .children((evidence::named_pages(&asked, room), evidence::cited(shell, &asked, room)))
        .style(|s| s.width_full().min_width(0.0));
    let content = Stack::vertical()
        .children((body, cited, provisional, left, approval, card, state, working, summary))
        .style(|s| s.width_full().min_width(0.0).gap(7.0).padding_vert(7.0));
    let aside = {
        let (assistant, asked) = (assistant.clone(), asked.clone());
        Stack::horizontal()
            .children(move || maybe(is_waiting.get().then(|| progress_row(&assistant, &asked))))
            .style(|s| s.width_full().min_width(0.0))
    };
    let (is_open, kept) = (asked.is_open, asked.left);
    let is_wide = Memo::new(move |_| {
        has_changes.get()
            || is_active.get()
            || is_open.get()
            || wants.with(Option::is_some)
            || kept.with(|all| !all.is_empty())
            || !words.with(|words| is_plain(words))
            || said.with(|said| !matches!(&said.stands, Stands::Finished(end) if end.reason == "answered"))
    });
    let hovered = RwSignal::new(false);
    let thread = thread.clone();
    let can_review = {
        let (assistant, one, provider) = (shell.assistant.clone(), thread.clone(), asked.provider);
        Memo::new(move |_| {
            let is_answered = matches!(stands.get(), Stands::Finished(end) if end.reason == "answered");
            is_answered && one.is_last(number) && assistant.engines.side(provider).has("delegation")
        })
    };
    let (reviewer, one) = (shell.assistant.clone(), thread.clone());
    let below = below(
        Memo::new(move |_| !is_active.get() && has_words.get()),
        move || hovered.get() || thread.is_last(number),
        room,
        // As the model wrote it.
        move || crate::markup::without_addresses(&said.with_untracked(Exchange::answer)),
        can_review,
        move || reviewer.review(&one),
    );
    incoming(mascot, room, is_waiting, is_wide, content, aside, Some(below.into_any()))
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
}

/// A sentence with a sign.
pub fn label_line(svg: &'static str, tone: fn() -> Tone, words: String) -> Stack {
    Stack::horizontal()
        .children((
            Stack::new().children(icon(svg, 14.0, move || tone().text)).style(|s| s.padding_top(2.0).flex_shrink(0.0)),
            Label::new(words)
                .label_style(|s| s.selectable(true))
                .style(|s| s.color(theme::reply_faint()).font_size(13.0).line_height(1.45).wrapped()),
        ))
        .style(|s| s.width_full().gap(8.0).items_start())
}

// While it works

/// What is going on, in a few words.
fn doing(assistant: &Assistant, asked: &Asked) -> String {
    if let Some(doing) = asked.acting.get() {
        return doing.into();
    }
    let side = assistant.engines.side(asked.provider);
    asked.said.with(|said| {
        if said.stands == Stands::Sent {
            return match side.engine.get() {
                Engine::Ready(_) => "Sending…",
                _ => "Starting Lemma…",
            }
            .into();
        }
        if let Some(progress) = &said.progress {
            return progress.clone();
        }
        let last = said.parts.last();
        match last {
            Some(Part::Did(did)) if did.kind != Deed::Note => named(assistant, asked, did),
            Some(Part::Text { .. }) => "Writing…".into(),
            _ => "Thinking…".into(),
        }
    })
}

fn named(assistant: &Assistant, asked: &Asked, did: &Did) -> String {
    let project = assistant.project_asked_about(asked);
    did.said(|document| project.as_ref().and_then(|project| assistant.name_of(project, document)))
}

/// What an open question is at, with the ways to pause and to end it.
fn progress_row(assistant: &Rc<Assistant>, asked: &Rc<Asked>) -> impl IntoView + use<> {
    let (pausing, stopping, acting) = (asked.acting, asked.acting, asked.acting);
    let (saying, one) = (assistant.clone(), asked.clone());
    let (pause, paused) = (assistant.clone(), asked.clone());
    let (stop, stopped) = (assistant.clone(), asked.clone());
    let (helper, helped) = (assistant.clone(), asked.clone());
    let (seal, sealed) = (assistant.clone(), asked.clone());
    let is_calm = move || acting.get().is_none();
    let has_helper = {
        let said = asked.said;
        Memo::new(move |_| said.with(Exchange::has_helper))
    };
    let (give_up, getting) = (assistant.clone(), asked.clone());
    let gets = {
        let said = asked.said;
        Memo::new(move |_| said.with(|said| said.is_getting))
    };
    let searches = {
        let asked = asked.clone();
        Memo::new(move |_| {
            acting.track();
            asked.grants.borrow().web != Web::Off
        })
    };
    let can_pause = {
        let said = asked.said;
        move || pausing.get().is_none() && said.with(|said| said.stands == Stands::Active)
    };
    Stack::horizontal()
        .children((
            icon_of(move || if acting.get().is_some() { icon::PAUSE } else { icon::LOADER }, 14.0, theme::subtle),
            text(move || doing(&saying, &one))
                .style(|s| s.color(theme::muted()).font_size(13.0).min_width(0.0).text_ellipsis()),
            spacer(),
            Stack::new()
                .children(button(
                    None,
                    || "Cancel download".into(),
                    Emphasis::Quiet,
                    is_calm,
                    move || give_up.stop_download(&getting),
                ))
                .style(move |s| s.flex_shrink(0.0).apply_if(!gets.get(), |s| s.hide())),
            Stack::new()
                .children(button(
                    None,
                    || "Stop the helper".into(),
                    Emphasis::Quiet,
                    is_calm,
                    move || helper.stop_helper(&helped),
                ))
                .style(move |s| s.apply_if(!has_helper.get(), |s| s.hide())),
            Stack::new()
                .children(button(
                    None,
                    || "No more searching".into(),
                    Emphasis::Quiet,
                    is_calm,
                    move || seal.seal(&sealed),
                ))
                .style(move |s| s.apply_if(!searches.get(), |s| s.hide())),
            // While something is fetched the line needs the room, and there is an end to that as well.
            Stack::new()
                .children(button(None, || "Pause".into(), Emphasis::Quiet, can_pause, move || pause.pause(&paused)))
                .style(move |s| s.flex_shrink(0.0).apply_if(gets.get(), |s| s.hide())),
            button(
                Some(icon::SQUARE),
                || "Stop".into(),
                Emphasis::Plain,
                move || stopping.get() != Some("Stopping…"),
                move || stop.stop(&stopped),
            ),
        ))
        // What goes on is worth a line of its own where the buttons leave it no room.
        .style(|s| {
            let s = s.width_full().min_width(0.0).gap(8.0).row_gap(2.0).min_height(28.0).items_center();
            s.flex_wrap(floem::taffy::FlexWrap::Wrap)
        })
}

// When it waits or is over

/// How a question stands that nobody works on, and what can be done about it.
fn standing(
    shell: &Rc<Shell>,
    thread: &Rc<Thread>,
    asked: &Rc<Asked>,
    stands: &Stands,
    has_words: bool,
) -> Vec<AnyView> {
    let assistant = shell.assistant.clone();
    let mut rows = Vec::new();
    if let Some(trouble) = asked.trouble.get() {
        rows.push(label_line(icon::WARNING, theme::warning, trouble).into_any());
    }
    let act = |label: &'static str, emphasis, act: Box<dyn Fn()>| {
        button(None, move || label.into(), emphasis, || true, act).into_any()
    };
    let with = |go: fn(&Rc<Assistant>, &Rc<Asked>)| -> Box<dyn Fn()> {
        let (assistant, asked) = (assistant.clone(), asked.clone());
        Box::new(move || go(&assistant, &asked))
    };
    if asked.is_unsure.get() {
        rows.push(label_line(
            icon::WARNING,
            theme::warning,
            "Nobody has confirmed this question, so it may or may not have begun. To look costs nothing, and it is never \
             asked twice."
                .into(),
        )
        .into_any());
        let (assistant, one, thread) = (assistant.clone(), asked.clone(), thread.clone());
        let look = act("Look again", Emphasis::Plain, Box::new(move || assistant.confirm(&thread, &one)));
        rows.push(buttons(vec![look]));
        return rows;
    }
    let said = asked.said.get();
    let sentence = said.said(asked.provider);
    match stands {
        Stands::Sent | Stands::Active => {}
        Stands::Queued => {
            rows.push(
                label_line(icon::HISTORY, theme::neutral, "Waits for the answer before this one.".into()).into_any(),
            );
            rows.push(buttons(vec![act("Take it back", Emphasis::Quiet, with(Assistant::stop))]));
        }
        Stands::Held(_) => {
            rows.push(label_line(icon::PAUSE, theme::neutral, sentence.unwrap_or_default()).into_any());
            rows.push(buttons(vec![
                act("Ask it now", Emphasis::Plain, with(|assistant, asked| assistant.resume(asked, None))),
                act("Take it back", Emphasis::Quiet, with(Assistant::stop)),
            ]));
        }
        // The card says what it waits for.
        Stands::Paused(end) if end.code == "approval_required" && said.approval.is_some() => {}
        Stands::Paused(end) | Stands::Finished(end) => {
            let is_paused = matches!(stands, Stands::Paused(_));
            let none = || if has_words { String::new() } else { "It ended without an answer.".into() };
            let words = sentence.unwrap_or_else(none);
            if !words.is_empty() {
                let is_fine = matches!(end.reason.as_str(), "supported" | "answered");
                let (svg, tone): (_, fn() -> Tone) = match is_paused {
                    true => (icon::PAUSE, theme::neutral),
                    false if is_fine => (icon::CIRCLE_CHECK, theme::success),
                    false if matches!(end.reason.as_str(), "stopped") => (icon::SQUARE, theme::neutral),
                    false => (icon::INFO, theme::warning),
                };
                rows.push(label_line(svg, tone, words).into_any());
            }
            let mut ways = Vec::new();
            if is_paused {
                let limit = matches!(end.code.as_str(), "requests" | "time" | "cost");
                if limit {
                    ways.push(more_button(shell, asked, &end.code));
                } else if end.code == "payer_changed" {
                    let notice = thread.notice;
                    ways.push(act(
                        "Choose who pays",
                        Emphasis::Plain,
                        Box::new(move || notice.set(Some(Notice::Payer))),
                    ));
                } else if can_resume(&said) {
                    ways.push(act("Go on", Emphasis::Plain, with(|assistant, asked| assistant.resume(asked, None))));
                }
                ways.push(act("End it", Emphasis::Quiet, with(Assistant::stop)));
            }
            if needs_settings(&end.code) {
                let shell = shell.clone();
                ways.push(act("Open Settings", Emphasis::Plain, Box::new(move || shell.show_lemma_settings())));
            }
            let has_work = said.work.provisional.is_some() && asked.provisional.with(Option::is_none);
            if has_work && !has_words {
                ways.push(act("Show the work so far", Emphasis::Plain, with(Assistant::look_at_provisional)));
            }
            let is_cut =
                !is_paused && !matches!(end.reason.as_str(), "answered" | "supported" | "unverified" | "partial");
            if is_cut && thread.is_last(asked.number) {
                let (thread, question) = (thread.clone(), asked.question.clone());
                ways.push(act("Ask again", Emphasis::Plain, Box::new(move || thread.suggest(&question))));
            }
            if !ways.is_empty() {
                rows.push(buttons(ways));
            }
        }
    }
    rows
}

fn needs_settings(code: &str) -> bool {
    matches!(
        code,
        "api_key_required"
            | "auth_not_allowed"
            | "workspace_required"
            | "invalid_api_key"
            | "authentication_error"
            | "http_401"
            | "model_not_found"
            | "not_found_error"
            | "model_unsupported"
            | "effort_unsupported"
            | "signed_out"
    )
}

fn buttons(ways: Vec<AnyView>) -> AnyView {
    Stack::horizontal()
        .children(ways)
        .style(|s| s.width_full().gap(8.0).min_height(28.0).items_center().flex_wrap(floem::taffy::FlexWrap::Wrap))
        .into_any()
}

/// Goes on after a limit, with more of what was used up. How much that is, is said.
fn more_button(shell: &Rc<Shell>, asked: &Rc<Asked>, code: &str) -> AnyView {
    let (label, choices): (&'static str, Vec<(String, Limits)>) = match code {
        "requests" => {
            let more = |count: u64| {
                (format!("{count} more requests"), Limits { requests: Some(Count::Most(count)), ..Limits::default() })
            };
            let mut ways = vec![more(6), more(12), more(24)];
            if Effect::untrack(|| shell.assistant.engines.side(asked.provider).has("unlimited_requests")) {
                let none = Limits { requests: Some(Count::UNLIMITED), ..Limits::default() };
                ways.push(("No limit on requests".into(), none));
            }
            ("Allow more requests", ways)
        }
        "time" => {
            let more = |minutes: u64| {
                (format!("{minutes} more minutes"), Limits { seconds: Some(minutes * 60), ..Limits::default() })
            };
            ("Allow more time", vec![more(5), more(15), more(60)])
        }
        _ => {
            let more =
                |dollars: &str| (format!("${dollars} more"), Limits { dollars: amount(dollars), ..Limits::default() });
            ("Allow more cost", vec![more("0.50"), more("1.00"), more("5.00")])
        }
    };
    let asked = asked.clone();
    menu_button(shell, label, move || {
        choices.iter().cloned().fold(Menu::default(), |menu, (name, limits)| {
            let asked = asked.clone();
            menu.row(name, "", move |shell| shell.assistant.resume(&asked, Some(limits.clone())))
        })
    })
    .into_any()
}

// What waits for a yes

fn approval_card(assistant: &Rc<Assistant>, asked: &Rc<Asked>, wants: Approval, room: Room) -> impl IntoView + use<> {
    let is_open = RwSignal::new(wants.kind != Wants::Acquisition);
    let rows: Vec<AnyView> =
        wants.operations.iter().map(|one| operation(assistant, asked, &wants, one, room)).collect();
    let acting = asked.acting;
    let answer = |is_yes: bool| {
        let (assistant, asked, wants) = (assistant.clone(), asked.clone(), wants.clone());
        move || assistant.answer(&asked, &wants, is_yes)
    };
    let deletes = wants.operations.iter().any(|one| one.tool == "delete_document");
    let yes = match wants.kind {
        Wants::Documents if deletes => "Delete",
        Wants::Documents => "Make the change",
        Wants::Computation => "Run it",
        Wants::Delegation => "Allow it",
        Wants::Acquisition => "Set up and continue",
    };
    let no = if wants.kind == Wants::Acquisition { "Continue without it" } else { "No" };
    let needs = (wants.kind == Wants::Acquisition).then(|| what_it_takes(asked, &wants, is_open));
    let free = move || acting.get().is_none();
    Stack::vertical()
        .children(
            Label::new(wants.asks()).style(|s| {
                s.semibold().font_size(13.0).line_height(1.45).padding_horiz(12.0).padding_top(10.0).wrapped()
            }),
        )
        .children(maybe(needs))
        .children(
            Stack::vertical()
                .children(rows)
                .style(move |s| s.width_full().min_width(0.0).gap(8.0).apply_if(!is_open.get(), |s| s.hide())),
        )
        .children(
            Stack::horizontal()
                .children((
                    button(Some(icon::CHECK), move || yes.into(), Emphasis::Primary, free, answer(true)),
                    button(None, move || no.into(), Emphasis::Plain, free, answer(false)),
                ))
                .style(|s| {
                    let s =
                        s.width_full().min_width(0.0).gap(8.0).padding_horiz(12.0).padding_bottom(10.0).items_center();
                    s.flex_wrap(floem::taffy::FlexWrap::Wrap)
                }),
        )
        .style(|s| plane(s).gap(8.0))
}

/// How much has to be downloaded, and on demand what it is and where it comes from.
fn what_it_takes(asked: &Rc<Asked>, wants: &Approval, is_open: RwSignal<bool>) -> impl IntoView + use<> {
    let plan = wants.plan();
    let quiet = |s: floem::style::Style| s.font_size(12.5).line_height(1.45).color(theme::muted()).wrapped();
    let size = match (plan.download_bytes, plan.disk_bytes) {
        (Some(down), Some(disk)) => format!("About {} to download, {} on disk", bytes(down), bytes(disk)),
        (Some(down), None) => format!("About {} to download", bytes(down)),
        _ => "Nobody knows yet how large it is. If it is more than expected, you are asked again".into(),
    };
    let strange: Vec<&str> = plan.components.iter().filter(|one| !one.familiar).map(|one| one.name.as_str()).collect();
    let warning = (!strange.is_empty()).then(|| {
        let words = format!(
            "Lemma does not know {} as something that many use. Look whether that is what you want.",
            strange.join(", ")
        );
        Label::new(words).style(|s| s.font_size(12.5).line_height(1.45).color(theme::warning().text).wrapped())
    });
    let parts = plan.components.iter().map(|one| {
        let version = one.version.as_ref().map(|version| format!(" {version}")).unwrap_or_default();
        Label::new(format!("{}{version} · from {}", one.name, one.from)).style(quiet).into_any()
    });
    let runs = match asked.grants.borrow().computation.as_ref().is_some_and(|one| one["permission"] == "ask") {
        true => "All projects share it. It allows nothing else, and you are still asked before the program runs.",
        false => "All projects share it. It allows nothing else.",
    };
    let details = Stack::vertical()
        .children(parts.collect::<Vec<_>>())
        .children(Label::new(runs).style(quiet))
        .style(move |s| s.width_full().min_width(0.0).gap(3.0).apply_if(!is_open.get(), |s| s.hide()));
    let toggle = button(
        None,
        move || if is_open.get() { "Hide details" } else { "Details" }.into(),
        Emphasis::Quiet,
        || true,
        move || is_open.update(|is_open| *is_open = !*is_open),
    );
    Stack::vertical()
        .children(
            Stack::horizontal()
                .children((Label::new(size).style(move |s| quiet(s).flex_grow(1.0).flex_basis(90.0)), toggle))
                .style(|s| {
                    let s = s.width_full().min_width(0.0).gap(8.0).items_center();
                    s.flex_wrap(floem::taffy::FlexWrap::Wrap)
                }),
        )
        .children(maybe(warning))
        .children(details)
        .style(|s| s.width_full().min_width(0.0).gap(4.0).padding_horiz(12.0))
}

/// Exactly what would be done.
fn operation(
    assistant: &Rc<Assistant>,
    asked: &Rc<Asked>,
    wants: &Approval,
    one: &exposition_workspace::lemma::said::Operation,
    room: Room,
) -> AnyView {
    // So much that what is asked and the buttons are in view with it.
    let listing = move |text: String| listing_within(text, move || (room.height.get() - 150.0).clamp(90.0, 260.0));
    let project = assistant.project_asked_about(asked);
    let given = |name: &str| one.arguments[name].as_str().unwrap_or_default().to_owned();
    let document = |name: &str| {
        let id = given(name);
        project
            .as_ref()
            .and_then(|project| assistant.name_of(project, &id))
            .unwrap_or_else(|| if id.is_empty() { "a document".into() } else { id })
    };
    let head = |words: String| {
        Label::new(words).style(|s| s.medium().font_size(13.0).padding_horiz(12.0).wrapped()).into_any()
    };
    let mut rows = Vec::new();
    match one.tool.as_str() {
        "edit_document" | "insert_figure" => {
            if one.tool == "insert_figure" {
                rows.push(head(format!("The picture {} becomes a file of the project", given("name"))));
            }
            rows.push(head(format!("In {}", document("document"))));
            for change in one.arguments["changes"].as_array().into_iter().flatten() {
                let side = |name: &str| change[name].as_str().unwrap_or_default();
                rows.push(comparison(side("old"), side("new")).into_any());
            }
        }
        "create_document" => {
            rows.push(head(format!("New file {}", given("name"))));
            rows.push(listing(given("text")));
        }
        "move_document" => {
            rows.push(head(format!("{} becomes {}", document("document"), given("name"))));
        }
        "delete_document" => rows.push(head(format!("{} goes to the Recycle Bin", document("document")))),
        "delegate" => {
            rows.push(head(
                match given("role").as_str() {
                    "solver" => "A helper that gets your question alone and works it out without this answer",
                    "reviewer" => "A helper that looks for errors in this answer",
                    _ => "A helper that looks into one part",
                }
                .into(),
            ));
            if !given("task").trim().is_empty() {
                rows.push(listing(given("task")));
            }
        }
        "followup_agent" => {
            rows.push(head("The same helper once more, with this".into()));
            rows.push(listing(given("text")));
        }
        "run_cpp" => {
            rows.push(head(format!("C++{}", program_needs(wants, &one.arguments))));
            let all = |name: &str| one.arguments[name].as_array().cloned().unwrap_or_default();
            for source in all("sources") {
                let part = |name: &str| source[name].as_str().unwrap_or_default().to_owned();
                rows.push(head(format!("Public code: {} at {}", part("repository"), part("revision"))));
            }
            for file in all("files") {
                rows.push(head(file["name"].as_str().unwrap_or_default().to_owned()));
                rows.push(listing(file["text"].as_str().unwrap_or_default().to_owned()));
            }
        }
        "solve_sat" => {
            rows.push(head(format!("A search by the solver CaDiCaL{}", program_needs(wants, &one.arguments))));
            if !given("meaning").is_empty() {
                rows.push(listing(given("meaning")));
            }
            let clauses = one.arguments["clauses"].as_array().map_or(0, Vec::len);
            rows.push(head(if clauses > 0 { format!("{clauses} clauses") } else { given("formula") }));
        }
        _ => {
            let language = wants.about["language"].as_str().unwrap_or("Program").to_owned();
            let code = ["code", "source", "text", "program"].map(given).into_iter().find(|code| !code.is_empty());
            rows.push(head(format!("{language}{}", program_needs(wants, &one.arguments))));
            rows.push(listing(
                code.unwrap_or_else(|| serde_json::to_string_pretty(&one.arguments).unwrap_or_default()),
            ));
        }
    }
    Stack::vertical().children(rows).style(|s| s.width_full().min_width(0.0).gap(6.0)).into_any()
}

/// The packages, files and limits of a program.
fn program_needs(wants: &Approval, arguments: &Value) -> String {
    let list = |name: &str| {
        let all: Vec<String> = arguments[name]
            .as_array()
            .into_iter()
            .flatten()
            .map(|one| one.as_str().map_or_else(|| one["name"].as_str().unwrap_or_default().to_owned(), str::to_owned))
            .collect();
        all.join(", ")
    };
    let mut said = Vec::new();
    for (name, words) in [("packages", "with"), ("libraries", "with"), ("inputs", "reads"), ("outputs", "leaves")] {
        let all = list(name);
        if !all.is_empty() {
            said.push(format!("{words} {all}"));
        }
    }
    let limits = &wants.about["limits"];
    if let Some(seconds) = limits["seconds"].as_u64() {
        said.push(format!("at most {seconds} s"));
    }
    if let Some(memory) = limits["memory_bytes"].as_u64() {
        said.push(format!("at most {}", bytes(memory)));
    }
    if said.is_empty() { String::new() } else { format!(" · {}", said.join(" · ")) }
}

/// A text as it is, in a field of its own that is scrolled if it is long.
pub fn listing(text: String) -> AnyView {
    listing_within(text, || 260.0)
}

fn listing_within(text: String, most: impl Fn() -> f64 + 'static) -> AnyView {
    use crate::prose::{self, Ink, Level, Look, Span};
    let lines = text.lines().count().max(1);
    let spans = vec![Span { text, look: Look::Code(Ink::Text), level: Level::Line, to: None }];
    crate::widgets::quiet_scroll(Scroll::new(
        Stack::new()
            .children(prose::code(spans, || 12.0 * theme::chat_scale() as f32))
            .style(|s| s.padding_horiz(12.0).padding_vert(6.0)),
    ))
    .style(move |s| {
        let height = (lines as f64 * 19.0 * theme::chat_scale() + 14.0).min(most());
        s.width_full().min_width(0.0).height(height).background(theme::sunken())
    })
    .into_any()
}

// What it was all about

/// One line about what was done, which opens to the details.
fn details(
    shell: &Rc<Shell>,
    thread: &Rc<Thread>,
    asked: &Rc<Asked>,
    is_active: Memo<bool>,
    room: Room,
) -> impl IntoView + use<> {
    let (said, usage, is_open) = (asked.said, asked.usage, asked.is_open);
    let line = Memo::new(move |_| said.with(|said| usage.with(|usage| in_short(said, usage.as_ref()))));
    let has_any = Memo::new(move |_| !is_active.get() && line.with(|line| !line.is_empty()));
    let toggle = press_button()
        .children((
            icon_of(
                move || if is_open.get() { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT },
                13.0,
                theme::reply_faint,
            ),
            text(move || line.get()).style(|s| s.min_width(0.0).text_ellipsis()),
        ))
        .on_click(move |_| is_open.update(|open| *open = !*open))
        .semantics(move |node| {
            node.set_label(format!("{}, details {}", line.get(), if is_open.get() { "shown" } else { "hidden" }));
        })
        .style(move |s| {
            s.height(24.0)
                .min_width(0.0)
                .max_width_full()
                .gap(5.0)
                .padding_right(7.0)
                .padding_left(3.0)
                .margin_left(room.inset() - 3.0)
                .items_center()
                .border_radius(6.0)
                .font_size(12.0)
                .color(theme::reply_faint())
                .hover(|s| s.background(theme::reply_hover()).color(theme::reply_text()))
                .focus_ring()
        });
    let (shell, thread, one) = (shell.clone(), thread.clone(), asked.clone());
    let opened = Stack::vertical()
        .children(move || if is_open.get() { evidence::details(&shell, &thread, &one, room) } else { Vec::new() })
        .style(move |s| {
            s.width_full()
                .min_width(0.0)
                .gap(10.0)
                .padding_horiz(room.inset())
                .padding_top(4.0)
                .apply_if(!is_open.get(), |s| s.hide())
        });
    Stack::vertical()
        .children((Stack::horizontal().children(toggle).style(|s| s.width_full().min_width(0.0)), opened))
        .style(move |s| s.width_full().min_width(0.0).apply_if(!has_any.get(), |s| s.hide()))
}

/// What was done and used, such as “Read 2 documents · 1 check · $0.03”.
fn in_short(said: &Exchange, usage: Option<&Value>) -> String {
    let count =
        |kind: Deed| said.parts.iter().filter(|part| matches!(part, Part::Did(did) if did.kind == kind)).count();
    let some = |count: usize, one: &str, many: &str| match count {
        0 => None,
        1 => Some(one.to_owned()),
        count => Some(many.replace("{}", &count.to_string())),
    };
    let documents: std::collections::HashSet<&str> = said
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::Did(did) if did.kind == Deed::Read && !did.is_trouble => did.document.as_deref(),
            _ => None,
        })
        .collect();
    let mut all: Vec<String> = [
        some(documents.len(), "Read 1 document", "Read {} documents"),
        some(count(Deed::Build), "1 build", "{} builds"),
        some(count(Deed::Lean), "asked Lean", "asked Lean {} times"),
        some(count(Deed::LookUp), "1 step on the web", "{} steps on the web"),
        some(count(Deed::Program), "1 program", "{} programs"),
        some(count(Deed::Check), "1 check", "{} checks"),
        some(count(Deed::Helper), "1 helper step", "{} helper steps"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let requests = said.work.requests as usize;
    if said.work.attempts > 1 {
        all.push(format!("{} attempts", said.work.attempts));
    }
    all.extend(some(requests, "1 request", "{} requests"));
    let spent = usage.and_then(|usage| usage["dollars"]["spent"].as_str().map(str::to_owned));
    if let Some(spent) = spent.or_else(|| said.work.dollars.clone()) {
        all.push(format!("${spent}"));
    }
    all.join(" · ")
}

/// How far a question may go, in words.
pub fn leave_words(leave: Leave) -> &'static str {
    match leave {
        Leave::Off => "Read-only",
        Leave::Ask => "Ask before editing",
        Leave::Auto => "Allow edits",
    }
}

/// Put something in the place of the conversation, with a way back to it.
pub fn enlarge(thread: &Rc<Thread>, title: String, content: impl Fn() -> AnyView + 'static) {
    let enlarged = thread.enlarged;
    let content = Rc::new(content);
    enlarged.set(Some(Enlarged(Rc::new(move || {
        let content = content.clone();
        let back = press_button()
            .children((icon(icon::ARROW_LEFT, 14.0, theme::muted), Label::new("Back to the conversation")))
            .on_click(move |_| enlarged.set(None))
            .style(|s| {
                s.height(28.0)
                    .gap(6.0)
                    .padding_horiz(8.0)
                    .items_center()
                    .flex_shrink(0.0)
                    .border_radius(7.0)
                    .font_size(12.5)
                    .medium()
                    .color(theme::muted())
                    .hover(|s| s.background(theme::hover()))
                    .focus_ring()
            });
        let head = Stack::horizontal()
            .children((
                back,
                Label::new(title.clone()).style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis()),
                spacer(),
            ))
            .style(|s| s.width_full().height(40.0).gap(8.0).padding_horiz(10.0).items_center().flex_shrink(0.0));
        let inner = Stack::vertical()
            .children(vec![content()])
            .style(|s| s.width_full().max_width(COLUMN).min_width(0.0).padding_horiz(19.0).padding_vert(10.0));
        let page = Stack::vertical().children(inner).style(|s| s.width_full().items_center());
        Stack::vertical()
            .children((
                head,
                // Whatever is too wide scrolls by itself. The bar at the side is not to make a second one.
                crate::widgets::quiet_scroll(Scroll::new(page)).style(|s| {
                    s.width_full()
                        .flex_grow(1.0)
                        .flex_basis(0.0)
                        .min_height(0.0)
                        .overflow_x(floem::taffy::Overflow::Hidden)
                }),
            ))
            .style(|s| s.size_full().min_height(0.0))
            .into_any()
    }))));
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn said(events: &[Value]) -> Exchange {
        let mut said = Exchange::default();
        for (at, event) in events.iter().enumerate() {
            let mut event = event.clone();
            event["seq"] = (at + 1).into();
            said.take(&event);
        }
        said
    }

    #[test]
    fn the_words_are_of_the_last_attempt_with_what_was_added() {
        let said = said(&[
            json!({"event": "accepted", "run": "r", "conversation": "c", "prompt": "Q"}),
            json!({"event": "attempt", "attempt": 1}),
            json!({"event": "text", "delta": "Wrong."}),
            json!({"event": "attempt", "attempt": 2}),
            json!({"event": "text", "delta": "Ri"}),
            json!({"event": "text", "delta": "ght."}),
            json!({"event": "amended", "text": "In $L^2$,\nplease."}),
        ]);
        assert_eq!(words(&said, None), "Right.\n\n> **You added:** In $L^2$, please.");
        assert!(words(&said, Some("And\nnow.")).ends_with("please.\n\n> **You added:** And now."));
        assert_eq!(said.answer(), "Right.");
    }

    #[test]
    fn the_line_below_an_answer_says_what_it_took() {
        let mut one = said(&[
            json!({"event": "accepted", "run": "r", "conversation": "c", "prompt": "Q"}),
            json!({"event": "tool", "tool": "read_document", "outcome": "completed", "about": {"document": "d1"}}),
            json!({"event": "tool", "tool": "read_document", "outcome": "completed", "about": {"document": "d2"}}),
            json!({"event": "tool", "tool": "read_document", "outcome": "completed", "about": {"document": "d1", "line": 90}}),
        ]);
        one.work.requests = 3;
        assert_eq!(in_short(&one, None), "Read 2 documents · 3 requests");
        let usage = json!({"dollars": {"spent": "0.0312"}});
        assert_eq!(in_short(&one, Some(&usage)), "Read 2 documents · 3 requests · $0.0312");
        assert_eq!(in_short(&Exchange::default(), None), "");
    }
}
