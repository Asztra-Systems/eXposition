//! What an answer can hold beside text: a displayed equation and a piece of code.

use std::rc::Rc;
use std::time::Duration;

use floem::AnyView;
use floem::Clipboard;
use floem::prelude::*;
use floem_renderer::usvg;

use crate::prose::{self, Ink, Level, Look, OnPage, PageLink, Span};
use crate::theme::{self, StyleExt};
use crate::widgets::{icon, icon_of, press_button, quiet_scroll, spacer, text, with_live_tip};

/// How wide the pane of the conversation is, and what follows from it.
#[derive(Clone, Copy)]
pub struct Room {
    width: RwSignal<f64>,
    /// How much of the conversation is in view at once.
    pub height: RwSignal<f64>,
    /// Whether the newest answer is to stay in view. It is not where somebody reads
    /// something else.
    pub follows: RwSignal<bool>,
    /// Where a page leads that an answer names.
    pages: RwSignal<Option<OnPage>>,
}

impl Room {
    pub fn new() -> Self {
        Self {
            width: RwSignal::new(760.0),
            height: RwSignal::new(0.0),
            follows: RwSignal::new(true),
            pages: RwSignal::new(None),
        }
    }

    /// The same for one answer, where this happens with the pages that it names.
    pub fn leading(self, follow: impl Fn(&PageLink) + 'static) -> Self {
        Self { pages: RwSignal::new(Some(Rc::new(follow))), ..self }
    }

    pub fn on_page(self) -> Option<OnPage> {
        self.pages.get_untracked()
    }

    /// Whether that is another width than before.
    pub fn set(self, width: f64) -> bool {
        let is_new = (self.width.get_untracked() - width).abs() > 0.5;
        if is_new {
            self.width.set(width);
        }
        is_new
    }

    pub fn is_narrow(self) -> bool {
        self.width.get() < 415.0
    }

    /// Beside others in a small window. Words need all of it then.
    pub fn is_slim(self) -> bool {
        self.width.get() < 260.0
    }

    /// Between the pane's edge and a bubble or Lemma's mark.
    pub fn side(self) -> f64 {
        if self.is_narrow() { 12.0 } else { 20.0 }
    }

    /// The most that a bubble of nothing but text takes.
    pub fn text(self, most: f64) -> f64 {
        (0.82 * self.width.get()).min(most)
    }

    /// Between the edge of a long answer and what is in it.
    pub fn inset(self) -> f64 {
        if self.is_narrow() { 11.0 } else { 16.0 }
    }
}

/// An equation typeset beforehand, with its source.
#[derive(Clone, Copy)]
pub struct Equation {
    /// Its outlines. Only their shape matters; they get the colour of the text.
    pub picture: &'static str,
    /// Its size where text has the usual size.
    pub size: (f64, f64),
    pub source: &'static str,
    /// How it is read out.
    pub spoken: &'static str,
}

/// An equation in the middle of its line, and a way to its source. Without a
/// usable picture there is only the source.
pub fn equation(equation: Equation) -> impl IntoView {
    let has_picture = usvg::Tree::from_str(equation.picture, &usvg::Options::default()).is_ok();
    let picture = Svg::new(if has_picture { equation.picture } else { "<svg xmlns='http://www.w3.org/2000/svg'/>" })
        .accessible_label(equation.spoken)
        .style(move |s| {
            let scale = theme::chat_scale();
            s.size(equation.size.0 * scale, equation.size.1 * scale).flex_shrink(0.0).color(theme::reply_text())
        });
    framed(picture.into_any(), equation.spoken.into(), equation.source.into(), has_picture)
}

/// A formula in the middle of its line with a way to its source, whatever it was set
/// with.
pub fn framed(picture: AnyView, spoken: String, source: String, has_picture: bool) -> impl IntoView {
    let as_source = RwSignal::new(!has_picture);
    let picture = Stack::new().children(picture).semantics(move |node| {
        node.set_role(floem::accesskit::Role::Math);
        node.set_label(spoken.clone());
    });
    let picture = quiet_scroll(Scroll::new(
        Stack::new().children(picture).style(|s| s.min_width_full().justify_center().items_center()),
    ))
    .style(move |s| s.width_full().min_width(0.0).apply_if(as_source.get(), |s| s.hide()));
    let source = vec![Span { text: source, look: Look::Code(Ink::Text), level: Level::Line, to: None }];
    let source = quiet_scroll(Scroll::new(prose::code(source, || 12.5 * theme::chat_scale() as f32)))
        .style(move |s| s.max_width_full().min_width(0.0).apply_if(!as_source.get(), |s| s.hide()));
    let toggle = press_button()
        .children(text(move || if as_source.get() { "∑" } else { "TeX" }.into()))
        .on_click(move |_| as_source.update(|shown| *shown = !*shown))
        .semantics(move |node| {
            node.set_label(if as_source.get() { "Show the equation" } else { "Show the TeX source" });
        })
        .style(|s| {
            s.width(34.0)
                .height(26.0)
                .items_center()
                .justify_center()
                .border_radius(6.0)
                .font_family(theme::MONO.to_owned())
                .font_size(12.0)
                .color(theme::reply_faint())
                .hover(|s| s.background(theme::reply_hover()).color(theme::reply_text()))
                .focus_ring()
        });
    let toggle = Stack::new()
        .children(with_live_tip(toggle, move || if as_source.get() { "Show the equation" } else { "Show TeX" }.into()))
        .style(move |s| s.absolute().inset_right(0.0).apply_if(!has_picture, |s| s.hide()));
    // The toggle has its own room on the right, and the same is left free on
    // the other side, so that the equation is in the middle and never below it.
    Stack::horizontal().children((picture, source, toggle)).style(move |s| {
        s.width_full()
            .min_height(60.0 * theme::chat_scale())
            .margin_top(1.0)
            .margin_bottom(4.0)
            .padding_right(38.0)
            .padding_left(if as_source.get() { 0.0 } else { 38.0 })
            .items_center()
            .justify_center()
    })
}

