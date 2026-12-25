//! The typeset paper: its pages, selecting text on them, and keeping the
//! reader's place while builds come and go.
//!
//! A new build is shown together with its glyph map once the pages in view are
//! drawn, so what is on screen and what a click finds always belong together.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use exposition_workspace::tex::{Build, PagePoint, PageSpan};
use floem::Clipboard;
use floem::context::PaintCx;
use floem::kurbo::{Point, Rect, Size, Vec2};
use floem::peniko::{Blob, ImageAlphaType, ImageBrush, ImageData, ImageFormat};
use floem::prelude::*;
use floem::style::CursorStyle;
use floem_renderer::Img as RendererImg;

use crate::glow::Glow;
use crate::paper::{BuildState, Paper};
use crate::session::Session;
use crate::theme::{self, StyleExt};
use crate::tiles;
use crate::widgets::{
    Emphasis, button, chip, file_icon, icon, icon_button, maybe, press_button, quiet_scroll, spacer, text, with_tip,
};

/// Around and between the pages.
const MARGIN: f64 = 20.0;
/// Points to pixels at 100 %.
const ACTUAL_SIZE: f64 = 96.0 / 72.0;
const ZOOM_STEPS: [f64; 13] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

struct PageImage {
    /// Pixels per point, as asked for. A huge page gets fewer.
    scale: f64,
    width: u32,
    tiles: Vec<Tile>,
}

struct Tile {
    image: ImageBrush,
    key: [u8; 8],
}

impl PageImage {
    /// The tiles in view and their places. One pixel of the image is one of
    /// the screen, unless the page is waiting to be drawn at a new scale.
    fn in_view(&self, page: Rect, view: Rect, device: f64) -> impl Iterator<Item = (&Tile, Rect)> {
        let width = f64::from(self.width);
        let stretch = page.width() * device / width;
        let stretch = if (stretch * width - width).abs() < 2.0 { 1.0 } else { stretch };
        let edge = move |tile: usize| (tile as f64 * f64::from(tiles::TILE) * stretch).round() / device;
        let columns = tiles::columns(self.width);
        self.tiles.iter().enumerate().filter_map(move |(index, tile)| {
            let (column, row) = (index % columns, index / columns);
            let place = Rect::new(edge(column), edge(row), edge(column + 1), edge(row + 1)) + page.origin().to_vec2();
            (place.overlaps(view)).then_some((tile, place))
        })
    }
}

/// A build on screen.
pub struct Pages {
    pub build: Arc<Build>,
    images: RefCell<HashMap<usize, PageImage>>,
}

/// Where the pages are, in the coordinates of the scrolled column.
#[derive(Clone, Default, PartialEq)]
struct Placement {
    /// Pixels per point.
    scale: f64,
    pages: Vec<Rect>,
    size: Size,
}

impl Placement {
    fn of(build: &Build, zoom: Option<f64>, pane: Size, device: f64) -> Self {
        let widest = build.pages.iter().map(|page| page.width).fold(1.0, f64::max);
        let fitting = ((pane.width - 2.0 * MARGIN) / widest).clamp(0.3, 2.4);
        let scale = zoom.map_or(fitting, |zoom| zoom * ACTUAL_SIZE);
        let snap = |length: f64| (length * device).round() / device;
        let width = pane.width.max(widest * scale + 2.0 * MARGIN);
        let mut y = MARGIN;
        let mut pages = Vec::with_capacity(build.pages.len());
        for page in &build.pages {
            let size = Size::new(snap(page.width * scale), snap(page.height * scale));
            pages.push(Rect::from_origin_size((snap((width - size.width) / 2.0), y), size));
            y = snap(y + size.height + MARGIN);
        }
        Self { scale, pages, size: Size::new(width, y) }
    }

    /// The page nearest to a height.
    fn page_at(&self, y: f64) -> usize {
        self.pages.iter().position(|page| y < page.y1 + MARGIN / 2.0).unwrap_or(self.pages.len().saturating_sub(1))
    }

