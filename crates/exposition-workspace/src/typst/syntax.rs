//! What a Typst source says about itself, half written or not: its coloured parts,
//! its headings and labels, the files it reads, and what the caret is in.
//!
//! This is Typst's own parser, so an editor and the compiler agree. Nothing here is
//! evaluated: what a function makes of its arguments is not known.

use std::ops::Range;

use typst_syntax::{LinkedNode, Side, Source, SyntaxKind, SyntaxNode, Tag, ast, highlight};

use crate::tex::syntax::{Context, Naming, Token, is_escaped};

/// A text with its structure.
pub struct Parsed(Source);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Markup,
    Math,
    Code,
}

/// Something that a paper consists of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub sort: Sort,
    /// What it says or, if that is nothing, what it is.
    pub name: String,
    /// The key of its label.
    pub label: Option<Range<usize>>,
    pub range: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// With its level, from 1.
    Heading(usize),
    Equation,
    Figure,
    /// Something else with a label, by what makes it.
    Other,
}

/// A file that is named in a source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub path: String,
}

/// Functions whose first argument is a file, and the endings of those files.
const READERS: [(&str, &[&str]); 9] = [
    ("image", &["png", "jpg", "jpeg", "gif", "svg", "webp", "pdf"]),
    ("bibliography", &["bib", "yml", "yaml"]),
    ("read", &[]),
    ("csv", &["csv"]),
    ("json", &["json"]),
    ("yaml", &["yml", "yaml"]),
    ("toml", &["toml"]),
    ("xml", &["xml"]),
    ("cbor", &["cbor"]),
];
const SOURCES: &[&str] = &["typ"];

/// What a name in a text is one of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    /// A label, or a reference to one or to an entry of a bibliography.
    Key,
    File,
    /// A function, a variable or a symbol.
    Name,
}

/// A call of `cite`.
pub struct CitingCall {
    pub range: Range<usize>,
    /// What is between its parentheses.
    pub inside: Range<usize>,
    /// It has no closing one yet.
    pub is_open: bool,
    /// It is in text or in a formula, with a `#` before it.
    pub is_embedded: bool,
}

impl Parsed {
    pub fn of(text: &str) -> Self {
        Self(Source::detached(text))
    }

    pub fn text(&self) -> &str {
        self.0.text()
    }

    /// Take another text. Only what changed is read again.
    pub fn update(&mut self, text: &str) {
        self.0.replace(text);
    }