/// Code to read and to copy, with what it printed when it was tried.
pub struct Code {
    pub language: String,
    pub spans: Vec<Span>,
    pub output: Option<&'static str>,
}

pub fn code(code: Code, room: Room) -> impl IntoView {
    let is_open = RwSignal::new(true);
    let copied = RwSignal::new(false);
    let (language, known) = (code.language.clone(), code.language.clone());
    let raw: Rc<str> = code.spans.iter().map(|span| span.text.as_str()).collect::<String>().into();
    let fold = press_button()
        .children((
            icon_of(
                move || if is_open.get() { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT },
                15.0,
                theme::reply_faint,
            ),
            Label::new(language.clone()),
        ))
        .on_click(move |_| is_open.update(|open| *open = !*open))
        .semantics(move |node| {
            node.set_label(format!("{language} code, {}", if is_open.get() { "shown" } else { "folded" }));
        })
        .style(|s| tool(s).semibold().color(theme::text()));
    let copy = press_button()
        .children((
            icon_of(move || if copied.get() { icon::CHECK } else { icon::COPY }, 14.0, theme::reply_faint),
            text(move || if copied.get() { "Copied" } else { "Copy" }.into()),
        ))
        .on_click(move |_| {
            let _ = Clipboard::set_contents(raw.to_string());
            copied.set(true);
            Timer::after(Duration::from_millis(2100), move || copied.set(false));
        })
        .accessible_label(format!("Copy the {known} code"))
        .style(tool);
    let size = || 12.5 * theme::chat_scale() as f32;
    let lines = quiet_scroll(Scroll::new(
        Stack::new()
            .children(prose::code(code.spans, size))
            .style(move |s| s.padding_horiz(room.inset()).padding_top(2.0).padding_bottom(10.0)),
    ))
    .style(|s| s.width_full().min_width(0.0));
    let output = code.output.map(|output| {
        let printed = vec![Span { text: output.into(), look: Look::Code(Ink::Output), level: Level::Line, to: None }];
        Stack::horizontal()
            .children((Label::new("Example output"), prose::code(printed, size)))
            .style(move |s| {
                s.width_full()
                    .gap(12.0)
                    .items_center()
                    .padding_horiz(room.inset())
                    .padding_vert(6.0)
                    .border_top(1.0)
                    .border_color(theme::reply_line().with_alpha(0.6))
                    .font_size(12.0)
                    .color(theme::reply_faint())
            })
            .into_any()
    });
    let body = Stack::vertical()
        .children(std::iter::once(lines.into_any()).chain(output).collect::<Vec<_>>())
        .style(move |s| s.width_full().min_width(0.0).apply_if(!is_open.get(), |s| s.hide()));
    Stack::vertical()
        .children((
            Stack::horizontal()
                .children((fold, spacer(), copy))
                .style(move |s| s.width_full().height(35.0).items_center().padding_horiz(room.inset() - 7.0)),
            body,
        ))
        .style(band)
}

/// A part of an answer from one edge of its bubble to the other, between quiet
/// lines.
pub fn band(s: floem::style::Style) -> floem::style::Style {
    s.width_full()
        .min_width(0.0)
        .background(theme::code_plane())
        .border_top(1.0)
        .border_bottom(1.0)
        .border_color(theme::reply_line())
}

/// A small button in a band.
pub fn tool(s: floem::style::Style) -> floem::style::Style {
    s.height(28.0)
        .min_width(28.0)
        .flex_shrink(0.0)
        .gap(5.0)
        .padding_horiz(7.0)
        .items_center()
        .justify_center()
        .border_radius(6.0)
        .font_size(12.0)
        .medium()
        .color(theme::reply_faint())
        .hover(|s| s.background(theme::reply_hover()).color(theme::reply_text()))
        .focus_ring()
}