    /// A point of the column on its nearest page, in page points.
    fn to_page(&self, at: Point) -> Option<(usize, f64, f64)> {
        let index = self.page_at(at.y);
        let page = self.pages.get(index)?;
        Some((index, (at.x - page.x0) / self.scale, (at.y - page.y0) / self.scale))
    }

    fn on_column(&self, page: usize, rect: Rect) -> Rect {
        let origin = self.pages[page].origin().to_vec2();
        Rect::new(rect.x0 * self.scale, rect.y0 * self.scale, rect.x1 * self.scale, rect.y1 * self.scale) + origin
    }

    fn in_view(&self, view: Rect) -> Vec<usize> {
        (0..self.pages.len()).filter(|i| self.pages[*i].y0 < view.y1 && self.pages[*i].y1 > view.y0).collect()
    }
}

/// Changed passages to point out once a build shows them.
struct News {
    revision: u64,
    ranges: Vec<Range<usize>>,
}

pub struct Viewer {
    paper: Rc<Paper>,
    pages: RwSignal<Option<Rc<Pages>>>,
    placement: Memo<Placement>,
    /// The placement the scroll position belongs to.
    settled: RefCell<Placement>,
    /// `None` fits the width of the pane.
    zoom: RwSignal<Option<f64>>,
    pane: RwSignal<Size>,
    device: RwSignal<f64>,
    viewport: RwSignal<Rect>,
    jump: RwSignal<Option<Point>>,
    selection: RwSignal<Option<PageSpan>>,
    pointed_out: Glow<PageSpan>,
    news: RefCell<Option<News>>,
    /// Counts what makes earlier drawing work pointless.
    turn: Cell<u64>,
    drawing: Cell<bool>,
    frame: RwSignal<u64>,
    /// The tiles in the last frame.
    painted: RefCell<Vec<[u8; 8]>>,
}

impl Viewer {
    pub fn new(paper: Rc<Paper>) -> Rc<Self> {
        let scope = paper.scope;
        let pages = scope.create_rw_signal(None::<Rc<Pages>>);
        let zoom = scope.create_rw_signal(None);
        let pane = scope.create_rw_signal(Size::ZERO);
        let device = scope.create_rw_signal(1.0);
        let placement = scope.create_memo(move |_| {
            pages.with(|pages| {
                pages
                    .as_ref()
                    .map(|p| Placement::of(&p.build, zoom.get(), pane.get(), device.get()))
                    .unwrap_or_default()
            })
        });
        let viewer = Rc::new(Self {
            paper: paper.clone(),
            pages,
            placement,
            settled: RefCell::default(),
            zoom,
            pane,
            device,
            viewport: scope.create_rw_signal(Rect::ZERO),
            jump: scope.create_rw_signal(None),
            selection: scope.create_rw_signal(None),
            pointed_out: Glow::new(scope),
            news: RefCell::default(),
            turn: Cell::new(0),
            drawing: Cell::new(false),
            frame: scope.create_rw_signal(0),
            painted: RefCell::default(),
        });

        let this = viewer.clone();
        scope.create_effect(move |_| {
            if let Some(build) = paper.build.get() {
                this.prepare(build);
            }
        });
        let this = viewer.clone();
        scope.create_effect(move |_| {
            let placement = this.placement.get();
            this.keep_place(placement);
        });
        let this = viewer.clone();
        scope.create_effect(move |_| {
            this.placement.track();
            this.viewport.track();
            this.device.track();
            this.draw_missing();
        });
        viewer
    }

    // Drawing pages

    fn draw_missing(self: &Rc<Self>) {
        let Some(pages) = self.pages.get_untracked() else { return };
        let placement = self.placement.get_untracked();
        let scale = placement.scale * self.device.get_untracked();
        let view = self.viewport.get_untracked();
        let near = placement.in_view(view.inflate(0.0, view.height() / 2.0));
        {
            let mut images = pages.images.borrow_mut();
            let keep = placement.in_view(view.inflate(0.0, view.height() * 3.0));
            images.retain(|index, _| keep.contains(index));
        }
        if self.drawing.get() {
            return;
        }
        let missing = |index: &usize| pages.images.borrow().get(index).is_none_or(|image| image.scale != scale);
        let mut wanted = placement.in_view(view);
        wanted.retain(missing);
        if wanted.is_empty() {
            wanted = near.into_iter().filter(missing).collect();
        }
        if wanted.is_empty() || view.is_zero_area() {
            return;
        }
        self.drawing.set(true);
        let this = self.clone();
        let build = pages.build.clone();
        let drawn = self.paper.scope.create_sender(move |images: Vec<(usize, PageImage)>| {
            this.drawing.set(false);
            pages.images.borrow_mut().extend(images);
            this.repaint();
            this.draw_missing();
        });
        std::thread::spawn(move || drawn(draw(&build, &wanted, scale)));
    }

