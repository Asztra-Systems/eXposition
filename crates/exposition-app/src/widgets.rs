//! The small controls the interface is made of.

use std::cell::Cell;

use floem::prelude::*;
use floem::style::{CursorStyle, Style};
use floem::text::{Attrs, AttrsList, FontStyle};
use floem::{AnyView, ViewId};

use crate::theme::{self, StyleExt, Tone};

macro_rules! icons {
    ($($name:ident = $file:literal),* $(,)?) => {
        pub mod icon {
            $(pub const $name: &str = include_str!(concat!("../assets/icons/", $file, ".svg"));)*
        }
    };
}

icons! {
    ARROW_LEFT = "arrow-left",
    ARROW_RIGHT = "arrow-right",
    ARROW_UP = "arrow-up",
    BOOK_OPEN = "book-open",
    BOT = "bot",
    CHECK = "check",
    CHEVRON_DOWN = "chevron-down",
    CHEVRON_RIGHT = "chevron-right",
    CHEVRON_UP = "chevron-up",
    CIRCLE_CHECK = "circle-check",
    CIRCLE_X = "circle-x",
    CODE = "code-xml",
    CONTENTS = "table-of-contents",
    COPY = "copy",
    FOLDER = "folder",
    FOLDER_OPEN = "folder-open",
    HISTORY = "history",
    INFO = "info",
    LOADER = "loader-circle",
    MAXIMIZE = "maximize-2",
    MINIMIZE = "minimize-2",
    MINUS = "minus",
    PANEL_BOTTOM = "panel-bottom",
    PANEL_LEFT = "panel-left",
    PANEL_RIGHT = "panel-right",
    PAUSE = "pause",
    PENCIL = "pencil",
    PLAY = "play",
    PLUS = "plus",
    REFRESH = "refresh-cw",
    SEARCH = "search",
    SQUARE = "square",
    TEXT_SELECT = "text-select",
    UNDO = "undo-2",
    WARNING = "triangle-alert",
    X = "x",
}

