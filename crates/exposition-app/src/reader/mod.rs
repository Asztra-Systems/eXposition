//! Reading a paper: moving about in it, following its links and finding things.
//!
//! One reader serves the manuscript and every other PDF. What only the
//! manuscript can do, such as showing the source of a passage, it is told by
//! its `Host`.
//!
//! The place of the reader is a point on a page, not a scroll position. A change
//! of size, zoom or layout, and even another build, therefore leaves it alone.

mod anchor;
mod bar;
pub mod document;
mod drawing;
mod find;
mod history;
mod links;
mod margin;
pub mod marks;
mod peek;
mod placement;
pub mod reference;
mod text;
mod view;
mod views;

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use exposition_workspace::tex::{PagePoint, PageRect, PageSpan};
use floem::ViewId;
use floem::kurbo::{Point, Rect, Size, Vec2};
use floem::prelude::*;
use floem::reactive::Trigger;
use serde::{Deserialize, Serialize};

use self::bar::Contents;
pub use self::bar::controls;
pub use self::document::Document;
#[cfg(test)]
pub use self::document::tests::pdf_from;
pub use self::drawing::Crop;
use self::drawing::{Picture, Pictures, Scene};
use self::find::Find;
use self::history::History;
pub use self::links::Target;
pub use self::marks::Keep;
use self::marks::Marks;
use self::peek::Peek;
pub use self::peek::{Place as Sight, piece};
pub use self::placement::{Fit, Layout, Spot};
use self::placement::{MARGIN, Placement};
use self::text::Phrase;
pub use self::view::{full_view, view};
pub use self::views::{Views, is_same};
use crate::glow::Glow;

/// How far below the top of the view a link's place comes to lie.
const LANDING: f64 = 0.12;
/// How quickly a glide gets to its end: about two thirds of what is left.
const GLIDE: f64 = 0.045;
/// How long the zoom has to rest before pages are drawn at the new size.
const REST: Duration = Duration::from_millis(120);
/// How far to scroll past the end of a page to turn it.
const TURN: f64 = 60.0;

/// Where the reader is and how they look at it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub spot: Spot,
    pub fit: Fit,
    pub layout: Layout,
    /// The page that was asked for, among several in view.
    pub aimed: usize,
    /// Zoom and layout in full screen are not those of the pane.
    #[serde(skip)]
    pub is_full: bool,
}

/// Something on the pages that is asked about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointed {
    /// What a link leads to, and where the link itself is.
    Link {
        target: Target,
        page: usize,
        x: f64,
        y: f64,
    },
    Text {
        page: usize,
        x: f64,
        y: f64,
    },
    Passage(PageSpan),
    /// Something that was marked, by its number.
    Mark(i64),
}

/// What the owner of a reader adds to it.
pub trait Host {
    /// A double-click on text. Returns whether that meant something here.
    /// Otherwise it selects the word. The document is the one that was looked at,
    /// which may have been followed by another meanwhile.
    fn double_click(&self, _document: &Document, _page: usize, _x: f64, _y: f64) -> bool {
        false
    }

    /// Whether a double-click shows where a passage comes from.
    fn reveals(&self) -> bool {
        false
    }

    /// Look for what refers to something on the pages. Only asked of who reveals
    /// where a passage comes from.
    fn find_references(&self, _document: &Document, _pointed: &Pointed) {}

    /// Whether something on the pages cites a paper, as far as its source tells.
    fn is_citation(&self, _document: &Document, _pointed: &Pointed) -> bool {
        false
    }

    /// Open the paper that is cited there.
    fn open_cited(&self, _document: &Document, _pointed: &Pointed) {}

    /// Whether there is a way back or forward out of these pages. It is asked where
    /// their own ends.
    fn can_leave(&self, _forward: bool) -> bool {
        false
    }

    fn leave(&self, _forward: bool) {}

    /// Say what can be done with what is at a point of the window.
    fn open_menu(&self, _pointed: Option<Pointed>, _at: Point) {}

    /// The reader selected something.
    fn selected(&self) {}

    /// Where a place of one version is in the next, if it is still there.
    fn carry(&self, _from: &Document, _to: &Document, _spot: Spot) -> Option<Spot> {
        None
    }

    fn carry_span(&self, _from: &Document, _to: &Document, _span: PageSpan) -> Option<PageSpan> {
        None
    }

    /// Another version is on screen now.
    fn shown(&self) {}
}

struct Plain;
impl Host for Plain {}

/// What the readers of a window have in common.
#[derive(Clone)]
pub struct Desk {
    pub views: Rc<Views>,
    /// The reader that fills the screen.
    pub stage: RwSignal<Option<Rc<Reader>>>,
}

/// A document on screen.
pub struct Shown {
    pub document: Arc<Document>,
    pictures: Pictures,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Panel {
    /// Zoom and layout.
    Menu,
    Contents,
    /// What is marked in it.
    Marks,
}

/// A movement that is under way.
struct Glide {
    at: Point,
    to: Point,
    then: Instant,
}

/// How the reader was before it filled the screen.
#[derive(Clone, Copy)]
struct Docked {
    fit: Fit,
    layout: Layout,
}

/// A link that was just followed, which the second click of a double-click
/// should not take for text of the new place.
struct Followed {
    when: Instant,
    /// The pages the link was in. New ones can come before the second click.
    document: Weak<Document>,
    page: usize,
    at: Point,
    /// Whether the view moved.
    has_left: bool,
}

/// Where the last press was. New pages can come between the two of a double-click,
/// and the first is the one that was aimed.
struct Pressed {
    when: Instant,
    document: Arc<Document>,
    page: usize,
    at: Point,
}

/// A page, the words on it, and who hears whether they are there.
struct Promise {
    page: usize,
    words: Option<String>,
    /// The version that is shown and is no longer the file. It waits for the next one.
    outdated: Option<String>,
    told: Rc<dyn Fn(bool)>,
}

pub struct Reader {
    pub scope: Scope,
    desk: Desk,
    path: PathBuf,
    host: RefCell<Rc<dyn Host>>,
    touched: Cell<u64>,

