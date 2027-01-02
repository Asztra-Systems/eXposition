//! What is inside a file that Lemma may read: pages with text, whatever kind it is.
//!
//! A PDF has pages of its own. A text and a table are cut into pages here, so that the
//! last line of a long one is as easy to reach as the first. A picture is one page that
//! can only be looked at.

use std::io::{Cursor, Read};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{Array, Dict, Name, String as PdfString};
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, RgbaImage};

use crate::tex::pdf::{PageGlyph, PdfDocument, PdfError};
use crate::tex::text::copied;

/// A file with more bytes than this is not read.
pub const LARGEST: u64 = 256 << 20;
/// A text or a table with more than this is for a program.
const LARGEST_TEXT: u64 = 32 << 20;
/// Where a page of a text ends.
const LINES: usize = 200;
const PAGE: usize = 12 * 1024;
/// A picture goes out with no longer side than this, in pixels, and no more bytes.
const LONGEST_SIDE: f64 = 1568.0;
const LARGEST_PICTURE: usize = 540 * 1024;
/// Whatever a picture says about its size, no more than this is made of it.
const MOST_PIXELS: u64 = 120_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Pdf,
    Picture,
    Text,
    Table,
}

impl Form {
    /// By the name of a file. Whether a text is one shows when it is read.
    pub fn of(path: &Path) -> Self {
        let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        match ending.as_str() {
            "pdf" => Self::Pdf,
            "png" | "jpg" | "jpeg" => Self::Picture,
            "xlsx" => Self::Table,
            _ => Self::Text,
        }
    }
}

/// Why nothing of a file can be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    Encrypted,
    Damaged,
    TooLarge,
    /// It is no text, and nothing else that is known here.
    Unknown,
}

impl Closed {
    pub fn word(self) -> &'static str {
        match self {
            Self::Encrypted => "encrypted",
            Self::TooLarge => "too_large",
            Self::Damaged | Self::Unknown => "damaged",
        }
    }

    /// The same for the researcher.
    pub fn told(self) -> &'static str {
        match self {
            Self::Encrypted => "It is protected by a password.",
            Self::Damaged => "It is damaged, or it is not what its name says.",
            Self::TooLarge => "It is too large to be read here.",
            Self::Unknown => "Lemma cannot read files of this kind. Save it as a PDF, a picture, a text or a table.",
        }
    }
}

/// What can be said about the text of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Text,
    /// Its fonts do not say what many of the letters are, or much of it is formulas.
    Uncertain,
    /// There is something on it and none of it is text.
    Scan,
    Blank,
    Damaged,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Uncertain => "uncertain",
            Self::Scan => "scan",
            Self::Blank => "blank",
            Self::Damaged => "damaged",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub state: State,
    pub text: String,
}

/// A file that was opened.
pub enum Content {
    Pdf(Box<PdfDocument>),
    /// What each page is called, and what it says.
    Text(Vec<(String, String)>),
    Picture(Vec<u8>),
}

impl Content {
    pub fn read(form: Form, bytes: Vec<u8>) -> Result<Self, Closed> {
        let size = bytes.len() as u64;
        if size > LARGEST || (matches!(form, Form::Text | Form::Table) && size > LARGEST_TEXT) {
            return Err(Closed::TooLarge);
        }
        let read = || match form {
            Form::Pdf => match PdfDocument::open(bytes) {
                Ok(pdf) if pdf.page_count() > 0 => Ok(Self::Pdf(Box::new(pdf))),
                Err(PdfError::Encrypted(_)) => Err(Closed::Encrypted),
                _ => Err(Closed::Damaged),
            },
            Form::Picture => match image::guess_format(&bytes) {
                Ok(ImageFormat::Png | ImageFormat::Jpeg) => Ok(Self::Picture(bytes)),
                _ => Err(Closed::Damaged),
            },
            Form::Text => match text_of(bytes) {
                Some(text) => Ok(Self::Text(pages_of(&text))),
                None => Err(Closed::Unknown),
            },
            Form::Table => sheets(&bytes).map(Self::Text),
        };
        // A damaged file must not take anything else with it.
        catch_unwind(AssertUnwindSafe(read)).unwrap_or(Err(Closed::Damaged))
    }

