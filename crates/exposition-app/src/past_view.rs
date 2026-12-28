//! How the history looks: the timeline at the left, and beside it what the version
//! was like. A band over each pane says what it shows and of when.

use std::rc::Rc;

use exposition_workspace::history::restore::Scope as What;
use exposition_workspace::history::{Change, Version};
use exposition_workspace::os::local_time;
use exposition_workspace::project::Kind;
use floem::kurbo::{Rect, Size};
use floem::peniko::Color;
use floem::prelude::*;
use floem::views::editor::text::WrapMethod;
use floem::views::scroll::{ScrollClass, ScrollCustomStyle, ScrollHandleClass};
use floem::{AnyView, ViewId};

use crate::explorer::kind_icon;
use crate::latex_style::LatexStyle;
use crate::menu::Menu;
use crate::paper::BuildState;
use crate::past::{Filter, Item, Past, Row, Shown, Side, Sight, Standing, clock, happened, moment, titles};
use crate::reader;
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, Rows, button, icon, icon_button, icon_of, maybe, notice, press_button, quiet_scroll, spacer, text,
    with_live_tip,
};

const TIMELINE: f64 = 286.0;
const FILES: f64 = 208.0;
/// The two rows of a band.
const BAND: f64 = 66.0;

pub fn view(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (past, made) = (shell.past, shell.clone());
    Stack::new()
        .children(move || {
            let past = past.get();
            maybe(past.map(|past| Effect::untrack(|| layer(&made, &past))))
        })
        .style(move |s| s.absolute().inset(0.0).size_full().apply_if(past.with(Option::is_none), |s| s.hide()))
}

fn layer(shell: &Rc<Shell>, past: &Rc<Past>) -> impl IntoView + use<> {
    let told = past.told;
    let sheets = Stack::horizontal()
        .children((timeline(shell, past), version(shell, past)))
        .style(|s| s.size_full().gap(theme::GAP).padding_horiz(theme::GAP));
    Stack::new()
        .children((sheets, notice(move || told.get())))
        // Nothing of the workspace below is clicked through it.
        .on_event_stop(listener::PointerDown, |_, _| {})
        .accessible_label("History")
        .style(|s| s.size_full().background(theme::base()))
}

/// A button that can be reached with the Tab key while it is shown.
fn stop(past: &Rc<Past>, view: impl IntoView + 'static, is_shown: impl Fn() -> bool + 'static) -> AnyView {
    let view = view.into_view();
    past.add_stop(view.id(), is_shown);
    view.into_any()
}

/// The same for a button with a tooltip, which is laid around it and takes no keys.
fn stop_within(past: &Rc<Past>, view: impl IntoView + 'static, is_shown: impl Fn() -> bool + 'static) -> AnyView {
    let view = view.into_view();
    past.add_stop(view.id().children().first().copied().unwrap_or(view.id()), is_shown);
    view.into_any()
}

