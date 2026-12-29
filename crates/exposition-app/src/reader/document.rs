//! A paper as the reader sees it, whether it was typeset here or is a file of
//! someone else's: its pages, their text, their links and its bookmarks.
//!
//! The text of a page is read when the page is first drawn or searched, on the
//! thread that does so. The window only ever looks at what is there.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};

use exposition_workspace::files::ContentHash;
use exposition_workspace::tex::mapping::{GlyphTarget, MappingStats, PageMapping, UnmappedReason};
use exposition_workspace::tex::page::PageView;
use exposition_workspace::tex::pdf::{PageGlyph, PdfDocument, PdfError};
use exposition_workspace::tex::{Build, PagePoint, PageRect, PageSpan};

use super::links::{Destinations, Heading, Link, Target};
use super::text::{self, PageText};

enum Source {
    Build(Arc<Build>),
    File(PdfDocument),
}

struct Leaf {
    /// The text with its places. A build brings its own.
    view: Option<PageView>,
    text: PageText,
    links: Vec<Link>,
}

/// In points: 350 metres, far beyond any paper, so that no sum of pixels runs
/// over.
const LONGEST_SIDE: f64 = 1e6;

pub struct Document {
    source: Source,
    pub sizes: Vec<(f64, f64)>,
    pub headings: Vec<Heading>,
    /// Tells this version of the paper from others.
    pub fingerprint: String,
    destinations: Destinations,
    leaves: Vec<OnceLock<Leaf>>,
}

impl Document {
    pub fn of_build(build: Arc<Build>) -> Self {
        let sizes = build.pages.iter().map(|page| (page.width, page.height)).collect();
        let sources: Vec<String> = build.sources.iter().map(|source| source.hash.to_string()).collect();
        let fingerprint = ContentHash::of(sources.join("\n").as_bytes()).to_string();
        Self::new(Source::Build(build), sizes, fingerprint)
    }

