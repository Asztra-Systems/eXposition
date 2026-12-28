//! Where the glyphs of the pages were written.
//!
//! Each glyph of a layout has the number of a node of the source, and how far into
//! it. Text that stands in the source as it does on the page has a place of its
//! own; what a node makes in another way, such as a sign of mathematics, has all
//! of the node. What only shows once more what is written elsewhere is marked as
//! an echo, so that a place in the source leads to where it belongs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use typst::introspection::{Location, Tag};
use typst::layout::{Abs, Frame, FrameItem, Point, Transform};
use typst::model::OutlineElem;
use typst::pdf::ArtifactElem;
use typst::syntax::{FileId, LinkedNode, Source, Span, SpanKind, SyntaxKind};
use typst::text::{Font, TextItem};
use typst::{World, WorldExt};
use typst_layout::PagedDocument;

use crate::wire::{Glyph, Origin, Sheet, Writer};
use crate::world::Paper;

/// The nodes at the top of a file with the numbers they begin at. Going down from
/// the root for each number would pass all that is before it, each time.
struct Tops<'a> {
    keys: Vec<u64>,
    nodes: Vec<LinkedNode<'a>>,
}

impl<'a> Tops<'a> {
    fn new(source: &'a Source) -> Self {
        let nodes: Vec<LinkedNode<'a>> = LinkedNode::new(source.root()).children().collect();
        let mut highest = 0;
        let keys = nodes.iter().map(|node| {
            if is_numbered(node.span()) {
                highest = highest.max(node.span().into_raw().get());
            }
            highest
        });
        Self { keys: keys.collect(), nodes }
    }

    fn find(&self, span: Span) -> Option<LinkedNode<'a>> {
        let number = span.into_raw().get();
        let after = self.keys.partition_point(|key| *key <= number);
        self.nodes.get(after.checked_sub(1)?)?.find(span)
    }
}

fn is_numbered(span: Span) -> bool {
    matches!(span.get(), SpanKind::Number { .. })
}

/// A node that something on the pages is from.
#[derive(Clone)]
struct Node {
    file: u32,
    id: FileId,
    range: Range<usize>,
    /// It is in a function, and whoever calls that is meant.
    is_in_function: bool,
    /// The page shows what it says, letter by letter.
    is_text: bool,
}

struct Mapper<'a> {
    paper: &'a Paper,
    numbers: HashMap<FileId, u32>,
    sources: &'a HashMap<FileId, Source>,
    tops: HashMap<FileId, Tops<'a>>,
    nodes: HashMap<Span, Option<Node>>,
    /// The tables of contents, headers and footers that have begun.
    echoes: HashSet<Location>,
    /// What was there already: a node and how far into it, with the number of the
    /// stretch that it was in last.
    seen: HashMap<(Span, u16), usize>,
    stretch: usize,
}

/// The pages of a document with their glyphs.
pub fn sheets(paper: &Paper, document: &PagedDocument) -> Vec<Sheet> {
    let mut sources = HashMap::new();
    let mut fonts = Vec::new();
    for page in document.pages() {
        collect(paper, &page.frame, &mut sources, &mut fonts);
    }
    // The fonts of the project that were used are part of the paper. They have to be
    // known before the files get their numbers.
    fonts.iter().filter_map(|font| paper.is_own_font(font)).for_each(|path| paper.note(path));
    let mut mapper = Mapper {
        paper,
        numbers: paper.numbers(),
        sources: &sources,
        tops: HashMap::new(),
        nodes: HashMap::new(),
        echoes: HashSet::new(),
        seen: HashMap::new(),
        stretch: 0,
    };
    document.pages().iter().map(|page| mapper.sheet(&page.frame)).collect()
}

/// What the text of a page is from: the sources and the fonts.
fn collect(paper: &Paper, frame: &Frame, found: &mut HashMap<FileId, Source>, fonts: &mut Vec<Font>) {
    let mut last = None;
    for (_, item) in frame.items() {
        match item {
            FrameItem::Group(group) => collect(paper, &group.frame, found, fonts),
            FrameItem::Text(text) => {
                if fonts.last() != Some(&*text.font) && !fonts.contains(&text.font) {
                    fonts.push((*text.font).clone());
                }
                for id in text.glyphs.iter().filter_map(|glyph| glyph.span.0.id()) {
                    if last != Some(id)
                        && !found.contains_key(&id)
                        && let Ok(source) = paper.source(id)
                    {
                        found.insert(id, source);
                    }
                    last = Some(id);
                }
            }
            _ => {}
        }
    }
}

/// What is being written of a page.
#[derive(Default)]
struct Page {
    glyphs: Writer,
    reach: BTreeMap<u32, (u32, u32)>,
}

