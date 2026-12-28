//! Drawing the pages that are in view, and those that may come next.
//!
//! A page is drawn whole as long as it is not too large. Beyond that it is kept
//! at a moderate size, and only the part in view is drawn sharp. Something of a
//! page is therefore there while a new zoom is drawn, and what is held in
//! memory does not depend on the length of the paper or the zoom.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use floem::context::PaintCx;
use floem::kurbo::{Affine, Point, Rect, Size};
use floem::peniko::{Blob, ImageAlphaType, ImageBrush, ImageData, ImageFormat};
use floem::prelude::*;
use floem_renderer::Img as RendererImg;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::util::TransformExt;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};

use super::document::Document;
use super::peek::{ABOVE, Frame, Place, frame};
use super::placement::Placement;
use crate::tiles::{self, TILE};

/// A page with more pixels than this is drawn in parts.
const LARGEST: f64 = 6_000_000.0;
/// The size at which such a page is kept as a whole.
const MODERATE: f64 = 1_500_000.0;
/// No picture of a whole page is longer than this, whatever its shape.
const LONGEST: f64 = 30_000.0;
/// Pictures are let go beyond this many bytes, the farthest first.
const BUDGET: usize = 160 << 20;
const WORKERS: usize = 2;
/// The fonts read for a paper are kept for this many pictures.
const CACHED: u32 = 60;

type Tile = (ImageBrush, [u8; 8]);

/// A page, or a part of it, at one scale.
pub struct Picture {
    /// Pixels per point.
    scale: f64,
    /// Of the whole page.
    width: u32,
    is_whole: bool,
    /// By column and row.
    tiles: HashMap<(u32, u32), Tile>,
}

/// Something to draw.
#[derive(Clone, Debug, PartialEq)]
struct Wish {
    page: usize,
    scale: f64,
    width: u32,
    height: u32,
    is_whole: bool,
    columns: Range<u32>,
    rows: Range<u32>,
}

impl Wish {
    fn whole(page: usize, size: Size, scale: f64) -> Self {
        let (width, height) = pixels(size, scale);
        let (columns, rows) = (0..width.div_ceil(TILE), 0..height.div_ceil(TILE));
        Self { page, scale, width, height, is_whole: true, columns, rows }
    }

    fn picture(&self, tiles: HashMap<(u32, u32), Tile>) -> Picture {
        Picture { scale: self.scale, width: self.width, is_whole: self.is_whole, tiles }
    }
}

fn pixels(size: Size, scale: f64) -> (u32, u32) {
    ((size.width * scale).round().max(1.0) as u32, (size.height * scale).round().max(1.0) as u32)
}

#[derive(Default)]
struct Drawn {
    whole: Option<Picture>,
    part: Option<Picture>,
}

/// The view that pictures are made for.
pub struct Scene<'a> {
    pub placement: &'a Placement,
    /// The part of the sheet in view.
    pub view: Rect,
    pub device: f64,
    /// Whether the zoom has come to rest. Before that, what is there is
    /// stretched.
    pub is_resting: bool,
    pub is_moving_up: bool,
}

