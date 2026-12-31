//! The reader's controls: a few in the header, the rest in a small menu, and
//! what opens over the pages when it is asked for.

use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::Vec2;
use floem::prelude::*;
use floem::views::{PlaceholderTextClass, TextInput};

use super::find::Progress;
use super::links::Heading;
use super::placement::{Fit, Layout, Placement, Spot};
use super::{LANDING, Panel, Reader, Shown};
use crate::theme::{self, StyleExt};
use crate::widgets::{
    self, file_icon, icon, icon_button, icon_button_of, icon_of, maybe, menu_row, menu_rule, press_button,
    quiet_scroll, spacer, text, with_tip,
};

/// All headings are open at first when there are no more than these.
const FEW: usize = 60;

/// Do something to the pages, and give them the keyboard unless a text that is
/// being written has it.
pub fn on_pages(reader: &Rc<Reader>, action: impl Fn(&Rc<Reader>) + 'static) -> impl Fn() + 'static {
    let reader = reader.clone();
    move || {
        action(&reader);
        if !widgets::has_caret() {
            reader.focus();
        }
    }
}

/// An icon that is dimmed while there is nothing to do.
fn step_button(
    svg: &'static str,
    name: &'static str,
    enabled: impl Fn() -> bool + 'static,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let enabled = Memo::new(move |_| enabled());
    let button = press_button()
        .children(icon(svg, 16.0, move || if enabled.get() { theme::muted() } else { theme::disabled() }))
        .on_click(move |_| {
            if enabled.get_untracked() {
                action();
            }
        })
        .semantics(move |node| {
            node.set_label(name);
            if !enabled.get() {
                node.set_disabled();
            }
        })
        .style(move |s| {
            s.size(28.0, 28.0)
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .border_radius(7.0)
                .apply_if(enabled.get(), |s| s.hover(|s| s.background(theme::hover())))
                .focus_ring()
        });
    with_tip(button, name)
}

/// A line to type in. While it has the keyboard, the reader leaves it alone.
fn field(reader: &Rc<Reader>, buffer: RwSignal<String>, hint: &str, name: &'static str) -> TextInput {
    let typing = reader.typing;
    let input = TextInput::new_rw(buffer);
    let id = input.id();
    input
        .placeholder(hint)
        .on_event_cont(listener::FocusGained, move |_, _| typing.set(Some(id)))
        // The next field hears of the keyboard before this one does.
        .on_event_cont(listener::FocusLost, move |_, _| {
            if typing.get_untracked() == Some(id) {
                typing.set(None);
            }
        })
        .accessible_label(name)
        .style(|s| {
            s.height(24.0)
                .padding_horiz(7.0)
                .items_center()
                .border_radius(6.0)
                .background(theme::base())
                .ring(theme::border())
                .color(theme::text())
                .font_size(12.5)
                .keyboard_navigable()
                .focus(|s| s.border_color(theme::focus()))
                .class(PlaceholderTextClass, |s| s.color(theme::subtle()))
        })
}

/// See the keys of a field before it does: it would keep Escape and Alt+Left.
fn with_keys(reader: &Rc<Reader>, input: impl IntoView + 'static, escape: impl Fn(&Rc<Reader>) + 'static) -> Stack {
    let reader = reader.clone();
    Stack::new().children(input).on_event_with_config(
        listener::KeyDown,
        EventCallbackConfig { phases: Phases::CAPTURE },
        move |cx, e| {
            if e.event.key == Key::Named(NamedKey::Escape) {
                escape(&reader);
            } else if !reader.step_key(&e.event) {
                return EventPropagation::Continue;
            }
            cx.prevent_default();
            EventPropagation::Stop
        },
    )
}

/// The controls in the header. `width` is what the whole header has.
pub fn controls<W: Fn() -> f64 + Copy + 'static>(reader: &Rc<Reader>, width: W) -> impl IntoView + use<W> {
    let shown = reader.shown;
    let (backward, onward) = (reader.clone(), reader.clone());
    let wide = move |least: f64| width() >= least;
    let has_headings = move || shown.with(|shown| shown.as_ref().is_some_and(|s| !s.document.headings.is_empty()));
    let contents = icon_button(
        icon::CONTENTS,
        "Contents (Ctrl+Shift+O)",
        on_pages(reader, |reader| reader.toggle_panel(Panel::Contents)),
    );
    let contents =
        Stack::new().children(contents).style(move |s| s.apply_if(!has_headings() || !wide(430.0), |s| s.hide()));
    let find = {
        let reader = reader.clone();
        icon_button(icon::SEARCH, "Find (Ctrl+F)", move || reader.open_find())
    };
    let has_marks = reader.marks().is_some();
    let marks = icon_button(icon::HIGHLIGHTER, "Marks (Ctrl+Shift+B)", on_pages(reader, |reader| reader.open_marks()));
    let marks = Stack::new().children(marks).style(move |s| s.apply_if(!has_marks || !wide(400.0), |s| s.hide()));
    let full = {
        let (reader, now) = (reader.clone(), reader.desk.stage);
        icon_button_of(
            move || if now.with(Option::is_some) { icon::MINIMIZE } else { icon::MAXIMIZE },
            || "Full screen (F11)",
            move || reader.toggle_full(),
        )
    };
    let can_be_full = reader.can_be_full();
    let full = Stack::new().children(full).style(move |s| s.apply_if(!can_be_full || !wide(460.0), |s| s.hide()));
    let back = step_button(
        icon::ARROW_LEFT,
        "Back (Alt+Left)",
        move || backward.can_go(false),
        on_pages(reader, |reader| reader.go_back()),
    );
    let forward = step_button(
        icon::ARROW_RIGHT,
        "Forward (Alt+Right)",
        move || onward.can_go(true),
        on_pages(reader, |reader| reader.go_forward()),
    );
    Stack::horizontal()
        .children((back, forward, page_box(reader), zoom_button(reader), find, contents, marks, full))
        .style(move |s| s.gap(2.0).items_center().flex_shrink(0.0).apply_if(shown.with(Option::is_none), |s| s.hide()))
}