    pub fn pages(&self) -> usize {
        match self {
            Self::Pdf(pdf) => pdf.page_count(),
            Self::Text(pages) => pages.len(),
            Self::Picture(_) => 1,
        }
    }

    /// What is printed on the pages as their numbers, if the file says so, or what is on them.
    pub fn labels(&self) -> Vec<Option<String>> {
        match self {
            Self::Pdf(pdf) => {
                catch_unwind(AssertUnwindSafe(|| labels(pdf.syntax()))).unwrap_or_else(|_| vec![None; self.pages()])
            }
            Self::Text(pages) => pages.iter().map(|(label, _)| Some(label.clone())).collect(),
            Self::Picture(_) => vec![None],
        }
    }

    /// What the file calls itself, or what is written largest at the top of its first page.
    pub fn title(&self) -> Option<String> {
        let Self::Pdf(pdf) = self else { return None };
        catch_unwind(AssertUnwindSafe(|| named(pdf.syntax()).or_else(|| largest(&pdf.extract_glyphs(0).ok()?))))
            .ok()
            .flatten()
    }

    /// The text of a page, counted from 0.
    pub fn page(&self, index: usize) -> Page {
        match self {
            Self::Pdf(pdf) => {
                let read = catch_unwind(AssertUnwindSafe(|| pdf.read_page(index).ok())).ok().flatten();
                read.map_or(Page { state: State::Damaged, text: String::new() }, |(glyphs, is_marked)| Page {
                    state: state_of(&glyphs, is_marked),
                    text: copied(&glyphs).trim().to_owned(),
                })
            }
            Self::Text(pages) => {
                let text = pages.get(index).map(|(_, text)| text.clone()).unwrap_or_default();
                Page { state: if text.trim().is_empty() { State::Blank } else { State::Text }, text }
            }
            Self::Picture(_) => Page { state: State::Scan, text: String::new() },
        }
    }

    /// A page as a picture, or the part of it between these hundredths of its sides.
    pub fn picture(&self, index: usize, part: [f64; 4]) -> Option<Picture> {
        let seen = || match self {
            Self::Pdf(pdf) => {
                let (width, height) = pdf.page_size(index).ok()?;
                let across = (width * (part[2] - part[0]) / 100.0).max(height * (part[3] - part[1]) / 100.0);
                // Four times as large as it is printed shows everything that there is.
                let scale = (LONGEST_SIDE / across.max(1.0)).clamp(0.05, 4.0);
                let page = pdf.render_page(index, scale as f32).ok()?;
                let page = DynamicImage::ImageRgba8(RgbaImage::from_raw(page.width, page.height, page.rgba)?);
                Picture::of(cut(&page, part))
            }
            Self::Picture(bytes) => {
                let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
                let size = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
                let (width, height) = size.into_dimensions().ok()?;
                if u64::from(width) * u64::from(height) > MOST_PIXELS {
                    return None;
                }
                let mut limits = image::Limits::default();
                limits.max_alloc = Some(MOST_PIXELS * 8);
                reader.limits(limits);
                Picture::of(cut(&reader.decode().ok()?, part))
            }
            Self::Text(_) => None,
        };
        catch_unwind(AssertUnwindSafe(seen)).ok().flatten()
    }
}

/// A picture that is small enough to be sent.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub media: &'static str,
    pub bytes: Vec<u8>,
}

impl Picture {
    fn of(image: DynamicImage) -> Option<Self> {
        let longest = f64::from(image.width().max(image.height()));
        let mut scale = (LONGEST_SIDE / longest).min(1.0);
        // Each round has about half as many pixels, so this ends.
        for _ in 0..8 {
            let (width, height) =
                ((f64::from(image.width()) * scale) as u32, (f64::from(image.height()) * scale) as u32);
            let (width, height) = (width.max(1), height.max(1));
            let small = match scale < 1.0 {
                true => image.resize_exact(width, height, FilterType::Triangle),
                false => image.clone(),
            };
            // Nothing that can be seen through is black in what is sent.
            let mut ground = image::RgbaImage::from_pixel(width, height, image::Rgba([255; 4]));
            image::imageops::overlay(&mut ground, &small.to_rgba8(), 0, 0);
            let small = DynamicImage::ImageRgba8(ground).to_rgb8();
            for (format, media) in [(ImageFormat::Png, "image/png"), (ImageFormat::Jpeg, "image/jpeg")] {
                let mut bytes = Vec::new();
                small.write_to(&mut Cursor::new(&mut bytes), format).ok()?;
                if bytes.len() <= LARGEST_PICTURE {
                    return Some(Self { width, height, media, bytes });
                }
            }
            scale *= 0.7;
        }
        None
    }
}

