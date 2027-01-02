//! Running text with a little mathematics in it, and code in colours: text that
//! wraps, and that can be selected and copied.
//!
//! In the text `$…$` marks mathematics, where letters are set in italics and
//! everything else upright, `^` and `_` raise and lower what follows, and
//! `**…**` marks bold. This is all it knows; a formula of more than one line
//! needs something else.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use floem::accesskit;
use floem::context::{EventCx, UpdateCx};
use floem::event::{Event, EventPropagation, Phase};
use floem::kurbo::Point;
use floem::paint::PaintCx;
use floem::prelude::*;
use floem::reactive::UpdaterEffect;
use floem::style::{CursorStyle, NoWrapOverflow, TextOverflow};
use floem::text::{
    Affinity, Attrs, AttrsList, Cursor, FontStyle, FontWeight, LineHeightValue, OverflowWrap, TextLayout,
    TextLayoutState, TextSelection, WordBreak,
};
use floem::ui_events::keyboard::KeyState;
use floem::ui_events::pointer::{PointerButton, PointerEvent};
use floem::view::LayoutNodeCx;
use floem::{Clipboard, ViewId};
use floem_renderer::Renderer;

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    Plain,
    Strong,
    /// Said with a stress.
    Slanted,
    /// Mathematics in bold.
    Heavy,
    /// A letter that stands for something.
    Letter,
    /// The rest of mathematics.
    Sign,
    Code(Ink),
    /// Leads to a page of a paper.
    Link,
}

/// A page of a paper that an answer names, with the words that it says are there.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PageLink {
    /// What Lemma calls the paper.
    pub document: String,
    /// The first one is 1.
    pub page: usize,
    pub words: Option<String>,
}

/// What happens when somebody follows a link.
pub type OnPage = Rc<dyn Fn(&PageLink)>;

/// The colours of code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Text,
    /// A word of the language.
    Word,
    Name,
    Number,
    Output,
}

