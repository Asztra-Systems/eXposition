//! The seventh roots of unity as arrows, and their sum: one at a time from the
//! origin on the left, head to tail on the right.
//!
//! Both drawings, the slider and the numbers read one state, which outlives the
//! views. The enlarged figure is a second view of it.

use std::cell::Cell;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

use floem::event::EventPropagation;
use floem::kurbo::{BezPath, Circle, Line, Point, Size, Stroke, Vec2};
use floem::paint::PaintCx;
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::views::slider::Slider;
use floem::{Instant, ViewId};
use floem_renderer::Renderer;

use crate::conversation::Enlarged;
use crate::mascot::is_in_view;
use crate::motion;
use crate::prose::live_prose;
use crate::reply::{Room, band, tool};
use crate::theme::{self, StyleExt};
use crate::widgets::{has_caret, icon, icon_of, press_button, quiet_scroll, spacer, text, with_live_tip};

const COUNT: usize = 7;
/// One arrow takes this long, and is drawn in the first part of it.
const STEP: f64 = 590.0;
const DRAWN: f64 = 0.68;
const CAPTION: f64 = 15.0;
/// A figure that was not painted for so long was out of sight.
const UNSEEN: f64 = 400.0;

/// The arrow to root `index`. Down is positive.
fn root(index: usize) -> Vec2 {
    let angle = TAU * index as f64 / COUNT as f64;
    Vec2::new(angle.cos(), -angle.sin())
}

/// The sum of the first `count` roots, which is zero again at the end.
fn sum(count: usize) -> Vec2 {
    if count == COUNT { Vec2::ZERO } else { (0..count).map(root).fold(Vec2::ZERO, |sum, root| sum + root) }
}

struct Playing {
    from: usize,
    start: Instant,
    last: Cell<Instant>,
}

pub struct Roots {
    /// How many are added, for the numbers and the slider.
    terms: RwSignal<usize>,
    /// The same with the part of the arrow being drawn, for the drawings.
    shown: RwSignal<f64>,
    is_playing: RwSignal<bool>,
    playing: Cell<Option<Rc<Playing>>>,
    /// Whether a drawing was seen since the last frame.
    is_seen: Cell<bool>,
    /// The button that enlarges the figure.
    enlarger: Cell<Option<ViewId>>,
}

impl Roots {
    pub fn new(scope: Scope) -> Rc<Self> {
        Rc::new(Self {
            terms: scope.create_rw_signal(COUNT),
            shown: scope.create_rw_signal(COUNT as f64),
            is_playing: scope.create_rw_signal(false),
            playing: Cell::new(None),
            is_seen: Cell::new(false),
            enlarger: Cell::new(None),
        })
    }

    fn stop(&self) {
        self.playing.set(None);
        if self.is_playing.get_untracked() {
            self.is_playing.set(false);
        }
    }

    fn set(&self, terms: usize) {
        self.shown.set(terms as f64);
        if self.terms.get_untracked() != terms {
            self.terms.set(terms);
        }
    }

    /// Show so many, now.
    fn choose(&self, terms: usize) {
        self.stop();
        self.set(terms.min(COUNT));
    }

    /// Play from here, or from the start if all are added; or pause at the
    /// nearest term. Where things keep still, go on by one.
    fn press(self: &Rc<Self>, clock: ViewId) {
        let terms = self.terms.get_untracked();
        if self.is_playing.get_untracked() {
            return self.choose(self.shown.get_untracked().round() as usize);
        }
        if motion::is_calm() {
            return self.choose((terms + 1) % (COUNT + 1));
        }
        let from = if terms == COUNT { 0 } else { terms };
        self.set(from);
        let now = clock.now();
        let playing = Rc::new(Playing { from, start: now, last: Cell::new(now) });
        self.playing.set(Some(playing.clone()));
        self.is_playing.set(true);
        self.is_seen.set(true);
        self.clone().next(clock, playing);
    }

