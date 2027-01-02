//! What Settings say about Lemma: who answers and who pays, and how far a question may
//! go by itself.
//!
//! A key that is typed here stays in this field until it is saved, and is wiped then.
//! It gets into no text field, since those keep what was typed for undo and tell it to
//! whatever reads the screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use exposition_workspace::lemma::{Engine, Provider, wipe};
use floem::AnyView;
use floem::prelude::*;
use floem::views::{PlaceholderTextClass, TextInput};
use floem::{Clipboard, ViewId};
use serde_json::Value;

use crate::answer::leave_words;
use crate::assistant::Assistant;
use crate::assistant::choices::{self, Choices, Dollars, Downloads, Leave, Pays, Web};
use crate::composer::capital;
use crate::menu::{Menu, opening};
use crate::over::Question;
use crate::restoring::checkbox;
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, icon, press_button, segment, segment_row, spacer, text, with_live_tip, with_tip,
};

/// Longer than any key there is.
const LONGEST_KEY: usize = 1000;

pub fn view(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let assistant = shell.assistant.clone();
    let shown = shell.panes.settings;
    let provider = {
        let choices = assistant.choices;
        Memo::new(move |_| choices.with(|one| one.provider))
    };
    // Who can pay is looked up once somebody wants to see it. That starts Lemma.
    let look = assistant.clone();
    Effect::new(move |_| {
        if shown.get() {
            let provider = provider.get();
            Effect::untrack(|| {
                look.look_at_accounts(provider);
                look.look_at_models(provider);
                look.look_at_services(provider);
            });
        }
    });
    let ways = Provider::ALL.map(|one| {
        let choices = assistant.choices;
        let choose = move || choices.update(|now| now.provider = one);
        segment(one.name(), move || provider.get() == one, choose).into_any()
    });
    let accounts = {
        let shell = shell.clone();
        Stack::new()
            .keyed_children(move || [provider.get()], |one| *one, move |one| accounts(&shell, one))
            .style(|s| s.width_full().min_width(0.0))
    };
    Stack::vertical()
        .children((
            title("Lemma"),
            row(
                "Who answers",
                "A conversation stays with the one that it began with.",
                segment_row(ways.into_iter().collect()),
            ),
            status(&assistant, provider),
            accounts,
            answering(shell, provider),
            limits(assistant.choices),
            documents(shell),
            programs(shell, provider),
            helpers(&assistant),
            public(&assistant),
            kept(),
        ))
        .style(|s| s.width_full().min_width(0.0).gap(22.0))
}

fn title(words: &'static str) -> Label {
    Label::new(words).style(|s| s.semibold().font_size(17.0).padding_top(6.0))
}

fn about(words: impl Into<String>) -> Label {
    Label::new(words.into()).style(|s| {
        s.color(theme::muted()).font_size(12.5).line_height(1.45).min_width(0.0).max_width_full().text_wrap()
    })
}

/// Nothing, if there is nothing to say.
fn maybe_about(words: String) -> Label {
    let is_empty = words.is_empty();
    about(words).style(move |s| s.apply_if(is_empty, |s| s.hide()))
}

fn heading(name: &'static str, words: impl Into<String>) -> Stack {
    Stack::vertical()
        .children((Label::new(name).style(|s| s.semibold().font_size(13.0)), maybe_about(words.into())))
        .style(|s| s.gap(3.0).min_width(0.0))
}

/// A setting with its control beside it.
fn row(name: &'static str, words: impl Into<String>, control: impl IntoView + 'static) -> Stack {
    Stack::horizontal()
        .children((heading(name, words).style(|s| s.flex_grow(1.0).flex_basis(0.0)), control))
        .style(|s| s.width_full().min_width(0.0).gap(16.0).items_center())
}

fn group(name: &'static str, words: impl Into<String>, parts: Vec<AnyView>) -> Stack {
    Stack::vertical().children(heading(name, words)).children(parts).style(|s| s.width_full().min_width(0.0).gap(8.0))
}

/// One of the choices as a signal of its own.
fn linked<T: Clone + PartialEq + 'static>(
    choices: RwSignal<Choices>,
    get: fn(&Choices) -> T,
    set: fn(&mut Choices, T),
) -> RwSignal<T> {
    let signal = RwSignal::new(choices.with_untracked(get));
    let chosen = Memo::new(move |_| choices.with(get));
    Effect::new(move |_| {
        let now = chosen.get();
        if signal.with_untracked(|one| *one != now) {
            signal.set(now);
        }
    });
    Effect::new(move |_| {
        let now = signal.get();
        if choices.with_untracked(get) != now {
            choices.update(|one| set(one, now));
        }
    });
    signal
}

/// How Lemma itself stands, when that is worth a word.
fn status(assistant: &Rc<Assistant>, provider: Memo<Provider>) -> impl IntoView + use<> {
    let (one, again) = (assistant.clone(), assistant.clone());
    let trouble = Memo::new(move |_| match one.engines.side(provider.get()).engine.get() {
        Engine::Gone(gone) => gone.said().to_string(),
        _ => String::new(),
    });
    let retry = button(
        Some(icon::REFRESH),
        || "Try again".into(),
        Emphasis::Plain,
        || true,
        move || {
            again.look_at_accounts(provider.get_untracked());
        },
    );
    Stack::horizontal()
        .children((
            icon(icon::WARNING, 15.0, || theme::warning().text),
            text(move || trouble.get())
                .style(|s| s.font_size(13.0).line_height(1.45).flex_grow(1.0).flex_basis(0.0).wrapped()),
            retry,
        ))
        .style(move |s| {
            let tone = theme::warning();
            s.width_full()
                .gap(9.0)
                .padding_horiz(12.0)
                .padding_vert(8.0)
                .items_center()
                .border_radius(9.0)
                .background(tone.plane)
                .ring(tone.border)
                .apply_if(trouble.with(String::is_empty), |s| s.hide())
        })
}

// Who pays