/// The page number, which can be typed over.
fn page_box(reader: &Rc<Reader>) -> impl IntoView + use<> {
    let (page, placement) = (reader.page, reader.placement);
    let count = move || placement.with(|placement| placement.pages.len());
    let typed = RwSignal::new(String::new());
    let is_typing = RwSignal::new(false);
    Effect::new(move |_| {
        let number = (page.get() + 1).to_string();
        if !is_typing.get() {
            typed.set(number);
        }
    });
    let input = field(reader, typed, "", "Page");
    let id = input.id();
    let (entered, asked) = (reader.clone(), reader.page_asked);
    let input = input
        // The number goes away for the one to be typed.
        .on_event_cont(listener::FocusGained, move |_, _| {
            is_typing.set(true);
            typed.set(String::new());
        })
        .on_event_cont(listener::FocusLost, move |_, _| {
            is_typing.set(false);
            asked.set(false);
        })
        .on_enter(move |_| {
            let number = typed.with_untracked(|typed| typed.trim().parse::<usize>());
            if let Ok(number) = number {
                entered.go_to_page(number.clamp(1, count().max(1)) - 1);
            }
            entered.focus();
        })
        .style(move |s| {
            let digits = count().max(10).to_string().len() as f64;
            s.width(16.0 + 7.5 * digits).justify_center()
        });
    let live = reader.clone();
    let is_full = reader.is_full();
    Effect::new(move |_| {
        if asked.get() && live.is_full() == is_full {
            // In full screen the bar has to come first.
            Timer::next_frame(move || id.request_focus());
        }
    });
    let input = with_keys(reader, input, Reader::focus);
    let of = text(move || format!("/ {}", count()));
    Stack::horizontal()
        .children((
            with_tip(input, "Go to a page (Ctrl+G)"),
            of.style(|s| s.color(theme::muted()).font_size(12.0).flex_shrink(0.0)),
        ))
        .style(|s| s.gap(5.0).items_center().padding_horiz(4.0).flex_shrink(0.0))
}

