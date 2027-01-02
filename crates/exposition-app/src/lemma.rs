//! The conversation with Lemma as it is shown in the dock: the questions with their
//! answers, and the composer below them.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use floem::AnyView;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::reactive::Trigger;

use crate::answer::{self, COLUMN};
use crate::assistant::Enlarged;
use crate::assistant::thread::{Asked, Thread};
use crate::composer;
use crate::history;
use crate::menu::{Menu, menu_icon};
use crate::reply::Room;
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, icon, icon_button, icon_button_of, maybe, press_button, quiet_scroll, spacer, text,
};

/// The room above the first message.
const TOP: f64 = 18.0;
/// What somebody can ask who does not know what to ask.
const SUGGESTIONS: [&str; 2] = ["Is this correct?", "Which assumptions does this use?"];

/// The dock. It is there without an open paper as well.
pub fn view(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let current = shell.assistant.current;
    let own = shell.clone();
    let threads = Stack::new()
        .keyed_children(move || [current.get()], |thread| thread.number, move |thread| thread_view(&own, &thread))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0).min_height(0.0));
    Stack::vertical()
        .children((header(shell), threads))
        // Escape leads back to the conversation from wherever the keyboard is here,
        // also from the composer.
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, e| {
                let enlarged = current.get_untracked().enlarged;
                if e.event.key != Key::Named(NamedKey::Escape) || enlarged.with_untracked(Option::is_none) {
                    return EventPropagation::Continue;
                }
                enlarged.set(None);
                EventPropagation::Stop
            },
        )
        .style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