fn accounts(shell: &Rc<Shell>, provider: Provider) -> impl IntoView + use<> {
    let assistant = &shell.assistant;
    let mut parts: Vec<AnyView> = Vec::new();
    let known = assistant.known(provider).accounts;
    if provider == Provider::OpenAi {
        parts.push(plan(assistant).into_any());
    }
    parts.push(key(shell, provider).into_any());
    if provider == Provider::OpenAi {
        let choices = assistant.choices;
        let ways = [(Pays::Chatgpt, "ChatGPT plan"), (Pays::ApiKey, "OpenAI key")].map(|(pays, label)| {
            let is_it = move || choices.with(|one| one.pays() == pays);
            segment(label, is_it, move || choices.update(|one| one.pays = pays)).into_any()
        });
        let pays = row(
            "Who pays for new conversations",
            "Nothing else ever pays in its place. A conversation that somebody else has paid for asks you first.",
            segment_row(ways.into_iter().collect()),
        );
        // There is no choice without a plan.
        let has_plan = move || {
            choices.with(|one| one.with_plan)
                && known.with(|all| all.as_ref().is_none_or(|all| all.methods.iter().any(|one| one == "chatgpt")))
        };
        parts.push(pays.style(move |s| s.apply_if(!has_plan(), |s| s.hide())).into_any());
    }
    Stack::vertical().children(parts).style(|s| s.width_full().min_width(0.0).gap(16.0))
}

/// A line that says how an account stands, with a dot before it.
fn standing(is_ready: impl Fn() -> bool + 'static, words: impl Fn() -> String + 'static) -> impl IntoView {
    Stack::horizontal()
        .children((
            Empty::new().style(move |s| {
                let color = if is_ready() { theme::success().text } else { theme::subtle() };
                s.size(7.0, 7.0).border_radius(4.0).flex_shrink(0.0).background(color)
            }),
            text(words).style(|s| s.font_size(12.5).min_width(0.0).wrapped()),
        ))
        .style(|s| s.gap(8.0).min_width(0.0).items_center())
}

/// What came of something, while it goes on and after it.
#[derive(Clone, Copy)]
struct Doing {
    is_busy: RwSignal<bool>,
    trouble: RwSignal<Option<String>>,
}

impl Doing {
    fn new() -> Self {
        Self { is_busy: RwSignal::new(false), trouble: RwSignal::new(None) }
    }

    /// Give back what ends it. That wants to know how it went, and not what came of it.
    fn begin<T>(self) -> impl FnOnce(Result<T, String>) {
        self.is_busy.set(true);
        self.trouble.set(None);
        move |result: Result<T, String>| {
            self.is_busy.set(false);
            self.trouble.set(result.err());
        }
    }

    fn view(self) -> impl IntoView {
        text(move || self.trouble.get().unwrap_or_default()).style(move |s| {
            s.color(theme::danger().text)
                .font_size(12.5)
                .line_height(1.45)
                .wrapped()
                .apply_if(self.trouble.with(Option::is_none), |s| s.hide())
        })
    }
}

fn plan(assistant: &Rc<Assistant>) -> impl IntoView + use<> {
    let known = assistant.known(Provider::OpenAi).accounts;
    let account = Memo::new(move |_| known.with(|all| all.as_ref().map(|all| all.plan.clone())));
    let (choices, doing) = (assistant.choices, Doing::new());
    let is_signing_in = RwSignal::new(false);
    let is_ready = move || account.with(|one| one.as_ref().is_some_and(|one| one.is_ready()));
    let is_signed_out = move || account.with(|one| one.as_ref().is_some_and(|one| one.state == "signed_out"));
    let with_plan = move || choices.with(|one| one.with_plan);
    let is_possible =
        Memo::new(move |_| !account.with(|one| one.as_ref().is_some_and(|one| one.state == "not_in_this_build")));
    let words = move || {
        if !is_possible.get() {
            return "This Lemma comes without it. A key can pay.".into();
        }
        if !with_plan() {
            return "Switched off. Lemma runs without it.".into();
        }
        if is_signing_in.get() {
            return "Go on in your browser. It comes back here by itself.".into();
        }
        let Some(one) = account.get() else { return "Looking…".into() };
        match one.state.as_str() {
            "ready" => match one.label {
                Some(label) => format!("Signed in as {label}"),
                None => "Signed in".into(),
            },
            "signed_out" => "Not signed in".into(),
            "plan_off" => "This plan is switched off for other programs. That is changed at ChatGPT.".into(),
            "off" => "Lemma was started without it.".into(),
            _ => "Its state cannot be read at the moment.".into(),
        }
    };
    let sign_in = |is_other: bool| {
        let assistant = assistant.clone();
        move || {
            let done = doing.begin();
            is_signing_in.set(true);
            assistant.sign_in(is_other, move |result| {
                is_signing_in.set(false);
                done(result);
            });
        }
    };
    let (ending, out) = (assistant.clone(), assistant.clone());
    let can = move || !doing.is_busy.get();
    let shown = |is_shown: Memo<bool>, view: AnyView| {
        Stack::new().children(view).style(move |s| s.apply_if(!is_shown.get(), |s| s.hide()))
    };
    let first = Memo::new(move |_| with_plan() && is_signed_out() && !is_signing_in.get());
    let later = Memo::new(move |_| with_plan() && is_ready() && !is_signing_in.get());
    let meanwhile = Memo::new(move |_| is_signing_in.get());
    let (allow, _) = checkbox(
        linked(choices, |one| one.with_plan, |one, now| one.with_plan = now),
        "Let a ChatGPT plan pay for Lemma",
        "Off, Lemma runs without any way to use the plan, and a question that it pays for gets no further request.",
    );
    group(
        "ChatGPT plan",
        "Lemma talks to OpenAI itself. eXposition sees no password, code or token.",
        vec![
            Stack::horizontal()
                .children((
                    standing(move || with_plan() && is_ready(), words),
                    spacer(),
                    shown(
                        first,
                        button(None, || "Continue with ChatGPT".into(), Emphasis::Primary, can, sign_in(false))
                            .into_any(),
                    ),
                    shown(
                        meanwhile,
                        button(
                            None,
                            || "Cancel".into(),
                            Emphasis::Plain,
                            || true,
                            move || ending.engines.cancel(Provider::OpenAi),
                        )
                        .into_any(),
                    ),
                    shown(
                        later,
                        button(None, || "Use another account".into(), Emphasis::Quiet, can, sign_in(true)).into_any(),
                    ),
                    shown(
                        later,
                        button(None, || "Sign out".into(), Emphasis::Plain, can, move || out.sign_out(doing.begin()))
                            .into_any(),
                    ),
                ))
                .style(|s| s.width_full().min_width(0.0).min_height(32.0).gap(8.0).items_center())
                .into_any(),
            doing.view().into_any(),
            shown(is_possible, allow).into_any(),
        ],
    )
}

