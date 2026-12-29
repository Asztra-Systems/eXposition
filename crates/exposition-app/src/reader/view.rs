//! The pages on screen, and what the pointer and the keyboard do to them.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use exposition_workspace::tex::{PagePoint, PageRect, PageSpan};
use floem::Clipboard;
use floem::context::{EventCx, PaintCx};
use floem::event::{EventPropagation, Phase};
use floem::kurbo::{Point, Rect, Size, Stroke, Vec2};
use floem::prelude::*;
use floem::style::{CursorStyle, FocusScope};
use floem::ui_events::ScrollDelta;
use floem::ui_events::keyboard::KeyboardEvent;
use floem::ui_events::pointer::PointerButton;

use super::bar;
use super::drawing::{Scene, reserve_image_space};
use super::links::{Link, Target};
use super::margin;
use super::peek;
use super::placement::{Fit, Placement, apart};
use super::{Followed, Marks, Panel, Pointed, Pressed, Reader};
use crate::theme;

const SELECTION: Color = Color::from_rgba8(0x4d, 0x82, 0xd6, 84);
const MATCH: Color = Color::from_rgba8(0xff, 0xc9, 0x2e, 96);
const ACTIVE_MATCH: Color = Color::from_rgba8(0xff, 0x8a, 0x1f, 140);
/// Around the link that the keyboard is on.
const CHOSEN: Color = Color::from_rgba8(0x3d, 0x6f, 0xc4, 255);
/// A pointer that moved less than this between press and release has clicked.
const STILL: f64 = 4.0;
/// The strip at an edge that belongs to the scrollbar.
const BAR: f64 = 12.0;
const SHORTEST_THUMB: f64 = 36.0;
/// How long after following a link a second click still belongs to it.
const DOUBLE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Right,
    Bottom,
}

#[derive(Clone)]
enum Press {
    /// `from` is where on a page it began. The text there may be read later.
    Text {
        from: Option<(usize, f64, f64)>,
        start: Point,
        at: Point,
        link: Option<(Target, usize, Point)>,
        moved: bool,
    },
    Pan {
        last: Point,
    },
    Bar {
        side: Side,
        grip: f64,
    },
}

#[derive(Clone, Default, PartialEq)]
enum Under {
    #[default]
    Nothing,
    Text,
    Link(usize, Link),
    /// The sign of a mark.
    Sign,
    Bar(Side),
    Margin,
}

/// One view of a reader: the one in its pane, or the one that fills the screen.
struct Surface {
    reader: Rc<Reader>,
    is_full: bool,
    press: RefCell<Option<Press>>,
    under: RwSignal<Under>,
    grabbing: RwSignal<bool>,
    near_top: RwSignal<bool>,
}

/// A thumb along one side of the view: where it begins and how long it is.
fn thumb(placement: &Placement, offset: Point, side: Side) -> Option<(f64, f64)> {
    let (pane, size) = (placement.pane(), placement.size);
    let (room, all, at) = match side {
        Side::Right => (pane.height, size.height, offset.y),
        Side::Bottom => (pane.width, size.width, offset.x),
    };
    if all <= room + 1.0 {
        return None;
    }
    let length = (room * room / all).max(SHORTEST_THUMB).min(room);
    Some(((room - length) * (at / (all - room)).clamp(0.0, 1.0), length))
}

impl Surface {
    fn is_live(&self) -> bool {
        self.is_full == self.reader.is_full()
    }

    // Painting

