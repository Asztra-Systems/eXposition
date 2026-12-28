//! Finding a formula in the sources by how it is written.
//!
//! Two formulas are the same here if they are the same notation. What only
//! changes how it is typed makes no difference:
//!
//! * the delimiters, spaces, line breaks and comments,
//! * the spacing commands in `SPACES`, and `\displaystyle` at the beginning,
//! * braces around a script or an argument that is a single symbol,
//! * labels and tags, which are not part of the formula.
//!
//! Everything else counts, also a command that nobody knows here. Nothing is
//! said about what a formula means: `a+b` is not `b+a`, no macro is
//! expanded, and `x_0^2` is not `x^2_0`.
//!
//! A formula is read as a tree, and one is found inside another only as a run of
//! neighbours in it. So no match splits a command from its arguments, a letter
//! from its exponent or a number, and none reaches into another cell or row.

use std::ops::Range;

use super::latex;
use super::statement::without_printed;
use super::syntax::is_escaped;

/// Commands that only move things.
const SPACES: [&str; 14] = [
    ",",
    ":",
    ";",
    "!",
    ">",
    " ",
    "quad",
    "qquad",
    "enspace",
    "thinspace",
    "medspace",
    "thickspace",
    "negthinspace",
    "space",
];
/// What is about a formula and not in it, with whether it has an argument.
const ASIDE: [(&str, bool); 4] = [("label", true), ("tag", true), ("nonumber", false), ("notag", false)];
/// Commands whose argument is text, in which spaces count.
const TEXTS: [&str; 18] = [
    "text",
    "textrm",
    "textit",
    "textbf",
    "textsf",
    "texttt",
    "textup",
    "textsl",
    "textsc",
    "textmd",
    "textnormal",
    "emph",
    "mbox",
    "hbox",
    "fbox",
    "intertext",
    "shortintertext",
    "operatorname",
];
/// Commands that make other symbols of their argument. What is in it is not
/// there on its own.
const FONTS: [&str; 13] = [
    "mathbb",
    "mathcal",
    "mathscr",
    "mathfrak",
    "mathrm",
    "mathbf",
    "mathit",
    "mathsf",
    "mathtt",
    "boldsymbol",
    "bm",
    "pmb",
    "not",
];
const ONE: [&str; 20] = [
    "sqrt",
    "overline",
    "underline",
    "hat",
    "widehat",
    "tilde",
    "widetilde",
    "bar",
    "vec",
    "dot",
    "ddot",
    "check",
    "breve",
    "acute",
    "grave",
    "mathring",
    "overbrace",
    "underbrace",
    "overrightarrow",
    "substack",
];
const TWO: [&str; 10] =
    ["frac", "dfrac", "tfrac", "cfrac", "binom", "dbinom", "tbinom", "overset", "underset", "stackrel"];
/// Commands that say where the scripts of what is before them go.
const LIMITS: [&str; 2] = ["limits", "nolimits"];
/// Commands whose first argument is a name or a length, and no mathematics.
const NAMES: [&str; 17] = [
    "ref",
    "eqref",
    "pageref",
    "cref",
    "Cref",
    "autoref",
    "nameref",
    "cite",
    "hspace",
    "vspace",
    "mspace",
    "hskip",
    "mskip",
    "color",
    "textcolor",
    "href",
    "url",
];
/// Environments that say first how their columns are set.
const WITH_COLUMNS: [&str; 5] = ["array", "tabular", "subarray", "alignedat", "gatheredat"];
/// Environments made of tables. A line break in them has its height also after a
/// space, where a display takes the bracket for the next row.
const TABLES: [&str; 12] = [
    "array",
    "tabular",
    "matrix",
    "pmatrix",
    "bmatrix",
    "Bmatrix",
    "vmatrix",
    "Vmatrix",
    "smallmatrix",
    "cases",
    "dcases",
    "rcases",
];
/// Displays that take an argument of their own.
const WITH_ARGUMENT: [&str; 2] = ["alignat", "alignat*"];
/// Deeper than this nobody writes.
const DEEPEST: usize = 60;
/// How often all of the rest is read anew after something that is not closed.
/// After that each paragraph is read by itself.
const RESTARTS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Symbol(char),
    Command(String),
    Group,
    /// `^` or `_` with what it raises or lowers.
    Script(char),
    /// A command with its text.
    Text(String, String),
    /// Between `\left` and `\right`, with both delimiters.
    Fence(String, String),
    Environment(String),
}

#[derive(Clone, Debug)]
struct Node {
    kind: Kind,
    /// Each a run of neighbours: the arguments, or the cells of all the rows.
    parts: Vec<Vec<Node>>,
    range: Range<usize>,
}

/// Ranges say where something is, not what it is.
impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.parts == other.parts
    }
}

type Row = Vec<Vec<Node>>;
/// Rows with the places of what divides them and their cells.
type Rows = (Vec<Row>, Vec<Range<usize>>);

/// Something in a formula is not closed, or is still to come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unfinished;

struct Reader<'a> {
    text: &'a str,
    at: usize,
    end: usize,
    depth: usize,
    is_table: bool,
}

type Read<T> = Result<T, Unfinished>;