/// A few choices beside each other, one of which is made.
fn segments<T: Copy + PartialEq + 'static>(
    past: &Rc<Past>,
    choices: &[(T, &'static str)],
    now: impl Fn() -> T + Copy + 'static,
    choose: impl Fn(T) + Copy + 'static,
    is_shown: impl Fn() -> bool + Copy + 'static,
) -> Stack {
    let buttons = choices.iter().map(|(choice, label)| {
        let (choice, label) = (*choice, *label);
        let is_chosen = move || now() == choice;
        let view = press_button()
            .children(Label::new(label))
            .on_click(move |_| choose(choice))
            .semantics(move |node| {
                node.set_label(if is_chosen() { format!("{label}, chosen") } else { label.to_owned() });
            })
            .style(move |s| {
                s.height(24.0)
                    .padding_horiz(9.0)
                    .items_center()
                    .border_radius(6.0)
                    .font_size(12.5)
                    .medium()
                    .color(if is_chosen() { theme::text() } else { theme::muted() })
                    .apply_if(is_chosen(), |s| s.background(theme::raised()).ring(theme::border()))
                    .apply_if(!is_chosen(), |s| s.hover(|s| s.background(theme::hover())))
                    .focus_ring()
            });
        stop(past, view, is_shown)
    });
    Stack::horizontal().children(buttons.collect::<Vec<_>>()).style(|s| {
        s.gap(2.0).padding(2.0).items_center().flex_shrink(0.0).border_radius(8.0).background(theme::sunken())
    })
}

fn rule() -> impl IntoView {
    Empty::new().style(|s| s.width_full().height(1.0).flex_shrink(0.0).background(theme::border_subtle()))
}

// The timeline

fn timeline(shell: &Rc<Shell>, past: &Rc<Past>) -> impl IntoView + use<> {
    let closes = shell.clone();
    let close = icon_button(icon::X, "Close History (Esc)", move || closes.close_history());
    let header = Stack::horizontal()
        .children((
            icon(icon::HISTORY, 16.0, theme::muted),
            Label::new("History").style(|s| s.semibold().font_size(13.5)),
            spacer(),
            stop_within(past, close, || true),
        ))
        .style(|s| {
            s.width_full().height(theme::PANE_HEADER).gap(8.0).items_center().padding_left(14.0).padding_right(6.0)
        });
    let filter = past.filter;
    let choices = Filter::ALL.map(|filter| (filter, filter.name()));
    let filters = Stack::horizontal()
        .children(segments(past, &choices, move || filter.get(), move |choice| filter.set(choice), || true))
        .style(|s| s.width_full().padding_horiz(12.0).padding_bottom(10.0));
    let rows = past.rows;
    let empty = {
        let versions = past.versions;
        let message = text(move || {
            if versions.with(|versions| versions.is_empty()) {
                "The project is being gone through for the first time. Its first version will be here soon.".into()
            } else {
                match filter.get() {
                    Filter::Lemma => "Lemma has changed nothing in the versions that are kept.".into(),
                    Filter::Named => "No version has a name yet. Name one to keep it for good.".into(),
                    _ => "You have changed nothing in the versions that are kept.".to_owned(),
                }
            }
        });
        message.style(move |s| {
            s.color(theme::muted())
                .font_size(12.5)
                .line_height(1.5)
                .padding(16.0)
                .max_width_full()
                .text_wrap()
                .apply_if(rows.with(|rows| !rows.is_empty()), |s| s.hide())
        })
    };
    Stack::vertical()
        .children((header, filters, rule(), today(shell, past), rule(), empty, list(past)))
        .style(|s| s.sheet(theme::plane()).width(TIMELINE).height_full().flex_shrink(0.0))
}

/// The project as it is now, which has no version of its own until it is given one.
fn today(shell: &Rc<Shell>, past: &Rc<Past>) -> impl IntoView + use<> {
    let (waiting, has_gap) = (past.waiting, past.has_gap);
    let about = text(move || {
        if has_gap.get() {
            return "Not kept in the history now".into();
        }
        waiting.with(|waiting| match waiting.as_slice() {
            [] => "The same as the newest version".into(),
            [one] => format!("{} changed since", one.path.rsplit('/').next().unwrap_or(&one.path)),
            many => format!("{} files changed since", many.len()),
        })
    });
    let names = shell.clone();
    let name = button(None, || "Name…".into(), Emphasis::Plain, || true, move || names.ask_for_name(None));
    Stack::horizontal()
        .children((
            Stack::vertical()
                .children((
                    Label::new("Now").style(|s| s.semibold().font_size(13.0)),
                    about.style(|s| s.color(theme::muted()).font_size(12.0).min_width(0.0).text_ellipsis()),
                ))
                .style(|s| s.gap(2.0).min_width(0.0).flex_grow(1.0).flex_basis(0.0)),
            stop(past, name, || true),
        ))
        .style(|s| s.width_full().gap(10.0).items_center().padding_left(16.0).padding_right(12.0).padding_vert(10.0))
}

fn list(past: &Rc<Past>) -> impl IntoView + use<> {
    let (rows, chosen) = (past.rows, past.chosen);
    let made = past.clone();
    let stack = VirtualStack::full(
        move || Rows(rows.get()),
        Row::key,
        move |row| match row {
            Row::Day(day) => day_row(day).into_any(),
            Row::Version { version, is_open } => version_row(&made, &version, is_open).into_any(),
            Row::Change { version, change } => change_row(&made, version, change).into_any(),
        },
    )
    .item_size_fn(Row::height)
    .scroll_to_item(move || {
        let chosen = chosen.get()?;
        rows.with_untracked(|rows| {
            rows.iter().position(|row| matches!(row, Row::Version { version, .. } if version.number == chosen))
        })
    })
    .style(|s| s.width_full().flex_col());
    let version = past.version;
    let list = quiet_scroll(Scroll::new(stack))
        .semantics(move |node| {
            node.set_role(floem::accesskit::Role::ListBox);
            let now = version.with(|version| version.as_ref().map(|version| spoken(version)));
            node.set_label(format!("Versions. {}", now.unwrap_or_default()));
        })
        .style(|s| {
            s.width_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_height(0.0)
                .keyboard_navigable()
                .border_radius(8.0)
                .focus_ring()
        })
        .into_view();
    past.list.set(Some(list.id()));
    stop(past, list, || true)
}

fn spoken(version: &Version) -> String {
    let (title, about) = titles(version);
    format!("{title}, {}. {about}", moment(version.made))
}

fn day_row(day: String) -> impl IntoView {
    Label::new(day).style(|s| {
        s.width_full()
            .height(34.0)
            .items_end()
            .padding_horiz(16.0)
            .padding_bottom(6.0)
            .color(theme::muted())
            .font_size(12.0)
            .medium()
    })
}

fn version_row(past: &Rc<Past>, version: &Rc<Version>, is_open: bool) -> impl IntoView + use<> {
    let chosen = past.chosen;
    let number = version.number;
    let is_chosen = move || chosen.get() == Some(number);
    let (title, about) = titles(version);
    let is_marked = version.name.is_some();
    let has_files = !version.changes.is_empty();
    // One with a name stands out, so that it is found again.
    let mark = Empty::new().style(move |s| {
        let s = s.size(9.0, 9.0).border_radius(4.5).flex_shrink(0.0);
        if is_marked { s.background(theme::accent_line()) } else { s.border(1.5).border_color(theme::border_strong()) }
    });
    let time = Label::new(clock(local_time(version.made)))
        .style(|s| s.width(36.0).flex_shrink(0.0).justify_end().color(theme::muted()).font_size(12.0));
    let words = Stack::vertical()
        .children((
            Label::new(title).style(move |s| {
                let s = s.font_size(13.0).min_width(0.0).max_width_full().text_ellipsis();
                if is_marked { s.semibold() } else { s.medium() }
            }),
            Label::new(about.clone()).style(move |s| {
                s.color(theme::muted())
                    .font_size(12.0)
                    .min_width(0.0)
                    .max_width_full()
                    .text_ellipsis()
                    .apply_if(about.is_empty(), |s| s.hide())
            }),
        ))
        .style(|s| s.gap(1.0).min_width(0.0).flex_grow(1.0).flex_basis(0.0));
    let opened = past.clone();
    let files = has_files.then(|| {
        let name = if is_open { "Hide its files" } else { "Show its files" };
        let sign = if is_open { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT };
        icon_button(sign, name, move || opened.set_open(number, !is_open))
    });
    let choosing = past.clone();
    Stack::horizontal()
        .children((time, mark, words))
        .children(maybe(files))
        .on_event_cont(listener::PointerDown, move |_, _| {
            choosing.choose(number);
            let past = choosing.clone();
            Timer::next_frame(move || past.focus_list());
        })
        .style(move |s| {
            s.width_full()
                .height(48.0)
                .gap(10.0)
                .items_center()
                .padding_left(8.0)
                .padding_right(6.0)
                .apply_if(is_chosen(), |s| s.background(theme::accent_strong()))
                .apply_if(!is_chosen(), |s| s.hover(|s| s.background(theme::hover())))
        })
}

fn change_row(past: &Rc<Past>, version: i64, change: Change) -> impl IntoView + use<> {
    let (what, from) = happened(&change);
    let label = Label::new(change.path.clone())
        .style(|s| s.font_size(12.0).min_width(0.0).text_ellipsis().flex_grow(1.0).flex_basis(0.0));
    let about = from
        .map_or_else(|| what.to_owned(), |from| format!("{what} from {}", from.rsplit('/').next().unwrap_or(&from)));
    let past = past.clone();
    Stack::horizontal()
        .children((
            label,
            Label::new(about)
                .style(|s| s.color(theme::muted()).font_size(11.5).flex_shrink(0.0).max_width(120.0).text_ellipsis()),
        ))
        .on_event_stop(listener::PointerDown, move |_, _| past.choose_change(version, &change))
        .style(|s| {
            s.width_full()
                .height(25.0)
                .gap(8.0)
                .items_center()
                .padding_left(73.0)
                .padding_right(12.0)
                .hover(|s| s.background(theme::hover()))
        })
}

// What a version was like

fn version(shell: &Rc<Shell>, past: &Rc<Past>) -> impl IntoView + use<> {
    let (in_pages, is_comparing, chosen) = (past.in_pages, past.is_comparing, past.chosen);
    // Made first, since the Tab key goes through them in this order.
    let bar = bar(shell, past);
    let pages = {
        let then = pane(then_band(past), reader::view(&past.reader));
        let now = pane(now_band(shell, past), reader::view(&past.today));
        // The pages are one stop, and have keys of their own.
        let stops = past.clone();
        Timer::next_frame(move || {
            let (in_pages, is_comparing) = (stops.in_pages, stops.is_comparing);
            if let Some(view) = stops.reader.view() {
                stops.add_stop(view, move || in_pages.get());
            }
            if let Some(view) = stops.today.view() {
                stops.add_stop(view, move || in_pages.get() && is_comparing.get());
            }
        });
        let then = then.style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full());
        let now = now.style(move |s| {
            s.flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .height_full()
                .border_left(1.0)
                .border_color(theme::border())
                .apply_if(!is_comparing.get(), |s| s.hide())
        });
        Stack::horizontal()
            .children((then, now))
            .style(move |s| s.size_full().min_height(0.0).apply_if(!in_pages.get(), |s| s.hide()))
    };
    let files = Stack::horizontal()
        .children((file_list(past), file(shell, past)))
        .style(move |s| s.size_full().min_height(0.0).apply_if(in_pages.get(), |s| s.hide()));
    let body =
        Stack::new().children((pages, files)).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
    Stack::vertical().children((bar, rule(), body)).style(move |s| {
        s.sheet(theme::surface())
            .height_full()
            .flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .apply_if(chosen.with(Option::is_none), |s| s.hide())
    })
}

