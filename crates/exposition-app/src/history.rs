//! The conversations that there are: those of this window, those that Lemma has saved,
//! and what an earlier version of eXposition has left.
//!
//! Only those of the open project and those without one are named here. That there are
//! others is no concern of whoever looks over somebody's shoulder.

use std::rc::Rc;

use exposition_workspace::lemma::{Engine, Provider};
use floem::prelude::*;

use crate::answer::{COLUMN, enlarge};
use crate::assistant::Listed;
use crate::assistant::thread::Thread;
use crate::earlier;
use crate::past::moment;
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, icon, icon_button, maybe, press_button, spacer, text};

/// Show the conversations in the place of this one, or this one again.
pub fn toggle(shell: &Rc<Shell>) {
    let thread = shell.assistant.thread();
    if thread.enlarged.with_untracked(Option::is_some) {
        return thread.enlarged.set(None);
    }
    shell.assistant.look_at_history(thread.provider, false);
    let (own, one) = (shell.clone(), thread.clone());
    enlarge(&thread, "Conversations".into(), move || list(&own, &one).into_any());
}

fn list(shell: &Rc<Shell>, from: &Rc<Thread>) -> impl IntoView + use<> {
    let assistant = shell.assistant.clone();
    let here = {
        let (shell, threads) = (shell.clone(), assistant.threads);
        Stack::vertical()
            .children(move || {
                let all = threads.get();
                let shown = all.iter().rev().filter(|one| !one.is_new() || one.has_draft());
                shown.map(|one| open_row(&shell, one).into_any()).collect::<Vec<_>>()
            })
            .style(|s| s.width_full().min_width(0.0).gap(1.0))
    };
    let has_open = {
        let threads = assistant.threads;
        Memo::new(move |_| threads.with(|all| all.iter().any(|one| !one.is_new())))
    };
    let other = Provider::ALL.into_iter().find(|one| *one != from.provider);
    let also = other.map(|other| {
        let (assistant, known) = (assistant.clone(), assistant.known(other).listed);
        let is_asked = RwSignal::new(false);
        let shell = shell.clone();
        Stack::vertical()
            .children(move || {
                if is_asked.get() || known.with(|all| !all.is_empty()) {
                    return vec![saved(&shell, other).into_any()];
                }
                let assistant = assistant.clone();
                let label = move || format!("Show the conversations with {}", other.name());
                vec![
                    button(
                        None,
                        label,
                        Emphasis::Quiet,
                        || true,
                        move || {
                            is_asked.set(true);
                            assistant.look_at_history(other, false);
                        },
                    )
                    .into_any(),
                ]
            })
            .style(|s| s.width_full().min_width(0.0).items_start())
    });
    let older = earlier::of(shell).map(|runs| {
        let (shell, thread) = (shell.clone(), from.clone());
        let words = match runs.len() {
            1 => "Show 1 exchange with the earlier demonstration".to_owned(),
            count => format!("Show {count} exchanges with the earlier demonstration"),
        };
        button(
            Some(icon::HISTORY),
            move || words.clone(),
            Emphasis::Quiet,
            || true,
            move || {
                earlier::show(&shell, &thread);
            },
        )
    });
    Stack::vertical()
        .children((
            heading("In this window").style(move |s| s.apply_if(!has_open.get(), |s| s.hide())),
            here,
            saved(shell, from.provider),
        ))
        .children(maybe(also))
        .children(maybe(older))
        .style(|s| s.width_full().max_width(COLUMN).min_width(0.0).gap(8.0))
}

fn heading(words: impl Into<String>) -> Label {
    Label::new(words.into()).style(|s| s.semibold().font_size(12.0).color(theme::muted()).padding_top(6.0))
}

fn row(title: String, about: String, is_shown: bool, open: impl Fn() + 'static) -> Button {
    let label = format!("{title}. {about}");
    press_button()
        .children((
            Label::new(title).style(|s| s.medium().font_size(13.0).min_width(0.0).text_ellipsis().flex_shrink(1.0)),
            spacer(),
            Label::new(about).style(|s| s.color(theme::subtle()).font_size(12.0).flex_shrink(0.0)),
        ))
        .on_click(move |_| open())
        .accessible_label(label)
        .style(move |s| {
            s.flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .height(34.0)
                .gap(10.0)
                .padding_horiz(8.0)
                .items_center()
                .border_radius(7.0)
                .apply_if(is_shown, |s| s.background(theme::accent_subtle()))
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        })
}

fn named(title: &str) -> String {
    if title.trim().is_empty() { "Without a title".into() } else { title.to_owned() }
}