    fn root(&self) -> LinkedNode<'_> {
        LinkedNode::new(self.0.root())
    }

    fn leaf(&self, offset: usize, side: Side) -> Option<LinkedNode<'_>> {
        self.root().leaf_at(offset, side)
    }

    // Colours

    /// The coloured parts of a line or any other stretch, with places from its
    /// beginning.
    pub fn tokens(&self, part: Range<usize>) -> Vec<(Range<usize>, Token)> {
        let mut found = Vec::new();
        colour(&self.root(), &part, &mut found);
        found
    }

    // Structure

    /// The keys of the labels, without the brackets around them.
    pub fn labels(&self) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        each(&self.root(), &mut |node| {
            // One that is an argument is a use.
            if node.kind() == SyntaxKind::Label && node.parent_kind() == Some(SyntaxKind::Markup) {
                found.extend(key(node));
            }
        });
        found
    }

    /// Everything that refers to a label or to an entry of a bibliography, by its key.
    pub fn uses(&self) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        each(&self.root(), &mut |node| match node.kind() {
            SyntaxKind::RefMarker => found.push(node.offset() + 1..node.range().end),
            SyntaxKind::Label if node.parent_kind() != Some(SyntaxKind::Markup) => found.extend(key(node)),
            _ => {}
        });
        found
    }

    /// The call of `cite` that an offset is in the arguments of.
    pub fn citing_call_at(&self, offset: usize) -> Option<CitingCall> {
        let mut around = self.leaf(offset, Side::Before);
        while let Some(node) = around {
            let name = node.children().next().filter(|name| name.kind() == SyntaxKind::Ident);
            let is_it =
                node.kind() == SyntaxKind::FuncCall && name.is_some_and(|name| self.text()[name.range()] == *"cite");
            let args = node.children().find(|child| child.kind() == SyntaxKind::Args).filter(|_| is_it);
            if let Some(args) = args {
                let is_open = !self.text()[args.range()].ends_with(')');
                let inside = args.offset() + 1..args.range().end - usize::from(!is_open);
                if inside.start <= offset && offset <= inside.end {
                    let is_embedded = self.text()[..node.offset()].ends_with('#');
                    return Some(CitingCall { range: node.range(), inside, is_open, is_embedded });
                }
            }
            around = node.parent().cloned();
        }
        None
    }

    /// Everything that is worth listing, in order.
    pub fn parts(&self) -> Vec<Part> {
        let mut found = Vec::new();
        each(&self.root(), &mut |node| found.extend(part(node)));
        found
    }

    /// The source files that this one includes or imports, and the bibliographies.
    pub fn links(&self) -> Vec<Link> {
        self.files(|reader| reader == "bibliography")
    }

    /// Whether a source is included by a name that is worked out, which is not followed
    /// here. What is imported by the name of a module was read where that got its name.
    pub fn has_unknown_source(&self) -> bool {
        let mut found = false;
        each(&self.root(), &mut |node| {
            let known: &[SyntaxKind] = match node.kind() {
                SyntaxKind::ModuleInclude => &[SyntaxKind::Str],
                SyntaxKind::ModuleImport => &[SyntaxKind::Str, SyntaxKind::Ident, SyntaxKind::FieldAccess],
                _ => return,
            };
            let from = node.children().find(|child| child.is::<ast::Expr>());
            found |= from.is_some_and(|from| !known.contains(&from.kind()));
        });
        found
    }

    /// All files that are read here by their name, figures and data too.
    pub fn reads(&self) -> Vec<Link> {
        self.files(|_| true)
    }

    fn files(&self, is_wanted: impl Fn(&str) -> bool) -> Vec<Link> {
        let mut found = Vec::new();
        each(&self.root(), &mut |node| {
            let is_source = matches!(node.parent_kind(), Some(SyntaxKind::ModuleInclude | SyntaxKind::ModuleImport));
            if node.kind() == SyntaxKind::Str && (is_source || reader(node).is_some_and(|(name, _)| is_wanted(name))) {
                let range = inner(node);
                let path = self.text()[range.clone()].to_owned();
                // The name of a package is no file.
                if !path.starts_with('@') && !path.is_empty() {
                    found.push(Link { range, path });
                }
            }
        });
        found
    }

    /// Everything in quotes, some of which names a file.
    pub fn strings(&self) -> Vec<String> {
        let mut found = Vec::new();
        each(&self.root(), &mut |node| {
            if node.kind() == SyntaxKind::Str {
                found.push(self.text()[inner(node)].to_owned());
            }
        });
        found
    }

    /// Whether there is something to put on a page, and not only definitions for
    /// other files.
    pub fn has_content(&self) -> bool {
        let is_definition = |kind| {
            matches!(
                kind,
                SyntaxKind::Space
                    | SyntaxKind::Parbreak
                    | SyntaxKind::Hash
                    | SyntaxKind::Semicolon
                    | SyntaxKind::LineComment
                    | SyntaxKind::BlockComment
                    | SyntaxKind::LetBinding
                    | SyntaxKind::SetRule
                    | SyntaxKind::ShowRule
                    | SyntaxKind::ModuleImport
            )
        };
        self.0.root().children().any(|node| !is_definition(node.kind()))
    }

    /// The label of what is around an offset: of the innermost thing that has one.
    pub fn labels_at(&self, offset: usize) -> Vec<Range<usize>> {
        let Some(leaf) = self.leaf(offset, Side::After) else { return Vec::new() };
        let mut around = Some(leaf);
        while let Some(node) = around {
            if let Some(label) = label_of(&node) {
                return vec![label];
            }
            around = node.parent().cloned();
        }
        Vec::new()
    }

    /// All of what has the label at `label`, with that and its brackets. A heading has too much to it
    /// to be one statement, so that is `None`.
    pub fn stated(&self, label: &Range<usize>) -> Option<Range<usize>> {
        let part = self.parts().into_iter().find(|part| part.label.as_ref() == Some(label))?;
        (!matches!(part.sort, Sort::Heading(_))).then(|| part.range.start..label.end + 1)
    }

    /// The label of the innermost statement that an offset is in or at the edge of,
    /// from the mark that it begins with to the bracket behind its label.
    pub fn stated_at(&self, offset: usize) -> Vec<Range<usize>> {
        let whole = |part: Part| {
            let label = part.label.filter(|_| !matches!(part.sort, Sort::Heading(_)))?;
            Some((part.range.start..label.end + 1, label))
        };
        let around = self.parts().into_iter().filter_map(whole);
        let around = around.filter(|(all, _)| all.start <= offset && offset <= all.end);
        around.min_by_key(|(all, _)| all.len()).map(|(_, label)| label).into_iter().collect()
    }

    /// The text without comments, with one space for any number of them.
    pub fn plain(&self) -> String {
        let mut plain = String::new();
        each(&self.root(), &mut |node| match node.kind() {
            SyntaxKind::LineComment | SyntaxKind::BlockComment => plain.push(' '),
            _ if node.children().next().is_none() => plain.push_str(node.leaf_text()),
            _ => {}
        });
        plain.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Where the label at `label` of this text is in a newer one of which it is not
    /// known what was changed. That is only certain if what it names is there once,
    /// word for word.
    pub fn carry(&self, label: &Range<usize>, new: &str) -> Option<Range<usize>> {
        let part = self.parts().into_iter().find(|part| part.label.as_ref() == Some(label))?;
        let whole = part.range.start..label.end;
        let mut found = new.match_indices(&self.text()[whole.clone()]);
        let (at, _) = found.next().filter(|_| found.next().is_none())?;
        let start = at + label.start - whole.start;
        let now = start..start + label.len();
        Self::of(new).labels().contains(&now).then_some(now)
    }

    // The caret

    /// What is being written at the caret.
    pub fn context(&self, caret: usize) -> Context {
        let text = self.text();
        let Some(leaf) = self.leaf(caret, Side::Before) else { return Context::Nothing };
        let name = |naming, start: usize| Context::Name { naming, word: start..caret };
        // A point or a colon at its end is read as text, but may be of the name.
        let is_in_name = |c: char| c.is_alphanumeric() || "_-:.".contains(c);
        let key = text[..caret].trim_end_matches(is_in_name).len();
        if text[..key].ends_with('@') && !text[..key - 1].ends_with(char::is_alphanumeric) {
            let sign = self.leaf(key, Side::Before);
            // Alone it is still text.
            if sign.is_some_and(|sign| matches!(sign.kind(), SyntaxKind::RefMarker | SyntaxKind::Text)) {
                return name(Naming::Reference, key);
            }
        }
        match leaf.kind() {
            SyntaxKind::Label if leaf.parent_kind() != Some(SyntaxKind::Markup) => {
                name(Naming::Reference, leaf.offset() + 1)
            }
            _ if is_string(&leaf) && caret > leaf.offset() => {
                let path = inner(&leaf);
                match caret <= path.end && files_of(&leaf).is_some() && !text[path.clone()].starts_with('@') {
                    true => name(Naming::File, path.start),
                    false => Context::Nothing,
                }
            }
            SyntaxKind::Ident | SyntaxKind::MathIdent => {
                // What is being named for the first time is new.
                if is_new_name(&leaf) {
                    return Context::Nothing;
                }
                let start = leaf.offset();
                let is_marked = text[..start].ends_with(['#', '.']);
                Context::Command(start - usize::from(is_marked)..caret)
            }
            SyntaxKind::Hash => Context::Command(leaf.offset()..caret),
            SyntaxKind::Dot => Context::Command(leaf.offset()..caret),
            // `#im` is read as a name only once it is one, `x.` as an error.
            SyntaxKind::Error if text[..caret].ends_with('.') => Context::Command(caret - 1..caret),
            // A keyword may be the beginning of a longer name.
            kind if kind.is_keyword() && caret == leaf.range().end => {
                let is_marked = text[..leaf.offset()].ends_with('#');
                Context::Command(leaf.offset() - usize::from(is_marked)..caret)
            }
            _ => Context::Nothing,
        }
    }

    /// The name at an offset that something can be said about: a label or a
    /// reference to one, a function or variable, or a file.
    pub fn thing_at(&self, offset: usize) -> Option<Range<usize>> {
        self.named_at(offset).map(|(_, range)| range)
    }

    /// The same, with what it is one of.
    pub fn named_at(&self, offset: usize) -> Option<(Thing, Range<usize>)> {
        let leaf = self.leaf(offset, Side::After)?;
        match leaf.kind() {
            SyntaxKind::RefMarker => Some((Thing::Key, leaf.offset() + 1..leaf.range().end)),
            SyntaxKind::Label => Some((Thing::Key, key(&leaf)?)),
            SyntaxKind::Ident | SyntaxKind::MathIdent => Some((Thing::Name, leaf.range())),
            SyntaxKind::Str => files_of(&leaf).map(|_| (Thing::File, inner(&leaf))),
            _ => None,
        }
    }

    /// The endings of the files that may be named at the caret. None means any.
    pub fn endings_at(&self, caret: usize) -> &'static [&'static str] {
        self.leaf(caret, Side::Before).and_then(|leaf| files_of(&leaf)).unwrap_or_default()
    }

    /// Whether what is written at the caret is text, and not code or mathematics.
    pub fn is_prose(&self, caret: usize) -> bool {
        self.leaf(caret, Side::Before).is_none_or(|leaf| {
            leaf.parent_kind() == Some(SyntaxKind::Markup)
                && !matches!(leaf.kind(), SyntaxKind::Hash | SyntaxKind::Ident)
        })
    }

    /// Whether what opens something at the caret gets its other half.
    pub fn wants_closing(&self, caret: usize, opener: char) -> bool {
        let text = self.text();
        let is_open_string = self
            .leaf(caret, Side::Before)
            .is_some_and(|leaf| leaf.kind() == SyntaxKind::Error && is_string(&leaf) && caret > leaf.offset());
        if is_escaped(text, caret) || self.is_literal(caret) || is_open_string {
            return false;
        }
        let next = text[caret..].chars().next();
        if next.is_some_and(|next| !next.is_whitespace() && !"}])$.,;:\"".contains(next)) {
            return false;
        }
        match opener {
            // In a text these are only what they look like.
            '"' => !self.is_prose(caret),
            '{' => {
                let line = text[..caret].rfind('\n').map_or(0, |end| end + 1);
                !self.is_prose(caret) || text[line..caret].trim_start().starts_with('#')
            }
            '$' => {
                let start = text[..caret].rfind("\n\n").map_or(0, |end| end + 2);
                let marks = text[start..caret].match_indices('$').filter(|(at, _)| !is_escaped(text, start + at));
                marks.count() % 2 == 0
            }
            _ => true,
        }
    }

    /// Whether the caret is in a comment, or in text that is printed as it is.
    pub fn is_literal(&self, caret: usize) -> bool {
        self.leaf(caret, Side::Before).is_some_and(|leaf| {
            let is_comment = matches!(leaf.kind(), SyntaxKind::LineComment | SyntaxKind::BlockComment);
            let is_text = matches!(leaf.kind(), SyntaxKind::Str) || leaf.parent_kind() == Some(SyntaxKind::Raw);
            is_comment || is_text && caret < leaf.range().end || leaf.kind() == SyntaxKind::Escape
        })
    }

    /// What is written at an offset: text, a formula or code.
    pub fn mode_at(&self, offset: usize) -> Mode {
        use SyntaxKind::*;
        // A definition whose value is still missing ends before the blank.
        let solid = self.text()[..offset].trim_end_matches([' ', '\t']).len();
        let last = self.leaf(solid, Side::Before);
        let is_open = |kind| matches!(kind, Some(LetBinding | SetRule | ShowRule | DestructAssignment));
        if last.is_some_and(|leaf| matches!(leaf.kind(), Eq | Colon) && is_open(leaf.parent_kind())) {
            return Mode::Code;
        }
        let mut around = self.leaf(offset, Side::Before);
        while let Some(node) = around {
            match node.kind() {
                Markup => return Mode::Markup,
                // At its end one is behind it.
                Math | Equation if offset < node.range().end => return Mode::Math,
                Code | CodeBlock | Args | Array | Dict | Params | Parenthesized | LetBinding | SetRule | ShowRule
                    if offset < node.range().end =>
                {
                    return Mode::Code;
                }
                _ => around = node.parent().cloned(),
            }
        }
        Mode::Markup
    }

    /// The equation around an offset, with its delimiters.
    pub fn equation_at(&self, offset: usize) -> Option<Range<usize>> {
        let mut around = self.leaf(offset, Side::After);
        while let Some(node) = around {
            if node.kind() == SyntaxKind::Equation {
                return Some(node.range());
            }
            around = node.parent().cloned();
        }
        None
    }
}

