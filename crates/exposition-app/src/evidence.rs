//! What is behind an answer: what the question was sent with, what was read and done,
//! files and figures, checks, helpers, sources, and what it has used.

use std::rc::Rc;

use exposition_workspace::lemma::said::{Count, Deed, Did, Exchange, Part, bytes};
use floem::AnyView;
use floem::prelude::*;
use serde_json::{Value, json};

use crate::answer::{enlarge, label_line, listing};
use crate::assistant::Assistant;
use crate::assistant::records::Kept;
use crate::assistant::thread::{Asked, Thread};
use crate::edits::plane;
use crate::menu::{Menu, menu_icon, menu_words};
use crate::reply::Room;
use crate::restoring::checkbox;
use crate::shell::Shell;
use crate::theme::{self, StyleExt, Tone};
use crate::widgets::{Emphasis, button, file_icon, icon, icon_of, press_button, quiet_scroll, spacer, text};
use crate::written::written;

// Files and figures

/// What the programs of a question have left: figures as they are, and the rest by name.
pub fn left(shell: &Rc<Shell>, thread: &Rc<Thread>, asked: &Rc<Asked>, room: Room) -> impl IntoView + use<> {
    let (kept, shell, thread, one) = (asked.left, shell.clone(), thread.clone(), asked.clone());
    Stack::vertical()
        .keyed_children(
            move || kept.get(),
            |one| one.item.clone(),
            move |file| file_view(&shell, &thread, &one, file, room),
        )
        .style(move |s| {
            s.width_full()
                .min_width(0.0)
                .gap(7.0)
                .padding_horiz(room.inset())
                .apply_if(kept.with(Vec::is_empty), |s| s.hide())
        })
}

fn file_view(shell: &Rc<Shell>, thread: &Rc<Thread>, asked: &Rc<Asked>, file: Kept, room: Room) -> AnyView {
    let row = file_row(shell, thread, asked.provider, &file);
    if !file.is_picture() || file.state != "present" {
        return row;
    }
    let bytes = RwSignal::new(None::<Rc<Vec<u8>>>);
    let is_missing = RwSignal::new(false);
    shell.assistant.picture(asked.provider, &file, move |found| match found {
        Some(found) => bytes.set(Some(found)),
        None => is_missing.set(true),
    });
    let (thread, file) = (thread.clone(), file.clone());
    let picture = Stack::new()
        .children(move || {
            let Some(found) = bytes.get() else {
                let words = if is_missing.get() { "This picture could not be read." } else { "Getting the picture…" };
                return vec![Label::new(words).style(|s| s.color(theme::reply_faint()).font_size(12.5)).into_any()];
            };
            let (thread, name, large) = (thread.clone(), file.name.clone(), found.clone());
            let small = press_button()
                .children(picture(&file.name, &found).style(move |s| s.max_width_full().max_height(300.0)))
                .on_click(move |_| {
                    let (name, large) = (name.clone(), large.clone());
                    let title = name.clone();
                    enlarge(&thread, title, move || {
                        picture(&name, &large).style(|s| s.width_full().min_width(0.0)).into_any()
                    });
                })
                .accessible_label(format!("Enlarge {}", file.name))
                .style(|s| s.min_width(0.0).border_radius(6.0).focus_ring());
            vec![small.into_any()]
        })
        .style(|s| {
            // A figure is made for paper.
            s.width_full()
                .min_width(0.0)
                .min_height(60.0)
                .padding(10.0)
                .items_center()
                .justify_center()
                .background(Color::WHITE)
        });
    let _ = room;
    Stack::vertical().children((picture, row)).style(|s| plane(s).overflow_x(floem::taffy::Overflow::Hidden)).into_any()
}

/// A drawing without anything that it takes from another file or place. What reads it would
/// open those, and a program may have written any name into it.
fn by_itself(drawing: &str) -> String {
    // A text that stands for another one could hide such a name. Nothing that draws figures
    // writes them.
    if drawing.contains("<!ENTITY") {
        return String::new();
    }
    let mut own = String::with_capacity(drawing.len());
    let mut rest = drawing;
    while let Some(at) = rest.find("href") {
        let (before, after) = rest.split_at(at + 4);
        own.push_str(before);
        rest = after;
        let value = after.trim_start().strip_prefix('=').map(str::trim_start);
        let Some((value, quote)) =
            value.and_then(|value| Some((value, value.chars().next().filter(|one| "\"'".contains(*one))?)))
        else {
            continue;
        };
        let Some(end) = value[1..].find(quote) else { return String::new() };
        let address = value[1..=end].trim_start();
        if !address.starts_with('#') && !address.starts_with("data:") {
            own.push_str("=\"\"");
            rest = &value[end + 2..];
        }
    }
    own + rest
}

fn picture(name: &str, bytes: &Rc<Vec<u8>>) -> AnyView {
    if name.to_lowercase().ends_with(".svg") {
        let text = String::from_utf8_lossy(bytes);
        return Svg::new(by_itself(&text)).style(|s| s.width(520.0).height(340.0).max_width_full()).into_any();
    }
    let bytes = bytes.to_vec();
    Img::new(move || bytes.clone()).into_any()
}

fn file_row(
    shell: &Rc<Shell>,
    thread: &Rc<Thread>,
    provider: exposition_workspace::lemma::Provider,
    file: &Kept,
) -> AnyView {
    let state = match file.state.as_str() {
        "present" => bytes(file.bytes),
        "removed" => "Removed".into(),
        _ => "Missing or changed".into(),
    };
    let more = more(shell, thread, provider, file);
    Stack::horizontal()
        .children((
            file_icon(&file.name),
            Label::new(file.name.clone()).style(|s| s.medium().min_width(0.0).text_ellipsis()),
            Label::new(state).style(|s| s.color(theme::reply_faint()).font_size(12.0).flex_shrink(0.0)),
            spacer(),
            more,
        ))
        .style(|s| {
            s.width_full()
                .min_width(0.0)
                .height(36.0)
                .gap(8.0)
                .padding_left(10.0)
                .padding_right(4.0)
                .items_center()
                .font_size(13.0)
        })
        .into_any()
}

