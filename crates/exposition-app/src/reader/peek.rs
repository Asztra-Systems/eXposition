//! A look at where a link leads, without going there.
//!
//! The pages stay as they are: neither the place in the paper nor the history,
//! the selection or the keyboard change until the link is followed. What is shown
//! is a piece of the page in the same document, drawn by the workers that draw the
//! pages, and it says which page that is.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use exposition_workspace::tex::{PageRect, PageSpan};
use floem::AnyView;
use floem::kurbo::{Point, Rect, RoundedRectRadii, Size};
use floem::prelude::*;
use floem::ui_events::keyboard::KeyboardEvent;

use super::document::Document;
use super::drawing::Crop;
use super::links::{Link, Target};
use super::placement::ACTUAL_SIZE;
use super::{Pointed, Reader, Shown};
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, maybe, spacer, text};

/// How long the pointer rests on a link before it shows where that leads.
const HOVER: Duration = Duration::from_millis(300);
/// How long the pointer may take from a link to what is shown about it.
const CROSSING: Duration = Duration::from_millis(220);
/// The largest piece of a page, and a page of which no place is named.
const PIECE: Size = Size::new(560.0, 250.0);
const WHOLE: f64 = 380.0;
/// What is smaller says too little to be worth covering a page for.
const LOWEST: f64 = 80.0;
const FOOT: f64 = 36.0;
/// What the words and buttons under a piece need.
const NARROWEST: f64 = 350.0;
/// Between the link and the card, and around the card.
const GAP: f64 = 7.0;
const EDGE: f64 = 12.0;
/// How much of the page above the place is shown with it, in points.
pub const ABOVE: f64 = 44.0;
/// Pixels per point: smaller is hard to read, larger than on paper is no help.
const LEAST: f64 = 0.6;
/// How long it says that there is nothing to look at.
const SAYING: Duration = Duration::from_millis(1800);

/// What to show of a document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Target(Target),
    Passage(PageSpan),
}

impl Place {
    pub fn page(&self) -> usize {
        match self {
            Self::Target(target) => target.page,
            Self::Passage(span) => span.start.page,
        }
    }
}

/// The part of a page to draw, in points, and how large.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub page: usize,
    pub part: Rect,
    /// Pixels of the layout per point.
    pub scale: f64,
    /// Where what is meant begins.
    pub top: f64,
    pub marks: Vec<PageRect>,
    /// Whether it ends in the middle of something.
    pub is_cut: bool,
}

/// Choose what to show of a place in `room`. The page has been read.
pub fn frame(document: &Document, place: &Place, room: Size) -> Frame {
    let page = place.page();
    let (width, height) = document.sizes[page];
    let glyphs = document.view(page).map_or(&[][..], |view| view.glyphs());
    let span = match place {
        Place::Target(target) => document.line_at(target),
        Place::Passage(span) => Some(*span),
    };
    let marks = span.map(|span| document.span_rects(&span, page)).unwrap_or_default();
    let named = match place {
        Place::Target(target) => target.y,
        Place::Passage(_) => None,
    };
    let top = marks.iter().map(|mark| mark.y0).reduce(f64::min).or(named);
    let Some(top) = top else {
        // Only the page is known, so that is what is shown.
        let scale = (room.width / width).min(room.height / height).min(ACTUAL_SIZE);
        return Frame { page, part: Rect::new(0.0, 0.0, width, height), scale, top: 0.0, marks, is_cut: false };
    };
    // The margins of the paper say nothing.
    let within = glyphs.iter().filter(|glyph| glyph.bbox.x0 >= 0.0 && glyph.bbox.x1 <= width);
    let across = within.fold(None, |across: Option<(f64, f64)>, glyph| {
        let (x0, x1) = across.unwrap_or((glyph.bbox.x0, glyph.bbox.x1));
        Some((x0.min(glyph.bbox.x0), x1.max(glyph.bbox.x1)))
    });
    let (left, right) = across.map_or((0.0, width), |(x0, x1)| ((x0 - 12.0).max(0.0), (x1 + 12.0).min(width)));
    let scale = (room.width / (right - left)).clamp(LEAST, ACTUAL_SIZE);
    let wide = (room.width / scale).min(right - left);
    // A wide sheet does not fit at a size that can be read.
    let begin = marks.first().map_or(left, |mark| mark.x0 - 12.0).min(right - wide).max(left);
    let begin = if wide < right - left { begin } else { left };
    let high = (room.height / scale).min(height);
    let from = (top - ABOVE).min(height - high).max(0.0);
    let part = Rect::new(begin, from, begin + wide, from + high);
    Frame { page, part, scale, top, marks, is_cut: false }
}