/// The icon of a file, in its own colours.
pub fn file_icon(name: &str) -> impl IntoView + use<> {
    let extension = name.rsplit('.').next().unwrap_or_default().to_lowercase();
    let svg = match extension.as_str() {
        "tex" | "sty" | "cls" => include_str!("../assets/files/tex.svg"),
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
    Tooltip::new(control, move || {
        Label::new(tip).style(|s| {
            s.background(theme::TOOLTIP)
                .color(theme::TOOLTIP_TEXT)
                .font_family(theme::SANS.to_owned())
                .font_size(12.0)
                .medium()
                .padding_horiz(8.0)
                .padding_vert(5.0)
                .border_radius(7.0)
                .floating()
        })
    })
}

thread_local! {
    /// The text that has the caret.
    static CARET: Cell<Option<ViewId>> = const { Cell::new(None) };
}

/// Whether a text that is being written has the caret.
pub fn has_caret() -> bool {
    CARET.get().is_some()
}

/// Lets `press_button` give the caret back to this text.
pub fn keep_caret(editor: TextEditor) -> TextEditor {
    let view = editor.editor().editor_view_id;
    editor
        .on_event_cont(listener::FocusGained, move |_, _| CARET.set(view.get_untracked()))
        // The text that gets the focus hears of it before the one that loses it.
        .on_event_cont(listener::FocusLost, move |_, _| {
            if CARET.get() == view.get_untracked() {
                CARET.set(None);
            }
        })
}

/// A button that leaves the caret in the text when it is clicked. A press
/// always moves Floem's focus, so the text asks for it again. The Tab key
/// reaches the button as usual.
pub fn press_button() -> Button {
    Button::new().on_event_cont(listener::PointerDown, |_, _| {
        if let Some(text) = CARET.get() {
            text.request_focus();
        }
    })
}

/// A square button with an icon. `name` is its tooltip and its name to
/// assistive technology.
pub fn icon_button(svg: &'static str, name: &'static str, action: impl Fn() + 'static) -> impl IntoView {
    icon_button_of(move || svg, name, action)
}

/// An icon button whose icon depends on something.
pub fn icon_button_of(
    svg: impl Fn() -> &'static str + 'static,
    name: &'static str,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let button = press_button()
        .children(icon_of(svg, 16.0, || theme::MUTED))
        .on_click(move |_| action())
        .accessible_label(name)
        .style(|s| {
            s.size(28.0, 28.0)
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .border_radius(7.0)
                .hover(|s| s.background(theme::HOVER))
                .active(|s| s.background(theme::ACTIVE))
                .focus_ring()
        });
    with_tip(button, name)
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

/// A button with an icon and a label.
pub fn button(
    svg: Option<&'static str>,
    label: impl Fn() -> String + 'static,
    emphasis: Emphasis,
    enabled: impl Fn() -> bool + Copy + 'static,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let color = move || match (enabled(), emphasis) {
        (false, _) => theme::DISABLED,
        (true, Emphasis::Primary) => Color::WHITE,
        (true, _) => theme::TEXT,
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
                Emphasis::Primary => s.background(theme::ACCENT).apply_if(enabled(), |s| {
                    s.hover(|s| s.background(theme::ACCENT_HOVER)).active(|s| s.background(theme::ACCENT_ACTIVE))
                }),
                Emphasis::Plain => {
                    s.background(theme::RAISED).ring(theme::BORDER_STRONG.with_alpha(0.55)).apply_if(enabled(), |s| {
                        s.hover(|s| s.background(theme::HOVER)).active(|s| s.background(theme::ACTIVE))
                    })
                }
                Emphasis::Quiet => s.apply_if(enabled(), |s| {
                    s.hover(|s| s.background(theme::HOVER)).active(|s| s.background(theme::ACTIVE))
                }),
            }
            .apply_if(!enabled() && emphasis == Emphasis::Primary, |s| s.background(theme::RAISED))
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

/// The gap between two regions, which can be dragged. `moved` is told how far
/// it was dragged since the last call.
pub fn splitter(axis: Axis, name: &'static str, moved: impl Fn(f64) + 'static) -> impl IntoView {
    let grab = RwSignal::new(None::<f64>);
    let hovered = RwSignal::new(false);
    let along = move |x: f64, y: f64| if axis == Axis::Horizontal { x } else { y };
    let grip = Empty::new().style(move |s| {
        let lit = grab.get().is_some() || hovered.get();
        let (long, thick) = if lit { (44.0, 4.0) } else { (28.0, 3.0) };
        let s = s.border_radius(2.0).background(if lit {
            theme::ACCENT_LINE
        } else {
            theme::BORDER_STRONG.with_alpha(0.6)
        });
        if axis == Axis::Horizontal { s.size(thick, long) } else { s.size(long, thick) }
    });
    Stack::new()
        .children(grip)
        .on_event_stop(listener::PointerDown, move |cx, e| {
            if let Some(pointer) = e.pointer.pointer_id {
                cx.request_pointer_capture(pointer);
            }
            let at = e.state.logical_point();
            grab.set(Some(along(at.x, at.y)));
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
            let s = s.items_center().justify_center().flex_shrink(0.0);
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
            s.handle_background(theme::SCROLLBAR)
                .handle_rounded(true)
                .track_background(Color::TRANSPARENT)
                .vertical_bar_inset(2.0)
                .horizontal_bar_inset(2.0)
        })
        .style(|s| s.scrollbar_width(6.0))
}

/// Running text in which `$…$` marks mathematics: letters are set in italics,
/// everything else upright.
pub fn prose(marked: &str, size: f32, color: Color) -> impl IntoView + use<> {
    let math = theme::families(theme::MATH);
    let sans = theme::families(theme::SANS);
    let plain = Attrs::new().family(&sans).font_size(size).color(color).line_height(1.55.into());
    let mut attrs = AttrsList::new(plain.clone());
    let mut text = String::new();
    for (index, part) in marked.split('$').enumerate() {
        if index % 2 == 0 {
            text.push_str(part);
            continue;
        }
        for c in part.chars() {
            let start = text.len();
            text.push(c);
            let style = if c.is_ascii_alphabetic() { FontStyle::Italic } else { FontStyle::Normal };
            attrs.add_span(start..text.len(), plain.clone().family(&math).font_size(size + 1.0).font_style(style));
        }
    }
    RichText::new(move || (text.clone(), attrs.clone())).style(|s: Style| s.width_full().min_width(0.0).text_wrap())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use floem::headless::HeadlessHarness;

    use super::*;

    #[test]
    fn a_button_leaves_the_caret_in_the_text_that_had_it_last() {
        let views: Rc<RefCell<Vec<_>>> = Rc::default();
        let made = views.clone();
        let column = move |_| {
            let text = || {
                let text = TextEditor::new("");
                made.borrow_mut().push(text.editor().editor_view_id);
                keep_caret(text).style(|s| s.size(200.0, 100.0))
            };
            Stack::vertical().children((text(), text(), press_button().style(|s| s.size(200.0, 100.0))))
        };
        let mut window = HeadlessHarness::open(column, (200.0, 300.0));
        for (index, view) in views.borrow().iter().enumerate() {
            window.click(100.0, 50.0 + 100.0 * index as f64);
            window.click(100.0, 250.0);
            assert!(window.is_focused(view.get_untracked().unwrap()), "text {index}");
        }
    }
}