fn each<'a>(node: &LinkedNode<'a>, hear: &mut dyn FnMut(&LinkedNode<'a>)) {
    hear(node);
    node.children().for_each(|child| each(&child, hear));
}

fn colour(node: &LinkedNode, part: &Range<usize>, found: &mut Vec<(Range<usize>, Token)>) {
    let range = node.range();
    if range.end <= part.start || range.start >= part.end {
        return;
    }
    let token = match node.kind() {
        SyntaxKind::HeadingMarker => Some(Token::Command),
        // The names of functions in mathematics are what commands are in LaTeX.
        SyntaxKind::MathIdent => Some(Token::Command),
        _ => match highlight(node) {
            Some(Tag::Comment) => Some(Token::Comment),
            Some(Tag::Raw | Tag::String) => Some(Token::Verbatim),
            Some(Tag::Label | Tag::Ref) => Some(Token::Key),
            Some(Tag::MathDelimiter) => Some(Token::Math),
            Some(Tag::Escape) => Some(Token::Escape),
            Some(Tag::Keyword | Tag::Function | Tag::Interpolated) => Some(Token::Command),
            Some(Tag::Link) => Some(Token::Name),
            Some(Tag::Punctuation | Tag::ListMarker | Tag::MathOperator | Tag::Operator) => Some(Token::Mark),
            _ => None,
        },
    };
    // The text that a reference is given is text of its own.
    let has_more = node.kind() == SyntaxKind::Ref && node.children().len() > 1;
    match token.filter(|_| !has_more) {
        Some(token) => {
            let (start, end) = (range.start.max(part.start), range.end.min(part.end));
            found.push((start - part.start..end - part.start, token));
        }
        None if node.kind() == SyntaxKind::RefMarker => {
            found.push((range.start.max(part.start) - part.start..range.end.min(part.end) - part.start, Token::Key));
        }
        None => node.children().for_each(|child| colour(&child, part, found)),
    }
}