/// A link in view and what it shows.
#[derive(Clone)]
pub struct Card {
    page: usize,
    link: Link,
    crop: Rc<Crop>,
    /// Where it lies in the pane.
    place: Rect,
    /// Of the links in view, when they are gone through with the keyboard.
    number: Option<(usize, usize)>,
}

/// The links in view, one of which is chosen.
#[derive(Clone, PartialEq)]
struct Choice {
    links: Vec<(usize, Link)>,
    chosen: usize,
}

pub struct Peek {
    card: RwSignal<Option<Card>>,
    choice: RwSignal<Option<Choice>>,
    /// The link under the pointer, and when that last moved.
    over: RefCell<Option<(usize, Link)>>,
    moved: Cell<Option<Instant>>,
    pointing: Cell<u64>,
    on_card: Cell<bool>,
    /// Counts what was asked for. A late answer is dropped.
    asked: Cell<u64>,
    said: RwSignal<Option<&'static str>>,
}

impl Peek {
    pub fn new(scope: Scope) -> Self {
        Self {
            card: scope.create_rw_signal(None),
            choice: scope.create_rw_signal(None),
            over: RefCell::default(),
            moved: Cell::new(None),
            pointing: Cell::new(0),
            on_card: Cell::new(false),
            asked: Cell::new(0),
            said: scope.create_rw_signal(None),
        }
    }
}

impl Reader {
    /// Put away what is shown about a link. Returns whether there was something.
    pub fn close_peek(&self) -> bool {
        let peek = &self.peek;
        peek.asked.set(peek.asked.get() + 1);
        peek.pointing.set(peek.pointing.get() + 1);
        peek.over.replace(None);
        peek.on_card.set(false);
        let was_open = peek.card.with_untracked(Option::is_some) || peek.choice.with_untracked(Option::is_some);
        if was_open {
            Effect::batch(|| {
                peek.card.set(None);
                peek.choice.set(None);
            });
        }
        was_open
    }

    /// The link that is chosen with the keyboard.
    pub(super) fn chosen_link(&self) -> Option<(usize, Link)> {
        self.peek.choice.with(|choice| choice.as_ref().map(|choice| choice.links[choice.chosen].clone()))
    }

    /// The pointer moved, over this link or over none.
    pub(super) fn point_at_link(self: &Rc<Self>, over: Option<(usize, Link)>) {
        let peek = &self.peek;
        peek.moved.set(Some(Instant::now()));
        if *peek.over.borrow() == over {
            return;
        }
        let is_link = over.is_some();
        peek.over.replace(over);
        let turn = peek.pointing.get() + 1;
        peek.pointing.set(turn);
        self.leave_soon(turn);
        if is_link {
            self.wait_at_link(turn, HOVER);
        }
    }

    /// Put the card away unless the pointer gets to it, or back to its link.
    fn leave_soon(self: &Rc<Self>, turn: u64) {
        let is_ours = |card: &Card| self.peek.over.borrow().as_ref().is_some_and(|over| card.is_of(over));
        // The keyboard keeps what it chose.
        let by_pointer = self.peek.choice.with_untracked(Option::is_none);
        if !by_pointer || self.peek.card.with_untracked(|card| card.as_ref().is_none_or(is_ours)) {
            return;
        }
        let this = self.clone();
        Timer::after(CROSSING, move || {
            if this.peek.pointing.get() == turn && !this.peek.on_card.get() {
                this.peek.asked.set(this.peek.asked.get() + 1);
                this.peek.card.set(None);
            }
        });
    }

