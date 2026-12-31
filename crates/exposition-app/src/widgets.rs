//! The small controls the interface is made of.

use std::cell::Cell;

use floem::event::{Event, Phases, RouteKind, listener};
use floem::kurbo::{Rect, Size, Vec2};
use floem::prelude::*;
use floem::ui_events::keyboard::KeyboardEvent;
use floem::{AnyView, ViewId};
pub use xvc_core::{Rows, Weight as Emphasis, menu_rule};
use xvc_core::{pressable, weighty};

use crate::theme::{self, StyleExt, Tone};

macro_rules! icons {
    ($($name:ident = $file:literal),* $(,)?) => {
        pub mod icon {
            pub use xvc_core::{
                CHECK_ICON as CHECK, CHEVRON_DOWN_ICON as CHEVRON_DOWN, CHEVRON_RIGHT_ICON as CHEVRON_RIGHT,
                CHEVRON_UP_ICON as CHEVRON_UP, CLOSE_ICON as X, COPY_ICON as COPY, FILE_PLUS_ICON as FILE_PLUS,
                FOLDER_ICON as FOLDER, FOLDER_OPEN_ICON as FOLDER_OPEN, FOLDER_PLUS_ICON as FOLDER_PLUS,
                HISTORY_ICON as HISTORY, MINUS_ICON as MINUS, PANEL_BOTTOM_ICON as PANEL_BOTTOM,
                PANEL_LEFT_ICON as PANEL_LEFT, PLUS_ICON as PLUS, REFRESH_CW_ICON as REFRESH, SQUARE_ICON as SQUARE,
                TRIANGLE_ALERT_ICON as WARNING,
            };
            $(pub const $name: &str = include_str!(concat!("../assets/icons/", $file, ".svg"));)*
        }
    };
}

icons! {
    ARROW_LEFT = "arrow-left",
    ARROW_RIGHT = "arrow-right",
    ARROW_UP = "arrow-up",
    BOOK_OPEN = "book-open",
    BOOKMARK = "bookmark",
    BOT = "bot",
    CIRCLE_CHECK = "circle-check",
    CIRCLE_X = "circle-x",
    CONTENTS = "table-of-contents",
    EXPAND = "expand",
    HIGHLIGHTER = "highlighter",
    INFO = "info",
    LINK = "link",
    LOADER = "loader-circle",
    MAXIMIZE = "maximize-2",
    MINIMIZE = "minimize-2",
    NOTE = "note",
    PANEL_RIGHT = "panel-right",
    PAUSE = "pause",
    PENCIL = "pencil",
    PIN = "pin",
    PLAY = "play",
    SEARCH = "search",
    SETTINGS = "settings",
    TEXT_SELECT = "text-select",
    TRASH = "trash-2",
    UNDO = "undo-2",
}

/// The icon of a file, in its own colours.
pub fn file_icon(name: &str) -> impl IntoView + use<> {
    let extension = name.rsplit('.').next().unwrap_or_default().to_lowercase();
    let svg = match extension.as_str() {
        "tex" | "sty" | "cls" => include_str!("../assets/files/tex.svg"),
        "typ" => include_str!("../assets/files/typst.svg"),
        "lean" => include_str!("../assets/files/lean.svg"),
        "pdf" => include_str!("../assets/files/pdf.svg"),
        "bib" => include_str!("../assets/files/bibliography.svg"),
        "md" => include_str!("../assets/files/markdown.svg"),
        "png" | "jpg" | "jpeg" | "svg" | "gif" => include_str!("../assets/files/image.svg"),
        _ => include_str!("../assets/files/document.svg"),
    };
    Svg::new(svg).style(|s| s.icon(16.0))
}

pub fn icon(svg: &'static str, size: f64, color: impl Fn() -> Color + 'static) -> impl IntoView {
    icon_of(move || svg, size, color)
}