    /// Read a file, or say in a sentence why it cannot be read.
    pub fn open(bytes: Vec<u8>) -> Result<Self, String> {
        const DAMAGED: &str = "It is damaged, or it is not a PDF.";
        let read = || {
            let fingerprint = ContentHash::of(&bytes).to_string();
            let pdf = PdfDocument::open(bytes).map_err(|error| match error {
                PdfError::Encrypted(_) => "It is protected by a password.".to_owned(),
                _ => DAMAGED.to_owned(),
            })?;
            let bounded = |(width, height): (f64, f64)| (width.min(LONGEST_SIDE), height.min(LONGEST_SIDE));
            let sizes: Vec<_> =
                (0..pdf.page_count()).filter_map(|page| pdf.page_size(page).ok()).map(bounded).collect();
            if sizes.is_empty() {
                return Err("It has no pages.".to_owned());
            }
            Ok(Self::new(Source::File(pdf), sizes, fingerprint))
        };
        // A damaged file must not take the window with it.
        catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| Err(DAMAGED.to_owned()))
    }

    fn new(source: Source, sizes: Vec<(f64, f64)>, fingerprint: String) -> Self {
        let pdf = match &source {
            Source::Build(build) => build.document.syntax(),
            Source::File(pdf) => pdf.syntax(),
        };
        let destinations = Destinations::of(pdf);
        let headings = destinations.headings(pdf);
        let leaves = sizes.iter().map(|_| OnceLock::new()).collect();
        Self { source, sizes, headings, fingerprint, destinations, leaves }
    }

    pub fn pdf(&self) -> &PdfDocument {
        match &self.source {
            Source::Build(build) => &build.document,
            Source::File(pdf) => pdf,
        }
    }

    /// The build these pages are of, for a paper that was typeset here.
    pub fn build(&self) -> Option<&Arc<Build>> {
        match &self.source {
            Source::Build(build) => Some(build),
            Source::File(_) => None,
        }
    }

    /// Read the text and the links of a page unless they are there. This takes
    /// some milliseconds.
    pub fn load(&self, page: usize) -> &PageText {
        let leaf = self.leaves[page].get_or_init(|| {
            let read = || match &self.source {
                Source::Build(build) => {
                    let text = PageText::of(build.pages[page].glyphs());
                    Leaf { view: None, text, links: self.destinations.links(build.document.syntax(), page) }
                }
                Source::File(pdf) => {
                    let glyphs = pdf.extract_glyphs(page).unwrap_or_default();
                    let text = PageText::of(&glyphs);
                    let links = self.destinations.links(pdf.syntax(), page);
                    Leaf { view: Some(unmapped(self.sizes[page], page, glyphs)), text, links }
                }
            };
            let empty = || Leaf { view: None, text: PageText::default(), links: Vec::new() };
            catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| empty())
        });
        &leaf.text
    }

    pub fn is_loaded(&self, page: usize) -> bool {
        self.leaves.get(page).is_some_and(|leaf| leaf.get().is_some())
    }

    /// The text of a page with its places, once it was read.
    pub fn view(&self, page: usize) -> Option<&PageView> {
        match &self.source {
            Source::Build(build) => build.pages.get(page),
            Source::File(_) => self.leaves.get(page)?.get()?.view.as_ref(),
        }
    }

    pub fn link_at(&self, page: usize, x: f64, y: f64) -> Option<&Link> {
        let links = &self.leaves.get(page)?.get()?.links;
        links.iter().find(|link| link.areas.iter().any(|area| area.contains(x, y)))
    }

    /// The links of a page, once it was read.
    pub fn links(&self, page: usize) -> &[Link] {
        self.leaves.get(page).and_then(OnceLock::get).map_or(&[], |leaf| &leaf.links)
    }

    pub fn point_at(&self, page: usize, x: f64, y: f64) -> Option<PagePoint> {
        let slot = self.view(page)?.slot_at(x, y)?;
        Some(PagePoint { page, slot })
    }

    fn glyphs(&self, page: usize) -> &[PageGlyph] {
        self.view(page).map_or(&[], |view| view.glyphs())
    }

    /// Do something with the text of a page without keeping it. To look through all of a
    /// long paper once is no reason to hold all of it.
    pub fn passing<T>(&self, page: usize, then: impl FnOnce(&[PageGlyph]) -> T) -> T {
        if let Some(view) = self.view(page) {
            return then(view.glyphs());
        }
        let read = || self.pdf().extract_glyphs(page).unwrap_or_default();
        then(&catch_unwind(AssertUnwindSafe(read)).unwrap_or_default())
    }

    pub fn slots(&self, span: &PageSpan, page: usize) -> Range<usize> {
        let end = self.glyphs(page).len();
        if !(span.start.page..=span.end.page).contains(&page) {
            return 0..0;
        }
        let from = if page == span.start.page { span.start.slot.min(end) } else { 0 };
        let to = if page == span.end.page { span.end.slot.min(end) } else { end };
        from..to.max(from)
    }

    /// The rectangles that cover a stretch of text on one page.
    pub fn span_rects(&self, span: &PageSpan, page: usize) -> Vec<PageRect> {
        self.view(page).map(|view| view.line_rects(self.slots(span, page))).unwrap_or_default()
    }

    /// A stretch of text as it is copied.
    pub fn span_text(&self, span: &PageSpan) -> String {
        if let Source::Build(build) = &self.source {
            return build.span_text(span);
        }
        let pages = span.start.page..=span.end.page.min(self.sizes.len().saturating_sub(1));
        let parts = pages.map(|page| {
            self.load(page);
            text::copied(&self.glyphs(page)[self.slots(span, page)])
        });
        parts.filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// The word at a point.
    pub fn word_at(&self, page: usize, x: f64, y: f64) -> Option<PageSpan> {
        let view = self.view(page)?;
        if !view.is_on_text(x, y) {
            return None;
        }
        let glyphs = view.glyphs();
        let slot = view.slot_at(x, y)?;
        // The slot is the nearer side of the glyph that was hit.
        let hit = [slot.checked_sub(1), Some(slot)].into_iter().flatten().filter(|index| *index < glyphs.len());
        let index =
            hit.min_by(|a, b| glyphs[*a].bbox.distance_sq(x, y).total_cmp(&glyphs[*b].bbox.distance_sq(x, y)))?;
        let word = text::word_around(glyphs, index);
        Some(PageSpan { start: PagePoint { page, slot: word.start }, end: PagePoint { page, slot: word.end } })
    }

    /// The line of text that a link leads to: the first one below its place,
    /// and in its column when it names one.
    pub fn line_at(&self, target: &Target) -> Option<PageSpan> {
        let (page, top) = (target.page, target.y?);
        let left = target.x.unwrap_or(0.0) - 6.0;
        let view = self.view(page)?;
        let glyphs = view.glyphs();
        let below =
            glyphs.iter().enumerate().filter(|(_, glyph)| glyph.bbox.center().1 >= top && glyph.origin_x >= left);
        let highest = below.clone().map(|(_, glyph)| glyph).min_by(|a, b| a.bbox.y1.total_cmp(&b.bbox.y1))?;
        // A root sign or an exponent reaches higher than the line it is in.
        let last = highest.bbox.y1 + 0.9 * highest.size;
        let (first, start) = below
            .filter(|(_, glyph)| glyph.bbox.y1 <= last)
            .min_by(|a, b| a.1.origin_x.total_cmp(&b.1.origin_x).then(a.1.bbox.y1.total_cmp(&b.1.bbox.y1)))?;
        let on_line = |glyph: &PageGlyph| (glyph.origin_y - start.origin_y).abs() < 0.5 * start.size;
        // Limits and fractions are above and below their line, right beside it. The
        // next line of a text begins further back.
        let mut size = start.size;
        let mut goes_on = |at: usize| {
            let (before, after) = (&glyphs[at - 1], &glyphs[at]);
            size = size.max(before.size).max(after.size);
            let down = after.bbox.center().1 - before.bbox.center().1;
            let across = after.origin_x - before.bbox.x1.max(before.origin_x);
            let is_beside = down.abs() < 2.6 * size && (-2.2 * size..3.0 * size).contains(&across);
            on_line(before) && on_line(after) || is_beside
        };
        let from = (1..=first).rev().take_while(|at| goes_on(*at)).last().map_or(first, |at| at - 1);
        let to = (first + 1..glyphs.len()).take_while(|at| goes_on(*at)).last().unwrap_or(first);
        Some(PageSpan { start: PagePoint { page, slot: from }, end: PagePoint { page, slot: to + 1 } })
    }
}