fn zoom_button(reader: &Rc<Reader>) -> impl IntoView + use<> {
    let (placement, panel) = (reader.placement, reader.panel);
    let percent = text(move || format!("{:.0}%", placement.with(|placement| placement.zoom()) * 100.0));
    let toggle = on_pages(reader, |reader| reader.toggle_panel(Panel::Menu));
    let button = press_button()
        .children((percent, icon(icon::CHEVRON_DOWN, 12.0, theme::subtle)))
        .on_click(move |_| toggle())
        .accessible_label("Zoom and layout")
        .style(move |s| {
            s.height(28.0)
                .width(62.0)
                .gap(4.0)
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .border_radius(7.0)
                .font_size(12.0)
                .color(theme::muted())
                .apply_if(panel.get() == Some(Panel::Menu), |s| s.background(theme::active()))
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    with_tip(button, "Zoom and layout")
}

/// A plane over the pages, at one of the upper corners.
pub fn floating(
    reader: &Rc<Reader>,
    view: impl IntoView + 'static,
    is_full: bool,
    shown: impl Fn() -> bool + 'static,
) -> Stack {
    let reader = reader.clone();
    let view = Stack::new().children(view);
    view.on_event_stop(listener::PointerDown, move |_, _| reader.keep_keyboard()).style(move |s| {
        s.absolute()
            .inset_top(if is_full { theme::PANE_HEADER + 18.0 } else { 10.0 })
            .border_radius(10.0)
            .background(theme::raised())
            .ring(theme::border())
            .floating()
            .apply_if(!shown(), |s| s.hide())
    })
}

/// Close the menu and begin with the first link in view.
fn choose_then_look(reader: &Rc<Reader>) -> impl Fn() + 'static {
    let reader = reader.clone();
    move || {
        reader.panel.set(None);
        reader.focus();
        // A panel that goes takes what is shown about a link with it.
        let reader = reader.clone();
        Timer::next_frame(move || reader.choose_link(true));
    }
}

pub fn menu(reader: &Rc<Reader>, is_full: bool) -> impl IntoView + use<> {
    let (fit, layout, panel, placement) = (reader.fit, reader.layout, reader.panel, reader.placement);
    let typed = RwSignal::new(String::new());
    let is_typing = RwSignal::new(false);
    Effect::new(move |_| {
        let percent = format!("{:.0}%", placement.with(|placement| placement.zoom()) * 100.0);
        if !is_typing.get() {
            typed.set(percent);
        }
    });
    let entered = reader.clone();
    let percent = field(reader, typed, "", "Zoom in percent")
        .on_event_cont(listener::FocusGained, move |_, _| {
            is_typing.set(true);
            typed.set(String::new());
        })
        .on_event_cont(listener::FocusLost, move |_, _| is_typing.set(false))
        .on_enter(move |_| {
            let percent = typed.with_untracked(|typed| typed.trim().trim_end_matches('%').trim().parse::<f64>());
            if let Ok(percent) = percent
                && percent > 0.0
            {
                entered.set_fit(Fit::Zoom(percent / 100.0));
            }
            entered.panel.set(None);
            entered.focus();
        })
        .style(|s| s.width(62.0).justify_center());
    let percent = with_keys(reader, percent, |reader| {
        reader.escape();
    });
    let steps = Stack::horizontal()
        .children((
            Label::new("Zoom").style(|s| s.color(theme::muted()).font_size(12.5)),
            spacer(),
            icon_button(icon::MINUS, "Zoom out (Ctrl+-)", on_pages(reader, |reader| reader.zoom_step(false))),
            percent,
            icon_button(icon::PLUS, "Zoom in (Ctrl++)", on_pages(reader, |reader| reader.zoom_step(true))),
        ))
        .style(|s| s.width_full().gap(3.0).items_center().padding_left(10.0).padding_bottom(3.0));
    let choose = |action: fn(&Rc<Reader>)| {
        on_pages(reader, move |reader| {
            action(reader);
            reader.panel.set(None);
        })
    };
    let is_fit = move |wanted: Fit| Some(move || fit.get() == wanted);
    let is_layout = move |wanted: Layout| Some(move || layout.get() == wanted);
    let contents = on_pages(reader, |reader| reader.panel.set(Some(Panel::Contents)));
    let links = choose_then_look(reader);
    let full = {
        let reader = reader.clone();
        move || reader.toggle_full()
    };
    let rows = Stack::vertical()
        .children((
            steps,
            menu_row("Fit width", "Ctrl+2", is_fit(Fit::Width), choose(|reader| reader.set_fit(Fit::Width))),
            menu_row("Fit page", "Ctrl+0", is_fit(Fit::Page), choose(|reader| reader.set_fit(Fit::Page))),
            menu_row("Actual size", "Ctrl+1", is_fit(Fit::Zoom(1.0)), choose(|reader| reader.set_fit(Fit::Zoom(1.0)))),
            menu_rule(),
        ))
        .children((
            menu_row(
                "Continuous",
                "",
                is_layout(Layout::Continuous),
                choose(|reader| reader.set_layout(Layout::Continuous)),
            ),
            menu_row("Single page", "", is_layout(Layout::Single), choose(|reader| reader.set_layout(Layout::Single))),
            menu_row("Two pages", "", is_layout(Layout::Spread), choose(|reader| reader.set_layout(Layout::Spread))),
            menu_row(
                "Two pages, first alone",
                "",
                is_layout(Layout::Book),
                choose(|reader| reader.set_layout(Layout::Book)),
            ),
            menu_rule(),
        ))
        .children((
            menu_row("Contents", "Ctrl+Shift+O", Some(|| false), contents),
            menu_row("Look through links", "Ctrl+L", Some(|| false), links),
        ))
        .children(maybe(reader.marks().is_some().then(|| {
            let marks = on_pages(reader, |reader| reader.panel.set(Some(Panel::Marks)));
            menu_row("Marks", "Ctrl+Shift+B", Some(|| false), marks)
        })))
        .children(maybe(reader.can_be_full().then(|| menu_row("Full screen", "F11", Some(|| false), full))))
        .style(|s| s.width_full().padding(6.0).gap(1.0));
    floating(reader, rows, is_full, move || panel.get() == Some(Panel::Menu))
        .style(|s| s.inset_right(12.0).width(236.0).max_width(92.0.pct()))
}

// Finding

pub fn find_bar(reader: &Rc<Reader>, is_full: bool) -> impl IntoView + use<> {
    let find = &reader.find;
    let (is_open, typed, progress, silent) = (find.is_open, find.typed, find.progress, find.silent);
    // What is typed may be ahead of what is looked for.
    let seek = {
        let reader = reader.clone();
        move || {
            let typed = typed.get_untracked();
            let is_new = *reader.find.sought.borrow() != typed;
            if is_new {
                reader.search(&typed);
            }
            is_new
        }
    };
    let (later, live) = (seek.clone(), reader.clone());
    Effect::new(move |_| {
        let before = typed.get();
        let (seek, live) = (later.clone(), live.clone());
        Timer::after(Duration::from_millis(110), move || {
            if live.is_full() == is_full && typed.with_untracked(|typed| *typed == before) {
                let _ = seek();
            }
        });
    });
    let input = field(reader, typed, "Find in this paper", "Find in this paper")
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(60.0).height(26.0));
    let id = input.id();
    let (asked, live) = (reader.find_asked, reader.clone());
    Effect::new(move |before: Option<()>| {
        asked.track();
        if before.is_some() && live.is_full() == is_full {
            // It has to be there before it can have the keyboard.
            Timer::next_frame(move || id.request_focus());
        }
    });
    let status = {
        let reader = reader.clone();
        text(move || {
            let (at, all) = reader.find.position();
            let pages = reader.placement.with(|placement| placement.pages.len());
            status(at, all, progress.get(), silent.get(), pages)
        })
    };
    let (next, before, close) = (reader.clone(), reader.clone(), reader.clone());
    let row = Stack::horizontal()
        .children((
            input,
            status.style(|s| {
                s.color(theme::muted())
                    .font_size(12.0)
                    .min_width(0.0)
                    .flex_shrink(1.0)
                    .text_ellipsis()
                    .padding_horiz(6.0)
            }),
            icon_button(icon::CHEVRON_UP, "Previous match (Shift+Enter)", move || before.find_next(false)),
            icon_button(icon::CHEVRON_DOWN, "Next match (Enter)", move || next.find_next(true)),
            icon_button(icon::X, "Close (Escape)", move || close.close_find()),
        ))
        .style(|s| s.width_full().gap(2.0).padding(5.0).items_center());
    let keys = reader.clone();
    floating(reader, row, is_full, move || is_open.get())
        .on_event_with_config(listener::KeyDown, EventCallbackConfig { phases: Phases::CAPTURE }, move |cx, e| {
            match e.event.key {
                Key::Named(NamedKey::Escape) => keys.close_find(),
                Key::Named(NamedKey::Enter) if keys.typing.get_untracked().is_some() => {
                    if !seek() {
                        keys.find_next(!e.event.modifiers.shift());
                    }
                }
                _ if keys.step_key(&e.event) => {}
                _ => return EventPropagation::Continue,
            }
            cx.prevent_default();
            EventPropagation::Stop
        })
        .style(|s| s.inset_right(12.0).width(380.0).max_width(94.0.pct()))
}

