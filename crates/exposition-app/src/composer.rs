//! Where a question to Lemma is written, with what it is about and how far it may go.
//!
//! What is about to be sent is all in sight here: the passage, the project, and whether
//! files may change. Each of them can be taken away again.

use std::rc::Rc;

use exposition_workspace::lemma::Engine;
use exposition_workspace::lemma::said::Count;
use floem::AnyView;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::views::editor::command::CommandExecuted;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{Document, SimpleStyling, WrapMethod};
use xvc_core::Side;

use crate::answer::{COLUMN, enlarge, leave_words};
use crate::assistant::choices::{Leave, Pays, Web};
use crate::assistant::thread::{Notice, Passage, Thread};
use crate::evidence;
use crate::materials;
use crate::menu::{Menu, menu_icon, opening};
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, icon, icon_button, icon_of, keep_caret, maybe, press_button, spacer, text, with_live_tip,
};

pub fn view(shell: &Rc<Shell>, thread: &Rc<Thread>) -> impl IntoView + use<> {
    // Below a source the answer needs the room more.
    let small = {
        let (shell, panes) = (shell.clone(), shell.panes);
        Memo::new(move |_| {
            let main = shell.session().map(|session| session.source.file.number);
            shell.tabs_show() && main.is_none_or(|main| !panes.is_in_front(main))
        })
    };
    let is_open = {
        let thread = thread.clone();
        Memo::new(move |_| thread.open_question().is_some())
    };
    let has_text = {
        let draft = thread.draft.clone();
        Memo::new(move |_| {
            draft.cache_rev().track();
            !String::from(&draft.text()).trim().is_empty()
        })
    };
    let (focused, is_public) = (RwSignal::new(false), thread.is_public);
    let sending = thread.is_sending;
    let free = move || has_text.get() && !sending.get();
    let send = |is_now: bool| {
        let (shell, thread) = (shell.clone(), thread.clone());
        move || {
            if is_now {
                shell.assistant.send_now(&thread)
            } else {
                shell.assistant.send_in(&thread)
            }
            thread.focus_composer();
        }
    };
    let now = button(None, || "Send now".into(), Emphasis::Plain, free, send(true));
    let now = with_live_tip(now, || "Add this to the question that is open (Ctrl+Enter)".into());
    // The first question after a while waits for Lemma to start.
    let is_starting = {
        let (shell, provider) = (shell.clone(), thread.provider);
        move || {
            sending.get() && shell.assistant.engines.side(provider).engine.with(|one| matches!(one, Engine::Starting))
        }
    };
    let first = button(
        Some(icon::ARROW_UP),
        move || {
            match is_open.get() {
                _ if is_starting() => "Starting…",
                true => "Queue",
                false => "Send",
            }
            .into()
        },
        Emphasis::Primary,
        free,
        send(false),
    );
    let attaching = {
        let (own, thread) = (shell.clone(), thread.clone());
        menu_icon(shell, icon::PLUS, "Attach files", move || materials::menu(&own, &thread))
            .style(move |s| s.apply_if(is_public, |s| s.hide()))
    };
    // Half of a narrow dock has no room for the words beside the signs.
    let is_tight = RwSignal::new(false);
    let sheet = Stack::vertical()
        .children((
            about(shell, thread),
            materials::cards(shell, thread),
            field(shell, thread, small, focused),
            Stack::horizontal()
                .children((
                    attaching,
                    scope(shell, thread, is_tight),
                    permission(shell, thread, is_tight),
                    options(shell, thread),
                    spacer(),
                    Stack::horizontal()
                        .children((
                            Stack::new()
                                .children(now)
                                .style(move |s| s.apply_if(!is_open.get() || !has_text.get(), |s| s.hide())),
                            first,
                        ))
                        .style(|s| s.flex_shrink(0.0).gap(6.0)),
                ))
                .style(|s| {
                    s.width_full().min_width(0.0).items_center().gap(6.0).flex_wrap(floem::taffy::FlexWrap::Wrap)
                }),
        ))
        .on_event_cont(listener::LayoutChanged, move |_, e| {
            let now = e.new_box.width() < 380.0;
            if e.new_box.width() > 0.0 && is_tight.get_untracked() != now {
                is_tight.set(now);
            }
        })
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
    thread.sheet.set(Some(sheet.id()));
    let hint = text(move || {
        if is_open.get() {
            "Enter asks it next · Ctrl+Enter adds it now · Shift+Enter for a new line"
        } else {
            "Enter to send · Shift+Enter for a new line"
        }
        .into()
    });
    Stack::vertical()
        .children((
            notices(shell, thread),
            sheet,
            Stack::horizontal().children((spacer(), hint.style(|s| s.color(theme::subtle()).font_size(11.5)))).style(
                move |s| {
                    let s = s.width_full().max_width(COLUMN + 40.0).padding_horiz(4.0);
                    s.apply_if(small.get() || is_tight.get(), |s| s.hide())
                },
            ),
        ))
        .style(|s| s.width_full().flex_shrink(0.0).items_center().gap(6.0).padding_horiz(12.0).padding_bottom(8.0))
}