    fn next(self: Rc<Self>, clock: ViewId, playing: Rc<Playing>) {
        Timer::next_frame(move || {
            let current = self.playing.take();
            let is_current = current.as_ref().is_some_and(|current| Rc::ptr_eq(current, &playing));
            self.playing.set(current);
            if !is_current {
                return;
            }
            let now = clock.now();
            let since = |start: Instant| now.saturating_duration_since(start).as_secs_f64() * 1000.0;
            if since(playing.last.replace(now)) > UNSEEN || !self.is_seen.replace(false) || motion::is_calm() {
                return self.choose(self.shown.get_untracked().round() as usize);
            }
            match progress(playing.from, since(playing.start)) {
                None => self.choose(COUNT),
                Some(shown) => {
                    self.shown.set(shown);
                    let terms = shown.floor() as usize;
                    if self.terms.get_untracked() != terms {
                        self.terms.set(terms);
                    }
                    self.next(clock, playing);
                }
            }
        });
    }
}

/// How many are added after some milliseconds of playing, and `None` at the end.
fn progress(from: usize, time: f64) -> Option<f64> {
    let steps = (time / STEP).floor();
    let part = ((time / STEP - steps) / DRAWN).min(1.0);
    let whole = from as f64 + steps;
    (whole < COUNT as f64).then_some(whole + part * part * (3.0 - 2.0 * part))
}

/// The figure as a part of the answer.
pub fn figure(roots: Rc<Roots>, enlarged: RwSignal<Option<Enlarged>>, room: Room) -> impl IntoView {
    Stack::vertical()
        .children(parts(roots, enlarged, None))
        .style(move |s| band(s).padding_horiz(room.inset()).padding_top(7.0).padding_bottom(10.0))
}