impl Scene<'_> {
    fn scale(&self) -> f64 {
        self.placement.scale * self.device
    }

    /// The size of a page in points, as it is placed.
    fn size(&self, page: usize) -> Size {
        self.placement.pages[page].size() / self.placement.scale
    }

    fn is_large(&self, page: usize) -> bool {
        let size = self.placement.pages[page].size() * self.device;
        size.area() > LARGEST || size.width.max(size.height) > LONGEST
    }

    /// The scale at which a page is kept as a whole.
    fn whole_scale(&self, page: usize) -> f64 {
        if !self.is_large(page) {
            return self.scale();
        }
        let size = self.size(page);
        let scale = (MODERATE / size.area()).sqrt().min(LONGEST / size.width.max(size.height));
        // In steps, since the size of a page varies a little with the zoom.
        if scale >= 0.05 { (scale * 20.0).floor() / 20.0 } else { scale.log2().floor().exp2() }
    }

    /// The tiles of a page in view.
    fn tiles(&self, page: usize, room: f64) -> (Range<u32>, Range<u32>) {
        let place = self.placement.pages[page];
        let part = self.view.inflate(room, room).intersect(place);
        if part.is_zero_area() {
            return (0..0, 0..0);
        }
        let tile = f64::from(TILE) / self.device;
        let range = |from: f64, to: f64, all: f64| {
            let last = (all / tile).ceil().max(1.0);
            (from / tile).floor().max(0.0) as u32..(to / tile).ceil().min(last) as u32
        };
        (
            range(part.x0 - place.x0, part.x1 - place.x0, place.width()),
            range(part.y0 - place.y0, part.y1 - place.y0, place.height()),
        )
    }

    /// Pages in view, then those around it, the likeliest first.
    fn neighbours(&self) -> Vec<usize> {
        let height = self.view.height();
        let (above, below) = if self.is_moving_up { (1.5, 0.75) } else { (0.75, 1.5) };
        let near = Rect::new(self.view.x0, self.view.y0 - above * height, self.view.x1, self.view.y1 + below * height);
        let shown = self.placement.in_view(self.view);
        let around = self.placement.in_view(near);
        let before = (around.start..shown.start.max(around.start)).rev();
        let after = shown.end.min(around.end)..around.end;
        if self.is_moving_up { before.chain(after).collect() } else { after.chain(before).collect() }
    }
}

enum Job {
    Page { wish: Wish, done: Box<dyn FnOnce(Picture) + Send> },
    Piece(Piece),
}

/// A place to show beside the pages.
struct Piece {
    place: Place,
    room: Size,
    device: f64,
    done: Box<dyn FnOnce(Option<Crop>) + Send>,
}

/// A piece of a page as it is on screen.
pub struct Crop {
    pub frame: Frame,
    /// In units of the layout.
    pub size: Size,
    /// By column and row.
    tiles: Vec<((u32, u32), Tile)>,
}

impl Crop {
    pub fn paint(&self, cx: &mut PaintCx, device: f64) {
        let side = f64::from(TILE) / device;
        for ((column, row), (image, key)) in &self.tiles {
            let at = Point::new(f64::from(*column) * side, f64::from(*row) * side);
            let place = Rect::from_origin_size(at, Size::new(side, side));
            cx.draw_img(RendererImg { img: image.clone(), hash: key }, place);
        }
    }
}

pub struct Pictures {
    pages: RefCell<HashMap<usize, Drawn>>,
    busy: RefCell<Vec<usize>>,
    /// Makes the last piece that was asked for. One is drawn at a time.
    wanted: RefCell<Option<Box<dyn FnOnce() -> Piece>>>,
    has_piece: Cell<bool>,
    /// The workers end when this is dropped.
    jobs: mpsc::Sender<Job>,
}

impl Pictures {
    pub fn new(document: &Arc<Document>) -> Self {
        let (jobs, waiting) = mpsc::channel::<Job>();
        let waiting = Arc::new(Mutex::new(waiting));
        for _ in 0..WORKERS {
            let (document, waiting) = (document.clone(), waiting.clone());
            std::thread::spawn(move || work(&document, &waiting));
        }
        let (wanted, has_piece) = (RefCell::default(), Cell::new(false));
        Self { pages: RefCell::default(), busy: RefCell::default(), wanted, has_piece, jobs }
    }

    fn at_work(&self) -> usize {
        self.busy.borrow().len() + usize::from(self.has_piece.get())
    }

