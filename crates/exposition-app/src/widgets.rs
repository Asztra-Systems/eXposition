//! The small controls the interface is made of.

use std::cell::Cell;
use std::rc::Rc;

use floem::event::{Event, EventPropagation, Phase, Phases, RouteKind};
use floem::prelude::*;
use floem::style::CursorStyle;
use floem::ui_events::keyboard::KeyboardEvent;
use floem::{AnyView, ViewId};

use crate::theme::{self, StyleExt, Tone};

macro_rules! icons {
    ($($name:ident = $file:literal),* $(,)?) => {
        pub mod icon {
            pub use xvc_core::{COPY_ICON as COPY, MINUS_ICON as MINUS, SQUARE_ICON as SQUARE};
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
    CHECK = "check",
    CHEVRON_DOWN = "chevron-down",
    CHEVRON_RIGHT = "chevron-right",
    CHEVRON_UP = "chevron-up",
    CIRCLE_CHECK = "circle-check",
    CIRCLE_X = "circle-x",
    CONTENTS = "table-of-contents",
    EXPAND = "expand",
    FILE_PLUS = "file-plus",
    FOLDER = "folder",
    FOLDER_OPEN = "folder-open",
    FOLDER_PLUS = "folder-plus",
    HIGHLIGHTER = "highlighter",
    HISTORY = "history",
    INFO = "info",
    LINK = "link",
    LOADER = "loader-circle",
    MAXIMIZE = "maximize-2",
    MINIMIZE = "minimize-2",
    NOTE = "note",
    PANEL_BOTTOM = "panel-bottom",
    PANEL_LEFT = "panel-left",
    PANEL_RIGHT = "panel-right",
    PAUSE = "pause",
    PENCIL = "pencil",
    PIN = "pin",
    PLAY = "play",
    PLUS = "plus",
    REFRESH = "refresh-cw",
    SEARCH = "search",
    SETTINGS = "settings",
    TEXT_SELECT = "text-select",
    TRASH = "trash-2",
    UNDO = "undo-2",
    WARNING = "triangle-alert",
    X = "x",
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
    Svg::new(svg).style(move |s| s.icon(size).color(color()))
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

/// A tooltip that depends on something. An empty one is not shown.
pub fn with_live_tip(control: impl IntoView + 'static, tip: impl Fn() -> String + 'static) -> impl IntoView {
    Tooltip::new(control, move || {
        let tip = tip();
        let is_empty = tip.is_empty();
        Label::new(tip).style(move |s| {
            s.background(theme::tooltip())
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

thread_local! {
    /// While Enter or the space bar is held: the view that had the focus when it went down,
    /// if the key was meant for that view.
    static HELD: Cell<Option<Option<ViewId>>> = const { Cell::new(None) };
}

/// Note where a key went down that clicks a button when it comes up. Floem clicks what
/// has the focus by then, which can be a dialog that the same key has just opened.
pub fn key_went_down(focused: Option<ViewId>) {
    HELD.set(Some(focused));
}

/// The key is up. The click it makes comes right after.
pub fn key_came_up() {
    Timer::next_frame(|| HELD.set(None));
}

/// A click that follows is that of the pointer.
pub fn pointer_went_down() {
    HELD.set(None);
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

/// Whether a click on a button is not that of a key that was pressed elsewhere.
pub fn is_meant_for(button: ViewId) -> bool {
    HELD.get().is_none_or(|pressed| pressed == Some(button))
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
    Button::new().on_event_cont(listener::PointerDown, |_, _| give_caret_back())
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
        .style(|s| {
            s.size(28.0, 28.0)
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .border_radius(7.0)
                .hover(|s| s.background(theme::hover()))
                .active(|s| s.background(theme::active()))
                .focus_ring()
        });
    with_live_tip(button, move || name.get())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Emphasis {
    /// The one action that matters here.
    Primary,
    /// An outlined action.
    Plain,
    /// An action in a row of others.
    Quiet,
}

/// The items of a long list, of which only those in view get views.
pub struct Rows<T>(pub Rc<Vec<T>>);

impl<T: Clone + 'static> VirtualVector<T> for Rows<T> {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(&self, range: std::ops::Range<usize>) -> impl Iterator<Item = T> {
        self.0[range].iter().cloned()
    }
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

pub fn menu_rule() -> impl IntoView {
    Empty::new().style(|s| s.width_full().height(1.0).margin_vert(5.0).background(theme::border()))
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
            let s = s
                .height(28.0)
                .flex_shrink(0.0)
                .gap(6.0)
                .padding_horiz(10.0)
                .items_center()
                .justify_center()
                .border_radius(7.0)
                .font_size(12.5)
                .medium()
                .color(color())
                .focus_ring();
            match emphasis {
                Emphasis::Primary => s.background(theme::accent()).apply_if(enabled(), |s| {
                    s.hover(|s| s.background(theme::accent_hover())).active(|s| s.background(theme::accent_active()))
                }),
                Emphasis::Plain => s
                    .background(theme::raised())
                    .ring(theme::border_strong().with_alpha(0.55))
                    .apply_if(enabled(), |s| {
                        s.hover(|s| s.background(theme::hover())).active(|s| s.background(theme::active()))
                    }),
                Emphasis::Quiet => s.apply_if(enabled(), |s| {
                    s.hover(|s| s.background(theme::hover())).active(|s| s.background(theme::active()))
                }),
            }
            .apply_if(!enabled() && emphasis == Emphasis::Primary, |s| s.background(theme::raised()))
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

#[derive(Clone, Copy, PartialEq)]
pub enum Axis {
    /// Between columns.
    Horizontal,
    /// Between rows.
    Vertical,
}

/// The gap between two regions, which can be dragged, and moved with the arrow
/// keys. `moved` is told how far it went since the last call.
pub fn splitter(axis: Axis, name: &'static str, moved: impl Fn(f64) + 'static) -> impl IntoView {
    let grab = RwSignal::new(None::<f64>);
    let (hovered, is_focused) = (RwSignal::new(false), RwSignal::new(false));
    let along = move |x: f64, y: f64| if axis == Axis::Horizontal { x } else { y };
    let grip = Empty::new().style(move |s| {
        let lit = grab.get().is_some() || hovered.get();
        let (long, thick) = if lit { (44.0, 4.0) } else { (28.0, 3.0) };
        let s = s.border_radius(2.0).background(if lit {
            theme::accent_line()
        } else {
            theme::border_strong().with_alpha(0.6)
        });
        if axis == Axis::Horizontal { s.size(thick, long) } else { s.size(long, thick) }
    });
    const STEP: f64 = 16.0;
    let moved = Rc::new(moved);
    let by_key = moved.clone();
    Stack::new()
        .children(grip)
        .on_event(listener::KeyDown, move |cx, e| {
            let by = match (&e.event.key, axis) {
                _ if !e.event.modifiers.is_empty() || cx.phase == Phase::Target && !is_focused.get_untracked() => 0.0,
                (Key::Named(NamedKey::ArrowLeft), Axis::Horizontal)
                | (Key::Named(NamedKey::ArrowUp), Axis::Vertical) => -STEP,
                (Key::Named(NamedKey::ArrowRight), Axis::Horizontal)
                | (Key::Named(NamedKey::ArrowDown), Axis::Vertical) => STEP,
                _ => 0.0,
            };
            if by == 0.0 {
                return EventPropagation::Continue;
            }
            by_key(by);
            EventPropagation::Stop
        })
        .on_event_cont(listener::FocusGained, move |_, _| is_focused.set(true))
        .on_event_cont(listener::FocusLost, move |_, _| is_focused.set(false))
        .on_event_stop(listener::PointerDown, move |cx, e| {
            if let Some(pointer) = e.pointer.pointer_id {
                cx.request_pointer_capture(pointer);
            }
            let at = e.state.logical_point();
            grab.set(Some(along(at.x, at.y)));
            give_caret_back();
        })
        .on_event_stop(listener::PointerMove, move |_, e| {
            if let Some(from) = grab.get_untracked() {
                let at = e.current.logical_point();
                moved(along(at.x, at.y) - from);
            }
        })
        .on_event_stop(listener::PointerUp, move |_, _| grab.set(None))
        .on_event_stop(listener::LostPointerCapture, move |_, _| grab.set(None))
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
        .accessible_label(name)
        .style(move |s| {
            let s =
                s.items_center().justify_center().flex_shrink(0.0).keyboard_navigable().border_radius(4.0).focus_ring();
            if axis == Axis::Horizontal {
                s.width(theme::GAP).height_full().cursor(CursorStyle::ColResize)
            } else {
                s.height(theme::GAP).width_full().cursor(CursorStyle::RowResize)
            }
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
    use floem::views::editor::Editor;

    use super::*;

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