    pub shown: RwSignal<Option<Rc<Shown>>>,
    fit: RwSignal<Fit>,
    layout: RwSignal<Layout>,
    /// The size of the view.
    pane: RwSignal<Size>,
    device: RwSignal<f64>,
    placement: Memo<Rc<Placement>>,
    spot: RwSignal<Spot>,
    aimed: RwSignal<usize>,
    /// The page that is being read.
    page: Memo<usize>,

    history: RwSignal<History<Place>>,
    pub find: Find,
    find_asked: Trigger,
    /// Whether the page number is to be typed.
    page_asked: RwSignal<bool>,
    pub panel: RwSignal<Option<Panel>>,
    contents: Contents,
    /// Where a link leads.
    peek: Peek,
    /// What is marked, in a paper that is not one's own.
    marks: OnceCell<Rc<Marks>>,

    pub(crate) selection: RwSignal<Option<PageSpan>>,
    glow: Glow<PageSpan>,
    /// The place of a followed link, until its page can be read.
    target: Cell<Option<Target>>,
    followed: RefCell<Option<Followed>>,
    pressed: RefCell<Option<Pressed>>,
    /// The field in which a page number, a zoom or a phrase is being typed.
    typing: RwSignal<Option<ViewId>>,

    glide: RefCell<Option<Glide>>,
    /// What was scrolled past the end of a page, and when.
    pushed: Cell<(f64, Option<Instant>)>,
    turned: Cell<Option<Instant>>,
    moving_up: Cell<bool>,

    /// Whether anybody can see this reader.
    pub visible: RwSignal<bool>,
    resting: RwSignal<bool>,
    unrest: Cell<u64>,
    /// Counts the documents that were to be shown. A late one is dropped.
    turn: Cell<u64>,
    /// Asks for another frame.
    frame: RwSignal<u64>,
    painted: RefCell<Vec<[u8; 8]>>,

    docked: Cell<Option<Docked>>,
    docked_pane: Cell<Size>,
    docked_view: Cell<Option<ViewId>>,
    full_view: Cell<Option<ViewId>>,
    saving: Cell<u64>,
    /// Where to begin in the first document.
    start: Cell<Option<Place>>,
    /// Where to go on once this version is shown.
    resume: RefCell<Option<(String, Place)>>,
    /// The page and the words that an answer named, until they can be shown.
    promised: RefCell<Option<Promise>>,
}

impl Reader {
    pub fn new(scope: Scope, desk: Desk, path: PathBuf) -> Rc<Self> {
        let shown = scope.create_rw_signal(None::<Rc<Shown>>);
        let fit = scope.create_rw_signal(Fit::Width);
        let layout = scope.create_rw_signal(Layout::Continuous);
        let pane = scope.create_rw_signal(Size::ZERO);
        let device = scope.create_rw_signal(1.0);
        let spot = scope.create_rw_signal(Spot::default());
        let aimed = scope.create_rw_signal(0);
        let placement = scope.create_memo(move |_| {
            let of = |shown: &Rc<Shown>| {
                Placement::of(&shown.document.sizes, fit.get(), layout.get(), pane.get(), device.get())
            };
            Rc::new(shown.with(|shown| shown.as_ref().map(of)).unwrap_or_default())
        });
        let page = scope.create_memo(move |_| {
            let (placement, spot) = (placement.get(), spot.get());
            let view = Rect::from_origin_size(placement.offset(spot), placement.pane());
            main_page(&placement, view, aimed.get())
        });
        let panel = scope.create_rw_signal(None);
        let contents = Contents::new(scope, shown, panel, placement, spot);
        let reader = Rc::new(Self {
            scope,
            desk,
            path,
            host: RefCell::new(Rc::new(Plain)),
            touched: Cell::new(0),
            shown,
            fit,
            layout,
            pane,
            device,
            placement,
            spot,
            aimed,
            page,
            history: scope.create_rw_signal(History::default()),
            find: Find::new(scope),
            find_asked: scope.create_trigger(),
            page_asked: scope.create_rw_signal(false),
            panel,
            contents,
            peek: Peek::new(scope),
            marks: OnceCell::new(),
            selection: scope.create_rw_signal(None),
            glow: Glow::new(scope),
            target: Cell::new(None),
            followed: RefCell::default(),
            pressed: RefCell::default(),
            typing: scope.create_rw_signal(None),
            glide: RefCell::default(),
            pushed: Cell::default(),
            turned: Cell::new(None),
            moving_up: Cell::new(false),
            visible: scope.create_rw_signal(true),
            resting: scope.create_rw_signal(true),
            unrest: Cell::new(0),
            turn: Cell::new(0),
            frame: scope.create_rw_signal(0),
            painted: RefCell::default(),
            docked: Cell::new(None),
            docked_pane: Cell::new(Size::ZERO),
            docked_view: Cell::new(None),
            full_view: Cell::new(None),
            saving: Cell::new(0),
            start: Cell::new(None),
            resume: RefCell::default(),
            promised: RefCell::default(),
        });
        let this = Rc::downgrade(&reader);
        scope.create_effect(move |_| {
            placement.track();
            spot.track();
            device.track();
            let Some(this) = this.upgrade() else { return };
            this.visible.track();
            this.resting.track();
            this.desk.stage.track();
            Effect::untrack(|| this.draw());
        });
        let this = Rc::downgrade(&reader);
        scope.create_effect(move |_| {
            spot.track();
            fit.track();
            layout.track();
            if let Some(this) = this.upgrade() {
                Effect::untrack(|| this.save_soon());
            }
        });
        // What is shown about a link belongs to the pages as they lie there.
        let this = Rc::downgrade(&reader);
        scope.create_effect(move |_| {
            let Some(this) = this.upgrade() else { return };
            placement.track();
            spot.track();
            shown.track();
            panel.track();
            this.visible.track();
            this.selection.track();
            this.find.is_open.track();
            this.desk.stage.track();
            Effect::untrack(|| this.close_peek());
        });
        let this = Rc::downgrade(&reader);
        scope.create_effect(move |_| {
            placement.track();
            shown.track();
            if let Some(this) = this.upgrade() {
                Effect::untrack(|| this.keep_promise());
            }
        });
        reader
    }

