//! Selecting text on a typeset page and finding where it came from.
//!
//! Positions are in page points from the top-left corner. A place between
//! glyphs is a *slot*: slot `n` lies before glyph `n` in the order the page
//! draws them, which for running text is reading order.

use std::ops::Range;

use super::engine::Build;
use super::mapping::{GlyphTarget, PageMapping, UnmappedReason};
use super::normalize::display_text;
use super::pdf::{PageGlyph, PageRect};

/// One page of a build: its size, glyphs and their sources.
pub struct PageView {
    pub width: f64,
    pub height: f64,
    pub mapping: PageMapping,
}

/// A place in the text of a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PagePoint {
    pub page: usize,
    pub slot: usize,
}

/// A stretch of text, possibly over several pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageSpan {
    pub start: PagePoint,
    pub end: PagePoint,
}

impl PageSpan {
    pub fn between(a: PagePoint, b: PagePoint) -> Self {
        Self { start: a.min(b), end: a.max(b) }
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// Where text on a page came from: byte ranges in the build's source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceSpan {
    pub range: Range<usize>,
}

impl PageView {
    pub fn new((width, height): (f64, f64), mapping: PageMapping) -> Self {
        Self { width, height, mapping }
    }

    fn glyphs(&self) -> &[PageGlyph] {
        &self.mapping.glyphs
    }

    /// The glyph nearest to a point. Being on the right line counts for more
    /// than being close along it.
    fn nearest(&self, x: f64, y: f64) -> Option<usize> {
        let distance = |glyph: &PageGlyph| {
            let rect = &glyph.bbox;
            let dx = (rect.x0 - x).max(x - rect.x1).max(0.0);
            let dy = (rect.y0 - y).max(y - rect.y1).max(0.0);
            dx * dx + 16.0 * dy * dy
        };
        let glyphs = self.glyphs().iter().enumerate();
        glyphs.min_by(|a, b| distance(a.1).total_cmp(&distance(b.1))).map(|(index, _)| index)
    }

    /// The slot nearest to a point.
    pub fn slot_at(&self, x: f64, y: f64) -> Option<usize> {
        let index = self.nearest(x, y)?;
        let glyph = &self.glyphs()[index];
        Some(if x > glyph.origin_x + glyph.advance / 2.0 { index + 1 } else { index })
    }

    /// Whether a point is on text, with a little room around it.
    pub fn is_on_text(&self, x: f64, y: f64) -> bool {
        self.nearest(x, y).is_some_and(|index| self.glyphs()[index].bbox.distance_sq(x, y) <= 16.0)
    }

    /// The source of the glyph at a point, or of the nearest one that has a
    /// source on the same word or line. `None` when that is not certain enough
    /// to act on.
    pub fn source_at(&self, x: f64, y: f64) -> Option<Range<usize>> {
        if !self.is_on_text(x, y) {
            return None;
        }
        let index = self.nearest(x, y)?;
        let line = self.glyphs()[index].origin_y;
        let on_line = |i: &usize| (self.glyphs()[*i].origin_y - line).abs() < 0.5 * self.glyphs()[index].size;
        // Generated text, such as “Theorem 1.”, stands for what follows it.
        let after = (index..self.glyphs().len()).take_while(on_line);
        let before = (0..index).rev().take_while(on_line);
        after.chain(before).find_map(|i| self.source_of(i))
    }

    fn source_of(&self, index: usize) -> Option<Range<usize>> {
        match &self.mapping.targets[index] {
            GlyphTarget::Source { range, .. } => Some(range.clone()),
            GlyphTarget::Unmapped { .. } => None,
        }
    }

    fn slots(&self, span: &PageSpan, page: usize) -> Range<usize> {
        let end = self.glyphs().len();
        let from = if page == span.start.page { span.start.slot.min(end) } else { 0 };
        let to = if page == span.end.page { span.end.slot.min(end) } else { end };
        if (span.start.page..=span.end.page).contains(&page) { from..to.max(from) } else { 0..0 }
    }

    /// Whether glyph `next` starts a new line after glyph `index`.
    fn breaks_line(&self, index: usize, next: usize) -> bool {
        let (a, b) = (&self.glyphs()[index], &self.glyphs()[next]);
        let size = a.size.max(b.size);
        // Scripts and fractions leave the baseline but overlap the line.
        let apart = b.bbox.y0 > a.bbox.y1 || a.bbox.y0 > b.bbox.y1;
        apart || (b.origin_x < a.origin_x - 2.0 * size && (b.origin_y - a.origin_y).abs() > 0.4 * size)
    }