    /// Ask for a piece of a page instead of what was asked for before. `done` makes
    /// what the worker calls with it, and only once there is a worker for it.
    pub fn want_piece<F: FnOnce(Option<Crop>) + Send + 'static>(
        &self,
        place: Place,
        room: Size,
        device: f64,
        done: impl FnOnce() -> F + 'static,
    ) {
        self.wanted.replace(Some(Box::new(move || Piece { place, room, device, done: Box::new(done()) })));
    }

    /// Have the piece that is wanted drawn. Returns whether there was one, and
    /// somebody to do it.
    pub fn send_piece(&self) -> bool {
        if self.has_piece.get() || self.at_work() >= WORKERS {
            return false;
        }
        let Some(piece) = self.wanted.take() else { return false };
        self.has_piece.set(true);
        let _ = self.jobs.send(Job::Piece(piece()));
        true
    }

    pub fn piece_is_done(&self) {
        self.has_piece.set(false);
    }

    /// What to draw next. `only_view` leaves out what cannot be seen yet.
    fn next(&self, scene: &Scene, only_view: bool) -> Option<Wish> {
        let (pages, busy) = (self.pages.borrow(), self.busy.borrow());
        let shown = scene.placement.in_view(scene.view).filter(|page| !busy.contains(page));
        let whole = |page: usize| pages.get(&page).and_then(|drawn| drawn.whole.as_ref());
        let wish = |page: usize| Wish::whole(page, scene.size(page), scene.whole_scale(page));
        if let Some(page) = shown.clone().find(|page| whole(*page).is_none()) {
            return Some(wish(page));
        }
        if !scene.is_resting {
            return None;
        }
        for page in shown {
            if whole(page).is_some_and(|picture| picture.scale != scene.whole_scale(page)) {
                return Some(wish(page));
            }
            if !scene.is_large(page) {
                continue;
            }
            let scale = scene.scale();
            let part = pages.get(&page).and_then(|drawn| drawn.part.as_ref()).filter(|part| part.scale == scale);
            let (columns, rows) = scene.tiles(page, 0.0);
            let is_there = |tile: (u32, u32)| part.is_some_and(|part| part.tiles.contains_key(&tile));
            let all_there = columns.clone().all(|column| rows.clone().all(|row| is_there((column, row))));
            if !all_there {
                let (columns, rows) = scene.tiles(page, 160.0);
                let (width, height) = pixels(scene.size(page), scale);
                return Some(Wish { page, scale, width, height, is_whole: false, columns, rows });
            }
        }
        if only_view {
            return None;
        }
        let mut near = scene.neighbours().into_iter().filter(|page| !busy.contains(page));
        near.find(|page| whole(*page).is_none_or(|picture| picture.scale != scene.whole_scale(*page))).map(wish)
    }

    /// Whether something in view has no picture at all.
    pub fn is_missing(&self, scene: &Scene) -> bool {
        let pages = self.pages.borrow();
        scene.placement.in_view(scene.view).any(|page| pages.get(&page).is_none_or(|drawn| drawn.whole.is_none()))
    }

    /// Have the workers draw what is missing. `done` makes what each of them
    /// calls in the window when it is finished, with the picture.
    pub fn draw_missing<F: FnOnce(usize, Picture) + Send + 'static>(
        &self,
        scene: &Scene,
        only_view: bool,
        done: impl Fn() -> F,
    ) {
        while self.at_work() < WORKERS {
            let mut wish = self.next(scene, true);
            if wish.is_none() {
                if self.send_piece() {
                    continue;
                }
                wish = if only_view { None } else { self.next(scene, false) };
            }
            let Some(wish) = wish else { break };
            let (page, done) = (wish.page, done());
            self.busy.borrow_mut().push(page);
            let _ = self.jobs.send(Job::Page { wish, done: Box::new(move |picture| done(page, picture)) });
        }
    }

    pub fn add(&self, page: usize, picture: Picture) {
        self.busy.borrow_mut().retain(|busy| *busy != page);
        let mut pages = self.pages.borrow_mut();
        let drawn = pages.entry(page).or_default();
        if picture.is_whole {
            drawn.whole = Some(picture);
            return;
        }
        match &mut drawn.part {
            Some(part) if part.scale == picture.scale => part.tiles.extend(picture.tiles),
            part => *part = Some(picture),
        }
    }

    /// Let go of what is far from the view.
    pub fn trim(&self, scene: &Scene) {
        let mut pages = self.pages.borrow_mut();
        let shown = scene.placement.in_view(scene.view);
        pages.retain(|page, _| *page < scene.placement.pages.len());
        for (page, drawn) in pages.iter_mut() {
            if !shown.contains(page) || !scene.is_large(*page) {
                drawn.part = None;
            } else if let Some(part) = &mut drawn.part
                && part.scale == scene.scale()
            {
                let (columns, rows) = scene.tiles(*page, 700.0);
                part.tiles.retain(|(column, row), _| columns.contains(column) && rows.contains(row));
            }
        }
        let far = |page: usize| {
            if page < shown.start { shown.start - page } else { page.saturating_sub(shown.end.saturating_sub(1)) }
        };
        let mut order: Vec<usize> = pages.keys().copied().collect();
        order.sort_unstable_by_key(|page| far(*page));
        let mut held = 0;
        for page in order {
            held += pages[&page].bytes();
            if held > BUDGET && !shown.contains(&page) {
                pages.remove(&page);
            }
        }
    }

    /// Keep only what is in view, for a reader that is out of sight.
    pub fn keep_view(&self, scene: &Scene) {
        let shown = scene.placement.in_view(scene.view);
        self.pages.borrow_mut().retain(|page, _| shown.contains(page));
    }

    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        !self.busy.borrow().is_empty()
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.pages.borrow().values().map(Drawn::bytes).sum()
    }

    /// Paint a page whose corner is at `place` in the window's coordinates.
    pub fn paint(&self, cx: &mut PaintCx, scene: &Scene, page: usize, offset: Point, painted: &mut Vec<[u8; 8]>) {
        let pages = self.pages.borrow();
        let Some(drawn) = pages.get(&page) else { return };
        let place = scene.placement.pages[page] - offset.to_vec2();
        let window = scene.view - offset.to_vec2();
        let part = drawn.part.as_ref().filter(|_| scene.is_large(page));
        let (columns, rows) = scene.tiles(page, 0.0);
        let is_covered = part.is_some_and(|part| {
            part.scale == scene.scale()
                && columns.clone().all(|c| rows.clone().all(|r| part.tiles.contains_key(&(c, r))))
        });
        let whole = drawn.whole.as_ref().filter(|_| !is_covered);
        for picture in whole.into_iter().chain(part) {
            picture.paint(cx, place, window, scene.device, painted);
        }
    }
}