/// Where a run of neighbours ends.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    End,
    Brace,
    Right,
    Environment,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str, range: Range<usize>) -> Self {
        Self { text, at: range.start, end: range.end, depth: 0, is_table: false }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..self.end]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// Spaces and comments, which end with their line.
    fn skip(&mut self) {
        while let Some(c) = self.peek() {
            if c == '%' {
                self.at = self.rest().find('\n').map_or(self.end, |at| self.at + at + 1);
            } else if c.is_whitespace() || c == '~' {
                self.at += c.len_utf8();
            } else {
                return;
            }
        }
    }

    /// The name of the command that begins here, without its backslash.
    fn command(&mut self) -> Read<&'a str> {
        let rest = &self.rest()[1..];
        let letters = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
        let length = if letters > 0 { letters } else { rest.chars().next().ok_or(Unfinished)?.len_utf8() };
        self.at += 1 + length;
        Ok(&rest[..length])
    }

    /// The contents of a group, as they are written.
    fn raw(&mut self) -> Read<Range<usize>> {
        self.skip();
        if self.peek() != Some('{') {
            return Err(Unfinished);
        }
        let (start, mut depth) = (self.at + 1, 0_usize);
        for (at, byte) in self.rest().bytes().enumerate() {
            match byte {
                b'{' if !is_escaped(self.text, self.at + at) => depth += 1,
                b'}' if !is_escaped(self.text, self.at + at) => {
                    depth -= 1;
                    if depth == 0 {
                        let end = self.at + at;
                        self.at = end + 1;
                        return Ok(start..end);
                    }
                }
                _ => {}
            }
        }
        Err(Unfinished)
    }

    /// The contents of brackets right here, as an argument that may be left out.
    fn option(&mut self) -> Option<String> {
        let before = self.at;
        self.skip();
        let found = self.rest().strip_prefix('[').and_then(|rest| Some(rest[..rest.find(']')?].to_owned()));
        match &found {
            Some(found) => self.at += found.len() + 2,
            None => self.at = before,
        }
        found
    }

    /// The index of a root, which is mathematics too.
    fn index(&mut self) -> Read<Option<Vec<Node>>> {
        self.skip();
        let start = self.at;
        if self.peek() != Some('[') {
            return Ok(None);
        }
        self.option().ok_or(Unfinished)?;
        Self::new(self.text, start + 1..self.at - 1).run(Until::End).map(Some)
    }

    /// All rows with their cells, up to where this ends.
    fn rows(&mut self, until: Until) -> Read<Vec<Row>> {
        Ok(self.divided(until)?.0)
    }

    fn divided(&mut self, until: Until) -> Read<Rows> {
        let mut rows: Vec<Row> = vec![vec![Vec::new()]];
        let mut between = Vec::new();
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err(Unfinished);
        }
        loop {
            self.skip();
            let row = rows.last_mut().expect("there is one");
            let is_first = row.len() == 1 && row[0].is_empty();
            let run = row.last_mut().expect("there is one");
            let start = self.at;
            let Some(c) = self.peek() else {
                self.depth -= 1;
                return if until == Until::End { Ok((rows, between)) } else { Err(Unfinished) };
            };
            match c {
                '}' => {
                    self.at += 1;
                    self.depth -= 1;
                    return if until == Until::Brace { Ok((rows, between)) } else { Err(Unfinished) };
                }
                '&' => {
                    self.at += 1;
                    between.push(start..self.at);
                    row.push(Vec::new());
                }
                '$' => return Err(Unfinished),
                '\\' => {
                    let name = self.command()?;
                    if name == "\\" {
                        self.at += usize::from(self.peek() == Some('*'));
                        if self.is_table || self.peek() == Some('[') {
                            self.option();
                        }
                        between.push(start..self.at);
                        rows.push(vec![Vec::new()]);
                    } else if name == "right" && until == Until::Right || name == "end" && until == Until::Environment {
                        self.depth -= 1;
                        return Ok((rows, between));
                    } else if SPACES.contains(&name) || is_first && name == "displaystyle" {
                    } else if let Some((_, has_argument)) = ASIDE.iter().find(|(aside, _)| *aside == name) {
                        if *has_argument {
                            self.at += usize::from(self.peek() == Some('*'));
                            self.raw()?;
                        }
                    } else {
                        let node = self.after_command(name, start)?;
                        run.push(node);
                    }
                }
                _ => {
                    let node = self.node()?;
                    run.push(node);
                }
            }
        }
    }

    /// Neighbours without rows of their own. A line break in them is a symbol.
    fn run(&mut self, until: Until) -> Read<Vec<Node>> {
        let (rows, between) = self.divided(until)?;
        let mut between = between.into_iter();
        let mut all = Vec::new();
        for (index, row) in rows.into_iter().enumerate() {
            for (at, cell) in row.into_iter().enumerate() {
                let kind = if at > 0 { Kind::Symbol('&') } else { Kind::Command("\\".into()) };
                if index + at > 0 {
                    all.extend(between.next().map(|range| symbol(kind, range)));
                }
                all.extend(cell);
            }
        }
        Ok(all)
    }

    /// What begins with something else than a backslash.
    fn node(&mut self) -> Read<Node> {
        let start = self.at;
        let c = self.peek().ok_or(Unfinished)?;
        self.at += c.len_utf8();
        let (kind, parts) = match c {
            '{' => (Kind::Group, vec![self.run(Until::Brace)?]),
            '^' | '_' => (Kind::Script(c), vec![self.argument()?]),
            c => (Kind::Symbol(c), Vec::new()),
        };
        Ok(Node { kind, parts, range: start..self.at })
    }

    /// The argument of a command or of a script: a group, or one symbol. The
    /// braces of a group do not count.
    fn argument(&mut self) -> Read<Vec<Node>> {
        self.skip();
        let start = self.at;
        match self.peek().ok_or(Unfinished)? {
            '{' => {
                self.at += 1;
                self.run(Until::Brace)
            }
            '}' | '&' | '^' | '_' | '$' => Err(Unfinished),
            '\\' => {
                let name = self.command()?;
                match name {
                    "\\" | "right" | "end" => Err(Unfinished),
                    name if FONTS.contains(&name)
                        || TEXTS.contains(&name)
                        || TWO.contains(&name)
                        || ONE.contains(&name) =>
                    {
                        Ok(vec![self.after_command(name, start)?])
                    }
                    name => Ok(vec![symbol(Kind::Command(name.into()), start..self.at)]),
                }
            }
            c => {
                self.at += c.len_utf8();
                Ok(vec![symbol(Kind::Symbol(c), start..self.at)])
            }
        }
    }

    fn after_command(&mut self, name: &str, start: usize) -> Read<Node> {
        let (kind, parts) = match name {
            "begin" => {
                let name = self.raw()?;
                let name = self.text[name].to_owned();
                let bare = name.trim_end_matches('*');
                let mut set = String::new();
                if self.peek() == Some('[') {
                    set.extend(self.option().map(|place| format!("[{place}]")));
                }
                if WITH_COLUMNS.contains(&bare) {
                    set.push_str(&self.words()?);
                }
                let outer = std::mem::replace(&mut self.is_table, TABLES.contains(&bare));
                let rows = self.rows(Until::Environment);
                self.is_table = outer;
                let (rows, closed) = (rows?, self.raw()?);
                if self.text[closed] != name {
                    return Err(Unfinished);
                }
                let set = (!set.is_empty()).then(|| vec![symbol(Kind::Text(String::new(), set), start..start)]);
                (Kind::Environment(name), set.into_iter().chain(rows_as_parts(rows)).collect())
            }
            "end" | "right" => return Err(Unfinished),
            "left" => {
                let open = self.delimiter()?;
                let inside = self.run(Until::Right)?;
                let close = self.delimiter()?;
                (Kind::Fence(open, close), vec![inside])
            }
            _ if TEXTS.contains(&name) => {
                let star = if self.rest().starts_with('*') { "*" } else { "" };
                self.at += star.len();
                (Kind::Text(format!("{name}{star}"), self.words()?), Vec::new())
            }
            _ => {
                let mut parts = Vec::new();
                if name == "sqrt" {
                    parts.extend(self.index()?);
                }
                let star = NAMES.contains(&name) && self.rest().starts_with('*');
                self.at += usize::from(star);
                if NAMES.contains(&name) && self.rest().starts_with('{') {
                    let from = self.at;
                    let words = self.words()?;
                    parts.push(vec![symbol(Kind::Text(if star { "*" } else { "" }.into(), words), from..self.at)]);
                }
                let count =
                    if TWO.contains(&name) { 2 } else { usize::from(ONE.contains(&name) || FONTS.contains(&name)) };
                for _ in 0..count {
                    parts.push(self.argument()?);
                }
                // Groups after a command that is not known here are its arguments,
                // as far as anybody can tell.
                while count == 0 && !is_symbol(name) && self.rest().starts_with('{') {
                    let from = self.at;
                    let inside = self.raw()?;
                    let has_text = self.text[inside.clone()]
                        .match_indices('$')
                        .any(|(at, _)| !is_escaped(self.text, inside.start + at));
                    self.at = from;
                    parts.push(if has_text {
                        let words = self.words()?;
                        vec![symbol(Kind::Text(String::new(), words), from..self.at)]
                    } else {
                        self.argument()?
                    });
                }
                (Kind::Command(name.into()), parts)
            }
        };
        Ok(Node { kind, parts, range: start..self.at })
    }

    /// The contents of a group as text, in which one space is as good as several.
    fn words(&mut self) -> Read<String> {
        let text = self.raw()?;
        let text = &self.text[text];
        let words: Vec<&str> = text.split_whitespace().collect();
        let has = |is: bool| if is { " " } else { "" };
        let (before, after) = (has(text.starts_with(char::is_whitespace)), has(text.ends_with(char::is_whitespace)));
        Ok(format!("{before}{}{after}", words.join(" ")))
    }

    fn delimiter(&mut self) -> Read<String> {
        self.skip();
        match self.peek().ok_or(Unfinished)? {
            '\\' => Ok(format!("\\{}", self.command()?)),
            c => {
                self.at += c.len_utf8();
                Ok(c.to_string())
            }
        }
    }
}