fn pane(band: impl IntoView + 'static, content: impl IntoView + 'static) -> Stack {
    Stack::vertical().children((
        band,
        Stack::new()
            .children(content)
            .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).background(theme::sunken())),
    ))
}

/// What to look at, and what to do with the version.
fn bar(shell: &Rc<Shell>, past: &Rc<Past>) -> impl IntoView + use<> {
    let (in_files, is_comparing, sight) = (past.in_files, past.is_comparing, past.sight);
    let has_paper = move || sight.with(|sight| *sight != Sight::NoPaper);
    let views = segments(
        past,
        &[(false, "Manuscript"), (true, "Files")],
        move || in_files.get() || !has_paper(),
        move |files| in_files.set(files),
        has_paper,
    )
    .style(move |s| s.apply_if(!has_paper(), |s| s.hide()));
    let compare = {
        let label = move || if is_comparing.get() { "Stop comparing" } else { "Compare with now" }.into();
        button(None, label, Emphasis::Quiet, || true, move || is_comparing.update(|on| *on = !*on))
    };
    let more = {
        let (shell, past) = (shell.clone(), past.clone());
        let view = button(None, || "More".into(), Emphasis::Quiet, || true, || {}).into_view();
        let id = view.id();
        view.on_click(move |_| version_menu(&shell, &past, id))
    };
    let restore = {
        let (shell, past) = (shell.clone(), past.clone());
        let act = move || {
            if let Some(version) = past.version.get_untracked() {
                shell.ask_to_restore(&version, What::Project);
            }
        };
        button(Some(icon::UNDO), || "Restore version…".into(), Emphasis::Plain, || true, act)
    };
    Stack::horizontal()
        .children((
            views,
            stop(past, compare, || true),
            spacer(),
            stop(past, more, || true),
            stop(past, restore, || true),
        ))
        .style(|s| {
            s.width_full().height(theme::PANE_HEADER + 4.0).gap(6.0).items_center().padding_horiz(8.0).flex_shrink(0.0)
        })
}