    pub fn set_host(&self, host: Rc<dyn Host>) {
        self.host.replace(host);
    }

    fn host(&self) -> Rc<dyn Host> {
        self.host.borrow().clone()
    }

    pub fn is_full(&self) -> bool {
        self.docked.get().is_some()
    }

    // Documents

    /// Draw the part of a document that will be seen, then show it.
    pub fn bring(self: &Rc<Self>, document: Arc<Document>) {
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let pictures = Pictures::new(&document);
        self.prepare(&Rc::new(Shown { document, pictures }), turn);
    }

    /// Let go of the document, and of whom it is read for. What is still under way
    /// for it is dropped.
    pub fn close(&self) {
        self.save_place();
        // The host has this reader too.
        self.set_host(Rc::new(Plain));
        self.turn.set(self.turn.get() + 1);
        self.saving.set(self.saving.get() + 1);
        self.glide.replace(None);
        self.stop_search();
        self.shown.set(None);
    }

    fn prepare(self: &Rc<Self>, shown: &Rc<Shown>, turn: u64) {
        let place = self.place_in(&shown.document);
        let (pane, device) = (self.pane.get_untracked(), self.device.get_untracked());
        let placement = Placement::of(&shown.document.sizes, place.fit, place.layout, pane, device);
        let view = Rect::from_origin_size(placement.offset(place.spot), pane);
        let scene = Scene { placement: &placement, view, device, is_resting: true, is_moving_up: false };
        if pane.is_zero_area() || !self.is_seen() || !shown.pictures.is_missing(&scene) {
            return self.show(shown.clone(), place);
        }
        shown.pictures.draw_missing(&scene, true, || self.when_drawn(shown, turn));
    }

    /// What a worker calls with a picture.
    fn when_drawn(
        self: &Rc<Self>,
        shown: &Rc<Shown>,
        turn: u64,
    ) -> impl FnOnce(usize, Picture) + Send + 'static + use<> {
        let (this, shown) = (self.clone(), shown.clone());
        let send = self.scope.create_sender(move |(page, picture)| {
            shown.pictures.add(page, picture);
            if this.shown.with_untracked(|now| now.as_ref().is_some_and(|now| Rc::ptr_eq(now, &shown))) {
                this.repaint();
                this.point_out_target();
                this.draw();
            } else if this.turn.get() == turn {
                this.prepare(&shown, turn);
            }
        });
        move |page, picture| send((page, picture))
    }

    /// Where the reader will be in a document that is not shown yet.
    fn place_in(&self, document: &Document) -> Place {
        let last = document.sizes.len().saturating_sub(1);
        let resumed = self.resume.borrow().clone().filter(|(version, _)| *version == document.fingerprint);
        if let Some((_, place)) = resumed {
            return Place { is_full: self.is_full(), ..place };
        }
        if let Some(old) = self.shown.get_untracked() {
            let here = self.place();
            let spot = self.host().carry(&old.document, document, here.spot);
            let same = Spot { page: here.spot.page.min(last), ..here.spot };
            return Place { spot: spot.unwrap_or(same), aimed: here.aimed.min(last), ..here };
        }
        if let Some(start) = self.start.get() {
            let page = start.spot.page.min(last);
            return Place { spot: Spot { page, ..start.spot }, aimed: start.aimed.min(last), ..start };
        }
        let middle = document.sizes.first().map_or(0.0, |size| size.0 / 2.0);
        let start = Place { spot: Spot { page: 0, x: middle, y: -MARGIN }, aimed: 0, ..self.place() };
        match self.desk.views.find(&self.path) {
            Some(left) if left.fingerprint == document.fingerprint && left.place.spot.page <= last => left.place,
            // The paper being written goes on where it was read, though something in
            // it has changed since. Another PDF of the same name begins at its start.
            Some(left) if document.build().is_some() => {
                let page = left.place.spot.page.min(last);
                Place { spot: Spot { page, ..left.place.spot }, aimed: page, ..left.place }
            }
            Some(left) => Place { fit: left.place.fit, layout: left.place.layout, ..start },
            None => start,
        }
    }