/// The key of a label.
fn key(node: &LinkedNode) -> Option<Range<usize>> {
    let range = node.range();
    let is_whole = range.len() > 2 && node.leaf_text().ends_with('>');
    is_whole.then(|| range.start + 1..range.end - 1)
}

/// What is in the quotes of a string. The last one may be missing.
fn inner(node: &LinkedNode) -> Range<usize> {
    let (range, text) = (node.range(), node.leaf_text());
    let is_closed = text.len() > 1 && text.ends_with('"');
    range.start + 1..range.end - usize::from(is_closed)
}

/// One that is not closed yet is read as an error.
fn is_string(node: &LinkedNode) -> bool {
    node.kind() == SyntaxKind::Str || node.kind() == SyntaxKind::Error && node.leaf_text().starts_with('"')
}

/// The endings of the files that a string may name, if it names one.
fn files_of(node: &LinkedNode) -> Option<&'static [&'static str]> {
    match node.parent_kind() {
        Some(SyntaxKind::ModuleInclude | SyntaxKind::ModuleImport) => Some(SOURCES),
        _ => reader(node).map(|(_, endings)| endings),
    }
}

/// The function that a string is the first argument of, if that reads a file.
fn reader(node: &LinkedNode) -> Option<(&'static str, &'static [&'static str])> {
    // Several bibliographies are given in brackets.
    let array = node.parent().filter(|array| array.kind() == SyntaxKind::Array);
    let given = array.unwrap_or(node);
    let args = given.parent().filter(|args| args.kind() == SyntaxKind::Args)?;
    let call = args.parent().filter(|call| call.kind() == SyntaxKind::FuncCall)?;
    let is_file = |given: &LinkedNode| is_string(given) || given.kind() == SyntaxKind::Array;
    let is_first = args.children().find(is_file)?.offset() == given.offset();
    let name = call.children().next().filter(|name| name.kind() == SyntaxKind::Ident)?;
    let is_it = |reader: &str| name.leaf_text() == reader && (array.is_none() || reader == "bibliography");
    READERS.into_iter().find(|(reader, _)| is_first && is_it(reader))
}

fn is_new_name(leaf: &LinkedNode) -> bool {
    match leaf.parent_kind() {
        Some(SyntaxKind::LetBinding | SyntaxKind::Closure) => leaf.prev_sibling_kind() == Some(SyntaxKind::Let),
        Some(SyntaxKind::Params | SyntaxKind::Destructuring) => true,
        _ => false,
    }
}

/// The key of the label that something has. In Typst that comes right after it.
fn label_of(node: &LinkedNode) -> Option<Range<usize>> {
    if node.parent_kind() != Some(SyntaxKind::Markup) || is_text(node.kind()) {
        return None;
    }
    let mut next = node.next_sibling_with_trivia();
    while next.as_ref().is_some_and(|next| next.kind() == SyntaxKind::Space) {
        next = next?.next_sibling_with_trivia();
    }
    next.filter(|next| next.kind() == SyntaxKind::Label).and_then(|label| key(&label))
}

fn is_text(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::Text
            | SyntaxKind::Space
            | SyntaxKind::Parbreak
            | SyntaxKind::Label
            | SyntaxKind::Hash
            | SyntaxKind::SmartQuote
            | SyntaxKind::LineComment
            | SyntaxKind::BlockComment
    )
}