    fn wait_at_link(self: &Rc<Self>, turn: u64, wait: Duration) {
        let this = self.clone();
        Timer::after(wait, move || {
            let peek = &this.peek;
            if peek.pointing.get() != turn {
                return;
            }
            let rested = peek.moved.get().map_or(HOVER, |moved| moved.elapsed());
            if rested < HOVER {
                return this.wait_at_link(turn, HOVER - rested);
            }
            let over = peek.over.borrow().clone();
            let is_shown =
                |card: &Option<Card>| card.as_ref().zip(over.as_ref()).is_some_and(|(card, over)| card.is_of(over));
            if peek.choice.with_untracked(Option::is_some) || peek.card.with_untracked(is_shown) {
                return;
            }
            if let Some((page, link)) = over {
                this.look_through(page, link, None);
            }
        });
    }

    /// Have the place of a link drawn, and show it beside the link.
    fn look_through(self: &Rc<Self>, page: usize, link: Link, number: Option<(usize, usize)>) {
        let Some(shown) = self.shown.get_untracked() else { return };
        let turn = self.peek.asked.get() + 1;
        self.peek.asked.set(turn);
        if link.target.page >= shown.document.sizes.len() {
            return;
        }
        let pane = self.pane.get_untracked();
        let Some(around) = self.place_of(page, &link) else { return };
        let most = if link.target.y.is_some() { PIECE.height } else { WHOLE };
        let (below, above) = (pane.height - around.y1 - GAP - EDGE, around.y0 - GAP - EDGE);
        let is_below = below >= (most + FOOT).min(above);
        let high = most.min(if is_below { below } else { above } - FOOT);
        let room = Size::new(PIECE.width.min(pane.width - 2.0 * EDGE), high);
        if room.height < LOWEST || room.width < LOWEST {
            return self.peek.card.set(None);
        }
        let place = Place::Target(link.target);
        self.draw_piece(&shown, place, room, move |this, crop| {
            if this.peek.asked.get() != turn {
                return;
            }
            let size = Size::new(crop.size.width.max(NARROWEST).min(room.width), crop.size.height + FOOT);
            let x = (around.x0 - EDGE).min(pane.width - EDGE - size.width).max(EDGE);
            let y = if is_below { around.y1 + GAP } else { around.y0 - GAP - size.height };
            let place = Rect::from_origin_size(Point::new(x, y), size);
            this.peek.card.set(Some(Card { page, link: link.clone(), crop: crop.clone(), place, number }));
        });
    }

    /// Have a piece of the document drawn. `then` is not called when another
    /// document is shown by then, or another piece was asked for.
    pub fn draw_piece(
        self: &Rc<Self>,
        shown: &Rc<Shown>,
        place: Place,
        room: Size,
        then: impl Fn(&Rc<Self>, &Rc<Crop>) + 'static,
    ) {
        let (this, from) = (self.clone(), Rc::downgrade(shown));
        // A sender that is never used would keep the document. See `want_piece`.
        let done = move || {
            let scope = this.scope;
            scope.create_sender(move |crop: Option<Crop>| {
                let Some(from) = from.upgrade() else { return };
                from.pictures.piece_is_done();
                if this.shown.with_untracked(|now| now.as_ref().is_some_and(|now| Rc::ptr_eq(now, &from))) {
                    if let Some(crop) = crop {
                        then(&this, &Rc::new(crop));
                    }
                    this.draw();
                }
            })
        };
        shown.pictures.want_piece(place, room, self.device.get_untracked(), done);
        // What is in view comes first.
        self.draw();
        if !self.is_seen() {
            shown.pictures.send_piece();
        }
    }

    /// Where a link is in the pane, if any of it is in view.
    fn place_of(&self, page: usize, link: &Link) -> Option<Rect> {
        let (placement, offset) = (self.placement.get_untracked(), self.offset().to_vec2());
        let pane = self.pane.get_untracked().to_rect();
        let areas = link.areas.iter().map(|r| placement.rect_on_sheet(page, r.x0, r.y0, r.x1, r.y1) - offset);
        areas.filter(|area| area.overlaps(pane)).reduce(|a, b| a.union(b))
    }

