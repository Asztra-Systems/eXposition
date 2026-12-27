//! Lemma's mark, a capital Xi with a face, beside each of its answers, and the
//! dots that wait with it.
//!
//! Floem's renderer has neither gradients of several stops nor turned shapes
//! with round corners, so the poses are drawn here once for each theme and
//! scale, and kept in sheets the size of a page tile (see `tiles.rs`). Showing
//! one is then a single image.
//!
//! What moves asks for its next frame while it is painted. A mark that rests,
//! is hidden or was scrolled out of view is not asked about and costs nothing.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use floem::kurbo::{Circle, Rect, Size};
use floem::paint::PaintCx;
use floem::peniko::{Blob, ImageAlphaType, ImageBrush, ImageData, ImageFormat};
use floem::prelude::*;
use floem::taffy::Overflow;
use floem::{Instant, ViewId};
use floem_renderer::tiny_skia::{
    FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, PathBuilder, Pixmap, Point, RadialGradient,
    Shader, SpreadMode, Stroke, Transform,
};
use floem_renderer::{Img, Renderer};

use crate::motion::{self, Hop, Pose};
use crate::theme::{self, Appearance, StyleExt};
use crate::tiles::TILE;
use crate::widgets::press_button;

/// The mark is drawn in a space of 100 by 70 and shown at this scale.
const SCALE: f64 = 0.33;
/// The box of one pose in logical pixels, and where the mark rests in it.
const CELL: (f64, f64) = (41.0, 44.0);
const REST: (f64, f64) = (4.0, 16.0);
/// The square that takes clicks.
pub const HIT: f64 = 38.0;
/// Poses are this far apart, in milliseconds.
const STEP: f64 = 1000.0 / 120.0;

/// Milliseconds from one moment to another.
fn since(start: Instant, now: Instant) -> f64 {
    now.saturating_duration_since(start).as_secs_f64() * 1000.0
}

/// What a view that moves has asked for: nothing, its next frame, or to be
/// painted later. Each such wait has a number, so that one given up is known.
#[derive(Clone, Copy, Default, PartialEq)]
enum Asked {
    #[default]
    Nothing,
    Frame,
    Later(u32),
}

/// Paint a view again: in the next frame, or after some milliseconds. The next
/// frame takes the place of a wait that is under way.
fn paint_again(view: ViewId, asked: &Rc<Cell<Asked>>, wait: f64) {
    let ask = match asked.get() {
        Asked::Frame => return,
        Asked::Later(_) if wait > 0.0 => return,
        Asked::Later(_) | Asked::Nothing if wait == 0.0 => Asked::Frame,
        _ => {
            thread_local!(static WAITS: Cell<u32> = const { Cell::new(0) });
            WAITS.set(WAITS.get().wrapping_add(1));
            Asked::Later(WAITS.get())
        }
    };
    asked.set(ask);
    let asked = asked.clone();
    let again = move || {
        if asked.get() == ask {
            asked.set(Asked::Nothing);
            view.request_paint();
        }
    };
    if wait > 0.0 {
        Timer::after(Duration::from_secs_f64(wait / 1000.0), again);
    } else {
        Timer::next_frame(again);
    }
}

/// Whether any of the view being painted can be seen. A conversation behind an
/// enlarged figure is disabled.
pub fn is_in_view(cx: &PaintCx) -> bool {
    !cx.target_id.owning_id().is_disabled() && cx.clip.is_none_or(|clip| clip.rect().area() > 0.0)
}

/// What the mark of one answer does.
#[derive(Clone, Copy)]
pub struct Mascot {
    waiting: RwSignal<bool>,
    hop: RwSignal<Option<Instant>>,
    /// Where it is shown, which has the time of its window.
    view: RwSignal<Option<ViewId>>,
}

impl Mascot {
    pub fn new() -> Self {
        Self { waiting: RwSignal::new(false), hop: RwSignal::new(None), view: RwSignal::new(None) }
    }

    /// Hop now and then until told otherwise.
    pub fn set_waiting(&self, waiting: bool) {
        self.waiting.set(waiting);
    }

    /// Hop once, from the start. One that is under way is given up for it.
    pub fn hop(&self) {
        self.hop.set(self.view.get_untracked().map(|view| view.now()));
    }