fn key(shell: &Rc<Shell>, provider: Provider) -> impl IntoView + use<> {
    let assistant = shell.assistant.clone();
    let known = assistant.known(provider).accounts;
    let account = Memo::new(move |_| known.with(|all| all.as_ref().map(|all| all.key.clone())));
    let (doing, workspace) = (Doing::new(), RwSignal::new(String::new()));
    let is_ready = move || account.with(|one| one.as_ref().is_some_and(|one| one.is_ready()));
    let words = move || match account.get() {
        None => "Looking…".to_owned(),
        Some(one) if one.is_ready() => "A key is saved".into(),
        Some(one) if one.state == "missing" => "No key is saved".into(),
        Some(_) => "The protected storage of Windows cannot be read at the moment.".into(),
    };
    let typed = Secret::default();
    let save = {
        let (assistant, typed) = (assistant.clone(), typed.clone());
        Rc::new(move || {
            if typed.count.get_untracked() == 0 || doing.is_busy.get_untracked() {
                return;
            }
            let at = workspace.get_untracked().trim().to_owned();
            assistant.set_key(provider, typed.take(), Some(at).filter(|at| !at.is_empty()), doing.begin());
        })
    };
    let (field, _) = key_field(provider, &typed, save.clone());
    let count = typed.count;
    let can_save = move || count.get() > 0 && !doing.is_busy.get();
    let label = move || if is_ready() { "Replace" } else { "Save" }.into();
    let entry = Stack::horizontal()
        .children((field, button(None, label, Emphasis::Primary, can_save, move || save())))
        .style(|s| s.width_full().min_width(0.0).gap(8.0).items_center());
    let (ask, remover) = (shell.clone(), assistant.clone());
    let remove = button(
        Some(icon::TRASH),
        || "Remove the key".into(),
        Emphasis::Quiet,
        is_ready,
        move || {
            let (remover, done) = (remover.clone(), Cell::new(Some(doing)));
            let question = crate::over::Question::new(
                format!("Remove the {} key?", provider.name()),
                "Conversations that it has paid for can still be read. To go on with one of them takes this key again, or \
             your word that something else pays.",
                "Cancel",
            );
            ask.ask(question.or("Remove", move |_| {
                if let Some(doing) = done.take() {
                    remover.remove_key(provider, doing.begin());
                }
            }));
        },
    );
    let mut parts = vec![
        Stack::horizontal()
            .children((
                standing(is_ready, words),
                spacer(),
                Stack::new().children(remove).style(move |s| s.apply_if(!is_ready(), |s| s.hide())),
            ))
            .style(|s| s.width_full().min_width(0.0).min_height(32.0).gap(8.0).items_center())
            .into_any(),
        entry.into_any(),
    ];
    if provider == Provider::Anthropic {
        parts.push(
            row(
                "Workspace",
                "Only for a key that does not know where it pays. It is saved together with the key.",
                input(workspace, "wrkspc_…", "Anthropic workspace", 190.0),
            )
            .style(|s| s.margin_top(8.0))
            .into_any(),
        );
    }
    parts.push(doing.view().into_any());
    group(
        match provider {
            Provider::OpenAi => "OpenAI key",
            Provider::Anthropic => "Anthropic key",
        },
        "It is encrypted by Windows for your account and kept for Lemma alone. What a question costs is charged to it.",
        parts,
    )
}

/// What is typed of a key. Only how long it is can be seen.
#[derive(Clone, Default)]
struct Secret {
    bytes: Rc<RefCell<Vec<u8>>>,
    count: Count,
}

#[derive(Clone, Copy)]
struct Count(RwSignal<usize>);

impl Default for Count {
    fn default() -> Self {
        Self(RwSignal::new(0))
    }
}

impl Count {
    fn get(self) -> usize {
        self.0.get()
    }

    fn get_untracked(self) -> usize {
        self.0.get_untracked()
    }
}

impl Secret {
    /// Add what belongs into a key. Spaces and line ends come along with a copied one.
    fn add(&self, text: &str) {
        let mut bytes = self.bytes.borrow_mut();
        // It never moves, so that no part of it stays behind somewhere.
        if bytes.capacity() < LONGEST_KEY {
            bytes.reserve_exact(LONGEST_KEY);
        }
        let room = LONGEST_KEY - bytes.len();
        bytes.extend(text.bytes().filter(u8::is_ascii_graphic).take(room));
        self.count.0.set(bytes.len());
    }

    fn remove_last(&self) {
        let mut bytes = self.bytes.borrow_mut();
        if let Some(last) = bytes.last_mut() {
            *last = 0;
            bytes.pop();
        }
        self.count.0.set(bytes.len());
    }

    fn clear(&self) {
        wipe(self.bytes.take());
        self.count.0.set(0);
    }

    fn take(&self) -> String {
        self.count.0.set(0);
        // Only letters, digits and signs of ASCII were let in.
        String::from_utf8(self.bytes.take()).unwrap_or_default()
    }
}