fn symbol(kind: Kind, range: Range<usize>) -> Node {
    Node { kind, parts: Vec::new(), range }
}

/// Whether a command stands for itself and takes nothing.
fn is_symbol(name: &str) -> bool {
    latex::math_symbol(name).is_some() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) || name == "displaystyle"
}

/// The cells of all rows, with an empty one between two rows so that rows and
/// cells are not mistaken for each other.
fn rows_as_parts(rows: Vec<Row>) -> Vec<Vec<Node>> {
    let mut parts = Vec::new();
    for (index, row) in without_last(rows).into_iter().enumerate() {
        if index > 0 {
            parts.push(vec![symbol(Kind::Command("\\".into()), 0..0)]);
        }
        parts.extend(row);
    }
    parts
}

/// A line break at the end begins no row.
fn without_last(mut rows: Vec<Row>) -> Vec<Row> {
    if rows.len() > 1 && rows.last().is_some_and(|row| row.iter().all(Vec::is_empty)) {
        rows.pop();
    }
    rows
}

/// What is between the delimiters of a formula, if it has both.
fn inside(text: &str, range: &Range<usize>) -> Option<Range<usize>> {
    let formula = &text[range.clone()];
    for (open, close) in [("$$", "$$"), ("$", "$"), ("\\(", "\\)"), ("\\[", "\\]")] {
        if let Some(rest) = formula.strip_prefix(open) {
            let end = range.end - close.len();
            let is_closed = rest.ends_with(close) && end >= range.start + open.len() && !is_escaped(text, end);
            return is_closed.then(|| range.start + open.len()..end);
        }
    }
    let rest = formula.strip_prefix("\\begin{")?;
    let name = &rest[..rest.find('}')?];
    let close = format!("\\end{{{name}}}");
    let start = range.start + "\\begin{}".len() + name.len();
    let mut found = start..range.end.checked_sub(close.len()).filter(|end| *end >= start)?;
    if !formula.ends_with(&close) {
        return None;
    }
    if WITH_ARGUMENT.contains(&name) {
        let mut reader = Reader::new(text, found.clone());
        reader.raw().ok()?;
        found.start = reader.at;
    }
    Some(found)
}

