//! The cards of what is attached to a question, the ways to attach something, and the page
//! that a card opens.

use std::rc::Rc;

use exposition_workspace::lemma::papers::Form;
use exposition_workspace::lemma::said::bytes;
use exposition_workspace::project::{self, Kind};
use floem::prelude::*;
use floem::ui_events::keyboard::Modifiers;
use floem::views::TextInput;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::{SimpleStyling, WrapMethod};
use floem::{AnyView, Clipboard, FileDialog};

use crate::answer::{enlarge, label_line};
use crate::assistant::choices::Leave;
use crate::assistant::materials::{Material, Seen, Stand, is_long};
use crate::assistant::records::Kept;
use crate::assistant::thread::Thread;
use crate::edits::plane;
use crate::menu::Menu;
use crate::restoring::checkbox;
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, file_icon, icon, icon_button, icon_of, keep_caret, maybe, press_button, quiet_scroll, spacer,
    text, with_live_tip,
};

/// How many files of a project are looked at, and how many rows are shown of them.
const WALKED: usize = 20_000;
const ROWS: usize = 200;

// Ways to attach something

/// The menu of the button beside the message.
pub fn menu(shell: &Rc<Shell>, thread: &Rc<Thread>) -> Menu {
    let (files, project, results) = (thread.clone(), thread.clone(), thread.clone());
    let mut menu = Menu::default().row("Attach files…", "", move |shell| choose_files(shell, &files));
    if thread.project.is_some() {
        menu = menu.row("From project…", "", move |shell| choose_from_project(shell, &project));
    }
    menu = menu.row("From previous results…", "", move |shell| choose_result(shell, &results));
    let Some(project) = thread.project.clone().filter(|_| thread.with_project.get_untracked()) else { return menu };
    let is_on = shell.assistant.reads_beyond(&project);
    menu.rule().choice("Read linked papers elsewhere", "", is_on, move |shell| {
        shell.assistant.let_read_beyond(&project, !is_on);
    })
}

fn choose_files(shell: &Rc<Shell>, thread: &Rc<Thread>) {
    let (shell, thread) = (shell.clone(), thread.clone());
    FileDialog::new().title("Attach files").multi_selection().open(move |chosen| {
        if let Some(chosen) = chosen {
            shell.assistant.attach_paths(&thread, chosen.paths());
        }
    });
}

/// Take in what was copied, if it is better off beside the message: files, a picture or a
/// long text. Otherwise the message gets it as usual.
pub fn paste(shell: &Rc<Shell>, thread: &Rc<Thread>) -> bool {
    let files = Clipboard::get_file_list().unwrap_or_default();
    if !files.is_empty() {
        return shell.assistant.attach_paths(thread, &files) || thread.notice.with_untracked(Option::is_some);
    }
    match Clipboard::get_contents().ok().filter(|text| !text.is_empty()) {
        Some(text) => paste_text(shell, thread, &text),
        None => {
            let picture = exposition_workspace::lemma::attached::copied_picture();
            picture.is_some_and(|picture| {
                shell.assistant.attach_picture(thread, &picture);
                true
            })
        }
    }
}

pub fn paste_text(shell: &Rc<Shell>, thread: &Rc<Thread>, text: &str) -> bool {
    !thread.is_public && is_long(text) && shell.assistant.attach_text(thread, text)
}

/// Write what was copied into the message, however long it is.
pub fn paste_plain(thread: &Thread) {
    if let Ok(text) = Clipboard::get_contents() {
        thread.write(&text);
    }
}

// The cards