fn field(shell: &Rc<Shell>, thread: &Rc<Thread>, small: Memo<bool>, focused: RwSignal<bool>) -> impl IntoView + use<> {
    let keys = KeypressMap::default();
    let assistant = shell.assistant.clone();
    let (pasting, in_thread, sending) = (shell.clone(), thread.clone(), thread.clone());
    // As large as the messages, of which this will be one.
    let size = Memo::new(|_| (14.0 * theme::chat_scale()).round());
    let styling = move || {
        let mut styling = SimpleStyling::builder();
        styling.font_family(theme::families(theme::SANS)).font_size(size.get() as usize).line_height(1.5);
        styling.build()
    };
    let editor = TextEditor::with_key_handler("", move |editor, pressed: &KeypressKey| {
        if pressed.key == Key::Named(NamedKey::Enter) && !pressed.modifiers.shift() {
            if pressed.modifiers.ctrl() {
                assistant.send_now(&sending)
            } else {
                assistant.send_in(&sending)
            }
            return CommandExecuted::Yes;
        }
        match materials::pastes(&pressed.key, pressed.modifiers) {
            Some(true) => {
                materials::paste_plain(&in_thread);
                return CommandExecuted::Yes;
            }
            Some(false) if materials::paste(&pasting, &in_thread) => return CommandExecuted::Yes,
            _ => {}
        }
        keys.handle_keypress(editor, pressed)
    })
    .use_doc(thread.draft.clone())
    .styling(Effect::untrack(styling))
    .placeholder(if thread.is_public { "What should be looked up?" } else { "Ask Lemma…" })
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
    thread.composer.replace(Some(ed.clone()));
    let styled = ed.clone();
    Effect::new(move |was: Option<()>| {
        let styling = styling();
        if was.is_some() {
            Effect::untrack(|| styled.update_styling(Rc::new(styling)));
        }
    });
    let draft = thread.draft.clone();
    let rows = Memo::new(move |_| {
        draft.cache_rev().track();
        ed.viewport.track();
        ed.last_vline().get() + 1
    });
    keep_caret(editor)
        .accessible_label("Message to Lemma")
        // An Enter that is still held from what opened this pane sends nothing.
        .on_event_with_config(listener::KeyDown, EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET }, |_, e| {
            let sends = e.event.key == Key::Named(NamedKey::Enter) && !e.event.modifiers.shift();
            if sends && e.event.repeat { EventPropagation::Stop } else { EventPropagation::Continue }
        })
        .on_event_cont(listener::FocusGained, move |_, _| focused.set(true))
        .on_event_cont(listener::FocusLost, move |_, _| focused.set(false))
        .style(move |s| {
            let rows = rows.get().clamp(if small.get() { 1 } else { 2 }, 7);
            s.width_full().height(rows as f64 * (1.5 * size.get()).round()).color(theme::text())
        })
}

// What it is about