impl Drawn {
    fn bytes(&self) -> usize {
        let tiles = |picture: &Option<Picture>| picture.as_ref().map_or(0, |picture| picture.tiles.len());
        (tiles(&self.whole) + tiles(&self.part)) * (TILE * TILE * 4) as usize
    }
}

impl Picture {
    /// One pixel of the picture is one of the screen, unless the page is
    /// waiting to be drawn at a new scale.
    fn paint(&self, cx: &mut PaintCx, page: Rect, window: Rect, device: f64, painted: &mut Vec<[u8; 8]>) {
        let width = f64::from(self.width);
        let stretch = page.width() * device / width;
        let stretch = if (stretch * width - width).abs() < 2.0 { 1.0 } else { stretch };
        let edge = |tile: u32| (f64::from(tile * TILE) * stretch).round() / device;
        for ((column, row), (image, key)) in &self.tiles {
            let place = Rect::new(edge(*column), edge(*row), edge(column + 1), edge(row + 1)) + page.origin().to_vec2();
            if place.overlaps(window) {
                cx.draw_img(RendererImg { img: image.clone(), hash: key }, place);
                painted.push(*key);
            }
        }
    }
}

/// Have the renderer make room for enough tiles. See `tiles::WIDEST`.
pub fn reserve_image_space(cx: &mut PaintCx, device: f64) {
    thread_local!(static CLEAR: ImageBrush = brush(vec![0; tiles::WIDEST as usize * 4], tiles::WIDEST, 1));
    let size = Size::new(f64::from(tiles::WIDEST) / device, 1.0 / device);
    CLEAR.with(|image| {
        cx.draw_img(RendererImg { img: image.clone(), hash: b"reserve" }, Rect::from_origin_size(Point::ZERO, size));
    });
}

fn brush(pixels: Vec<u8>, width: u32, height: u32) -> ImageBrush {
    ImageBrush::new(ImageData {
        data: Blob::from(pixels),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width,
        height,
    })
}