    /// What to show, and how long until there is something else to show.
    /// `waited` is when the waiting was first seen.
    fn frame(&self, now: Instant, waited: &Cell<Option<Instant>>) -> (Hop, f64, Option<f64>) {
        let (waiting, hop) = (self.waiting.get(), self.hop.get());
        waited.set(waiting.then(|| waited.get().unwrap_or(now)));
        if motion::is_calm() {
            return (Hop::Answer, 0.0, None);
        }
        if let Some(time) = hop.map(|start| since(start, now)).filter(|time| *time < Hop::Answer.length()) {
            return (Hop::Answer, time, Some(0.0));
        }
        let Some(start) = waited.get() else { return (Hop::Answer, 0.0, None) };
        let into = since(start, now) % motion::PERIOD;
        let rest = if into < Hop::Waiting.length() { 0.0 } else { motion::PERIOD - into };
        (Hop::Waiting, into, Some(rest))
    }
}

/// The mark. A click makes this one hop, and does nothing else.
pub fn view(mascot: Mascot) -> impl IntoView {
    press_button()
        .children(picture(mascot))
        .on_click(move |_| mascot.hop())
        .accessible_label("Make Lemma jump")
        .style(|s| s.size(HIT, HIT).flex_shrink(0.0).border_radius(9.0).focus_ring())
}

fn picture(mascot: Mascot) -> impl IntoView {
    let (asked, waited) = (Rc::default(), Cell::new(None));
    let canvas = Canvas::new(move |cx, _| {
        let view = cx.target_id.owning_id();
        let (hop, time, next) = mascot.frame(view.now(), &waited);
        paint_pose(cx, hop, time);
        if let Some(wait) = next.filter(|_| is_in_view(cx)) {
            paint_again(view, &asked, wait);
        }
    });
    mascot.view.set(Some(canvas.id()));
    canvas.style(|s| {
        s.absolute()
            .inset_left((HIT - 100.0 * SCALE) / 2.0 - REST.0)
            .inset_top((HIT - 70.0 * SCALE) / 2.0 - REST.1)
            .size(CELL.0, CELL.1)
            .overflow_x(Overflow::Hidden)
            .overflow_y(Overflow::Hidden)
            .pointer_events_none()
    })
}

/// Three dots that pulse one after the other, the size of the bubble they are in.
pub fn dots() -> impl IntoView {
    let start = Cell::new(None);
    let asked = Rc::default();
    Canvas::new(move |cx, _| {
        let view = cx.target_id.owning_id();
        let now = view.now();
        let start = start.get().unwrap_or_else(|| {
            start.set(Some(now));
            now
        });
        let (time, calm) = (since(start, now), motion::is_calm());
        for index in 0..3 {
            let wave = if calm { 0.0 } else { motion::dot(index, time) };
            let center = (23.0 + 12.0 * index as f64, 19.0 - 2.5 * wave);
            let opacity = 0.46 + 0.54 * wave;
            cx.fill(&Circle::new(center, 3.35 * (1.0 + 0.09 * wave)), theme::dots().with_alpha(opacity as f32), 0.0);
        }
        if !calm && is_in_view(cx) {
            // Each frame paints the whole window, and for dots this slow some 50 in
            // a second are enough. A hop beside them has all it can get.
            paint_again(view, &asked, motion::dots_rest(time).max(1000.0 / 50.0));
        }
    })
    .accessible_label("Lemma is thinking")
    .style(|s| s.size(70.0, 38.0).flex_shrink(0.0).overflow_x(Overflow::Hidden).overflow_y(Overflow::Hidden))
}

type Sheet = (ImageBrush, Vec<u8>);

/// The sheets drawn so far, for one scale of the screen.
#[derive(Default)]
struct Sheets {
    device: f64,
    drawn: Vec<((Appearance, usize), Rc<Sheet>)>,
}

/// How many poses each hop has. The first of each is the mark at rest.
const fn poses(hop: Hop) -> usize {
    (hop.length() / STEP) as usize + 1
}

fn pose_at(index: usize) -> Pose {
    match index.checked_sub(poses(Hop::Waiting)) {
        None => motion::pose(Hop::Waiting, index as f64 * STEP),
        Some(index) => motion::pose(Hop::Answer, index as f64 * STEP),
    }
}

fn paint_pose(cx: &mut PaintCx, hop: Hop, time: f64) {
    thread_local!(static SHEETS: RefCell<Sheets> = RefCell::default());
    let device = cx.window_state.effective_scale();
    let step = (time / STEP).round() as usize;
    let index = match (hop, step < poses(hop)) {
        (_, false) => 0,
        (Hop::Waiting, true) => step,
        (Hop::Answer, true) => poses(Hop::Waiting) + step,
    };
    let grid = Grid::new(device);
    let (page, column, row) = grid.place(index);
    let appearance = theme::appearance();
    let sheet = SHEETS.with_borrow_mut(|sheets| {
        if sheets.device != device {
            *sheets = Sheets { device, drawn: Vec::new() };
        }
        let key = (appearance, page);
        if let Some((_, sheet)) = sheets.drawn.iter().find(|(known, _)| *known == key) {
            return sheet.clone();
        }
        let sheet = Rc::new(grid.draw(appearance, page));
        sheets.drawn.push((key, sheet.clone()));
        sheet
    });
    let origin = (-f64::from(column * grid.cell.0) / device, -f64::from(row * grid.cell.1) / device);
    let side = f64::from(TILE) / device;
    cx.draw_img(Img { img: sheet.0.clone(), hash: &sheet.1 }, Rect::from_origin_size(origin, Size::new(side, side)));
}