/// `pane` is the size of the pane that the enlarged figure has to itself.
fn parts(roots: Rc<Roots>, enlarged: RwSignal<Option<Enlarged>>, pane: Option<RwSignal<Size>>) -> impl IntoView {
    let is_large = pane.is_some();
    let (terms, is_playing) = (roots.terms, roots.is_playing);
    let is_calm = Memo::new(|_| motion::is_calm());
    let play = {
        let roots = roots.clone();
        let label = move || match (is_playing.get(), is_calm.get()) {
            (true, _) => "Pause",
            (false, true) => "Step",
            (false, false) => "Replay",
        };
        let button = press_button();
        let clock = button.id();
        button
            .children((
                icon_of(move || if is_playing.get() { icon::PAUSE } else { icon::PLAY }, 14.0, theme::reply_faint),
                text(move || label().into()),
            ))
            .on_click(move |_| roots.press(clock))
            .semantics(move |node| {
                node.set_label(match label() {
                    "Pause" => "Pause vector addition",
                    "Step" => "Show next term",
                    _ => "Replay vector addition",
                });
            })
            .style(tool)
    };
    let resize = if is_large {
        let back = press_button();
        let id = back.id();
        // The keyboard comes along, unless it is in a text.
        if !has_caret() {
            Timer::after(std::time::Duration::ZERO, move || id.request_focus());
        }
        let enlarger = roots.enlarger.get();
        back.children(Label::new("Back to reply"))
            .on_click(move |_| enlarged.set(None))
            .on_cleanup(move || {
                if let Some(enlarger) = enlarger.filter(|_| !has_caret()) {
                    Timer::after(std::time::Duration::ZERO, move || enlarger.request_focus());
                }
            })
            .style(tool)
            .into_any()
    } else {
        let shown = roots.clone();
        let button = press_button();
        roots.enlarger.set(Some(button.id()));
        let button = button
            .children(icon(icon::EXPAND, 14.0, theme::reply_faint))
            .on_click(move |_| {
                let shown = shown.clone();
                enlarged.set(Some(Enlarged(Rc::new(move || large(shown.clone(), enlarged).into_any()))));
            })
            .accessible_label("Expand figure within Lemma")
            .style(tool);
        with_live_tip(button, || "Expand figure".into()).into_any()
    };
    let head = Stack::horizontal()
        .children((
            Label::new("Adding the roots")
                .style(|s| s.semibold().font_size(13.0).color(theme::text()).min_width(0.0).text_ellipsis()),
            spacer(),
            play,
            resize,
        ))
        .style(|s| s.width_full().gap(2.0).items_center().margin_bottom(4.0));

    let width = RwSignal::new(600.0_f64);
    // Enlarged, the drawings are as large as they can be with the controls in
    // sight: one above the other in a tall pane, or side by side.
    let layout = Memo::new(move |_| {
        let width = width.get();
        match pane {
            None => (false, (0.34 * width + 11.0).clamp(112.0, 184.0)),
            Some(pane) => fit(width, pane.get().height - 134.0),
        }
    });
    let drawing = |is_chain: bool, title: &'static str| {
        let (own, told) = (roots.clone(), terms);
        let canvas = Canvas::new(move |cx, size| {
            if is_in_view(cx) {
                own.is_seen.set(true);
            }
            draw(cx, size, own.shown.get(), is_chain);
        })
        .semantics(move |node| {
            let terms = told.get();
            node.set_role(floem::accesskit::Role::Image);
            node.set_label(if is_chain {
                format!("{terms} of seven vectors added. Distance from the origin {:.3}.", sum(terms).hypot())
            } else {
                format!("{terms} of seven roots selected on the unit circle.")
            });
        })
        .style(move |s| {
            s.width_full()
                .height(layout.get().1)
                .overflow_x(floem::taffy::Overflow::Hidden)
                .overflow_y(floem::taffy::Overflow::Hidden)
        });
        Stack::vertical()
            .children((canvas, Label::new(title).style(|s| s.font_size(12.0).color(theme::reply_faint()))))
            .style(move |s| {
                let s = s.items_center().min_width(0.0);
                if layout.get().0 { s.width_full() } else { s.flex_grow(1.0).flex_basis(0.0) }
            })
    };
    let drawings = Stack::new()
        .children((drawing(false, "Unit vectors"), drawing(true, "Head to tail")))
        .on_event_cont(listener::LayoutChanged, move |_, e| width.set(e.new_box.width()))
        .style(move |s| {
            let s = s.width_full().min_width(0.0);
            if layout.get().0 { s.flex_col().gap(18.0) } else { s.flex_row().gap(8.0) }
        });

    let range = {
        // A slider that was let go between two terms goes to the one it means.
        let settled = Trigger::new();
        let (chosen, keyed) = (roots.clone(), roots.clone());
        let slider = Slider::new_ranged(
            move || {
                settled.track();
                terms.get() as f64
            },
            0.0..=COUNT as f64,
        )
        .step(1.0)
        .on_change(move |state| {
            chosen.choose(state.value.round() as usize);
            settled.notify();
        })
        .slider_style(|s| {
            s.handle_radius(7.5)
                .handle_color(theme::code_name())
                .bar_height(5.0)
                .bar_radius(2.5)
                .bar_color(theme::reply_line())
                .accent_bar_height(5.0)
                .accent_bar_radius(2.5)
                .accent_bar_color(theme::code_name())
                .edge_align(true)
        })
        .on_event(listener::KeyDown, move |_, e| {
            let now = keyed.terms.get_untracked();
            let terms = match e.event.key {
                Key::Named(NamedKey::Home) => 0,
                Key::Named(NamedKey::End) => COUNT,
                Key::Named(NamedKey::ArrowUp) => now + 1,
                Key::Named(NamedKey::ArrowDown) => now.saturating_sub(1),
                _ => return EventPropagation::Continue,
            };
            keyed.choose(terms);
            EventPropagation::Stop
        })
        .accessible_label("Number of roots to add")
        .style(|s| {
            s.flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .height(20.0)
                .keyboard_navigable()
                .border_radius(8.0)
                .cursor(floem::style::CursorStyle::Pointer)
                .focus_ring()
        });
        Stack::horizontal()
            .children((
                Label::new("Terms"),
                slider,
                text(move || format!("{} / {COUNT}", terms.get())).style(|s| s.min_width(28.0).justify_end()),
            ))
            .style(|s| {
                s.width_full()
                    .height(28.0)
                    .margin_top(5.0)
                    .gap(10.0)
                    .items_center()
                    .font_size(12.0)
                    .color(theme::reply_faint())
            })
    };
    let outcome = Stack::horizontal()
        .children((
            live_prose(move || result(terms.get()), || 15.0, theme::text),
            text(move || caption(terms.get()).into()).style(|s| s.font_size(12.0).color(theme::reply_faint())),
        ))
        .style(|s| s.width_full().min_height(23.0).items_center().justify_between());
    Stack::vertical().children((head, drawings, range, outcome)).style(|s| s.width_full().min_width(0.0))
}