/// An icon that changes.
pub fn icon_of(
    svg: impl Fn() -> &'static str + 'static,
    size: f64,
    color: impl Fn() -> Color + 'static,
) -> impl IntoView {
    xvc_core::icon(svg, size, move |_| color())
}

/// A view that may be left out.
pub fn maybe(view: Option<impl IntoView + 'static>) -> Vec<AnyView> {
    view.map(IntoView::into_any).into_iter().collect()
}

/// Text that changes.
pub fn text(content: impl Fn() -> String + 'static) -> Label {
    Label::new(content)
}

pub fn spacer() -> impl IntoView {
    Empty::new().style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0))
}

pub fn with_tip(control: impl IntoView + 'static, tip: &'static str) -> impl IntoView {
    with_live_tip(control, move || tip.into())
}

/// How far a tip has to move to be seen whole. Where there is no room below the pointer it goes above, so that it never
/// covers what is pointed at.
fn into_window(tip: Rect, window: Size) -> Vec2 {
    /// From the edge of the window, and how far below the pointer Floem puts it.
    const EDGE: f64 = 4.0;
    const CLEAR: f64 = 10.0;
    let across = (window.width - EDGE - tip.x1).min(0.0).max(EDGE - tip.x0);
    let up = -(tip.height() + 2.0 * CLEAR);
    let is_low = tip.y1 > window.height - EDGE && tip.y0 + up >= 0.0;
    Vec2::new(if tip.x1 > window.width - EDGE { across } else { 0.0 }, if is_low { up } else { 0.0 })
}

/// A tooltip that depends on something. An empty one is not shown.
pub fn with_live_tip(control: impl IntoView + 'static, tip: impl Fn() -> String + 'static) -> impl IntoView {
    Tooltip::new(control, move || {
        let tip = tip();
        let is_empty = tip.is_empty();
        let moved = RwSignal::new(Vec2::ZERO);
        let label = Label::new(tip);
        let (id, window) = (label.id(), label.id().root());
        // Floem puts it right of the pointer and below it, also where the window ends.
        let label = label.on_event_cont(listener::UpdatePhaseBoxTreeCommit, move |_, _| {
            let before = moved.get_untracked();
            let by = into_window(id.visual_rect_no_clip() - before, window.size().unwrap_or_default());
            if by != before {
                moved.set(by);
            }
        });
        label.style(move |s| {
            s.translate_x(moved.get().x)
                .translate_y(moved.get().y)
                .background(theme::tooltip())
                .color(theme::tooltip_text())
                .font_family(theme::SANS.to_owned())
                .font_size(12.0)
                .medium()
                .padding_horiz(8.0)
                .padding_vert(5.0)
                .border_radius(7.0)
                .floating()
                .apply_if(is_empty, |s| s.hide())
        })
    })
}

thread_local! {
    /// The text that has the caret.
    static CARET: Cell<Option<ViewId>> = const { Cell::new(None) };
}

/// Give a field the keyboard once it is there, with the caret behind what is in it already.
/// Floem leaves that before it.
pub fn begin_behind(field: ViewId) {
    let pressed = KeyboardEvent { key: Key::Named(NamedKey::End), ..KeyboardEvent::default() };
    let route = RouteKind::Directed { target: field.element_id(), phases: Phases::TARGET };
    Timer::next_frame(move || {
        field.request_focus();
        // Only a field that has the keyboard takes a key.
        Timer::next_frame(move || field.route_event(Event::Key(pressed.into()), route));
    });
}

/// Whether a text that is being written has the caret.
pub fn has_caret() -> bool {
    CARET.get().is_some()
}

