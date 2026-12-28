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