/// The passage that the question is about, or why what is selected is not one.
fn about(shell: &Rc<Shell>, thread: &Rc<Thread>) -> impl IntoView + use<> {
    let (attached, subject, refused) = (thread.attached, thread.subject, thread.refused);
    let has_any = Memo::new(move |_| {
        attached.with(Option::is_some) || subject.with(Option::is_some) || refused.with(Option::is_some)
    });
    let (shell, thread) = (shell.clone(), thread.clone());
    Stack::vertical()
        .children(move || {
            if let Some(refused) = refused.get() {
                let parts = refused.parts.into_iter().map(|part| part_button(&shell, &thread, part).into_any());
                let why = Stack::horizontal()
                    .children((
                        icon(icon::INFO, 14.0, theme::subtle),
                        Label::new(refused.reason).style(|s| s.color(theme::muted()).wrapped()),
                        spacer(),
                        icon_button(icon::X, "Dismiss", {
                            let thread = thread.clone();
                            move || thread.refused.set(None)
                        }),
                    ))
                    .style(|s| {
                        s.width_full()
                            .gap(7.0)
                            .min_height(28.0)
                            .min_width(0.0)
                            .padding_left(8.0)
                            .items_center()
                            .font_size(12.5)
                    });
                return std::iter::once(why.into_any()).chain(parts).collect();
            }
            let passage = attached.get();
            let is_earlier = passage.is_none();
            let Some(passage) = passage.or_else(|| subject.get()) else { return Vec::new() };
            vec![chip(&shell, &thread, &passage, is_earlier).into_any()]
        })
        .style(move |s| s.width_full().min_width(0.0).gap(4.0).apply_if(!has_any.get(), |s| s.hide()))
}

fn chip(shell: &Rc<Shell>, thread: &Rc<Thread>, passage: &Passage, is_earlier: bool) -> impl IntoView + use<> {
    let (shown, one) = (shell.clone(), passage.clone());
    let now = Memo::new(move |_| {
        if !is_earlier {
            return (shown.assistant.place(&shown, &one), one.text.clone());
        }
        let (now, range) = shown.assistant.subject_shown(&shown, &one);
        let place = match range.zip(shown.open_file(&one.path)) {
            Some((range, file)) => format!("Still about {} · {}", one.file, file.lines(&range)),
            None => format!("{} · changed since, so it is left out", one.file),
        };
        (place, now.text)
    });
    let place = text(move || now.with(|now| now.0.clone()));
    let words = text(move || now.with(|now| now.1.split_whitespace().collect::<Vec<_>>().join(" ")));
    let (thread, reveal, one) = (thread.clone(), shell.clone(), passage.clone());
    let go = press_button()
        .children((
            icon(icon::TEXT_SELECT, 14.0, move || if is_earlier { theme::subtle() } else { theme::accent_text() }),
            place.style(|s| s.medium().flex_shrink(0.0)),
            words.style(|s| s.color(theme::muted()).min_width(0.0).text_ellipsis()),
        ))
        .on_click(move |_| {
            if one.is_in_paper() {
                return reveal.assistant.show_in_paper(&one);
            }
            let followed = is_earlier.then(|| Effect::untrack(|| reveal.assistant.subject_shown(&reveal, &one)).1);
            match followed.flatten().map_or_else(|| reveal.assistant.locate(&reveal, &one), Ok) {
                Ok(range) => reveal.reveal_in(&one.path, range),
                Err(reason) => reveal.say(reason),
            }
        })
        .accessible_label("Show the passage that the question is about")
        .style(|s| s.gap(7.0).min_width(0.0).items_center().border_radius(5.0).focus_ring());
    Stack::horizontal().children((go, icon_button(icon::X, "Ask without this passage", move || thread.detach()))).style(
        move |s| {
            s.gap(7.0)
                .height(28.0)
                .min_width(0.0)
                .max_width_full()
                .padding_left(8.0)
                .items_center()
                .border_radius(7.0)
                .font_size(12.5)
                .background(if is_earlier { theme::hover() } else { theme::accent_subtle() })
        },
    )
}