/// What is attached, above the message.
pub fn cards(shell: &Rc<Shell>, thread: &Rc<Thread>) -> impl IntoView + use<> {
    let (materials, removed) = (thread.materials, thread.removed);
    let sent = Memo::new(move |_| materials.with(|all| all.iter().filter(|one| one.is_sent.get()).count()));
    let new = move || {
        let mut all = materials.get();
        all.retain(|one| !one.is_sent.get());
        all
    };
    let has_new = Memo::new(move |_| materials.with(|all| all.iter().any(|one| !one.is_sent.get())));
    let (one, two) = ((shell.clone(), thread.clone()), (shell.clone(), thread.clone()));
    let list = quiet_scroll(Scroll::new(
        Stack::horizontal()
            .keyed_children(new, |one| one.number, move |material| card(&one.0, &one.1, &material))
            .style(|s| s.width_full().min_width(0.0).flex_wrap(floem::taffy::FlexWrap::Wrap).gap(6.0)),
    ))
    .style(move |s| s.width_full().max_height(118.0).min_height(0.0).apply_if(!has_new.get(), |s| s.hide()));
    let (shell, in_thread) = two;
    let row = Stack::horizontal()
        .children(move || {
            let mut row: Vec<AnyView> = Vec::new();
            if sent.get() > 0 {
                row.push(earlier(&shell, &in_thread, sent.get()));
            }
            if let Some((_, gone)) = removed.get() {
                row.push(taken_away(&shell, &in_thread, &gone));
            }
            row
        })
        .style(move |s| {
            let s = s.width_full().min_width(0.0).gap(8.0).items_center();
            s.apply_if(sent.get() == 0 && removed.with(Option::is_none), |s| s.hide())
        });
    Stack::vertical().children((list, row)).style(move |s| {
        let s = s.width_full().min_width(0.0).gap(6.0);
        s.apply_if(!has_new.get() && sent.get() == 0 && removed.with(Option::is_none), |s| s.hide())
    })
}

/// The files that went with an earlier question, and that the next ones have as well.
fn earlier(shell: &Rc<Shell>, thread: &Rc<Thread>, count: usize) -> AnyView {
    let (shell, thread) = (shell.clone(), thread.clone());
    let words = if count == 1 { "1 file from before".to_owned() } else { format!("{count} files from before") };
    press_button()
        .children((icon(icon::BOOK_OPEN, 13.0, theme::muted), Label::new(words)))
        .on_click(move |_| all(&shell, &thread))
        .accessible_label("Show the files of this conversation")
        .style(|s| {
            s.height(24.0)
                .gap(6.0)
                .padding_horiz(8.0)
                .items_center()
                .border_radius(6.0)
                .font_size(12.0)
                .color(theme::muted())
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        })
        .into_any()
}