impl Mapper<'_> {
    fn sheet(&mut self, frame: &Frame) -> Sheet {
        let mut page = Page::default();
        self.frame(frame, Transform::identity(), &mut page);
        Sheet {
            width: frame.width().to_pt() as f32,
            height: frame.height().to_pt() as f32,
            reach: page.reach.into_iter().map(|(file, (start, end))| (file, start, end)).collect(),
            glyphs: page.glyphs.0,
        }
    }

    fn frame(&mut self, frame: &Frame, around: Transform, page: &mut Page) {
        for (at, item) in frame.items() {
            let here = around.pre_concat(Transform::translate(at.x, at.y));
            match item {
                FrameItem::Group(group) => self.frame(&group.frame, here.pre_concat(group.transform), page),
                FrameItem::Text(text) => self.text(text, here, page),
                FrameItem::Tag(Tag::Start(element, _)) => {
                    let is_echo = element.is::<OutlineElem>() || element.is::<ArtifactElem>();
                    if let Some(location) = element.location().filter(|_| is_echo) {
                        self.echoes.insert(location);
                    }
                }
                FrameItem::Tag(Tag::End(location, ..)) => _ = self.echoes.remove(location),
                _ => {}
            }
        }
    }

    fn text(&mut self, item: &TextItem, here: Transform, page: &mut Page) {
        // How large the letters are on the page, whatever turns or stretches them.
        let size = item.size.to_pt() * here.sy.get().hypot(here.kx.get());
        let along = here.sx.get().hypot(here.ky.get());
        let mut at = 0.0;
        let mut last: Option<(Span, Option<Node>, bool)> = None;
        for glyph in &item.glyphs {
            let (span, within) = glyph.span;
            let advance = glyph.x_advance.at(item.size).to_pt();
            let corner = Point::new(Abs::pt(at) + glyph.x_offset.at(item.size), -glyph.y_offset.at(item.size));
            let place = corner.transform(here);
            at += advance;
            let text = &item.text[glyph.range()];
            if last.as_ref().is_none_or(|(before, ..)| *before != span) {
                self.stretch += 1;
                let node = self.node(span);
                // Again is what comes once more after something else. What an echo
                // showed first is still to come.
                let is_elsewhere = !self.echoes.is_empty() || node.as_ref().is_some_and(|node| node.is_in_function);
                let before = if is_elsewhere { None } else { self.seen.insert((span, within), self.stretch) };
                let is_again = before.is_some_and(|before| before + 1 != self.stretch);
                last = Some((span, node, is_elsewhere || is_again));
            }
            let (_, node, is_echo) = last.as_ref().expect("it was just looked up");
            let is_hyphen = text.is_empty() || text == "\u{ad}";
            let origin = node.as_ref().map(|node| {
                let range = self.part(node, usize::from(within), text);
                Origin { file: node.file, start: range.start as u32, end: range.end as u32, is_echo: *is_echo }
            });
            if let Some(origin) = origin.filter(|origin| !origin.is_echo) {
                let reach = page.reach.entry(origin.file).or_insert((origin.start, origin.end));
                *reach = (reach.0.min(origin.start), reach.1.max(origin.end));
            }
            let glyph = Glyph {
                text: if is_hyphen { "-".into() } else { text.into() },
                x: place.x.to_pt() as f32,
                y: place.y.to_pt() as f32,
                advance: (advance * along) as f32,
                size: size as f32,
                origin: origin.filter(|_| !is_hyphen),
                is_hyphen,
            };
            glyph.encode(&mut page.glyphs);
        }
    }

    /// The part of a node that is this text, or all of it if it says so in another
    /// way.
    fn part(&self, node: &Node, within: usize, text: &str) -> Range<usize> {
        let start = node.range.start + within;
        let whole = self.sources[&node.id].text();
        let is_there = start + text.len() <= node.range.end && whole.get(start..start + text.len()) == Some(text);
        if node.is_text && is_there && !text.is_empty() { start..start + text.len() } else { node.range.clone() }
    }

    fn node(&mut self, span: Span) -> Option<Node> {
        if let Some(known) = self.nodes.get(&span) {
            return known.clone();
        }
        let node = self.look_up(span);
        self.nodes.insert(span, node.clone());
        node
    }

    fn look_up(&mut self, span: Span) -> Option<Node> {
        let id = span.id()?;
        // The files of packages have none.
        let file = *self.numbers.get(&id)?;
        let sources = self.sources;
        let source = sources.get(&id)?;
        let node = match is_numbered(span) {
            true => self.tops.entry(id).or_insert_with(|| Tops::new(source)).find(span),
            false => None,
        };
        let Some(node) = node.or_else(|| source.find(span)) else {
            let range = self.paper.range(span)?;
            return Some(Node { file, id, range, is_in_function: false, is_text: true });
        };
        let mut around = node.parent();
        let mut is_in_function = false;
        while let Some(outer) = around.filter(|_| !is_in_function) {
            is_in_function = outer.kind() == SyntaxKind::Closure;
            around = outer.parent();
        }
        let is_text =
            !matches!(node.kind(), SyntaxKind::FuncCall | SyntaxKind::Ref | SyntaxKind::Heading | SyntaxKind::Code);
        Some(Node { file, id, range: node.range(), is_in_function, is_text })
    }
}