fn version_menu(shell: &Rc<Shell>, past: &Rc<Past>, below: ViewId) {
    let Some(version) = past.version.get_untracked() else { return };
    let [named, unnamed, recovered] = std::array::from_fn(|_| version.clone());
    let label = if version.name.is_some() { "Rename…" } else { "Name this version…" };
    let mut menu = Menu::default().row(label, "", move |shell| shell.ask_for_name(Some(&named)));
    if version.name.is_some() {
        menu = menu.row("Remove the name", "", move |shell| shell.remove_name(&unnamed));
    }
    menu = menu.rule().row("Recover to new folder…", "", move |shell| shell.ask_to_recover(&recovered));
    let place = below.visual_rect();
    shell.show_menu(menu, floem::kurbo::Point::new(place.x1 - crate::menu::WIDTH, place.y1 + 4.0));
}

/// Says what a pane shows and of when. That of an earlier time has another colour.
fn band(is_past: bool, first: AnyView, second: AnyView) -> impl IntoView {
    let row = |view: AnyView, height: f64| {
        Stack::horizontal().children(view).style(move |s| s.width_full().height(height).min_width(0.0).items_center())
    };
    Stack::vertical().children((row(first, 30.0), row(second, 30.0))).style(move |s| {
        let s = s.width_full().height(BAND).padding_left(14.0).padding_right(8.0).padding_vert(3.0).flex_shrink(0.0);
        let s = s.border_bottom(1.0);
        if is_past {
            s.background(theme::accent_subtle()).border_color(theme::accent_strong())
        } else {
            s.background(theme::plane()).border_color(theme::border_subtle())
        }
    })
}