/// One of the parts that a selection was made of.
fn part_button(shell: &Rc<Shell>, thread: &Rc<Thread>, part: Passage) -> impl IntoView + use<> {
    let place = shell.assistant.place(shell, &part);
    let words = part.text.split_whitespace().collect::<Vec<_>>().join(" ");
    let label = format!("Ask about {place}");
    let thread = thread.clone();
    press_button()
        .children((
            icon(icon::TEXT_SELECT, 14.0, theme::accent_text),
            Label::new(place).style(|s| s.medium().flex_shrink(0.0)),
            Label::new(words).style(|s| s.color(theme::muted()).min_width(0.0).text_ellipsis()),
        ))
        .on_click(move |_| thread.attach(part.clone()))
        .accessible_label(label)
        .style(|s| {
            s.gap(7.0)
                .height(26.0)
                .min_width(0.0)
                .max_width_full()
                .padding_horiz(8.0)
                .items_center()
                .border_radius(7.0)
                .font_size(12.5)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        })
}

/// A quiet button that says how something stands, and changes it.
fn standing(
    svg: impl Fn() -> &'static str + 'static,
    label: impl Fn() -> String + 'static,
    color: impl Fn() -> Color + Copy + 'static,
    is_tight: RwSignal<bool>,
) -> Button {
    let label = Memo::new(move |_| label());
    press_button()
        .children((
            icon_of(svg, 13.0, color),
            text(move || label.get())
                .style(move |s| s.min_width(0.0).text_ellipsis().apply_if(is_tight.get(), |s| s.hide())),
        ))
        .semantics(move |node| node.set_label(label.get()))
        .style(move |s| {
            s.height(26.0)
                .min_width(0.0)
                .max_width(190.0)
                .gap(5.0)
                .padding_horiz(7.0)
                .items_center()
                .border_radius(7.0)
                .font_size(12.0)
                .medium()
                .color(color())
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        })
}

/// What Lemma may look at for the next question: the project, nothing, or the web.
fn scope(shell: &Rc<Shell>, thread: &Rc<Thread>, is_tight: RwSignal<bool>) -> impl IntoView + use<> {
    let (with_project, is_public) = (thread.with_project, thread.is_public);
    let name = thread.project.as_ref().map(|project| project.shown());
    let label = {
        let name = name.clone();
        move || match &name {
            _ if is_public => "Public search".into(),
            Some(name) if with_project.get() => name.clone(),
            _ => "No project".into(),
        }
    };
    let svg = move || if is_public { icon::SEARCH } else { icon::FOLDER };
    let button = standing(svg, label, move || if is_public { theme::warning().text } else { theme::muted() }, is_tight);
    opening(shell, button.into_any(), move || {
        let mut menu = Menu::default();
        if let Some(name) = &name {
            menu = menu
                .choice(format!("Use {name}"), "", with_project.get_untracked(), move |_| with_project.set(true))
                .choice("Ask without the project", "", !with_project.get_untracked(), move |_| with_project.set(false))
                .rule();
        }
        if is_public {
            menu = menu.note(
                "Nothing of a project is used here, and everything that is written here may be looked up.".into(),
            );
        }
        with_new(menu)
    })
}

/// The ways to begin another conversation.
pub fn with_new(menu: Menu) -> Menu {
    menu.row("New conversation", "", |shell| {
        shell.assistant.begin(true, false).focus_composer();
    })
    .row("Split right", "", |shell| shell.split_lemma(Side::Right))
    .row("Split below", "", |shell| shell.split_lemma(Side::Below))
    .row("New, without the project", "", |shell| {
        shell.assistant.begin(false, false).focus_composer();
    })
    .row("Look up publicly…", "", look_up)
}

/// Begin a conversation that may be searched for. What is written there is all that is
/// ever said in public, and the researcher sees and changes it first.
fn look_up(shell: &Rc<Shell>) {
    let before = shell.assistant.thread();
    let passage = before.attached.get_untracked().or_else(|| before.subject.get_untracked());
    let question = before.draft_text();
    let quoted = passage.map(|passage| passage.text.split_whitespace().collect::<Vec<_>>().join(" "));
    let parts: Vec<String> = [Some(question), quoted].into_iter().flatten().filter(|part| !part.is_empty()).collect();
    let thread = shell.assistant.begin(false, true);
    // It is the same question, so it is not left behind as well.
    before.set_draft("");
    let words = parts.join("\n\n");
    Timer::next_frame(move || thread.suggest(&words));
}

