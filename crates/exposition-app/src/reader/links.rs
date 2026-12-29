//! Where a PDF leads: its links and its bookmarks.
//!
//! Only places inside the document count. A link to a website, a file or a
//! script is passed over, so there is nothing in the reader that could follow it.

use std::collections::{HashMap, HashSet};

use exposition_workspace::tex::PageRect;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, String as PdfString};
use hayro::hayro_syntax::page::{Page, Rotation};
use hayro::kurbo::Point;

use super::Pointed;

/// A place that the document names, in page points. A coordinate that it leaves
/// open stays as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub page: usize,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// What can be clicked: one part for each line it covers.
    pub areas: Vec<PageRect>,
    pub target: Target,
}

impl Link {
    /// The link as something that is pointed at, in the middle of its first line.
    pub fn pointed(&self, page: usize) -> Option<Pointed> {
        let (x, y) = self.areas.first()?.center();
        Some(Pointed::Link { target: self.target, page, x, y })
    }
}

/// A bookmark.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub title: String,
    pub depth: usize,
    pub target: Option<Target>,
}

/// Bounds for damaged or hostile files.
const DEEPEST: usize = 32;
const MOST_NAMES: usize = 500_000;
const MOST_HEADINGS: usize = 20_000;

/// The places that links of a document can name.
pub struct Destinations {
    pages: HashMap<ObjectIdentifier, usize>,
    named: HashMap<Vec<u8>, Target>,
}