/// Whether a paragraph ends in it, which no formula survives. Then a delimiter is
/// missing, and it was read together with what follows.
fn is_broken(formula: &str) -> bool {
    formula.lines().any(|line| line.trim().is_empty())
}

/// A formula in a text with what is between its delimiters.
struct Region {
    whole: Range<usize>,
    inside: Range<usize>,
}

/// The formulas of a text that have both delimiters. After one that has not,
/// reading begins again with the next paragraph.
fn regions(text: &str) -> Vec<Region> {
    let (mut found, mut from) = (Vec::new(), 0);
    for _ in 0..RESTARTS {
        let Some(start) = regions_until_broken(text, from..text.len(), &mut found) else { return found };
        let Some(next) = next_paragraph(text, start) else { return found };
        from = next;
    }
    // No formula goes on over the end of a paragraph, but what is printed as it
    // is does.
    let text = without_printed(text);
    while from < text.len() {
        let next = next_paragraph(&text, from + 1).unwrap_or(text.len());
        regions_until_broken(&text, from..next, &mut found);
        from = next;
    }
    found
}

/// Where the first empty line from an offset on begins.
fn next_paragraph(text: &str, from: usize) -> Option<usize> {
    let from = text.ceil_char_boundary(from);
    let mut lines = text[from..].match_indices('\n').map(|(at, _)| from + at + 1);
    lines.find(|at| *at < text.len() && text[*at..].lines().next().is_none_or(|line| line.trim().is_empty()))
}

/// Read the formulas of a part of a text, up to one that is not closed. Returns
/// where that begins.
fn regions_until_broken(text: &str, part: Range<usize>, found: &mut Vec<Region>) -> Option<usize> {
    let from = part.start;
    let mut regions = latex::parse(&text[part]).math_regions;
    regions.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
    for (range, _) in regions {
        let whole = from + range.start..from + range.end;
        match inside(text, &whole).filter(|_| !is_broken(&text[whole.clone()])) {
            Some(inside) => found.push(Region { whole, inside }),
            None => return Some(whole.start),
        }
    }
    None
}

/// A formula to look for.
#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    rows: Vec<Row>,
}

/// A formula that was found, without its delimiters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub range: Range<usize>,
    /// It is all of a formula, or a row of a display. Otherwise it is part of
    /// what is in `around`.
    pub is_whole: bool,
    pub around: Range<usize>,
}

impl Formula {
    /// Read what was typed, with delimiters or without. Nothing was typed if there
    /// is nothing to look for.
    pub fn of(typed: &str) -> Result<Option<Self>, Unfinished> {
        let trimmed = typed.trim();
        let start = typed.len() - typed.trim_start().len();
        let whole = start..start + trimmed.len();
        const OPENINGS: [&str; 3] = ["$", "\\(", "\\["];
        let is_display = trimmed.starts_with("\\begin{")
            && latex::parse(trimmed).math_regions.first().is_some_and(|(r, _)| r.start == 0);
        let range = match OPENINGS.iter().any(|opening| trimmed.starts_with(opening)) || is_display {
            true => inside(typed, &whole).ok_or(Unfinished)?,
            false => whole,
        };
        let rows = without_last(Reader::new(typed, range).rows(Until::End)?);
        let first = rows.iter().flatten().flatten().next();
        match first {
            None => Ok(None),
            Some(Node { kind: Kind::Script(_), .. }) => Err(Unfinished),
            Some(_) => Ok(Some(Self { rows })),
        }
    }

    /// Where the formula is in a text, in the order it is read.
    pub fn find_in(&self, text: &str) -> Vec<Found> {
        let mut found = Vec::new();
        for region in regions(text) {
            let Ok(rows) = Reader::new(text, region.inside.clone()).rows(Until::End) else { continue };
            self.find_in_rows(&without_last(rows), &region.inside, &mut found);
        }
        found.sort_by_key(|one| one.range.start);
        found.dedup();
        found
    }

    fn find_in_rows(&self, rows: &[Row], around: &Range<usize>, found: &mut Vec<Found>) {
        let mut add = |range: Range<usize>, is_whole| {
            found.push(Found { range, is_whole, around: around.clone() });
        };
        if let [sought] = self.rows.as_slice() {
            for row in rows {
                if row == sought {
                    add(extent(row), true);
                } else if let [sought] = sought.as_slice() {
                    for cell in row {
                        find_run(sought, cell, &mut |range| add(range, false));
                    }
                }
            }
            return;
        }
        let count = self.rows.len();
        let mut at = 0;
        while at + count <= rows.len() {
            if rows[at..at + count] == self.rows {
                let (first, last) = (extent(&rows[at]), extent(&rows[at + count - 1]));
                add(first.start..last.end, count == rows.len());
                at += count;
            } else {
                at += 1;
            }
        }
    }
}

fn extent(row: &Row) -> Range<usize> {
    let mut nodes = row.iter().flatten();
    let first = nodes.next().map_or(0..0, |node| node.range.clone());
    first.start..nodes.next_back().map_or(first.end, |node| node.range.end)
}

/// Whether what is at `at` belongs to what is before it: an exponent, a prime,
/// limits, or the next digit of a number.
fn is_joined(run: &[Node], at: usize) -> bool {
    let is_digit = |at: usize| matches!(run.get(at), Some(Node { kind: Kind::Symbol('0'..='9'), .. }));
    let is_point = |at: usize| matches!(run.get(at), Some(Node { kind: Kind::Symbol('.'), .. }));
    if at == 0 || at >= run.len() {
        return false;
    }
    match run[at].kind {
        Kind::Script(_) | Kind::Symbol('\'') => true,
        Kind::Command(ref name) if LIMITS.contains(&name.as_str()) => true,
        _ if is_digit(at) => is_digit(at - 1) || is_point(at - 1) && at > 1 && is_digit(at - 2),
        _ => is_point(at) && is_digit(at - 1) && is_digit(at + 1),
    }
}