    /// The rectangles that cover the glyphs in `slots`, one per line.
    pub fn line_rects(&self, slots: Range<usize>) -> Vec<PageRect> {
        let mut rects: Vec<PageRect> = Vec::new();
        let mut previous: Option<usize> = None;
        for index in slots {
            let glyph = &self.glyphs()[index];
            match (previous, rects.last_mut()) {
                (Some(p), Some(rect)) if !self.breaks_line(p, index) => *rect = rect.union(&glyph.bbox),
                _ => rects.push(glyph.bbox),
            }
            previous = Some(index);
        }
        rects
    }

    fn text(&self, slots: Range<usize>, out: &mut String) {
        let mut raw = String::new();
        let mut previous: Option<usize> = None;
        for index in slots {
            let glyph = &self.glyphs()[index];
            if let Some(p) = previous {
                let last = &self.glyphs()[p];
                if self.breaks_line(p, index) {
                    let hyphen =
                        self.mapping.targets[p] == GlyphTarget::Unmapped { reason: UnmappedReason::Hyphenation };
                    if hyphen {
                        raw.pop();
                    } else {
                        raw.push(' ');
                    }
                } else if glyph.origin_x - (last.origin_x + last.advance) > 0.16 * last.size.min(glyph.size) {
                    raw.push(' ');
                }
            }
            raw.push_str(glyph.text.as_deref().unwrap_or(""));
            previous = Some(index);
        }
        out.push_str(&display_text(&raw));
    }
}

impl Build {
    /// The place in the text nearest to a point on a page.
    pub fn point_at(&self, page: usize, x: f64, y: f64) -> Option<PagePoint> {
        let slot = self.pages.get(page)?.slot_at(x, y)?;
        Some(PagePoint { page, slot })
    }

    /// The rectangles that cover `span` on one page.
    pub fn span_rects(&self, span: &PageSpan, page: usize) -> Vec<PageRect> {
        self.pages.get(page).map(|view| view.line_rects(view.slots(span, page))).unwrap_or_default()
    }

    /// The text of `span`, as it reads on the page.
    pub fn span_text(&self, span: &PageSpan) -> String {
        let mut text = String::new();
        for (index, view) in self.pages.iter().enumerate().take(span.end.page + 1).skip(span.start.page) {
            if !text.is_empty() {
                text.push(' ');
            }
            view.text(view.slots(span, index), &mut text);
        }
        text
    }

    /// The source `span` was typeset from: from the first to the last of its
    /// glyphs that have one. `None` when it holds generated text only.
    pub fn span_source(&self, span: &PageSpan) -> Option<SourceSpan> {
        let mut found: Option<Range<usize>> = None;
        for (index, view) in self.pages.iter().enumerate().take(span.end.page + 1).skip(span.start.page) {
            for range in view.slots(span, index).filter_map(|slot| view.source_of(slot)) {
                found = Some(match found {
                    Some(all) => all.start.min(range.start)..all.end.max(range.end),
                    None => range,
                });
            }
        }
        found.map(|range| SourceSpan { range })
    }

    /// The text typeset from `range` of the source, from its first to its last
    /// glyph.
    pub fn span_of_source(&self, range: &Range<usize>) -> Option<PageSpan> {
        let mut first: Option<PagePoint> = None;
        let mut last: Option<PagePoint> = None;
        for (page, view) in self.pages.iter().enumerate() {
            for slot in 0..view.glyphs().len() {
                if view.source_of(slot).is_some_and(|s| s.start < range.end && s.end > range.start) {
                    first.get_or_insert(PagePoint { page, slot });
                    last = Some(PagePoint { page, slot: slot + 1 });
                }
            }
        }
        Some(PageSpan { start: first?, end: last? })
    }

    /// The first line at or below a height on a page that has a source: the
    /// source offset and the line's height. Used to keep the reader's place.
    pub fn anchor_below(&self, page: usize, y: f64) -> Option<(usize, usize, f64)> {
        self.pages.iter().enumerate().skip(page).find_map(|(index, view)| {
            let from = if index == page { y } else { 0.0 };
            let glyphs = view.glyphs().iter().enumerate();
            glyphs
                .filter(|(_, glyph)| glyph.bbox.y0 >= from)
                .find_map(|(slot, glyph)| view.source_of(slot).map(|range| (range.start, index, glyph.bbox.y0)))
        })
    }

    /// Where the text nearest to a source offset is: its page and height.
    pub fn place_of(&self, offset: usize) -> Option<(usize, f64)> {
        let mut best: Option<(usize, usize, f64)> = None;
        for (page, view) in self.pages.iter().enumerate() {
            for (slot, glyph) in view.glyphs().iter().enumerate() {
                let Some(range) = view.source_of(slot) else { continue };
                let distance = if range.contains(&offset) { 0 } else { range.start.abs_diff(offset) };
                if best.is_none_or(|(least, ..)| distance < least) {
                    best = Some((distance, page, glyph.bbox.y0));
                }
            }
        }
        best.map(|(_, page, y)| (page, y))
    }
}