/// How poses lie on a sheet.
struct Grid {
    device: f64,
    cell: (u32, u32),
    columns: u32,
    rows: u32,
}

impl Grid {
    fn new(device: f64) -> Self {
        // A sheet holds at least one pose, however large the screen's scale.
        let side = |length: f64| ((length * device).round() as u32).clamp(1, TILE);
        let cell = (side(CELL.0), side(CELL.1));
        Self { device, cell, columns: TILE / cell.0, rows: TILE / cell.1 }
    }

    fn place(&self, index: usize) -> (usize, u32, u32) {
        let each = (self.columns * self.rows) as usize;
        let on_page = (index % each) as u32;
        (index / each, on_page % self.columns, on_page / self.columns)
    }

    fn draw(&self, appearance: Appearance, page: usize) -> Sheet {
        let mut sheet = Pixmap::new(TILE, TILE).expect("a small image");
        let count = poses(Hop::Waiting) + poses(Hop::Answer);
        for index in 0..count {
            let (on, column, row) = self.place(index);
            if on == page {
                let corner = (f64::from(column * self.cell.0), f64::from(row * self.cell.1));
                draw(&mut sheet, corner, self.device, &INKS[appearance as usize], &pose_at(index));
            }
        }
        // The renderer multiplies by the opacity itself, whatever the image says.
        let straight = |pixel: &floem_renderer::tiny_skia::PremultipliedColorU8| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        };
        let pixels: Vec<u8> = sheet.pixels().iter().flat_map(straight).collect();
        let image = ImageBrush::new(ImageData {
            data: Blob::new(std::sync::Arc::new(pixels)),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: TILE,
            height: TILE,
        });
        (image, format!("lemma {} {} {page}", appearance as usize, self.device).into_bytes())
    }
}

/// The colours of the mark, which are its own.
struct Inks {
    bars: [u32; 4],
    eyes: u32,
    shadow: u32,
}

/// In the order of `Appearance`.
const INKS: [Inks; 2] = [
    Inks { bars: [0xf8f5ff, 0xe2dafe, 0xbcb0eb, 0xe2dafe], eyes: 0x221b37, shadow: 0xb59df6 },
    Inks { bars: [0xab91ee, 0x9176d3, 0x7e64c9, 0x9176d3], eyes: 0xffffff, shadow: 0x684191 },
];

fn ink(rgb: u32, alpha: f64) -> floem_renderer::tiny_skia::Color {
    let part = |shift: u32| (rgb >> shift) as u8;
    floem_renderer::tiny_skia::Color::from_rgba8(part(16), part(8), part(0), (alpha * 255.0).round() as u8)
}