    fn paint(&self, cx: &mut PaintCx, size: Size) {
        let reader = &self.reader;
        reader.frame.track();
        let is_covered = !self.is_full && reader.desk.stage.with(Option::is_some);
        if is_covered || !self.is_live() {
            return;
        }
        let (placement, offset, device) = (reader.placement.get(), reader.offset(), reader.device.get());
        reserve_image_space(cx, device);
        let Some(shown) = reader.shown.get() else { return };
        if placement.pages.len() != shown.document.sizes.len() {
            return;
        }
        cx.clip(&size.to_rect());
        let view = Rect::from_origin_size(offset, placement.pane());
        let scene = Scene { placement: &placement, view, device, is_resting: true, is_moving_up: false };
        let (under, chosen) = (self.under.get(), reader.chosen_link());
        let (matches, active) = (reader.find.matches.get(), reader.find.active.get());
        let (selection, marks, light) = (reader.selection.get(), reader.glow.marks(), reader.glow.strength());
        let mut painted = Vec::new();
        // All the shadows first, so that no page has another's on it.
        for index in placement.in_view(view) {
            let page = placement.pages[index] - offset.to_vec2();
            cx.fill(&(page.inflate(2.0, 2.0) + Vec2::new(0.0, 5.0)), theme::shadow_strong(), 14.0);
        }
        for index in placement.in_view(view) {
            let page = placement.pages[index] - offset.to_vec2();
            cx.fill(&page, Color::WHITE, 0.0);
            shown.pictures.paint(cx, &scene, index, offset, &mut painted);
            let place = |r: &PageRect| placement.rect_on_sheet(index, r.x0, r.y0, r.x1, r.y1) - offset.to_vec2();
            margin::paint(cx, reader, index, page, placement.scale, &place);
            let lines = |span: &PageSpan| shown.document.span_rects(span, index).iter().map(place).collect::<Vec<_>>();
            if let Under::Link(on, link) = &under
                && *on == index
            {
                for area in &link.areas {
                    cx.fill(&place(area).to_rounded_rect(2.0), theme::accent().with_alpha(0.16), 0.0);
                }
            }
            for area in chosen.iter().filter(|(on, _)| *on == index).flat_map(|(_, link)| &link.areas) {
                let around = place(area).inflate(2.0, 1.0).to_rounded_rect(3.0);
                cx.fill(&around, theme::accent().with_alpha(0.16), 0.0);
                cx.stroke(&around, CHOSEN, &Stroke::new(2.0));
            }
            for rect in marks.iter().flat_map(lines) {
                cx.fill(
                    &rect.inflate(3.0, 1.0).to_rounded_rect(3.0),
                    theme::accent_line().with_alpha(0.32 * light),
                    0.0,
                );
            }
            let first = matches.partition_point(|span| span.end.page < index);
            for span in matches[first..].iter().take_while(|span| span.start.page <= index) {
                let color = if Some(*span) == active { ACTIVE_MATCH } else { MATCH };
                for rect in lines(span) {
                    cx.fill(&rect.inflate(1.0, 1.0).to_rounded_rect(2.0), color, 0.0);
                }
            }
            let chosen = selection.iter().flat_map(lines).map(|rect| rect.inflate(1.0, 1.0));
            for rect in apart(chosen, pixels_per_unit()) {
                cx.fill(&rect, SELECTION, 0.0);
            }
        }
        self.paint_bars(cx, &placement, offset, &under);
        cx.clear_clip();
        // The renderer leaves out a tile it has no room for, and makes room
        // before the next frame.
        if painted != self.reader.painted.replace(painted.clone()) {
            let frame = self.reader.frame;
            Timer::next_frame(move || frame.update(|frame| *frame += 1));
        }
    }

    fn paint_bars(&self, cx: &mut PaintCx, placement: &Placement, offset: Point, under: &Under) {
        let pane = placement.pane();
        for side in [Side::Right, Side::Bottom] {
            let Some((start, length)) = thumb(placement, offset, side) else { continue };
            let is_near = *under == Under::Bar(side);
            let thick = if is_near { 8.0 } else { 6.0 };
            let (from, to) = (start + 2.0, start + length - 2.0);
            let rect = match side {
                Side::Right => Rect::new(pane.width - 2.0 - thick, from, pane.width - 2.0, to),
                Side::Bottom => Rect::new(from, pane.height - 2.0 - thick, to, pane.height - 2.0),
            };
            // Seen on the dark ground and on a white page.
            let color = theme::border_strong().with_alpha(if is_near { 0.95 } else { 0.7 });
            cx.fill(&rect.to_rounded_rect(thick / 2.0), color, 0.0);
        }
    }