fn thread_view(shell: &Rc<Shell>, thread: &Rc<Thread>) -> impl IntoView + use<> {
    let view = Stack::vertical();
    #[cfg(debug_assertions)]
    let view = view.children(maybe(crate::staged::controls(shell, thread)));
    view.children((messages(shell, thread), composer::view(shell, thread)))
        .style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

fn header(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (panes, expand, hide) = (shell.panes, shell.clone(), shell.clone());
    let is_expanded = Memo::new(move |_| panes.is_lemma_expanded());
    let current = shell.assistant.current;
    let pill =
        Stack::horizontal().children((icon(icon::BOT, 14.0, theme::accent_text), Label::new("Lemma"))).style(|s| {
            s.height(26.0)
                .flex_shrink(0.0)
                .gap(6.0)
                .padding_horiz(10.0)
                .items_center()
                .border_radius(7.0)
                .background(theme::accent_strong())
                .color(theme::accent_text())
                .font_size(12.5)
                .medium()
        });
    let title = text(move || current.with(|thread| thread.title.get()))
        .style(|s| s.color(theme::muted()).font_size(12.5).min_width(0.0).text_ellipsis());
    let (list, settings) = (shell.clone(), shell.clone());
    let is_alone = {
        // With nothing else open there is nothing that it could cover.
        let shell = shell.clone();
        move || shell.is_empty()
    };
    Stack::horizontal()
        .children((
            pill,
            title,
            spacer(),
            menu_icon(shell, icon::PLUS, "New conversation", || composer::with_new(Menu::default())),
            icon_button(icon::HISTORY, "Conversations", move || history::toggle(&list)),
            icon_button(icon::SETTINGS, "Lemma settings", move || settings.show_lemma_settings()),
            Stack::new()
                .children(icon_button_of(
                    move || if is_expanded.get() { icon::MINIMIZE } else { icon::MAXIMIZE },
                    move || if is_expanded.get() { "Back to the tabs (Ctrl+E)" } else { "Expand Lemma (Ctrl+E)" },
                    move || expand.toggle_lemma_expanded(),
                ))
                .style(move |s| s.apply_if(is_alone(), |s| s.hide())),
            icon_button(icon::X, "Hide Lemma (Ctrl+J)", move || hide.toggle_dock()),
        ))
        .style(|s| {
            s.height(theme::PANE_HEADER)
                .width_full()
                .min_width(0.0)
                .flex_shrink(0.0)
                .gap(6.0)
                .padding_left(8.0)
                .padding_right(6.0)
                .items_center()
        })
}

/// One row of the conversation.
#[derive(Clone)]
enum Row {
    Question(Rc<Asked>),
    Answer(Rc<Asked>),
    #[cfg(debug_assertions)]
    Staged(Rc<crate::staged::Reply>),
}

/// The rows with their names. A question with its answer stays together.
fn rows_of(thread: &Thread) -> Vec<(u64, Row)> {
    let rows = thread.asked.with(|all| {
        let pair = |one: &Rc<Asked>| {
            [(2 * one.number, Row::Question(one.clone())), (2 * one.number + 1, Row::Answer(one.clone()))]
        };
        all.iter().flat_map(pair).collect::<Vec<_>>()
    });
    #[cfg(debug_assertions)]
    let rows = {
        let mut rows = rows;
        for (asked, reply) in thread.staged.get() {
            rows.push((2 * asked.number, Row::Question(asked.clone())));
            rows.push((2 * asked.number + 1, Row::Staged(reply)));
        }
        rows
    };
    rows
}

fn messages(shell: &Rc<Shell>, thread: &Rc<Thread>) -> impl IntoView + use<> {
    let enlarged = thread.enlarged;
    let list = {
        let thread = thread.clone();
        Memo::new(move |_| Rows(rows_of(&thread)))
    };
    let last = Memo::new(move |_| list.with(|list| list.0.last().map(|(id, _)| id / 2)));
    let room = Room::new();
    // The newest answer stays in view as it grows, until its question is at the
    // top or the researcher scrolls away. Its beginning is never scrolled out.
    let to_answer = Trigger::new();
    let at_end = room.follows;
    let (height, top) = (RwSignal::new(0.0), RwSignal::new(0.0));
    // The last question and where it is among the messages, and where they are.
    let asked = RwSignal::new((0, 0.0));
    let messages_top = RwSignal::new(0.0);
    // Where the reader is: a message, and how much of it is above the margin at
    // the top of the view. This stays when text wraps anew, and while the pane
    // is hidden, which looks like a pane without any size.
    let rows: Rc<RefCell<BTreeMap<u64, (f64, f64)>>> = Rc::default();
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
        last.track();
        at_end.set(true);
        to_answer.notify();
    });
    // Earlier messages come in above what is being read.
    Effect::new({
        let keep_place = keep_place.clone();
        move |before: Option<(Option<u64>, usize)>| {
            let now = (last.get(), list.with(|list| list.0.len()));
            if before.is_some_and(|before| before.0 == now.0 && before.1 < now.1) {
                at_end.set(false);
                keep_place(true);
            }
            now
        }
    });
    let (shown, one) = (shell.clone(), thread.clone());
    let (known, keep) = (rows.clone(), keep_place.clone());
    let column = Stack::vertical()
        .keyed_children(
            move || list.get().0,
            |(id, _)| *id,
            move |(id, row)| {
                let is_question = id % 2 == 0;
                let (known, keep) = (known.clone(), keep.clone());
                let gone = known.clone();
                let row = match row {
                    Row::Question(asked) => answer::question(&asked, room).into_any(),
                    Row::Answer(asked) => answer::view(&shown, &one, asked, room).into_any(),
                    #[cfg(debug_assertions)]
                    Row::Staged(reply) => crate::staged::view(&one, reply, room).into_any(),
                };
                Stack::vertical()
                    .children(row)
                    .on_event_cont(listener::LayoutChanged, move |_, e| {
                        if e.new_box.height() == 0.0 {
                            return;
                        }
                        known.borrow_mut().insert(id, (e.new_box.y0, e.new_box.height()));
                        keep(false);
                        if is_question && Some(id / 2) == last.get_untracked() {
                            asked.set((id, e.new_box.y0));
                            follow();
                        }
                    })
                    .on_cleanup(move || _ = gone.borrow_mut().remove(&id))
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
    let content = Stack::vertical()
        .children((empty(shell, thread, last), earlier(shell, thread), column))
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
            if room.height.get_untracked() != view.height() {
                room.height.set(view.height());
            }
            let seen = view.y0 + TOP - messages_top.get_untracked();
            let rows = rows.borrow();
            // The last one that begins above there, whatever its name is.
            let above = rows.iter().filter(|(_, (y, _))| *y <= seen + 1.0).max_by(|a, b| a.1.0.total_cmp(&b.1.0));
            let at = above.or_else(|| rows.iter().min_by(|a, b| a.1.0.total_cmp(&b.1.0)));
            if let Some((id, (y, height))) = at.filter(|_| !is_moving.get() || at_end.get_untracked()) {
                place.set((*id, (seen - y) / height.max(1.0)));
            }
            // Floem rounds the offset to whole pixels except at the end.
            if (view.y0 - top.get_untracked()).abs() > 1.0 {
                top.set(view.y0);
                if !is_moving.get() {
                    // A long question fills the view, and its answer begins below.
                    let is_asked = last.get_untracked().is_some() && (view.y0 - target().max(0.0)).abs() <= 1.0;
                    at_end.set(is_asked || view.y1 >= height.get_untracked() - 8.0);
                }
            } else {
                follow();
            }
        })
        .scroll_to(move || {
            to_answer.track();
            last.get_untracked().map(|_| floem::kurbo::Point::new(0.0, target().max(0.0)))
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

#[derive(Clone)]
struct Rows(Vec<(u64, Row)>);

impl PartialEq for Rows {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| a.0 == b.0)
    }
}