/// What can be done with a kept file.
pub fn more(
    shell: &Rc<Shell>,
    thread: &Rc<Thread>,
    provider: exposition_workspace::lemma::Provider,
    file: &Kept,
) -> AnyView {
    let (thread, one) = (thread.clone(), file.clone());
    let more = menu_icon(shell, icon::CHEVRON_DOWN, "More about this file", move || {
        let (save, look, export, remove) = (one.clone(), one.clone(), one.clone(), one.clone());
        let (thread, place) = (thread.clone(), one.clone());
        let can_place = place.is_picture() && place.state == "present" && thread.project.is_some();
        let menu = match can_place {
            true => {
                let thread = thread.clone();
                Menu::default()
                    .row("Put into the paper…", "", move |_| {
                        let draft = thread.draft_text();
                        let words =
                            format!("Put the figure {} ({}) into the paper, with a caption.", place.name, place.item);
                        let draft = draft.trim();
                        thread.suggest(&if draft.is_empty() { words } else { format!("{draft}\n{words}") });
                    })
                    .rule()
            }
            false => Menu::default(),
        };
        let (pair, at) = (one.clone(), thread.clone());
        let menu = match pair.state.as_str() {
            "present" => menu.row("Check it with another file…", "", move |shell| check_two(shell, &at, &pair)),
            _ => menu,
        };
        menu.row("Save a copy…", "", move |shell| shell.assistant.save_kept(provider, &save))
            .row("Where it came from", "", move |shell| inspect(shell, &thread, provider, &look.item))
            .row("Export with its sources", "", move |shell| shell.assistant.export(provider, &export.item))
            .rule()
            .row("Remove…", "", move |shell| shell.assistant.ask_to_remove(provider, &remove))
    });
    more.into_any()
}

// The details

pub fn details(shell: &Rc<Shell>, thread: &Rc<Thread>, asked: &Rc<Asked>, room: Room) -> Vec<AnyView> {
    let said = asked.said.get_untracked();
    let assistant = &shell.assistant;
    let mut parts = Vec::new();
    parts.extend(sent_with(asked));
    let deeds: Vec<&Did> = said
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::Did(did) => Some(did),
            _ => None,
        })
        .collect();
    if !deeds.is_empty() {
        let rows = deeds.iter().map(|did| deed(shell, thread, asked, did)).collect::<Vec<_>>();
        parts.push(section("What was done", rows));
    }
    if !said.findings.is_empty() {
        let rows = said.findings.iter().map(|one| {
            let (svg, tone): (_, fn() -> Tone) = match one.ok {
                _ if one.outdated => (icon::HISTORY, theme::neutral),
                Some(true) => (icon::CIRCLE_CHECK, theme::success),
                Some(false) => (icon::CIRCLE_X, theme::warning),
                None => (icon::INFO, theme::neutral),
            };
            let words = match one.kind.as_str() {
                "build" => "eXposition built the document",
                "lean" => "Lean answered in eXposition",
                other => other,
            };
            let late = if one.outdated { ", about an earlier text" } else { "" };
            label_line(svg, tone, format!("{words}{late}.")).into_any()
        });
        parts.push(section("From eXposition", rows.collect()));
    }
    let earlier = earlier_attempts(&said);
    if !earlier.is_empty() {
        let rows = earlier.into_iter().map(|text| {
            fold("An attempt that was given up", move || {
                let text = text.clone();
                written(move || text.clone(), room).into_any()
            })
        });
        parts.push(section("Earlier attempts", rows.collect()));
    }
    parts.push(live(asked.helpers, {
        let (shell, thread, asked) = (shell.clone(), thread.clone(), asked.clone());
        move |said| helpers(&shell, &thread, &asked, said)
    }));
    parts.push(live(asked.sources, {
        let shell = shell.clone();
        move |said| sources(&shell, said)
    }));
    let usage = asked.usage;
    let assistant = assistant.clone();
    let provider = asked.provider;
    parts.push(
        Stack::vertical()
            .children(move || {
                vec![section("Settings and usage", facts(&assistant, provider, &said, usage.get().as_ref()))]
            })
            .style(|s| s.width_full().min_width(0.0))
            .into_any(),
    );
    parts
}

/// A part that is there once Lemma has said something about it.
fn live(said: RwSignal<Option<Value>>, view: impl Fn(&Value) -> Option<AnyView> + 'static) -> AnyView {
    Stack::vertical()
        .children(move || said.with(|said| said.as_ref().and_then(&view)).into_iter().collect::<Vec<_>>())
        .style(move |s| s.width_full().min_width(0.0).apply_if(said.with(Option::is_none), |s| s.hide()))
        .into_any()
}

fn section(title: &'static str, rows: Vec<AnyView>) -> AnyView {
    Stack::vertical()
        .children(Label::new(title).style(|s| s.semibold().font_size(12.0).color(theme::reply_faint())))
        .children(rows)
        .style(|s| s.width_full().min_width(0.0).gap(4.0))
        .into_any()
}

/// Something long that is only shown when somebody wants it.
fn fold(label: impl Into<String>, content: impl Fn() -> AnyView + 'static) -> AnyView {
    let (open, label) = (RwSignal::new(false), label.into());
    let toggle = press_button()
        .children((
            icon_of(
                move || if open.get() { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT },
                13.0,
                theme::reply_faint,
            ),
            Label::new(label.clone()).style(|s| s.min_width(0.0).text_ellipsis()),
        ))
        .on_click(move |_| open.update(|open| *open = !*open))
        .accessible_label(label)
        .style(|s| {
            s.height(24.0)
                .gap(5.0)
                .min_width(0.0)
                .max_width_full()
                .padding_right(7.0)
                .items_center()
                .border_radius(6.0)
                .font_size(13.0)
                .color(theme::reply_faint())
                .hover(|s| s.background(theme::reply_hover()).color(theme::reply_text()))
                .focus_ring()
        });
    let inner = Stack::vertical()
        .children(move || if open.get() { vec![content()] } else { Vec::new() })
        .style(move |s| s.width_full().min_width(0.0).apply_if(!open.get(), |s| s.hide()));
    Stack::vertical().children((toggle, inner)).style(|s| s.width_full().min_width(0.0).items_start()).into_any()
}

/// What eXposition has put with the question, word for word.
fn sent_with(asked: &Asked) -> Option<AnyView> {
    let turn = asked.turn.borrow();
    let context = turn.as_ref().and_then(|turn| turn.context.clone()).filter(|context| !context.trim().is_empty())?;
    let about = match &asked.quote {
        Some(quote) => format!("What eXposition sent with your question: {}", quote.place),
        None => "What eXposition sent with your question".into(),
    };
    Some(fold(about, move || listing(context.clone())))
}

fn earlier_attempts(said: &Exchange) -> Vec<String> {
    let mut all: Vec<(u32, String)> = Vec::new();
    for part in &said.parts {
        let Part::Text { text, attempt } = part else { continue };
        if !said.is_earlier(*attempt) {
            continue;
        }
        match all.last_mut() {
            Some((known, words)) if known == attempt => {
                words.push_str("\n\n");
                words.push_str(text);
            }
            _ => all.push((*attempt, text.clone())),
        }
    }
    all.into_iter().map(|(_, text)| text).collect()
}