    fn show(self: &Rc<Self>, shown: Rc<Shown>, place: Place) {
        self.resume.take();
        // Pictures that are still to come belong to what is shown.
        self.turn.set(self.turn.get() + 1);
        let host = self.host();
        let old = self.shown.get_untracked();
        let document = shown.document.clone();
        let selection = old.as_ref().zip(self.selection.get_untracked());
        let selection = selection.and_then(|(old, span)| host.carry_span(&old.document, &document, span));
        self.glide.replace(None);
        self.target.set(None);
        Effect::batch(|| {
            self.selection.set(selection);
            self.glow.clear();
            if let Some(old) = &old {
                let carried = |place: &Place| {
                    let spot = host.carry(&old.document, &document, place.spot)?;
                    Some(Place { spot, aimed: spot.page, ..*place })
                };
                self.history.update(|history| history.carry_over(carried));
            }
            self.shown.set(Some(shown));
            self.set_view(place);
        });
        self.repaint();
        if old.is_some() {
            self.search_again(false);
        }
        host.shown();
    }

    /// Point out passages for a moment.
    pub fn point_out(&self, spans: Vec<PageSpan>) {
        self.glow.show(spans);
    }

    // Drawing

    /// Whether this reader's own view is on screen, or its full one.
    fn is_seen(&self) -> bool {
        self.is_full() || self.visible.get_untracked() && self.desk.stage.with_untracked(Option::is_none)
    }

    fn draw(self: &Rc<Self>) {
        let Some(shown) = self.shown.get_untracked() else { return };
        let placement = self.placement.get_untracked();
        let pane = placement.pane();
        if pane.is_zero_area() || placement.pages.len() != shown.document.sizes.len() {
            return;
        }
        let scene = Scene {
            placement: &placement,
            view: Rect::from_origin_size(self.offset(), pane),
            device: self.device.get_untracked(),
            is_resting: self.resting.get_untracked(),
            is_moving_up: self.moving_up.get(),
        };
        if !self.is_seen() {
            return shown.pictures.keep_view(&scene);
        }
        shown.pictures.trim(&scene);
        shown.pictures.draw_missing(&scene, false, || self.when_drawn(&shown, self.turn.get()));
    }

    fn repaint(&self) {
        self.frame.update(|frame| *frame += 1);
    }

    /// Wait with drawing until the size stays the same for a moment.
    fn wait_for_rest(self: &Rc<Self>) {
        let count = self.unrest.get() + 1;
        self.unrest.set(count);
        self.resting.set(false);
        let this = self.clone();
        Timer::after(REST, move || {
            if this.unrest.get() == count {
                this.resting.set(true);
            }
        });
    }

    /// The view has a new size.
    fn resize(self: &Rc<Self>, pane: Size, device: f64) {
        if device > 0.0 && device != self.device.get_untracked() {
            self.device.set(device);
        }
        if pane.is_zero_area() || pane == self.pane.get_untracked() {
            return;
        }
        let scale = self.placement.with_untracked(|placement| placement.scale);
        self.glide.replace(None);
        self.pane.set(pane);
        if scale > 0.0 && self.placement.with_untracked(|placement| placement.scale) != scale {
            self.wait_for_rest();
        }
    }

    // Moving

    /// The part of the sheet at the upper left of the view, on a whole pixel.
    fn offset(&self) -> Point {
        let (placement, spot, device) = (self.placement.get(), self.spot.get(), self.device.get());
        let at = placement.offset(spot);
        Point::new((at.x * device).round() / device, (at.y * device).round() / device)
    }

    fn view_rect(&self) -> Rect {
        Rect::from_origin_size(self.offset(), self.placement.with(|placement| placement.pane()))
    }

    /// Where the view will be once it has stopped.
    fn goal(&self) -> Point {
        let glide = self.glide.borrow().as_ref().map(|glide| glide.to);
        glide.unwrap_or_else(|| self.placement.get_untracked().offset(self.spot.get_untracked()))
    }

    /// Show another part of the pages that are in view.
    fn move_to(&self, to: Point) {
        let (placement, spot) = (self.placement.get_untracked(), self.spot.get_untracked());
        if placement.is_empty() {
            return;
        }
        let to = placement.within(to, spot.page);
        self.moving_up.set(to.y < placement.offset(spot).y);
        self.spot.set(placement.spot(to, Some(placement.companions(spot.page))));
    }

    /// Move with the view when something above it grows or goes.
    pub fn shift(&self, by: f64) {
        self.stop();
        self.move_to(self.goal() + Vec2::new(0.0, by));
    }

    fn glide_to(self: &Rc<Self>, to: Point) {
        let (placement, spot) = (self.placement.get_untracked(), self.spot.get_untracked());
        let to = placement.within(to, spot.page);
        let mut glide = self.glide.borrow_mut();
        if let Some(glide) = &mut *glide {
            glide.to = to;
            return;
        }
        *glide = Some(Glide { at: placement.offset(spot), to, then: self.now() });
        drop(glide);
        let this = self.clone();
        Timer::next_frame(move || this.glide_on());
    }

    fn glide_on(self: &Rc<Self>) {
        let now = self.now();
        let at = {
            let mut glide = self.glide.borrow_mut();
            let Some(moving) = &mut *glide else { return };
            let passed = now.saturating_duration_since(moving.then).as_secs_f64().clamp(0.001, 0.05);
            moving.then = now;
            let left = moving.to - moving.at;
            if left.hypot() < 0.6 {
                let to = moving.to;
                *glide = None;
                to
            } else {
                moving.at += left * (1.0 - (-passed / GLIDE).exp());
                moving.at
            }
        };
        self.move_to(at);
        if self.glide.borrow().is_some() {
            let this = self.clone();
            Timer::next_frame(move || this.glide_on());
        }
    }