    fn repaint(&self) {
        self.frame.update(|frame| *frame += 1);
    }

    // Following builds

    /// Draw the part of a new build the reader will see, then show it.
    fn prepare(self: &Rc<Self>, build: Arc<Build>) {
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let device = self.device.get_untracked();
        let placement = Placement::of(&build, self.zoom.get_untracked(), self.pane.get_untracked(), device);
        let top = self.place_in(&build, &placement);
        let height = self.pane.get_untracked().height.max(400.0);
        let wanted = placement.in_view(Rect::new(0.0, top.y, 1.0, top.y + height));
        let scale = placement.scale * device;
        let this = self.clone();
        let shown = build.clone();
        let drawn = self.paper.scope.create_sender(move |images: Vec<(usize, PageImage)>| {
            if this.turn.get() == turn {
                this.show(shown, images);
            }
        });
        std::thread::spawn(move || drawn(draw(&build, &wanted, scale)));
    }

    fn show(self: &Rc<Self>, build: Arc<Build>, images: Vec<(usize, PageImage)>) {
        let device = self.device.get_untracked();
        let placement = Placement::of(&build, self.zoom.get_untracked(), self.pane.get_untracked(), device);
        let top = self.place_in(&build, &placement);
        let selection = self.selection_in(&build);
        let revision = build.revision;
        let pages = Rc::new(Pages { build, images: RefCell::new(images.into_iter().collect()) });
        Effect::batch(|| {
            self.settled.replace(placement);
            self.selection.set(selection);
            self.pointed_out.clear();
            self.pages.set(Some(pages));
            self.jump.set(Some(top));
        });
        self.repaint();
        if let Some(news) = self.news.borrow_mut().take_if(|news| news.revision <= revision) {
            let ranges = news
                .ranges
                .into_iter()
                .filter_map(|range| self.paper.log().translate_between(range, news.revision, revision).ok());
            self.point_out(ranges.collect());
        }
    }

    /// Where to scroll in a new build so that the first line in view stays
    /// where it is.
    fn place_in(&self, build: &Build, placement: &Placement) -> Point {
        let view = self.viewport.get_untracked();
        let place = || {
            let old = self.pages.get_untracked()?;
            let old_placement = self.settled.borrow();
            if view.y0 <= MARGIN {
                return None;
            }
            let (page, _, y) = old_placement.to_page(view.origin())?;
            let (offset, page, y) = old.build.anchor_below(page, y)?;
            let offset = self.paper.log().translate_offset(offset, old.build.revision, build.revision);
            let (new_page, new_y) = build.place_of(offset)?;
            let below_top = old_placement.pages[page].y0 + y * old_placement.scale - view.y0;
            Some(placement.pages[new_page].y0 + new_y * placement.scale - below_top)
        };
        Point::new(view.x0, place().unwrap_or(view.y0.min(MARGIN)).max(0.0))
    }

    /// The selection carried over to a new build, if its text is unchanged.
    fn selection_in(&self, build: &Build) -> Option<PageSpan> {
        let old = self.pages.get_untracked()?;
        let source = old.build.span_source(&self.selection.get_untracked()?)?;
        let range = self.paper.log().translate_between(source.range, old.build.revision, build.revision).ok()?;
        build.span_of_source(&range)
    }