fn deed(shell: &Rc<Shell>, thread: &Rc<Thread>, asked: &Rc<Asked>, did: &Did) -> AnyView {
    let assistant = &shell.assistant;
    let project = assistant.project_asked_about(asked);
    let words = did.said(|document| project.as_ref().and_then(|project| assistant.name_of(project, document)));
    let svg = match did.kind {
        Deed::Read => icon::BOOK_OPEN,
        Deed::Change => icon::PENCIL,
        Deed::Build => icon::REFRESH,
        Deed::Lean => icon::INFO,
        Deed::LookUp => icon::SEARCH,
        Deed::Program => icon::PLAY,
        Deed::Check if did.is_trouble => icon::CIRCLE_X,
        Deed::Check => icon::CIRCLE_CHECK,
        Deed::Helper => icon::BOT,
        Deed::Note => icon::NOTE,
    };
    let (is_trouble, is_check) = (did.is_trouble, did.kind == Deed::Check);
    let tone = move || match (is_trouble, is_check) {
        (true, _) => theme::warning().text,
        (false, true) => theme::success().text,
        _ => theme::reply_faint(),
    };
    let leads = did.document.is_some() || did.item.is_some() || did.url.is_some();
    let row = Stack::horizontal()
        .children((
            Stack::new().children(icon(svg, 13.0, tone)).style(|s| s.padding_top(2.0).flex_shrink(0.0)),
            Label::new(words.clone()).style(|s| s.font_size(13.0).line_height(1.4).wrapped()),
        ))
        .style(|s| s.gap(8.0).items_start().min_width(0.0));
    if !leads {
        return row.style(|s| s.width_full().color(theme::reply_faint())).into_any();
    }
    let (shell, thread, asked, did) = (shell.clone(), thread.clone(), asked.clone(), did.clone());
    press_button()
        .children(row)
        .on_click(move |_| {
            if let Some(document) = &did.document {
                shell.assistant.open_document(&asked, document);
            } else if let Some(url) = &did.url {
                open_address(&shell, url);
            } else if let Some(item) = &did.item {
                match did.kind {
                    Deed::Helper => read_report(&shell, &thread, &asked, item),
                    _ => inspect(&shell, &thread, asked.provider, item),
                }
            }
        })
        .accessible_label(words)
        .style(|s| {
            s.max_width_full()
                .min_width(0.0)
                .border_radius(5.0)
                .padding_horiz(3.0)
                .margin_horiz(-3.0)
                .color(theme::reply_faint())
                .hover(|s| s.background(theme::reply_hover()).color(theme::reply_text()))
                .focus_ring()
        })
        .into_any()
}

/// Show a page in the browser of this user.
fn open_address(shell: &Rc<Shell>, url: &str) {
    if !exposition_workspace::os::browse(url) {
        shell.say(format!("This address could not be opened: {url}"));
    }
}

/// Whose address it is, which is what counts about it.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.rsplit('@').next().unwrap_or(host)
}

// Helpers

fn helpers(shell: &Rc<Shell>, thread: &Rc<Thread>, asked: &Rc<Asked>, said: &Value) -> Option<AnyView> {
    let all = said["helpers"].as_array().filter(|all| !all.is_empty())?;
    let rows = all.iter().map(|one| {
        let word = |name: &str| one[name].as_str().unwrap_or_default().to_owned();
        let who = match word("role").as_str() {
            "solver" => "Worked it out alone",
            "reviewer" => "Looked for errors",
            _ => "Looked into a part",
        };
        let state = match (word("state").as_str(), word("verdict").as_str()) {
            (_, "no_objection") => "found none",
            (_, "objections") => "has objections",
            (_, "undecided") => "could not decide",
            ("finished", _) => "done",
            ("active", _) => "at work",
            _ => "did not get to the end",
        };
        let late = if one["current"] == false { " · about the question as it was before" } else { "" };
        let mut rows = vec![
            Label::new(format!("{who}: {state}{late}")).style(|s| s.medium().font_size(13.0).wrapped()).into_any(),
            Label::new(word("task")).style(|s| s.color(theme::reply_faint()).font_size(12.5).wrapped()).into_any(),
        ];
        for objection in one["objections"].as_array().into_iter().flatten() {
            let word = |name: &str| objection[name].as_str().unwrap_or_default().to_owned();
            let answer = word("answer");
            let answered = if answer.is_empty() { String::new() } else { format!(" — The model answers: {answer}") };
            rows.push(
                label_line(
                    icon::WARNING,
                    theme::warning,
                    format!("{} ({}){answered}", word("text"), word("state").replace('_', " ")),
                )
                .into_any(),
            );
        }
        if one["report_bytes"].as_u64().is_some_and(|bytes| bytes > 0) {
            let (shell, thread, asked, name) = (shell.clone(), thread.clone(), asked.clone(), word("helper"));
            let read = button(
                Some(icon::BOOK_OPEN),
                || "Read the report".into(),
                Emphasis::Quiet,
                || true,
                move || {
                    read_report(&shell, &thread, &asked, &name);
                },
            );
            rows.push(Stack::horizontal().children(read).style(|s| s.margin_left(-9.0)).into_any());
        }
        Stack::vertical()
            .children(rows)
            .style(|s| s.width_full().min_width(0.0).gap(2.0).padding_bottom(4.0))
            .into_any()
    });
    let mut rows: Vec<AnyView> = rows.collect();
    rows.push(
        label_line(icon::INFO, theme::neutral, "A helper is the same model. That it agrees is no evidence.".into())
            .into_any(),
    );
    Some(section("Helpers", rows))
}

/// Show what a helper has written, however long it is.
fn read_report(shell: &Rc<Shell>, thread: &Rc<Thread>, asked: &Rc<Asked>, helper: &str) {
    let (words, trouble) = (RwSignal::new(String::new()), RwSignal::new(None::<String>));
    page_of_report(&shell.assistant, asked, helper.to_owned(), 0, words, trouble);
    let title = match helper.split('-').next() {
        Some("reviewer") => "What the reviewer wrote",
        Some("solver") => "What the helper worked out alone",
        _ => "What the helper found",
    };
    let room = Room::new();
    enlarge(thread, title.into(), move || {
        Stack::vertical()
            .children((
                text(move || {
                    trouble.get().unwrap_or_else(|| "Written by the same model. Nobody has checked it.".into())
                })
                .style(|s| s.color(theme::muted()).font_size(12.5).padding_bottom(8.0).wrapped()),
                written(move || words.get(), room),
            ))
            .style(|s| s.width_full().min_width(0.0).color(theme::reply_text()))
            .into_any()
    });
}