/// The figure in place of the conversation.
fn large(roots: Rc<Roots>, enlarged: RwSignal<Option<Enlarged>>) -> impl IntoView {
    let pane = RwSignal::new(Size::new(600.0, 600.0));
    let content = Stack::vertical()
        .children(parts(roots, enlarged, Some(pane)))
        .style(|s| s.width_full().max_width(705.0).padding_horiz(19.0).padding_vert(14.0));
    quiet_scroll(Scroll::new(Stack::vertical().children(content).style(|s| s.width_full().items_center())))
        .on_event_cont(listener::LayoutChanged, move |_, e| pane.set(e.new_box.size()))
        .style(|s| s.size_full())
}

/// Whether two drawings go one above the other in this room, and their height.
fn fit(width: f64, height: f64) -> (bool, f64) {
    let stacked = width.min((height - 18.0 - 2.0 * CAPTION) / 2.0);
    let beside = ((width - 8.0) / 2.0).min(height - CAPTION);
    (stacked > beside, stacked.max(beside).clamp(120.0, 390.0))
}

fn result(terms: usize) -> String {
    let distance = sum(terms).hypot();
    match terms {
        0 | 1 | 6 | 7 => format!("$|S_{terms}| = {distance:.0}$"),
        _ => format!("$|S_{terms}| ≈ {distance:.3}$"),
    }
}

fn caption(terms: usize) -> &'static str {
    match terms {
        0 => "Start point",
        1 => "One vector",
        COUNT => "Closed polygon",
        _ => "Open chain",
    }
}

fn draw(cx: &mut PaintCx, size: Size, shown: f64, is_chain: bool) {
    let ink = theme::pick(theme::hex(0x98b9ee), theme::hex(0x3f649e));
    let last = theme::pick(theme::hex(0xcbb0fd), theme::hex(0x7951bb));
    let result = theme::pick(theme::hex(0xffbd7b), theme::hex(0xad541c));
    let trace = theme::pick(theme::hex(0x646b7a), theme::hex(0xa9b3c7));
    let half = PI / COUNT as f64;
    let scale = ((size.width.min(size.height) - 19.0) * half.sin()).max(1.0);
    // The middle of the polygon is the middle of the drawing.
    let middle = if is_chain { Vec2::new(0.5, -0.5 / half.tan()) } else { Vec2::ZERO };
    let place = |at: Vec2| (size.to_vec2() / 2.0 + (at - middle) * scale).to_point();
    let ends = |index: usize| {
        if is_chain { (place(sum(index)), place(sum(index + 1))) } else { (place(Vec2::ZERO), place(root(index))) }
    };
    let origin = place(Vec2::ZERO);
    let thick = (scale * 0.032).clamp(1.55, 2.9);
    if !is_chain {
        cx.stroke(&Circle::new(origin, scale), trace, &Stroke::new(1.2));
    }
    for index in (0..COUNT).filter(|index| shown < (index + 1) as f64) {
        let (from, to) = ends(index);
        dashes(cx, from, to, 1.1, trace);
    }
    let mut tip = origin;
    let latest = shown.ceil() as usize;
    for index in 0..latest {
        let (from, to) = ends(index);
        tip = from.lerp(to, (shown - index as f64).clamp(0.0, 1.0));
        arrow(cx, from, tip, thick, if index + 1 == latest { last } else { ink });
    }
    let is_closed = shown == COUNT as f64;
    if !is_chain {
        return cx.fill(&Circle::new(origin, thick + 1.1), ink, 0.0);
    }
    if shown > 1.0 && shown < 6.0 {
        dashes(cx, origin, tip, 1.55, result);
    }
    cx.fill(&Circle::new(origin, thick + 2.3), ink, 0.0);
    cx.fill(&Circle::new(origin, thick + 1.1), theme::code_plane(), 0.0);
    cx.fill(&Circle::new(tip, thick + 1.3), if is_closed { last } else { result }, 0.0);
    if is_closed {
        cx.stroke(&Circle::new(origin, thick + 4.5), last, &Stroke::new(1.2));
    }
}