/// Find neighbours in a run and in all that is in it.
fn find_run(sought: &[Node], run: &[Node], add: &mut dyn FnMut(Range<usize>)) {
    let count = sought.len();
    let mut at = 0;
    while at < run.len() {
        let is_here = at + count <= run.len()
            && !is_joined(run, at)
            && !is_joined(run, at + count)
            && run[at..at + count] == *sought;
        if is_here {
            add(run[at].range.start..run[at + count - 1].range.end);
            at += count;
            continue;
        }
        let node = &run[at];
        if !is_font(node) {
            node.parts.iter().for_each(|part| find_run(sought, part, add));
        }
        at += 1;
    }
}

/// A formula as it is written, without its comments and in one line.
pub fn on_one_line(formula: &str) -> String {
    let without_comment = |line: &str| {
        let end = line.match_indices('%').map(|(at, _)| at).find(|at| !is_escaped(line, *at));
        line[..end.unwrap_or(line.len())].trim().to_owned()
    };
    let lines: Vec<String> = formula.lines().map(without_comment).filter(|line| !line.is_empty()).collect();
    lines.join(" ")
}

/// A formula in a text around something in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Around {
    /// All of it, without delimiters. Of a display with several rows that is the
    /// row.
    pub whole: Range<usize>,
    /// The least part of it that holds what was asked about, and can be looked
    /// for by itself.
    pub part: Range<usize>,
}

/// The formula that a stretch of text is in, or the only one that it touches.
/// `None` if that is none, or several, or several rows of one.
pub fn around(text: &str, asked: &Range<usize>) -> Option<Around> {
    let asked = asked.start..asked.end.max(asked.start + 1);
    let holds = |outer: &Range<usize>, inner: &Range<usize>| outer.start <= inner.start && inner.end <= outer.end;
    let regions = regions(text);
    let touched: Vec<&Region> =
        regions.iter().filter(|one| one.whole.start < asked.end && asked.start < one.whole.end).collect();
    // A formula can be in the text of another one.
    let closest = touched.iter().rfind(|one| holds(&one.whole, &asked));
    let region = match (closest, touched.first()) {
        (Some(one), _) => one,
        (None, Some(one)) if touched.iter().all(|other| holds(&one.whole, &other.whole)) => one,
        _ => return None,
    };
    let rows = without_last(Reader::new(text, region.inside.clone()).rows(Until::End).ok()?);
    let within = asked.start.max(region.inside.start)..asked.end.min(region.inside.end);
    let mut touched = rows.iter().filter(|row| {
        let row = extent(row);
        row.start < within.end && within.start < row.end
    });
    let row = match (touched.next(), touched.next(), rows.as_slice()) {
        (Some(row), None, _) | (None, _, [row]) => row,
        _ => return None,
    };
    let whole = extent(row);
    let part = match row.as_slice() {
        [cell] if !within.is_empty() => least(cell, &within).unwrap_or_else(|| whole.clone()),
        _ => whole.clone(),
    };
    Some(Around { whole, part })
}

/// The fewest neighbours that hold a stretch of text between them.
fn least(run: &[Node], within: &Range<usize>) -> Option<Range<usize>> {
    let mut first = run.iter().position(|node| node.range.end > within.start)?;
    let mut last = run.iter().rposition(|node| node.range.start < within.end)?;
    if first == last && !is_font(&run[first]) {
        let holds = |part: &&Vec<Node>| {
            let (first, last) = (part.first(), part.last());
            first.zip(last).is_some_and(|(a, b)| a.range.start <= within.start && within.end <= b.range.end)
        };
        if let Some(part) = run[first].parts.iter().find(holds) {
            return least(part, within);
        }
    }
    while is_joined(run, first) {
        first -= 1;
    }
    while is_joined(run, last + 1) {
        last += 1;
    }
    (first <= last).then(|| run[first].range.start..run[last].range.end)
}