fn page_of_report(
    assistant: &Rc<Assistant>,
    asked: &Rc<Asked>,
    helper: String,
    offset: u64,
    words: RwSignal<String>,
    trouble: RwSignal<Option<String>>,
) {
    let fields = json!({ "run": asked.run(), "helper": helper, "offset": offset });
    let (again, one) = (Rc::downgrade(assistant), asked.clone());
    assistant.read(asked.provider, "report", fields, move |answer| match answer {
        Ok(said) => {
            words.update(|words| words.push_str(said["text"].as_str().unwrap_or_default()));
            let next = said["next"].as_u64().or_else(|| {
                let end = offset + said["text"].as_str().map_or(0, |text| text.len() as u64);
                said["total"].as_u64().filter(|total| end < *total && end > offset).map(|_| end)
            });
            if let (Some(next), Some(assistant)) = (next, again.upgrade()) {
                page_of_report(&assistant, &one, helper, next, words, trouble);
            }
        }
        Err(reason) => trouble.set(Some(reason)),
    });
}

// Sources

/// The sources that an answer names, as links right below it. Where in the answer they
/// belong is not known, so none is put there.
pub fn cited(shell: &Rc<Shell>, asked: &Rc<Asked>, room: Room) -> impl IntoView + use<> {
    let (shell, one, sources) = (shell.clone(), asked.clone(), asked.sources);
    let named = Memo::new(move |_| {
        let run = one.run();
        let is_named = |source: &&Value| {
            let places = source["citations"].as_array();
            places.is_some_and(|places| places.iter().any(|place| place["run"] == run.as_str()))
        };
        sources.with(|said| {
            let all = said.as_ref().and_then(|said| said["sources"].as_array());
            all.into_iter().flatten().filter(is_named).take(12).cloned().collect::<Vec<_>>()
        })
    });
    Stack::vertical()
        .children(move || {
            let rows = named.get().into_iter().map(|one| {
                let url = one["citations"][0]["url"].as_str().unwrap_or_default().to_owned();
                let title = one["title"].as_str().filter(|title| !title.is_empty()).unwrap_or(&url).to_owned();
                cited_row(&shell, title, url)
            });
            rows.collect::<Vec<_>>()
        })
        .style(move |s| {
            let s = s.width_full().min_width(0.0).padding_horiz(room.inset()).gap(1.0).items_start();
            s.apply_if(named.with(Vec::is_empty), |s| s.hide())
        })
}

/// The pages that an answer names, for the keyboard and for whoever looks for them at the end.
pub fn named_pages(asked: &Rc<Asked>, room: Room) -> impl IntoView + use<> {
    let said = asked.said;
    let named = Memo::new(move |_| {
        // While it is written the names in the text are enough.
        said.with(|said| if said.is_over() { crate::markup::pages(&said.answer()) } else { Vec::new() })
    });
    Stack::vertical()
        .children(move || {
            let rows = named.get().into_iter().take(12).map(|(name, page)| {
                let follow = room.on_page();
                let quoted = page.words.clone().unwrap_or_default();
                let go = move || {
                    if let Some(follow) = &follow {
                        follow(&page);
                    }
                };
                page_row(icon::BOOK_OPEN, format!("Open {name}"), name, quoted, go)
            });
            rows.collect::<Vec<_>>()
        })
        .style(move |s| {
            let s = s.width_full().min_width(0.0).padding_horiz(room.inset()).gap(1.0).items_start();
            s.apply_if(named.with(Vec::is_empty), |s| s.hide())
        })
}

fn cited_row(shell: &Rc<Shell>, title: String, url: String) -> AnyView {
    let (shell, place) = (shell.clone(), host(&url));
    page_row(icon::LINK, format!("Open {title}, {place}"), title, place.to_owned(), move || open_address(&shell, &url))
}

fn page_row(svg: &'static str, label: String, title: String, place: String, go: impl Fn() + 'static) -> AnyView {
    press_button()
        .children((
            icon(svg, 13.0, theme::reply_faint),
            Label::new(title)
                .style(|s| s.color(theme::accent_text()).flex_shrink(0.0).max_width(60.0.pct()).text_ellipsis()),
            Label::new(place).style(|s| s.color(theme::reply_faint()).font_size(12.0).min_width(0.0).text_ellipsis()),
        ))
        .on_click(move |_| go())
        .accessible_label(label)
        .style(|s| {
            s.max_width_full()
                .min_width(0.0)
                .height(24.0)
                .gap(7.0)
                .padding_horiz(6.0)
                .margin_left(-6.0)
                .items_center()
                .border_radius(6.0)
                .font_size(13.0)
                .hover(|s| s.background(theme::reply_hover()))
                .focus_ring()
        })
        .into_any()
}

fn sources(shell: &Rc<Shell>, said: &Value) -> Option<AnyView> {
    let all = said["sources"].as_array().filter(|all| !all.is_empty())?;
    let rows = all.iter().take(40).map(|one| {
        let word = |name: &str| one[name].as_str().filter(|word| !word.is_empty()).map(str::to_owned);
        let forms = one["forms"].as_array().cloned().unwrap_or_default();
        let url = forms.iter().find_map(|form| form["url"].as_str().map(str::to_owned)).unwrap_or_default();
        let has = |name: &str| forms.iter().any(|form| form[name] == true);
        let state = match (has("cited"), has("opened")) {
            (true, true) => "Cited, and opened",
            (true, false) => "Cited, but not opened",
            (false, true) => "Opened",
            (false, false) => "Only found",
        };
        let name = word("title").unwrap_or_else(|| url.clone());
        let number = word("arxiv").map(|id| format!("arXiv {id} · ")).or(word("doi").map(|id| format!("DOI {id} · ")));
        source_row(shell, name, format!("{}{state}", number.unwrap_or_default()), url)
    });
    let mut rows: Vec<AnyView> = rows.collect();
    rows.push(
        label_line(
            icon::INFO,
            theme::neutral,
            "That a source is named does not mean that somebody has checked what it says.".into(),
        )
        .into_any(),
    );
    Some(section("Sources", rows))
}