    /// The links in view, as they are read.
    fn links_in_view(&self) -> Vec<(usize, Link)> {
        let Some(shown) = self.shown.get_untracked() else { return Vec::new() };
        let placement = self.placement.get_untracked();
        let pages = placement.in_view(self.view_rect());
        let mut links: Vec<_> = pages
            .flat_map(|page| shown.document.links(page).iter().map(move |link| (page, link.clone())))
            .filter(|(page, link)| self.place_of(*page, link).is_some())
            .collect();
        let start = |(page, link): &(usize, Link)| link.areas.first().map(|area| (*page, area.center().1, area.x0));
        links.sort_by(|a, b| start(a).partial_cmp(&start(b)).unwrap_or(std::cmp::Ordering::Equal));
        links
    }

    /// Choose a link in view with the keyboard and show where it leads.
    pub(super) fn choose_link(self: &Rc<Self>, forward: bool) {
        let choice = match self.peek.choice.get_untracked() {
            Some(choice) => {
                let count = choice.links.len();
                let chosen = if forward { choice.chosen + 1 } else { choice.chosen + count - 1 } % count;
                Choice { chosen, ..choice }
            }
            None => {
                self.close_peek();
                let links = self.links_in_view();
                if links.is_empty() {
                    return self.say("There are no links in view");
                }
                let chosen = if forward { 0 } else { links.len() - 1 };
                Choice { links, chosen }
            }
        };
        let ((page, link), number) = (choice.links[choice.chosen].clone(), (choice.chosen + 1, choice.links.len()));
        self.peek.choice.set(Some(choice));
        self.look_through(page, link, Some(number));
    }

    pub(super) fn say(self: &Rc<Self>, text: &'static str) {
        let said = self.peek.said;
        said.set(Some(text));
        Timer::after(SAYING, move || said.set(None));
    }

    /// Follow the link that is chosen, or whose card is shown.
    fn follow_peek(self: &Rc<Self>) {
        let chosen = Effect::untrack(|| self.chosen_link());
        let link = chosen
            .or_else(|| self.peek.card.with_untracked(|card| card.as_ref().map(|card| (card.page, card.link.clone()))));
        self.close_peek();
        if let Some((_, link)) = link {
            self.follow(link.target);
        }
    }

    /// The link that is looked at, or else the selected text.
    fn pointed_at(&self) -> Option<Pointed> {
        let shown = || self.peek.card.with_untracked(|card| card.as_ref().map(|card| (card.page, card.link.clone())));
        let link = Effect::untrack(|| self.chosen_link()).or_else(shown);
        let passage = self.selection.get_untracked().filter(|span| !span.is_empty());
        link.and_then(|(page, link)| link.pointed(page)).or(passage.map(Pointed::Passage))
    }

    /// Open the paper that is cited by the link that is looked at, or in the selection.
    pub(super) fn open_cited(self: &Rc<Self>) {
        let pointed = self.pointed_at();
        self.close_peek();
        match pointed.zip(self.shown.get_untracked()) {
            Some((pointed, shown)) => self.host().open_cited(&shown.document, &pointed),
            None => self.say("Choose a citation with Ctrl+L, or select it first"),
        }
    }

    /// Look for what refers to the place of the link that is looked at, or else to
    /// what the selected text is in.
    pub(super) fn ask_for_references(self: &Rc<Self>) {
        let pointed = self.pointed_at();
        self.close_peek();
        match pointed {
            Some(pointed) => {
                let Some(shown) = self.shown.get_untracked() else { return };
                self.host().find_references(&shown.document, &pointed);
            }
            None => self.say("Choose a link with Ctrl+L, or select some text first"),
        }
    }