fn status(at: Option<usize>, all: usize, progress: Progress, silent: usize, pages: usize) -> String {
    match (progress, all, at) {
        (Progress::Idle, ..) => String::new(),
        (Progress::Searching, 0, _) => "Searching…".into(),
        (Progress::Done, 0, _) if silent >= pages => "No text to search".into(),
        (Progress::Done, 0, _) if silent == 1 => "No matches · 1 page without text".into(),
        (Progress::Done, 0, _) if silent > 1 => format!("No matches · {silent} pages without text"),
        (Progress::Done, 0, _) => "No matches".into(),
        (Progress::Searching, all, at) => format!("{} of {all}…", at.unwrap_or(0)),
        (Progress::Done, all, at) => format!("{} of {all}", at.unwrap_or(0)),
    }
}

// Contents

/// Whether a heading has others below it.
fn is_parent(headings: &[Heading], index: usize) -> bool {
    headings.get(index + 1).is_some_and(|next| next.depth > headings[index].depth)
}

/// The headings that no closed one hides.
fn open_headings(headings: &[Heading], open: &HashSet<usize>) -> Vec<usize> {
    let mut found = Vec::new();
    let mut hidden_below = usize::MAX;
    for (index, heading) in headings.iter().enumerate() {
        if heading.depth > hidden_below {
            continue;
        }
        found.push(index);
        hidden_below = if open.contains(&index) { usize::MAX } else { heading.depth };
    }
    found
}