    // The pointer

    fn on_page(&self, at: Point) -> Option<(usize, f64, f64)> {
        let placement = self.reader.placement.get_untracked();
        placement.to_page(at + self.reader.offset().to_vec2())
    }

    fn text_point(&self, at: Point) -> Option<PagePoint> {
        let (page, x, y) = self.on_page(at)?;
        self.reader.shown.get_untracked()?.document.point_at(page, x, y)
    }

    fn look(&self, at: Point) -> Under {
        let reader = &self.reader;
        let Some(shown) = reader.shown.get_untracked() else { return Under::Nothing };
        let (placement, offset) = (reader.placement.get_untracked(), reader.offset());
        let pane = placement.pane();
        if at.x > pane.width - BAR && thumb(&placement, offset, Side::Right).is_some() {
            return Under::Bar(Side::Right);
        }
        if at.y > pane.height - BAR && thumb(&placement, offset, Side::Bottom).is_some() {
            return Under::Bar(Side::Bottom);
        }
        let Some((page, x, y)) = placement.to_page(at + offset.to_vec2()) else { return Under::Nothing };
        if reader.is_on_sign(at) {
            return Under::Sign;
        }
        if let Some(link) = shown.document.link_at(page, x, y) {
            return Under::Link(page, link.clone());
        }
        if shown.document.view(page).is_some_and(|view| view.is_on_text(x, y)) {
            return Under::Text;
        }
        if placement.pages[page].contains(at + offset.to_vec2()) { Under::Nothing } else { Under::Margin }
    }

    fn hover(&self, at: Point) {
        let under = self.look(at);
        if self.under.with_untracked(|before| *before != under) {
            self.under.set(under);
        }
        let near = at.y < if self.near_top.get_untracked() { 72.0 } else { 28.0 };
        if self.is_full && near != self.near_top.get_untracked() {
            self.near_top.set(near);
        }
    }

    /// Returns whether the pointer is to be followed until it is released.
    fn press(&self, at: Point, button: Option<PointerButton>, count: u8) -> bool {
        let reader = &self.reader;
        reader.touch();
        reader.panel.set(None);
        reader.close_peek();
        // One that cannot be saved stays, and says so.
        let _ = reader.marks().map(|marks| marks.close_card());
        match button {
            Some(PointerButton::X1) => {
                reader.go_back();
                return false;
            }
            Some(PointerButton::X2) => {
                reader.go_forward();
                return false;
            }
            Some(PointerButton::Secondary) => {
                self.ask_for_menu(at);
                return false;
            }
            _ => {}
        }
        reader.stop();
        let under = self.look(at);
        if button == Some(PointerButton::Auxiliary) || under == Under::Margin {
            reader.clear_selection();
            self.press.replace(Some(Press::Pan { last: at }));
            self.grabbing.set(true);
            return true;
        }
        if let Under::Bar(side) = under {
            let placement = reader.placement.get_untracked();
            let along = if side == Side::Right { at.y } else { at.x };
            let Some((start, length)) = thumb(&placement, reader.offset(), side) else { return false };
            let grip = if (start..start + length).contains(&along) { along - start } else { length / 2.0 };
            self.press.replace(Some(Press::Bar { side, grip }));
            self.drag(at);
            return true;
        }
        if count >= 2 && self.press_twice(at) {
            return false;
        }
        reader.clear_selection();
        let shown = reader.shown.get_untracked();
        self.remember_press(at);
        let link = self.on_page(at).zip(shown).filter(|_| under != Under::Sign).and_then(|((page, x, y), shown)| {
            let link = shown.document.link_at(page, x, y)?;
            Some((link.target, page, Point::new(x, y)))
        });
        self.press.replace(Some(Press::Text { from: self.on_page(at), start: at, at, link, moved: false }));
        true
    }