fn key_field(provider: Provider, typed: &Secret, enter: Rc<impl Fn() + 'static>) -> (AnyView, ViewId) {
    let (count, is_focused) = (typed.count, RwSignal::new(false));
    let hint = format!("Paste or type your {} key", provider.name());
    let name = format!("{} key", provider.name());
    let shown = hint.clone();
    let words = text(move || match count.get() {
        0 => shown.clone(),
        count => "•".repeat(count.min(44)),
    });
    let caret = Empty::new().style(move |s| {
        s.width(1.5).height(16.0).flex_shrink(0.0).background(theme::text()).apply_if(!is_focused.get(), |s| s.hide())
    });
    let (keys, said, gone) = (typed.clone(), typed.clone(), typed.clone());
    let paste = {
        let keys = typed.clone();
        move || {
            if let Ok(copied) = Clipboard::get_contents() {
                keys.add(&copied);
                wipe(copied.into_bytes());
            }
        }
    };
    let view = Stack::horizontal()
        .children((
            words.style(move |s| {
                let s = s.min_width(0.0).text_ellipsis();
                if count.get() == 0 { s.color(theme::subtle()) } else { s.color(theme::text()) }
            }),
            caret,
        ))
        .on_event(listener::KeyDown, move |_, e| {
            use floem::event::EventPropagation::{Continue, Stop};
            let (key, modifiers) = (&e.event.key, e.event.modifiers);
            match key {
                Key::Named(NamedKey::Enter) => enter(),
                Key::Named(NamedKey::Backspace) if modifiers.ctrl() => keys.clear(),
                Key::Named(NamedKey::Backspace) => keys.remove_last(),
                Key::Named(NamedKey::Delete) => keys.clear(),
                Key::Character(one) if modifiers.ctrl() && !modifiers.alt() && one.eq_ignore_ascii_case("v") => {
                    paste();
                }
                Key::Named(NamedKey::Insert) if modifiers.shift() => paste(),
                Key::Character(one) if !modifiers.ctrl() || modifiers.alt() => keys.add(one),
                _ => return Continue,
            }
            Stop
        })
        .on_event_stop(listener::ImeCommit, move |_, text| said.add(text))
        .on_event_cont(listener::FocusGained, move |_, _| is_focused.set(true))
        .on_event_cont(listener::FocusLost, move |_, _| is_focused.set(false))
        .on_cleanup(move || wipe(gone.bytes.take()))
        .semantics(move |node| {
            node.set_role(floem::accesskit::Role::PasswordInput);
            node.set_label(name.clone());
            node.set_value(match count.get() {
                0 => String::new(),
                count => format!("{count} characters"),
            });
        })
        .style(move |s| {
            s.flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .height(32.0)
                .padding_horiz(10.0)
                .gap(1.0)
                .items_center()
                .font_size(13.5)
                .border_radius(7.0)
                .background(theme::base())
                .ring(if is_focused.get() { theme::focus() } else { theme::border() })
                .cursor(floem::style::CursorStyle::Text)
                .keyboard_navigable()
        });
    let id = view.id();
    let view = view.on_event_cont(listener::PointerDown, move |_, _| id.request_focus());
    (view.into_any(), id)
}

fn input(value: RwSignal<String>, hint: &'static str, name: &'static str, width: f64) -> impl IntoView {
    TextInput::new_rw(value).placeholder(hint).accessible_label(name).style(move |s| {
        s.width(width)
            .height(30.0)
            .padding_horiz(9.0)
            .items_center()
            .font_size(13.0)
            .border_radius(7.0)
            .background(theme::base())
            .ring(theme::border())
            .color(theme::text())
            .flex_shrink(0.0)
            .keyboard_navigable()
            .focus(|s| s.border_color(theme::focus()))
            .class(PlaceholderTextClass, |s| s.color(theme::subtle()))
    })
}

// How it answers