/// The heading that a place comes under.
fn heading_at(headings: &[Heading], page: usize, y: f64) -> Option<usize> {
    let is_before = |heading: &Heading| {
        heading.target.is_some_and(|target| target.page < page || target.page == page && target.y.unwrap_or(0.0) <= y)
    };
    headings.iter().rposition(is_before)
}

/// The headings above one, which have to be open for it to be seen.
fn parents(headings: &[Heading], index: usize) -> Vec<usize> {
    let mut depth = headings[index].depth;
    let mut found = Vec::new();
    for above in (0..index).rev() {
        if headings[above].depth < depth {
            depth = headings[above].depth;
            found.push(above);
        }
    }
    found
}

/// Which headings are open, and which one the reader is at.
#[derive(Clone, Copy)]
pub struct Contents {
    open: RwSignal<HashSet<usize>>,
    here: Memo<Option<usize>>,
}

impl Contents {
    pub fn new(
        scope: Scope,
        shown: RwSignal<Option<Rc<Shown>>>,
        panel: RwSignal<Option<Panel>>,
        placement: Memo<Rc<Placement>>,
        spot: RwSignal<Spot>,
    ) -> Self {
        let open = scope.create_rw_signal(HashSet::<usize>::new());
        let is_shown = move || panel.get() == Some(Panel::Contents);
        let here = scope.create_memo(move |_| {
            if !is_shown() {
                return None;
            }
            let placement = placement.get();
            let pane = placement.pane();
            let at = placement.offset(spot.get()) + Vec2::new(pane.width / 2.0, LANDING * pane.height + 4.0);
            let (page, _, y) = placement.to_page(at)?;
            shown.with(|shown| heading_at(&shown.as_ref()?.document.headings, page, y))
        });
        // Each time it opens, the way to where the reader is lies open.
        scope.create_effect(move |_| {
            let Some(shown) = shown.get().filter(|_| is_shown()) else { return };
            let headings = &shown.document.headings;
            open.update(|open| {
                if headings.len() <= FEW {
                    open.extend(0..headings.len());
                }
                if let Some(here) = here.get_untracked() {
                    open.extend(parents(headings, here));
                }
            });
        });
        Self { open, here }
    }
}