    /// After a change of size or zoom, keep the same part of the page at the
    /// top, and from left to right the same part in the middle.
    fn keep_place(&self, placement: Placement) {
        let old = self.settled.replace(placement.clone());
        if old == placement || old.pages.len() != placement.pages.len() || old.scale == 0.0 {
            return;
        }
        let view = self.viewport.get_untracked();
        let Some((page, x, y)) = old.to_page(Point::new(view.center().x, view.y0)) else { return };
        let new = placement.pages[page];
        let top = if view.y0 <= MARGIN { view.y0 } else { new.y0 + y * placement.scale };
        let left = new.x0 + x * placement.scale - self.pane.get_untracked().width / 2.0;
        self.jump.set(Some(Point::new(left.max(0.0), top.max(0.0))));
    }

    /// Point out passages in the next pages that show them.
    pub fn announce(&self, revision: u64, ranges: Vec<Range<usize>>) {
        self.news.replace(Some(News { revision, ranges }));
    }

    fn point_out(self: &Rc<Self>, ranges: Vec<Range<usize>>) {
        let Some(pages) = self.pages.get_untracked() else { return };
        self.pointed_out.show(ranges.iter().filter_map(|range| pages.build.span_of_source(range)).collect());
    }

    // Reading and selecting

    pub fn set_zoom(&self, change: Option<i32>) {
        let Some(change) = change else { return self.zoom.set(None) };
        let current = self.placement.get_untracked().scale / ACTUAL_SIZE;
        let next = if change > 0 {
            ZOOM_STEPS.iter().find(|step| **step > current + 0.01)
        } else {
            ZOOM_STEPS.iter().rev().find(|step| **step < current - 0.01)
        };
        if let Some(next) = next {
            self.zoom.set(Some(*next));
        }
    }

    fn point(&self, at: Point) -> Option<PagePoint> {
        let (page, x, y) = self.placement.get_untracked().to_page(at)?;
        self.pages.get_untracked()?.build.point_at(page, x, y)
    }

    /// The source of the text at a point, and the revision it belongs to, or
    /// why there is none.
    fn source_at(&self, at: Point) -> Option<Result<(Range<usize>, u64), &'static str>> {
        let pages = self.pages.get_untracked()?;
        let (page, x, y) = self.placement.get_untracked().to_page(at)?;
        let view = pages.build.pages.get(page)?;
        let missing = match pages.build.detached {
            true => "These pages are older than the source. Try again once the paper compiles.",
            false => "This text is generated. It has no source to show.",
        };
        view.is_on_text(x, y).then(|| view.source_at(x, y).map(|range| (range, pages.build.revision)).ok_or(missing))
    }

    fn is_on_text(&self, at: Point) -> bool {
        self.source_at(at).is_some()
    }

    /// The selected text with the build it was selected in.
    pub fn selected(&self) -> Option<(Arc<Build>, PageSpan)> {
        let span = self.selection.get_untracked().filter(|span| !span.is_empty())?;
        Some((self.pages.get_untracked()?.build.clone(), span))
    }

    pub fn clear_selection(&self) {
        self.selection.set(None);
    }

    fn scroll_by(&self, y: f64) {
        let view = self.viewport.get_untracked();
        self.jump.set(Some(Point::new(view.x0, (view.y0 + y).max(0.0))));
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.frame.track();
        let view = self.viewport.get();
        let placement = self.placement.get();
        let device = self.device.get();
        reserve_image_space(cx, view.origin(), device);
        let Some(pages) = self.pages.get() else { return };
        if placement.pages.len() != pages.build.pages.len() {
            return;
        }
        let images = pages.images.borrow();
        let mut painted = Vec::new();
        for index in placement.in_view(view) {
            let page = placement.pages[index];
            cx.fill(&(page.inflate(2.0, 2.0) + Vec2::new(0.0, 5.0)), theme::SHADOW_STRONG, 14.0);
            cx.fill(&page, Color::WHITE, 0.0);
            if let Some(image) = images.get(&index) {
                for (tile, place) in image.in_view(page, view, device) {
                    cx.draw_img(RendererImg { img: tile.image.clone(), hash: &tile.key }, place);
                    painted.push(tile.key);
                }
            }
            let light = self.pointed_out.strength();
            for span in self.pointed_out.marks() {
                for rect in lines(&pages.build, &placement, &span, index) {
                    cx.fill(
                        &rect.inflate(3.0, 1.0).to_rounded_rect(3.0),
                        theme::ACCENT_LINE.with_alpha(0.32 * light),
                        0.0,
                    );
                }
            }
            if let Some(span) = self.selection.get() {
                for rect in lines(&pages.build, &placement, &span, index) {
                    cx.fill(&rect.inflate(1.0, 1.0), Color::from_rgba8(0x4d, 0x82, 0xd6, 84), 0.0);
                }
            }
        }
        // The renderer leaves out a tile it has no room for, and makes room
        // before the next frame.
        if painted != self.painted.replace(painted.clone()) {
            let frame = self.frame;
            Timer::next_frame(move || frame.update(|frame| *frame += 1));
        }
    }
}