fn cut(image: &DynamicImage, [left, top, right, bottom]: [f64; 4]) -> DynamicImage {
    let at = |part: f64, side: u32| ((part / 100.0 * f64::from(side)).round() as u32).min(side.saturating_sub(1));
    let (x, y) = (at(left, image.width()), at(top, image.height()));
    let across = (f64::from(image.width()) * (right - left) / 100.0).round() as u32;
    let down = (f64::from(image.height()) * (bottom - top) / 100.0).round() as u32;
    image.crop_imm(x, y, across.clamp(1, image.width() - x), down.clamp(1, image.height() - y))
}

/// A sign that only mathematics has.
fn is_sign(c: char) -> bool {
    matches!(c, '=' | '+' | '\u{0370}'..='\u{03ff}' | '\u{2190}'..='\u{23ff}' | '\u{27c0}'..='\u{27ff}' | '\u{2900}'..='\u{2aff}'
        | '\u{1d400}'..='\u{1d7ff}')
}

fn state_of(glyphs: &[PageGlyph], is_marked: bool) -> State {
    let is_known = |glyph: &&PageGlyph| {
        let strange = |c: char| c == '\u{fffd}' || ('\u{e000}'..='\u{f8ff}').contains(&c) || c == '\0';
        glyph.text.as_deref().is_some_and(|text| !text.is_empty() && !text.contains(strange))
    };
    let known = glyphs.iter().filter(is_known).count();
    // What stands above, below or beside each other in a formula is read as one line, so its words are there and its
    // meaning may not be.
    let signs = glyphs.iter().filter(|glyph| glyph.text.as_deref().is_some_and(|text| text.chars().any(is_sign)));
    let is_formulas = signs.count() * 10 > glyphs.len();
    match (glyphs.len(), known) {
        (0, _) if is_marked => State::Scan,
        (0, _) => State::Blank,
        // A few signs of a formula are often without a name.
        (all, known) if (all - known) * 7 > all || is_formulas => State::Uncertain,
        _ => State::Text,
    }
}

// Titles and numbers of pages

fn catalog(pdf: &Pdf) -> Option<Dict<'_>> {
    pdf.xref().get::<Dict<'_>>(pdf.xref().root_id())
}

fn named(pdf: &Pdf) -> Option<String> {
    let title = pdf.metadata().title.as_ref().map(|bytes| crate::tex::pdf::decoded(bytes))?;
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    // Word processors leave the name of their own file there.
    let small = title.to_lowercase();
    let is_file = [".doc", ".docx", ".dvi", ".tex", ".pdf", ".qxd", ".indd"].iter().any(|end| small.ends_with(end));
    let is_none = small.starts_with("microsoft word") || small.starts_with("untitled") || small.len() < 4;
    (!is_file && !is_none && title.len() <= 400).then_some(title)
}