fn taken_away(shell: &Rc<Shell>, thread: &Rc<Thread>, gone: &Material) -> AnyView {
    let (shell, thread) = (shell.clone(), thread.clone());
    let words = format!("Removed {}", gone.name.get_untracked());
    let undo = press_button()
        .children(Label::new("Undo"))
        .on_click(move |_| {
            shell.assistant.put_material_back(&thread);
            thread.focus_composer();
        })
        .style(|s| {
            s.height(24.0)
                .padding_horiz(7.0)
                .items_center()
                .border_radius(6.0)
                .medium()
                .color(theme::accent_text())
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    Stack::horizontal()
        .children((Label::new(words).style(|s| s.min_width(0.0).text_ellipsis().color(theme::muted())), undo))
        .style(|s| s.min_width(0.0).gap(4.0).items_center().font_size(12.0))
        .into_any()
}

/// What a file is, in a few words.
fn about(seen: &Seen) -> String {
    let pages = |one: &str, many: &str| match seen.pages {
        1 => one.to_owned(),
        count => many.replace("{}", &count.to_string()),
    };
    match seen.form {
        _ if seen.closed.is_some() => bytes(seen.bytes),
        Form::Pdf => pages("1 page", "{} pages"),
        Form::Table => match seen.parts.len() {
            1 => "1 sheet".into(),
            count => format!("{count} sheets"),
        },
        Form::Text if !seen.parts.is_empty() => format!("{} columns", seen.parts.len()),
        _ => bytes(seen.bytes),
    }
}

/// Something that is on or off, with its words.
fn toggle(
    label: impl Fn() -> String + 'static,
    is_on: impl Fn() -> bool + Copy + 'static,
    can_be: impl Fn() -> bool + Copy + 'static,
    act: impl Fn() + 'static,
) -> impl IntoView {
    let label = Memo::new(move |_| label());
    press_button()
        .children((
            icon_of(
                move || if is_on() { icon::CHECK } else { icon::SQUARE },
                12.0,
                move || if is_on() { theme::accent_text() } else { theme::subtle() },
            ),
            text(move || label.get()),
        ))
        .on_click(move |_| {
            if Effect::untrack(can_be) {
                act();
            }
        })
        .semantics(move |node| {
            node.set_label(label.get());
            node.set_toggled(is_on().into());
        })
        .style(move |s| {
            s.height(22.0)
                .gap(5.0)
                .padding_horiz(5.0)
                .items_center()
                .border_radius(5.0)
                .font_size(11.5)
                .color(if is_on() { theme::text() } else { theme::muted() })
                .apply_if(!can_be(), |s| s.color(theme::subtle()))
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        })
}

fn card(shell: &Rc<Shell>, thread: &Rc<Thread>, material: &Rc<Material>) -> impl IntoView + use<> {
    let one = material.clone();
    // What is wrong with it, or what it is.
    let state = Memo::new(move |_| {
        if let Some(reason) = one.trouble.get() {
            return (true, reason);
        }
        match one.stand.get() {
            Stand::Reading => (false, "Reading…".into()),
            Stand::Trouble(reason) => (true, reason),
            Stand::Ready(_) if one.is_other() => (true, "Changed since it was attached".into()),
            Stand::Ready(seen) => match seen.closed {
                Some(reason) => (true, reason.to_owned()),
                None => (false, about(&seen)),
            },
        }
    });
    let name = material.name;
    let (open_in, opened) = ((shell.clone(), thread.clone()), material.clone());
    let sign = Stack::new().children(move || vec![file_icon(&name.get()).into_any()]);
    let go = press_button()
        .children((
            sign.style(|s| s.flex_shrink(0.0)),
            text(move || name.get()).style(|s| s.medium().min_width(0.0).text_ellipsis()),
            text(move || state.get().1).style(move |s| {
                let color = if state.get().0 { theme::warning().text } else { theme::muted() };
                s.color(color).min_width(40.0).max_width(150.0).text_ellipsis()
            }),
        ))
        .on_click(move |_| page(&open_in.0, &open_in.1, &opened))
        .semantics(move |node| node.set_label(format!("{}, {}. Show it", name.get(), state.get().1)))
        .style(|s| s.gap(6.0).min_width(0.0).flex_grow(1.0).items_center().border_radius(5.0).focus_ring());
    let go = with_live_tip(go, move || if state.get().0 { state.get().1 } else { String::new() });
    let (assistant, in_thread, gone) = (shell.assistant.clone(), thread.clone(), material.clone());
    let remove = icon_button(icon::X, "Remove from the question", move || {
        assistant.remove_material(&in_thread, &gone);
        in_thread.focus_composer();
    });
    let head = Stack::horizontal().children((go.into_view().style(|s| s.flex_grow(1.0).min_width(0.0)), remove));
    Stack::vertical()
        .children((
            head.style(|s| s.width_full().min_width(0.0).gap(2.0).items_center()),
            uses(shell, thread, material).style(|s| s.width_full().min_width(0.0).gap(4.0)),
        ))
        .accessible_label(format!("Attached: {}", name.get_untracked()))
        .style(move |s| {
            s.width(284.0)
                .max_width_full()
                .min_width(0.0)
                .gap(1.0)
                .padding_left(8.0)
                .padding_right(2.0)
                .padding_vert(3.0)
                .border_radius(8.0)
                .font_size(12.5)
                .background(theme::surface())
                .ring(if state.get().0 { theme::warning().text } else { theme::border() })
        })
}

/// The two things that a file can be for, each on its own.
fn uses(shell: &Rc<Shell>, thread: &Rc<Thread>, material: &Rc<Material>) -> Stack {
    let (in_chat, stand) = (material.in_chat, material.stand);
    let can_read = move || stand.with(|stand| !matches!(stand, Stand::Ready(seen) if seen.closed.is_some()));
    let read = toggle(
        || "Read in chat".into(),
        move || in_chat.get(),
        can_read,
        move || {
            in_chat.update(|is_on| *is_on = !*is_on);
        },
    );
    let (assistant, thread, one) = (shell.assistant.clone(), thread.clone(), material.clone());
    let (inputs, handing, chosen) = (material.inputs, material.handing, material.chosen);
    let two = material.clone();
    let is_on = Memo::new(move |_| two.is_for_programs());
    let is_getting_ready = material.is_getting_ready;
    let label = move || match handing.with(|all| all.first().map(|one| one.done.get())) {
        Some(done) => format!("Copying… {done} %"),
        None if is_getting_ready.get() => "Copying…".into(),
        None if inputs.with(Vec::is_empty) => "Use in calculations".into(),
        None => match stand.with(|stand| if let Stand::Ready(seen) = stand { seen.parts.len() } else { 0 }) {
            0 => "In calculations".into(),
            all => format!("In calculations · {} of {all}", chosen.with(Vec::len)),
        },
    };
    let programs = toggle(
        label,
        move || is_on.get(),
        || true,
        move || {
            let is_wanted = !is_on.get_untracked();
            assistant.use_in_programs(&thread, &one, is_wanted);
        },
    );
    Stack::horizontal().children((read, programs))
}

// Pages

fn quiet(words: impl Into<String>) -> AnyView {
    Label::new(words.into())
        .style(|s| s.color(theme::muted()).font_size(12.5).line_height(1.5).max_width_full().text_wrap())
        .into_any()
}

/// Everything that is attached in this conversation.
pub fn all(shell: &Rc<Shell>, thread: &Rc<Thread>) {
    let (shell, one) = (shell.clone(), thread.clone());
    enlarge(thread, "Files of this conversation".into(), move || {
        let (shell, thread, materials) = (shell.clone(), one.clone(), one.materials);
        Stack::vertical()
            .children((
                quiet("The next question has all of these. What was read before stays in the conversation."),
                Stack::horizontal()
                    .keyed_children(
                        move || materials.get(),
                        |one| one.number,
                        move |material| card(&shell, &thread, &material),
                    )
                    .style(|s| s.width_full().min_width(0.0).flex_wrap(floem::taffy::FlexWrap::Wrap).gap(8.0)),
            ))
            .style(|s| s.width_full().min_width(0.0).gap(12.0))
            .into_any()
    });
}

/// The page of a card: what it is, what becomes of it, and what is in it.
pub fn page(shell: &Rc<Shell>, thread: &Rc<Thread>, material: &Rc<Material>) {
    let (shell, one, material) = (shell.clone(), thread.clone(), material.clone());
    let title = material.name.get_untracked();
    enlarge(thread, title, move || view(&shell, &one, &material));
}

fn view(shell: &Rc<Shell>, thread: &Rc<Thread>, material: &Rc<Material>) -> AnyView {
    let name = TextInput::new_rw(material.name).accessible_label("What this is called").style(|s| {
        s.width(280.0)
            .max_width_full()
            .height(28.0)
            .padding_horiz(8.0)
            .border_radius(6.0)
            .background(theme::surface())
            .ring(theme::border())
            .color(theme::text())
            .font_size(13.0)
    });
    let more = material.kept.as_ref().map(|kept| crate::evidence::more(shell, thread, thread.provider, kept));
    let head = Stack::horizontal()
        .children((name, uses(shell, thread, material)))
        .children(maybe(more))
        .style(|s| s.width_full().min_width(0.0).gap(10.0).items_center());
    let who = thread.provider.name();
    let (one, two, choices) = (material.clone(), material.clone(), thread.choices);
    let shared = text(move || {
        let read = match one.in_chat.get() {
            true => format!("Lemma can read this in the conversation. What it reads goes to {who}."),
            false => "Lemma does not read this in the conversation.".into(),
        };
        let programs = match one.has_programs() {
            true if choices.with(|one| one.programs.leave == Leave::Off) => {
                " Programs have a copy, but they are turned off in the options below the message.".into()
            }
            true => format!(" Programs have a copy. What they print of it goes to {who}."),
            false => " Programs have no copy of it.".into(),
        };
        read + &programs
    })
    .style(|s| s.color(theme::muted()).font_size(12.5).line_height(1.5).max_width_full().text_wrap());
    let state = {
        let (assistant, thread) = (shell.assistant.clone(), thread.clone());
        Stack::vertical().style(|s| s.width_full().min_width(0.0).gap(8.0)).children(move || {
            let mut rows: Vec<AnyView> = Vec::new();
            let trouble = two.trouble.get().or_else(|| match two.stand.get() {
                Stand::Trouble(reason) => Some(reason),
                Stand::Ready(seen) => seen.closed.map(str::to_owned),
                Stand::Reading => None,
            });
            rows.extend(trouble.map(|words| label_line(icon::WARNING, theme::warning, words).into_any()));
            if two.is_other() {
                let words = "The file has changed since you attached it.".to_owned();
                rows.push(label_line(icon::WARNING, theme::warning, words).into_any());
                let (assistant, thread, one) = (assistant.clone(), thread.clone(), two.clone());
                let take = button(
                    None,
                    || "Use it as it is now".into(),
                    Emphasis::Plain,
                    || true,
                    move || {
                        assistant.take_as_it_is(&thread, &one);
                    },
                );
                rows.push(Stack::horizontal().children(take).into_any());
            }
            rows
        })
    };
    let (shell, thread, material) = (shell.clone(), thread.clone(), material.clone());
    let origin = match (&material.from, &material.kept) {
        (Some(path), _) => Some(format!(
            "The text of {} as it was on the screen when you attached it.",
            path.file_name().unwrap_or_default().to_string_lossy()
        )),
        (None, Some(kept)) => Some(format!("A result that Lemma keeps ({}).", kept.item)),
        (None, None) => None,
    };
    let stand = material.stand;
    let inside = Stack::vertical().style(|s| s.width_full().min_width(0.0).gap(12.0)).children(move || {
        let Stand::Ready(seen) = stand.get() else { return vec![quiet("Reading the file…")] };
        let mut parts: Vec<AnyView> = Vec::new();
        parts.extend(seen.title.as_ref().map(|title| quiet(format!("“{title}”"))));
        if !seen.parts.is_empty() {
            parts.push(choice(&shell, &thread, &material, &seen));
        }
        parts.push(content(&shell, &thread, &material, &seen));
        parts
    });
    Stack::vertical()
        .children((head, shared))
        .children(maybe(origin.map(quiet)))
        .children((state, inside))
        .style(|s| s.width_full().min_width(0.0).gap(12.0))
        .into_any()
}

/// Which columns or sheets programs get.
fn choice(shell: &Rc<Shell>, thread: &Rc<Thread>, material: &Rc<Material>, seen: &Seen) -> AnyView {
    let chosen = material.chosen;
    let what = if seen.has_sheets() { "sheets" } else { "columns" };
    let title = Label::new(format!("For calculations: which {what}?")).style(|s| s.medium().font_size(13.0));
    let rows = seen.parts.iter().enumerate().map(|(at, name)| {
        let is_on = RwSignal::new(chosen.with_untracked(|all| all.contains(&at)));
        let (assistant, thread, one) = (shell.assistant.clone(), thread.clone(), material.clone());
        Effect::new(move |was: Option<bool>| {
            let now = is_on.get();
            if was.is_some_and(|was| was != now) {
                Effect::untrack(|| {
                    chosen.update(|all| {
                        all.retain(|one| *one != at);
                        if now {
                            all.push(at);
                            all.sort_unstable();
                        }
                    });
                    // What programs have is another copy from now on.
                    if one.is_for_programs() {
                        let has_any = chosen.with_untracked(|all| !all.is_empty());
                        assistant.use_in_programs(&thread, &one, has_any);
                    }
                });
            }
            now
        });
        let name = if name.trim().is_empty() { format!("Column {}", at + 1) } else { name.clone() };
        checkbox(is_on, name, "").0
    });
    let rows: Vec<AnyView> = rows.collect();
    Stack::vertical()
        .children((
            title,
            quiet_scroll(Scroll::new(
                Stack::vertical().children(rows).style(|s| s.width_full().min_width(0.0).gap(4.0)),
            ))
            .style(|s| s.width_full().max_height(160.0).min_height(0.0)),
        ))
        .style(|s| plane(s).padding(12.0).gap(8.0))
        .into_any()
}

fn content(shell: &Rc<Shell>, thread: &Rc<Thread>, material: &Rc<Material>, seen: &Seen) -> AnyView {
    let path = material.path.get_untracked();
    match seen.form {
        _ if material.is_pasted => editor(shell, thread, material),
        Form::Pdf => {
            let shell = shell.clone();
            let open = button(
                Some(icon::BOOK_OPEN),
                || "Open the PDF".into(),
                Emphasis::Plain,
                || true,
                move || {
                    shell.open_reference(&path);
                },
            );
            Stack::horizontal().children(open).into_any()
        }
        Form::Picture => match std::fs::read(&path) {
            Ok(picture) => Img::new(move || picture.clone()).style(|s| s.max_width_full().max_height(420.0)).into_any(),
            Err(_) => quiet("The picture cannot be shown."),
        },
        _ if seen.start.is_empty() => quiet("There is nothing to show of it."),
        _ => {
            let is_all = seen.start.len() as u64 >= seen.bytes;
            let start = Label::new(seen.start.replace('\t', "    ")).style(|s| {
                s.font_family(theme::MONO.to_owned()).font_size(12.0).line_height(1.5).text_wrap().max_width_full()
            });
            Stack::vertical()
                .children(start)
                .children(maybe(
                    (!is_all).then(|| quiet("Only the beginning is shown here. Lemma can read all of it.")),
                ))
                .style(|s| plane(s).padding(12.0).gap(8.0))
                .into_any()
        }
    }
}

/// The text that was pasted, to be changed here.
fn editor(shell: &Rc<Shell>, thread: &Rc<Thread>, material: &Rc<Material>) -> AnyView {
    let Some(text) = shell.assistant.text_of(material) else { return quiet("The text cannot be read.") };
    // The editor ends new lines its own way. Where all of them end as on Windows, they do so again.
    let is_windows = text.contains("\r\n") && text.matches('\n').count() == text.matches("\r\n").count();
    let text = if is_windows { text.replace("\r\n", "\n") } else { text };
    let styling = || {
        let mut styling = SimpleStyling::builder();
        styling.font_family(theme::families(theme::MONO)).font_size(12).line_height(1.5);
        styling.build()
    };
    let editor = TextEditor::new(text.clone()).styling(styling()).editor_style(|s| {
        s.hide_gutter(true)
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_color(theme::text())
            .selection_color(theme::selection())
            .current_line_color(Color::TRANSPARENT)
            .scroll_beyond_last_line(false)
    });
    let document = editor.doc();
    let (written, before) = (document.clone(), RwSignal::new(text));
    let revision = document.cache_rev();
    let is_other = {
        let document = document.clone();
        Memo::new(move |_| {
            revision.track();
            before.with(|before| *before != String::from(&document.text()))
        })
    };
    let (assistant, in_thread, one) = (shell.assistant.clone(), thread.clone(), material.clone());
    let keep = button(
        None,
        || "Keep the changes".into(),
        Emphasis::Primary,
        move || is_other.get(),
        move || {
            let text = String::from(&written.text());
            let whole = if is_windows { text.replace('\n', "\r\n") } else { text.clone() };
            match assistant.edit_pasted(&in_thread, &one, &whole) {
                Ok(()) => before.set(text),
                Err(reason) => one.trouble.set(Some(reason)),
            }
        },
    );
    let back = button(
        None,
        || "Discard them".into(),
        Emphasis::Plain,
        move || is_other.get(),
        move || {
            let all = Selection::region(
                0,
                document.text().len(),
                floem::views::editor::core::cursor::CursorAffinity::Backward,
            );
            document.edit_single(all, &before.get_untracked(), EditType::Other);
        },
    );
    let (assistant, in_thread, one) = (shell.assistant.clone(), thread.clone(), material.clone());
    let inline = button(
        None,
        || "Paste as plain text".into(),
        Emphasis::Plain,
        || true,
        move || {
            in_thread.enlarged.set(None);
            assistant.put_into_message(&in_thread, &one);
            in_thread.focus_composer();
        },
    );
    let inline = with_live_tip(inline, || "Put the whole text into the message and remove this card".into());
    Stack::vertical()
        .children((
            keep_caret(editor).accessible_label("The pasted text").style(|s| {
                s.width_full()
                    .height(300.0)
                    .padding(8.0)
                    .border_radius(8.0)
                    .background(theme::surface())
                    .ring(theme::border())
                    .color(theme::text())
            }),
            Stack::horizontal().children((keep, back, spacer(), inline)).style(|s| s.width_full().gap(8.0)),
        ))
        .style(|s| s.width_full().min_width(0.0).gap(8.0))
        .into_any()
}

/// A field above rows that it narrows. `rows` gives the rows for what is typed there.
fn searched(hint: &'static str, rows: impl Fn(String) -> Vec<AnyView> + 'static) -> AnyView {
    let query = RwSignal::new(String::new());
    let input = TextInput::new_rw(query).placeholder(hint).accessible_label(hint).style(|s| {
        s.width_full()
            .height(30.0)
            .padding_horiz(9.0)
            .border_radius(7.0)
            .background(theme::surface())
            .ring(theme::border())
            .color(theme::text())
            .font_size(13.0)
    });
    let field = input.id();
    Timer::next_frame(move || field.request_focus());
    let list = Stack::vertical()
        .children(move || rows(query.get().to_lowercase()))
        .style(|s| s.width_full().min_width(0.0).gap(1.0));
    Stack::vertical().children((input, list)).style(|s| s.width_full().min_width(0.0).gap(8.0)).into_any()
}

/// A row that attaches something, and says that it is attached.
fn pick(name: &str, about: String, is_in: impl Fn() -> bool + Copy + 'static, act: impl Fn() + 'static) -> AnyView {
    let label = format!("{name}, {about}");
    press_button()
        .children((
            file_icon(name),
            Label::new(name.to_owned()).style(|s| s.min_width(0.0).text_ellipsis()),
            Label::new(about).style(|s| s.color(theme::subtle()).font_size(12.0).flex_shrink(0.0)),
            spacer(),
            Stack::new()
                .children(icon(icon::CHECK, 14.0, theme::accent_text))
                .style(move |s| s.apply_if(!is_in(), |s| s.hide())),
        ))
        .on_click(move |_| act())
        .semantics(move |node| {
            node.set_label(label.clone());
            node.set_toggled(is_in().into());
        })
        .style(|s| {
            s.width_full()
                .min_width(0.0)
                .height(28.0)
                .gap(7.0)
                .padding_horiz(8.0)
                .items_center()
                .border_radius(6.0)
                .font_size(13.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        })
        .into_any()
}

/// The files of the project, to attach some of them.
pub fn choose_from_project(shell: &Rc<Shell>, thread: &Rc<Thread>) {
    let Some(root) = thread.project.as_ref().map(|project| project.root.clone()) else { return };
    let found = RwSignal::new(None::<Rc<Vec<(String, std::path::PathBuf)>>>);
    let listed = shell.scope.create_sender(move |files| found.set(Some(Rc::new(files))));
    std::thread::spawn(move || {
        let entries = project::walk(&root, WALKED, || false);
        let files = entries.into_iter().filter(|one| !one.is_folder() && one.kind != Kind::Link);
        listed(files.map(|one| (project::relative(&root, &one.path), one.path)).collect::<Vec<_>>());
    });
    let (shell, one) = (shell.clone(), thread.clone());
    enlarge(thread, "Attach from the project".into(), move || {
        let (shell, thread) = (shell.clone(), one.clone());
        searched("Find a file", move |query| {
            let Some(files) = found.get() else { return vec![quiet("Looking…")] };
            let fits = files.iter().filter(|(name, _)| name.to_lowercase().contains(&query));
            let rows: Vec<AnyView> = fits
                .take(ROWS)
                .map(|(name, path)| {
                    let (shell, thread, own, at) = (shell.clone(), thread.clone(), thread.materials, path.clone());
                    let place = RwSignal::new(path.clone());
                    let is_in = move || {
                        own.with(|all| {
                            all.iter().any(|one| {
                                place.with(|place| {
                                    one.path.with(|path| path == place) || one.from.as_ref() == Some(place)
                                })
                            })
                        })
                    };
                    pick(name, String::new(), is_in, move || {
                        shell.assistant.attach_paths(&thread, std::slice::from_ref(&at));
                    })
                })
                .collect();
            if rows.is_empty() { vec![quiet("No file has that in its name.")] } else { rows }
        })
    });
}

/// What programs have left and what was brought before, to attach some of it.
pub fn choose_result(shell: &Rc<Shell>, thread: &Rc<Thread>) {
    let found = RwSignal::new(None::<Result<Rc<Vec<Kept>>, String>>);
    shell.assistant.every_kept(thread.provider, move |all| found.set(Some(all.map(Rc::new))));
    let (shell, one) = (shell.clone(), thread.clone());
    enlarge(thread, "Attach an earlier result".into(), move || {
        let (shell, thread) = (shell.clone(), one.clone());
        searched("Find a result", move |query| {
            let all = match found.get() {
                None => return vec![quiet("Looking…")],
                Some(Err(reason)) => return vec![label_line(icon::WARNING, theme::warning, reason).into_any()],
                Some(Ok(all)) => all,
            };
            let fits = all.iter().filter(|one| one.name.to_lowercase().contains(&query) || one.item == query);
            let rows: Vec<AnyView> = fits
                .take(ROWS)
                .map(|file| {
                    let (shell, thread, own, kept) = (shell.clone(), thread.clone(), thread.materials, file.clone());
                    let item = RwSignal::new(file.item.clone());
                    let is_in = move || {
                        let has = |one: &Rc<Material>| {
                            one.kept.as_ref().is_some_and(|kept| item.with(|item| kept.item == *item))
                        };
                        own.with(|all| all.iter().any(has))
                    };
                    let origin = if file.brought { "attached before" } else { "made by a program" };
                    let about = format!("{} · {origin} · {}", bytes(file.bytes), crate::past::moment(file.created));
                    let more = crate::evidence::more(&shell, &thread, thread.provider, file);
                    let row = pick(&file.name, about, is_in, move || shell.assistant.attach_kept(&thread, &kept));
                    Stack::horizontal()
                        .children((Stack::new().children(vec![row]).style(|s| s.flex_grow(1.0).min_width(0.0)), more))
                        .style(|s| s.width_full().min_width(0.0).gap(4.0).items_center())
                        .into_any()
                })
                .collect();
            if rows.is_empty() { vec![quiet("Lemma keeps no such file so far.")] } else { rows }
        })
    });
}

/// Whether a key pastes, and whether it does so as plain text.
pub fn pastes(key: &Key, modifiers: Modifiers) -> Option<bool> {
    let is_v = matches!(key, Key::Character(letter) if letter.eq_ignore_ascii_case("v"));
    let is_insert = *key == Key::Named(NamedKey::Insert);
    match () {
        () if is_v && modifiers == Modifiers::CONTROL => Some(false),
        () if is_v && modifiers == Modifiers::CONTROL | Modifiers::SHIFT => Some(true),
        () if is_insert && modifiers == Modifiers::SHIFT => Some(false),
        () => None,
    }
}