    /// Have the owner say what can be done with what is under the pointer.
    fn ask_for_menu(&self, at: Point) {
        let reader = &self.reader;
        let under = self.look(at);
        let pointed = match (&under, self.on_page(at)) {
            (Under::Link(_, link), Some((page, x, y))) => Some(Pointed::Link { target: link.target, page, x, y }),
            (_, Some(_)) if let Some(mark) = reader.mark_at(at) => Some(Pointed::Mark(mark)),
            (Under::Text, Some((page, x, y))) => Some(Pointed::Text { page, x, y }),
            (Under::Bar(_), _) => return,
            _ => None,
        };
        let view = if self.is_full { reader.full_view.get() } else { reader.docked_view.get() };
        if let Some(view) = view {
            let corner = view.visual_rect().origin();
            reader.host().open_menu(pointed, corner + at.to_vec2());
        }
    }

    /// Keep where a press is for as long as another can make it a double-click.
    fn remember_press(&self, at: Point) {
        let shown = self.reader.shown.get_untracked();
        let pressed = self.on_page(at).zip(shown).map(|((page, x, y), shown)| Pressed {
            when: Instant::now(),
            document: shown.document.clone(),
            page,
            at: Point::new(x, y),
        });
        self.reader.pressed.replace(pressed);
        let reader = Rc::downgrade(&self.reader);
        Timer::after(DOUBLE, move || {
            let Some(reader) = reader.upgrade() else { return };
            if reader.pressed.borrow().as_ref().is_some_and(|pressed| pressed.when.elapsed() >= DOUBLE) {
                reader.pressed.take();
            }
        });
    }

    fn press_twice(&self, at: Point) -> bool {
        let reader = &self.reader;
        let Some(shown) = reader.shown.get_untracked() else { return false };
        let before = reader.pressed.take().filter(|pressed| pressed.when.elapsed() < DOUBLE);
        if let Some(followed) = reader.followed.take()
            && followed.when.elapsed() < DOUBLE
        {
            // The first click left through a link. Where a double-click asks
            // for the source of a passage, that is what was meant.
            if reader.host().reveals() {
                if followed.has_left {
                    reader.take_back();
                }
                if let Some(document) = followed.document.upgrade() {
                    reader.host().double_click(&document, followed.page, followed.at.x, followed.at.y);
                }
            }
            return true;
        }
        if let Some(first) = before.filter(|first| !Arc::ptr_eq(&first.document, &shown.document)) {
            reader.clear_selection();
            reader.host().double_click(&first.document, first.page, first.at.x, first.at.y);
            return true;
        }
        let Some((page, x, y)) = self.on_page(at) else { return false };
        reader.clear_selection();
        if reader.host().double_click(&shown.document, page, x, y) {
            return true;
        }
        let word = shown.document.word_at(page, x, y);
        reader.selection.set(word);
        word.is_some()
    }

    fn drag(&self, at: Point) {
        let reader = &self.reader;
        let press = self.press.borrow().clone();
        match press {
            None => {
                self.hover(at);
                // Only a pointer that is moved asks, not a page that moves below it.
                let link = match self.under.get_untracked() {
                    Under::Link(page, link) => Some((page, link)),
                    _ => None,
                };
                reader.point_at_link(link);
            }
            Some(Press::Pan { last }) => {
                reader.move_to(reader.goal() - (at - last));
                self.press.replace(Some(Press::Pan { last: at }));
            }
            Some(Press::Bar { side, grip }) => {
                let (placement, mut offset) = (reader.placement.get_untracked(), reader.offset());
                let (pane, size) = (placement.pane(), placement.size);
                let Some((_, length)) = thumb(&placement, offset, side) else { return };
                let share = |along: f64, room: f64| ((along - grip) / (room - length).max(1.0)).clamp(0.0, 1.0);
                match side {
                    Side::Right => offset.y = share(at.y, pane.height) * (size.height - pane.height),
                    Side::Bottom => offset.x = share(at.x, pane.width) * (size.width - pane.width),
                }
                let page = placement.page_at(offset + pane.to_vec2() / 2.0);
                reader.arrive(offset, page);
            }
            Some(Press::Text { from, start, link, moved, .. }) => {
                let moved = moved || (at - start).hypot() > STILL;
                self.press.replace(Some(Press::Text { from, start, at, link, moved }));
                if moved {
                    self.select_to(from, at);
                }
            }
        }
    }