/// The name of the version with its date, or only that.
fn identity(past: &Rc<Past>) -> AnyView {
    let version = past.version;
    let name =
        text(move || version.with(|version| version.as_ref().map(|version| titles(version).0)).unwrap_or_default());
    let when =
        text(move || version.with(|version| version.as_ref().map(|version| moment(version.made))).unwrap_or_default());
    Stack::horizontal()
        .children((
            icon(icon::HISTORY, 15.0, theme::accent_text),
            when.style(|s| s.semibold().font_size(13.0).color(theme::accent_text()).flex_shrink(0.0)),
            name.style(|s| s.font_size(13.0).min_width(0.0).text_ellipsis()),
        ))
        .style(|s| s.gap(8.0).items_center().min_width(0.0).width_full())
        .into_any()
}

/// The band of the pages of a version.
fn then_band(past: &Rc<Past>) -> impl IntoView + use<> {
    let sight = past.sight;
    let about = Memo::new(move |_| {
        sight.with(|sight| match sight {
            Sight::Ready { is_exact: true, .. } => ("Preserved PDF".to_owned(), String::new()),
            Sight::Ready { notes, .. } if notes.is_empty() => ("Typeset again".to_owned(), String::new()),
            Sight::Ready { notes, .. } => {
                let more = match notes.len() {
                    1 => String::new(),
                    count => format!(" And {} more.", count - 1),
                };
                (format!("Incomplete. {}{more}", notes[0]), notes.join("\n"))
            }
            _ => Default::default(),
        })
    });
    let is_lacking = move || about.with(|about| !about.1.is_empty());
    let said = text(move || about.with(|about| about.0.clone())).style(move |s| {
        s.color(if is_lacking() { theme::warning().text } else { theme::muted() })
            .font_size(12.0)
            .min_width(0.0)
            .max_width_full()
            .text_ellipsis()
    });
    let said = with_live_tip(said, move || about.with(|about| about.1.clone()))
        .style(|s| s.min_width(0.0).flex_grow(1.0).flex_basis(0.0));
    let width = RwSignal::new(600.0);
    let second = Stack::horizontal()
        .children((said, reader::controls(&past.reader, move || width.get())))
        .style(|s| s.width_full().min_width(0.0).gap(8.0).items_center());
    band(true, identity(past), second.into_any())
        .style(|s| s)
        .on_event_cont(listener::LayoutChanged, move |_, e| width.set(e.new_box.width()))
}

/// The band of the pages of today, which says how old they are.
fn now_band(shell: &Rc<Shell>, past: &Rc<Past>) -> impl IntoView + use<> {
    let session = shell.session;
    let state = Memo::new(move |_| {
        let Some(session) = session.get() else { return ("The project has no paper now".to_owned(), true) };
        let paper = &session.paper;
        match paper.build_state.get() {
            _ if paper.building.get() => ("Being typeset. These are the pages from before".into(), true),
            BuildState::NoToolchain => ("LaTeX is not there, so these may be older pages".into(), true),
            BuildState::Failed(_) => ("It does not compile now. These are older pages".into(), true),
            _ if paper.outdated.get() => ("Changed since these pages were typeset".into(), true),
            BuildState::NotBuilt => ("Not typeset yet".into(), true),
            BuildState::Built => ("Up to date".into(), false),
        }
    });
    let first = Stack::horizontal()
        .children((icon(icon::PENCIL, 14.0, theme::muted), Label::new("Now").style(|s| s.semibold().font_size(13.0))))
        .style(|s| s.gap(8.0).items_center());
    let said = text(move || state.with(|state| state.0.clone())).style(move |s| {
        s.color(if state.with(|state| state.1) { theme::warning().text } else { theme::muted() })
            .font_size(12.0)
            .min_width(0.0)
            .max_width_full()
            .text_ellipsis()
    });
    let said = with_live_tip(said, move || state.with(|state| state.0.clone()))
        .style(|s| s.min_width(0.0).flex_grow(1.0).flex_basis(0.0));
    let width = RwSignal::new(600.0);
    let second = Stack::horizontal()
        .children((said, reader::controls(&past.today, move || width.get())))
        .style(|s| s.width_full().min_width(0.0).gap(8.0).items_center());
    band(false, first.into_any(), second.into_any())
        .style(|s| s)
        .on_event_cont(listener::LayoutChanged, move |_, e| width.set(e.new_box.width()))
}