fn is_font(node: &Node) -> bool {
    matches!(&node.kind, Kind::Command(name) if FONTS.contains(&name.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole_and_inside(query: &str, text: &str) -> (Vec<String>, Vec<String>) {
        let found = Formula::of(query).unwrap().unwrap().find_in(text);
        let of = |is_whole| {
            let found = found.iter().filter(|one| one.is_whole == is_whole);
            found.map(|one| text[one.range.clone()].to_owned()).collect()
        };
        (of(true), of(false))
    }

    fn is_same(a: &str, b: &str) -> bool {
        let (found, _) = whole_and_inside(a, &format!("Text ${b}$ text."));
        let (back, _) = whole_and_inside(b, &format!("\\[{a}\\]"));
        assert_eq!(found.is_empty(), back.is_empty(), "{a} and {b}");
        !found.is_empty()
    }

    const GAUSS: &str = r"\int_0^\infty e^{-x^2}\,dx";

    #[test]
    fn only_how_it_is_typed_makes_no_difference() {
        for other in [
            r"\int_{0}^{\infty} e^{-x^{2}} dx",
            r"\displaystyle \int_0^\infty e^{-x^2}\;d x",
            "\\int_0^\\infty % from zero\n e^{-x^2}\\quad\r\n dx",
            r"\int_{ 0 }^\infty\!e^{-x^2}\,dx\label{eq:g}\nonumber",
        ] {
            assert!(is_same(GAUSS, other), "{other}");
        }
        assert!(is_same(r"\frac12", r"\frac{1}{2}"));
        assert!(is_same(r"\text{a  b}", "\\text{a\nb}"));
        for typed in [GAUSS.to_owned(), format!("${GAUSS}$"), format!(" \\[ {GAUSS} \\] "), format!("$${GAUSS}$$")] {
            assert_eq!(Formula::of(&typed), Formula::of(GAUSS));
        }
        let display = format!("\\begin{{equation}}\\label{{a}} {GAUSS} \\end{{equation}}");
        assert_eq!(Formula::of(&display), Formula::of(GAUSS));
    }

    #[test]
    fn what_is_another_notation_is_another_formula() {
        for (a, b) in [
            ("x^2", "x_2"),
            ("x^{12}", "x^12"),
            (r"\frac{a}{bc}", r"\frac{ab}{c}"),
            (r"\mathbb{R}", "R"),
            (r"\text{a b}", r"\text{ab}"),
            (r"\text{ a}", r"\text{a}"),
            (r"\alpha x", r"\alphax"),
            ("a+b", "b+a"),
            ("{ab}c", "abc"),
            ("X", "x"),
            (GAUSS, r"\int_0^\infty e^{-x^3}\,dx"),
            (GAUSS, r"\int_1^\infty e^{-x^2}\,dx"),
            (GAUSS, r"\int_0^\infty e^{-t^2}\,dt"),
            (GAUSS, r"\int^\infty_0 e^{-x^2}\,dx"),
        ] {
            assert!(!is_same(a, b), "{a} and {b}");
        }
        assert_eq!(whole_and_inside("R", r"$\mathbb{R}$ and $\mathbb R$"), (vec![], vec![]));
    }

    #[test]
    fn a_part_is_found_only_where_it_can_stand_by_itself() {
        let inside = |query: &str, text: &str| whole_and_inside(query, text).1.len();
        assert_eq!(whole_and_inside(GAUSS, &format!("\\[ G={GAUSS}=1. \\]")).1, [GAUSS]);
        assert_eq!(inside("x", "$x+1$ $x^2$ $x_1$ $x'$"), 1);
        assert_eq!(inside(r"\int_0", &format!("${GAUSS}$")), 0);
        assert_eq!(inside("2", "$12+2-24+2.5+x^2+1.2$"), 2);
        assert_eq!(inside("2.5", "$2.5x+12.5+2.51$"), 1);
        assert_eq!(inside(r"\frac{a}{b}", r"$\sqrt{\frac{a}{b}}+\frac{a}{bc}$"), 1);
        assert_eq!(inside("bc", r"$\frac{a}{bc}+\foo{b}{c}$"), 1);
        assert_eq!(inside("12", r"$\frac12$"), 0);
        assert_eq!(inside("a+b", r"$\left(a+b\right)^2+{a+b}$"), 2);
        // Three of them are one and half a one.
        assert_eq!(inside("xx", "$xxx$"), 1);
    }

    #[test]
    fn nothing_reaches_over_a_cell_or_a_row() {
        let table = "\\begin{align} x&=y\\\\ z&=2 \\\\[2pt] w &= \\begin{pmatrix}a&b\\\\c&d\\end{pmatrix} \\end{align}";
        for query in ["x=y", "yz", "=yz", "2w", "ab", "bc", r"y\\w"] {
            assert_eq!(whole_and_inside(query, table), (vec![], vec![]), "{query}");
        }
        assert_eq!(whole_and_inside("=y", table).1, ["=y"]);
        assert_eq!(whole_and_inside("x&=y", table).0, ["x&=y"]);
        assert_eq!(whole_and_inside("d", table).1, ["d"]);
        assert_eq!(whole_and_inside("x&=y\\\\z&=2", table).1.len(), 1);
        assert_eq!(whole_and_inside("a", "\\begin{gather*} a \\\\ b \\\\ \\end{gather*}").0, ["a"]);
        assert_eq!(whole_and_inside("a", "$a$ $b$").0, ["a"]);
    }

    #[test]
    fn what_is_typed_is_looked_for_once_it_is_whole() {
        for typed in ["", "  ", "%", "$ $", r"\,"] {
            assert_eq!(Formula::of(typed), Ok(None), "{typed}");
        }
        for typed in [
            r"\",
            "$x",
            r"\frac{a}",
            r"\frac{a}{",
            "x^",
            "x^{2",
            r"\left(x",
            r"\begin{pmatrix}a",
            "a}",
            "^2",
            "$a$ and $b$",
            r"\text",
            r"\[x$",
            "x_^2",
        ] {
            assert_eq!(Formula::of(typed), Err(Unfinished), "{typed}");
        }
    }

    /// Kinds of source that were tried by themselves, one in a line.
    const CASES: &str = r"$x^2$
$$x^2$$
\(x^2\)
\[x^2\]
\begin{align}x&=y\\z&=2\end{align}
% $x^2$
\verb|$x^2$|
\begin{verbatim}$x^2$\end{verbatim}
\begin{lstlisting}$x^2$\end{lstlisting}
\texttt{\$x\$}
\ensuremath{x^2}
\begin{mydisplay}x^2\end{mydisplay}
\iffalse $x^2$ \fi
$\text{if $x^2$ is small} + y$
\begin{align*}x^2&=1\end{align*}
bad $x + 1

$x^2$
\[x+1

\(x^2\)
\begin{equation}x+1

$\alpha$ and $x^2$ and $y$
\begin{equation}x^2";

    #[test]
    fn formulas_are_those_that_latex_would_set_and_that_are_closed() {
        let found = Formula::of("x^2").unwrap().unwrap().find_in(CASES);
        let lines: Vec<(usize, bool)> =
            found.iter().map(|one| (CASES[..one.range.start].matches('\n').count() + 1, one.is_whole)).collect();
        assert_eq!(
            lines,
            [(1, true), (2, true), (3, true), (4, true), (14, true), (15, false), (18, true), (21, true), (24, true)]
        );
        for text in
            ["\\[", "$", "$$", "$$$", "\\(", "\\begin{equation}", "\\begin{", "\\url{", "\\", "$\\", "é$é", "\\left"]
        {
            assert_eq!(Formula::of("x").unwrap().unwrap().find_in(text), [], "{text}");
        }
    }

    #[test]
    fn a_line_break_in_an_argument_has_its_own_place() {
        for text in ["$\\sum_{\\substack{\n i<n \\\\\n j<m}} a$", r"$\left( i<n \\ b \right)$", r"$\sqrt{ i<n & b }$"] {
            let start = text.find("i<n").unwrap();
            let found = around(text, &(start..start + 3)).unwrap();
            assert_eq!(&text[found.part], "i<n", "{text}");
            let all = start..text.rfind(['b', 'm']).unwrap() + 1;
            assert_eq!(text[around(text, &all).unwrap().part], text[all]);
        }
    }

    #[test]
    fn a_bracket_begins_a_row_of_a_display_and_not_of_a_table() {
        let text = "\\begin{align*}\n[H,X] &= 2X \\\\\n[X,Y] &= Z \\\\[2pt]\n W &= Z\\end{align*}";
        assert_eq!(whole_and_inside("[X,Y] &= Z", text).0, ["[X,Y] &= Z"]);
        assert_eq!(whole_and_inside("&= Z", text), (vec![], vec![]));
        let table = "$\\begin{matrix}a \\\\ [2pt] b\\end{matrix}$";
        assert_eq!(whole_and_inside("2", table), (vec![], vec![]));
        assert_eq!(whole_and_inside("b", table).1, ["b"]);
    }

    #[test]
    fn names_lengths_and_columns_are_no_mathematics() {
        let text = r"$\begin{array}{c}a\end{array} \eqref{x} \hspace*{x} \textcolor{r}{y}$ \begin{Verbatim}$x^2$\end{Verbatim}";
        for query in ["c", "x", "r", "x^2"] {
            assert_eq!(whole_and_inside(query, text), (vec![], vec![]), "{query}");
        }
        assert_eq!(whole_and_inside("a", text).1, ["a"]);
        assert_eq!(whole_and_inside("y", text).1, ["y"]);
        assert!(!is_same(r"\begin{array}{c}a\end{array}", r"\begin{array}{r}a\end{array}"));
    }

    #[test]
    fn text_with_formulas_in_it_hides_nothing_around_it() {
        for command in ["text", "textup", "fbox", "our", "parbox{2cm}"] {
            let text = format!("\\begin{{equation}} x^2 = y \\\\quad\\{command}{{for $n>1$}}\\end{{equation}}");
            assert_eq!(whole_and_inside("x^2", &text).1, ["x^2"], "{command}");
            assert_eq!(whole_and_inside("n>1", &text).0.len(), 1, "{command}");
        }
    }

    #[test]
    fn many_formulas_without_end_hide_none_that_follow() {
        let text = format!(
            "{}{}\\begin{{verbatim}}\n\n$x^2$\n\n\\end{{verbatim}}\n\n$x^2$",
            "A lone $ here.\n\n".repeat(60),
            "Good \\(x^2\\).\n\n".repeat(30)
        );
        assert_eq!(whole_and_inside("x^2", &text).0.len(), 31);
    }

    #[test]
    fn a_formula_of_several_lines_is_shown_in_one() {
        assert_eq!(on_one_line("a % one\r\n  + 5\\%\n% two\n = b"), "a + 5\\% = b");
    }

    #[test]
    fn places_are_bytes_of_the_text_as_it_is() {
        let text = "é 𝔽 % $x$\r\n\\[\r\n x\r\n= 𝔽 \r\n\\]\r\n";
        let found = Formula::of("x=𝔽").unwrap().unwrap().find_in(text);
        assert_eq!(found.iter().map(|one| &text[one.range.clone()]).collect::<Vec<_>>(), ["x\r\n= 𝔽"]);
    }

    #[test]
    fn a_selection_leads_to_the_formula_it_is_in() {
        let text = r"By $a+\frac{x^2}{2}$ and \[ b_{10} = \mathbb{R} \] or \begin{align} c&=d \\ e&=f \end{align} or $\text{if $g$}$.";
        let ask = |words: &str| {
            let start = text.find(words).unwrap();
            around(text, &(start..start + words.len())).map(|found| (&text[found.whole], &text[found.part]))
        };
        let first = r"a+\frac{x^2}{2}";
        assert_eq!(ask("2}{"), Some((first, r"\frac{x^2}{2}")));
        assert_eq!(ask("x"), Some((first, "x^2")));
        assert_eq!(ask("x^2}{2"), Some((first, r"\frac{x^2}{2}")));
        assert_eq!(ask("a+"), Some((first, "a+")));
        assert_eq!(ask("By $a"), Some((first, "a")));
        assert_eq!(ask("0"), Some((r"b_{10} = \mathbb{R}", "10")));
        assert_eq!(ask("R"), Some((r"b_{10} = \mathbb{R}", r"\mathbb{R}")));
        assert_eq!(ask("c&"), Some(("c&=d", "c&=d")));
        assert_eq!(ask("g$"), Some(("g", "g")));
        for words in ["By ", "and", "2}$ and \\[ b", r"d \\ e"] {
            assert_eq!(ask(words), None, "{words}");
        }
    }

    /// Pairs that LaTeX sets alike, and pairs that it does not.
    #[test]
    fn grouping_scripts_and_boundaries_decide() {
        for (a, b) in [
            (r"x^{\alpha}", r"x^\alpha"),
            ("x_{i}^{2}", "x_i^2"),
            (r"\sqrt2", r"\sqrt{2}"),
            (r"\sqrt[3]{x}", r"\sqrt[3]x"),
            (r"\sqrt[ n+1 ]{x}", r"\sqrt[n+1]{x}"),
            (r"\sqrt[n + 1]{x}", r"\sqrt[n+1]{x}"),
            (r"\hat x_1", r"\hat{x}_1"),
            ("x^{y^{2}}", "x^{y^2}"),
            (r"e^{-\frac{x^2}2}", r"e^{-\frac{x^{2}}{2}}"),
            (r"\frac\pi2", r"\frac{\pi}{2}"),
            (r"\mathbb R^n", r"\mathbb{R}^{n}"),
            (r"a\ b", "ab"),
            (r"\left( x \right)", r"\left(x\right)"),
            (r"\left\{x\right\}", r"\left \{ x \right \}"),
            (r"x^\mathrm{T}", r"x^{\mathrm{T}}"),
            (r"\sum\limits_{i=1}^n", r"\sum\limits_{i=1}^{n}"),
            (r"\begin{pmatrix}a&b\\c&d\end{pmatrix}", r"\begin{pmatrix} a & b \\ c & d \\ \end{pmatrix}"),
            ("x^{*}", "x^*"),
            ("f'", "f '"),
            (r"\text{if }x", r"\text{if } x"),
            (r"x_{\mathrm{max}}", r"x_\mathrm{max}"),
            (r"\dot{\bar{x}}", r"\dot{\bar x}"),
            (r"\operatorname{rank} A", r"\operatorname{rank}A"),
            (r"a\hspace{1em}b", r"a\hspace{1em} b"),
            (r"\overset{!}{=}", r"\overset!="),
            (r"\bigl( x \bigr)", r"\bigl(x\bigr)"),
            (r"\not=", r"\not ="),
            (r"x\in A", r"x \in  A"),
            (r"\left.x\right|_{0}", r"\left. x \right|_0"),
        ] {
            assert!(is_same(a, b), "{a} and {b}");
        }
        for (a, b) in [
            ("x^{2y}", "x^2y"),
            ("x_{1}2", "x_{12}"),
            (r"\sqrt{xy}", r"\sqrt xy"),
            (r"\hat{xy}", r"\hat xy"),
            (r"\sqrt[3]{x}", r"\sqrt{x}"),
            (r"\sqrt[3]{x}", r"\sqrt3{x}"),
            (r"\in t", r"\int"),
            (r"\log n", "log n"),
            (r"\text{for all}", r"\text{for all }"),
            (r"\{x\}", "{x}"),
            ("x|y", r"x\|y"),
            ("(x)", r"\left(x\right)"),
            ("x^{y^z}", "{x^y}^z"),
            ("a_{b_c}", "{a_b}_c"),
            ("x^{-1}", "x^-1"),
            (r"\mathrm{AB}", r"\mathrm AB"),
            (r"\frac{1}{23}", r"\frac123"),
            (r"\operatorname{rank}A", "rankA"),
            (r"\text{a}b", r"\text{ab}"),
            (r"a\,b", "a,b"),
            (r"a\;b", "a;b"),
            (r"a\!", "a!"),
            (r"a\:b", "a:b"),
            (r"a\>b", "a>b"),
            (r"x\_1", "x_1"),
            (r"x\prime", r"x^\prime"),
            (r"\max_{x}y", r"\max xy"),
            (r"\frac{a}{b}", r"\dfrac{a}{b}"),
            (r"x\text{ or }y", r"x\text{or}y"),
            (r"\left[x\right)", r"\left(x\right)"),
            ("x=y", r"x\not=y"),
            ("a{b}", "ab"),
            (r"x\\y", "xy"),
            (r"\begin{pmatrix}a&b\end{pmatrix}", r"\begin{pmatrix}a\\b\end{pmatrix}"),
            (r"\operatorname{a b}", r"\operatorname*{a b}"),
        ] {
            assert!(!is_same(a, b), "{a} and {b}");
        }
    }

    #[test]
    fn a_part_ends_where_a_symbol_does() {
        for (query, text, count) in [
            ("in", r"\sin x", 0),
            ("x", r"\max x", 1),
            (r"\frac{1}{2}", r"\dfrac{1}{2}", 0),
            ("x_i", "x_i^2", 0),
            ("x^2", "x_i^2", 0),
            ("f(x)", "f(x)^2", 0),
            ("f(x)", "f(x)dx", 1),
            ("x=y", r"x\not=y", 0),
            ("=y", r"x\not=y", 0),
            (r"\alpha", r"\mathbf{\alpha}", 0),
            ("1", "x_{1}", 1),
            ("1", "x_{10}", 0),
            ("x", "|x|", 1),
            ("xy", "x{y}", 0),
            ("y^2", r"\left(x+y^2\right)", 1),
            ("x+y", r"\left(x+y^2\right)", 0),
            ("(x", r"\bigl(x\bigr)", 1),
            (r"\int", r"\int\limits_0^1 x", 0),
            (r"\sqrt{x}", r"\sqrt[3]{x}", 0),
            ("x", r"\sqrt[3]{x}", 1),
            ("G-v", "G-v'", 0),
            ("k+1", r"\binom{k+1}{2}", 1),
            ("n^2", r"\lfloor n^2/4\rfloor", 1),
            (r"\lfloor n^2/4\rfloor", r"\lfloor n^2/4\rfloor-t", 1),
            ("n", r"\sqrt[n]{x}", 1),
        ] {
            assert_eq!(whole_and_inside(query, &format!("$q+{text}+q$")).1.len(), count, "{query} in {text}");
        }
    }

    #[test]
    fn what_is_half_typed_is_said_to_be_so() {
        for typed in [
            r"\sqrt[3",
            r"\sqrt[3]",
            r"\left",
            r"\left(x\right",
            r"\begin{cases}x&y",
            r"\begin",
            r"\begin{",
            r"\frac1",
            "x_",
            "{",
            r"\mathbb",
            r"\text{a",
            r"\hat",
            r"\[",
            r"\(x",
            "$$x$",
            r"\begin{equation}x",
            r"\end{equation}",
            r"x\label{",
            r"\tag",
            "a}{b",
            r"\left(x}",
            r"{x\right)",
            r"x^{\frac{1}{2}",
            r"x\right)",
            r"\begin{pmatrix}a\end{bmatrix}",
            r"\frac{a}{b",
            "x^^2",
            r"\sum_",
            r"\overset{a}",
            r"\not",
            r"\left(x\middle|",
        ] {
            assert_eq!(Formula::of(typed), Err(Unfinished), "{typed}");
        }
    }
}