    fn select_to(&self, from: Option<(usize, f64, f64)>, at: Point) {
        let from = from.zip(self.reader.shown.get_untracked());
        let from = from.and_then(|((page, x, y), shown)| shown.document.point_at(page, x, y));
        let (Some(from), Some(to)) = (from, self.text_point(at)) else { return };
        let span = Some(PageSpan::between(from, to)).filter(|span| !span.is_empty());
        if span != self.reader.selection.get_untracked() {
            self.reader.selection.set(span);
        }
    }

    /// Scroll on while text is selected past an edge of the view.
    fn scroll_along(self: &Rc<Self>) {
        let press = self.press.borrow().clone();
        let Some(Press::Text { from, at, moved, .. }) = press else { return };
        let pane = self.reader.pane.get_untracked();
        let past = |at: f64, room: f64| if at < 0.0 { at } else { (at - room).max(0.0) };
        let by = Vec2::new(past(at.x, pane.width), past(at.y, pane.height)) * 0.35;
        if moved && by != Vec2::ZERO {
            let limit = |by: f64| by.clamp(-40.0, 40.0);
            self.reader.move_to(self.reader.goal() + Vec2::new(limit(by.x), limit(by.y)));
            self.select_to(from, at);
        }
        let this = self.clone();
        Timer::next_frame(move || this.scroll_along());
    }

    fn release(&self, at: Point) {
        if self.press.borrow().is_some() {
            self.drag(at);
        }
        self.grabbing.set(false);
        let Some(Press::Text { link, moved, .. }) = self.press.take() else { return self.hover(at) };
        let reader = &self.reader;
        if moved {
            if reader.selected().is_some() {
                reader.host().selected();
            }
        } else if let Some((target, page, at)) = link {
            let document = reader.shown.get_untracked().map(|shown| Arc::downgrade(&shown.document));
            let has_left = reader.follow(target);
            let document = document.unwrap_or_default();
            reader.followed.replace(Some(Followed { when: Instant::now(), document, page, at, has_left }));
        } else if let Some(mark) = reader.mark_at(at) {
            reader.open_note(mark, true);
        }
        self.hover(at);
    }

    fn wheel(&self, at: Point, delta: ScrollDelta, by: Vec2, is_zoom: bool) {
        self.reader.touch();
        if is_zoom {
            // A notch of the wheel is 100 pixels.
            return self.reader.zoom_by((-by.y * 0.0012).exp(), at);
        }
        let is_whole = |lines: f32| lines.fract().abs() < 1e-3;
        let is_precise = match delta {
            ScrollDelta::PixelDelta(_) => true,
            ScrollDelta::LineDelta(x, y) => !is_whole(x) || !is_whole(y),
            ScrollDelta::PageDelta(..) => false,
        };
        self.reader.wheel(by, is_precise);
        if self.press.borrow().is_none() {
            self.hover(at);
        }
    }

    fn cursor(&self) -> CursorStyle {
        if self.grabbing.get() {
            return CursorStyle::Grabbing;
        }
        match self.under.get() {
            Under::Text => CursorStyle::Text,
            Under::Link(..) | Under::Sign => CursorStyle::Pointer,
            _ => CursorStyle::Default,
        }
    }
}

impl Reader {
    /// Undo a jump as if it had not been made.
    fn take_back(&self) {
        self.go_back();
        self.history.update(super::History::forget_forward);
    }

    pub fn copy(&self) {
        if let Some((document, span)) = self.selected() {
            let _ = Clipboard::set_contents(document.span_text(&span));
        }
    }

