//! Selecting text on a typeset page and finding where it came from.
//!
//! Positions are in page points from the top-left corner. A place between
//! glyphs is a *slot*: slot `n` lies before glyph `n` in the order the page
//! draws them, which for running text is reading order.

use std::ops::Range;
use std::path::Path;
use std::sync::OnceLock;

use super::engine::{Build, Source};
use super::mapping::{GlyphTarget, PageMapping, UnmappedReason};
use super::normalize::display_text;
use super::pdf::{PageGlyph, PageRect};

/// One page of a build: its size, glyphs and their sources.
pub struct PageView {
    pub width: f64,
    pub height: f64,
    glyphs: Leaves,
}

enum Leaves {
    Read(PageMapping),
    /// They are read when somebody looks at the page. A long paper gets new pages
    /// with every edit, and most of them nobody looks at.
    Folded {
        page: PackedPage,
        read: OnceLock<PageMapping>,
    },
}

/// The glyphs of a page that are not read yet.
pub trait Packed: Send + Sync {
    fn unpack(&self) -> PageMapping;
    /// Which bytes of which files something on the page came from: for each file
    /// everything lies in one stretch.
    fn reach(&self) -> &[SourceSpan];
}

pub type PackedPage = Box<dyn Packed>;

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

/// Where text on a page came from: a stretch of one of the build's sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceSpan {
    /// Index of the file in the build's sources.
    pub file: usize,
    /// In bytes.
    pub range: Range<usize>,
}

/// A line on a page with the place in the source it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub file: usize,
    pub offset: usize,
    pub page: usize,
    pub y: f64,
}

impl PageView {
    pub fn new((width, height): (f64, f64), mapping: PageMapping) -> Self {
        Self { width, height, glyphs: Leaves::Read(mapping) }
    }

    pub fn packed((width, height): (f64, f64), page: PackedPage) -> Self {
        Self { width, height, glyphs: Leaves::Folded { page, read: OnceLock::new() } }
    }

    pub fn mapping(&self) -> &PageMapping {
        match &self.glyphs {
            Leaves::Read(mapping) => mapping,
            Leaves::Folded { page, read } => read.get_or_init(|| page.unpack()),
        }
    }

    pub fn glyphs(&self) -> &[PageGlyph] {
        &self.mapping().glyphs
    }

    /// How far a stretch of a file is at least from everything on this page, or
    /// nothing if no text of the file is here. Of a page that was read it is not
    /// known without looking.
    fn is_at_least_from(&self, file: usize, range: &Range<usize>) -> Option<usize> {
        let Leaves::Folded { page, .. } = &self.glyphs else { return Some(0) };
        let reach = page.reach().iter().find(|reach| reach.file == file)?;
        let (before, after) =
            (reach.range.start.saturating_sub(range.end), range.start.saturating_sub(reach.range.end));
        Some(before.max(after))
    }