    /// The window's clock, which a test can move.
    fn now(&self) -> Instant {
        self.canvas().map_or_else(Instant::now, |view| view.now())
    }

    /// Stop where a glide has got to.
    fn stop(&self) {
        self.glide.replace(None);
    }

    /// Scroll as a wheel or a touchpad says. The latter is followed as it is,
    /// a wheel's steps are smoothed.
    fn wheel(self: &Rc<Self>, by: Vec2, is_precise: bool) {
        let (placement, spot) = (self.placement.get_untracked(), self.spot.get_untracked());
        let goal = self.goal();
        let to = placement.within(goal + by, spot.page);
        let is_upright = by.y.abs() > by.x.abs();
        if self.layout.get_untracked().is_paged() && is_upright && (to.y - goal.y).abs() < 0.5 {
            return self.push(by.y, is_precise);
        }
        self.pushed.set((0.0, None));
        if is_precise {
            self.stop();
            self.move_to(to);
        } else {
            self.glide_to(to);
        }
    }

    /// Scrolling on at the end of a page turns it. A touchpad keeps on sending
    /// for a while, and must not turn several.
    fn push(self: &Rc<Self>, by: f64, is_precise: bool) {
        let now = self.now();
        let is_recent = |when: Option<Instant>, within| {
            when.is_some_and(|when| now.saturating_duration_since(when) < Duration::from_millis(within))
        };
        if is_precise && is_recent(self.turned.get(), 350) {
            return self.turned.set(Some(now));
        }
        let (before, when) = self.pushed.get();
        let pushed = if before * by > 0.0 && is_recent(when, 300) { before + by } else { by };
        self.pushed.set((pushed, Some(now)));
        if pushed.abs() >= TURN {
            self.pushed.set((0.0, None));
            self.turned.set(Some(now));
            self.turn_page(pushed > 0.0);
        }
    }

    /// Go to the next page or pair of pages, or to the end of the one before.
    fn turn_page(self: &Rc<Self>, forward: bool) -> bool {
        let (placement, spot) = (self.placement.get_untracked(), self.spot.get_untracked());
        let shown = placement.companions(spot.page);
        let page = if forward { Some(shown.end) } else { shown.start.checked_sub(1) };
        let Some(page) = page.filter(|page| *page < placement.pages.len()) else { return false };
        self.stop();
        let y = if forward { placement.pages[page].y0 - 1e6 } else { placement.pages[page].y1 + 1e6 };
        self.arrive(Point::new(self.goal().x, y), page);
        true
    }

    /// Show `page` with this offset, or the nearest there is.
    fn arrive(&self, offset: Point, page: usize) {
        let placement = self.placement.get_untracked();
        let offset = placement.within(offset, page);
        self.moving_up.set(offset.y < self.offset().y);
        Effect::batch(|| {
            self.aimed.set(page);
            self.spot.set(placement.spot(offset, Some(placement.companions(page))));
        });
    }

    /// Scroll by most of the view, or turn the page at its end.
    fn page_by(self: &Rc<Self>, forward: bool) {
        let (placement, goal) = (self.placement.get_untracked(), self.goal());
        let step = (placement.pane().height * 0.9).max(40.0) * if forward { 1.0 } else { -1.0 };
        let to = placement.within(goal + Vec2::new(0.0, step), self.spot.get_untracked().page);
        if self.layout.get_untracked().is_paged() && (to.y - goal.y).abs() < 2.0 {
            self.turn_page(forward);
        } else {
            self.glide_to(to);
        }
    }

    // Zoom and layout

    fn placement_with(&self, fit: Fit, layout: Layout) -> Option<Placement> {
        let shown = self.shown.get_untracked()?;
        let (pane, device) = (self.pane.get_untracked(), self.device.get_untracked());
        Some(Placement::of(&shown.document.sizes, fit, layout, pane, device))
    }

    /// Change the zoom and leave what is at a point of the view where it is.
    fn zoom_at(&self, fit: Fit, anchor: Point) {
        let Some(after) = self.placement_with(fit, self.layout.get_untracked()) else { return self.fit.set(fit) };
        let before = self.placement.get_untracked();
        self.stop();
        // Not the offset on screen: many small steps would add up its rounding.
        let offset = before.offset(self.spot.get_untracked());
        let Some((page, x, y)) = before.to_page(offset + anchor.to_vec2()) else { return };
        let to = after.within(after.on_sheet(page, x, y) - anchor.to_vec2(), page);
        let spot = after.spot(to, Some(after.companions(page)));
        Effect::batch(|| {
            self.fit.set(fit);
            self.spot.set(spot);
        });
    }

    /// Change the zoom by keyboard or button: what is being looked at stays,
    /// which is the active match if it is in view.
    pub fn set_fit(&self, fit: Fit) {
        let view = self.view_rect();
        let active = self.find.active.get_untracked().or(self.selection.get_untracked());
        let rect = active.and_then(|span| self.rects_of(&span, span.start.page).first().copied());
        let at = rect.map(|rect| rect.center()).filter(|at| view.contains(*at)).unwrap_or(view.center());
        self.zoom_at(fit, at - view.origin().to_vec2());
    }

    pub fn zoom_step(&self, up: bool) {
        let (now, zoom) = self.placement.with_untracked(|placement| (placement.zoom(), placement.next_zoom(up)));
        // A poster that fits the view may be smaller than the least step.
        if zoom != now {
            self.set_fit(Fit::Zoom(zoom));
        }
    }