fn part(node: &LinkedNode) -> Option<Part> {
    let kind = node.kind();
    if kind == SyntaxKind::Heading {
        let level = node.children().next().map_or(1, |marker| marker.leaf_text().len());
        let name = words(node);
        return (!name.is_empty()).then(|| Part {
            sort: Sort::Heading(level),
            name,
            label: label_of(node),
            range: node.range(),
        });
    }
    let label = label_of(node);
    let called = match kind {
        SyntaxKind::FuncCall => {
            node.children().next().filter(|name| name.kind() == SyntaxKind::Ident)?.leaf_text().to_string()
        }
        SyntaxKind::Equation if label.is_some() => "equation".to_owned(),
        _ if label.is_some() && node.parent_kind() == Some(SyntaxKind::Markup) => String::new(),
        _ => return None,
    };
    let caption = if called == "figure" { caption(node) } else { given_name(node) };
    if label.is_none() && (called != "figure" || caption.is_none()) {
        return None;
    }
    let sort = match called.as_str() {
        "equation" => Sort::Equation,
        "figure" => Sort::Figure,
        _ => Sort::Other,
    };
    let what = if called.is_empty() { "Text".to_owned() } else { capitalized(&called) };
    let name = match caption {
        Some(caption) if called == "figure" => format!("{what}: {caption}"),
        Some(name) => format!("{what} ({name})"),
        None => what,
    };
    // With the sign before a call.
    let start = node.prev_sibling_with_trivia().filter(|before| before.kind() == SyntaxKind::Hash);
    let start = start.map_or(node.offset(), |hash| hash.offset());
    Some(Part { sort, name, label, range: start..node.range().end })
}