    /// Whether the page may have something of a file that is none of these.
    fn may_have_others(&self, files: &[usize]) -> bool {
        match &self.glyphs {
            Leaves::Read(_) => true,
            Leaves::Folded { page, .. } => page.reach().iter().any(|reach| !files.contains(&reach.file)),
        }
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

    /// The glyph that a point beside the text means. The end of a proof is often a short
    /// line, and then the next column is nearer than the last word of its own.
    fn nearest_in_column(&self, x: f64, y: f64) -> Option<usize> {
        let size = self.glyphs()[self.nearest(x, y)?].size;
        // The more lines leave the same space blank, the surer it is one between columns.
        // Where a heading or a wide formula is near, only the closest lines tell.
        let reaches = [40.0, 20.0, 10.0, 5.0, 2.0];
        let (from, to) = reaches.iter().find_map(|lines| self.column_at(x, y, lines * size, 0.8 * size))?;
        let glyphs = self.glyphs().iter().enumerate();
        let distance = |glyph: &PageGlyph| {
            let rect = &glyph.bbox;
            let dx = (rect.x0 - x).max(x - rect.x1).max(0.0);
            let dy = (rect.y0 - y).max(y - rect.y1).max(0.0);
            dx * dx + 2500.0 * dy * dy
        };
        glyphs
            .filter(|(_, glyph)| (from..to).contains(&glyph.bbox.center().0))
            .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))
            .map(|(index, _)| index)
    }

    /// From where to where the column at a point goes, if the lines within `reach` of it
    /// leave a space of at least `narrowest` blank from top to bottom.
    fn column_at(&self, x: f64, y: f64, reach: f64, narrowest: f64) -> Option<(f64, f64)> {
        let near =
            self.glyphs().iter().map(|glyph| &glyph.bbox).filter(|rect| rect.y1 > y - reach && rect.y0 < y + reach);
        let mut taken: Vec<(f64, f64)> = near.map(|rect| (rect.x0, rect.x1)).collect();
        taken.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut gaps = Vec::new();
        let mut end = taken.first()?.1;
        for (from, to) in taken {
            if from - end >= narrowest {
                gaps.push((end + from) / 2.0);
            }
            end = end.max(to);
        }
        let from = gaps.iter().rfind(|gap| **gap <= x).copied();
        let to = gaps.iter().find(|gap| **gap > x).copied();
        (!gaps.is_empty()).then(|| (from.unwrap_or(f64::NEG_INFINITY), to.unwrap_or(f64::INFINITY)))
    }

    /// The slot nearest to a point.
    pub fn slot_at(&self, x: f64, y: f64) -> Option<usize> {
        let mut index = self.nearest(x, y)?;
        if self.glyphs()[index].bbox.distance_sq(x, y) > 0.0 {
            index = self.nearest_in_column(x, y).unwrap_or(index);
        }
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
    pub fn source_at(&self, x: f64, y: f64) -> Option<SourceSpan> {
        if !self.is_on_text(x, y) {
            return None;
        }
        let index = self.nearest(x, y)?;
        let line = self.glyphs()[index].origin_y;
        let on_line = |i: &usize| (self.glyphs()[*i].origin_y - line).abs() < 0.5 * self.glyphs()[index].size;
        // Generated text, such as “Theorem 1.”, stands for what follows it.
        let after = (index..self.glyphs().len()).take_while(on_line);
        let before = (0..index).rev().take_while(on_line);
        // In a table of contents all of the line is from somewhere else.
        let elsewhere = || {
            let (file, range, _) = self.origin_of(index)?;
            Some(SourceSpan { file, range: range.clone() })
        };
        after.chain(before).find_map(|i| self.source_of(i)).or_else(elsewhere)
    }

    /// Where a glyph came from, and whether it is only there once more.
    fn origin_of(&self, index: usize) -> Option<(usize, &Range<usize>, bool)> {
        match &self.mapping().targets[index] {
            GlyphTarget::Source { file, range, is_echo, .. } => Some((*file, range, *is_echo)),
            GlyphTarget::Unmapped { .. } => None,
        }
    }

    fn range_of(&self, index: usize) -> Option<(usize, &Range<usize>)> {
        self.origin_of(index).filter(|(.., is_echo)| !is_echo).map(|(file, range, _)| (file, range))
    }

    fn source_of(&self, index: usize) -> Option<SourceSpan> {
        self.range_of(index).map(|(file, range)| SourceSpan { file, range: range.clone() })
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

    /// Whether what lies between two glyphs of a line is the space between two columns,
    /// which no line above or below it reaches into. A wide space within a line is not.
    fn is_gutter(&self, index: usize, next: usize) -> bool {
        const NARROWEST: f64 = 0.8;
        let (a, b) = (&self.glyphs()[index], &self.glyphs()[next]);
        let (from, to, size) = (a.bbox.x1, b.bbox.x0, a.size.max(b.size));
        if to - from < NARROWEST * size {
            return false;
        }
        let (top, bottom) = (a.bbox.y0.min(b.bbox.y0) - 1.5 * size, a.bbox.y1.max(b.bbox.y1) + 1.5 * size);
        let is_between = |glyph: &PageGlyph| {
            let rect = &glyph.bbox;
            rect.x1 > from + 0.1 && rect.x0 < to - 0.1 && rect.y1 > top && rect.y0 < bottom
        };
        !self.glyphs().iter().any(is_between)
    }

    /// What is to be coloured for a glyph. A large integral, sum or bracket of TeX hangs
    /// below its origin, so its usual box is above it. Its outline says where it is.
    /// The second value says whether this is such a glyph.
    fn body(&self, index: usize) -> (PageRect, bool) {
        const ROOM: f64 = 0.3;
        let PageGlyph { bbox, ink, size, .. } = &self.glyphs()[index];
        match ink {
            Some(ink) if ink.y0 < bbox.y0 - ROOM * size || ink.y1 > bbox.y1 + ROOM * size => {
                (PageRect::new(bbox.x0.min(ink.x0), ink.y0, bbox.x1.max(ink.x1), ink.y1), true)
            }
            _ => (*bbox, false),
        }
    }

    /// Whether glyph `next` is on the line of glyph `index`, for what is coloured.
    fn goes_on(&self, index: usize, next: usize) -> bool {
        let (a, b) = (&self.glyphs()[index], &self.glyphs()[next]);
        let ((one, is_large), (other, is_next_large)) = (self.body(index), self.body(next));
        if !is_large && !is_next_large {
            return !self.breaks_line(index, next) && !self.is_gutter(index, next);
        }
        let size = a.size.max(b.size);
        // The line above may reach a little into a large sign.
        let shared = one.y1.min(other.y1) - one.y0.max(other.y0);
        shared > 0.3 * size && b.origin_x > a.origin_x - 2.0 * size && !self.is_gutter(index, next)
    }

    /// The rectangles that cover the glyphs in `slots`, one per line of a column.
    pub fn line_rects(&self, slots: Range<usize>) -> Vec<PageRect> {
        let mut rects: Vec<PageRect> = Vec::new();
        let mut previous: Option<usize> = None;
        for index in slots {
            let body = self.body(index).0;
            match (previous, rects.last_mut()) {
                (Some(p), Some(rect)) if self.goes_on(p, index) => *rect = rect.union(&body),
                _ => rects.push(body),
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
                        self.mapping().targets[p] == GlyphTarget::Unmapped { reason: UnmappedReason::Hyphenation };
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
    /// glyphs that have one. `None` when it holds generated text only, and when
    /// it goes from one file into another.
    pub fn span_source(&self, span: &PageSpan) -> Option<SourceSpan> {
        let mut found: Option<SourceSpan> = None;
        for (index, view) in self.pages.iter().enumerate().take(span.end.page + 1).skip(span.start.page) {
            for one in view.slots(span, index).filter_map(|slot| view.source_of(slot)) {
                found = Some(match found {
                    Some(all) if all.file != one.file => return None,
                    Some(all) => {
                        let range = all.range.start.min(one.range.start)..all.range.end.max(one.range.end);
                        SourceSpan { range, ..all }
                    }
                    None => one,
                });
            }
        }
        found
    }

    /// The same for each of the files that `span` was typeset from.
    pub fn span_parts(&self, span: &PageSpan) -> Vec<SourceSpan> {
        let mut parts: Vec<SourceSpan> = Vec::new();
        for (index, view) in self.pages.iter().enumerate().take(span.end.page + 1).skip(span.start.page) {
            for one in view.slots(span, index).filter_map(|slot| view.source_of(slot)) {
                match parts.iter_mut().find(|part| part.file == one.file) {
                    Some(part) => {
                        part.range = part.range.start.min(one.range.start)..part.range.end.max(one.range.end);
                    }
                    None => parts.push(one),
                }
            }
        }
        parts
    }

    /// The files that `span` was typeset from.
    pub fn files_of(&self, span: &PageSpan) -> Vec<usize> {
        let mut files = Vec::new();
        for (index, view) in self.pages.iter().enumerate().take(span.end.page + 1).skip(span.start.page) {
            for source in view.slots(span, index).filter_map(|slot| view.source_of(slot)) {
                if !files.contains(&source.file) {
                    files.push(source.file);
                }
            }
        }
        files
    }

    /// The text typeset from a stretch of source, from its first to its last
    /// glyph.
    pub fn span_of_source(&self, source: &SourceSpan) -> Option<PageSpan> {
        self.spans_of_sources(std::slice::from_ref(source)).pop().flatten()
    }

    /// The same for many at once, which takes one way through the pages.
    pub fn spans_of_sources(&self, sources: &[SourceSpan]) -> Vec<Option<PageSpan>> {
        let mut found: Vec<Option<PageSpan>> = vec![None; sources.len()];
        // For each file by where they begin, with how far those up to there reach.
        let mut order: Vec<Vec<(usize, usize)>> = vec![Vec::new(); self.sources.len()];
        for (index, source) in sources.iter().enumerate().filter(|(_, source)| source.file < self.sources.len()) {
            order[source.file].push((index, source.range.end));
        }
        for one in &mut order {
            one.sort_by_key(|(index, _)| sources[*index].range.start);
            let mut reach = 0;
            for (_, end) in one {
                reach = reach.max(*end);
                *end = reach;
            }
        }
        let is_on =
            |view: &PageView| sources.iter().any(|source| view.is_at_least_from(source.file, &source.range) == Some(0));
        for (page, view) in self.pages.iter().enumerate().filter(|(_, view)| is_on(view)) {
            for slot in 0..view.glyphs().len() {
                let Some((file, range)) = view.range_of(slot) else { continue };
                let Some(order) = order.get(file) else { continue };
                let below = order.partition_point(|(index, _)| sources[*index].range.start < range.end);
                for (index, _) in order[..below].iter().rev().take_while(|(_, reach)| *reach > range.start) {
                    if sources[*index].range.end > range.start {
                        let end = PagePoint { page, slot: slot + 1 };
                        let span = found[*index].get_or_insert(PageSpan { start: PagePoint { page, slot }, end });
                        span.end = end;
                    }
                }
            }
        }
        found
    }

    /// Where each glyph of a passage came from, of those that have a source.
    pub fn sources_of(&self, span: &PageSpan) -> Vec<SourceSpan> {
        let pages = self.pages.iter().enumerate().take(span.end.page + 1).skip(span.start.page);
        pages.flat_map(|(page, view)| view.slots(span, page).filter_map(|slot| view.source_of(slot))).collect()
    }

    /// The lines at or below a height on a page that have a source: the first of
    /// each file, from the top. Used to keep the reader's place.
    pub fn anchors_below(&self, page: usize, y: f64) -> Vec<Anchor> {
        let mut anchors: Vec<Anchor> = Vec::new();
        for (index, view) in self.pages.iter().enumerate().skip(page) {
            let known: Vec<usize> = anchors.iter().map(|anchor| anchor.file).collect();
            if !view.may_have_others(&known) {
                continue;
            }
            let from = if index == page { y } else { 0.0 };
            for (slot, glyph) in view.glyphs().iter().enumerate().filter(|(_, glyph)| glyph.bbox.y0 >= from) {
                let Some(source) = view.source_of(slot) else { continue };
                if anchors.iter().all(|anchor| anchor.file != source.file) {
                    anchors.push(Anchor {
                        file: source.file,
                        offset: source.range.start,
                        page: index,
                        y: glyph.bbox.y0,
                    });
                }
            }
            if anchors.len() == self.sources.len() {
                break;
            }
        }
        anchors
    }

    /// Where the text nearest to an offset in a file is: its page and height. A
    /// file that is included more than once is there more than once; then the
    /// place nearest to page `near` counts.
    pub fn place_of(&self, file: usize, offset: usize, near: usize) -> Option<(usize, f64)> {
        let mut best: Option<((usize, usize, usize), usize, f64)> = None;
        // The likely pages first. The others need not even be read then.
        let mut pages: Vec<(usize, usize, usize)> = Vec::new();
        for (page, view) in self.pages.iter().enumerate() {
            pages
                .extend(view.is_at_least_from(file, &(offset..offset)).map(|least| (least, page.abs_diff(near), page)));
        }
        pages.sort_unstable();
        for (least, far, page) in pages {
            if best.is_some_and(|((apart, by, _), ..)| (apart, by) < (least, far)) {
                break;
            }
            let view = &self.pages[page];
            for (slot, glyph) in view.glyphs().iter().enumerate() {
                let Some((_, range)) = view.range_of(slot).filter(|(of, _)| *of == file) else { continue };
                let apart = if range.contains(&offset) { 0 } else { range.start.abs_diff(offset) };
                // The number of a figure is from all of the figure.
                let distance = (apart, far, range.len());
                if best.is_none_or(|(found, ..)| distance < found) {
                    best = Some((distance, page, glyph.bbox.y0));
                }
            }
        }
        best.map(|(_, page, y)| (page, y))
    }

    /// The main document as it was compiled.
    pub fn main(&self) -> Option<&Source> {
        self.sources.first()
    }

    /// The index of a file among the sources.
    pub fn file_of(&self, path: &Path) -> Option<usize> {
        self.sources.iter().position(|source| source.path == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of glyphs of ten points, six wide, set line by line, one column after the
    /// other. Each column is the lines and where it begins.
    fn page(columns: &[(f64, &[&str])]) -> PageView {
        let mut glyphs = Vec::new();
        for (left, lines) in columns {
            for (row, line) in lines.iter().enumerate() {
                for (at, char) in line.chars().enumerate().filter(|(_, char)| *char != ' ') {
                    let (x, y) = (left + 6.0 * at as f64, 100.0 + 12.0 * row as f64);
                    glyphs.push(PageGlyph {
                        index: glyphs.len() as u32,
                        text: Some(char.to_string()),
                        char_code: 0,
                        font: 1,
                        size: 10.0,
                        origin_x: x,
                        origin_y: y,
                        advance: 6.0,
                        bbox: PageRect::new(x, y - 7.5, x + 6.0, y + 2.5),
                        ink: None,
                    });
                }
            }
        }
        let targets = glyphs.iter().map(|_| GlyphTarget::Unmapped { reason: UnmappedReason::Generated }).collect();
        PageView::new((612.0, 792.0), PageMapping { page: 0, glyphs, targets, stats: Default::default() })
    }

    /// Sixty points wide each, ten apart. The first one ends with a short line.
    const LEFT: &[&str] = &["The image", "of a set", "that is not", "large. A", "norm."];
    const RIGHT: &[&str] = &["Under the", "assumption", "there is a", "bound for", "all of it", "and more."];

    fn text(page: &PageView, from: (f64, f64), to: (f64, f64)) -> String {
        let (from, to) = (page.slot_at(from.0, from.1).unwrap(), page.slot_at(to.0, to.1).unwrap());
        let mut out = String::new();
        page.text(from.min(to)..from.max(to), &mut out);
        out
    }

    #[test]
    fn a_point_beside_a_short_line_stays_in_its_column() {
        let page = page(&[(72.0, LEFT), (148.0, RIGHT)]);
        // Behind "norm.", much nearer to the other column. Then below it, where the first
        // column is blank and the other one goes on.
        for end in [(137.0, 146.0), (137.0, 159.0), (100.0, 240.0)] {
            assert_eq!(text(&page, (72.0, 124.0), end), "that is not large. A norm.", "{end:?}");
        }
        assert_eq!(text(&page, (149.0, 148.0), (300.0, 158.0)), "all of it and more.");
    }

    #[test]
    fn a_selection_covers_the_lines_of_its_columns_and_not_what_is_between() {
        let page = page(&[(72.0, LEFT), (148.0, RIGHT)]);
        let slots = page.slot_at(72.0, 146.0).unwrap()..page.slot_at(205.0, 98.0).unwrap();
        let rects = page.line_rects(slots);
        assert_eq!(rects.len(), 2, "{rects:?}");
        // Also where a line of one column is followed by one of the same height in the other.
        let level = self::page(&[(72.0, &["that"]), (148.0, &["there"])]);
        assert_eq!(level.line_rects(0..9).len(), 2);
    }

    #[test]
    fn a_wide_space_in_a_line_is_no_gutter() {
        let page = page(&[(72.0, &["a      b", "between them", "a      b"])]);
        let line = page.slot_at(72.0, 124.0).unwrap();
        assert_eq!(page.line_rects(line..line + 2).len(), 1);
        assert_eq!(page.slot_at(76.0, 124.0), Some(line + 1));
    }

    /// As in `F = 2 ∫ f dm` with the integral of TeX's font for large signs, whose origin
    /// is at its top.
    #[test]
    fn a_large_sign_is_covered_where_it_is() {
        let mut page = page(&[(72.0, &["we get", "F=2 S fdm", "and more"])]);
        let sign = page.glyphs().iter().position(|glyph| glyph.text.as_deref() == Some("S")).unwrap();
        let Leaves::Read(mapping) = &mut page.glyphs else { panic!("it was just made") };
        let glyph = &mut mapping.glyphs[sign];
        glyph.origin_y -= 13.6;
        (glyph.bbox.y0, glyph.bbox.y1) = (glyph.bbox.y0 - 13.6, glyph.bbox.y1 - 13.6);
        glyph.ink = Some(PageRect::new(glyph.bbox.x0, 99.5, glyph.bbox.x1 + 4.0, 121.0));
        let rects = page.line_rects(0..page.glyphs().len());
        assert_eq!(rects.len(), 3, "{rects:?}");
        assert_eq!((rects[0].y0, rects[0].y1), (92.5, 102.5));
        assert_eq!((rects[1].x0, rects[1].y0, rects[1].y1), (72.0, 99.5, 121.0));
        assert_eq!((rects[2].y0, rects[2].y1), (116.5, 126.5));
        // Alone it is covered too.
        assert_eq!(page.line_rects(sign..sign + 1)[0].y1, 121.0);
    }
}