fn work(document: &Document, waiting: &Mutex<mpsc::Receiver<Job>>) {
    let mut cache = RenderCache::new();
    let (mut scale, mut drawn) = (0.0, 0);
    let (mut fonts, mut pieces) = (RenderCache::new(), 0);
    loop {
        let job = waiting.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let (wish, done) = match job {
            Err(_) => return,
            Ok(Job::Page { wish, done }) => (wish, done),
            Ok(Job::Piece(piece)) => {
                if pieces >= CACHED {
                    (fonts, pieces) = (RenderCache::new(), 0);
                }
                pieces += 1;
                document.load(piece.place.page());
                let crop = catch_unwind(AssertUnwindSafe(|| draw_piece(document, &fonts, &piece)));
                if crop.is_err() {
                    fonts = RenderCache::new();
                }
                (piece.done)(crop.ok());
                continue;
            }
        };
        // The cache only ever grows.
        if wish.scale != scale || drawn >= CACHED {
            (cache, scale, drawn) = (RenderCache::new(), wish.scale, 0);
        }
        drawn += 1;
        document.load(wish.page);
        let picture = catch_unwind(AssertUnwindSafe(|| draw(document, &cache, &wish)));
        done(picture.unwrap_or_else(|_| {
            // What cannot be drawn stays white, and is not tried again.
            cache = RenderCache::new();
            let blank = (brush(vec![0; (TILE * TILE * 4) as usize], TILE, TILE), next_key());
            let places = wish.columns.clone().flat_map(|column| wish.rows.clone().map(move |row| (column, row)));
            wish.picture(places.map(|place| (place, blank.clone())).collect())
        }));
    }
}

/// Draw the part of a page that begins at `corner`, in pixels.
fn render<'a>(
    document: &'a Document,
    cache: &RenderCache<'a>,
    (page, scale): (usize, f64),
    corner: (f64, f64),
    (width, height): (u32, u32),
) -> Pixmap {
    let page = &document.pdf().syntax().pages()[page];
    let transform =
        Affine::translate((-corner.0, -corner.1)) * Affine::scale(scale) * page.initial_transform(true).to_kurbo();
    let mut context = RenderContext::new(width as u16, height as u16);
    render_into(page, cache, &InterpreterSettings::default(), &RenderSettings::default(), &mut context, transform);
    context.flush();
    let mut pixels = Pixmap::new(width as u16, height as u16);
    let ground = RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() };
    context.render_with(&mut pixels, &mut Resources::default(), ground);
    pixels
}

/// Draw a piece of a page. It begins and ends between two lines where it can, and
/// is no higher than there is something on it.
fn draw_piece<'a>(document: &'a Document, cache: &RenderCache<'a>, piece: &Piece) -> Crop {
    /// What is kept above the first ink and below the last, and the least
    /// height, in points.
    const GAP: f64 = 8.0;
    const BELOW: f64 = 12.0;
    const LEAST: f64 = 60.0;
    /// The least there is between two lines. Between a sum and its limits there
    /// is less.
    const LEADING: f64 = 2.4;
    /// How much may be left out below to end between two lines.
    const TAIL: f64 = 40.0;
    let mut frame = frame(document, &piece.place, piece.room);
    let scale = frame.scale * piece.device;
    let page_height = document.sizes[frame.page].1;
    let is_whole = frame.part.height() >= page_height;
    let most = (piece.room.height * piece.device) as u32;
    if !is_whole {
        // What is left out above makes room below.
        frame.part.y1 = (frame.part.y1 + ABOVE).min(page_height);
    }
    let corner = ((frame.part.x0 * scale).round(), (frame.part.y0 * scale).round());
    let (width, mut height) = pixels(frame.part.size(), scale);
    let drawn = render(document, cache, (frame.page, scale), corner, (width, height));
    let mut rgba = drawn.data_as_u8_slice();
    let row = width as usize * 4;
    let is_blank = |line: &[u8]| line.iter().all(|value| *value >= 250);
    frame.is_cut = false;
    if !is_whole {
        let above = (((frame.top - frame.part.y0) * scale).max(0.0) as usize).min(height as usize);
        let lines: Vec<bool> = rgba.chunks_exact(row).take(above).map(is_blank).collect();
        // From the first gap between lines, with a little of it.
        let gap = lines.iter().position(|blank| *blank).unwrap_or(0);
        let ink = lines[gap..].iter().position(|blank| !blank).map_or(above, |ink| gap + ink);
        let from = gap.max(ink.saturating_sub((GAP * scale) as usize));
        frame.part.y0 += from as f64 / scale;
        rgba = &rgba[from * row..];
        height -= from as u32;
        if height > most {
            height = most;
            let lines: Vec<bool> = rgba.chunks_exact(row).take(most as usize).rev().map(is_blank).collect();
            let mut gaps = lines.chunk_by(|a, b| a == b).scan(0, |at, run| {
                let start = std::mem::replace(at, *at + run.len());
                Some((start, run[0] && (start == 0 || run.len() as f64 >= LEADING * scale)))
            });
            let last = gaps.find(|(_, is_gap)| *is_gap).map(|(start, _)| start);
            match last.filter(|last| (*last as f64) < TAIL * scale) {
                Some(last) => height -= last as u32,
                None => frame.is_cut = true,
            }
        }
    }
    let kept = &rgba[..row * height as usize];
    let blank = kept.chunks_exact(row).rev().take_while(|line| is_blank(line)).count() as u32;
    let kept = if is_whole { height } else { height - blank + (BELOW * scale) as u32 };
    let kept = kept.max((LEAST * scale) as u32).min(height);
    let across = width.div_ceil(TILE) as usize;
    let tiles = tiles::cut(&rgba[..row * kept as usize], width, kept).into_iter().enumerate();
    let tiles = tiles.map(|(index, pixels)| {
        (((index % across) as u32, (index / across) as u32), (brush(pixels, TILE, TILE), next_key()))
    });
    frame.part.y1 = frame.part.y0 + f64::from(kept) / scale;
    let size = Size::new(f64::from(width), f64::from(kept)) / piece.device;
    Crop { frame, size, tiles: tiles.collect() }
}