fn capitalized(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// What stands under a figure.
fn caption(call: &LinkedNode) -> Option<String> {
    let args = call.children().find(|child| child.kind() == SyntaxKind::Args)?;
    said(&argument(&args, &["caption"])?)
}

/// What a statement is called: `theorem("Euclid")[…]`, or with `title` or `name`.
fn given_name(call: &LinkedNode) -> Option<String> {
    let args = call.children().find(|child| child.kind() == SyntaxKind::Args)?;
    let is_said = |node: &LinkedNode| matches!(node.kind(), SyntaxKind::Str | SyntaxKind::ContentBlock);
    let named = argument(&args, &["title", "name"]).filter(is_said);
    let first = || {
        // Only if what it says comes after the brackets.
        let mut parts = args.children();
        let first = parts.find(|part| is_said(part) || part.kind() == SyntaxKind::RightParen).filter(is_said)?;
        parts.find(|part| part.kind() == SyntaxKind::RightParen)?;
        parts.any(|part| part.kind() == SyntaxKind::ContentBlock).then_some(first)
    };
    said(&named.or_else(first)?)
}

/// The value of an argument with one of these names.
fn argument<'a>(args: &LinkedNode<'a>, names: &[&str]) -> Option<LinkedNode<'a>> {
    let is_it = |part: &LinkedNode| {
        part.kind() == SyntaxKind::Named
            && part.children().next().is_some_and(|name| names.contains(&name.leaf_text().as_str()))
    };
    args.children().find(is_it)?.children().last()
}