/// The lines a span covers on one page.
fn lines(build: &Build, placement: &Placement, span: &PageSpan, page: usize) -> Vec<Rect> {
    let rects = build.span_rects(span, page).into_iter();
    rects.map(|r| placement.on_column(page, Rect::new(r.x0, r.y0, r.x1, r.y1))).collect()
}

fn draw(build: &Build, pages: &[usize], scale: f64) -> Vec<(usize, PageImage)> {
    static KEYS: AtomicU64 = AtomicU64::new(1);
    let draw_one = |index: usize| {
        let page = build.document.render_page(index, scale as f32).ok()?;
        let tile = |pixels: Vec<u8>| Tile {
            image: picture(pixels, tiles::TILE, tiles::TILE),
            key: KEYS.fetch_add(1, Ordering::Relaxed).to_le_bytes(),
        };
        let tiles = tiles::cut(&page.rgba, page.width, page.height).into_iter().map(tile).collect();
        Some((index, PageImage { scale, width: page.width, tiles }))
    };
    pages.iter().filter_map(|index| draw_one(*index)).collect()
}

fn picture(pixels: Vec<u8>, width: u32, height: u32) -> ImageBrush {
    ImageBrush::new(ImageData {
        data: Blob::from(pixels),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width,
        height,
    })
}

/// Have the renderer make room for enough tiles. See `tiles::WIDEST`.
fn reserve_image_space(cx: &mut PaintCx, at: Point, device: f64) {
    thread_local!(static CLEAR: ImageBrush = picture(vec![0; tiles::WIDEST as usize * 4], tiles::WIDEST, 1));
    let size = Size::new(f64::from(tiles::WIDEST) / device, 1.0 / device);
    CLEAR.with(|image| {
        cx.draw_img(RendererImg { img: image.clone(), hash: b"reserve" }, Rect::from_origin_size(at, size));
    });
}

// Views

pub fn view(session: Rc<Session>) -> impl IntoView {
    let viewer = session.viewer.clone();
    let paper = session.paper.clone();
    let pages = viewer.pages;
    let empty = {
        let paper = paper.clone();
        Stack::vertical()
            .children((text(move || match paper.build_state.get() {
                BuildState::NoToolchain => exposition_workspace::tex::toolchain::GUIDANCE.into(),
                BuildState::Failed(_) => "No pages yet. They appear once the paper compiles.".into(),
                _ => format!("Typesetting {}…", paper.name),
            })
            .style(|s| s.color(theme::MUTED).max_width(420.0).line_height(1.5).text_wrap()),))
            .style(move |s| {
                s.absolute()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .apply_if(pages.with(Option::is_some), |s| s.hide())
            })
    };
    Stack::vertical()
        .children((
            toolbar(&session),
            problems(&session),
            Stack::new()
                .children((column(session.clone()), empty, notice(&session)))
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_height(0.0).width_full()),
        ))
        .style(|s| s.size_full().min_width(0.0))
}