// Files

fn file_list(past: &Rc<Past>) -> impl IntoView + use<> {
    let (items, is_comparing, path) = (past.items, past.is_comparing, past.path);
    let rows = Memo::new(move |_: Option<&Rc<Vec<Item>>>| {
        let is_comparing = is_comparing.get();
        let shown = |item: &&Item| is_comparing || item.standing != Standing::New;
        Rc::new(items.with(|items| items.iter().filter(shown).cloned().collect::<Vec<_>>()))
    });
    let made = past.clone();
    let stack = VirtualStack::full(
        move || Rows(rows.get()),
        |item| format!("{} {:?}", item.path, item.standing),
        move |item| {
            let (past, path_of) = (made.clone(), item.path.clone());
            let shown = path_of.clone();
            let is_chosen = move || path.with(|path| path.as_ref() == Some(&shown));
            let (sign, tone) = match &item.standing {
                Standing::Same => ("", theme::muted as fn() -> Color),
                Standing::Changed => ("changed", theme::muted as fn() -> Color),
                Standing::Moved(_) => ("moved", theme::muted as fn() -> Color),
                Standing::Gone => ("gone", theme::muted as fn() -> Color),
                Standing::New => ("new", theme::muted as fn() -> Color),
            };
            let (folder, name) = path_of.rsplit_once('/').unwrap_or(("", &path_of));
            let words = Stack::vertical()
                .children((
                    Label::new(name.to_owned())
                        .style(|s| s.font_size(12.5).min_width(0.0).max_width_full().text_ellipsis()),
                    Label::new(folder.to_owned()).style({
                        let is_top = folder.is_empty();
                        move |s| {
                            s.color(theme::subtle())
                                .font_size(11.0)
                                .min_width(0.0)
                                .max_width_full()
                                .text_ellipsis()
                                .apply_if(is_top, |s| s.hide())
                        }
                    }),
                ))
                .style(|s| s.min_width(0.0).flex_grow(1.0).flex_basis(0.0));
            let kind = Kind::of(std::path::Path::new(&item.path));
            Stack::horizontal()
                .children((
                    kind_icon(name, kind),
                    words,
                    Label::new(sign).style(move |s| s.color(tone()).font_size(11.0).flex_shrink(0.0)),
                ))
                .on_event_stop(listener::PointerDown, move |_, _| past.look_at(path_of.clone()))
                .style(move |s| {
                    s.width_full()
                        .height(38.0)
                        .gap(8.0)
                        .items_center()
                        .padding_left(12.0)
                        .padding_right(10.0)
                        .apply_if(is_chosen(), |s| s.background(theme::accent_strong()))
                        .apply_if(!is_chosen(), |s| s.hover(|s| s.background(theme::hover())))
                })
        },
    )
    .item_size_fixed(|| 38.0)
    .scroll_to_item(move || {
        let path = path.get()?;
        rows.with_untracked(|rows| rows.iter().position(|item| item.path == path))
    })
    .style(|s| s.width_full().flex_col());
    let in_pages = past.in_pages;
    let keys = past.clone();
    let list = quiet_scroll(Scroll::new(stack))
        .semantics(move |node| {
            node.set_role(floem::accesskit::Role::ListBox);
            node.set_label(format!("Files of the version. {}", path.get().unwrap_or_default()));
        })
        .on_event(listener::KeyDown, move |_, e| {
            let step = match e.event.key {
                Key::Named(NamedKey::ArrowDown) => 1,
                Key::Named(NamedKey::ArrowUp) => -1,
                _ => return floem::event::EventPropagation::Continue,
            };
            let rows = rows.get_untracked();
            let at = keys.path.with_untracked(|path| rows.iter().position(|item| Some(&item.path) == path.as_ref()));
            let next = at.map_or(0, |at| (at as i64 + step).clamp(0, rows.len() as i64 - 1) as usize);
            if let Some(item) = rows.get(next) {
                keys.look_at(item.path.clone());
            }
            floem::event::EventPropagation::Stop
        })
        .style(|s| {
            s.width(FILES)
                .height_full()
                .flex_shrink(0.0)
                .background(theme::plane())
                .border_right(1.0)
                .border_color(theme::border_subtle())
                .keyboard_navigable()
                .focus_ring()
        });
    stop(past, list, move || !in_pages.get())
}