/// How far the next question may go with the files.
fn permission(shell: &Rc<Shell>, thread: &Rc<Thread>, is_tight: RwSignal<bool>) -> impl IntoView + use<> {
    let (assistant, one, draft) = (shell.assistant.clone(), thread.clone(), thread.draft.clone());
    let leave = Memo::new(move |_| {
        draft.cache_rev().track();
        one.choices.track();
        let text = one.draft_text();
        // Before there is a question, this is how far one may go that wants a change.
        let is_open = text.trim().is_empty() && one.leave.get().is_none();
        let leave = assistant.leave_for(&one, if is_open { "Change this." } else { &text });
        (leave, if one.leave.get().is_none() { "Auto" } else { leave_words(leave) })
    });
    let svg = move || match leave.get().0 {
        Leave::Off => icon::BOOK_OPEN,
        _ => icon::PENCIL,
    };
    let color = move || match leave.get().0 {
        Leave::Off => theme::muted(),
        _ => theme::accent_text(),
    };
    let button = with_live_tip(standing(svg, move || leave.get().1.into(), color, is_tight), move || {
        let now = match leave.get().0 {
            Leave::Off => "This question only reads.",
            Leave::Ask => "Lemma asks before each change.",
            Leave::Auto => "Lemma may change files. To delete one it always asks.",
        };
        if leave.get().1 == "Auto" { format!("The question decides. {now}") } else { now.into() }
    });
    let (with_project, has_project) = (thread.with_project, thread.project.is_some());
    let (assistant, thread) = (shell.assistant.clone(), thread.clone());
    opening(shell, button.into_any(), move || {
        let chosen = thread.leave.get_untracked();
        let project = thread.project.clone();
        let is_trusted = project.as_ref().and_then(|project| assistant.trusts(project));
        let mut menu = Menu::default();
        let ways = [
            (None, "Auto"),
            (Some(Leave::Off), leave_words(Leave::Off)),
            (Some(Leave::Ask), leave_words(Leave::Ask)),
            (Some(Leave::Auto), leave_words(Leave::Auto)),
        ];
        for (way, label) in ways {
            let (thread, project) = (thread.clone(), project.clone());
            menu = menu.choice(label, "", chosen == way, move |shell| {
                thread.leave.set(way);
                // To go further than was agreed to takes another yes.
                let most = project.as_ref().and_then(|project| shell.assistant.most_in(project)).unwrap_or(Leave::Off);
                if let Some(project) = project.as_ref().filter(|_| way.is_some_and(|way| way > most)) {
                    shell.assistant.ask_for_trust(project, |_| {});
                }
                // What is open goes by it as well from now on.
                if let (Some(way), Some(open)) = (way, Effect::untrack(|| thread.open_question())) {
                    shell.assistant.set_leave(&open, way);
                }
            });
        }
        if let Some(project) = project {
            menu = menu.rule();
            let (label, next) = match is_trusted {
                Some(true) => ("Revoke project trust", false),
                _ => ("Trust this project…", true),
            };
            menu = menu.row(label, "", move |shell| {
                if next {
                    shell.assistant.ask_for_trust(&project, |_| {})
                } else {
                    shell.assistant.set_trust(&project, Leave::Off)
                }
            });
        }
        menu
    })
    .into_view()
    .style(move |s| s.min_width(0.0).apply_if(!has_project || !with_project.get(), |s| s.hide()))
}

// How it is answered

fn options(shell: &Rc<Shell>, thread: &Rc<Thread>) -> impl IntoView + use<> {
    let (shell_then, thread) = (shell.clone(), thread.clone());
    menu_icon(shell, icon::SETTINGS, "How Lemma answers", move || options_menu(&shell_then, &thread))
}