    /// Put away what lies over the pages, the last first.
    pub fn escape(self: &Rc<Self>) -> bool {
        if self.panel.get_untracked().is_some() {
            self.panel.set(None);
            self.focus();
        } else if self.close_peek() {
            // The pages have the keyboard already, or a text that is being written.
        } else if self.marks().is_some_and(|marks| marks.card.with_untracked(Option::is_some)) {
            self.close_note();
        } else if self.find.is_open.get_untracked() {
            self.close_find();
        } else if self.is_full() {
            self.leave_full();
        } else if self.selection.get_untracked().is_some() {
            self.clear_selection();
        } else {
            return false;
        }
        true
    }

    pub fn toggle_panel(&self, panel: Panel) {
        let is_open = self.panel.get_untracked() == Some(panel);
        self.panel.set((!is_open).then_some(panel));
    }

    pub fn toggle_full(self: &Rc<Self>) {
        if self.is_full() { self.leave_full() } else { self.enter_full() }
    }

    /// Act on a key that comes up from what has the keyboard. One that nothing
    /// wanted is offered to every view of the window, and is not for this one.
    pub fn on_key(self: &Rc<Self>, cx: &mut EventCx, pressed: &KeyboardEvent) -> EventPropagation {
        if cx.phase == Phase::Bubble { self.take_key(cx, pressed) } else { EventPropagation::Continue }
    }

    /// Act on a key, and keep Floem from acting on it too: it takes Alt+Left for
    /// "focus what is to the left".
    pub fn take_key(self: &Rc<Self>, cx: &mut EventCx, pressed: &KeyboardEvent) -> EventPropagation {
        if self.key(pressed) {
            cx.prevent_default();
            EventPropagation::Stop
        } else {
            EventPropagation::Continue
        }
    }

    /// Go back or forward, if the key says so.
    pub(super) fn step_key(&self, pressed: &KeyboardEvent) -> bool {
        match pressed.key {
            Key::Named(NamedKey::ArrowLeft) if pressed.modifiers.alt() => self.go_back(),
            Key::Named(NamedKey::ArrowRight) if pressed.modifiers.alt() => self.go_forward(),
            _ => return false,
        }
        true
    }

    /// Returns whether it was one of the reader's.
    fn key(self: &Rc<Self>, pressed: &KeyboardEvent) -> bool {
        const LINE: f64 = 60.0;
        let (ctrl, alt, shift) = (pressed.modifiers.ctrl(), pressed.modifiers.alt(), pressed.modifiers.shift());
        let scroll = |x: f64, y: f64| self.wheel(Vec2::new(x, y), false);
        // What a text field leaves alone, and what belongs to it all the same.
        let typing = self.typing.get_untracked().is_some();
        if self.peek_key(pressed) || self.step_key(pressed) {
            return true;
        }
        match &pressed.key {
            Key::Named(NamedKey::Escape) => return self.escape(),
            Key::Named(NamedKey::PageDown) => self.page_by(true),
            Key::Named(NamedKey::PageUp) => self.page_by(false),
            Key::Named(NamedKey::F3) => self.find_next(!shift),
            Key::Named(NamedKey::F11) => self.toggle_full(),
            Key::Named(NamedKey::F12) if shift && !typing && self.host().reveals() => self.ask_for_references(),
            Key::Named(NamedKey::F12) if ctrl && self.host().reveals() => self.open_cited(),
            Key::Character(c) if ctrl && !alt => match c.to_lowercase().as_str() {
                "f" => self.open_find(),
                "g" => self.page_asked.set(true),
                "l" if !typing => self.choose_link(!shift),
                "o" if shift => self.toggle_panel(Panel::Contents),
                "b" if shift && self.marks().is_some() => self.open_marks(),
                "n" if shift && !typing && self.marks().is_some() => self.write_note(),
                "h" if !shift && !typing && self.marks().is_some() => self.highlight(false),
                "d" if !shift && !typing && self.marks().is_some() => self.bookmark(),
                "z" if !shift && !typing => return self.marks().is_some_and(Marks::undo),
                "+" | "=" => self.zoom_step(true),
                "-" | "_" => self.zoom_step(false),
                "0" => self.set_fit(Fit::Page),
                "1" => self.set_fit(Fit::Zoom(1.0)),
                "2" => self.set_fit(Fit::Width),
                "c" if !typing => self.copy(),
                _ => return false,
            },
            _ if typing || alt => return false,
            Key::Named(NamedKey::Home) => self.go_to_end(false),
            Key::Named(NamedKey::End) => self.go_to_end(true),
            Key::Named(NamedKey::ArrowDown) => scroll(0.0, LINE),
            Key::Named(NamedKey::ArrowUp) => scroll(0.0, -LINE),
            Key::Named(NamedKey::ArrowLeft) => self.sideways(-LINE),
            Key::Named(NamedKey::ArrowRight) => self.sideways(LINE),
            _ => return false,
        }
        true
    }