fn column(session: Rc<Session>) -> impl IntoView {
    let viewer = session.viewer.clone();
    let anchor = RwSignal::new(None::<PagePoint>);
    let over_text = RwSignal::new(false);
    let canvas = {
        let viewer = viewer.clone();
        Canvas::new(move |cx, _| viewer.paint(cx))
    };
    let id = canvas.id();
    let (down, up) = (session.clone(), session.clone());
    let (moved, keys, size) = (viewer.clone(), viewer.clone(), viewer.clone());
    let (scrolled, resized) = (viewer.clone(), viewer.clone());
    let drag_to = move |viewer: &Viewer, at: Point| {
        let (Some(from), Some(to)) = (anchor.get_untracked(), viewer.point(at)) else { return };
        let span = Some(PageSpan::between(from, to)).filter(|span| !span.is_empty());
        if span != viewer.selection.get_untracked() {
            viewer.selection.set(span);
        }
    };
    let canvas = canvas
        .on_event_stop(listener::PointerDown, move |cx, e| {
            if !e.pointer.is_primary_pointer() {
                return;
            }
            id.request_focus();
            let at = e.state.logical_point();
            let viewer = &down.viewer;
            viewer.clear_selection();
            if e.state.count == 2 {
                match viewer.source_at(at) {
                    Some(Ok((range, revision))) => down.reveal(range, revision),
                    Some(Err(missing)) => down.tell(missing),
                    None => {}
                }
                return;
            }
            if let Some(pointer) = e.pointer.pointer_id {
                cx.request_pointer_capture(pointer);
            }
            anchor.set(viewer.point(at));
        })
        .on_event_stop(listener::PointerMove, move |_, e| {
            let at = e.current.logical_point();
            if anchor.get_untracked().is_none() {
                let over = moved.is_on_text(at);
                if over != over_text.get_untracked() {
                    over_text.set(over);
                }
                return;
            }
            let view = moved.viewport.get_untracked();
            if at.y > view.y1 {
                moved.scroll_by((at.y - view.y1).min(40.0));
            } else if at.y < view.y0 {
                moved.scroll_by((at.y - view.y0).max(-40.0));
            }
            drag_to(&moved, at);
        })
        .on_event_stop(listener::PointerUp, move |_, e| {
            if anchor.get_untracked().is_some() {
                drag_to(&up.viewer, e.state.logical_point());
                anchor.set(None);
                up.attach_selection();
            }
        })
        .on_event_stop(listener::LostPointerCapture, move |_, _| anchor.set(None))
        .on_event(listener::KeyDown, move |_, e| {
            use floem::event::EventPropagation::{Continue, Stop};
            let page = keys.viewport.get_untracked().height() * 0.9;
            match (&e.event.key, e.event.modifiers.ctrl()) {
                (Key::Named(NamedKey::PageDown), _) => keys.scroll_by(page),
                (Key::Named(NamedKey::PageUp), _) => keys.scroll_by(-page),
                (Key::Named(NamedKey::ArrowDown), false) => keys.scroll_by(48.0),
                (Key::Named(NamedKey::ArrowUp), false) => keys.scroll_by(-48.0),
                (Key::Named(NamedKey::Home), _) => keys.scroll_by(f64::NEG_INFINITY),
                (Key::Named(NamedKey::End), _) => keys.scroll_by(1e7),
                (Key::Named(NamedKey::Escape), _) => keys.clear_selection(),
                (Key::Character(c), true) if c.eq_ignore_ascii_case("c") => {
                    if let Some((build, span)) = keys.selected() {
                        let _ = Clipboard::set_contents(build.span_text(&span));
                    }
                }
                _ => return Continue,
            }
            Stop
        })
        .accessible_label("Typeset pages")
        .style(move |s| {
            let size = size.placement.with(|placement| placement.size);
            s.width(size.width)
                .height(size.height)
                .min_width_full()
                .flex_shrink(0.0)
                .focusable()
                .cursor(if over_text.get() { CursorStyle::Text } else { CursorStyle::Default })
        });
    let jump = viewer.jump;
    quiet_scroll(Scroll::new(canvas))
        .on_scroll(move |view| scrolled.viewport.set(view))
        .scroll_to(move || jump.get())
        .on_event_cont(listener::LayoutChanged, move |_, e| {
            let size = e.new_box.size();
            if size.width > 0.0 && size != resized.pane.get_untracked() {
                resized.pane.set(size);
                let origin = resized.viewport.get_untracked().origin();
                resized.viewport.set(Rect::from_origin_size(origin, size));
            }
            let device = Window::current().scale_factor();
            if device > 0.0 && device != resized.device.get_untracked() {
                resized.device.set(device);
            }
        })
        .style(|s| s.absolute().size_full())
}