fn options_menu(shell: &Rc<Shell>, thread: &Rc<Thread>) -> Menu {
    let chosen = thread.choices.get_untracked();
    let known = shell.assistant.known(thread.provider);
    let models = known.models.get_untracked();
    if models.is_empty() && shell.assistant.engines.side(thread.provider).is_ready() {
        // For the two menus that open from this one.
        shell.assistant.look_at_models(thread.provider);
    }
    let model = chosen.model().cloned();
    let used = models.iter().find(|one| Some(&one.model) == model.as_ref());
    let model_name = match (&model, used) {
        (None, _) => "Usual".to_owned(),
        (Some(id), None) => id.clone(),
        (Some(_), Some(one)) => {
            if one.name.is_empty() {
                one.model.clone()
            } else {
                one.name.clone()
            }
        }
    };
    let is_begun = Effect::untrack(|| !thread.is_new());
    let change = |act: fn(&mut crate::assistant::choices::Choices)| {
        let thread = thread.clone();
        move |_: &Rc<Shell>| thread.choices.update(act)
    };
    let persist = {
        let thread = thread.clone();
        move |shell: &Rc<Shell>| {
            thread.choices.update(|one| one.persist = !one.persist);
            let on = thread.choices.with_untracked(|one| one.persist);
            if let Some(open) = Effect::untrack(|| thread.open_question()) {
                shell.assistant.set_persist(&open, on);
            }
        }
    };
    let (pick, effort, one, two, three, four) =
        (thread.clone(), thread.clone(), thread.clone(), thread.clone(), thread.clone(), thread.clone());
    let word = |leave: Leave| match leave {
        Leave::Off => "Off",
        Leave::Ask => "Ask first",
        Leave::Auto => "On",
    };
    let no_programs = Effect::untrack(|| shell.assistant.engines.side(thread.provider).no_programs());
    let programs = if no_programs.is_some() { "Unavailable" } else { word(chosen.programs.leave) };
    let mut menu = Menu::default().choice("Persist until it is settled", "", chosen.persist, persist).rule();
    if is_begun {
        menu = menu.note(format!("Model: {model_name}. A conversation keeps its model."));
    } else {
        menu = menu.row("Model", model_name, move |shell| shell.show_menu_beside(model_menu(shell, &pick)));
    }
    let has_count = Effect::untrack(|| !shell.assistant.engines.side(thread.provider).is_ready())
        || Effect::untrack(|| shell.assistant.engines.side(thread.provider).has("unlimited_requests"));
    let limits = chosen.limits(has_count);
    let limits = match (limits.requests, limits.seconds, &limits.dollars) {
        (None, None, None) => "Usual".into(),
        (_, _, Some(dollars)) => format!("${dollars}"),
        (_, Some(seconds), _) => format!("{} min", seconds / 60),
        (Some(Count::Without(_)), ..) => "None".into(),
        (Some(requests), ..) => requests.said(),
    };
    menu = menu
        .row("Effort", chosen.effort.clone().unwrap_or_else(|| "Usual".into()), move |shell| {
            shell.show_menu_beside(effort_menu(shell, &effort))
        })
        .row("Limits", limits, move |_| {
            let choices = four.choices;
            enlarge(&four, "Questions from here on".into(), move || crate::connect::limits(choices).into_any());
        })
        .row("Computation", programs, move |shell| shell.show_menu_beside(programs_menu(shell, &one)))
        .row("Helpers", word(chosen.helpers), move |shell| shell.show_menu_beside(helpers_menu(&two)));
    if thread.is_public {
        let is_live = chosen.web == Web::Live;
        menu = menu
            .rule()
            .choice("Search in saved pages only", "", !is_live, change(|one| one.web = Web::Cached))
            .choice("Search live pages", "", is_live, change(|one| one.web = Web::Live));
    }
    menu = menu.rule();
    if is_begun {
        menu = menu.row("Have the last answer reviewed", "", move |shell| shell.assistant.review(&three)).row(
            "Files and checks",
            "",
            |shell| evidence::all(shell, &shell.assistant.thread()),
        );
    }
    menu.row("Lemma settings", "", |shell| shell.show_lemma_settings())
}