impl Destinations {
    pub fn of(pdf: &Pdf) -> Self {
        let number = |(index, page): (usize, &Page<'_>)| Some((page.raw().obj_id()?, index));
        let pages = pdf.pages().iter().enumerate().filter_map(number).collect();
        let mut this = Self { pages, named: HashMap::new() };
        let Some(catalog) = catalog(pdf) else { return this };
        // The old form is a dictionary, the newer one a tree.
        if let Some(old) = catalog.get::<Dict<'_>>("Dests") {
            for name in old.keys() {
                if let Some(target) = old.get::<Object<'_>>(&*name).and_then(|object| this.explicit(pdf, object)) {
                    this.named.insert(name.to_vec(), target);
                }
            }
        }
        if let Some(tree) = catalog.get::<Dict<'_>>("Names").and_then(|names| names.get::<Dict<'_>>("Dests")) {
            this.read_names(pdf, &tree, 0, &mut HashSet::new());
        }
        this
    }

    fn read_names(&mut self, pdf: &Pdf, node: &Dict<'_>, depth: usize, seen: &mut HashSet<ObjectIdentifier>) {
        if depth > DEEPEST || self.named.len() > MOST_NAMES {
            return;
        }
        if let Some(names) = node.get::<Array<'_>>("Names") {
            let mut entries = names.flex_iter();
            while let (Some(name), Some(object)) = (entries.next::<PdfString<'_>>(), entries.next::<Object<'_>>()) {
                if let Some(target) = self.explicit(pdf, object) {
                    self.named.insert(name.as_bytes().to_vec(), target);
                }
            }
        }
        let kids = node.get::<Array<'_>>("Kids");
        for kid in kids.iter().flat_map(Array::raw_iter) {
            let kid = match kid {
                // A damaged tree may lead back to where it came from.
                MaybeRef::Ref(kid) if !seen.insert(kid.into()) => continue,
                MaybeRef::Ref(kid) => pdf.xref().get::<Dict<'_>>(kid.into()),
                MaybeRef::NotRef(kid) => kid.into_dict(),
            };
            if let Some(kid) = kid {
                self.read_names(pdf, &kid, depth + 1, seen);
            }
        }
    }

    /// `[page /XYZ left top zoom]` and its relatives, alone or as the `/D` of
    /// a dictionary.
    fn explicit(&self, pdf: &Pdf, object: Object<'_>) -> Option<Target> {
        let array = match object {
            Object::Dict(dict) => dict.get::<Array<'_>>("D")?,
            object => object.into_array()?,
        };
        let first = array.raw_iter().next()?;
        let page = match first.as_obj_ref() {
            Some(reference) => *self.pages.get(&reference.into())?,
            None => usize::try_from(array.flex_iter().next::<i32>()?).ok()?,
        };
        let sheet = pdf.pages().get(page)?;
        // The page itself is not looked up here: it may be the one being read.
        let part = |index: usize| match array.raw_iter().nth(index)? {
            MaybeRef::NotRef(object) => Some(object),
            MaybeRef::Ref(_) => None,
        };
        // A coordinate is a number, or null to leave it open.
        let number = |index: usize| {
            let number = part(index)?.into_f32()?;
            number.is_finite().then_some(f64::from(number))
        };
        let kind = part(1).and_then(Object::into_name);
        let (left, top) = match kind.as_ref().map(|name| name.as_str()) {
            Some("XYZ") => (number(2), number(3)),
            Some("FitH" | "FitBH") => (None, number(2)),
            Some("FitV" | "FitBV") => (number(2), None),
            Some("FitR") => (number(2), number(5)),
            _ => (None, None),
        };
        let (x, y) = on_page(sheet, left, top);
        Some(Target { page, x, y })
    }

    fn resolve(&self, pdf: &Pdf, object: Object<'_>) -> Option<Target> {
        match object {
            Object::Name(name) => self.named.get(&*name).copied(),
            Object::String(name) => self.named.get(name.as_bytes()).copied(),
            object => self.explicit(pdf, object),
        }
    }

    /// Where a link or a bookmark leads, if that is in this document.
    fn target(&self, pdf: &Pdf, from: &Dict<'_>) -> Option<Target> {
        if let Some(object) = from.get::<Object<'_>>("Dest") {
            return self.resolve(pdf, object);
        }
        let action = from.get::<Dict<'_>>("A")?;
        let kind = action.get::<Name<'_>>("S")?;
        (kind.as_str() == "GoTo").then(|| self.resolve(pdf, action.get::<Object<'_>>("D")?)).flatten()
    }

    pub fn links(&self, pdf: &Pdf, page: usize) -> Vec<Link> {
        let Some(sheet) = pdf.pages().get(page) else { return Vec::new() };
        let Some(notes) = sheet.raw().get::<Array<'_>>("Annots") else { return Vec::new() };
        let link = |note: Dict<'_>| {
            let kind = note.get::<Name<'_>>("Subtype")?;
            let target = (kind.as_str() == "Link").then(|| self.target(pdf, &note))??;
            let areas = areas(sheet, &note);
            (!areas.is_empty()).then_some(Link { areas, target })
        };
        notes.iter::<Dict<'_>>().filter_map(link).collect()
    }

    /// The bookmarks in reading order, each with its depth.
    pub fn headings(&self, pdf: &Pdf) -> Vec<Heading> {
        let mut found = Vec::new();
        let first = catalog(pdf).and_then(|catalog| catalog.get::<Dict<'_>>("Outlines")?.get::<Dict<'_>>("First"));
        let mut seen = HashSet::new();
        // What is still to be read, the next on top.
        let mut open: Vec<(Dict<'_>, usize)> = first.map(|first| (first, 0)).into_iter().collect();
        while let Some((item, depth)) = open.pop() {
            let is_new = item.obj_id().is_none_or(|id| seen.insert(id));
            if !is_new || found.len() >= MOST_HEADINGS {
                continue;
            }
            let title = item.get::<PdfString<'_>>("Title").map(|title| decoded(title.as_bytes())).unwrap_or_default();
            found.push(Heading { title: title.trim().to_owned(), depth, target: self.target(pdf, &item) });
            open.extend(item.get::<Dict<'_>>("Next").map(|next| (next, depth)));
            if depth < DEEPEST {
                open.extend(item.get::<Dict<'_>>("First").map(|first| (first, depth + 1)));
            }
        }
        found
    }
}

fn catalog(pdf: &Pdf) -> Option<Dict<'_>> {
    pdf.xref().get::<Dict<'_>>(pdf.xref().root_id())
}

/// Coordinates of the file, from its lower left corner, as page points. On a
/// page that lies on its side, each becomes the other.
fn on_page(page: &Page<'_>, left: Option<f64>, top: Option<f64>) -> (Option<f64>, Option<f64>) {
    let corner = page.intersected_crop_box();
    let at = Point::new(left.unwrap_or(corner.x0), top.unwrap_or(corner.y1));
    let at = page.initial_transform(true).to_kurbo() * at;
    let is_turned = matches!(page.rotation(), Rotation::Horizontal | Rotation::FlippedHorizontal);
    let (across, down) = if is_turned { (top, left) } else { (left, top) };
    (across.map(|_| at.x), down.map(|_| at.y))
}

fn areas(page: &Page<'_>, note: &Dict<'_>) -> Vec<PageRect> {
    let numbers = |key: &str| -> Vec<f64> {
        let array = note.get::<Array<'_>>(key);
        array.iter().flat_map(Array::iter::<f32>).map(f64::from).collect()
    };
    let transform = page.initial_transform(true).to_kurbo();
    let area = |corners: &[f64]| {
        let corners = corners.chunks_exact(2).map(|at| transform * Point::new(at[0], at[1]));
        let area = corners.map(|at| PageRect::new(at.x, at.y, at.x, at.y)).reduce(|a, b| a.union(&b))?;
        (area.width() > 0.0 && area.height() > 0.0).then_some(area)
    };
    let quads: Vec<PageRect> = numbers("QuadPoints").chunks_exact(8).filter_map(area).collect();
    if quads.is_empty() { numbers("Rect").chunks_exact(4).filter_map(area).collect() } else { quads }
}

/// Text outside the pages is UTF-16 or UTF-8 with a mark, or an 8-bit encoding
/// of its own that is mostly Latin-1.
fn decoded(bytes: &[u8]) -> String {
    const SIGNS: [char; 31] = [
        '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{192}', '\u{2044}', '\u{2039}',
        '\u{203a}', '\u{2212}', '\u{2030}', '\u{201e}', '\u{201c}', '\u{201d}', '\u{2018}', '\u{2019}', '\u{201a}',
        '\u{2122}', '\u{fb01}', '\u{fb02}', '\u{141}', '\u{152}', '\u{160}', '\u{178}', '\u{17d}', '\u{131}',
        '\u{142}', '\u{153}', '\u{161}', '\u{17e}',
    ];
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|pair| unit([pair[0], pair[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    let text = match bytes {
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes
            .iter()
            .map(|byte| SIGNS.get(usize::from(*byte).wrapping_sub(0x80)).copied().unwrap_or(char::from(*byte)))
            .collect(),
    };
    text.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::super::document::tests::{linked, pdf_from};
    use super::*;

    fn read(bytes: Vec<u8>) -> (Pdf, Destinations) {
        let pdf = Pdf::new(bytes).unwrap();
        let destinations = Destinations::of(&pdf);
        (pdf, destinations)
    }

    #[test]
    fn links_lead_to_named_and_to_direct_places() {
        let (pdf, destinations) = read(linked());
        let links = destinations.links(&pdf, 0);
        let targets: Vec<_> = links.iter().map(|link| link.target).collect();
        assert_eq!(
            targets,
            [
                // From the name tree, with the height counted from the top.
                Target { page: 1, x: Some(72.0), y: Some(92.0) },
                // From the old dictionary.
                Target { page: 2, x: None, y: Some(192.0) },
                // Direct, with nothing but a page.
                Target { page: 2, x: None, y: None },
                // An action.
                Target { page: 1, x: Some(0.0), y: Some(792.0) },
            ]
        );
        assert_eq!(links[0].areas, [PageRect::new(72.0, 80.0, 172.0, 92.0)]);
        assert_eq!(links[2].areas.len(), 2, "one for each line");
    }

    #[test]
    fn what_leads_out_of_the_document_is_no_link() {
        let (pdf, destinations) = read(linked());
        // A website, a program, a script, another file and a name that is missing.
        assert_eq!(destinations.links(&pdf, 1), []);
    }

    #[test]
    fn a_page_on_its_side_is_measured_as_it_is_seen() {
        let (pdf, destinations) = read(linked());
        let link = &destinations.links(&pdf, 3)[0];
        // 72 to 172 across and 700 to 712 up, turned by a quarter.
        assert_eq!(link.areas, [PageRect::new(700.0, 72.0, 712.0, 172.0)]);
        assert_eq!(link.target, Target { page: 3, x: Some(500.0), y: Some(100.0) });
    }

    #[test]
    fn bookmarks_keep_their_order_and_depth() {
        let (pdf, destinations) = read(linked());
        let headings = destinations.headings(&pdf);
        let seen: Vec<_> = headings.iter().map(|h| (h.title.as_str(), h.depth, h.target.map(|t| t.page))).collect();
        assert_eq!(seen, [("One", 0, Some(0)), ("Périods – ω", 1, Some(1)), ("Two", 0, Some(2)), ("Site", 0, None)]);
    }

    #[test]
    fn bookmarks_that_go_in_circles_end() {
        let bytes = pdf_from(&[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
            "<< /First 5 0 R >>",
            "<< /Title (Again) /Next 5 0 R /First 5 0 R >>",
        ]);
        let (pdf, destinations) = read(bytes);
        assert_eq!(destinations.headings(&pdf).len(), 1);
    }

    #[test]
    fn titles_are_read_in_their_three_encodings() {
        assert_eq!(decoded(b"Caf\xe9 \x85 x"), "Café – x");
        assert_eq!(decoded(b"\xfe\xff\x03\xc9"), "ω");
        assert_eq!(decoded(b"\xef\xbb\xbf\xcf\x89"), "ω");
    }
}