fn toolbar(session: &Rc<Session>) -> impl IntoView + use<> {
    let paper = session.paper.clone();
    let viewer = session.viewer.clone();
    // Most builds are over before a reader could take in that they run.
    let slow = RwSignal::new(false);
    let building = paper.building;
    Effect::new(move |_| {
        if !building.get() {
            slow.set(false);
            return;
        }
        Timer::after(Duration::from_millis(500), move || slow.set(building.get_untracked()));
    });
    let status = {
        let (building, state) = (slow, paper.build_state);
        chip(
            move || match (building.get(), state.get()) {
                (true, _) => icon::LOADER,
                (_, BuildState::Built) => icon::CIRCLE_CHECK,
                (_, BuildState::NotBuilt) => icon::HISTORY,
                _ => icon::CIRCLE_X,
            },
            move || {
                match (building.get(), state.get()) {
                    (true, _) => "Building",
                    (_, BuildState::Built) => "Built",
                    (_, BuildState::NotBuilt) => "Not built",
                    (_, BuildState::NoToolchain) => "No LaTeX",
                    (_, BuildState::Failed(_)) => "Build failed",
                }
                .into()
            },
            move || match (building.get(), state.get()) {
                (true, _) | (_, BuildState::NotBuilt) => theme::NEUTRAL,
                (_, BuildState::Built) => theme::SUCCESS,
                _ => theme::DANGER,
            },
        )
    };
    let position = {
        let viewer = viewer.clone();
        text(move || {
            let (placement, view) = (viewer.placement.get(), viewer.viewport.get());
            if placement.pages.is_empty() {
                return String::new();
            }
            format!("{} / {}", placement.page_at(view.center().y) + 1, placement.pages.len())
        })
    };
    let percent = {
        let viewer = viewer.clone();
        text(move || match viewer.placement.with(|p| p.scale) {
            0.0 => String::new(),
            scale => format!("{:.0}%", scale / ACTUAL_SIZE * 100.0),
        })
    };
    let (out, fit, into, rebuild) = (viewer.clone(), viewer.clone(), viewer.clone(), paper.clone());
    let pages = viewer.pages;
    let fit_width =
        press_button().children(percent).on_click(move |_| fit.set_zoom(None)).accessible_label("Fit the width").style(
            |s| {
                s.height(28.0)
                    .width(48.0)
                    .items_center()
                    .justify_center()
                    .border_radius(7.0)
                    .font_size(12.0)
                    .color(theme::MUTED)
                    .hover(|s| s.background(theme::HOVER))
                    .focus_ring()
            },
        );
    let pdf = format!("{}.pdf", paper.name.trim_end_matches(".tex"));
    Stack::horizontal()
        .children((
            file_icon(&pdf),
            Label::new(pdf).style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis()),
            status,
            spacer(),
            Stack::horizontal()
                .children((
                    position.style(|s| s.color(theme::MUTED).font_size(12.0).margin_right(4.0).flex_shrink(0.0)),
                    icon_button(icon::ZOOM_OUT, "Zoom out", move || out.set_zoom(Some(-1))),
                    with_tip(fit_width, "Fit the width"),
                    icon_button(icon::ZOOM_IN, "Zoom in", move || into.set_zoom(Some(1))),
                ))
                .style(move |s| {
                    s.gap(2.0).items_center().flex_shrink(0.0).apply_if(pages.with(Option::is_none), |s| s.hide())
                }),
            icon_button(icon::REFRESH, "Build again", move || rebuild.rebuild()),
        ))
        .style(|s| {
            s.height(theme::PANE_HEADER)
                .width_full()
                .flex_shrink(0.0)
                .gap(6.0)
                .padding_left(14.0)
                .padding_right(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(theme::BORDER_SUBTLE)
        })
}