fn file(shell: &Rc<Shell>, past: &Rc<Past>) -> impl IntoView + use<> {
    let (shown, in_pages, sight, in_files) = (past.shown, past.in_pages, past.sight, past.in_files);
    let made = past.clone();
    let content = Stack::new()
        .children(move || {
            let shown = shown.get();
            maybe(shown.map(|shown| Effect::untrack(|| source(&made, &shown))))
        })
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
    // Why these are files and not pages.
    let reason = Memo::new(move |_| match sight.get() {
        _ if in_files.get() || in_pages.get() => None,
        Sight::Making => Some(("Its pages are being typeset. The files can be read meanwhile.".to_owned(), false)),
        Sight::Waiting => {
            Some(("The paper itself is being typeset first. The files can be read meanwhile.".into(), false))
        }
        Sight::None(reason) => Some((format!("There are no pages of this version. {reason}"), true)),
        _ => None,
    });
    let strip = Stack::horizontal()
        .children((
            icon_of(
                move || if reason.with(|r| r.as_ref().is_some_and(|r| r.1)) { icon::WARNING } else { icon::INFO },
                15.0,
                move || {
                    if reason.with(|r| r.as_ref().is_some_and(|r| r.1)) {
                        theme::warning().text
                    } else {
                        theme::muted()
                    }
                },
            ),
            text(move || reason.with(|reason| reason.as_ref().map(|reason| reason.0.clone())).unwrap_or_default())
                .style(|s| {
                    s.font_size(12.5).line_height(1.45).min_width(0.0).flex_grow(1.0).flex_basis(0.0).text_wrap()
                }),
        ))
        .style(move |s| {
            s.width_full()
                .gap(8.0)
                .items_center()
                .padding_horiz(14.0)
                .padding_vert(7.0)
                .flex_shrink(0.0)
                .background(theme::raised())
                .apply_if(reason.with(Option::is_none), |s| s.hide())
        });
    Stack::vertical()
        .children((file_band(shell, past), strip, content))
        .style(|s| s.height_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0))
}

fn file_band(shell: &Rc<Shell>, past: &Rc<Past>) -> impl IntoView + use<> {
    let (path, shown, in_pages, is_comparing) = (past.path, past.shown, past.in_pages, past.is_comparing);
    let of = past.clone();
    let can_restore =
        Memo::new(move |_| of.item().is_some_and(|item| item.then.is_some() && item.standing != Standing::Same));
    let changes = Memo::new(move |_| shown.with(|shown| shown.as_ref().map_or(0, |shown| shown.changes.len())));
    let said = text(move || {
        shown.with(|shown| match shown {
            Some(shown) if shown.note.is_some() => shown.note.clone().unwrap_or_default(),
            Some(shown) if shown.is_compared => match changes.get() {
                1 => "− then, + now".into(),
                count => format!("− then, + now, in {count} places"),
            },
            _ => String::new(),
        })
    })
    .style(|s| s.color(theme::muted()).font_size(12.0).min_width(0.0).text_ellipsis());
    let steps = {
        let (up, down) = (past.clone(), past.clone());
        let is_shown = move || !in_pages.get() && is_comparing.get() && changes.get() > 0;
        let up = icon_button(icon::CHEVRON_UP, "Change before (Shift+F3)", move || up.go_to_change(false));
        let down = icon_button(icon::CHEVRON_DOWN, "Next change (F3)", move || down.go_to_change(true));
        Stack::horizontal()
            .children((stop_within(past, up, is_shown), stop_within(past, down, is_shown)))
            .style(move |s| s.flex_shrink(0.0).apply_if(changes.get() == 0, |s| s.hide()))
    };
    let restore = {
        let (shell, past) = (shell.clone(), past.clone());
        let act = move || {
            if let (Some(version), Some(path)) = (past.version.get_untracked(), past.path.get_untracked()) {
                shell.ask_to_restore(&version, What::File(path));
            }
        };
        button(None, || "Restore file…".into(), Emphasis::Plain, move || can_restore.get(), act)
    };
    let name = text(move || path.get().unwrap_or_default())
        .style(|s| s.font_family(theme::MONO.to_owned()).font_size(12.0).min_width(0.0).text_ellipsis());
    let second = Stack::horizontal()
        .children((name, said, spacer(), steps, stop(past, restore, move || !in_pages.get() && can_restore.get())))
        .style(|s| s.width_full().min_width(0.0).gap(10.0).items_center());
    band(true, identity(past), second.into_any())
}