/// A straight stroke with round ends. The renderer's own has a width of whole
/// pixels only.
fn stroke(cx: &mut PaintCx, from: Point, to: Point, width: f64, color: Color) {
    let along = to - from;
    if along.hypot() < 0.01 {
        return;
    }
    let side = along.normalize().turn_90() * (width / 2.0);
    polygon(cx, &[from + side, to + side, to - side, from - side], color);
    for end in [from, to] {
        cx.fill(&Circle::new(end, width / 2.0), color, 0.0);
    }
}

fn polygon(cx: &mut PaintCx, corners: &[Point], color: Color) {
    let mut path = BezPath::new();
    path.move_to(corners[0]);
    corners[1..].iter().for_each(|corner| path.line_to(*corner));
    path.line_to(corners[0]);
    cx.fill(&path, color, 0.0);
}

fn dashes(cx: &mut PaintCx, from: Point, to: Point, width: f64, color: Color) {
    let length = (to - from).hypot();
    let mut at = 0.0;
    while at < length {
        let end = (at + 3.0_f64).min(length);
        let dash = Line::new(from.lerp(to, at / length), from.lerp(to, end / length));
        stroke(cx, dash.p0, dash.p1, width, color);
        at += 7.0;
    }
}

fn arrow(cx: &mut PaintCx, from: Point, tip: Point, width: f64, color: Color) {
    let along = tip - from;
    let length = along.hypot();
    if length < 0.4 {
        return;
    }
    let (ahead, head) = (along / length, (length * 0.48).min(width * 3.9));
    stroke(cx, from, tip - ahead * (0.8 * head), width, color);
    let (base, side) = (tip - ahead * head, ahead.turn_90() * (0.47 * head));
    polygon(cx, &[tip, base + side, base - side], color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sums_are_those_of_the_reference() {
        let told: Vec<_> = (0..=COUNT).map(|terms| format!("{:.3}", sum(terms).hypot())).collect();
        assert_eq!(told, ["0.000", "1.000", "1.802", "2.247", "2.247", "1.802", "1.000", "0.000"]);
        assert_eq!(sum(COUNT), Vec2::ZERO);
        assert_eq!(result(4), "$|S_4| ≈ 2.247$");
        assert_eq!(result(6), "$|S_6| = 1$");
    }

    #[test]
    fn an_enlarged_figure_uses_the_longer_side() {
        assert_eq!(fit(360.0, 700.0), (true, 326.0));
        assert_eq!(fit(560.0, 500.0), (false, 276.0));
        assert_eq!(fit(560.0, 200.0), (false, 185.0));
    }

    #[test]
    fn a_replay_draws_an_arrow_and_holds_it() {
        assert_eq!(progress(0, 0.0), Some(0.0));
        assert_eq!(progress(0, STEP * DRAWN / 2.0), Some(0.5));
        assert_eq!(progress(0, STEP * 0.8), Some(1.0));
        assert_eq!(progress(4, STEP * 2.8), Some(7.0));
        assert_eq!(progress(0, 7.0 * STEP - 1.0), Some(7.0));
        assert_eq!(progress(0, 7.0 * STEP), None);
    }
}