fn model_menu(shell: &Rc<Shell>, thread: &Rc<Thread>) -> Menu {
    let known = shell.assistant.known(thread.provider);
    let (models, chosen) = (known.models.get_untracked(), thread.choices.with_untracked(|one| one.model().cloned()));
    let set = |model: Option<String>| {
        let thread = thread.clone();
        move |_: &Rc<Shell>| thread.choices.update(|one| one.set_model(model.clone()))
    };
    let mut menu = Menu::default().choice("Usual", "", chosen.is_none(), set(None));
    for one in models.iter() {
        let name = if one.name.is_empty() { one.model.clone() } else { one.name.clone() };
        menu = menu.choice(name, "", chosen.as_ref() == Some(&one.model), set(Some(one.model.clone())));
    }
    if models.is_empty() {
        shell.assistant.look_at_models(thread.provider);
        menu = menu.note("The models are listed once Lemma runs.".into());
    }
    menu
}

fn effort_menu(shell: &Rc<Shell>, thread: &Rc<Thread>) -> Menu {
    let known = shell.assistant.known(thread.provider);
    let (chosen, model) = thread.choices.with_untracked(|one| (one.effort.clone(), one.model().cloned()));
    let efforts = known.models.with_untracked(|models| {
        let one = models.iter().find(|one| Some(&one.model) == model.as_ref()).or(models.first());
        one.map(|one| one.efforts.clone()).unwrap_or_default()
    });
    let set = |effort: Option<String>| {
        let thread = thread.clone();
        move |_: &Rc<Shell>| thread.choices.update(|one| one.effort = effort.clone())
    };
    let mut menu = Menu::default().choice("Usual", "", chosen.is_none(), set(None));
    for effort in efforts {
        let is_it = chosen.as_ref() == Some(&effort);
        menu = menu.choice(capital(&effort), "", is_it, set(Some(effort)));
    }
    menu
}

pub fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

fn programs_menu(shell: &Rc<Shell>, thread: &Rc<Thread>) -> Menu {
    let now = thread.choices.with_untracked(|one| one.programs.leave);
    let mut menu = Menu::default();
    for (leave, label) in [
        (Leave::Off, "No programs"),
        (Leave::Ask, "Ask before each program"),
        (Leave::Auto, "Run programs when useful"),
    ] {
        let thread = thread.clone();
        menu = menu.choice(label, "", now == leave, move |shell| {
            thread.choices.update(|one| one.programs.leave = leave);
            if let Some(open) = Effect::untrack(|| thread.open_question()) {
                let programs = thread.choices.with_untracked(|one| one.programs.clone());
                shell.assistant.set_programs(&open, &shell.assistant.within(&open, programs));
            }
        });
    }
    let no_programs = Effect::untrack(|| shell.assistant.engines.side(thread.provider).no_programs());
    menu.note(no_programs.unwrap_or("Programs run cut off from your files and the network.").into())
}

fn helpers_menu(thread: &Rc<Thread>) -> Menu {
    let now = thread.choices.with_untracked(|one| one.helpers);
    let mut menu = Menu::default();
    for (leave, label) in
        [(Leave::Off, "No helpers"), (Leave::Ask, "Ask before each helper"), (Leave::Auto, "Use helpers when useful")]
    {
        let thread = thread.clone();
        menu = menu.choice(label, "", now == leave, move |shell| {
            thread.choices.update(|one| one.helpers = leave);
            if let Some(open) = Effect::untrack(|| thread.open_question()) {
                shell.assistant.set_helpers(&open, leave);
            }
        });
    }
    menu.note("A helper looks at a part, works a question out alone, or looks for errors. It shares the limits.".into())
}

// What stands in the way

fn notices(shell: &Rc<Shell>, thread: &Rc<Thread>) -> impl IntoView + use<> {
    let notice = thread.notice;
    let (shell, one) = (shell.clone(), thread.clone());
    Stack::vertical()
        .children(move || maybe(notice.get().map(|notice| card(&shell, &one, notice))))
        .style(move |s| s.width_full().max_width(COLUMN + 40.0).apply_if(notice.with(Option::is_none), |s| s.hide()))
}