/// The text of a file, which can be selected and copied and not changed.
fn source(past: &Rc<Past>, shown: &Rc<Shown>) -> impl IntoView + use<> {
    let is_tex = Kind::of(std::path::Path::new(&shown.path)) == Kind::Tex;
    let is_compared = !shown.sides.is_empty();
    let editor = TextEditor::new(shown.text.clone()).read_only();
    let document = editor.doc();
    let of = editor.editor().clone();
    let styling = move || Rc::new(LatexStyle::new(document.clone(), is_tex));
    let editor = editor.styling(LatexStyle::new(of.doc(), is_tex)).editor_style(move |s| {
        s.hide_gutter(is_compared)
            .gutter_dim_color(theme::subtle())
            .gutter_accent_color(theme::subtle())
            .gutter_left_padding(12.0)
            .gutter_right_padding(16.0)
            .cursor_color(theme::muted())
            .selection_color(theme::selection())
            .current_line_color(Color::TRANSPARENT)
            .gutter_current_color(Color::TRANSPARENT)
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_surrounding_lines(1)
    });
    let restyled = of.clone();
    Effect::new(move |before| {
        let now = (theme::appearance(), theme::code_size());
        if before.is_some_and(|before| before != now) {
            Effect::untrack(|| restyled.update_styling(styling()));
        }
        now
    });
    let view = of.editor_view_id;
    let in_pages = past.in_pages;
    let stop_of = past.clone();
    let begun = of.clone();
    Timer::next_frame(move || {
        if let Some(view) = view.try_get_untracked().flatten() {
            stop_of.set_text_stop(view, move || !in_pages.get());
            stop_of.begin(begun);
        }
    });
    let (painted, sides) = (of, shown.clone());
    let bands = Canvas::new(move |cx, size: Size| {
        let view = painted.viewport.get();
        painted.screen_lines.with(|lines| {
            for line in lines.iter_line_info() {
                let Some(side) = sides.sides.get(&line.vline_info.rvline.line) else { continue };
                let tone = if *side == Side::Added { theme::success() } else { theme::danger() };
                let (y, row) = (line.vline_y - view.y0, f64::from(painted.line_height(0)));
                cx.fill(&Rect::new(0.0, y, size.width, y + row), tone.plane, 0.0);
                if line.vline_info.rvline.line_index > 0 {
                    continue;
                }
                // A plus or a minus, so that it does not take the colour to tell.
                let middle = y + row / 2.0;
                cx.fill(&Rect::new(9.0, middle - 0.75, 17.0, middle + 0.75), tone.text, 0.0);
                if *side == Side::Added {
                    cx.fill(&Rect::new(12.25, middle - 4.0, 13.75, middle + 4.0), tone.text, 0.0);
                }
            }
        });
    })
    .style(|s| s.absolute().size_full());
    let is_empty = shown.text.is_empty();
    let editor = editor.accessible_label(format!("{}, as it was", shown.path)).style(move |s| {
        s.absolute()
            .inset(0.0)
            .inset_left(if is_compared { 26.0 } else { 0.0 })
            .color(theme::text())
            .apply_if(is_empty, |s| s.hide())
            .class(ScrollClass, |s| s.scrollbar_width(6.0).custom(|s: ScrollCustomStyle| s.horizontal_bar_inset(-24.0)))
            .class(ScrollHandleClass, |s| s.background(theme::scrollbar()).border_radius(3.0))
    });
    Stack::new().children((bands, editor)).style(|s| s.size_full().background(theme::surface()))
}