fn said(node: &LinkedNode) -> Option<String> {
    let text = match node.kind() {
        SyntaxKind::Str => node.leaf_text().trim_matches('"').to_owned(),
        _ => words(node),
    };
    Some(text).filter(|text| !text.is_empty())
}

/// What a piece of the source says, without its marks.
fn words(node: &SyntaxNode) -> String {
    fn collect(node: &SyntaxNode, said: &mut String) {
        match node.kind() {
            SyntaxKind::HeadingMarker
            | SyntaxKind::Star
            | SyntaxKind::Underscore
            | SyntaxKind::LeftBracket
            | SyntaxKind::RightBracket
            | SyntaxKind::Label
            | SyntaxKind::LineComment
            | SyntaxKind::BlockComment => {}
            SyntaxKind::Equation => said.push_str(node.full_text().trim_matches('$').trim()),
            _ if node.children().len() == 0 => said.push_str(node.leaf_text()),
            _ => node.children().for_each(|child| collect(child, said)),
        }
    }
    let mut said = String::new();
    collect(node, &mut said);
    said.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAPER: &str = "#import \"macros.typ\": *\n= First _part_ <sec:a>\n#include \"chapters/one.typ\"\nSee @eq:a and @fig:b[Plot].\n\n$ integral_0^1 x dif x $ <eq:a>\n\n#figure(image(\"plot.svg\"), caption: [A *bold* plot]) <fig:b>\n== Second\n// @none <none>\n#bibliography(\"refs.bib\")\n";

    fn at(word: &str) -> usize {
        PAPER.find(word).unwrap()
    }

    #[test]
    fn a_paper_is_listed_with_its_labels() {
        let parsed = Parsed::of(PAPER);
        let said =
            |part: &Part| (part.sort, part.name.clone(), part.label.clone().map(|label| PAPER[label].to_owned()));
        let parts: Vec<_> = parsed.parts().iter().map(said).collect();
        let expected = [
            (Sort::Heading(1), "First part", Some("sec:a")),
            (Sort::Equation, "Equation", Some("eq:a")),
            (Sort::Figure, "Figure: A bold plot", Some("fig:b")),
            (Sort::Heading(2), "Second", None),
        ];
        let expected = expected.map(|(sort, name, label)| (sort, name.to_owned(), label.map(str::to_owned)));
        assert_eq!(parts, expected);
        assert_eq!(parsed.labels().len(), 3);
        let links: Vec<_> = parsed.links().into_iter().map(|link| link.path).collect();
        assert_eq!(links, ["macros.typ", "chapters/one.typ", "refs.bib"]);
    }

    #[test]
    fn a_statement_goes_by_its_name() {
        let named = |call: &str| {
            let text = format!("{call} <a>\n");
            Parsed::of(&text).parts().into_iter().map(|part| part.name).collect::<Vec<_>>()
        };
        assert_eq!(named("#theorem(\"Euclid\")[Many.]"), ["Theorem (Euclid)"]);
        assert_eq!(named("#lemma([A _good_ one])[Many.]"), ["Lemma (A good one)"]);
        assert_eq!(named("#theorem(title: \"Euclid\", [Many.])"), ["Theorem (Euclid)"]);
        assert_eq!(named("#theorem(name: [Euclid])[Many.]"), ["Theorem (Euclid)"]);
        // What it says is not its name.
        for call in ["#theorem[Many.]", "#theorem([Many.])", "#theorem(numbering: \"1\")[Many.]", "#theorem(\"Many\")"]
        {
            assert_eq!(named(call), ["Theorem"], "{call}");
        }
        assert!(Parsed::of("#theorem(\"Euclid\")[Many.]\n").parts().is_empty());
    }

    #[test]
    fn a_label_is_that_of_what_is_before_it() {
        let parsed = Parsed::of(PAPER);
        let of =
            |word: &str| -> Vec<&str> { parsed.labels_at(at(word)).into_iter().map(|label| &PAPER[label]).collect() };
        assert_eq!((of("dif"), of("part_"), of("plot.svg")), (vec!["eq:a"], vec!["sec:a"], vec!["fig:b"]));
        assert_eq!((of("See"), of("Second")), (vec![], vec![]));
        let label = at("eq:a>")..at("eq:a>") + 4;
        let moved = format!("New.\n{PAPER}");
        assert_eq!(parsed.carry(&label, &moved), Some(label.start + 5..label.end + 5));
        assert_eq!(parsed.carry(&label, &PAPER.replace("dif x", "dif y")), None);
    }

    #[test]
    fn what_is_being_written_is_known_before_it_is_whole() {
        let context = |text: &str| Parsed::of(text).context(text.len());
        let name = |naming, word| Context::Name { naming, word };
        assert_eq!(context("See @"), name(Naming::Reference, 5..5));
        assert_eq!(context("See 𝕏 @eq:"), name(Naming::Reference, 10..13));
        assert_eq!(context("a@b"), Context::Nothing);
        assert_eq!(context("#include \"cha"), name(Naming::File, 10..13));
        assert_eq!(context("#image(\"pl"), name(Naming::File, 8..10));
        assert_eq!(context("#import \"@prev"), Context::Nothing);
        assert_eq!(context("#ima"), Context::Command(0..4));
        assert_eq!(context("$ inte"), Context::Command(2..6));
        assert_eq!(context("#let ne"), Context::Nothing);
        assert_eq!(context("Prose"), Context::Nothing);
        assert_eq!(context("// @eq"), Context::Nothing);
        assert_eq!(context("Title <la"), Context::Nothing);
        let whole = "See @eq:a and";
        assert_eq!(Parsed::of(whole).context(7), name(Naming::Reference, 5..7));
    }

    #[test]
    fn names_are_what_something_can_be_said_about() {
        let parsed = Parsed::of(PAPER);
        let thing = |word: &str| parsed.thing_at(at(word)).map(|range| &PAPER[range]);
        assert_eq!((thing("eq:a and"), thing("eq:a>")), (Some("eq:a"), Some("eq:a")));
        assert_eq!((thing("chapters"), thing("integral")), (Some("chapters/one.typ"), Some("integral")));
        assert_eq!((thing("See"), thing("none>")), (None, None));
    }

    #[test]
    fn a_use_is_told_from_a_label() {
        let text = "= A <a>\nSee @a, @b[p. 2] and #ref(<a>). // @c\n";
        let parsed = Parsed::of(text);
        let said = |ranges: Vec<Range<usize>>| ranges.into_iter().map(|range| &text[range]).collect::<Vec<_>>();
        assert_eq!((said(parsed.labels()), said(parsed.uses())), (vec!["a"], vec!["a", "b", "a"]));
    }

    #[test]
    fn what_is_opened_gets_its_other_half_where_that_is_meant() {
        let wants = |text: &str, opener| {
            let caret = text.find('|').unwrap();
            Parsed::of(&text.replacen('|', "", 1)).wants_closing(caret, opener)
        };
        assert!(wants("Let |", '$') && wants("Let $x$ and |.", '$') && !wants("Let $x|", '$'));
        assert!(!wants("Costs \\|", '$') && !wants("|x", '$'));
        assert!(wants("#image(|)", '"') && !wants("He said |", '"') && !wants("#image(\"a|", '"'));
        assert!(wants("#emph|", '[') && wants("$ sin| $", '(') && wants("#let f = |", '{') && !wants("A |", '{'));
        assert!(!wants("// |", '(') && !wants("#image(\"a|b\")", '('));
    }

    #[test]
    fn every_line_has_its_colours() {
        let parsed = Parsed::of(PAPER);
        let line = |word: &str| {
            let start = PAPER[..at(word)].rfind('\n').map_or(0, |end| end + 1);
            let end = start + PAPER[start..].find('\n').unwrap();
            let tokens = parsed.tokens(start..end);
            tokens.into_iter().map(|(range, token)| (PAPER[start..end][range].to_owned(), token)).collect::<Vec<_>>()
        };
        assert_eq!(line("First")[0], ("=".into(), Token::Command));
        assert!(line("First").contains(&("<sec:a>".into(), Token::Key)));
        assert!(
            line("See").contains(&("@fig:b".into(), Token::Key)) && line("See").contains(&("@eq:a".into(), Token::Key))
        );
        assert!(
            line("dif").contains(&("$".into(), Token::Math))
                && line("dif").contains(&("integral".into(), Token::Command))
        );
        assert_eq!(line("// @none"), [("// @none <none>".into(), Token::Comment)]);
        let mut parsed = Parsed::of("Text");
        parsed.update("= Text");
        assert_eq!(parsed.tokens(0..6), Parsed::of("= Text").tokens(0..6));
    }
}