impl Ink {
    fn color(self) -> Color {
        match self {
            Self::Text => theme::text(),
            Self::Word => theme::code_word(),
            Self::Name => theme::code_name(),
            Self::Number => theme::code_number(),
            Self::Output => theme::code_output(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Line,
    Raised,
    Lowered,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub look: Look,
    pub level: Level,
    pub to: Option<Rc<PageLink>>,
}

/// Read the marks of a text. A mark without its other half is shown as it is.
pub fn read(marked: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let is_paired = marked.matches('$').count().is_multiple_of(2);
    for (index, part) in marked.split('$').enumerate() {
        if is_paired && index % 2 == 1 {
            read_math(part, &mut spans);
            continue;
        }
        if !is_paired && index > 0 {
            push(&mut spans, "$", Look::Plain, Level::Line);
        }
        let is_even = part.matches("**").count().is_multiple_of(2);
        for (index, part) in part.split("**").enumerate() {
            if !is_even && index > 0 {
                push(&mut spans, "**", Look::Plain, Level::Line);
            }
            let look = if is_even && index % 2 == 1 { Look::Strong } else { Look::Plain };
            push(&mut spans, part, look, Level::Line);
        }
    }
    spans
}

/// Letters that are small and low by themselves, which the font has upright only.
const LOW: [(char, char); 4] = [('ₙ', 'n'), ('ₖ', 'k'), ('ᵢ', 'i'), ('ₘ', 'm')];

/// The same for figures, from 0 to 9.
const LOW_FIGURES: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];
const HIGH_FIGURES: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];

/// Raised or lowered text that stands in something raised or lowered already.
pub fn small(text: &str, level: Level) -> String {
    let (figures, mark) = if level == Level::Raised { (HIGH_FIGURES, '^') } else { (LOW_FIGURES, '_') };
    let own = |one: char| {
        let figure = one.to_digit(10).map(|at| figures[at as usize]);
        figure.or_else(|| LOW.iter().find(|(_, letter)| *letter == one && level == Level::Lowered).map(|(low, _)| *low))
    };
    let whole: Option<String> = text.chars().map(own).collect();
    whole.unwrap_or_else(|| if text.chars().count() == 1 { format!("{mark}{text}") } else { format!("{mark}({text})") })
}

/// The same with the marks again, as it is copied.
fn without_small(text: &str) -> String {
    let mut all = String::new();
    for one in text.chars() {
        let figure = |figures: [char; 10]| figures.iter().position(|figure| *figure == one);
        if let Some((_, letter)) = LOW.iter().find(|(low, _)| *low == one) {
            all.extend(['_', *letter]);
        } else if let Some(at) = figure(LOW_FIGURES) {
            all += &format!("_{at}");
        } else if let Some(at) = figure(HIGH_FIGURES) {
            all += &format!("^{at}");
        } else {
            all.push(one);
        }
    }
    all
}

fn read_math(math: &str, spans: &mut Vec<Span>) {
    // This letter reaches back over the space before it.
    if math.starts_with('f') && spans.last().is_some_and(|last| last.text.ends_with(' ')) {
        push(spans, "\u{200a}\u{200a}", Look::Plain, Level::Line);
    }
    let mut level = Level::Line;
    let mut is_grouped = false;
    for c in math.chars() {
        match c {
            '^' | '_' if level == Level::Line => {
                level = if c == '^' { Level::Raised } else { Level::Lowered };
                continue;
            }
            '{' if level != Level::Line && !is_grouped => {
                is_grouped = true;
                continue;
            }
            '}' if is_grouped => {
                (level, is_grouped) = (Level::Line, false);
                continue;
            }
            _ => {}
        }
        if let Some((_, letter)) = LOW.iter().find(|(low, _)| *low == c).filter(|_| level == Level::Line) {
            push(spans, letter.encode_utf8(&mut [0; 4]), Look::Letter, Level::Lowered);
            continue;
        }
        let is_letter = c.is_ascii_alphabetic() || ('α'..='ω').contains(&c);
        // A formula stays on one line.
        let c = if c == ' ' { '\u{a0}' } else { c };
        push(spans, c.encode_utf8(&mut [0; 4]), if is_letter { Look::Letter } else { Look::Sign }, level);
        if !is_grouped {
            level = Level::Line;
        }
    }
}

fn push(spans: &mut Vec<Span>, text: &str, look: Look, level: Level) {
    match spans.last_mut() {
        _ if text.is_empty() => {}
        Some(last) if last.look == look && last.level == level => last.text.push_str(text),
        _ => spans.push(Span { text: text.into(), look, level, to: None }),
    }
}

/// A stretch of the shown text as it is copied: with the marks that raise and
/// lower, since the letters alone would say something else.
fn copied(spans: &[Span], range: Range<usize>) -> String {
    let mut parts: Vec<(Level, String)> = Vec::new();
    let mut start = 0;
    for span in spans {
        let end = start + span.text.len();
        let (from, to) = (range.start.max(start), range.end.min(end));
        if from < to {
            let taken = &span.text[from - start..to - start];
            match parts.last_mut() {
                Some((level, part)) if *level == span.level => part.push_str(taken),
                _ => parts.push((span.level, taken.into())),
            }
        }
        start = end;
    }
    let mut text = String::new();
    for (level, part) in parts {
        let is_one = part.chars().count() == 1;
        text += match level {
            Level::Line => "",
            Level::Raised => "^",
            Level::Lowered => "_",
        };
        text += &match level {
            Level::Line => part,
            _ if is_one => without_small(&part),
            _ => format!("{{{}}}", without_small(&part)),
        };
    }
    text.replace('\u{a0}', " ").replace('\u{200a}', "")
}

/// All of these as they are copied.
pub fn copied_spans(spans: &[Span]) -> String {
    copied(spans, 0..spans.iter().map(|span| span.text.len()).sum())
}

/// Text shaped for one theme and size.
struct Shaped {
    spans: Vec<Span>,
    text: String,
    attrs: AttrsList,
    raised: Vec<Raised>,
}

/// What is raised or lowered. The line keeps the room for it, and it is painted
/// there by itself, since Floem's text knows of no baseline but the line's.
struct Raised {
    start: usize,
    /// How far down, from the baseline of the line to its own.
    down: f64,
    layout: TextLayout,
}

fn shape(spans: Vec<Span>, size: f32, line: f32, color: Color) -> Shaped {
    thread_local!(static FAMILIES: [Vec<floem::text::FamilyOwned>; 3] =
        [theme::SANS, theme::MATH, theme::MONO].map(theme::families));
    FAMILIES.with(|[sans, math, mono]| {
        let plain = Attrs::new().family(sans).font_size(size).color(color).line_height(LineHeightValue::Pt(line));
        let mut attrs = AttrsList::new(plain.clone());
        let mut text = String::new();
        let mut raised = Vec::new();
        for span in &spans {
            let start = text.len();
            text.push_str(&span.text);
            let math_size = size * 1.13;
            let look = match span.look {
                Look::Plain => plain.clone(),
                Look::Strong => plain.clone().weight(FontWeight::SEMI_BOLD),
                Look::Slanted => plain.clone().font_style(FontStyle::Italic),
                Look::Heavy => plain.clone().family(math).font_size(math_size).weight(FontWeight::BOLD),
                Look::Letter => plain.clone().family(math).font_size(math_size).font_style(FontStyle::Italic),
                Look::Sign => plain.clone().family(math).font_size(math_size),
                Look::Code(ink) => plain.clone().family(mono).color(ink.color()),
                Look::Link => plain.clone().color(theme::accent_text()),
            };
            if span.level == Level::Line {
                if span.look != Look::Plain {
                    attrs.add_span(start..text.len(), look);
                }
                continue;
            }
            let look = look.font_size(math_size * 0.71);
            attrs.add_span(start..text.len(), look.clone().color(Color::TRANSPARENT));
            raised.push(Raised {
                start,
                down: f64::from(math_size) * if span.level == Level::Raised { -0.39 } else { 0.2 },
                layout: TextLayout::new_with_text(&span.text, AttrsList::new(look), None),
            });
        }
        Shaped { spans, text, attrs, raised }
    })
}

/// A text with the marks of `read`.
pub fn prose(marked: impl Into<String>, size: impl Fn() -> f32 + 'static, color: fn() -> Color) -> Prose {
    let marked = marked.into();
    live_prose(move || marked.clone(), size, color)
}

/// One that changes.
pub fn live_prose(
    marked: impl Fn() -> String + 'static,
    size: impl Fn() -> f32 + 'static,
    color: fn() -> Color,
) -> Prose {
    let shaped = move || {
        let size = size();
        shape(read(&marked()), size, (size * 20.0 / 14.5).round(), color())
    };
    let wrap = TextOverflow::Wrap { overflow_wrap: OverflowWrap::Anywhere, word_break: WordBreak::Normal };
    Prose::new(shaped, wrap)
}

/// Text that was read already.
pub fn spans(spans: Vec<Span>, size: impl Fn() -> f32 + 'static, color: fn() -> Color) -> Prose {
    let shaped = move || {
        let size = size();
        shape(spans.clone(), size, (size * 20.0 / 14.5).round(), color())
    };
    let wrap = TextOverflow::Wrap { overflow_wrap: OverflowWrap::Anywhere, word_break: WordBreak::Normal };
    Prose::new(shaped, wrap)
}

/// A line of a formula, which is not broken.
pub fn formula(spans: Vec<Span>, size: impl Fn() -> f32 + 'static, color: fn() -> Color) -> Prose {
    let shaped = move || {
        let size = size();
        shape(spans.clone(), size, (size * 1.5).round(), color())
    };
    Prose::new(shaped, TextOverflow::NoWrap(NoWrapOverflow::Clip))
}

/// Code, of which every line is as long as it is.
pub fn code(spans: Vec<Span>, size: impl Fn() -> f32 + 'static) -> Prose {
    let shaped = move || {
        let size = size();
        shape(spans.clone(), size, (size * 1.57).round(), theme::text())
    };
    Prose::new(shaped, TextOverflow::NoWrap(NoWrapOverflow::Clip))
}

/// See the module. It has no padding of its own.
pub struct Prose {
    id: ViewId,
    shaped: Shaped,
    layout: Rc<RefCell<TextLayoutState>>,
    selection: Option<TextSelection>,
    /// Where the pointer went down, while it is.
    anchor: Option<(Point, Cursor)>,
    on_page: Option<OnPage>,
}

impl Prose {
    fn new(shaped: impl Fn() -> Shaped + 'static, overflow: TextOverflow) -> Self {
        let id = ViewId::new();
        let shaped = UpdaterEffect::new(shaped, move |shaped| id.update_state(shaped));
        let layout = Rc::new(RefCell::new(TextLayoutState::new(Some(id))));
        layout.borrow_mut().set_text_overflow(overflow);
        let node = id.taffy_node();
        let measured = LayoutNodeCx::Custom {
            measure: TextLayoutState::create_taffy_layout_fn(layout.clone()),
            finalize: Some(TextLayoutState::create_finalize_fn(layout.clone())),
            baseline: None,
        };
        let _ = id.taffy().borrow_mut().set_node_context(node, Some(measured));
        let mut prose = Self { id, shaped, layout, selection: None, anchor: None, on_page: None };
        prose.set();
        prose.style(|s| s.min_width(0.0).max_width_full().cursor(CursorStyle::Text))
    }

