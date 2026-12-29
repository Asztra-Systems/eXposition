//! Where the pages lie, and where in them the reader is.
//!
//! All pages have a place in one long sheet, whatever the layout. A layout that
//! shows a page or two at a time gives each row at least the height of the pane
//! and scrolls within one row, so that a point on a page is found the same way
//! in every layout.

use std::ops::Range;

use floem::kurbo::{Point, Rect, Size};
use serde::{Deserialize, Serialize};

/// Around and between the pages.
pub const MARGIN: f64 = 20.0;
/// Between two facing pages.
const GUTTER: f64 = 6.0;
/// Points to pixels at 100 %.
pub const ACTUAL_SIZE: f64 = 96.0 / 72.0;
pub const LEAST_ZOOM: f64 = 0.25;
pub const MOST_ZOOM: f64 = 5.0;
/// Text wider than this on a large screen is tiring to read.
const WIDEST_FIT: f64 = 1.8;
const STEPS: [f64; 18] =
    [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Fit {
    Width,
    Page,
    /// 1.0 is the size on paper.
    Zoom(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    Continuous,
    Single,
    Spread,
    /// Two pages, with the first alone on the right as in a bound book.
    Book,
}

impl Layout {
    /// Whether one row is shown at a time.
    pub fn is_paged(self) -> bool {
        self != Self::Continuous
    }

    fn is_double(self) -> bool {
        matches!(self, Self::Spread | Self::Book)
    }

    fn rows(self, pages: usize) -> Vec<Range<usize>> {
        let first = usize::from(self == Self::Book).min(pages);
        let step = if self.is_double() { 2 } else { 1 };
        let rest = (first..pages).step_by(step).map(|page| page..(page + step).min(pages));
        (0..first).map(|page| page..page + 1).chain(rest).collect()
    }
}

/// A place in the paper: a point on a page, in page points. It lies at the top
/// of the view and halfway across it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub page: usize,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Row {
    pages: Range<usize>,
    top: f64,
    bottom: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placement {
    /// Pixels per point.
    pub scale: f64,
    pub pages: Vec<Rect>,
    pub size: Size,
    rows: Vec<Row>,
    pane: Size,
    paged: bool,
}

impl Placement {
    /// `device` is how many pixels of the screen make one of the window. Pages
    /// begin and end on whole ones.
    pub fn of(sizes: &[(f64, f64)], fit: Fit, layout: Layout, pane: Size, device: f64) -> Self {
        let widest = sizes.iter().map(|size| size.0).fold(1.0, f64::max);
        let tallest = sizes.iter().map(|size| size.1).fold(1.0, f64::max);
        let (across, gutter) = if layout.is_double() { (2.0 * widest, GUTTER) } else { (widest, 0.0) };
        let by_width = (pane.width - 2.0 * MARGIN - gutter) / across;
        let by_height = (pane.height - 2.0 * MARGIN) / tallest;
        let (least, most) = (LEAST_ZOOM * ACTUAL_SIZE, MOST_ZOOM * ACTUAL_SIZE);
        let scale = match fit {
            Fit::Width => by_width.clamp(least, WIDEST_FIT * ACTUAL_SIZE),
            Fit::Page => by_width.min(by_height).clamp(least.min(0.1), most),
            Fit::Zoom(zoom) => (zoom * ACTUAL_SIZE).clamp(least, most),
        };
        let snap = |length: f64| (length * device).round() / device;
        let width = pane.width.max(across * scale + gutter + 2.0 * MARGIN);
        let paged = layout.is_paged();
        let mut pages = vec![Rect::ZERO; sizes.len()];
        let mut rows = Vec::new();
        let mut y = 0.0;
        for range in layout.rows(sizes.len()) {
            let size = |page: usize| Size::new(snap(sizes[page].0 * scale), snap(sizes[page].1 * scale));
            let height = range.clone().map(|page| size(page).height).fold(0.0, f64::max);
            let first_row = rows.is_empty();
            let (above, taken) = if paged {
                let taken = pane.height.max(height + 2.0 * MARGIN);
                ((taken - height) / 2.0, taken)
            } else {
                (if first_row { MARGIN } else { MARGIN / 2.0 }, height + if first_row { 1.5 } else { 1.0 } * MARGIN)
            };
            for page in range.clone() {
                let size = size(page);
                // A page without a partner stays on its own side.
                let left = layout.is_double() && (page + usize::from(layout == Layout::Book)).is_multiple_of(2);
                let x = match (layout.is_double(), left) {
                    (false, _) => (width - size.width) / 2.0,
                    (true, true) => (width - GUTTER) / 2.0 - size.width,
                    (true, false) => (width + GUTTER) / 2.0,
                };
                let down = snap(y + above + (height - size.height) / 2.0);
                pages[page] = Rect::from_origin_size((snap(x), down), size);
            }
            rows.push(Row { pages: range, top: y, bottom: y + taken });
            y += taken;
        }
        if !paged && let Some(last) = rows.last_mut() {
            y += MARGIN / 2.0;
            last.bottom = y;
        }
        Self { scale, pages, size: Size::new(width, y), rows, pane, paged }
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn pane(&self) -> Size {
        self.pane
    }

    pub fn zoom(&self) -> f64 {
        self.scale / ACTUAL_SIZE
    }

    /// The next zoom step up or down.
    pub fn next_zoom(&self, up: bool) -> f64 {
        let now = self.zoom();
        let step = if up {
            STEPS.iter().find(|step| **step > now + 0.005)
        } else {
            STEPS.iter().rev().find(|step| **step < now - 0.005)
        };
        step.copied().unwrap_or(now)
    }

    fn row_at(&self, y: f64) -> usize {
        self.rows.partition_point(|row| row.bottom <= y).min(self.rows.len().saturating_sub(1))
    }

    fn row_of(&self, page: usize) -> usize {
        self.rows.partition_point(|row| row.pages.end <= page).min(self.rows.len().saturating_sub(1))
    }

    /// The pages shown together with this one.
    pub fn companions(&self, page: usize) -> Range<usize> {
        self.rows.get(self.row_of(page)).map_or(0..0, |row| row.pages.clone())
    }

    /// The page nearest to a point of the sheet.
    pub fn page_at(&self, at: Point) -> usize {
        let Some(row) = self.rows.get(self.row_at(at.y)) else { return 0 };
        let away = |page: &usize| (self.pages[*page].x0 - at.x).max(at.x - self.pages[*page].x1);
        row.pages.clone().min_by(|a, b| away(a).total_cmp(&away(b))).unwrap_or(0)
    }

    /// A point of the sheet on its nearest page, in page points.
    pub fn to_page(&self, at: Point) -> Option<(usize, f64, f64)> {
        let index = self.page_at(at);
        let page = self.pages.get(index)?;
        Some((index, (at.x - page.x0) / self.scale, (at.y - page.y0) / self.scale))
    }

    pub fn on_sheet(&self, page: usize, x: f64, y: f64) -> Point {
        let origin = self.pages[page].origin();
        Point::new(origin.x + x * self.scale, origin.y + y * self.scale)
    }

    pub fn rect_on_sheet(&self, page: usize, x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
        Rect::from_points(self.on_sheet(page, x0, y0), self.on_sheet(page, x1, y1))
    }

    /// The pages that a part of the sheet touches.
    pub fn in_view(&self, view: Rect) -> Range<usize> {
        let first = self.rows.partition_point(|row| row.bottom <= view.y0);
        let last = self.rows.partition_point(|row| row.top < view.y1);
        if first >= last {
            return 0..0;
        }
        self.rows[first].pages.start..self.rows[last - 1].pages.end
    }

    /// How far a view that shows `page` can be scrolled.
    fn bounds(&self, page: usize) -> Rect {
        let across = (self.size.width - self.pane.width).max(0.0);
        let (top, bottom) = match self.rows.get(self.row_of(page)) {
            Some(row) if self.paged => (row.top, row.bottom),
            _ => (0.0, self.size.height),
        };
        Rect::new(0.0, top, across, (bottom - self.pane.height).max(top))
    }

    /// The nearest offset to `at` that shows `page` or, where everything
    /// scrolls together, the nearest there is.
    pub fn within(&self, at: Point, page: usize) -> Point {
        let bounds = self.bounds(page);
        Point::new(at.x.clamp(bounds.x0, bounds.x1), at.y.clamp(bounds.y0, bounds.y1))
    }

    /// The offset of the view that has `spot` at its top.
    pub fn offset(&self, spot: Spot) -> Point {
        let Some(last) = self.pages.len().checked_sub(1) else { return Point::ZERO };
        let page = spot.page.min(last);
        let at = self.on_sheet(page, spot.x, spot.y);
        self.within(Point::new(at.x - self.pane.width / 2.0, at.y), page)
    }

    /// What is at the top of the view at an offset. With `among`, on one of
    /// these pages, since a row begins where the one before it ends.
    pub fn spot(&self, offset: Point, among: Option<Range<usize>>) -> Spot {
        let middle = Point::new(offset.x + self.pane.width / 2.0, offset.y);
        let Some((page, x, y)) = self.to_page(middle) else { return Spot::default() };
        match among {
            Some(among) if self.paged && !among.contains(&page) && !among.is_empty() => {
                let page = self.pages[among.start];
                let on = |at: f64, from: f64| (at - from) / self.scale;
                Spot { page: among.start, x: on(middle.x, page.x0), y: on(middle.y, page.y0) }
            }
            _ => Spot { page, x, y },
        }
    }
}

/// The same area in pieces that do not lie on each other, so that a colour one can see
/// through is nowhere put on twice. Formulas make the lines of a paper reach into each
/// other. The pieces meet on pixels of the screen, so that no line is seen between them.
pub fn apart(rects: impl IntoIterator<Item = Rect>, device: f64) -> Vec<Rect> {
    let snap = |y: f64| (y * device).round() / device;
    let rects: Vec<_> = rects.into_iter().map(|r| Rect::new(r.x0, snap(r.y0), r.x1, snap(r.y1))).collect();
    let mut edges: Vec<_> = rects.iter().flat_map(|rect| [rect.y0, rect.y1]).collect();
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    let mut pieces: Vec<Rect> = Vec::new();
    for (top, bottom) in edges.iter().copied().zip(edges.iter().copied().skip(1)) {
        let mut parts: Vec<_> = rects.iter().filter(|rect| rect.y0 <= top && rect.y1 >= bottom).collect();
        parts.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let begun = pieces.len();
        for part in parts {
            match pieces[begun..].last_mut() {
                Some(piece) if part.x0 <= piece.x1 => piece.x1 = piece.x1.max(part.x1),
                _ => pieces.push(Rect::new(part.x0, top, part.x1, bottom)),
            }
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTER: (f64, f64) = (612.0, 792.0);
    const PANE: Size = Size::new(900.0, 700.0);

    fn placed(pages: usize, fit: Fit, layout: Layout) -> Placement {
        Placement::of(&vec![LETTER; pages], fit, layout, PANE, 1.0)
    }

    const LAYOUTS: [Layout; 4] = [Layout::Continuous, Layout::Single, Layout::Spread, Layout::Book];

    #[test]
    fn a_spot_is_found_again_at_the_same_height() {
        for layout in LAYOUTS {
            for fit in [Fit::Width, Fit::Page, Fit::Zoom(1.37), Fit::Zoom(4.0)] {
                let placement = placed(90, fit, layout);
                for page in [0, 1, 7, 83, 89] {
                    let offset = placement.within(placement.on_sheet(page, 100.0, 333.3), page);
                    let spot = placement.spot(offset, Some(placement.companions(page)));
                    let back = placement.offset(spot);
                    assert!((back - offset).hypot() < 1e-6, "{layout:?} {fit:?} page {page}: {offset} {back}");
                }
            }
        }
    }

    #[test]
    fn a_point_goes_to_its_page_and_back_in_every_layout() {
        for layout in LAYOUTS {
            for device in [1.0, 1.25, 1.5] {
                let placement = Placement::of(&[LETTER; 5], Fit::Zoom(1.25), layout, PANE, device);
                for page in 0..5 {
                    let at = placement.on_sheet(page, 401.5, 77.25);
                    let (found, x, y) = placement.to_page(at).unwrap();
                    assert_eq!(found, page, "{layout:?}");
                    assert!((x - 401.5).abs() < 1e-9 && (y - 77.25).abs() < 1e-9);
                    let edge = placement.pages[page].x0 * device;
                    assert!((edge - edge.round()).abs() < 1e-9, "a page begins on a pixel of the screen");
                }
            }
        }
    }

    #[test]
    fn a_resize_there_and_back_changes_nothing() {
        let spot = Spot { page: 41, x: 306.0, y: 412.7 };
        let before = placed(90, Fit::Width, Layout::Continuous);
        let narrow = Placement::of(&[LETTER; 90], Fit::Width, Layout::Continuous, Size::new(420.0, 500.0), 1.0);
        assert_ne!(before.offset(spot), narrow.offset(spot));
        assert_eq!(before.offset(spot), placed(90, Fit::Width, Layout::Continuous).offset(spot));
    }

    #[test]
    fn a_paged_layout_shows_its_row_and_no_other() {
        for layout in [Layout::Single, Layout::Spread, Layout::Book] {
            for fit in [Fit::Page, Fit::Zoom(2.0)] {
                let placement = placed(7, fit, layout);
                for page in 0..7 {
                    for y in [-1e9, 0.0, 400.0, 1e9] {
                        let offset = placement.offset(Spot { page, x: 306.0, y });
                        let shown = placement.in_view(Rect::from_origin_size(offset, PANE));
                        assert_eq!(shown, placement.companions(page), "{layout:?} {fit:?} page {page} at {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_page_without_a_partner_stays_on_its_side() {
        let spread = placed(5, Fit::Page, Layout::Spread);
        assert_eq!(spread.companions(3), 2..4);
        assert_eq!(spread.companions(4), 4..5);
        assert_eq!(spread.pages[4].x0, spread.pages[2].x0);
        let book = placed(5, Fit::Page, Layout::Book);
        assert_eq!((book.companions(0), book.companions(2)), (0..1, 1..3));
        assert_eq!(book.pages[0].x0, book.pages[2].x0);
    }

    #[test]
    fn fitting_leaves_nothing_outside_the_pane() {
        for layout in LAYOUTS {
            let page = placed(6, Fit::Page, layout);
            let shown = page.pages[2];
            assert!(shown.height() <= PANE.height && shown.width() <= PANE.width);
            assert_eq!(placed(6, Fit::Width, layout).size.width, PANE.width);
        }
    }

    #[test]
    fn an_empty_document_has_no_place_to_go() {
        let placement = placed(0, Fit::Width, Layout::Spread);
        assert_eq!(placement.offset(Spot::default()), Point::ZERO);
        assert_eq!(placement.in_view(Rect::new(0.0, 0.0, 900.0, 700.0)), 0..0);
        assert_eq!(placement.to_page(Point::ZERO), None);
    }

    #[test]
    fn zoom_steps_go_both_ways_from_anywhere() {
        let placement = placed(1, Fit::Zoom(1.13), Layout::Continuous);
        assert_eq!((placement.next_zoom(true), placement.next_zoom(false)), (1.25, 1.1));
        assert_eq!(placed(1, Fit::Zoom(5.0), Layout::Continuous).next_zoom(true), 5.0);
        let poster = Placement::of(&[(2384.0, 3370.0)], Fit::Page, Layout::Single, Size::new(600.0, 500.0), 1.0);
        assert!(poster.zoom() < LEAST_ZOOM && poster.next_zoom(false) == poster.zoom());
    }

    #[test]
    fn lines_that_reach_into_each_other_are_covered_once() {
        let lines = [
            Rect::new(10.0, 0.2, 90.0, 12.4),
            Rect::new(10.0, 10.1, 50.0, 22.0),
            Rect::new(50.0, 9.0, 90.0, 21.0),
            Rect::new(10.0, 40.0, 30.0, 50.0),
            Rect::new(60.0, 40.0, 90.0, 50.0),
        ];
        for device in [1.0, 1.25, 1.5] {
            let pieces = apart(lines, device);
            for (index, piece) in pieces.iter().enumerate() {
                assert!(piece.width() > 0.0 && piece.height() > 0.0);
                let others = pieces[index + 1..].iter();
                assert_eq!(others.map(|other| piece.intersect(*other).area()).sum::<f64>(), 0.0, "at {device}");
            }
            // Every place well inside a line is in a piece, and none between the last two.
            for line in lines {
                for at in [(0.02, 0.1), (0.5, 0.5), (0.98, 0.9)] {
                    let at = Point::new(line.x0 + at.0 * line.width(), line.y0 + at.1 * line.height());
                    assert!(pieces.iter().any(|piece| piece.contains(at)), "{at:?} at {device}");
                }
            }
            assert!(!pieces.iter().any(|piece| piece.contains(Point::new(45.0, 45.0))));
        }
        assert!(apart([], 1.0).is_empty());
    }
}