fn draw<'a>(document: &'a Document, cache: &RenderCache<'a>, wish: &Wish) -> Picture {
    let (left, top) = (wish.columns.start * TILE, wish.rows.start * TILE);
    let (right, bottom) = ((wish.columns.end * TILE).min(wish.width), (wish.rows.end * TILE).min(wish.height));
    let (width, height) = (right - left, bottom - top);
    let corner = (f64::from(left), f64::from(top));
    let pixels = render(document, cache, (wish.page, wish.scale), corner, (width, height));
    let across = wish.columns.len();
    let tiles = tiles::cut(pixels.data_as_u8_slice(), width, height).into_iter().enumerate();
    let tiles = tiles.map(|(index, pixels)| {
        let place = (wish.columns.start + (index % across) as u32, wish.rows.start + (index / across) as u32);
        (place, (brush(pixels, TILE, TILE), next_key()))
    });
    wish.picture(tiles.collect())
}

/// What the renderer knows a tile by.
fn next_key() -> [u8; 8] {
    static KEYS: AtomicU64 = AtomicU64::new(1);
    KEYS.fetch_add(1, Ordering::Relaxed).to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::super::document::tests::linked;
    use super::super::placement::{Fit, Layout, Spot};
    use super::*;

    const PANE: Size = Size::new(900.0, 700.0);

    fn placed(zoom: f64) -> Placement {
        Placement::of(&[(612.0, 792.0); 90], Fit::Zoom(zoom), Layout::Continuous, PANE, 1.0)
    }

    fn scene(placement: &Placement, page: usize) -> Scene<'_> {
        let view = Rect::from_origin_size(placement.offset(Spot { page, x: 306.0, y: 200.0 }), PANE);
        Scene { placement, view, device: 1.0, is_resting: true, is_moving_up: false }
    }

    fn pictures() -> Pictures {
        let (jobs, _) = mpsc::channel();
        let (wanted, has_piece) = (RefCell::default(), Cell::new(false));
        Pictures { pages: RefCell::default(), busy: RefCell::default(), wanted, has_piece, jobs }
    }

    fn made(wish: &Wish) -> Picture {
        let tile = || (brush(vec![0; 4], 1, 1), [0; 8]);
        let places = wish.columns.clone().flat_map(|column| wish.rows.clone().map(move |row| (column, row)));
        wish.picture(places.map(|place| (place, tile())).collect())
    }

    /// Do all that is wished for, and return the pages in the order they came.
    fn draw_all(pictures: &Pictures, scene: &Scene) -> Vec<usize> {
        let mut order = Vec::new();
        while let Some(wish) = pictures.next(scene, false) {
            pictures.add(wish.page, made(&wish));
            order.push(wish.page);
            assert!(order.len() < 100, "it never ends: {order:?}");
        }
        order
    }

    #[test]
    fn pages_in_view_come_first_and_then_the_way_ahead() {
        let placement = placed(1.0);
        let pictures = pictures();
        assert_eq!(draw_all(&pictures, &scene(&placement, 40)), [40, 41, 39]);
        let up = Scene { is_moving_up: true, ..scene(&placement, 40) };
        assert!(draw_all(&pictures, &up).is_empty());
    }

    #[test]
    fn a_large_page_is_drawn_sharp_only_where_it_is_seen() {
        let placement = placed(5.0);
        let pictures = pictures();
        let scene = scene(&placement, 40);
        draw_all(&pictures, &scene);
        assert!(!pictures.is_missing(&scene));
        let held = pictures.bytes();
        assert!(held < 40 << 20, "{held} bytes");
    }

    #[test]
    fn nothing_new_is_drawn_while_the_zoom_moves() {
        let pictures = pictures();
        let before = placed(1.0);
        draw_all(&pictures, &scene(&before, 40));
        let after = placed(1.2);
        let moving = Scene { is_resting: false, ..scene(&after, 40) };
        assert_eq!(pictures.next(&moving, false), None);
        assert_eq!(pictures.next(&scene(&after, 40), false).map(|wish| wish.page), Some(40));
    }

    #[test]
    fn what_is_held_does_not_grow_with_the_paper() {
        for zoom in [0.5, 1.5, 2.0, 5.0] {
            let placement = placed(zoom);
            let pictures = pictures();
            for page in (0..90).chain((0..90).rev()) {
                let scene = scene(&placement, page);
                draw_all(&pictures, &scene);
                pictures.trim(&scene);
                assert!(!pictures.is_missing(&scene));
                assert!(pictures.bytes() <= BUDGET + (40 << 20), "zoom {zoom} page {page}: {}", pictures.bytes());
            }
        }
    }

    /// Whoever hurries over links waits for the last of them only.
    #[test]
    fn one_piece_is_drawn_at_a_time_and_the_last_wanted_is_next() {
        let (jobs, asked) = mpsc::channel();
        let pictures = Pictures { jobs, ..pictures() };
        let want = |page: usize| {
            let target = super::super::Target { page, x: None, y: Some(100.0) };
            pictures.want_piece(Place::Target(target), Size::new(500.0, 200.0), 1.0, || |_| {});
        };
        let pages = || {
            let jobs = asked.try_iter().map(|job| match job {
                Job::Piece(piece) => piece.place.page(),
                Job::Page { .. } => panic!("no page was asked for"),
            });
            jobs.collect::<Vec<_>>()
        };
        want(1);
        assert!(pictures.send_piece() && !pictures.send_piece());
        want(2);
        want(3);
        assert!(!pictures.send_piece(), "one is being drawn");
        assert_eq!(pages(), [1]);
        pictures.piece_is_done();
        assert!(pictures.send_piece() && !pictures.send_piece());
        assert_eq!(pages(), [3]);
    }

    /// The part of a page and the whole of it show the same thing.
    #[test]
    fn a_part_is_a_piece_of_the_whole() {
        let document = Document::open(linked()).unwrap();
        let cache = RenderCache::new();
        let whole = Wish::whole(0, Size::new(612.0, 792.0), 2.0);
        let part = Wish { is_whole: false, columns: 0..2, rows: 0..1, ..whole.clone() };
        let (whole, part) = (draw(&document, &cache, &whole), draw(&document, &cache, &part));
        assert_eq!((whole.tiles.len(), part.tiles.len()), (12, 2));
        for (place, (image, _)) in &part.tiles {
            assert_eq!(image.image.data.data(), whole.tiles[place].0.image.data.data());
        }
        let has_ink =
            |tile: &Tile| tile.0.image.data.data().chunks_exact(4).any(|pixel| pixel[0] < 90 && pixel[3] == 255);
        assert!(has_ink(&whole.tiles[&(0, 0)]) && !has_ink(&whole.tiles[&(2, 3)]));
    }
}