    fn set(&mut self) {
        self.layout.borrow_mut().set_text(&self.shaped.text, self.shaped.attrs.clone(), None);
        self.selection = None;
        self.anchor = None;
        let _ = self.id.taffy().borrow_mut().mark_dirty(self.id.taffy_node());
        let _ = self.id.mark_view_layout_dirty();
        self.id.request_layout();
        self.id.request_paint();
    }

    /// Have somebody follow the pages that are named in it.
    pub fn on_page(mut self, follow: Option<OnPage>) -> Self {
        self.on_page = follow;
        self
    }

    /// The page that is named at a place.
    fn page_at(&self, point: Point) -> Option<Rc<PageLink>> {
        let at = self.with_layout(|layout| {
            let size = layout.size();
            let is_in = point.x <= size.width && point.y <= size.height;
            is_in.then(|| layout.hit_test(point).map(|at| at.index())).flatten()
        });
        let (at, mut start) = (at.flatten()?, 0);
        self.shaped.spans.iter().find_map(|span| {
            let from = start;
            start += span.text.len();
            (from..start).contains(&at).then(|| span.to.clone()).flatten()
        })
    }

    fn with_layout<T>(&self, with: impl FnOnce(&TextLayout) -> T) -> Option<T> {
        self.layout.borrow().get_effective_text_layout().map(with)
    }