fn draw(sheet: &mut Pixmap, corner: (f64, f64), device: f64, inks: &Inks, pose: &Pose) {
    let unit = (SCALE * device) as f32;
    let ground = Transform::from_translate((corner.0 + REST.0 * device) as f32, (corner.1 + REST.1 * device) as f32)
        .pre_scale(unit, unit);
    let mut paint = Paint { anti_alias: true, ..Paint::default() };

    let reach = Transform::from_translate(50.0, 76.5).pre_scale(39.0 * pose.shadow_width as f32, 4.5);
    let stops = vec![
        GradientStop::new(0.0, ink(inks.shadow, 0.4 * pose.shadow_alpha)),
        GradientStop::new(0.83, ink(inks.shadow, 0.0)),
    ];
    let circle = PathBuilder::from_circle(0.0, 0.0, 1.0);
    let glow = RadialGradient::new(Point::zero(), Point::zero(), 1.0, stops, SpreadMode::Pad, Transform::identity());
    if let (Some(circle), Some(glow)) = (circle, glow) {
        paint.shader = glow;
        sheet.fill_path(&circle, &paint, FillRule::Winding, ground.pre_concat(reach), None);
    }

    let body = ground
        .pre_translate(50.0, 70.0 + (pose.dy / SCALE) as f32)
        .pre_concat(Transform::from_rotate(pose.angle as f32))
        .pre_scale(pose.scale.0 as f32, pose.scale.1 as f32)
        .pre_translate(-50.0, -70.0);
    let mut bar = |x: f32, y: f32, width: f32, height: f32, (dy, angle): (f64, f64)| {
        let (cx, cy) = (x + width / 2.0, y + height / 2.0);
        let place =
            body.pre_translate(0.0, dy as f32 * height).pre_concat(Transform::from_rotate_at(angle as f32, cx, cy));
        let stops = [0.0, 0.23, 0.78, 1.0].into_iter().zip(inks.bars);
        let glaze = LinearGradient::new(
            Point::from_xy(x, y),
            Point::from_xy(x, y + height),
            stops.map(|(at, color)| GradientStop::new(at, ink(color, 1.0))).collect(),
            SpreadMode::Pad,
            Transform::identity(),
        );
        if let (Some(path), Some(glaze)) = (rounded(x, y, width, height, 3.0), glaze) {
            paint.shader = glaze;
            sheet.fill_path(&path, &paint, FillRule::Winding, place, None);
        }
        paint.shader = Shader::SolidColor(ink(0xffffff, 0.36));
        line(sheet, &paint, &[(x + 3.0, y + 0.84), (x + width - 3.0, y + 0.84)], 1.35, place);
        place
    };
    bar(0.0, 0.0, 100.0, 11.2, pose.top);
    let face = bar(8.0, 23.8, 84.0, 22.4, (0.0, 0.0));
    bar(0.0, 58.8, 100.0, 11.2, pose.base);
    paint.shader = Shader::SolidColor(ink(inks.eyes, 1.0));
    for x in [28.4, 60.6] {
        line(sheet, &paint, &[(x, 39.1), (x + 5.5, 32.5), (x + 11.0, 39.1)], 3.9, face);
    }
}

fn line(sheet: &mut Pixmap, paint: &Paint, points: &[(f32, f32)], width: f32, place: Transform) {
    let mut path = PathBuilder::new();
    path.move_to(points[0].0, points[0].1);
    points[1..].iter().for_each(|(x, y)| path.line_to(*x, *y));
    let stroke = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
    if let Some(path) = path.finish() {
        sheet.stroke_path(&path, paint, &stroke, place, None);
    }
}

fn rounded(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Option<floem_renderer::tiny_skia::Path> {
    let (right, bottom, k) = (x + width, y + height, radius * 0.447_715);
    let mut path = PathBuilder::new();
    path.move_to(x + radius, y);
    path.line_to(right - radius, y);
    path.cubic_to(right - k, y, right, y + k, right, y + radius);
    path.line_to(right, bottom - radius);
    path.cubic_to(right, bottom - k, right - k, bottom, right - radius, bottom);
    path.line_to(x + radius, bottom);
    path.cubic_to(x + k, bottom, x, bottom - k, x, bottom - radius);
    path.line_to(x, y + radius);
    path.cubic_to(x, y + k, x + k, y, x + radius, y);
    path.close();
    path.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_at_rest_asks_for_no_frame() {
        let (mascot, waited, start) = (Mascot::new(), Cell::new(None), Instant::now());
        let after = |time: f64| start + Duration::from_secs_f64(time / 1000.0);
        assert_eq!(mascot.frame(start, &waited).2, None);
        mascot.set_waiting(true);
        assert_eq!(mascot.frame(start, &waited), (Hop::Waiting, 0.0, Some(0.0)));
        // Between two hops it sleeps until the next.
        let (_, _, rest) = mascot.frame(after(1600.0), &waited);
        assert!((rest.unwrap() - 2000.0).abs() < 1.0);
        // An answer ends the waiting at once, with a hop of its own.
        mascot.set_waiting(false);
        mascot.hop.set(Some(after(1700.0)));
        let (hop, time, next) = mascot.frame(after(1800.0), &waited);
        assert!(hop == Hop::Answer && (time - 100.0).abs() < 1.0 && next == Some(0.0));
        assert_eq!(mascot.frame(after(2300.0), &waited).2, None);
    }

    #[test]
    fn the_next_frame_takes_the_place_of_a_wait() {
        let (view, asked) = (ViewId::new(), Rc::default());
        paint_again(view, &asked, 3000.0);
        let wait = asked.get();
        assert!(matches!(wait, Asked::Later(_)));
        paint_again(view, &asked, 2000.0);
        assert!(asked.get() == wait);
        paint_again(view, &asked, 0.0);
        assert!(asked.get() == Asked::Frame);
    }

    #[test]
    fn every_pose_has_a_place_on_its_sheet() {
        for device in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let grid = Grid::new(device);
            for index in 0..poses(Hop::Waiting) + poses(Hop::Answer) {
                let (_, column, row) = grid.place(index);
                assert!((column + 1) * grid.cell.0 <= TILE && (row + 1) * grid.cell.1 <= TILE);
            }
        }
    }
}