fn source_row(shell: &Rc<Shell>, name: String, about: String, url: String) -> AnyView {
    let shell = shell.clone();
    let label = format!("{name}. {about}");
    press_button()
        .children((
            Label::new(name).style(|s| s.medium().font_size(13.0).min_width(0.0).text_ellipsis()),
            Label::new(format!("{about} · {}", host(&url)))
                .style(|s| s.color(theme::reply_faint()).font_size(12.0).min_width(0.0).text_ellipsis()),
        ))
        .on_click(move |_| open_address(&shell, &url))
        .accessible_label(label)
        .style(|s| {
            s.width_full()
                .min_width(0.0)
                .flex_col()
                .items_start()
                .gap(1.0)
                .padding_vert(3.0)
                .padding_horiz(6.0)
                .margin_horiz(-6.0)
                .border_radius(6.0)
                .hover(|s| s.background(theme::reply_hover()))
                .focus_ring()
        })
        .into_any()
}

// Settings and usage

fn facts(
    assistant: &Assistant,
    provider: exposition_workspace::lemma::Provider,
    said: &Exchange,
    usage: Option<&Value>,
) -> Vec<AnyView> {
    let mut rows = Vec::new();
    let mut fact = |name: &str, value: String| {
        if value.is_empty() {
            return;
        }
        rows.push(
            Stack::horizontal()
                .children((
                    Label::new(name.to_owned()).style(|s| s.color(theme::reply_faint()).width(92.0).flex_shrink(0.0)),
                    Label::new(value)
                        .label_style(|s| s.selectable(true))
                        .style(|s| s.flex_grow(1.0).flex_basis(0.0).wrapped()),
                ))
                .style(|s| s.width_full().min_width(0.0).gap(8.0).items_start().font_size(13.0).line_height(1.4))
                .into_any(),
        );
    };
    if let Some(settings) = &said.settings {
        let models = assistant.known(provider).models.get_untracked();
        let name = models.iter().find(|one| one.model == settings.model).map(|one| one.name.clone());
        let name = name.filter(|name| !name.is_empty()).unwrap_or_else(|| settings.model.clone());
        let effort = settings.effort.as_ref().map(|effort| format!(", {effort} effort")).unwrap_or_default();
        fact("Model", format!("{name}{effort}"));
        fact("Paid by", if settings.auth == "chatgpt" { "ChatGPT plan" } else { "API key" }.into());
        let mut limits = Vec::new();
        limits.extend(settings.limits.requests.map(Count::said));
        limits.extend(settings.limits.seconds.map(|seconds| format!("{} min", seconds.div_ceil(60))));
        limits.extend(settings.limits.dollars.as_ref().map(|dollars| format!("${dollars}")));
        fact("Limits", limits.join(", "));
        let mut may = Vec::new();
        if settings.persist {
            may.push("Persist".to_owned());
        }
        may.extend(settings.workspace.as_ref().map(|one| match one.permission.as_str() {
            "auto" => "changes files".into(),
            "ask" => "asks before changes".into(),
            _ => "only reads the project".to_owned(),
        }));
        may.extend(settings.delegation.as_deref().filter(|one| *one != "off").map(|_| "helpers".to_owned()));
        if !matches!(settings.web.as_str(), "" | "off") {
            may.push("public search".into());
        }
        fact("Mode", may.join(", "));
    }
    if let Some(usage) = usage {
        for (name, value) in used(usage) {
            fact(name, value);
        }
    }
    rows
}

/// What was used, in words. A sum that leaves something out says so.
pub fn used(usage: &Value) -> Vec<(&'static str, String)> {
    let count = |at: &Value| at.as_u64().unwrap_or(0);
    let tokens = &usage["tokens"];
    let unknown = count(&usage["unknown"]["requests"]) + count(&usage["unresolved"]);
    let least = if unknown > 0 { "at least " } else { "" };
    let mut said = Vec::new();
    if count(&tokens["input"]) + count(&tokens["output"]) > 0 {
        let cached = count(&tokens["cached"]);
        let cached = if cached > 0 { format!(" ({} from a cache)", thousands(cached)) } else { String::new() };
        said.push((
            "Tokens",
            format!(
                "{least}{} read{cached}, {} written",
                thousands(count(&tokens["input"])),
                thousands(count(&tokens["output"]))
            ),
        ));
    }
    let dollars = &usage["dollars"];
    if let Some(spent) = dollars["spent"].as_str() {
        let mut words = format!("${spent} at list prices");
        if let Some(reserved) =
            dollars["reserved"].as_str().filter(|sum| sum.bytes().any(|one| (b'1'..=b'9').contains(&one)))
        {
            words.push_str(&format!(", and up to ${reserved} for requests without a known end"));
        }
        let unpriced = count(&dollars["unpriced"]) + count(&usage["unpriced"]);
        if unpriced > 0 {
            words.push_str(&format!(", without {unpriced} of which nobody knows the price"));
        }
        said.push(("Cost", words));
    }
    let unresolved = count(&usage["unresolved"]);
    if unresolved > 0 {
        let words = if unresolved == 1 { "1 request has" } else { &format!("{unresolved} requests have") };
        said.push(("Open", format!("{words} no known end and may still be charged")));
    }
    let payers = usage["payers"].as_array().cloned().unwrap_or_default();
    if payers.len() > 1 {
        let each = payers.iter().enumerate().map(|(at, one)| {
            let spent = one["dollars"]["spent"].as_str().map(|sum| format!(", ${sum}")).unwrap_or_default();
            format!("account {}: {} requests{spent}", at + 1, count(&one["requests"]))
        });
        said.push(("Accounts", each.collect::<Vec<_>>().join("; ")));
    }
    said
}

fn thousands(count: u64) -> String {
    let digits = count.to_string();
    let mut said = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            said.push(',');
        }
        said.push(digit);
    }
    said
}

/// Have the same checker look once more, and show what it says.
pub fn check_again(assistant: &Rc<Assistant>, thread: &Rc<Thread>, item: &str) {
    let found = RwSignal::new(None::<Result<Value, String>>);
    assistant.verify(thread.provider, item, move |answer| found.set(Some(answer)));
    enlarge(thread, format!("Checking {item} again"), move || {
        Stack::vertical()
            .children(move || outcome(found.get(), "Looking once more…", &[]))
            .style(|s| s.width_full().min_width(0.0).gap(12.0).font_size(13.0))
            .into_any()
    });
}

/// The same with the files called by their names.
fn by_name(text: &str, files: &[Kept]) -> String {
    files.iter().fold(text.to_owned(), |text, file| text.replace(&file.item, &file.name))
}

/// Lemma's own words with the name of the line in a column of its own. Lemma pads the names
/// with blanks, which are of no use in letters of different widths.
fn named(line: &str) -> Option<(&str, &str)> {
    let (name, rest) = line.split_once("  ").or_else(|| Some(("Not checked", line.strip_prefix("Not checked ")?)))?;
    let (name, rest) = (name.trim(), rest.trim());
    (!name.is_empty() && name.len() < 12 && !rest.is_empty()).then_some((name, rest))
}