/// Lets `press_button` give the caret back to this text, and the caret blink only while it has the keyboard.
pub fn keep_caret(editor: TextEditor) -> TextEditor {
    let view = editor.editor().editor_view_id;
    xvc_core::blink_with_keyboard(editor)
        .on_event_cont(listener::FocusGained, move |_, _| CARET.set(view.get_untracked()))
        // The text that gets the focus hears of it before the one that loses it.
        .on_event_cont(listener::FocusLost, move |_, _| {
            if CARET.get() == view.get_untracked() {
                CARET.set(None);
            }
        })
        // One that is closed does not lose the focus first.
        .on_cleanup(move || {
            if CARET.get() == view.try_get_untracked().flatten() {
                CARET.set(None);
            }
        })
}

/// A button that leaves the caret in the text when it is clicked. A press
/// always moves Floem's focus, so the text asks for it again. The Tab key
/// reaches the button as usual.
pub fn press_button() -> Button {
    xvc_core::press_button().on_event_cont(listener::PointerDown, |_, _| give_caret_back())
}

fn give_caret_back() {
    if let Some(text) = CARET.get() {
        text.request_focus();
    }
}

/// A short message over a pane, for as long as there is one.
pub fn notice(message: impl Fn() -> Option<String> + 'static) -> impl IntoView {
    let message = Memo::new(move |_| message());
    Stack::new()
        .children(text(move || message.get().unwrap_or_default()).style(move |s| {
            s.background(theme::tooltip())
                .color(theme::tooltip_text())
                .font_size(12.5)
                .padding_horiz(12.0)
                .padding_vert(7.0)
                .border_radius(10.0)
                .floating()
                .text_wrap()
                .max_width_full()
                .apply_if(message.with(Option::is_none), |s| s.hide())
        }))
        .style(|s| {
            s.absolute()
                .size_full()
                .items_end()
                .justify_center()
                .padding_horiz(12.0)
                .padding_bottom(20.0)
                .pointer_events_none()
        })
}

/// A square button with an icon. `name` is its tooltip and its name to
/// assistive technology.
pub fn icon_button(svg: &'static str, name: &'static str, action: impl Fn() + 'static) -> impl IntoView {
    live_button(move || svg, theme::muted, move || name.into(), action)
}

/// An icon button whose icon and name depend on something.
pub fn icon_button_of(
    svg: impl Fn() -> &'static str + 'static,
    name: impl Fn() -> &'static str + 'static,
    action: impl Fn() + 'static,
) -> impl IntoView {
    live_button(svg, theme::muted, move || name().into(), action)
}

/// An icon button for something that is shown or hidden, and that says which.
pub fn toggle_button(
    svg: &'static str,
    name: &'static str,
    keys: &'static str,
    is_on: impl Fn() -> bool + 'static,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let is_on = Memo::new(move |_| is_on());
    let color = move || if is_on.get() { theme::text() } else { theme::subtle() };
    let name = move || format!("{} {name} ({keys})", if is_on.get() { "Hide" } else { "Show" });
    live_button(move || svg, color, name, action)
}

fn live_button(
    svg: impl Fn() -> &'static str + 'static,
    color: impl Fn() -> Color + 'static,
    name: impl Fn() -> String + 'static,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let name = Memo::new(move |_| name());
    let button = press_button()
        .children(icon_of(svg, 16.0, color))
        .on_click(move |_| action())
        .semantics(move |node| node.set_label(name.get()))
        .style(|s| s.apply(pressable()).size(28.0, 28.0).justify_center().border_radius(7.0).focus_ring());
    with_live_tip(button, move || name.get())
}

/// One of a few choices beside each other.
pub fn segment(
    label: impl Into<String>,
    is_chosen: impl Fn() -> bool + Copy + 'static,
    choose: impl Fn() + 'static,
) -> impl IntoView {
    let label = label.into();
    press_button()
        .children(Label::new(label.clone()))
        .on_click(move |_| choose())
        .semantics(move |node| {
            node.set_label(if is_chosen() { format!("{label}, chosen") } else { label.clone() });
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
        })
}

pub fn segment_row(segments: Vec<AnyView>) -> Stack {
    Stack::horizontal().children(segments).style(|s| {
        s.gap(2.0).padding(2.0).items_center().flex_shrink(0.0).border_radius(8.0).background(theme::sunken())
    })
}