/// The lines in the largest letters on the upper half of a first page.
fn largest(glyphs: &[PageGlyph]) -> Option<String> {
    let bottom = glyphs.iter().map(|glyph| glyph.origin_y).fold(0.0, f64::max);
    let is_letter =
        |glyph: &&PageGlyph| glyph.text.as_deref().is_some_and(|text| text.chars().all(char::is_alphabetic));
    let upper: Vec<&PageGlyph> = glyphs.iter().filter(|glyph| glyph.origin_y < bottom * 0.6).collect();
    // One large letter is the beginning of a paragraph, or a stamp at the side.
    let sizes: Vec<f64> = upper.iter().copied().filter(is_letter).map(|glyph| glyph.size).collect();
    let size = sizes.iter().copied().filter(|one| sizes.iter().filter(|two| (*two - one).abs() < 0.2).count() >= 8);
    let size = size.reduce(f64::max)?;
    let usual = {
        let mut sorted = sizes.clone();
        sorted.sort_by(f64::total_cmp);
        sorted[sorted.len() / 2]
    };
    if size < usual * 1.15 {
        return None;
    }
    let from = glyphs.iter().position(|glyph| (glyph.size - size).abs() < 0.2)?;
    let title: Vec<PageGlyph> =
        glyphs[from..].iter().take_while(|glyph| (glyph.size - size).abs() < size * 0.35).take(300).cloned().collect();
    let title = copied(&title).split_whitespace().collect::<Vec<_>>().join(" ");
    (title.chars().count() >= 4).then_some(title)
}

/// What is printed on each page as its number, from the number tree of the file.
pub fn labels(pdf: &Pdf) -> Vec<Option<String>> {
    const DEEPEST: usize = 16;
    let count = pdf.pages().len();
    let mut labels = vec![None; count];
    let mut runs: Vec<(usize, Option<String>, String, usize)> = Vec::new();
    let mut open: Vec<(Dict<'_>, usize)> = catalog(pdf)
        .and_then(|catalog| catalog.get::<Dict<'_>>("PageLabels"))
        .map(|tree| (tree, 0))
        .into_iter()
        .collect();
    while let Some((node, depth)) = open.pop() {
        if let Some(numbers) = node.get::<Array<'_>>("Nums") {
            let mut entries = numbers.flex_iter();
            while let (Some(from), Some(run)) = (entries.next::<i32>(), entries.next::<Dict<'_>>()) {
                let style = run.get::<Name<'_>>("S").map(|name| name.as_str().to_owned());
                let before = run.get::<PdfString<'_>>("P").map(|text| crate::tex::pdf::decoded(text.as_bytes()));
                let first = run.get::<i32>("St").unwrap_or(1).max(1) as usize;
                if let (Ok(from), true) = (usize::try_from(from), runs.len() < count) {
                    runs.push((from, style, before.unwrap_or_default(), first));
                }
            }
        }
        if depth < DEEPEST && open.len() < 10_000 {
            let kids = node.get::<Array<'_>>("Kids");
            open.extend(kids.iter().flat_map(Array::iter::<Dict<'_>>).map(|kid| (kid, depth + 1)));
        }
    }
    runs.sort_by_key(|run| run.0);
    for (at, (from, style, before, first)) in runs.iter().enumerate() {
        let to = runs.get(at + 1).map_or(count, |next| next.0).min(count);
        for (index, place) in labels.iter_mut().enumerate().take(to).skip(*from) {
            let number = first + index - from;
            let number = match style.as_deref() {
                Some("D") => number.to_string(),
                Some("r") => roman(number).to_lowercase(),
                Some("R") => roman(number),
                Some(style @ ("a" | "A")) => {
                    let letter = char::from(b'a' + ((number - 1) % 26) as u8).to_string().repeat((number - 1) / 26 + 1);
                    if style == "A" { letter.to_uppercase() } else { letter }
                }
                _ => String::new(),
            };
            let label = format!("{before}{number}");
            *place = (!label.is_empty() && label.len() <= 40).then_some(label);
        }
    }
    labels
}

fn roman(mut number: usize) -> String {
    const SIGNS: [(usize, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if number > 5_000 {
        return number.to_string();
    }
    let mut text = String::new();
    for (value, sign) in SIGNS {
        while number >= value {
            text.push_str(sign);
            number -= value;
        }
    }
    text
}

// Texts and tables

/// A text in one of the encodings that an editor writes. `None` if it is none.
fn text_of(bytes: Vec<u8>) -> Option<String> {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|pair| unit([pair[0], pair[1]])).collect();
        rest.len().is_multiple_of(2).then(|| String::from_utf16(&units).ok()).flatten()
    };
    let text = match bytes.as_slice() {
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes)?,
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes)?,
        [0xef, 0xbb, 0xbf, rest @ ..] => std::str::from_utf8(rest).ok()?.to_owned(),
        _ => String::from_utf8(bytes).ok()?,
    };
    (!text.contains('\0')).then_some(text)
}

/// Cut a text into pages at the ends of its lines. Together they are the text.
fn pages_of(text: &str) -> Vec<(String, String)> {
    cut_up(text.split_inclusive('\n'), |lines| match lines.len() {
        1 => format!("line {}", lines.start + 1),
        _ => format!("lines {}–{}", lines.start + 1, lines.end),
    })
}

fn cut_up<'a>(lines: impl Iterator<Item = &'a str>, name: impl Fn(Range<usize>) -> String) -> Vec<(String, String)> {
    let mut pages: Vec<(String, String)> = Vec::new();
    let (mut page, mut from, mut at) = (String::new(), 0, 0);
    let mut turn = |page: &mut String, lines: Range<usize>| {
        if !page.is_empty() {
            pages.push((name(lines), std::mem::take(page)));
        }
    };
    for mut line in lines {
        if at - from >= LINES || page.len() + line.len() > PAGE {
            turn(&mut page, from..at);
            from = at;
        }
        // A line that is longer than a page goes over several.
        while line.len() > PAGE {
            let end = crate::passage::floor_boundary(line, PAGE);
            page.push_str(&line[..end]);
            turn(&mut page, at..at + 1);
            line = &line[end..];
        }
        page.push_str(line);
        at += 1;
    }
    turn(&mut page, from..at);
    if pages.is_empty() {
        pages.push((name(0..1), String::new()));
    }
    pages
}