/// What a checker says. Files are called by their names where those are known.
fn outcome(found: Option<Result<Value, String>>, before: &'static str, files: &[Kept]) -> Vec<AnyView> {
    let (mark, tone, lines) = match found {
        None => return vec![text(move || before.into()).style(|s| s.color(theme::muted())).into_any()],
        Some(Err(reason)) => (icon::CIRCLE_X, theme::warning as fn() -> Tone, vec![reason]),
        Some(Ok(said)) => {
            let (mark, tone) = match said["outcome"].as_str() {
                Some("confirmed" | "accepted") => (icon::CIRCLE_CHECK, theme::success as _),
                _ => (icon::CIRCLE_X, theme::warning as _),
            };
            (mark, tone, rechecked(&said))
        }
    };
    let mut lines = lines.into_iter();
    let first = label_line(mark, tone, lines.next().unwrap_or_default()).into_any();
    let words = |text: &str| {
        Label::new(by_name(text, files)).label_style(|s| s.selectable(true)).style(|s| s.line_height(1.45).wrapped())
    };
    let line = |line: String| match named(&line) {
        Some((name, rest)) => {
            let name = Label::new(name.to_owned());
            let name = name.style(|s| s.color(theme::muted()).line_height(1.45).width(90.0).flex_shrink(0.0));
            let rest = words(rest).style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0));
            Stack::horizontal().children((name, rest)).style(|s| s.width_full().gap(8.0).items_start()).into_any()
        }
        None => words(&line).into_any(),
    };
    std::iter::once(first).chain(lines.map(line)).collect()
}

/// Lemma's own checkers: what each is called, and which two files it takes.
const CHECKERS: [(&str, &str, [&str; 2]); 4] = [
    ("coloring", "A coloring of a graph", ["Graph", "Colors"]),
    ("assignment", "A solution of a formula", ["Formula (DIMACS)", "Solution"]),
    ("refutation", "A proof that a formula has no solution", ["Formula (DIMACS)", "Proof (LRAT)"]),
    ("coloring_encoding", "A formula that stands for a coloring", ["Graph", "Formula (DIMACS)"]),
];

/// Have a checker look at two files that are kept. Nobody is asked for an opinion.
fn check_two(shell: &Rc<Shell>, thread: &Rc<Thread>, file: &Kept) {
    let chosen = RwSignal::new(0_usize);
    let items = [RwSignal::new(Some(file.clone())), RwSignal::new(None::<Kept>)];
    let (files, found) = (RwSignal::new(Vec::<Kept>::new()), RwSignal::new(None));
    let is_checking = RwSignal::new(false);
    shell.assistant.read(thread.provider, "evidence", json!({ "limit": 200 }), move |answer| match answer {
        Ok(said) => {
            let all: Vec<Kept> = serde_json::from_value(said["files"].clone()).unwrap_or_default();
            files.set(all.into_iter().filter(|one| one.state == "present").collect());
        }
        Err(reason) => found.set(Some(Err(reason))),
    });
    let (shell, one) = (shell.clone(), thread.clone());
    enlarge(thread, "Check two files".into(), move || {
        let row = |name: Box<dyn Fn() -> String>, control: AnyView| {
            let name = text(name).style(|s| s.color(theme::muted()).width(150.0).flex_shrink(0.0));
            Stack::horizontal()
                .children((name, control))
                .style(|s| s.gap(12.0).items_center().min_width(0.0))
                .into_any()
        };
        let what = menu_words(
            &shell,
            || "What to check".into(),
            move || CHECKERS[chosen.get()].1.into(),
            move || {
                let all = CHECKERS.iter().enumerate();
                all.fold(Menu::default(), |menu, (at, (_, label, _))| {
                    menu.choice(*label, "", chosen.get_untracked() == at, move |_| chosen.set(at))
                })
            },
        );
        let mut rows = vec![row(Box::new(|| "What to check".into()), what)];
        for (place, item) in items.into_iter().enumerate() {
            let words = move || item.with(|one| one.as_ref().map_or("Choose a file…".into(), |one| one.name.clone()));
            let menu = move || {
                files.get_untracked().into_iter().take(40).fold(Menu::default(), |menu, file| {
                    let is_it = item.with_untracked(|one| one.as_ref().is_some_and(|one| one.item == file.item));
                    let about = file.item.clone();
                    menu.choice(file.name.clone(), about, is_it, move |_| item.set(Some(file.clone())))
                })
            };
            let name = move || CHECKERS[chosen.get()].2[place].to_owned();
            rows.push(row(Box::new(name), menu_words(&shell, name, words, menu)));
        }
        let (assistant, thread) = (shell.assistant.clone(), one.clone());
        let is_ready = move || items.iter().all(|one| one.with(Option::is_some)) && !is_checking.get();
        let go = move || {
            let [Some(problem), Some(witness)] = items.map(|one| one.get_untracked()) else { return };
            is_checking.set(true);
            found.set(None);
            let checker = CHECKERS[chosen.get_untracked()].0;
            assistant.check(&thread, checker, [&problem.item, &witness.item], move |answer| {
                is_checking.set(false);
                found.set(Some(answer));
            });
        };
        rows.push(
            Stack::horizontal().children(button(None, || "Check".into(), Emphasis::Primary, is_ready, go)).into_any(),
        );
        rows.push(
            Stack::vertical()
                .children(move || match (found.get(), is_checking.get()) {
                    (None, false) => vec![
                        text(|| {
                            "What a checker accepts holds for exactly these two files. Whether they are what your \
                             question is about, it does not know."
                                .into()
                        })
                        .style(|s| s.color(theme::muted()).line_height(1.45).wrapped())
                        .into_any(),
                    ],
                    (found, _) => outcome(found, "Checking…", &files.get()),
                })
                .style(|s| s.width_full().min_width(0.0).gap(12.0))
                .into_any(),
        );
        Stack::vertical().children(rows).style(|s| s.width_full().min_width(0.0).gap(12.0).font_size(13.0)).into_any()
    });
}