pub fn contents(reader: &Rc<Reader>, is_full: bool) -> impl IntoView + use<> {
    let (shown, panel) = (reader.shown, reader.panel);
    let Contents { open, here } = reader.contents;
    let is_open = move || panel.get() == Some(Panel::Contents);
    let rows = {
        let reader = reader.clone();
        Stack::vertical()
            .children(move || {
                let Some(shown) = shown.get().filter(|_| is_open()) else { return Vec::new() };
                let headings = &shown.document.headings;
                if headings.is_empty() {
                    let none = Label::new("This paper has no bookmarks.");
                    return vec![none.style(|s| s.color(theme::muted()).font_size(12.5).padding(10.0)).into_any()];
                }
                let row = |index: usize| {
                    let parent = is_parent(headings, index);
                    contents_row(&reader, &headings[index], index, parent, here, open).into_any()
                };
                open.with(|open| open_headings(headings, open)).into_iter().map(row).collect()
            })
            .style(|s| s.width_full().gap(1.0).padding_horiz(6.0).padding_bottom(6.0))
    };
    let close = on_pages(reader, |reader| reader.panel.set(None));
    let header = Stack::horizontal()
        .children((
            Label::new("Contents").style(|s| s.semibold().font_size(13.0)),
            spacer(),
            icon_button(icon::X, "Close (Escape)", close),
        ))
        .style(|s| s.width_full().height(38.0).flex_shrink(0.0).padding_left(14.0).padding_right(5.0).items_center());
    let pane = reader.pane;
    let list = Stack::vertical()
        .children((header, quiet_scroll(Scroll::new(rows)).style(|s| s.width_full().min_height(0.0).flex_shrink(1.0))))
        .style(move |s| {
            let above = if is_full { theme::PANE_HEADER + 30.0 } else { 22.0 };
            s.width_full().max_height((pane.get().height - above).max(120.0))
        });
    floating(reader, list, is_full, is_open).style(|s| s.inset_left(12.0).width(330.0).max_width(92.0.pct()))
}

fn contents_row(
    reader: &Rc<Reader>,
    heading: &Heading,
    index: usize,
    is_parent: bool,
    here: Memo<Option<usize>>,
    open: RwSignal<HashSet<usize>>,
) -> impl IntoView + use<> {
    let target = heading.target;
    let is_here = Memo::new(move |_| here.get() == Some(index));
    let is_open = move || open.with(|open| open.contains(&index));
    let toggle = press_button()
        .children(icon_of(
            move || if is_open() { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT },
            13.0,
            move || if is_parent { theme::subtle() } else { Color::TRANSPARENT },
        ))
        .on_click(move |_| {
            if is_parent {
                open.update(|open| {
                    if !open.remove(&index) {
                        open.insert(index);
                    }
                });
            }
        })
        .accessible_label(format!("Show or hide what is below {}", heading.title))
        .style(|s| s.size(18.0, 26.0).flex_shrink(0.0).items_center().justify_center());
    let go = on_pages(reader, move |reader| {
        if let Some(target) = target {
            reader.panel.set(None);
            reader.follow(target);
        }
    });
    let number = target.map_or_else(String::new, |target| (target.page + 1).to_string());
    let choose = press_button()
        .children((
            Label::new(heading.title.clone()).style(|s| s.min_width(0.0).text_ellipsis()),
            spacer(),
            Label::new(number).style(|s| s.color(theme::subtle()).font_size(11.5).flex_shrink(0.0)),
        ))
        .on_click(move |_| go())
        .accessible_label(heading.title.clone())
        .style(|s| {
            s.flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .height_full()
                .gap(8.0)
                .items_center()
                .justify_start()
                .focus_ring()
        });
    let row = Stack::horizontal().children((toggle, choose));
    let id = row.id();
    if is_here.get_untracked() {
        Timer::next_frame(move || id.scroll_to(None));
    }
    let depth = heading.depth.min(6) as f64;
    row.style(move |s| {
        s.width_full()
            .height(28.0)
            .flex_shrink(0.0)
            .padding_left(14.0 * depth)
            .padding_right(8.0)
            .items_center()
            .border_radius(6.0)
            .font_size(12.5)
            .color(match (is_here.get(), target) {
                (true, _) => theme::accent_text(),
                (_, None) => theme::subtle(),
                _ => theme::text(),
            })
            .apply_if(is_here.get(), |s| s.background(theme::accent_strong()))
            .apply_if(target.is_some() && !is_here.get(), |s| s.hover(|s| s.background(theme::hover())))
    })
}