/// What there is before anything was asked.
fn empty(shell: &Rc<Shell>, thread: &Rc<Thread>, last: Memo<Option<u64>>) -> impl IntoView + use<> {
    let loading = thread.is_loading;
    let is_begun = {
        let thread = thread.clone();
        Memo::new(move |_| last.get().is_some() || thread.conversation.with(Option::is_some))
    };
    let (title, about) = match (thread.is_public, thread.project.is_some()) {
        (true, _) => (
            "Look something up publicly",
            "What you write here is all that is used, and a search engine may get it. Nothing of a project is in here. \
             Read it through before you send it.",
        ),
        (_, true) => (
            "Ask Lemma about the paper",
            "Select a passage in the source or on the page, then ask about it in your own words.",
        ),
        _ => ("Ask Lemma", "Lemma can see nothing of your files here. Open a project to ask about a paper."),
    };
    let suggestions: Vec<AnyView> = SUGGESTIONS
        .into_iter()
        .filter(|_| thread.project.is_some())
        .map(|words| {
            let thread = thread.clone();
            button(Some(icon::PENCIL), move || words.into(), Emphasis::Plain, || true, move || thread.suggest(words))
                .into_any()
        })
        .collect();
    let assistant = shell.assistant.clone();
    let go_on = assistant.last_conversation().filter(|_| !thread.is_public).map(|(_, _, asked)| {
        let label = format!("Continue: {}", asked.split_whitespace().collect::<Vec<_>>().join(" "));
        press_button()
            .children((
                icon(icon::HISTORY, 14.0, theme::muted),
                Label::new(label.clone()).style(|s| s.min_width(0.0).text_ellipsis()),
            ))
            .on_click(move |_| assistant.continue_last())
            .accessible_label(label)
            .style(|s| {
                s.height(28.0)
                    .gap(6.0)
                    .max_width(430.0)
                    .min_width(0.0)
                    .padding_horiz(8.0)
                    .margin_left(-8.0)
                    .items_center()
                    .border_radius(7.0)
                    .font_size(12.5)
                    .color(theme::muted())
                    .hover(|s| s.background(theme::hover()))
                    .focus_ring()
            })
    });
    let first = Stack::vertical()
        .children((
            Label::new(title).style(|s| s.semibold().font_size(15.0)),
            Label::new(about).style(|s| s.color(theme::muted()).line_height(1.45).wrapped()),
            Stack::vertical().children(suggestions).style(|s| s.gap(6.0).margin_top(8.0).items_start()),
        ))
        .children(maybe(go_on))
        .style(move |s| s.width_full().max_width(COLUMN).gap(4.0).apply_if(is_begun.get(), |s| s.hide()));
    let wait = text(move || if loading.get() { "Reading the conversation…" } else { "" }.into()).style(move |s| {
        let is_due = is_begun.get() && last.get().is_none() && loading.get();
        s.width_full().max_width(COLUMN).color(theme::muted()).apply_if(!is_due, |s| s.hide())
    });
    Stack::vertical().children((first, wait)).style(|s| s.width_full().items_center())
}

/// Gets the page before what is shown.
fn earlier(shell: &Rc<Shell>, thread: &Rc<Thread>) -> impl IntoView + use<> {
    let (assistant, one) = (shell.assistant.clone(), thread.clone());
    let (earlier, loading) = (thread.earlier, thread.is_loading);
    let more = button(
        None,
        move || if loading.get() { "Reading…" } else { "Show earlier messages" }.into(),
        Emphasis::Quiet,
        move || !loading.get(),
        move || {
            if let Some(before) = earlier.get_untracked() {
                assistant.load(&one, Some(before));
            }
        },
    );
    Stack::new()
        .children(more)
        .style(move |s| s.margin_bottom(12.0).apply_if(earlier.with(Option::is_none), |s| s.hide()))
}