/// What came of a second look, in Lemma's own words. They say what it is about, and what
/// it is not.
fn rechecked(said: &Value) -> Vec<String> {
    let about = said["about"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let lines: Vec<String> = about.filter(|line| !line.trim().is_empty()).map(str::to_owned).collect();
    if !lines.is_empty() {
        return lines;
    }
    vec![match said["outcome"].as_str() {
        Some("confirmed") => "It is as it was.".into(),
        Some(outcome) => format!("Nothing was confirmed: {}.", outcome.replace('_', " ")),
        None => "Nothing was confirmed.".into(),
    }]
}

// One thing with where it came from

/// Show everything about a program, a file or a check.
pub fn inspect(shell: &Rc<Shell>, thread: &Rc<Thread>, provider: exposition_workspace::lemma::Provider, item: &str) {
    let (found, trouble) = (RwSignal::new(None::<Value>), RwSignal::new(None::<String>));
    shell.assistant.read(provider, "inspect", json!({ "item": item }), move |answer| match answer {
        Ok(said) => found.set(Some(said)),
        Err(reason) => trouble.set(Some(reason)),
    });
    let title = match item.split('-').next() {
        Some("ev") => "A check",
        Some("job") => "A program",
        _ => "A file",
    };
    let (shell, thread, again) = (shell.clone(), thread.clone(), thread.clone());
    enlarge(&again, title.into(), move || {
        let (shell, thread) = (shell.clone(), thread.clone());
        Stack::vertical()
            .children(move || match (found.get(), trouble.get()) {
                (Some(said), _) => about(&shell, &thread, provider, &said),
                (None, reason) => {
                    vec![
                        Label::new(reason.unwrap_or_else(|| "Looking…".into()))
                            .style(|s| s.color(theme::muted()))
                            .into_any(),
                    ]
                }
            })
            .style(|s| s.width_full().min_width(0.0).gap(12.0).font_size(13.0))
            .into_any()
    });
}

fn about(
    shell: &Rc<Shell>,
    thread: &Rc<Thread>,
    provider: exposition_workspace::lemma::Provider,
    said: &Value,
) -> Vec<AnyView> {
    let mut rows = Vec::new();
    let words = |at: &Value| at.as_str().unwrap_or_default().to_owned();
    let line = |text: String| {
        Label::new(text).label_style(|s| s.selectable(true)).style(|s| s.line_height(1.45).wrapped()).into_any()
    };
    let title = |text: &'static str| Label::new(text).style(|s| s.semibold()).into_any();
    let listed = |name: &'static str, text: String, rows: &mut Vec<AnyView>| {
        if !text.trim().is_empty() {
            rows.push(title(name));
            rows.push(listing(text));
        }
    };
    match said["kind"].as_str() {
        Some("check") => {
            let check = &said["check"];
            let item = words(&check["item"]);
            let accepted = check["verdict"] == "accepted";
            let tone: fn() -> Tone = if accepted { theme::success } else { theme::warning };
            let verdict = if accepted { "Accepted" } else { "Not accepted" };
            rows.push(
                label_line(
                    if accepted { icon::CIRCLE_CHECK } else { icon::CIRCLE_X },
                    tone,
                    format!("{verdict}: {}", words(&check["claim"])),
                )
                .into_any(),
            );
            let open = match &check["not_checked"] {
                Value::String(one) => one.clone(),
                Value::Array(all) => all.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
                _ => String::new(),
            };
            if !open.is_empty() {
                rows.push(title("What nobody has checked"));
                rows.push(line(open));
            }
            let why = words(&check["why"]);
            if !why.is_empty() {
                rows.push(line(why));
            }
            listed("Statement", words(&said["statement"]), &mut rows);
            let (shell, thread) = (shell.clone(), thread.clone());
            rows.push(
                Stack::horizontal()
                    .children(button(
                        Some(icon::REFRESH),
                        || "Check again".into(),
                        Emphasis::Plain,
                        || true,
                        move || {
                            check_again(&shell.assistant, &thread, &item);
                        },
                    ))
                    .into_any(),
            );
        }
        Some("program") => {
            let program = &said["program"];
            let time =
                program["ms"].as_u64().map(|ms| format!(" after {:.1} s", ms as f64 / 1000.0)).unwrap_or_default();
            rows.push(line(format!("Ended with “{}”{time}.", words(&program["outcome"]).replace('_', " "))));
            listed("The program", words(&said["text"]), &mut rows);
            listed("What it printed", words(&said["stdout"]), &mut rows);
            listed("Errors", words(&said["stderr"]), &mut rows);
            let left: Vec<Kept> = serde_json::from_value(said["left"].clone()).unwrap_or_default();
            if !left.is_empty() {
                rows.push(title("What it left"));
                rows.extend(left.iter().map(|one| file_row(shell, thread, provider, one)));
            }
        }
        _ => {
            if let Ok(file) = serde_json::from_value::<Kept>(said["file"].clone()) {
                rows.push(file_row(shell, thread, provider, &file));
            }
            let maker = words(&said["made_by"]["item"]);
            if maker.is_empty() {
                rows.push(line("It was brought here by you.".into()));
            } else {
                let (shell, thread) = (shell.clone(), thread.clone());
                rows.push(
                    Stack::horizontal()
                        .children(button(
                            None,
                            || "Show the program that made it".into(),
                            Emphasis::Plain,
                            || true,
                            move || {
                                inspect(&shell, &thread, provider, &maker);
                            },
                        ))
                        .into_any(),
                );
            }
            for check in said["checks"].as_array().into_iter().flatten() {
                rows.push(line(format!("Check: {}", words(&check["claim"]))));
            }
        }
    }
    rows
}