/// One that is open in this window, also if nothing of it was sent.
fn open_row(shell: &Rc<Shell>, thread: &Rc<Thread>) -> impl IntoView + use<> {
    let is_shown = shell.assistant.in_window().iter().any(|one| one.number == thread.number);
    let scope = match &thread.project {
        _ if thread.is_public => "Public search".into(),
        Some(project) => project.shown(),
        None => "No project".into(),
    };
    let state = match (thread.is_busy(), thread.open_question().is_some(), thread.has_draft()) {
        (true, ..) => "at work",
        (_, true, _) => "waits",
        (_, _, true) => "draft",
        _ => "open",
    };
    let title = match thread.title.get() {
        title if title.is_empty() && thread.has_draft() => thread.draft_text().chars().take(80).collect(),
        title => named(&title),
    };
    let gone = thread.conversation.get().map(|id| {
        let project = thread.project.as_ref().map(|project| project.name.clone());
        let listed = Listed { id, title: title.clone(), model: String::new(), updated: 0, payer: None, project };
        trash(shell, thread.provider, listed)
    });
    let (shell, one) = (shell.clone(), thread.clone());
    let row = row(title, format!("{scope} · {state}"), is_shown, move || {
        shell.assistant.thread().enlarged.set(None);
        one.enlarged.set(None);
        shell.assistant.show(&one);
    });
    Stack::horizontal()
        .children((row,))
        .children(maybe(gone))
        .style(|s| s.width_full().min_width(0.0).items_center().gap(4.0))
}

fn trash(shell: &Rc<Shell>, provider: Provider, listed: Listed) -> impl IntoView + use<> {
    let shell = shell.clone();
    icon_button(icon::TRASH, "Delete this conversation", move || shell.assistant.ask_to_delete(provider, &listed))
}

/// Those that Lemma has saved with one provider, without those that are open here.
fn saved(shell: &Rc<Shell>, provider: Provider) -> impl IntoView + use<> {
    let known = shell.assistant.known(provider);
    let (listed, has_more) = (known.listed, known.has_more);
    let engine = shell.assistant.engines.side(provider).engine;
    let (own, more, threads) = (shell.clone(), shell.assistant.clone(), shell.assistant.threads);
    let rows = Stack::vertical()
        .children(move || {
            let open: Vec<String> = threads.with(|all| all.iter().filter_map(|one| one.conversation.get()).collect());
            let all: Vec<Listed> = listed.get().iter().filter(|one| !open.contains(&one.id)).cloned().collect();
            if all.is_empty() {
                let words = match engine.get() {
                    Engine::Ready(_) if !open.is_empty() => "There is nothing else.",
                    Engine::Ready(_) => "There is nothing here yet.",
                    Engine::Gone(_) => "Lemma does not run, so its conversations cannot be listed.",
                    _ => "Looking…",
                };
                return vec![Label::new(words).style(|s| s.color(theme::subtle()).font_size(12.5)).into_any()];
            }
            all.iter().map(|one| saved_row(&own, provider, one).into_any()).collect()
        })
        .style(|s| s.width_full().min_width(0.0).gap(1.0));
    let more =
        button(None, || "Show more".into(), Emphasis::Quiet, || true, move || more.look_at_history(provider, true));
    Stack::vertical()
        .children((
            heading(format!("Saved, with {}", provider.name())),
            rows,
            Stack::new().children(more).style(move |s| s.apply_if(!has_more.get(), |s| s.hide())),
        ))
        .style(|s| s.width_full().min_width(0.0).gap(6.0).items_start())
}

fn saved_row(shell: &Rc<Shell>, provider: Provider, one: &Listed) -> impl IntoView + use<> {
    let models = shell.assistant.known(provider).models.get_untracked();
    let model = models.iter().find(|known| known.model == one.model).map(|known| known.name.clone());
    let model = model.filter(|name| !name.is_empty()).unwrap_or_else(|| one.model.clone());
    let scope = match one.project {
        Some(_) => "",
        None if shell.assistant.was_public(provider, one) => "Public search · ",
        None => "No project · ",
    };
    let when = if one.updated > 0 { moment(one.updated) } else { String::new() };
    let about = [format!("{scope}{model}"), when].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>();
    let (open, listed) = (shell.clone(), one.clone());
    Stack::horizontal()
        .children((
            row(named(&one.title), about.join(" · "), false, move || {
                open.assistant.thread().enlarged.set(None);
                open.assistant.open_conversation(provider, &listed);
            }),
            trash(shell, provider, one.clone()),
        ))
        .style(|s| s.width_full().min_width(0.0).items_center().gap(4.0))
}

/// How many questions Lemma is at, for what is shown while the dock is hidden.
pub fn working(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (own, shown) = (shell.clone(), shell.clone());
    let is_working = Memo::new(move |_| own.assistant.is_busy() && !own.lemma_shows());
    press_button()
        .children((icon(icon::BOT, 14.0, theme::accent_text), text(|| "Lemma is working".into())))
        .on_click(move |_| shown.show_lemma())
        .style(move |s| {
            let s = s.gap(4.0).items_center().border_radius(4.0).medium().color(theme::accent_text()).focus_ring();
            s.apply_if(!is_working.get(), |s| s.hide())
        })
}