fn card(shell: &Rc<Shell>, thread: &Rc<Thread>, notice: Notice) -> impl IntoView + use<> {
    let (provider, pays) = (thread.provider, thread.choices.with_untracked(|one| one.pays()));
    let assistant = shell.assistant.clone();
    let mut ways: Vec<AnyView> = Vec::new();
    let words = match &notice {
        Notice::Connect(reason) => {
            let shell = shell.clone();
            ways.push(
                button(
                    Some(icon::SETTINGS),
                    || "Open Settings".into(),
                    Emphasis::Primary,
                    || true,
                    move || {
                        shell.show_lemma_settings();
                    },
                )
                .into_any(),
            );
            reason.clone()
        }
        Notice::Payer => {
            let (one, go) = (thread.clone(), assistant.clone());
            ways.push(
                button(
                    None,
                    || "Go on with this account".into(),
                    Emphasis::Primary,
                    || true,
                    move || go.agree_to_payer(&one),
                )
                .into_any(),
            );
            let label = assistant
                .known(provider)
                .accounts
                .get()
                .and_then(|all| all.of(pays).label.clone())
                .map(|label| format!(" ({label})"))
                .unwrap_or_default();
            let who = match pays {
                Pays::ApiKey => format!("the {} key{label}", provider.name()),
                Pays::Chatgpt => format!("the ChatGPT plan{label}"),
            };
            format!(
                "Another account has paid for this conversation so far. If you go on, {who} pays for everything from here \
                 on, and everything that was said here so far is sent to {} with that account.",
                provider.name()
            )
        }
        Notice::Uncapped => {
            let (one, go) = (thread.clone(), assistant.clone());
            ways.push(
                button(
                    None,
                    || "Search without a dollar limit".into(),
                    Emphasis::Primary,
                    || true,
                    move || {
                        go.search_without_cap(&one);
                    },
                )
                .into_any(),
            );
            "Nobody can say beforehand what a search costs, so Lemma cannot keep to a limit in dollars here. The limits in \
             requests and time still hold."
                .into()
        }
        Notice::OnlyLive => {
            let (one, go) = (thread.clone(), assistant.clone());
            let live =
                button(None, || "Search live pages".into(), Emphasis::Primary, || true, move || go.search_live(&one));
            ways.push(live.into_any());
            format!(
                "{} has no search in saved pages. A live search asks the web as it is now instead of copies that were kept \
                 from before.",
                thread.provider.name()
            )
        }
        Notice::Waiting(_) => "Lemma is at another question. Yours is sent as soon as that is over.".into(),
        Notice::Trouble(reason) => reason.clone(),
    };
    let closing = thread.notice;
    let is_trouble = matches!(notice, Notice::Trouble(_));
    Stack::vertical()
        .children((Stack::horizontal()
            .children((
                Stack::new()
                    .children(icon(if is_trouble { icon::WARNING } else { icon::INFO }, 15.0, move || {
                        if is_trouble { theme::warning().text } else { theme::accent_text() }
                    }))
                    .style(|s| s.padding_top(2.0).flex_shrink(0.0)),
                Label::new(words)
                    .style(|s| s.font_size(13.0).line_height(1.45).flex_grow(1.0).flex_basis(0.0).wrapped()),
                icon_button(icon::X, "Dismiss", move || closing.set(None)),
            ))
            .style(|s| s.width_full().gap(9.0).items_start()),))
        .children(maybe(
            (!ways.is_empty()).then(|| {
                Stack::horizontal().children(ways).style(|s| s.gap(8.0).padding_left(24.0).padding_bottom(2.0))
            }),
        ))
        .style(|s| {
            s.width_full()
                .gap(8.0)
                .padding_left(12.0)
                .padding_right(6.0)
                .padding_vert(8.0)
                .border_radius(12.0)
                .background(theme::raised())
                .ring(theme::border())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_begins_with_a_capital() {
        assert_eq!(capital("high"), "High");
        assert_eq!(capital(""), "");
    }
}