/// The values in the sheets of a workbook. What its formulas say is the value they had
/// when it was saved. Nothing in it is run, and nothing that it links to is followed.
fn sheets(bytes: &[u8]) -> Result<Vec<(String, String)>, Closed> {
    let mut pages = Vec::new();
    for (name, rows) in rows_of(bytes)? {
        let number = |at: usize| rows.get(at).map_or(1, |(number, _)| *number);
        pages.extend(cut_up(rows.iter().map(|(_, line)| line.as_str()), |lines| match lines.len() {
            1 => format!("{name}, row {}", number(lines.start)),
            _ => format!("{name}, rows {}–{}", number(lines.start), number(lines.end - 1)),
        }));
    }
    Ok(pages)
}

/// Each sheet of a workbook as a table that a program reads, with its name.
pub fn tables(bytes: &[u8]) -> Result<Vec<(String, String)>, Closed> {
    let field = |field: &str| match field.contains([',', '"']) {
        true => format!("\"{}\"", field.replace('"', "\"\"")),
        false => field.to_owned(),
    };
    let sheets = rows_of(bytes)?.into_iter().map(|(name, rows)| {
        let wide = rows.iter().map(|(_, line)| line.trim_end_matches('\n').split('\t').count()).max().unwrap_or(0);
        let lines = rows.iter().map(|(_, line)| {
            let mut fields: Vec<String> = line.trim_end_matches('\n').split('\t').map(field).collect();
            fields.resize(wide, String::new());
            fields.join(",") + "\n"
        });
        (name, lines.collect())
    });
    Ok(sheets.collect())
}

/// The rows of a sheet with their numbers, and the values in each with a tab between them.
type Rows = Vec<(usize, String)>;