    /// Act on a key while a link is chosen. Any other key ends that and does what
    /// it always does.
    pub(super) fn peek_key(self: &Rc<Self>, pressed: &KeyboardEvent) -> bool {
        if self.peek.choice.with_untracked(Option::is_none) {
            return false;
        }
        let (ctrl, alt, shift) = (pressed.modifiers.ctrl(), pressed.modifiers.alt(), pressed.modifiers.shift());
        match &pressed.key {
            Key::Named(NamedKey::Control | NamedKey::Shift | NamedKey::Alt | NamedKey::Meta) => return false,
            Key::Named(NamedKey::Tab) if !ctrl && !alt => self.choose_link(!shift),
            Key::Named(NamedKey::ArrowDown | NamedKey::ArrowRight) if !ctrl && !alt => self.choose_link(true),
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft) if !ctrl && !alt => self.choose_link(false),
            Key::Named(NamedKey::Enter) => self.follow_peek(),
            Key::Named(NamedKey::F12) if shift && self.host().reveals() => self.ask_for_references(),
            Key::Named(NamedKey::F12) if ctrl && self.host().reveals() => self.open_cited(),
            Key::Character(c) if ctrl && !alt && c.eq_ignore_ascii_case("l") => self.choose_link(!shift),
            _ => {
                // Escape has nothing else to do now.
                let is_escape = pressed.key == Key::Named(NamedKey::Escape);
                self.close_peek();
                return is_escape;
            }
        }
        true
    }
}

impl Card {
    fn is_of(&self, (page, link): &(usize, Link)) -> bool {
        self.page == *page && self.link == *link
    }
}

/// A piece of a page. `round` are the corners it has in common with its card.
pub fn piece(crop: Rc<Crop>, device: f64, round: f64) -> impl IntoView {
    // The renderer leaves out what it has no room for, and makes room for the
    // next frame.
    let again = RwSignal::new(0);
    Timer::next_frame(move || again.set(1));
    let size = crop.size;
    Canvas::new(move |cx, area| {
        again.track();
        let paper = area.to_rect().to_rounded_rect(RoundedRectRadii::new(round, round, 0.0, 0.0));
        cx.fill(&paper, Color::WHITE, 0.0);
        cx.clip(&paper);
        crop.paint(cx, device);
        for mark in &crop.frame.marks {
            let at = |x: f64, y: f64| {
                let part = crop.frame.part;
                Point::new((x - part.x0) * crop.frame.scale, (y - part.y0) * crop.frame.scale)
            };
            let line = Rect::from_points(at(mark.x0, mark.y0), at(mark.x1, mark.y1)).inflate(3.0, 1.0);
            cx.fill(&line.to_rounded_rect(3.0), theme::accent_line().with_alpha(0.2), 0.0);
        }
        if crop.frame.is_cut {
            // In steps: a gradient is not measured from the corner of the view.
            const STEPS: u32 = 13;
            const STEP: f64 = 2.0;
            for step in 0..STEPS {
                let top = area.height - f64::from(STEPS - step) * STEP;
                let veil = Color::WHITE.with_alpha((step + 1) as f32 / STEPS as f32);
                cx.fill(&Rect::new(0.0, top, area.width, top + STEP), veil, 0.0);
            }
        }
        cx.clear_clip();
    })
    .style(move |s| s.width_full().height(size.height).flex_shrink(0.0))
}

/// What is shown about a link, over the pages.
pub fn view(reader: &Rc<Reader>, is_full: bool) -> impl IntoView + use<> {
    let card = reader.peek.card;
    let live = reader.clone();
    let is_live = move || live.is_full() == is_full;
    let shown = reader.clone();
    let content = Stack::vertical()
        .children(move || {
            let card = card.get().filter(|_| is_live());
            card.map(|card| Effect::untrack(|| rows(&shown, &card))).unwrap_or_default()
        })
        .style(|s| s.size_full());
    let (entered, left, pressed, wheel) = (reader.clone(), reader.clone(), reader.clone(), reader.clone());
    Stack::new()
        .children(content)
        .on_event_cont(listener::PointerEnter, move |_, _| entered.peek.on_card.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| {
            left.peek.on_card.set(false);
            left.leave_soon(left.peek.pointing.get());
        })
        .on_event_stop(listener::PointerDown, move |_, _| pressed.keep_keyboard())
        .on_event_stop(listener::PointerWheel, move |_, _| _ = wheel.close_peek())
        .style(move |s| {
            let Some(place) = card.with(|card| card.as_ref().map(|card| card.place)) else { return s.hide() };
            s.absolute()
                .inset_left(place.x0)
                .inset_top(place.y0)
                .size(place.width(), place.height())
                .border_radius(9.0)
                .background(theme::raised())
                .ring(theme::border_strong().with_alpha(0.45))
                .floating()
        })
}