    /// Zoom by a factor around the pointer.
    fn zoom_by(self: &Rc<Self>, factor: f64, at: Point) {
        let now = self.placement.with_untracked(|placement| placement.zoom());
        if factor < 1.0 && now <= placement::LEAST_ZOOM {
            return;
        }
        self.wait_for_rest();
        self.zoom_at(Fit::Zoom((now * factor).clamp(placement::LEAST_ZOOM, placement::MOST_ZOOM)), at);
    }

    /// Arrange the pages otherwise. The page being read stays in view.
    pub fn set_layout(&self, layout: Layout) {
        let (page, spot) = (self.page.get_untracked(), self.spot.get_untracked());
        let Some(after) = self.placement_with(self.fit.get_untracked(), layout) else { return self.layout.set(layout) };
        self.stop();
        let y = if spot.page == page { spot.y } else { -MARGIN / after.scale };
        let to = after.offset(Spot { page, x: spot.x, y });
        let spot = after.spot(to, Some(after.companions(page)));
        Effect::batch(|| {
            self.layout.set(layout);
            self.aimed.set(page);
            self.spot.set(spot);
        });
    }

    // Jumps

    pub fn place(&self) -> Place {
        Place {
            spot: self.spot.get_untracked(),
            fit: self.fit.get_untracked(),
            layout: self.layout.get_untracked(),
            aimed: self.page.get_untracked(),
            is_full: self.is_full(),
        }
    }

    fn set_view(&self, place: Place) {
        Effect::batch(|| {
            if place.is_full == self.is_full() {
                self.fit.set(place.fit);
                self.layout.set(place.layout);
            }
            self.aimed.set(place.aimed);
            self.spot.set(place.spot);
        });
    }

    /// Remember this place, since the reader is about to leave it.
    fn leave(&self) {
        self.stop();
        let here = self.place();
        self.history.update(|history| history.leave(here));
        self.find.has_left.set(false);
    }

    pub fn go_back(&self) {
        if self.history.with_untracked(History::can_go_back) {
            self.step(History::back);
        } else {
            self.host().leave(false);
        }
    }

    pub fn go_forward(&self) {
        if self.history.with_untracked(History::can_go_forward) {
            self.step(History::forward);
        } else {
            self.host().leave(true);
        }
    }

    pub fn can_go(&self, forward: bool) -> bool {
        let is_within =
            self.history.with(|history| if forward { history.can_go_forward() } else { history.can_go_back() });
        is_within || self.host().can_leave(forward)
    }

    /// Go on at this place of this version, now or once it is shown. In another version
    /// it means nothing.
    pub fn resume(&self, version: &str, place: Place) {
        let shown = self.shown.get_untracked();
        match shown.filter(|shown| shown.document.fingerprint == version) {
            Some(_) => {
                self.stop();
                self.set_view(place);
            }
            None => _ = self.resume.replace(Some((version.to_owned(), place))),
        }
    }

    /// Where the reader is, and in which version.
    pub fn whereabouts(&self) -> Option<(String, Place)> {
        Some((self.shown.get_untracked()?.document.fingerprint.clone(), self.place()))
    }

    fn step(&self, step: impl Fn(&mut History<Place>, Place) -> Option<Place>) {
        self.stop();
        let here = self.place();
        let place = self.history.try_update(|history| step(history, here)).flatten();
        if let Some(place) = place {
            self.find.has_left.set(false);
            self.target.set(None);
            self.glow.clear();
            self.set_view(place);
        }
    }

    /// Where the view has to be to show a place in the document.
    fn landing(&self, target: Target) -> Point {
        let placement = self.placement.get_untracked();
        let pane = placement.pane();
        let page = placement.pages[target.page];
        let top = page.y0 - MARGIN / 2.0;
        let y = target.y.map_or(top, |y| (page.y0 + y * placement.scale - LANDING * pane.height).max(top));
        // What was read from left to right stays so, unless the place is
        // outside of that.
        let x = page.x0 + self.spot.get_untracked().x * placement.scale - pane.width / 2.0;
        let mut to = placement.within(Point::new(x, y), target.page);
        if let Some(x) = target.x.map(|x| page.x0 + x * placement.scale)
            && !(to.x..to.x + 0.75 * pane.width).contains(&x)
        {
            to.x = x - 0.1 * pane.width;
        }
        placement.within(to, target.page)
    }

    /// Go to a place that a link or a bookmark names. Returns whether that is
    /// elsewhere, so that there is a way back.
    pub fn follow(self: &Rc<Self>, target: Target) -> bool {
        if target.page >= self.placement.with_untracked(|placement| placement.pages.len()) {
            return false;
        }
        let to = self.landing(target);
        let is_elsewhere = (to - self.offset()).hypot() >= 1.0;
        if is_elsewhere {
            self.leave();
            self.arrive(to, target.page);
        }
        self.glow.clear();
        self.target.set(Some(target));
        self.point_out_target();
        is_elsewhere
    }

    /// Show the line that a link led to as soon as its page is read.
    fn point_out_target(&self) {
        let (Some(target), Some(shown)) = (self.target.get(), self.shown.get_untracked()) else { return };
        if target.y.is_none() {
            return self.target.set(None);
        }
        if shown.document.is_loaded(target.page) {
            self.target.set(None);
            self.glow.show(shown.document.line_at(&target).into_iter().collect());
        }
    }

    /// Go to the top of a page. The first one is 0.
    /// The page that is being read, and whether anything on the pages is pointed at.
    #[cfg(test)]
    pub fn page_shown(&self) -> usize {
        self.page.get()
    }