    /// Scroll sideways, or turn a page that has nothing at its sides.
    fn sideways(self: &Rc<Self>, by: f64) {
        let is_wide = self.placement.with_untracked(|placement| placement.size.width > placement.pane().width + 1.0);
        if is_wide {
            self.wheel(Vec2::new(by, 0.0), false);
        } else if self.layout.get_untracked().is_paged() {
            self.turn_page(by > 0.0);
        }
    }
}

/// The pages in their pane, with what can lie over them.
pub fn view(reader: &Rc<Reader>) -> impl IntoView + use<> {
    surface(reader, false).0
}

/// The pages on the whole screen. The controls come when the pointer is at the
/// top.
pub fn full_view(reader: &Rc<Reader>) -> impl IntoView + use<> {
    let (pages, near_top) = surface(reader, true);
    let (panel, open) = (reader.panel, reader.find.is_open);
    // One control hears that it has the keyboard before the other hears that it
    // lost it, so they are counted.
    let (asked, typing, held) = (reader.page_asked, reader.typing, RwSignal::new(0));
    let bar = bar::full_bar(reader)
        .on_event_cont(listener::FocusGained, move |_, _| held.update(|held| *held += 1))
        .on_event_cont(listener::FocusLost, move |_, _| held.update(|held| *held -= 1));
    let bar = bar.style(move |s| {
        let is_typing = asked.get() || typing.with(Option::is_some);
        let is_used = panel.with(Option::is_some) || open.get() || is_typing || held.get() > 0;
        let shown = near_top.get() || is_used;
        s.apply_if(!shown, |s| s.hide())
    });
    // What lies behind cannot be reached with Tab. When nothing here has the
    // keyboard any more, as after the last button, the pages get it.
    let scope = || FocusScope::new().contain(true);
    let (within, live) = (RwSignal::new(0), reader.clone());
    Stack::new()
        .children((pages, bar))
        .on_event_cont(listener::FocusGained, move |_, _| within.update(|within| *within += 1))
        .on_event_cont(listener::FocusLost, move |_, _| {
            within.update(|within| *within -= 1);
            let live = live.clone();
            Timer::next_frame(move || {
                // A field keeps these events to itself.
                let is_typing = live.typing.with_untracked(Option::is_some);
                if live.is_full() && !is_typing && within.try_get_untracked() == Some(0) {
                    live.focus();
                }
            });
        })
        .style(move |s| s.absolute().inset(0.0).size_full().background(theme::sunken()).focus_scope(scope()))
}

/// How many pixels of the screen one unit of the layout has.
pub fn pixels_per_unit() -> f64 {
    let window = Window::current();
    window.scale_factor() * window.scale()
}