/// A row of a menu. Where something can be chosen, it has room for a check mark.
pub fn menu_row<C: Fn() -> bool + 'static>(
    label: impl Into<String>,
    keys: impl Into<String>,
    chosen: Option<C>,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let label = label.into();
    let chosen = chosen.map(|chosen| Memo::new(move |_| chosen()));
    let is_chosen = move || chosen.is_some_and(|chosen| chosen.get());
    let check = chosen
        .map(|_| icon(icon::CHECK, 14.0, move || if is_chosen() { theme::accent_text() } else { Color::TRANSPARENT }));
    press_button()
        .children(maybe(check))
        .children((
            Label::new(label.clone()).style(|s| s.min_width(0.0).text_ellipsis()),
            spacer(),
            Label::new(keys.into()).style(|s| s.color(theme::subtle()).font_size(11.5).flex_shrink(0.0)),
        ))
        .on_click(move |_| action())
        .semantics(move |node| {
            node.set_label(if is_chosen() { format!("{label}, chosen") } else { label.clone() });
        })
        .style(|s| {
            s.width_full()
                .height(28.0)
                .gap(8.0)
                .padding_horiz(8.0)
                .items_center()
                .border_radius(6.0)
                .font_size(12.5)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        })
}

/// A button with an icon and a label.
pub fn button(
    svg: Option<&'static str>,
    label: impl Fn() -> String + 'static,
    emphasis: Emphasis,
    enabled: impl Fn() -> bool + Copy + 'static,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let color = move || match (enabled(), emphasis) {
        (false, _) => theme::disabled(),
        (true, Emphasis::Primary) => Color::WHITE,
        (true, _) => theme::text(),
    };
    let name = Memo::new(move |_| label());
    let icon = svg.map(|svg| icon(svg, 14.0, color).into_any());
    press_button()
        .children(icon.into_iter().chain([Label::new(move || name.get()).into_any()]).collect::<Vec<_>>())
        .on_click(move |_| {
            if enabled() {
                action();
            }
        })
        .semantics(move |node| {
            node.set_label(name.get());
            if !enabled() {
                node.set_disabled();
            }
        })
        .style(move |s| {
            let s = s.apply(weighty(emphasis)).gap(6.0).color(color()).focus_ring();
            if enabled() {
                return s
                    .apply_if(emphasis == Emphasis::Primary, |s| s.active(|s| s.background(theme::accent_active())));
            }
            let still = if emphasis == Emphasis::Quiet { Color::TRANSPARENT } else { theme::raised() };
            s.background(still).hover(|s| s.background(still)).active(|s| s.background(still))
        })
}

/// A small status label.
pub fn chip(
    svg: impl Fn() -> &'static str + 'static,
    label: impl Fn() -> String + 'static,
    tone: impl Fn() -> Tone + Copy + 'static,
) -> impl IntoView {
    Stack::horizontal().children((icon_of(svg, 14.0, move || tone().text), Label::new(label))).style(move |s| {
        s.height(22.0)
            .gap(6.0)
            .padding_horiz(8.0)
            .items_center()
            .flex_shrink(0.0)
            .border_radius(4.0)
            .font_size(12.0)
            .medium()
            .color(tone().text)
            .background(tone().plane)
            .ring(tone().border)
    })
}