fn rows_of(bytes: &[u8]) -> Result<Vec<(String, Rows)>, Closed> {
    const LARGEST_PART: u64 = 64 << 20;
    const MOST: usize = 24 << 20;
    // Something with a password is no archive at all.
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return Err(Closed::Encrypted);
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Closed::Damaged)?;
    let mut part = |name: &str| -> Result<Option<String>, Closed> {
        let Ok(file) = archive.by_name(name) else { return Ok(None) };
        let mut text = String::new();
        file.take(LARGEST_PART + 1).read_to_string(&mut text).map_err(|_| Closed::Damaged)?;
        if text.len() as u64 > LARGEST_PART { Err(Closed::TooLarge) } else { Ok(Some(text)) }
    };
    let parse = |text: &str| -> Result<Vec<Vec<String>>, Closed> {
        let document = roxmltree::Document::parse(text).map_err(|_| Closed::Damaged)?;
        let all = document.descendants().filter(|node| node.tag_name().name() == "si");
        Ok(vec![all.map(|one| texts(one)).collect()])
    };
    let shared = match part("xl/sharedStrings.xml")? {
        Some(text) => parse(&text)?.remove(0),
        None => Vec::new(),
    };
    let book = part("xl/workbook.xml")?.ok_or(Closed::Damaged)?;
    let links = part("xl/_rels/workbook.xml.rels")?.ok_or(Closed::Damaged)?;
    let links = roxmltree::Document::parse(&links).map_err(|_| Closed::Damaged)?;
    let book = roxmltree::Document::parse(&book).map_err(|_| Closed::Damaged)?;
    let (mut found, mut size) = (Vec::new(), 0);
    for sheet in book.descendants().filter(|node| node.tag_name().name() == "sheet") {
        let name = sheet.attribute("name").unwrap_or("Sheet");
        let id = sheet.attributes().find(|one| one.name() == "id" && one.namespace().is_some()).map(|one| one.value());
        let link = links.descendants().find(|node| node.attribute("Id").is_some() && node.attribute("Id") == id);
        let Some(target) = link.and_then(|link| link.attribute("Target")) else { continue };
        let path = target.strip_prefix('/').map_or_else(|| format!("xl/{target}"), str::to_owned);
        let Some(text) = part(&path)? else { continue };
        let sheet = roxmltree::Document::parse(&text).map_err(|_| Closed::Damaged)?;
        let mut rows: Rows = Vec::new();
        for (at, row) in sheet.descendants().filter(|node| node.tag_name().name() == "row").enumerate() {
            let number = row.attribute("r").and_then(|number| number.parse().ok()).unwrap_or(at + 1);
            let mut line = String::new();
            // Where the line is, and where a cell belongs that does not say it.
            let (mut reached, mut usual) = (0, 0);
            for cell in row.children().filter(|node| node.tag_name().name() == "c") {
                let place = cell.attribute("r").and_then(column_of).unwrap_or(usual);
                // What is left out of a row is empty. No sheet has more columns than this.
                for _ in reached..place.min(16_384) {
                    line.push('\t');
                }
                (reached, usual) = (place.max(reached), place + 1);
                line.push_str(&value(cell, &shared).replace(['\t', '\n', '\r'], " "));
            }
            size += line.len() + 1;
            if size > MOST {
                return Err(Closed::TooLarge);
            }
            rows.push((number, line + "\n"));
        }
        found.push((name.to_owned(), rows));
    }
    if found.is_empty() { Err(Closed::Damaged) } else { Ok(found) }
}

fn texts(node: roxmltree::Node<'_, '_>) -> String {
    // How a word is spoken, as it is noted in Japanese, is not a part of it.
    let is_noted = |node: &roxmltree::Node<'_, '_>| node.ancestors().any(|one| one.tag_name().name() == "rPh");
    let texts = node.descendants().filter(|one| one.tag_name().name() == "t" && !is_noted(one));
    texts.filter_map(|one| one.text()).collect()
}

fn value(cell: roxmltree::Node<'_, '_>, shared: &[String]) -> String {
    let plain = || {
        let value = cell.children().find(|node| node.tag_name().name() == "v");
        value.and_then(|value| value.text()).unwrap_or_default().to_owned()
    };
    match cell.attribute("t") {
        Some("s") => plain().parse::<usize>().ok().and_then(|at| shared.get(at).cloned()).unwrap_or_default(),
        Some("inlineStr") => texts(cell),
        Some("b") => if plain() == "1" { "TRUE" } else { "FALSE" }.to_owned(),
        _ => plain(),
    }
}

/// The column of a cell such as `AB12`, counted from 0.
fn column_of(cell: &str) -> Option<usize> {
    let letters = cell.bytes().take_while(u8::is_ascii_uppercase).take(4);
    let number = letters.fold(0, |number, letter| number * 26 + usize::from(letter - b'A') + 1);
    number.checked_sub(1)
}