fn surface(reader: &Rc<Reader>, is_full: bool) -> (impl IntoView + use<>, RwSignal<bool>) {
    let surface = Rc::new(Surface {
        reader: reader.clone(),
        is_full,
        press: RefCell::default(),
        under: RwSignal::new(Under::Nothing),
        grabbing: RwSignal::new(false),
        near_top: RwSignal::new(is_full),
    });
    let near_top = surface.near_top;
    // Where the pointer began and what it is on belong to one version.
    let (changed, version) = (surface.clone(), reader.shown);
    Effect::new(move |_| {
        version.track();
        let is_text = matches!(*changed.press.borrow(), Some(Press::Text { .. }));
        if is_text {
            changed.press.take();
        }
        changed.under.set(Under::Nothing);
    });
    if is_full {
        // Seen for a moment, so that one knows where it is.
        Timer::after(Duration::from_millis(1600), move || near_top.set(false));
    }
    let canvas = {
        let surface = surface.clone();
        Canvas::new(move |cx, size| surface.paint(cx, size))
    };
    let id = canvas.id();
    if is_full {
        reader.full_view.set(Some(id));
        let reader = reader.clone();
        Timer::next_frame(move || reader.focus());
    } else {
        reader.docked_view.set(Some(id));
    }
    let name = reader.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (down, moved, up, lost) = (surface.clone(), surface.clone(), surface.clone(), surface.clone());
    let (left, wheel, sized, cursor) = (surface.clone(), surface.clone(), surface.clone(), surface.clone());
    let scaled = surface.clone();
    let canvas = canvas
        .on_event_stop(listener::PointerDown, move |cx, e| {
            if !e.pointer.is_primary_pointer() {
                return;
            }
            id.request_focus();
            if down.press(e.state.logical_point(), e.button, e.state.count) {
                if let Some(pointer) = e.pointer.pointer_id {
                    cx.request_pointer_capture(pointer);
                }
                down.scroll_along();
            }
        })
        .on_event_stop(listener::PointerMove, move |_, e| moved.drag(e.current.logical_point()))
        .on_event_stop(listener::PointerUp, move |_, e| {
            if up.press.borrow().is_some() {
                up.release(e.state.logical_point());
            }
        })
        .on_event_stop(listener::LostPointerCapture, move |_, _| {
            lost.press.take();
            lost.grabbing.set(false);
        })
        .on_event_cont(listener::PointerLeave, move |_, _| {
            if left.press.borrow().is_none() {
                left.under.set(Under::Nothing);
                left.reader.point_at_link(None);
            }
        })
        .on_event_stop(listener::PointerWheel, move |_, e| {
            let page = wheel.reader.pane.get_untracked();
            let by = e.scroll_delta(None, Some(page));
            wheel.wheel(e.state.logical_point(), e.delta, by, e.state.modifiers.ctrl());
        })
        .on_event_cont(listener::LayoutChanged, move |_, e| {
            let size = e.new_box.size();
            let reader = &sized.reader;
            if size.is_zero_area() {
                return;
            }
            if !sized.is_full {
                reader.docked_pane.set(size);
            }
            // The pane keeps its place while another reader fills the screen.
            let is_covered = !sized.is_full && reader.desk.stage.with_untracked(Option::is_some);
            if sized.is_live() && !is_covered {
                reader.resize(size, pixels_per_unit());
            }
        })
        // On a monitor of another scale the size often stays the same.
        .on_event_cont(listener::WindowScaleChanged, move |_, _| {
            let reader = &scaled.reader;
            reader.resize(reader.pane.get_untracked(), pixels_per_unit());
        })
        .accessible_label(format!("Pages of {name}"))
        .style(move |s| s.absolute().inset(0.0).size_full().keyboard_navigable().cursor(cursor.cursor()));
    // Only here: on a button, the space bar presses it.
    let space = reader.clone();
    let canvas = canvas.on_event(listener::KeyDown, move |_, e| {
        let modifiers = e.event.modifiers;
        if e.event.key != Key::Character(" ".into()) || modifiers.ctrl() || modifiers.alt() {
            return EventPropagation::Continue;
        }
        space.page_by(!modifiers.shift());
        EventPropagation::Stop
    });
    let keys = reader.clone();
    let view = Stack::new()
        .children((canvas, bar::find_bar(reader, is_full), margin::notice(reader)))
        .children((margin::note(reader, is_full), peek::view(reader, is_full), peek::message(reader)))
        .children((bar::menu(reader, is_full), bar::contents(reader, is_full), margin::list(reader, is_full)))
        .on_event(listener::KeyDown, move |cx, e| keys.on_key(cx, &e.event))
        .style(|s| s.size_full().min_width(0.0).min_height(0.0));
    (view, near_top)
}