    #[cfg(test)]
    pub fn is_pointing(&self) -> bool {
        !self.glow.marks().is_empty()
    }

    pub fn go_to_page(self: &Rc<Self>, page: usize) {
        self.follow(Target { page, x: None, y: None });
    }

    /// Go to the beginning or the end. Only a way worth going back is
    /// remembered.
    fn go_to_end(self: &Rc<Self>, is_end: bool) {
        let placement = self.placement.get_untracked();
        let Some(last) = placement.pages.len().checked_sub(1) else { return };
        let page = if is_end { last } else { 0 };
        let y = if is_end { 1e9 } else { -1e9 };
        let to = placement.within(Point::new(self.offset().x, y), page);
        if (to.y - self.offset().y).abs() > placement.pane().height {
            self.leave();
        }
        self.stop();
        self.arrive(to, page);
    }

    /// Bring a match into view. All matches of one search are one jump.
    fn reveal_match(self: &Rc<Self>, span: PageSpan) {
        let Some((to, page)) = self.way_to(span) else { return };
        if !self.find.has_left.get() {
            self.leave();
            self.find.has_left.set(true);
        }
        self.stop();
        self.arrive(to, page);
    }

    /// Bring a passage into view and point it out. The size of the pages and
    /// what has the keyboard stay as they are.
    pub fn reveal_passage(self: &Rc<Self>, span: PageSpan) {
        if let Some((to, page)) = self.way_to(span) {
            self.leave();
            self.stop();
            self.arrive(to, page);
        }
        self.point_out(vec![span]);
    }

    /// Go to a page and to the words on it, as soon as the pages are there. `told` hears
    /// whether the words are on it. What was promised before counts no more.
    /// If the file has these bytes by now, no other version of it is looked at.
    pub fn promise(
        self: &Rc<Self>,
        page: usize,
        words: Option<String>,
        now: Option<&str>,
        told: impl Fn(bool) + 'static,
    ) {
        let shown = self.shown.with_untracked(|shown| Some(shown.as_ref()?.document.fingerprint.clone()));
        let outdated = shown.filter(|shown| now.is_some_and(|now| now != shown));
        self.promised.replace(Some(Promise { page, words, outdated, told: Rc::new(told) }));
        self.keep_promise();
    }

    fn keep_promise(self: &Rc<Self>) {
        if self.promised.borrow().is_none() {
            return;
        }
        // A tab that was just opened gets its size and its pages later, and asks again then.
        let this = Rc::downgrade(self);
        Timer::next_frame(move || {
            let Some(this) = this.upgrade() else { return };
            let is_ready = this.placement.with_untracked(|one| !one.pane().is_zero_area() && !one.pages.is_empty());
            let Some(shown) = this.shown.get_untracked().filter(|_| is_ready) else { return };
            let document = shown.document.clone();
            let is_outdated = |one: &Promise| one.outdated.as_ref() == Some(&document.fingerprint);
            if this.promised.borrow().as_ref().is_some_and(is_outdated) {
                return;
            }
            let Some(Promise { page, words, told, .. }) = this.promised.take() else { return };
            if page >= document.sizes.len() {
                return told(false);
            }
            let phrase = words.as_deref().and_then(Phrase::of);
            let place = phrase.as_ref().and_then(|phrase| document.load(page).find(phrase).into_iter().next());
            let is_there = phrase.is_none() || place.is_some();
            match place {
                Some(slots) => {
                    let at = |slot| PagePoint { page, slot };
                    this.reveal_passage(PageSpan { start: at(slots.start), end: at(slots.end) });
                }
                None => this.go_to_page(page),
            }
            told(is_there);
        });
    }

    /// Where the view has to be to show a passage, unless it does.
    fn way_to(&self, span: PageSpan) -> Option<(Point, usize)> {
        let page = span.start.page;
        self.way_to_rect(self.rects_of(&span, page).first().copied()?, page)
    }

    /// The same for a place on the sheet.
    fn way_to_rect(&self, rect: Rect, page: usize) -> Option<(Point, usize)> {
        let placement = self.placement.get_untracked();
        let (view, pane) = (Rect::from_origin_size(self.goal(), placement.pane()), placement.pane());
        let comfortable = Rect::new(view.x0, view.y0 + 0.1 * pane.height, view.x1, view.y1 - 0.15 * pane.height);
        if comfortable.contains_rect(rect) {
            return None;
        }
        let x = placement.pages[page].x0 + self.spot.get_untracked().x * placement.scale - pane.width / 2.0;
        let mut to = placement.within(Point::new(x, rect.y0 - 0.35 * pane.height), page);
        if rect.x0 < to.x + 12.0 || rect.x1 > to.x + pane.width - 12.0 {
            to.x = rect.center().x - pane.width / 2.0;
        }
        Some((to, page))
    }

    /// The first text in view, where a search begins.
    fn top_of_view(&self) -> PagePoint {
        let spot = self.spot.get_untracked();
        let shown = self.shown.get_untracked();
        let view = shown.as_ref().and_then(|shown| shown.document.view(spot.page));
        let slot = view.and_then(|view| view.glyphs().iter().position(|glyph| glyph.bbox.y0 >= spot.y));
        match (view, slot) {
            (Some(_), None) => PagePoint { page: spot.page + 1, slot: 0 },
            (_, slot) => PagePoint { page: spot.page, slot: slot.unwrap_or(0) },
        }
    }

    // Text