/// All the files, checks and programs of a conversation, or of all of them.
pub fn all(shell: &Rc<Shell>, thread: &Rc<Thread>) {
    let conversation = thread.conversation.get_untracked();
    let of_all = RwSignal::new(conversation.is_none());
    let (found, trouble) = (RwSignal::new(None::<Value>), RwSignal::new(None::<String>));
    let provider = thread.provider;
    let (assistant, has_own) = (shell.assistant.clone(), conversation.is_some());
    let of_all_now = of_all;
    let look = move |of_all: bool| {
        let conversation = conversation.clone().filter(|_| !of_all);
        let fields = json!({ "conversation": conversation, "limit": 200 });
        assistant.read(provider, "evidence", fields, move |answer| match answer {
            // Another choice can have been made since.
            Ok(said) if of_all_now.get_untracked() == of_all => found.set(Some(said)),
            Ok(_) => {}
            Err(reason) => trouble.set(Some(reason)),
        });
    };
    look(of_all.get_untracked());
    let look = Rc::new(look);
    let (shell, one) = (shell.clone(), thread.clone());
    enlarge(thread, "Files and checks".into(), move || {
        let (shell, thread) = (shell.clone(), one.clone());
        let look = look.clone();
        Effect::new(move |before: Option<bool>| {
            let now = of_all.get();
            if before.is_some_and(|before| before != now) {
                found.set(None);
                look(now);
            }
            now
        });
        let (more, _) = checkbox(of_all, "From all conversations", "");
        let more = more.style(move |s| s.apply_if(!has_own, |s| s.hide()));
        let listed = Stack::vertical()
            .children(move || {
                let Some(said) = found.get() else {
                    let words = trouble.get().unwrap_or_else(|| "Looking…".into());
                    return vec![Label::new(words).style(|s| s.color(theme::muted())).into_any()];
                };
                let mut rows = Vec::new();
                let files: Vec<Kept> = serde_json::from_value(said["files"].clone()).unwrap_or_default();
                if !files.is_empty() {
                    rows.push(section(
                        "Files",
                        files.iter().map(|one| file_row(&shell, &thread, provider, one)).collect(),
                    ));
                }
                for (name, title) in [("checks", "Checks"), ("programs", "Programs")] {
                    let all = said[name].as_array().cloned().unwrap_or_default();
                    if !all.is_empty() {
                        let rows_of = all.iter().map(|one| thing(&shell, &thread, provider, one, &files)).collect();
                        rows.push(section(title, rows_of));
                    }
                }
                if rows.is_empty() {
                    rows.push(
                        Label::new(if of_all.get_untracked() {
                            "Nothing was made or checked yet."
                        } else {
                            "Nothing was made or checked in this conversation."
                        })
                        .style(|s| s.color(theme::muted()))
                        .into_any(),
                    );
                }
                rows
            })
            .style(|s| s.width_full().min_width(0.0).gap(16.0).font_size(13.0));
        quiet_scroll(Scroll::new(
            Stack::vertical().children((more, listed)).style(|s| s.width_full().min_width(0.0).gap(10.0)),
        ))
        .style(|s| s.width_full().min_width(0.0))
        .into_any()
    });
}

fn thing(
    shell: &Rc<Shell>,
    thread: &Rc<Thread>,
    provider: exposition_workspace::lemma::Provider,
    one: &Value,
    files: &[Kept],
) -> AnyView {
    let word = |name: &str| one[name].as_str().unwrap_or_default().to_owned();
    let item = word("item");
    let words = match word("claim") {
        claim if !claim.is_empty() => {
            let claim = by_name(&claim, files);
            format!("{}: {claim}", if one["verdict"] == "accepted" { "Accepted" } else { "Not accepted" })
        }
        _ => format!("{} · {}", word("kind").replace('_', " "), word("outcome").replace('_', " ")),
    };
    let (shell, thread) = (shell.clone(), thread.clone());
    press_button()
        .children(Label::new(words.clone()).style(|s| s.min_width(0.0).text_ellipsis()))
        .on_click(move |_| inspect(&shell, &thread, provider, &item))
        .accessible_label(words)
        .style(|s| {
            s.width_full()
                .min_width(0.0)
                .height(28.0)
                .padding_horiz(6.0)
                .margin_horiz(-6.0)
                .items_center()
                .border_radius(6.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        })
        .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_a_line_is_told_from_what_it_says() {
        assert_eq!(named("Claim       a  is so"), Some(("Claim", "a  is so")));
        assert_eq!(named("Not checked Nobody has looked."), Some(("Not checked", "Nobody has looked.")));
        for plain in ["This says nothing about what it means.", "  | theorem t", "It is as it was. ", "Claim  "] {
            assert_eq!(named(plain), None, "{plain}");
        }
    }

    #[test]
    fn a_drawing_takes_nothing_from_elsewhere() {
        let own = by_itself(
            r##"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
            <svg><image xlink:href = '\\somewhere\share\a.png' x="1"/><image href="C:/a 'b'.png"/><use href="#mark"/>
            <image href=" data:image/png;base64,AA=="/><feImage href="file:///c:/a.svg"/><text>a href b = ℚ</text></svg>"##,
        );
        for gone in ["somewhere", "C:/a", "file:"] {
            assert!(!own.contains(gone), "{own}");
        }
        for kept in [
            r##"<use href="#mark"/>"##,
            r#"" data:image/png;base64,AA==""#,
            r#"href="" x="1"/>"#,
            "a href b = ℚ</text></svg>",
        ] {
            assert!(own.contains(kept), "{kept}: {own}");
        }
        assert_eq!(by_itself(r#"<!DOCTYPE svg [<!ENTITY a "<image hr&#101;f='C:/a.png'/>">]><svg>&a;</svg>"#), "");
        assert_eq!(by_itself("<image href='C:/a.png"), "");
    }

    #[test]
    fn a_sum_that_leaves_something_out_says_so() {
        let whole = json!({"tokens": {"input": 12900, "cached": 300, "output": 120}, "unknown": {"requests": 0},
            "unresolved": 0, "dollars": {"spent": "0.0312", "reserved": "0.00"}});
        assert_eq!(
            used(&whole),
            [
                ("Tokens", "12,900 read (300 from a cache), 120 written".to_owned()),
                ("Cost", "$0.0312 at list prices".to_owned()),
            ]
        );
        let part = json!({"tokens": {"input": 900, "output": 120}, "unknown": {"requests": 1}, "unresolved": 1,
            "dollars": {"spent": "0.01", "reserved": "0.25", "unpriced": 2},
            "payers": [{"payer": "k1", "requests": 2, "dollars": {"spent": "0.01"}}, {"payer": "k2", "requests": 1}]});
        let said = used(&part);
        assert!(said[0].1.starts_with("at least 900"));
        assert_eq!(
            said[1].1,
            "$0.01 at list prices, and up to $0.25 for requests without a known end, without 2 of which nobody knows the price"
        );
        assert_eq!(said[2].1, "1 request has no known end and may still be charged");
        assert_eq!(said[3].1, "account 1: 2 requests, $0.01; account 2: 1 requests");
        assert!(used(&json!({})).is_empty());
    }

    #[test]
    fn a_second_look_says_what_it_was_about() {
        let kept = json!({"item": "art-1", "outcome": "confirmed",
            "about": ["art-1 is what was kept, byte for byte.", "This says nothing about what it means."]});
        assert_eq!(rechecked(&kept)[1], "This says nothing about what it means.");
        assert_eq!(rechecked(&json!({"outcome": "not_confirmed"})), ["Nothing was confirmed: not confirmed."]);
        assert_eq!(rechecked(&json!({})), ["Nothing was confirmed."]);
    }

    #[test]
    fn an_address_is_told_by_its_host() {
        assert_eq!(host("https://arxiv.org/abs/2401.1"), "arxiv.org");
        assert_eq!(host("https://arxiv.org@evil.example/x"), "evil.example");
        assert_eq!(host("http://a.example?b=c/d"), "a.example");
    }
}