/// The header of a paper that fills the screen.
pub fn full_bar(reader: &Rc<Reader>) -> Stack {
    let name = reader.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (keys, pressed) = (reader.clone(), reader.clone());
    let row = Stack::horizontal()
        .children((
            file_icon("paper.pdf"),
            Label::new(name).style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis()),
            spacer(),
            controls(reader, || f64::INFINITY),
        ))
        .style(|s| {
            s.width_full()
                .height(theme::PANE_HEADER)
                .gap(8.0)
                .padding_left(14.0)
                .padding_right(6.0)
                .items_center()
                .border_radius(10.0)
                .background(theme::surface())
                .ring(theme::border())
                .floating()
        });
    Stack::new()
        .children(row)
        .on_event_cont(listener::PointerDown, move |_, _| pressed.keep_keyboard())
        .on_event(listener::KeyDown, move |cx, e| keys.on_key(cx, &e.event))
        .style(|s| s.absolute().inset_top(8.0).inset_left(8.0).inset_right(8.0))
}

#[cfg(test)]
mod tests {
    use super::super::links::Target;
    use super::*;

    fn heading(depth: usize, page: usize, y: f64) -> Heading {
        Heading { title: String::new(), depth, target: Some(Target { page, x: None, y: Some(y) }) }
    }

    #[test]
    fn a_closed_heading_hides_all_that_is_below_it() {
        let headings =
            [heading(0, 0, 0.0), heading(1, 1, 0.0), heading(2, 1, 300.0), heading(1, 2, 0.0), heading(0, 5, 90.0)];
        let open = |indices: &[usize]| open_headings(&headings, &indices.iter().copied().collect());
        assert_eq!(open(&[]), [0, 4]);
        assert_eq!(open(&[0]), [0, 1, 3, 4]);
        assert_eq!(open(&[0, 1]), [0, 1, 2, 3, 4]);
        assert_eq!(open(&[1]), [0, 4]);
        assert_eq!(parents(&headings, 2), [1, 0]);
        assert_eq!(heading_at(&headings, 1, 299.0), Some(1));
        assert_eq!(heading_at(&headings, 4, 0.0), Some(3));
        assert_eq!(heading_at(&headings[4..], 4, 0.0), None);
    }

    #[test]
    fn a_search_says_what_it_found_and_what_it_could_not_search() {
        assert_eq!(status(Some(2), 3, Progress::Done, 0, 90), "2 of 3");
        assert_eq!(status(None, 0, Progress::Searching, 0, 90), "Searching…");
        assert_eq!(status(None, 0, Progress::Done, 0, 90), "No matches");
        assert_eq!(status(None, 0, Progress::Done, 4, 90), "No matches · 4 pages without text");
        assert_eq!(status(None, 0, Progress::Done, 2, 2), "No text to search");
        assert_eq!(status(None, 0, Progress::Idle, 0, 2), "");
    }
}