    /// The lines of a passage on one page, as rectangles of the sheet.
    fn rects_of(&self, span: &PageSpan, page: usize) -> Vec<Rect> {
        let Some(shown) = self.shown.get_untracked() else { return Vec::new() };
        let placement = self.placement.get_untracked();
        let place = |r: PageRect| placement.rect_on_sheet(page, r.x0, r.y0, r.x1, r.y1);
        shown.document.span_rects(span, page).into_iter().map(place).collect()
    }

    /// The selected passage and the document it is in.
    pub fn selected(&self) -> Option<(Arc<Document>, PageSpan)> {
        let span = self.selection.get_untracked().filter(|span| !span.is_empty())?;
        Some((self.shown.get_untracked()?.document.clone(), span))
    }

    pub fn clear_selection(&self) {
        self.selection.set(None);
    }

    // Full screen

    /// Begin where another reader is.
    pub fn start_like(&self, other: &Self) {
        self.start.set(Some(Place { is_full: false, ..other.place() }));
    }

    /// Whether these pages may fill the screen. Those that are only looked at stay
    /// where it says what they are.
    pub fn can_be_full(&self) -> bool {
        !self.desk.views.is_nowhere()
    }

    pub fn enter_full(self: &Rc<Self>) {
        let is_taken = self.desk.stage.with_untracked(Option::is_some) || !self.can_be_full();
        if is_taken || self.is_full() || self.shown.with_untracked(Option::is_none) {
            return;
        }
        self.stop();
        self.save_place();
        self.docked.set(Some(Docked { fit: self.fit.get_untracked(), layout: self.layout.get_untracked() }));
        self.panel.set(None);
        // On a whole screen a page fits, and still can be read.
        if self.fit.get_untracked() == Fit::Width {
            self.fit.set(Fit::Page);
        }
        self.desk.stage.set(Some(self.clone()));
    }

    /// Return to the pane. The place in the paper stays the one reached.
    pub fn leave_full(self: &Rc<Self>) {
        let Some(docked) = self.docked.take() else { return };
        self.stop();
        self.full_view.set(None);
        Effect::batch(|| {
            self.panel.set(None);
            self.fit.set(docked.fit);
            self.layout.set(docked.layout);
            self.pane.set(self.docked_pane.get());
            self.desk.stage.set(None);
        });
        self.focus();
    }

    // Keyboard focus

    /// What has the keyboard while the pages have it.
    pub fn view(&self) -> Option<ViewId> {
        self.canvas()
    }

    fn canvas(&self) -> Option<ViewId> {
        if self.is_full() { self.full_view.get() } else { self.docked_view.get() }
    }

    /// Changes with everything that somebody does with the pages. Who waits for an
    /// answer about them does not want it any more then.
    pub fn attention(&self) -> u64 {
        self.touched.get()
    }

    fn touch(&self) {
        self.touched.set(self.touched.get() + 1);
    }

    /// Where a point of a page is in the window now.
    #[cfg(test)]
    pub fn in_window(&self, page: usize, x: f64, y: f64) -> Point {
        let corner = self.view().expect("it has a view").visual_rect().origin();
        corner + (self.placement.get_untracked().on_sheet(page, x, y) - self.offset())
    }

    /// Pixels of the screen for one of the layout.
    pub fn scale_of_screen(&self) -> f64 {
        self.device.get()
    }

    /// Show where the text at a place of a document comes from.
    pub fn show_source(&self, document: &Document, page: usize, x: f64, y: f64) {
        self.host().double_click(document, page, x, y);
    }

    /// Give the keyboard to the pages.
    pub fn focus(self: &Rc<Self>) {
        // A field that goes with its view does not say that it lost it.
        self.typing.set(None);
        self.page_asked.set(false);
        if let Some(view) = self.canvas() {
            view.request_focus();
        }
    }

    /// A press beside what can take the keyboard drops it. The pages get it then.
    pub fn keep_keyboard(self: &Rc<Self>) {
        let this = self.clone();
        Timer::next_frame(move || {
            if this.typing.get_untracked().is_none() && !crate::widgets::has_caret() {
                this.focus();
            }
        });
    }

    // Where the paper was left

    fn save_soon(self: &Rc<Self>) {
        let count = self.saving.get() + 1;
        self.saving.set(count);
        let this = self.clone();
        Timer::after(Duration::from_millis(800), move || {
            if this.saving.get() == count {
                this.save_place();
            }
        });
    }

    pub fn save_place(&self) {
        let Some(shown) = self.shown.get_untracked() else { return };
        if self.pane.get_untracked().is_zero_area() {
            return;
        }
        let mut place = self.place();
        if let Some(docked) = self.docked.get() {
            place = Place { fit: docked.fit, layout: docked.layout, ..place };
        }
        self.desk.views.save(&self.path, &shown.document.fingerprint, place);
    }
}

/// The page that takes up most of the view. Among equals it is the one that was
/// asked for, or else the first.
fn main_page(placement: &Placement, view: Rect, aimed: usize) -> usize {
    let shown = placement.in_view(view);
    let share = |page: usize| {
        let rect = placement.pages[page];
        let part = view.intersect(rect);
        if part.is_zero_area() { 0.0 } else { part.height() / rect.height().min(view.height()).max(1.0) }
    };
    let most = shown.clone().map(share).fold(0.0, f64::max);
    if shown.contains(&aimed) && share(aimed) >= most - 0.01 {
        return aimed;
    }
    shown.clone().find(|page| share(*page) >= most - 0.01).unwrap_or(shown.start)
}

#[cfg(test)]
mod tests;