/// Says that there is nothing to look at.
pub fn message(reader: &Rc<Reader>) -> impl IntoView + use<> {
    let said = reader.peek.said;
    crate::widgets::notice(move || said.get().map(str::to_owned))
}

fn rows(reader: &Rc<Reader>, card: &Card) -> Vec<AnyView> {
    let device = reader.device.get_untracked();
    let page = card.crop.frame.page + 1;
    let number = card.number.map(|(number, count)| format!("Link {number} of {count}")).unwrap_or_default();
    let follow = reader.clone();
    let go = button(
        None,
        || "Go there".into(),
        Emphasis::Quiet,
        || true,
        move || {
            follow.follow_peek();
            if !crate::widgets::has_caret() {
                follow.focus();
            }
        },
    );
    // Only a paper with its source knows what refers to what.
    let refer = reader.host().reveals().then(|| {
        let asked = reader.clone();
        button(None, || "Find references".into(), Emphasis::Quiet, || true, move || asked.ask_for_references())
    });
    let cited = card.link.pointed(card.page).zip(reader.shown.get_untracked());
    let cited = cited.is_some_and(|(pointed, shown)| reader.host().is_citation(&shown.document, &pointed));
    let open = cited.then(|| {
        let asked = reader.clone();
        button(None, || "Open the paper".into(), Emphasis::Quiet, || true, move || asked.open_cited())
    });
    let foot = Stack::horizontal()
        .children((
            text(move || format!("Page {page}")).style(|s| s.color(theme::text()).font_size(12.0)),
            text(move || number.clone())
                .style(|s| s.color(theme::muted()).font_size(12.0).min_width(0.0).flex_shrink(1.0).text_ellipsis()),
            spacer(),
        ))
        .children(maybe(refer))
        .children(maybe(open))
        .children((go,))
        .style(|s| {
            s.width_full()
                .height(FOOT)
                .gap(10.0)
                .padding_left(12.0)
                .padding_right(5.0)
                .items_center()
                .border_top(1.0)
                .border_color(theme::border_subtle())
        });
    let label = format!("Page {page}, where the link leads");
    let piece = piece(card.crop.clone(), device, 9.0).into_view().accessible_label(label);
    vec![piece.into_any(), foot.into_any()]
}

#[cfg(test)]
mod tests {
    use super::super::document::tests::linked;
    use super::*;

    #[test]
    fn what_is_shown_begins_a_little_above_the_line_that_is_meant() {
        let document = Document::open(linked()).unwrap();
        document.load(1);
        let room = Size::new(560.0, 250.0);
        let of = |target: Target| frame(&document, &Place::Target(target), room);
        let shown = of(Target { page: 1, x: Some(72.0), y: Some(92.0) });
        assert_eq!(shown.marks.len(), 1);
        assert!(shown.part.y0 <= shown.top - 20.0 && shown.top < shown.part.y1, "{shown:?}");
        assert!(shown.part.width() * shown.scale <= room.width + 0.5 && shown.scale >= LEAST, "{shown:?}");
        // The place is at the bottom, where there is less than fits.
        let low = of(Target { page: 1, x: None, y: Some(780.0) });
        assert!(low.part.y1 <= 792.0 && low.part.height() > 0.0 && low.marks.is_empty(), "{low:?}");
        // Of a page alone all is shown, and nothing is marked.
        let page = of(Target { page: 2, x: None, y: None });
        assert_eq!((page.part.size(), page.marks.len()), (Size::new(612.0, 792.0), 0));
        assert!(792.0 * page.scale <= room.height + 0.5);
    }
}