    fn select_to(&mut self, point: Point) {
        let Some((_, anchor)) = self.anchor else { return };
        let selection = self.with_layout(|layout| layout.hit_test(point).map(|focus| layout.selection(anchor, focus)));
        self.selection = selection.flatten().filter(|selection| !selection.is_collapsed());
        self.id.request_paint();
    }

    fn take_key(&mut self, key: &KeyboardEvent) -> bool {
        let Key::Character(letter) = &key.key else { return false };
        if key.modifiers != Modifiers::CONTROL {
            return false;
        }
        match letter.to_lowercase().as_str() {
            "a" => {
                let length = self.shaped.text.len();
                self.selection = self.with_layout(|layout| layout.selection_from_byte_range(0, length));
                self.id.request_paint();
            }
            "c" => {
                let Some(selection) = &self.selection else { return false };
                if let Some(range) = self.with_layout(|layout| layout.selection_text_range(selection)) {
                    let _ = Clipboard::set_contents(copied(&self.shaped.spans, range));
                }
            }
            _ => return false,
        }
        true
    }
}

impl View for Prose {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        format!("Prose: {:?}", self.shaped.text).into()
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        node.set_value(copied(&self.shaped.spans, 0..self.shaped.text.len()));
    }

    fn update(&mut self, _: &mut UpdateCx, state: Box<dyn std::any::Any>) {
        if let Ok(shaped) = state.downcast::<Shaped>() {
            self.shaped = *shaped;
            self.set();
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        match &cx.event {
            Event::Pointer(PointerEvent::Down(e)) if e.button == Some(PointerButton::Primary) => {
                let point = e.state.logical_point();
                self.anchor = self.with_layout(|layout| layout.hit_test(point)).flatten().map(|at| (point, at));
                self.selection = None;
                if let Some(pointer) = e.pointer.pointer_id {
                    cx.request_pointer_capture(pointer);
                }
                self.id.request_paint();
            }
            Event::Pointer(PointerEvent::Move(e)) => {
                let point = e.current.logical_point();
                if self.anchor.is_some_and(|(from, _)| self.selection.is_some() || from.distance(point) > 2.0) {
                    self.select_to(point);
                    // The keyboard copies what is selected here.
                    self.id.request_focus();
                }
            }
            Event::Pointer(PointerEvent::Up(e)) => {
                let is_press = self.anchor.take().is_some() && self.selection.is_none();
                let page = is_press.then(|| self.page_at(e.state.logical_point())).flatten();
                if let (Some(page), Some(follow)) = (page, self.on_page.clone()) {
                    follow(&page);
                    return EventPropagation::Stop;
                }
            }
            Event::PointerCapture(_) => self.anchor = None,
            Event::Focus(floem::event::FocusEvent::Lost) => {
                self.selection = None;
                self.id.request_paint();
            }
            Event::Key(e) if cx.phase == Phase::Target && e.event.state == KeyState::Down => {
                let key = e.event.clone();
                if self.take_key(&key) {
                    return EventPropagation::Stop;
                }
            }
            _ => {}
        }
        EventPropagation::Continue
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let state = self.layout.borrow();
        if let Some(selection) = &self.selection {
            state.selection_rects_for_selection(selection, Point::ZERO, |rect| {
                cx.fill(&rect.to_rounded_rect(1.0), theme::selection(), 0.0);
            });
        }
        let Some(layout) = state.get_effective_text_layout() else { return };
        layout.draw(cx, Point::ZERO);
        for raised in &self.shaped.raised {
            let at = layout.cursor_point(raised.start, Affinity::Downstream);
            let own = raised.layout.visual_line_metrics(0).map_or(0.0, |line| f64::from(line.baseline));
            raised.layout.draw(cx, Point::new(at.x, at.y + raised.down - own));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(marked: &str) -> Vec<(String, Look, Level)> {
        read(marked).into_iter().map(|span| (span.text.replace('\u{a0}', " "), span.look, span.level)).collect()
    }

    #[test]
    fn mathematics_is_told_from_text() {
        assert_eq!(
            told("take $ω^n = 1$, **zero**"),
            [
                ("take ".to_owned(), Look::Plain, Level::Line),
                ("ω".to_owned(), Look::Letter, Level::Line),
                ("n".to_owned(), Look::Letter, Level::Raised),
                (" = 1".to_owned(), Look::Sign, Level::Line),
                (", ".to_owned(), Look::Plain, Level::Line),
                ("zero".to_owned(), Look::Strong, Level::Line),
            ]
        );
        assert_eq!(told("$x_{12}y$")[1], ("12".to_owned(), Look::Sign, Level::Lowered));
    }

    #[test]
    fn a_lone_mark_is_only_a_sign() {
        assert_eq!(told("it costs $5"), [("it costs $5".to_owned(), Look::Plain, Level::Line)]);
        assert_eq!(told("2**3"), [("2**3".to_owned(), Look::Plain, Level::Line)]);
    }

    #[test]
    fn a_copy_says_what_was_raised() {
        assert_eq!(copied_spans(&read("take $ω = e^{2πi/n}$ with $n ≥ 2$")), "take ω = e^{2πi/n} with n ≥ 2");
        assert_eq!(copied_spans(&read("so $f(xₙ) → 1$")), "so f(x_n) → 1");
        let spans = read("$ω^n = 1$");
        assert_eq!(copied(&spans, 0..2), "ω");
        assert_eq!(copied(&spans, 2..3), "^n");
    }
}