/// What is wrong when a build failed, above the pages of the last good one.
fn problems(session: &Rc<Session>) -> impl IntoView + use<> {
    let paper = session.paper.clone();
    let state = paper.build_state;
    let session = session.clone();
    let viewer = session.viewer.clone();
    let height = Cell::new(0.0);
    let failed = Memo::new(move |_| match state.get() {
        BuildState::Failed(errors) => Some(errors),
        _ => None,
    });
    Stack::vertical()
        .children(move || {
            let Some(errors) = failed.get() else { return Vec::new() };
            let stale = session.paper.build.with_untracked(Option::is_some);
            let title = if stale { "Showing pages from an earlier revision" } else { "The paper did not compile" };
            let more = errors.len().saturating_sub(3);
            let rows: Vec<_> = errors.iter().take(3).map(|error| problem(&session, error)).collect();
            let rebuild = session.paper.clone();
            vec![
                Stack::horizontal()
                    .children((
                        icon(icon::HISTORY, 16.0, || theme::WARNING.text),
                        Stack::vertical()
                            .children((Label::new(title).style(|s| s.semibold().color(theme::TEXT)),))
                            .children(rows)
                            .children(maybe((more > 0).then(|| {
                                Label::new(format!("and {more} more")).style(|s| s.color(theme::MUTED).font_size(12.0))
                            })))
                            .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).gap(5.0)),
                        button(
                            Some(icon::REFRESH),
                            || "Rebuild".into(),
                            Emphasis::Quiet,
                            || true,
                            move || rebuild.rebuild(),
                        ),
                    ))
                    .style(|s| {
                        s.width_full()
                            .gap(10.0)
                            .padding_horiz(14.0)
                            .padding_vert(10.0)
                            .items_start()
                            .background(theme::WARNING.plane)
                            .border_bottom(1.0)
                            .border_color(theme::WARNING.border)
                    }),
            ]
        })
        // The text being read stays where it is when this appears or goes.
        .on_event_cont(listener::LayoutChanged, move |_, e| {
            let before = height.replace(e.new_box.height());
            if before != height.get() {
                viewer.scroll_by(height.get() - before);
            }
        })
        .style(|s| s.width_full().flex_shrink(0.0))
}

fn problem(session: &Rc<Session>, error: &exposition_workspace::tex::Diagnostic) -> impl IntoView + use<> {
    let place = match error.line {
        Some(line) => format!("{}:{line}", session.paper.name),
        None => session.paper.name.clone(),
    };
    let context = error.context.clone().unwrap_or_default();
    let line = error.line;
    let session = session.clone();
    let name = format!("{} {place}", error.message);
    press_button()
        .children((
            icon(icon::CIRCLE_X, 14.0, || theme::DANGER.text),
            Label::new(error.message.clone()).style(|s| s.color(theme::TEXT).flex_shrink(0.0)),
            Label::new(place)
                .style(|s| s.color(theme::MUTED).font_family(theme::MONO.to_owned()).font_size(12.0).flex_shrink(0.0)),
            Label::new(context).style(|s| {
                s.color(theme::SUBTLE)
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.0)
                    .min_width(0.0)
                    .text_ellipsis()
            }),
        ))
        .on_click(move |_| {
            if let Some(line) = line {
                session.reveal_line(line);
            }
        })
        .accessible_label(name)
        .style(|s| {
            s.gap(8.0)
                .items_center()
                .min_width(0.0)
                .padding_horiz(4.0)
                .padding_vert(2.0)
                .margin_left(-4.0)
                .border_radius(4.0)
                .hover(|s| s.background(theme::WARNING.border.with_alpha(0.5)))
                .focus_ring()
        })
}

/// A short message over the pages, such as why a double-click shows nothing.
fn notice(session: &Rc<Session>) -> impl IntoView + use<> {
    let message = session.notice;
    Stack::new()
        .children(text(move || message.get().unwrap_or_default().to_owned()).style(move |s| {
            s.background(theme::TOOLTIP)
                .color(theme::TOOLTIP_TEXT)
                .font_size(12.5)
                .padding_horiz(12.0)
                .padding_vert(7.0)
                .border_radius(10.0)
                .floating()
                .apply_if(message.get().is_none(), |s| s.hide())
        }))
        .style(|s| s.absolute().size_full().items_end().justify_center().padding_bottom(20.0).pointer_events_none())
}