/// Scrollbars that keep out of the way.
pub fn quiet_scroll(scroll: Scroll) -> Scroll {
    scroll
        .scroll_style(|s| {
            s.handle_background(theme::scrollbar())
                .handle_rounded(true)
                .track_background(Color::TRANSPARENT)
                .vertical_bar_inset(2.0)
                .horizontal_bar_inset(2.0)
        })
        .style(|s| s.scrollbar_width(6.0))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use floem::headless::HeadlessHarness;
    use floem::kurbo::Point;
    use floem::views::editor::Editor;

    use super::*;

    /// Two buttons at the right edge of a window, one at the left and one at the foot.
    #[test]
    fn a_tip_is_seen_whole_and_leaves_its_button_free() {
        const WORDS: &str = "Fit the page to the width of the window (Ctrl+0)";
        let pressed: Rc<RefCell<Vec<_>>> = Rc::default();
        let presses = pressed.clone();
        let view = move |_| {
            let button = |name: &'static str, x: f64, y: f64| {
                let presses = presses.clone();
                let button = press_button().on_click(move |_| presses.borrow_mut().push(name));
                let button = button.style(|s| s.size(28.0, 28.0));
                with_tip(button, WORDS).into_view().style(move |s| s.absolute().inset_left(x).inset_top(y))
            };
            Stack::new()
                .children((
                    button("last", 1412.0, 54.0),
                    button("beside", 1380.0, 54.0),
                    button("left", 0.0, 54.0),
                    button("low", 1412.0, 872.0),
                ))
                .style(|s| s.size_full())
        };
        for scale in [1.0, 1.5] {
            let mut window = HeadlessHarness::open(view.clone(), (1440.0, 900.0));
            window.set_scale(scale);
            let root = window.root_id();
            let tip = move || root.children().last().copied().filter(|_| root.children().len() > 1);
            for (name, x, y) in
                [("last", 1438.0, 68.0), ("beside", 1394.0, 60.0), ("left", 2.0, 80.0), ("low", 1430.0, 890.0)]
            {
                window.pointer_move(x, y);
                window.advance_clock(std::time::Duration::from_millis(700));
                window.settle().unwrap();
                let place = tip().unwrap_or_else(|| panic!("{name} has no tip")).visual_rect_no_clip();
                let inside = Rect::new(0.0, 0.0, 1440.0, 900.0);
                assert!(place.width() > 250.0 && place.height() < 40.0, "{name}, {scale}: {place:?} is on one line");
                assert!(inside.contains_rect(place), "{name}, {scale}: {place:?}");
                assert!(!place.inflate(4.0, 4.0).contains(Point::new(x, y)), "{name}, {scale}: under the pointer");
                window.click(x, y);
                window.settle().unwrap();
                assert!(tip().is_none(), "{name} was pressed");
                assert_eq!(pressed.borrow_mut().pop(), Some(name));
                window.pointer_move(700.0, 400.0);
            }
            // The window gets smaller while one is there.
            window.pointer_move(1394.0, 60.0);
            window.advance_clock(std::time::Duration::from_millis(700));
            window.settle().unwrap();
            window.set_size(1400.0, 900.0);
            window.settle().unwrap();
            assert!(tip().is_none_or(|tip| tip.visual_rect_no_clip().x1 <= 1400.0), "{scale}");
        }
    }

    #[test]
    fn a_button_leaves_the_caret_in_the_text_that_had_it_last_and_no_other_blinks() {
        let texts: Rc<RefCell<Vec<_>>> = Rc::default();
        let made = texts.clone();
        let column = move |_| {
            let text = || {
                let text = TextEditor::new("");
                made.borrow_mut().push(text.editor().clone());
                keep_caret(text).style(|s| s.size(200.0, 100.0))
            };
            Stack::vertical().children((text(), text(), press_button().style(|s| s.size(200.0, 100.0))))
        };
        let mut window = HeadlessHarness::open(column, (200.0, 300.0));
        for (index, text) in texts.borrow().iter().enumerate() {
            window.click(100.0, 50.0 + 100.0 * index as f64);
            window.click(100.0, 250.0);
            assert!(window.is_focused(text.editor_view_id.get_untracked().unwrap()), "text {index}");
            let blinks = |text: &Editor| text.cursor_info.blink_timer.get_untracked().is_some();
            let blinking: Vec<_> = texts.borrow().iter().map(blinks).collect();
            assert_eq!(blinking, [index == 0, index == 1]);
        }
    }
}