/// Text that came from no source we know.
fn unmapped(size: (f64, f64), page: usize, glyphs: Vec<PageGlyph>) -> PageView {
    let targets = vec![GlyphTarget::Unmapped { reason: UnmappedReason::NoSourceLine }; glyphs.len()];
    PageView::new(size, PageMapping { page: page as u32, glyphs, targets, stats: MappingStats::default() })
}

#[cfg(test)]
pub mod tests {
    use super::super::text::Phrase;
    use super::*;

    /// A PDF from its objects, the first of which is the catalog.
    pub fn pdf_from(objects: &[&str]) -> Vec<u8> {
        let mut bytes = b"%PDF-1.7\n".to_vec();
        let mut places = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            places.push(bytes.len());
            // One byte for each character, so that every value can be written.
            bytes.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).chars().map(|c| c as u8));
        }
        let table = bytes.len();
        bytes.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for place in places {
            bytes.extend(format!("{place:010} 00000 n \n").bytes());
        }
        let size = objects.len() + 1;
        bytes.extend(format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n").bytes());
        bytes
    }

    fn content(text: &str) -> String {
        format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len())
    }

    /// Four pages with links of every kind and bookmarks. The last lies on its
    /// side, the third has no text.
    pub fn linked() -> Vec<u8> {
        let page = |rest: &str| format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] {rest} >>");
        let text = "/Resources << /Font << /F 12 0 R >> >>";
        let pages = [
            page(&format!("{text} /Contents 13 0 R /Annots [7 0 R 8 0 R 9 0 R 10 0 R]")),
            page(&format!("{text} /Contents 14 0 R /Annots 11 0 R")),
            page("/Annots [<< /Subtype /Link /Rect [72 700 172 712] /Dest [3 0 R /Fit] >>]"),
            page("/Rotate 90 /Annots [<< /Subtype /Link /Rect [72 700 172 712] /Dest [6 0 R /XYZ 100 500 0] >>]"),
        ];
        let first = content("BT /F 12 Tf 72 700 Td (The least period of the pair) Tj 0 -300 Td (and more) Tj ET");
        let second = content("BT /F 12 Tf 72 688 Td (Theorem 3.7 The least period) Tj ET");
        pdf_from(&[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 15 0 R /Dests << /old [5 0 R /FitH 600] >>
               /Names << /Dests << /Kids [<< /Names [(eq.2) << /D [4 0 R /XYZ 72 700 null] >>] >>] >> >> >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R] /Count 4 >>",
            &pages[0],
            &pages[1],
            &pages[2],
            &pages[3],
            "<< /Subtype /Link /Rect [72 700 172 712] /A << /S /GoTo /D (eq.2) >> >>",
            "<< /Subtype /Link /Rect [72 600 172 612] /Dest /old >>",
            "<< /Subtype /Link /Rect [72 400 172 424] /Dest [5 0 R /Fit]
               /QuadPoints [72 412 172 412 72 424 172 424 72 400 100 400 72 411 100 411] >>",
            "<< /Subtype /Link /Rect [72 300 172 312] /A << /S /GoTo /D [4 0 R /XYZ 0 0 0] >> >>",
            "[<< /Subtype /Link /Rect [0 0 612 792] /A << /S /URI /URI (https://example.invalid) >> >>
              << /Subtype /Link /Rect [0 0 612 792] /A << /S /Launch /F (cmd.exe) >> >>
              << /Subtype /Link /Rect [0 0 612 792] /A << /S /JavaScript /JS (app.alert(1)) >> >>
              << /Subtype /Link /Rect [0 0 612 792] /A << /S /GoToR /F (other.pdf) /D [0 /Fit] >> >>
              << /Subtype /Link /Rect [0 0 612 792] /Dest (missing) >>]",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
            &first,
            &second,
            "<< /First 16 0 R /Last 19 0 R >>",
            "<< /Title (One) /Dest [3 0 R /Fit] /Next 18 0 R /First 17 0 R >>",
            "<< /Title <FEFF005000E900720069006F006400730020201300200 3C9> /Dest (eq.2) >>",
            "<< /Title (Two) /Dest [5 0 R /Fit] /Next 19 0 R >>",
            "<< /Title (Site) /A << /S /URI /URI (https://example.invalid) >> >>",
        ])
    }

    fn found(document: &Document, page: usize, phrase: &str) -> usize {
        document.load(page).find(&Phrase::of(phrase).unwrap()).len()
    }

    #[test]
    fn a_file_is_read_page_by_page() {
        let document = Document::open(linked()).unwrap();
        assert_eq!(document.sizes, [(612.0, 792.0), (612.0, 792.0), (612.0, 792.0), (792.0, 612.0)]);
        assert!(!document.is_loaded(0) && document.view(0).is_none());
        assert_eq!((found(&document, 0, "least period"), found(&document, 1, "least period")), (1, 1));
        assert!(document.is_loaded(0) && !document.is_loaded(2));
        assert!(document.load(2).is_empty(), "a page without text says so");
    }

    #[test]
    fn text_is_copied_over_the_end_of_a_page() {
        let document = Document::open(linked()).unwrap();
        document.load(0);
        document.load(1);
        let start = document.point_at(0, 71.0, 390.0).unwrap();
        let end = document.point_at(1, 129.0, 100.0).unwrap();
        assert_eq!(document.span_text(&PageSpan::between(start, end)), "and more\nTheorem 3");
        assert_eq!(document.span_rects(&PageSpan::between(start, end), 1).len(), 1);
    }

    #[test]
    fn a_double_click_takes_a_word() {
        let document = Document::open(linked()).unwrap();
        document.load(0);
        let word = document.word_at(0, 100.0, 90.0).unwrap();
        assert_eq!(document.span_text(&word), "least");
        assert_eq!(document.word_at(0, 400.0, 400.0), None);
    }

    #[test]
    fn a_link_is_found_under_the_pointer_and_leads_to_its_line() {
        let document = Document::open(linked()).unwrap();
        document.load(0);
        document.load(1);
        let link = document.link_at(0, 80.0, 86.0).unwrap();
        assert_eq!(document.span_text(&document.line_at(&link.target).unwrap()), "Theorem 3.7 The least period");
        assert!(document.link_at(0, 300.0, 86.0).is_none());
        assert!(document.link_at(1, 80.0, 86.0).is_none(), "a website is no link here");
    }

    #[test]
    fn what_is_not_a_readable_pdf_is_refused_in_words() {
        for bytes in [Vec::new(), b"TOKEN=not-a-pdf".to_vec(), [b"%PDF-1.7\n".as_slice(), &[7; 600]].concat()] {
            assert_eq!(Document::open(bytes).err().unwrap(), "It is damaged, or it is not a PDF.");
        }
        let locked = pdf_from(&["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [] /Count 0 >>"]);
        assert!(Document::open(locked).is_err());
    }
}