/// A button that shows what is chosen and opens a menu to choose something else.
fn picker(
    shell: &Rc<Shell>,
    name: &'static str,
    now: impl Fn() -> String + 'static,
    menu: impl Fn() -> Menu + 'static,
) -> AnyView {
    let now = Memo::new(move |_| now());
    let button = press_button()
        .children((
            text(move || now.get()).style(|s| s.min_width(0.0).text_ellipsis()),
            icon(icon::CHEVRON_DOWN, 13.0, theme::muted),
        ))
        .semantics(move |node| node.set_label(format!("{name}: {}", now.get())))
        .style(|s| {
            s.height(30.0)
                .max_width(230.0)
                .min_width(0.0)
                .gap(8.0)
                .padding_horiz(10.0)
                .items_center()
                .border_radius(7.0)
                .font_size(13.0)
                .ring(theme::border())
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    opening(shell, button.into_any(), menu)
}

fn answering(shell: &Rc<Shell>, provider: Memo<Provider>) -> impl IntoView + use<> {
    let assistant = shell.assistant.clone();
    let choices = assistant.choices;
    let (named, listed) = (assistant.clone(), assistant.clone());
    let model = picker(
        shell,
        "Model",
        move || {
            let models = named.known(provider.get()).models.get();
            match choices.with(|one| one.model().cloned()) {
                None => "Usual".into(),
                Some(id) => {
                    models.iter().find(|one| one.model == id && !one.name.is_empty()).map_or(id, |one| one.name.clone())
                }
            }
        },
        move || {
            let chosen = choices.with_untracked(|one| one.model().cloned());
            let set = |model: Option<String>| move |_: &Rc<Shell>| choices.update(|one| one.set_model(model.clone()));
            let mut menu = Menu::default().choice("Usual", "", chosen.is_none(), set(None));
            for one in listed.known(provider.get_untracked()).models.get_untracked().iter() {
                let name = if one.name.is_empty() { one.model.clone() } else { one.name.clone() };
                menu = menu.choice(name, "", chosen.as_ref() == Some(&one.model), set(Some(one.model.clone())));
            }
            menu
        },
    );
    let known = assistant.clone();
    let effort = picker(
        shell,
        "Effort",
        move || choices.with(|one| one.effort.as_deref().map_or_else(|| "Usual".into(), capital)),
        move || {
            let (chosen, model) = choices.with_untracked(|one| (one.effort.clone(), one.model().cloned()));
            let efforts = known.known(provider.get_untracked()).models.with_untracked(|models| {
                let one = models.iter().find(|one| Some(&one.model) == model.as_ref()).or(models.first());
                one.map(|one| one.efforts.clone()).unwrap_or_default()
            });
            let set = |effort: Option<String>| move |_: &Rc<Shell>| choices.update(|one| one.effort = effort.clone());
            let mut menu = Menu::default().choice("Usual", "", chosen.is_none(), set(None));
            for effort in efforts {
                menu = menu.choice(capital(&effort), "", chosen.as_ref() == Some(&effort), set(Some(effort)));
            }
            menu
        },
    );
    let (persist, _) = checkbox(
        linked(choices, |one| one.persist, |one, now| one.persist = now),
        "Persist until a question is settled",
        "Lemma goes on by itself, tries other ways and checks what it has. That takes several requests, within the limits \
         below.",
    );
    Stack::vertical()
        .children((
            row("Model", "For conversations that begin from now on.", model),
            row("Effort", "How long the model thinks. More costs more.", effort),
            persist,
        ))
        .style(|s| s.width_full().min_width(0.0).gap(14.0))
}

/// A field for a number that can be left empty. What is no such number is not taken.
fn number(
    value: RwSignal<Option<u64>>,
    hint: &'static str,
    name: &'static str,
    (least, most): (u64, u64),
) -> impl IntoView {
    let typed = RwSignal::new(value.get_untracked().map(|one| one.to_string()).unwrap_or_default());
    let is_wrong = RwSignal::new(false);
    Effect::new(move |_| {
        let now = typed.get();
        let read = match now.trim() {
            "" => Ok(None),
            one => one.parse::<u64>().ok().filter(|one| (least..=most).contains(one)).map(Some).ok_or(()),
        };
        is_wrong.set(read.is_err());
        if let Ok(read) = read
            && value.get_untracked() != read
        {
            value.set(read);
        }
    });
    marked(input(typed, hint, name, 96.0), is_wrong, format!("{least} to {most}"))
}

/// A field with a word below it if what is in it cannot be taken.
fn marked(field: impl IntoView + 'static, is_wrong: RwSignal<bool>, hint: String) -> impl IntoView {
    Stack::vertical()
        .children((
            field,
            Label::new(hint)
                .style(move |s| s.color(theme::danger().text).font_size(11.5).apply_if(!is_wrong.get(), |s| s.hide())),
        ))
        .style(|s| s.gap(2.0).flex_shrink(0.0))
}

/// How far a question may go: for new conversations in Settings, and for one that has
/// begun beside it, which keeps its own.
pub fn limits(choices: RwSignal<Choices>) -> impl IntoView + use<> {
    let requests = linked(choices, |one| one.requests, |one, now| one.requests = now);
    let minutes = linked(
        choices,
        |one| one.seconds.map(|one| one.div_ceil(60)),
        |one, now| {
            one.seconds = now.map(|one| one * 60);
        },
    );
    let without = linked(
        choices,
        |one| one.dollars == Dollars::Without,
        |one, now| one.dollars = if now { Dollars::Without } else { Dollars::Usual },
    );
    let typed = RwSignal::new(choices.with_untracked(|one| match &one.dollars {
        Dollars::Most(most) => most.clone(),
        _ => String::new(),
    }));
    let is_wrong = RwSignal::new(false);
    Effect::new(move |_| {
        let (now, is_without) = (typed.get(), without.get());
        let read = if now.trim().is_empty() { Some(Dollars::Usual) } else { choices::amount(&now).map(Dollars::Most) };
        is_wrong.set(read.is_none() && !is_without);
        if let Some(read) = read.filter(|read| !is_without && choices.with_untracked(|one| one.dollars != *read)) {
            choices.update(|one| one.dollars = read);
        }
    });
    let dollars =
        marked(input(typed, choices::DOLLARS, "Most dollars for a question", 96.0), is_wrong, "Such as 2.00".into());
    let by_plan = Memo::new(move |_| choices.with(|one| one.pays() == Pays::Chatgpt));
    let only_key = move |view: AnyView| {
        Stack::new()
            .children(view)
            .style(move |s| s.width_full().min_width(0.0).apply_if(by_plan.get(), |s| s.hide()))
            .into_any()
    };
    let help = "A question with Persist or helpers then only ends at the other limits";
    let without = only_key(with_tip(checkbox(without, "No limit in dollars", "").0, help).into_any());
    // What holds if a field is empty depends on who pays.
    let usual = move |signal: RwSignal<Option<u64>>, plan: &'static str, key: &'static str, name, range| {
        Stack::new()
            .keyed_children(
                move || [by_plan.get()],
                |one| *one,
                move |is_plan| number(signal, if is_plan { plan } else { key }, name, range).into_any(),
            )
            .into_any()
    };
    group(
        "Limits of a question",
        "",
        vec![
            setting(
                "Requests",
                "How often the model may be asked for one question",
                usual(requests, "No limit", "24", "Most requests for a question", (1, 1000)),
            )
            .into_any(),
            setting(
                "Minutes",
                "With Persist or helpers a question ends after this time even if nothing is given here. Time goes on while it \
                 waits for you",
                usual(minutes, "60 min", "15 min", "Most minutes for a question", (1, 1440)),
            )
            .into_any(),
            only_key(setting("Dollars", "At list prices, as the most that a question can cost", dollars).into_any()),
            without,
        ],
    )
}

// How far it may go

fn leaves(
    choices: RwSignal<Choices>,
    get: fn(&Choices) -> Leave,
    set: fn(&mut Choices, Leave),
    words: [&'static str; 3],
) -> Stack {
    let all = Leave::ALL.into_iter().zip(words).map(|(leave, label)| {
        segment(label, move || choices.with(get) == leave, move || choices.update(|one| set(one, leave))).into_any()
    });
    segment_row(all.collect())
}

fn documents(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let assistant = shell.assistant.clone();
    let leave =
        leaves(assistant.choices, |one| one.documents, |one, now| one.documents = now, Leave::ALL.map(leave_words));
    let (project, trust) = (assistant.project, assistant.trust);
    let (one, other) = (assistant.clone(), assistant.clone());
    let most = Memo::new(move |_| {
        trust.track();
        project.get().map(|project| one.most_in(&project).unwrap_or(Leave::Off))
    });
    let is_trusted = Memo::new(move |_| most.get().map(|most| most != Leave::Off));
    let words = move || match (project.get(), most.get()) {
        (Some(project), Some(Leave::Auto)) => format!("You trust {}", project.shown()),
        (Some(project), Some(Leave::Ask)) => {
            format!("You trust {}, and Lemma asks before each change", project.shown())
        }
        (Some(project), _) => format!("You have not said that you trust {}", project.shown()),
        _ => "No project is open".into(),
    };
    let label = move || if is_trusted.get() == Some(true) { "Stop trusting it" } else { "Trust it…" }.into();
    let change = button(
        None,
        label,
        Emphasis::Plain,
        || true,
        move || {
            let Some(project) = project.get_untracked() else { return };
            if is_trusted.get_untracked() == Some(true) {
                other.set_trust(&project, Leave::Off);
            } else {
                other.ask_for_trust(&project, |_| {});
            }
        },
    );
    group(
        "Changes to your files",
        "Only in a project that you trust, and only for a question that asks for a change. Every change can be undone, and to \
         delete something always asks first.",
        vec![
            Stack::horizontal().children((leave, spacer())).style(|s| s.width_full()).into_any(),
            Stack::horizontal()
                .children((
                    standing(move || is_trusted.get() == Some(true), words),
                    spacer(),
                    Stack::new().children(change).style(move |s| s.apply_if(is_trusted.get().is_none(), |s| s.hide())),
                ))
                .style(|s| s.width_full().min_width(0.0).min_height(32.0).gap(8.0).items_center())
                .into_any(),
        ],
    )
}

/// A setting by its name alone. What it means comes up with the pointer, and a screen
/// reader says it.
fn setting(name: &'static str, help: &'static str, control: impl IntoView + 'static) -> Stack {
    let label = Label::new(name)
        .style(|s| s.medium().font_size(13.0))
        .semantics(move |node| node.set_description(help.to_owned()));
    Stack::horizontal()
        .children((with_tip(label, help), spacer(), control))
        .style(|s| s.width_full().min_width(0.0).min_height(32.0).gap(16.0).items_center())
}

fn programs(shell: &Rc<Shell>, provider: Memo<Provider>) -> impl IntoView + use<> {
    let assistant = shell.assistant.clone();
    let choices = assistant.choices;
    let leave = leaves(choices, |one| one.programs.leave, |one, now| one.programs.leave = now, ["Off", "Ask", "Auto"]);
    let flag = |get: fn(&Choices) -> bool, set: fn(&mut Choices, bool), name, help: &'static str| {
        with_tip(checkbox(linked(choices, get, set), name, "").0, help).into_any()
    };
    let keep = flag(
        |one| one.programs.keep,
        |one, now| one.programs.keep = now,
        "Save results",
        "Figures and tables of a program stay with Lemma until you remove them",
    );
    let large = flag(
        |one| one.programs.keep_large,
        |one, now| one.programs.keep_large = now,
        "Allow large results",
        "Without this a file may have 16 MB",
    );
    let lean = flag(
        |one| one.programs.lean,
        |one, now| one.programs.lean = now,
        "Lean verification",
        "Check proofs with Lemma's own Lean, if it is installed. Yours is never used for that",
    );
    let words = |now: Downloads| match now {
        Downloads::Ask => "Ask when needed",
        Downloads::Common => "Automatic for common tools",
        Downloads::Never => "Never download",
    };
    let downloads = picker(
        shell,
        "Automatic dependencies",
        move || words(choices.with(|one| one.programs.downloads)).into(),
        move || {
            let chosen = choices.with_untracked(|one| one.programs.downloads);
            [Downloads::Ask, Downloads::Common, Downloads::Never].into_iter().fold(Menu::default(), |menu, one| {
                menu.choice(words(one), "", chosen == one, move |_| choices.update(|all| all.programs.downloads = one))
            })
        },
    );
    let seconds = linked(
        choices,
        |one| one.programs.seconds.map(|one| one.div_ceil(60)),
        |one, now| {
            one.programs.seconds = now.map(|one| one * 60);
        },
    );
    let services = assistant.clone();
    let memory = picker(
        shell,
        "Memory limit",
        move || {
            choices.with(|one| one.programs.memory_gb.map_or_else(|| "Automatic".into(), |one| format!("{one} GB")))
        },
        move || {
            let chosen = choices.with_untracked(|one| one.programs.memory_gb);
            let set = |most: Option<u64>| move |_: &Rc<Shell>| choices.update(|one| one.programs.memory_gb = most);
            let sizes = services.known(provider.get_untracked()).services.with_untracked(|said| {
                let sizes = said.as_ref()?["computation"]["memory_gb"].as_array()?;
                Some(sizes.iter().filter_map(Value::as_u64).collect::<Vec<_>>())
            });
            let mut menu = Menu::default().choice("Automatic", "", chosen.is_none(), set(None));
            for one in sizes.unwrap_or_default() {
                menu = menu.choice(format!("{one} GB"), "", chosen == Some(one), set(Some(one)));
            }
            menu
        },
    );
    let sides = assistant.clone();
    let why = Memo::new(move |_| sides.engines.side(provider.get()).no_programs());
    let no_programs = text(move || why.get().unwrap_or_default().to_owned())
        .style(move |s| {
            let s = s.color(theme::warning().text).font_size(12.5).line_height(1.5).max_width_full().text_wrap();
            s.apply_if(why.get().is_none(), |s| s.hide())
        })
        .into_any();
    Stack::vertical()
        .children((
            setting(
                "Computation",
                "Lemma can work something out with a small program, cut off from your files and the network",
                leave,
            )
            .into_any(),
            no_programs,
            keep,
            large,
            lean,
            setting(
                "Automatic dependencies",
                "What may be downloaded for a program. Common tools are NumPy, SciPy, SymPy, mpmath, Matplotlib and \
                 pandas, up to 150 MB for a question and 1 GB in all. Everything else always asks",
                downloads,
            )
            .into_any(),
            setting(
                "Maximum runtime",
                "Minutes for one program. It never outlasts its question",
                number(seconds, "30 min", "Most minutes for a program", (1, 1440)),
            )
            .into_any(),
            setting("Memory limit", "How much one program may use", memory).into_any(),
            environments(shell, provider).into_any(),
        ))
        .style(|s| s.width_full().min_width(0.0).gap(8.0))
}

/// What programs can use, and what can still be got for them.
fn environments(shell: &Rc<Shell>, provider: Memo<Provider>) -> impl IntoView + use<> {
    let assistant = shell.assistant.clone();
    let (is_open, doing, wanted) = (RwSignal::new(false), Doing::new(), RwSignal::new(String::new()));
    let last: RwSignal<Option<(&'static str, Value)>> = RwSignal::new(None);
    let act: Act = {
        let assistant = assistant.clone();
        Rc::new(move |op, fields| {
            last.set(Some((op, fields.clone())));
            assistant.change_tools(provider.get_untracked(), op, fields, doing.begin());
        })
    };
    let (looker, checker) = (assistant.clone(), assistant.clone());
    let said = RwSignal::new(None::<&'static str>);
    let head = Stack::horizontal()
        .children((
            button(
                Some(icon::SETTINGS),
                move || if is_open.get() { "Close environments" } else { "Manage environments" }.into(),
                Emphasis::Plain,
                || true,
                move || {
                    is_open.update(|is_open| *is_open = !*is_open);
                    if is_open.get_untracked() {
                        looker.look_at_tools(provider.get_untracked());
                    }
                },
            ),
            button(
                None,
                move || said.get().unwrap_or("Check the installation").into(),
                Emphasis::Quiet,
                move || !doing.is_busy.get(),
                move || {
                    let done = doing.begin();
                    last.set(None);
                    said.set(Some("Checking…"));
                    checker.change_tools(
                        provider.get_untracked(),
                        "check_installation",
                        serde_json::json!({}),
                        move |result| {
                            said.set(Some(if result.is_ok() {
                                "Everything is in order"
                            } else {
                                "Something is wrong"
                            }));
                            done(result);
                        },
                    );
                },
            ),
        ))
        .style(|s| s.gap(8.0).items_center());
    let (list, progress, adding) = (shell.clone(), assistant.clone(), act.clone());
    let doer = act.clone();
    let rows = Stack::vertical()
        .children(move || {
            if !is_open.get() {
                return Vec::new();
            }
            let Some(said) = list.assistant.known(provider.get()).tools.get() else {
                return vec![about("Looking…").into_any()];
            };
            let of = |name: &str| said[name].as_array().cloned().unwrap_or_default();
            let (tools, packages) = (of("tools"), of("packages"));
            let used: u64 = tools
                .iter()
                .chain(&packages)
                .filter(|one| stands(one) != Stands::Absent)
                .filter_map(|one| one["bytes"].as_u64())
                .sum();
            let words =
                format!("{} used. All projects share what is here.", exposition_workspace::lemma::said::bytes(used));
            let tools = tools.iter().map(|one| component(&list, one, false, doing, &doer).into_any());
            let packages = packages.iter().map(|one| component(&list, one, true, doing, &doer).into_any());
            std::iter::once(about(words).into_any()).chain(tools).chain(packages).collect()
        })
        .style(move |s| s.width_full().min_width(0.0).gap(4.0).apply_if(!is_open.get(), |s| s.hide()));
    let add = move || {
        let names: Vec<String> =
            wanted.get_untracked().split([' ', ',']).filter(|one| !one.is_empty()).map(Into::into).collect();
        if !names.is_empty() {
            wanted.set(String::new());
            adding("add_tool", serde_json::json!({ "packages": names }));
        }
    };
    let more = Stack::horizontal()
        .children((
            input(wanted, "networkx", "Packages from PyPI", 220.0),
            button(
                Some(icon::PLUS),
                || "Install from PyPI".into(),
                Emphasis::Plain,
                move || !doing.is_busy.get() && !wanted.with(|one| one.trim().is_empty()),
                add,
            ),
        ))
        .style(move |s| s.gap(8.0).items_center().apply_if(!is_open.get(), |s| s.hide()));
    let (shown, ending) = (progress.clone(), progress);
    let busy = Stack::horizontal()
        .children((
            text(move || {
                let progress = shown.engines.side(provider.get()).progress.get();
                progress.unwrap_or_else(|| "Working…".into())
            })
            .style(|s| s.color(theme::muted()).font_size(12.5)),
            button(
                None,
                || "Cancel".into(),
                Emphasis::Quiet,
                || true,
                move || ending.engines.cancel(provider.get_untracked()),
            ),
        ))
        .style(move |s| s.gap(8.0).items_center().apply_if(!doing.is_busy.get(), |s| s.hide()));
    let can_retry = move || !doing.is_busy.get() && doing.trouble.with(Option::is_some) && last.with(Option::is_some);
    let retry = button(
        Some(icon::REFRESH),
        || "Retry".into(),
        Emphasis::Plain,
        || true,
        move || {
            if let Some((op, fields)) = last.get_untracked() {
                act(op, fields);
            }
        },
    );
    let trouble = Stack::horizontal()
        .children((doing.view(), Stack::new().children(retry).style(move |s| s.apply_if(!can_retry(), |s| s.hide()))))
        .style(|s| s.width_full().min_width(0.0).gap(10.0).items_center());
    Stack::vertical().children((head, rows, more, busy, trouble)).style(|s| s.width_full().min_width(0.0).gap(8.0))
}

/// Has Lemma get or remove something.
type Act = Rc<dyn Fn(&'static str, Value)>;

/// How something stands that programs can use.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stands {
    Ready,
    Broken,
    Absent,
}

fn stands(one: &Value) -> Stands {
    match one["state"].as_str() {
        Some("ready") => Stands::Ready,
        Some("old" | "damaged" | "unfinished") => Stands::Broken,
        Some(_) => Stands::Absent,
        None if one["installed"] == false => Stands::Absent,
        None => Stands::Ready,
    }
}

/// What to know before something large is fetched. `None` for what is small.
fn is_it_worth_it(one: &Value) -> Option<String> {
    const LARGE: u64 = 50 * 1024 * 1024;
    let size = |key: &str| one[key].as_u64().map(exposition_workspace::lemma::said::bytes);
    let name = one["name"].as_str().unwrap_or_default();
    let (down, disk) = (size("downloads"), size("unpacked"));
    if !["cpp", "lean", "mathlib"].contains(&name) && one["downloads"].as_u64().is_none_or(|size| size < LARGE) {
        return None;
    }
    let from = one["from"].as_str().map(|from| format!(" from {from}")).unwrap_or_default();
    let first = match (down, disk) {
        (Some(down), Some(disk)) => format!("About {down} to download{from}, and {disk} on the disk."),
        (Some(down), None) => format!("About {down} to download{from}. It takes more on the disk."),
        _ => "This is large, and how large is not known beforehand.".into(),
    };
    let needs = if name == "mathlib" { " It needs Lean, so install that first." } else { "" };
    Some(format!("{first}{needs} All projects share it. You can cancel at any time and remove it later."))
}

/// A tool or a package, with what can be done about it.
fn component(shell: &Rc<Shell>, one: &Value, is_package: bool, doing: Doing, act: &Act) -> impl IntoView + use<> {
    let word = |key: &str| one[key].as_str().unwrap_or_default().to_owned();
    let (name, now) = (word("name"), stands(one));
    let title = if word("title").is_empty() { name.clone() } else { word("title") };
    let size = |key: &str| one[key].as_u64().map(exposition_workspace::lemma::said::bytes);
    let in_use = one["in_use"] == true;
    let state = match one["state"].as_str().unwrap_or_default() {
        "old" => "An older version is installed",
        "damaged" => "Damaged",
        "unfinished" => "Not complete",
        _ if now == Stands::Ready && in_use => "Installed, in use right now",
        _ if now == Stands::Ready => "Installed",
        _ => "Not installed",
    };
    let size = match now {
        Stands::Absent => size("downloads").or(size("bytes")).map(|size| format!("about {size} to download")),
        _ => size("bytes"),
    };
    let words = [Some(state.to_owned()), Some(word("version")), size, Some(word("from"))];
    let words = words.into_iter().flatten().filter(|one| !one.is_empty()).collect::<Vec<_>>().join(" · ");
    let fields = |is_repair: bool| {
        let list = serde_json::json!([name]);
        let mut fields =
            if is_package { serde_json::json!({ "packages": list }) } else { serde_json::json!({ "names": list }) };
        if is_repair {
            fields["repair"] = true.into();
        }
        fields
    };
    let free = move || !doing.is_busy.get();
    let way = |label: &'static str, is_repair: bool| {
        let (act, fields, shell) = (act.clone(), fields(is_repair), shell.clone());
        let warning = (!is_repair).then(|| is_it_worth_it(one)).flatten();
        let title = title.clone();
        let press = move || {
            let (act, fields) = (act.clone(), fields.clone());
            match &warning {
                None => act("add_tool", fields),
                Some(warning) => shell.ask(
                    Question::new(format!("Install {title}?"), warning.clone(), "Cancel")
                        .or("Install", move |_: &Rc<Shell>| act("add_tool", fields.clone())),
                ),
            }
        };
        button(None, move || label.into(), Emphasis::Quiet, free, press).into_any()
    };
    let mut ways = match now {
        Stands::Absent => vec![way("Install", false)],
        Stands::Broken => vec![way("Repair", true)],
        Stands::Ready => vec![way("Repair", true)],
    };
    if now != Stands::Absent {
        let (shell, act, title) = (shell.clone(), act.clone(), title.clone());
        let gone =
            if is_package { serde_json::json!({ "package": name }) } else { serde_json::json!({ "name": name }) };
        let remove = button(
            None,
            || "Remove".into(),
            Emphasis::Quiet,
            move || free() && !in_use,
            move || {
                let (act, gone) = (act.clone(), gone.clone());
                let text = "All projects share it, so it is gone for all of them. It can be installed again. Your files, \
                            results and conversations stay.";
                shell.ask(
                    Question::new(format!("Remove {title}?"), text, "Cancel")
                        .or("Remove", move |_: &Rc<Shell>| act("remove_tool", gone.clone())),
                );
            },
        );
        ways.push(remove.into_any());
    }
    let terms = word("terms");
    piece(title, words, terms, Stack::horizontal().children(ways).style(|s| s.flex_shrink(0.0).gap(4.0)))
}

fn piece(name: String, words: String, terms: String, act: impl IntoView + 'static) -> impl IntoView {
    Stack::horizontal()
        .children((
            Stack::vertical()
                .children((
                    with_live_tip(Label::new(name).style(|s| s.medium().font_size(13.0)), move || terms.clone()),
                    Label::new(words).style(|s| s.color(theme::muted()).font_size(12.0).min_width(0.0).wrapped()),
                ))
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).gap(1.0)),
            act,
        ))
        .style(|s| s.width_full().min_width(0.0).gap(10.0).padding_vert(4.0).items_center())
}

fn helpers(assistant: &Rc<Assistant>) -> impl IntoView + use<> {
    let leave = leaves(assistant.choices, |one| one.helpers, |one, now| one.helpers = now, ["Off", "Ask", "Auto"]);
    setting(
        "Helpers",
        "Somebody else with the same model and the same account looks at a part, works the question out alone or looks for \
         errors. That shares the limits of the question. Agreement is no proof.",
        leave,
    )
}

fn public(assistant: &Rc<Assistant>) -> impl IntoView + use<> {
    let choices = assistant.choices;
    let ways = [(Web::Cached, "Saved pages"), (Web::Live, "Live pages")].map(|(web, label)| {
        segment(label, move || choices.with(|one| one.web) == web, move || choices.update(|one| one.web = web))
            .into_any()
    });
    row(
        "Public search",
        "Only in a conversation that you begin with Look up publicly. A conversation about a project never searches. \
         Anthropic has live pages only, and asks you before the first time.",
        segment_row(ways.into_iter().collect()),
    )
}

/// What is kept of all this, and where.
fn kept() -> impl IntoView {
    group(
        "What is kept on this computer",
        "Conversations, files that programs leave and what was looked up are in the folder of eXposition below your local \
         application data. Whoever can use your Windows account can read them: they are not encrypted. Keys and sign-ins are \
         there as well, encrypted by Windows for your account. An update of Lemma can leave a copy of the conversations from before it, \
         and to delete a conversation does not remove such a copy. Lemma on the command line has its own conversations, keys \
         and sign-ins.",
        Vec::new(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_things_are_fetched_only_after_their_size_was_said() {
        let asks = |one: Value| is_it_worth_it(&one);
        let mathlib = serde_json::json!({ "name": "mathlib", "downloads": 482_608_812_u64, "unpacked": 6_492_508_408_u64,
            "from": "cache.mathlib.org" });
        let said = asks(mathlib).expect("a question");
        assert!(said.contains("460.3 MB to download from cache.mathlib.org, and 6.0 GB on the disk"), "{said}");
        assert!(asks(serde_json::json!({ "name": "lean" })).is_some_and(|said| said.contains("not known")));
        assert!(asks(serde_json::json!({ "name": "torch", "downloads": 130_000_000 })).is_some());
        assert_eq!(asks(serde_json::json!({ "name": "numpy", "downloads": 13_000_000 })), None);
    }

    #[test]
    fn a_key_is_wiped_and_never_moves_while_it_is_typed() {
        let typed = Secret::default();
        typed.add(" sk-synthetic\n");
        let at = typed.bytes.borrow().as_ptr();
        typed.add(&"x".repeat(2000));
        assert_eq!(typed.bytes.borrow().len(), LONGEST_KEY);
        assert_eq!(typed.bytes.borrow().as_ptr(), at);
        typed.remove_last();
        assert_eq!(typed.count.get_untracked(), LONGEST_KEY - 1);
        let key = typed.take();
        assert!(key.starts_with("sk-synthetic") && typed.bytes.borrow().is_empty());
        typed.add("more");
        typed.clear();
        assert_eq!(typed.count.get_untracked(), 0);
    }
}
