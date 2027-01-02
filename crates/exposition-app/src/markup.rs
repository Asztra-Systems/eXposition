//! What a model writes, made into what can be shown: the little Markdown that models
//! use, with mathematics in TeX.
//!
//! Nothing is lost on the way. What is not known here is shown as it was written, and an
//! answer is copied as it was written too.

use std::rc::Rc;

use crate::prose::{Ink, Level, Look, PageLink, Span};

/// A part of an answer that stands by itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(Vec<Span>),
    Text(Vec<Span>),
    Item { depth: usize, mark: String, text: Vec<Span> },
    Quote(Vec<Span>),
    Code { language: String, text: String },
    Math { source: String, pieces: Vec<Piece> },
    Table(Vec<Vec<Vec<Span>>>),
    Rule,
}

/// A part of a displayed formula.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Run(Vec<Span>),
    Fraction(Vec<Piece>, Vec<Piece>),
    /// A sign with what goes below and above it, such as a sum.
    Big {
        sign: String,
        below: Vec<Piece>,
        above: Vec<Piece>,
    },
    /// Rows of cells between two brackets, or between nothing.
    Rows {
        open: &'static str,
        close: &'static str,
        rows: Vec<Vec<Vec<Piece>>>,
    },
}

// Blocks

/// What goes on over more than one line and is not Markdown.
enum Raw<'a> {
    Markdown(&'a str),
    Code { language: &'a str, text: &'a str },
    Math(&'a str),
}

const DISPLAYS: [&str; 7] = ["equation", "align", "gather", "multline", "eqnarray", "displaymath", "alignat"];

/// The next displayed formula: where it begins, where what is in it lies, and where it
/// ends. One that has no end yet goes on to the end of the text.
fn display_in(text: &str) -> Option<(usize, std::ops::Range<usize>, usize)> {
    let pair = |open: &str, close: &str| {
        let start = text.find(open)?;
        let inside = start + open.len();
        let end = text[inside..].find(close).map(|at| inside + at);
        Some((start, inside..end.unwrap_or(text.len()), end.map_or(text.len(), |end| end + close.len())))
    };
    let environment = || {
        let mut from = 0;
        while let Some(at) = text[from..].find("\\begin{").map(|at| from + at) {
            let name = text[at + 7..].split('}').next().unwrap_or_default();
            if DISPLAYS.contains(&name.trim_end_matches('*')) {
                let close = format!("\\end{{{name}}}");
                let inside = (at + 8 + name.len()).min(text.len());
                let end = text[inside..].find(&close).map(|found| inside + found);
                let over = end.map_or(text.len(), |end| end + close.len());
                return Some((at, inside..end.unwrap_or(text.len()), over));
            }
            from = at + 7;
        }
        None
    };
    [pair("$$", "$$"), pair("\\[", "\\]"), environment()].into_iter().flatten().min_by_key(|(start, ..)| *start)
}

fn raw(text: &str) -> Vec<Raw<'_>> {
    let mut parts = Vec::new();
    let without_code = |mut text, parts: &mut Vec<_>| {
        while let Some((start, inside, end)) = display_in(text) {
            parts.push(Raw::Markdown(&text[..start]));
            parts.push(Raw::Math(&text[inside]));
            text = &text[end..];
        }
        parts.push(Raw::Markdown(text));
    };
    // The start of what is no code, and the code that is open with its fence.
    let (mut start, mut open) = (0, None::<(&str, &str, usize)>);
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let next = at + line.len();
        let bare = line.trim();
        let fence = ["```", "~~~"].into_iter().find(|fence| bare.starts_with(fence));
        match (&open, fence) {
            (Some((known, language, from)), Some(fence))
                if *known == fence && bare.trim_matches(['`', '~']).is_empty() =>
            {
                parts.push(Raw::Code { language, text: text[*from..at].trim_end_matches('\n') });
                (start, open) = (next, None);
            }
            (None, Some(fence)) => {
                without_code(&text[start..at], &mut parts);
                open = Some((
                    fence,
                    bare.trim_start_matches(['`', '~']).split_whitespace().next().unwrap_or_default(),
                    next,
                ));
            }
            _ => {}
        }
        at = next;
    }
    match open {
        Some((_, language, from)) => parts.push(Raw::Code { language, text: text[from..].trim_end_matches('\n') }),
        None => without_code(&text[start..], &mut parts),
    }
    parts
}

/// The mark of an item and where its text begins, if a line is one.
fn item_of(line: &str) -> Option<(String, &str)> {
    if let Some(rest) = ["- ", "* ", "+ ", "• "].iter().find_map(|mark| line.strip_prefix(mark)) {
        return Some(("•".into(), rest));
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = (1..=3).contains(&digits).then(|| &line[digits..])?;
    let text = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))?;
    Some((format!("{}.", &line[..digits]), text))
}

fn is_rule(line: &str) -> bool {
    line.len() >= 3 && ["-", "*", "_"].iter().any(|one| line.replace(' ', "").replace(one, "").is_empty())
}

fn cells(line: &str) -> Vec<Vec<Span>> {
    let line = line.trim().trim_start_matches('|').trim_end_matches('|');
    line.split('|').map(|cell| inline(cell.trim())).collect()
}

/// Read a whole answer.
pub fn read(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    for part in raw(text) {
        match part {
            Raw::Code { language, text } => {
                blocks.push(Block::Code { language: language.to_owned(), text: text.to_owned() });
            }
            Raw::Math(source) if source.trim().is_empty() => {}
            Raw::Math(source) => {
                let source = source.trim().to_owned();
                blocks.push(Block::Math { pieces: display(&source), source });
            }
            Raw::Markdown(text) => read_markdown(text, &mut blocks),
        }
    }
    blocks
}

/// What the lines so far belong to.
#[derive(Default)]
enum Open {
    #[default]
    Nothing,
    Text(String),
    Item(usize, String, String),
    Quote(String),
    Table(Vec<Vec<Vec<Span>>>),
}

impl Open {
    fn end(&mut self, blocks: &mut Vec<Block>) {
        match std::mem::take(self) {
            Self::Nothing => {}
            Self::Text(text) => blocks.push(Block::Text(inline(&text))),
            Self::Item(depth, mark, text) => blocks.push(Block::Item { depth, mark, text: inline(&text) }),
            Self::Quote(text) => blocks.push(Block::Quote(inline(&text))),
            Self::Table(rows) => blocks.push(Block::Table(rows)),
        }
    }
}

fn read_markdown(text: &str, blocks: &mut Vec<Block>) {
    let mut open = Open::Nothing;
    for line in text.lines() {
        let bare = line.trim();
        let heading = bare.trim_start_matches('#');
        let hashes = bare.len() - heading.len();
        if bare.is_empty() {
            open.end(blocks);
        } else if (1..=6).contains(&hashes) && heading.starts_with(' ') {
            open.end(blocks);
            blocks.push(Block::Heading(inline(heading.trim().trim_end_matches('#').trim_end())));
        } else if is_rule(bare) {
            open.end(blocks);
            blocks.push(Block::Rule);
        } else if let Some((mark, text)) = item_of(bare) {
            open.end(blocks);
            let depth = (line.len() - line.trim_start().len()) / 2;
            open = Open::Item(depth.min(4), mark, text.to_owned());
        } else if let Some(text) = bare.strip_prefix('>') {
            if let Open::Quote(known) = &mut open {
                known.extend([" ", text.trim()]);
            } else {
                open.end(blocks);
                open = Open::Quote(text.trim().to_owned());
            }
        } else if bare.starts_with('|') && bare.len() > 1 {
            let is_line = bare.chars().all(|one| matches!(one, '|' | '-' | ':' | ' '));
            match &mut open {
                Open::Table(_) if is_line => {}
                Open::Table(rows) => rows.push(cells(bare)),
                _ => {
                    open.end(blocks);
                    open = Open::Table(vec![cells(bare)]);
                }
            }
        } else if let Open::Text(known) | Open::Item(_, _, known) | Open::Quote(known) = &mut open {
            // Two spaces at the end of a line keep it a line.
            known.push(if known.ends_with("  ") { '\n' } else { ' ' });
            known.push_str(line.trim_start());
        } else {
            open.end(blocks);
            open = Open::Text(line.trim_start().to_owned());
        }
    }
    open.end(blocks);
}

// Running text

fn push(spans: &mut Vec<Span>, text: &str, look: Look, level: Level) {
    match spans.last_mut() {
        _ if text.is_empty() => {}
        Some(last) if last.look == look && last.level == level => last.text.push_str(text),
        _ => spans.push(Span { text: text.into(), look, level, to: None }),
    }
}

/// The end of a formula that begins with a dollar sign, if this is one and no price.
fn dollars(rest: &str) -> Option<usize> {
    let first = rest.chars().next()?;
    if first.is_whitespace() || first == '$' {
        return None;
    }
    let mut from = 0;
    while let Some(at) = rest[from..].find('$').map(|at| from + at) {
        let before = rest[..at].chars().next_back()?;
        let after = rest[at + 1..].chars().next();
        if before != '\\' && !before.is_whitespace() && !after.is_some_and(|one| one.is_ascii_digit()) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

/// Read running text with its marks. A mark without its other half is shown as it is.
pub fn inline(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let (mut is_strong, mut is_slanted) = (false, false);
    let mut at = 0;
    let mut before = ' ';
    while let Some(now) = text[at..].chars().next() {
        let rest = &text[at..];
        let after = rest.chars().nth(1).unwrap_or(' ');
        let look = match (is_strong, is_slanted) {
            (true, _) => Look::Strong,
            (_, true) => Look::Slanted,
            _ => Look::Plain,
        };
        let mut taken = now.len_utf8();
        let is_word = |one: char| one.is_alphanumeric();
        match now {
            '\\' if after == '(' => {
                let inside = &rest[2..];
                let end = inside.find("\\)");
                flat(&formula(&inside[..end.unwrap_or(inside.len())], false), &mut spans);
                taken = end.map_or(rest.len(), |end| end + 4);
            }
            '\\' if after.is_ascii_punctuation() => {
                push(&mut spans, &rest[1..2], look, Level::Line);
                taken = 2;
            }
            '$' => match dollars(&rest[1..]) {
                Some(end) => {
                    flat(&formula(&rest[1..=end], false), &mut spans);
                    taken = end + 2;
                }
                None => push(&mut spans, "$", look, Level::Line),
            },
            '`' => {
                let ticks = rest.bytes().take_while(|one| *one == b'`').count();
                let mark = &rest[..ticks];
                match rest[ticks..].find(mark) {
                    Some(end) => {
                        push(&mut spans, rest[ticks..ticks + end].trim(), Look::Code(Ink::Text), Level::Line);
                        taken = end + 2 * ticks;
                    }
                    None => push(&mut spans, mark, look, Level::Line),
                }
                taken = taken.max(ticks);
            }
            '*' if after == '*' && (is_strong || rest[2..].contains("**")) => {
                is_strong = !is_strong;
                taken = 2;
            }
            '*' if is_slanted && !before.is_whitespace() => is_slanted = false,
            '*' if !is_slanted && !after.is_whitespace() && after != '*' && ends_later(&rest[1..], '*') => {
                is_slanted = true;
            }
            '_' if is_slanted && !is_word(after) && !before.is_whitespace() => is_slanted = false,
            '_' if !is_slanted && !is_word(before) && is_word(after) && ends_later(&rest[1..], '_') => {
                is_slanted = true;
            }
            '[' if let Some((name, to, length)) = page_link(rest) => {
                let name = plain(name);
                spans.push(Span { text: name, look: Look::Link, level: Level::Line, to: to.map(Rc::new) });
                taken = length;
            }
            '[' => match link(rest) {
                Some((name, address, length)) => {
                    let inner = inline(name);
                    let says_it = name == address;
                    spans.extend(inner);
                    if !says_it {
                        push(&mut spans, &format!(" ({address})"), Look::Plain, Level::Line);
                    }
                    taken = length;
                }
                None => push(&mut spans, "[", look, Level::Line),
            },
            _ => push(&mut spans, &rest[..taken], look, Level::Line),
        }
        before = text[at..at + taken].chars().next_back().unwrap_or(' ');
        at += taken;
    }
    spans
}

/// Whether a mark is closed later: right behind a word.
fn ends_later(rest: &str, mark: char) -> bool {
    let mut before = ' ';
    for one in rest.chars() {
        if one == mark && !before.is_whitespace() {
            return true;
        }
        before = one;
    }
    false
}

/// A link with its name, its address and its length.
fn link(text: &str) -> Option<(&str, &str, usize)> {
    let name = text[1..].find(']')? + 1;
    let rest = text[name + 1..].strip_prefix('(')?;
    let end = rest.find(')')?;
    let address = &rest[..end];
    let is_one = !address.is_empty() && !address.contains(char::is_whitespace);
    is_one.then_some((&text[1..name], address, name + 2 + end + 1))
}

/// A link to a page with its name, where it leads and its length, as in
/// `[paper.pdf · p. 3](page:d-1/3 "words on that page")`. One that is still being written
/// has its name and leads nowhere so far.
fn page_link(text: &str) -> Option<(&str, Option<PageLink>, usize)> {
    const BEGINS: &str = "](page:";
    const LONGEST: usize = 400;
    let end = text.find(BEGINS).filter(|end| *end <= LONGEST && !text[..*end].contains('\n'))?;
    let (name, from) = (&text[1..end], end + BEGINS.len());
    // The name of another link may be before it.
    if name.contains("](") {
        return None;
    }
    let rest = &text[from..];
    let address = &rest[..rest.find([' ', ')', '\n']).unwrap_or(rest.len())];
    let behind = &rest[address.len()..];
    let (words, length) = match behind.strip_prefix(" \"") {
        Some(quoted) => match quoted.find("\")") {
            Some(end) => (Some(quoted[..end].to_owned()), address.len() + 2 + end + 2),
            None => return Some((name, None, text.len())),
        },
        None if behind.starts_with(')') => (None, address.len() + 1),
        None if behind.trim().is_empty() => return Some((name, None, text.len())),
        None => return None,
    };
    let (document, page) = address.rsplit_once('/')?;
    let page = page.parse().ok().filter(|page| *page > 0)?;
    let words = words.filter(|words| !words.trim().is_empty());
    Some((name, Some(PageLink { document: document.to_owned(), page, words }), from + length))
}

fn plain(name: &str) -> String {
    name.replace("\\", "").replace(['*', '`'], "")
}

/// Every page that an answer names, each once.
pub fn pages(text: &str) -> Vec<(String, PageLink)> {
    let mut found: Vec<(String, PageLink)> = Vec::new();
    for (at, _) in text.match_indices('[') {
        if let Some((name, Some(to), _)) = page_link(&text[at..])
            && !found.iter().any(|(_, known)| (&known.document, known.page) == (&to.document, to.page))
        {
            found.push((plain(name), to));
        }
    }
    found
}

/// An answer as it is copied: the pages have their names, and nothing that only this
/// application knows.
pub fn without_addresses(text: &str) -> String {
    let (mut all, mut at) = (String::new(), 0);
    while let Some(next) = text[at..].find('[').map(|next| at + next) {
        all.push_str(&text[at..next]);
        match page_link(&text[next..]) {
            Some((name, _, length)) => {
                all.push_str(name);
                at = next + length;
            }
            None => {
                all.push('[');
                at = next + 1;
            }
        }
    }
    all.push_str(&text[at..]);
    all
}

// Mathematics

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Command(String),
    One(char),
    Open,
    Close,
    Raise,
    Lower,
    Cell,
    Row,
    Space,
}

fn tokens(source: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut rest = source;
    while let Some(now) = rest.chars().next() {
        let mut taken = now.len_utf8();
        match now {
            '\\' => {
                let name: String = rest[1..].chars().take_while(char::is_ascii_alphabetic).collect();
                let next = rest[1..].chars().next();
                taken = 1 + if name.is_empty() { next.map_or(0, char::len_utf8) } else { name.len() };
                tokens.push(match next {
                    _ if !name.is_empty() => Token::Command(name),
                    Some('\\') => Token::Row,
                    Some(one) => Token::Command(one.to_string()),
                    None => Token::One('\\'),
                });
            }
            '{' => tokens.push(Token::Open),
            '}' => tokens.push(Token::Close),
            '^' => tokens.push(Token::Raise),
            '_' => tokens.push(Token::Lower),
            '&' => tokens.push(Token::Cell),
            '%' => taken = rest.find('\n').map_or(rest.len(), |end| end + 1),
            _ if now.is_whitespace() || now == '~' => {
                if tokens.last() != Some(&Token::Space) {
                    tokens.push(Token::Space);
                }
            }
            _ => tokens.push(Token::One(now)),
        }
        rest = &rest[taken..];
    }
    tokens
}

/// Signs that stand between two things, with their room.
const BETWEEN: &str = "=<>≤≥≠≈≃≅≡≢∼≁∝∈∉∋∌⊂⊄⊆⊈⊊⊃⊇→←↔⇒⇐⇔↦↪↠↾⊢⊨∣∤∥⟂≪≫≺≻⟶⟹⟺≔";
const OPERATORS: &str = "+−±∓×÷·∗∘⊕⊗⊖∪∩∧∨∖⋆";

fn sign_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" | "varrho" => "ρ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "le" | "leq" | "leqslant" => "≤",
        "ge" | "geq" | "geqslant" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "simeq" => "≃",
        "cong" => "≅",
        "equiv" => "≡",
        "sim" => "∼",
        "propto" => "∝",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "subsetneq" => "⊊",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "to" | "rightarrow" => "→",
        "gets" | "leftarrow" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" => "⇔",
        "implies" | "Longrightarrow" => "⟹",
        "iff" | "Longleftrightarrow" => "⟺",
        "longrightarrow" => "⟶",
        "mapsto" | "longmapsto" => "↦",
        "hookrightarrow" => "↪",
        "twoheadrightarrow" => "↠",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "restriction" | "upharpoonright" => "↾",
        "vdash" => "⊢",
        "models" | "vDash" => "⊨",
        "mid" => "∣",
        "parallel" => "∥",
        "perp" => "⟂",
        "ll" => "≪",
        "gg" => "≫",
        "prec" => "≺",
        "succ" => "≻",
        "coloneqq" | "coloneq" => "≔",
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "div" => "÷",
        "cdot" => "·",
        "ast" => "∗",
        "star" => "⋆",
        "circ" => "∘",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "ominus" => "⊖",
        "cup" => "∪",
        "cap" => "∩",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "setminus" | "smallsetminus" => "∖",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "neg" | "lnot" => "¬",
        "top" => "⊤",
        "bot" => "⊥",
        "emptyset" | "varnothing" => "∅",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "aleph" => "ℵ",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "wp" => "℘",
        "angle" => "∠",
        "triangle" => "△",
        "square" | "Box" | "qed" | "qedsymbol" => "□",
        "blacksquare" => "■",
        "dagger" => "†",
        "prime" => "′",
        "ldots" | "dots" | "dotsc" | "dotso" => "…",
        "cdots" | "dotsb" | "dotsm" | "dotsi" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lvert" | "rvert" | "vert" => "|",
        "lVert" | "rVert" | "Vert" | "|" => "‖",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "lbrace" | "{" => "{",
        "rbrace" | "}" => "}",
        "lbrack" => "[",
        "rbrack" => "]",
        "colon" => ": ",
        "backslash" => "\\",
        "%" => "%",
        "$" => "$",
        "#" => "#",
        "&" => "&",
        "_" => "_",
        _ => return None,
    })
}

/// Signs that have their limits below and above them where there is room.
fn big(name: &str) -> Option<&'static str> {
    Some(match name {
        "sum" => "∑",
        "prod" => "∏",
        "coprod" => "∐",
        "bigcup" => "⋃",
        "bigcap" => "⋂",
        "bigoplus" => "⨁",
        "bigotimes" => "⨂",
        "bigvee" => "⋁",
        "bigwedge" => "⋀",
        "lim" => "lim",
        "limsup" => "lim sup",
        "liminf" => "lim inf",
        "sup" => "sup",
        "inf" => "inf",
        "max" => "max",
        "min" => "min",
        "argmax" => "arg max",
        "argmin" => "arg min",
        _ => return None,
    })
}

const NAMES: [&str; 26] = [
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "log", "ln", "lg",
    "exp", "det", "dim", "ker", "deg", "gcd", "hom", "arg", "Pr", "mod", "bmod",
];

/// Commands that say only how something is set.
const SILENT: [&str; 26] = [
    "left",
    "right",
    "big",
    "Big",
    "bigg",
    "Bigg",
    "bigl",
    "bigr",
    "Bigl",
    "Bigr",
    "biggl",
    "biggr",
    "Biggl",
    "Biggr",
    "middle",
    "displaystyle",
    "textstyle",
    "scriptstyle",
    "limits",
    "nolimits",
    "nonumber",
    "notag",
    "mathstrut",
    "strut",
    "hfill",
    "!",
];

/// A letter in one of the other alphabets, if that has it.
fn letter_in(alphabet: &str, letter: char) -> Option<char> {
    let special = |known: &[(char, char)]| known.iter().find(|(from, _)| *from == letter).map(|(_, to)| *to);
    let from = |upper: u32, lower: Option<u32>| match letter {
        'A'..='Z' => char::from_u32(upper + letter as u32 - 'A' as u32),
        'a'..='z' => char::from_u32(lower? + letter as u32 - 'a' as u32),
        _ => None,
    };
    match alphabet {
        "mathbb" | "mathbbm" | "mathds" => {
            let known =
                [('C', 'ℂ'), ('H', 'ℍ'), ('N', 'ℕ'), ('P', 'ℙ'), ('Q', 'ℚ'), ('R', 'ℝ'), ('Z', 'ℤ'), ('1', '𝟙')];
            special(&known).or_else(|| from(0x1D538, Some(0x1D552)))
        }
        "mathcal" | "mathscr" => {
            let known = [
                ('B', 'ℬ'),
                ('E', 'ℰ'),
                ('F', 'ℱ'),
                ('H', 'ℋ'),
                ('I', 'ℐ'),
                ('L', 'ℒ'),
                ('M', 'ℳ'),
                ('R', 'ℛ'),
                ('e', 'ℯ'),
                ('g', 'ℊ'),
                ('o', 'ℴ'),
            ];
            special(&known).or_else(|| from(0x1D49C, Some(0x1D4B6)))
        }
        "mathfrak" => {
            let known = [('C', 'ℭ'), ('H', 'ℌ'), ('I', 'ℑ'), ('R', 'ℜ'), ('Z', 'ℨ')];
            special(&known).or_else(|| from(0x1D504, Some(0x1D51E)))
        }
        _ => None,
    }
}

/// What goes over a letter.
fn accent(name: &str) -> Option<char> {
    Some(match name {
        "hat" | "widehat" => '\u{302}',
        "tilde" | "widetilde" => '\u{303}',
        "bar" | "overline" => '\u{305}',
        "vec" => '\u{20d7}',
        "dot" => '\u{307}',
        "ddot" => '\u{308}',
        "check" => '\u{30c}',
        "breve" => '\u{306}',
        "underline" => '\u{332}',
        _ => return None,
    })
}

fn is_letter(one: char) -> bool {
    one.is_ascii_alphabetic() || ('α'..='ω').contains(&one) || matches!(one, 'ϑ' | 'ϖ' | 'ℓ')
}

/// Reads tokens from left to right.
struct Reader {
    tokens: Vec<Token>,
    at: usize,
    /// Whether there is room for more than a line.
    is_display: bool,
    /// How many things the next one stands in.
    depth: usize,
    is_too_deep: bool,
}

/// What stands in more things than this is shown as it was written. Nobody writes that, and
/// reading it takes a little of the stack for each of them.
const DEEPEST: usize = 48;

/// Where a run of pieces ends.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    End,
    Brace,
    /// A cell of an environment, and everything else that ends one.
    Cell,
}

impl Reader {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn skip_space(&mut self) {
        while self.peek() == Some(&Token::Space) {
            self.at += 1;
        }
    }

    fn is_end(&self, until: Until) -> bool {
        match self.peek() {
            None => true,
            Some(Token::Close) => until == Until::Brace,
            Some(Token::Cell | Token::Row) => until == Until::Cell,
            Some(Token::Command(name)) => until == Until::Cell && name == "end",
            _ => false,
        }
    }

    /// The words in the next braces, as they are.
    fn words(&mut self) -> String {
        self.skip_space();
        if self.peek() != Some(&Token::Open) {
            return match self.next() {
                Some(Token::One(one)) => one.to_string(),
                _ => String::new(),
            };
        }
        self.at += 1;
        let (mut text, mut depth) = (String::new(), 0);
        while let Some(token) = self.next() {
            match token {
                Token::Close if depth == 0 => break,
                Token::Close => depth -= 1,
                Token::Open => depth += 1,
                Token::Space => text.push(' '),
                Token::One(one) => text.push(one),
                Token::Command(name) => text.push_str(sign_of(&name).unwrap_or_default()),
                Token::Raise => text.push('^'),
                Token::Lower => text.push('_'),
                Token::Cell => text.push('&'),
                Token::Row => text.push(' '),
            }
        }
        text
    }

    /// What a command or a script goes with: the next braces, or the next thing.
    fn argument(&mut self) -> Vec<Piece> {
        self.skip_space();
        if self.peek() == Some(&Token::Open) {
            self.at += 1;
            let pieces = self.pieces(Until::Brace);
            self.at += 1;
            return pieces;
        }
        let mut pieces = Vec::new();
        self.piece(&mut pieces);
        pieces
    }

    fn pieces(&mut self, until: Until) -> Vec<Piece> {
        let mut pieces = Vec::new();
        while !self.is_end(until) {
            self.piece(&mut pieces);
        }
        pieces
    }

    fn piece(&mut self, pieces: &mut Vec<Piece>) {
        if self.depth == DEEPEST {
            self.is_too_deep = true;
            self.at = self.tokens.len();
        }
        self.depth += 1;
        self.one_piece(pieces);
        self.depth -= 1;
    }

    fn one_piece(&mut self, pieces: &mut Vec<Piece>) {
        let Some(token) = self.next() else { return };
        match token {
            Token::Space => {}
            Token::Open => {
                let inner = self.pieces(Until::Brace);
                self.at += 1;
                join(pieces, inner);
            }
            // None of these belongs here. They are not worth a word.
            Token::Close | Token::Cell | Token::Row => {}
            Token::Raise | Token::Lower => {
                let level = if token == Token::Raise { Level::Raised } else { Level::Lowered };
                let argument = self.argument();
                run(pieces).extend(script(&argument, level));
            }
            Token::One(one) => self.one(one, pieces),
            Token::Command(name) => self.command(&name, pieces),
        }
    }

    fn one(&mut self, one: char, pieces: &mut Vec<Piece>) {
        let one = match one {
            '-' => '−',
            '*' => '∗',
            '\'' => '′',
            one => one,
        };
        if one == '′' {
            return push(run(pieces), "′", Look::Sign, Level::Raised);
        }
        set(pieces, one);
    }

    fn command(&mut self, name: &str, pieces: &mut Vec<Piece>) {
        let plain = |pieces: &mut Vec<Piece>, text: &str, look: Look| push(run(pieces), text, look, Level::Line);
        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let (above, below) = (self.argument(), self.argument());
                if self.is_display && name != "tfrac" {
                    pieces.push(Piece::Fraction(above, below));
                } else {
                    let spans = run(pieces);
                    closed(&above, spans);
                    push(spans, "/", Look::Sign, Level::Line);
                    closed(&below, spans);
                }
            }
            "binom" => {
                let (above, below) = (self.argument(), self.argument());
                let spans = run(pieces);
                push(spans, "C(", Look::Sign, Level::Line);
                flat(&above, spans);
                push(spans, ",\u{a0}", Look::Sign, Level::Line);
                flat(&below, spans);
                push(spans, ")", Look::Sign, Level::Line);
            }
            "sqrt" => {
                self.skip_space();
                let mut sign = "√";
                if self.peek() == Some(&Token::One('[')) {
                    self.at += 1;
                    let mut degree = String::new();
                    while let Some(token) = self.next().filter(|token| *token != Token::One(']')) {
                        if let Token::One(one) = token {
                            degree.push(one);
                        }
                    }
                    match degree.as_str() {
                        "3" => sign = "∛",
                        "4" => sign = "∜",
                        _ => push(run(pieces), &degree, Look::Letter, Level::Raised),
                    }
                }
                let inner = self.argument();
                plain(pieces, sign, Look::Sign);
                closed(&inner, run(pieces));
            }
            "text" | "textrm" | "mbox" | "textnormal" | "intertext" => {
                let words = self.words();
                plain(pieces, &words, Look::Plain);
            }
            "textbf" => {
                let words = self.words();
                plain(pieces, &words, Look::Strong);
            }
            "textit" | "emph" => {
                let words = self.words();
                plain(pieces, &words, Look::Slanted);
            }
            "mathrm" | "operatorname" | "mathsf" | "mathtt" | "mathop" | "rm" => {
                if self.peek() == Some(&Token::One('*')) {
                    self.at += 1;
                }
                let words = self.words();
                self.name(&words, pieces);
            }
            "mathbf" | "boldsymbol" | "bm" | "mathit" => {
                let inner = self.argument();
                let mut spans = Vec::new();
                flat(&inner, &mut spans);
                let look = |known| if name == "mathit" { known } else { Look::Heavy };
                run(pieces).extend(spans.into_iter().map(|span| Span { look: look(span.look), ..span }));
            }
            "mathbb" | "mathbbm" | "mathds" | "mathcal" | "mathscr" | "mathfrak" => {
                let words: String = self.words().chars().map(|one| letter_in(name, one).unwrap_or(one)).collect();
                plain(pieces, &words, Look::Sign);
            }
            "begin" => self.environment(pieces),
            "end" => _ = self.words(),
            "label" => _ = self.words(),
            "tag" => {
                let words = self.words();
                plain(pieces, &format!("\u{a0}\u{a0}\u{a0}({words})"), Look::Plain);
            }
            "pmod" => {
                let inner = self.argument();
                plain(pieces, "\u{a0}(mod\u{a0}", Look::Sign);
                flat(&inner, run(pieces));
                plain(pieces, ")", Look::Sign);
            }
            "stackrel" | "overset" | "underset" => {
                let (first, second) = (self.argument(), self.argument());
                let mut sign = Vec::new();
                flat(&second, &mut sign);
                let sign: String = sign.into_iter().map(|span| span.text).collect();
                let (below, above) = if name == "underset" { (first, Vec::new()) } else { (Vec::new(), first) };
                pieces.push(Piece::Big { sign: sign.replace('\u{a0}', "").trim().to_owned(), below, above });
            }
            "overbrace" | "underbrace" => {
                let inner = self.argument();
                join(pieces, inner);
            }
            "phantom" | "hphantom" | "vphantom" | "color" | "hspace" | "vspace" => _ = self.words(),
            "quad" => plain(pieces, "\u{2003}", Look::Sign),
            "qquad" => plain(pieces, "\u{2003}\u{2003}", Look::Sign),
            "," | ":" | ";" | ">" | " " | "thinspace" => plain(pieces, "\u{2009}", Look::Sign),
            "not" => {
                let mut inner = Vec::new();
                flat(&self.argument(), &mut inner);
                let sign = crate::prose::copied_spans(&inner);
                // With a stroke through it that came over it, a sign looks worse than the one that has its own.
                let crossed = [
                    ('∈', '∉'),
                    ('=', '≠'),
                    ('⊂', '⊄'),
                    ('⊆', '⊈'),
                    ('∋', '∌'),
                    ('∃', '∄'),
                    ('≡', '≢'),
                    ('∼', '≁'),
                    ('∣', '∤'),
                ];
                match crossed.iter().find(|(one, _)| sign.trim() == one.to_string()) {
                    Some((_, crossed)) => set(pieces, *crossed),
                    None => plain(pieces, &format!("\u{a0}{}\u{338}\u{a0}", sign.trim()), Look::Sign),
                }
            }
            _ if SILENT.contains(&name) => {
                // A dot stands for a bracket that is not there.
                if matches!(name, "left" | "right" | "middle") && self.peek() == Some(&Token::One('.')) {
                    self.at += 1;
                }
            }
            _ if name.starts_with("int") || matches!(name, "iint" | "iiint" | "oint") => {
                let sign = match name {
                    "iint" => "∬",
                    "iiint" => "∭",
                    "oint" => "∮",
                    _ => "∫",
                };
                plain(pieces, sign, Look::Sign);
            }
            _ => {
                if let Some(sign) = big(name) {
                    self.big(sign, pieces);
                } else if let Some(mark) = accent(name) {
                    let inner = self.argument();
                    let mut spans = Vec::new();
                    flat(&inner, &mut spans);
                    for span in &mut spans {
                        let is_line = matches!(mark, '\u{305}' | '\u{332}');
                        // A line goes over all of it. Anything else has its place over the first letter.
                        let count = if is_line { usize::MAX } else { 1 };
                        span.text = span
                            .text
                            .chars()
                            .enumerate()
                            .flat_map(|(at, one)| [Some(one), (at < count).then_some(mark)])
                            .flatten()
                            .collect();
                    }
                    run(pieces).extend(spans);
                } else if NAMES.contains(&name) {
                    self.name(if name == "bmod" { "mod" } else { name }, pieces);
                } else if let Some(sign) = sign_of(name) {
                    match sign.chars().next().filter(|_| sign.chars().count() == 1) {
                        Some(one) => set(pieces, one),
                        None => plain(pieces, sign, Look::Sign),
                    }
                } else {
                    // Somebody's own macro. Nobody here knows what it stands for.
                    plain(pieces, &format!("\\{name}"), Look::Code(Ink::Text));
                }
            }
        }
    }

    /// The name of a function, which stands apart from what comes before and after it.
    fn name(&mut self, name: &str, pieces: &mut Vec<Piece>) {
        let spans = run(pieces);
        let is_after_letter = spans.last().is_some_and(|last| {
            last.level == Level::Line && last.text.chars().next_back().is_some_and(char::is_alphanumeric)
        });
        if is_after_letter {
            push(spans, "\u{2009}", Look::Sign, Level::Line);
        }
        push(spans, name, Look::Sign, Level::Line);
        self.skip_space();
        if matches!(self.peek(), Some(Token::One(one)) if one.is_alphanumeric())
            || matches!(self.peek(), Some(Token::Command(_)))
        {
            push(run(pieces), "\u{2009}", Look::Sign, Level::Line);
        }
    }

    /// A sign with its limits, below and above it where there is room for that.
    fn big(&mut self, sign: &str, pieces: &mut Vec<Piece>) {
        let (mut below, mut above) = (Vec::new(), Vec::new());
        loop {
            self.skip_space();
            match self.peek() {
                Some(Token::Command(name)) if matches!(name.as_str(), "limits" | "nolimits") => self.at += 1,
                Some(Token::Lower) => {
                    self.at += 1;
                    below = self.argument();
                }
                Some(Token::Raise) => {
                    self.at += 1;
                    above = self.argument();
                }
                _ => break,
            }
        }
        if self.is_display && !(below.is_empty() && above.is_empty()) {
            pieces.push(Piece::Big { sign: sign.into(), below, above });
            return;
        }
        let is_word = sign.chars().all(|one| one.is_ascii_alphabetic() || one == ' ');
        if is_word {
            self.name(sign, pieces);
            let spans = run(pieces);
            if let Some(last) = spans.last_mut().filter(|last| last.text.ends_with('\u{2009}')) {
                last.text.pop();
            }
        } else {
            push(run(pieces), sign, Look::Sign, Level::Line);
        }
        for (limit, level) in [(below, Level::Lowered), (above, Level::Raised)] {
            run(pieces).extend(script(&limit, level));
        }
        push(run(pieces), "\u{2009}", Look::Sign, Level::Line);
    }

    fn environment(&mut self, pieces: &mut Vec<Piece>) {
        let name = self.words();
        let (open, close) = match name.trim_end_matches('*') {
            "cases" => ("{", ""),
            "pmatrix" | "smallmatrix" => ("(", ")"),
            "bmatrix" => ("[", "]"),
            "vmatrix" => ("|", "|"),
            "Vmatrix" => ("‖", "‖"),
            "Bmatrix" => ("{", "}"),
            _ => ("", ""),
        };
        if matches!(name.as_str(), "array" | "alignedat" | "alignat" | "alignat*") {
            _ = self.words();
        }
        let rows = self.rows();
        // Its own end.
        if matches!(self.peek(), Some(Token::Command(name)) if name == "end") {
            self.at += 1;
            _ = self.words();
        }
        pieces.push(Piece::Rows { open, close, rows });
    }

    fn rows(&mut self) -> Vec<Vec<Vec<Piece>>> {
        let mut rows = vec![Vec::new()];
        loop {
            let cell = self.pieces(Until::Cell);
            rows.last_mut().expect("there is one").push(cell);
            match self.peek() {
                Some(Token::Cell) => self.at += 1,
                Some(Token::Row) => {
                    self.at += 1;
                    rows.push(Vec::new());
                }
                _ => break,
            }
        }
        rows.retain(|row| row.iter().any(|cell| !cell.is_empty()));
        rows
    }
}

/// The run of spans at the end of these pieces.
fn run(pieces: &mut Vec<Piece>) -> &mut Vec<Span> {
    if !matches!(pieces.last(), Some(Piece::Run(_))) {
        pieces.push(Piece::Run(Vec::new()));
    }
    let Some(Piece::Run(spans)) = pieces.last_mut() else { unreachable!("it was just put there") };
    spans
}

fn join(pieces: &mut Vec<Piece>, more: Vec<Piece>) {
    for piece in more {
        match piece {
            Piece::Run(spans) => {
                spans.into_iter().for_each(|span| push(run(pieces), &span.text, span.look, span.level))
            }
            other => pieces.push(other),
        }
    }
}

/// Put a sign at the end, with the room that it has around it.
fn set(pieces: &mut Vec<Piece>, one: char) {
    let is_first = pieces.is_empty();
    let spans = run(pieces);
    let before = spans
        .iter()
        .rev()
        .find(|span| span.level == Level::Line)
        .and_then(|span| span.text.chars().rev().find(|one| !matches!(one, '\u{a0}' | '\u{2009}' | ' ')));
    let is_operand = |one: char| !BETWEEN.contains(one) && !OPERATORS.contains(one) && !"([{⟨,;:∀∃¬|".contains(one);
    let mut buffer = [0; 4];
    let text = one.encode_utf8(&mut buffer);
    if BETWEEN.contains(one) {
        // A long formula can go on in the next line behind such a sign.
        let text = format!("\u{a0}{text} ");
        return push(spans, if is_first { text.trim_start_matches('\u{a0}') } else { &text }, Look::Sign, Level::Line);
    }
    if OPERATORS.contains(one) && (before.is_some_and(is_operand) || before.is_none() && !is_first) {
        return push(spans, &format!("\u{a0}{text}\u{a0}"), Look::Sign, Level::Line);
    }
    if matches!(one, ',' | ';') {
        return push(spans, &format!("{text}\u{a0}"), Look::Sign, Level::Line);
    }
    push(spans, text, if is_letter(one) { Look::Letter } else { Look::Sign }, Level::Line);
}

/// What stands raised or lowered. There is only one size for that, so an index of an
/// index has to say itself that it is one.
fn script(pieces: &[Piece], level: Level) -> Vec<Span> {
    let mut spans = Vec::new();
    flat(pieces, &mut spans);
    let inner = spans.into_iter().map(|span| {
        let text = span.text.replace(['\u{a0}', ' '], "");
        let text = if span.level == Level::Line { text } else { crate::prose::small(&text, span.level) };
        Span { text, look: span.look, level, to: None }
    });
    inner.filter(|span| !span.text.is_empty()).collect()
}

/// Everything in one line.
fn flat(pieces: &[Piece], spans: &mut Vec<Span>) {
    for piece in pieces {
        match piece {
            Piece::Run(known) => known.iter().for_each(|span| push(spans, &span.text, span.look, span.level)),
            Piece::Fraction(above, below) => {
                closed(above, spans);
                push(spans, "/", Look::Sign, Level::Line);
                closed(below, spans);
            }
            Piece::Big { sign, below, above } => {
                push(spans, sign, Look::Sign, Level::Line);
                for (limit, level) in [(below, Level::Lowered), (above, Level::Raised)] {
                    script(limit, level).iter().for_each(|span| push(spans, &span.text, span.look, span.level));
                }
            }
            Piece::Rows { open, close, rows } => {
                push(spans, open, Look::Sign, Level::Line);
                for (at, row) in rows.iter().enumerate() {
                    push(spans, if at > 0 { ";\u{a0}" } else { "" }, Look::Sign, Level::Line);
                    for (at, cell) in row.iter().enumerate() {
                        push(spans, if at > 0 { "\u{a0}" } else { "" }, Look::Sign, Level::Line);
                        flat(cell, spans);
                    }
                }
                push(spans, close, Look::Sign, Level::Line);
            }
        }
    }
}

/// The same between brackets, if it is more than one thing.
fn closed(pieces: &[Piece], spans: &mut Vec<Span>) {
    let mut own = Vec::new();
    flat(pieces, &mut own);
    let line: String = own.iter().filter(|span| span.level == Level::Line).map(|span| span.text.as_str()).collect();
    let is_number = line.chars().all(|one| one.is_ascii_digit() || one == '.');
    let is_one = is_number || line.chars().count() <= 1 || line.starts_with('(') && line.ends_with(')');
    if !is_one {
        push(spans, "(", Look::Sign, Level::Line);
    }
    own.iter().for_each(|span| push(spans, &span.text, span.look, span.level));
    if !is_one {
        push(spans, ")", Look::Sign, Level::Line);
    }
}

fn formula(source: &str, is_display: bool) -> Vec<Piece> {
    let mut reader = reader(source, is_display);
    let pieces = reader.pieces(Until::End);
    if reader.is_too_deep { as_written(source) } else { pieces }
}

fn reader(source: &str, is_display: bool) -> Reader {
    Reader { tokens: tokens(source), at: 0, is_display, depth: 0, is_too_deep: false }
}

fn as_written(source: &str) -> Vec<Piece> {
    vec![Piece::Run(vec![Span { text: source.trim().to_owned(), look: Look::Plain, level: Level::Line, to: None }])]
}

/// Read a displayed formula, which can have more than one line.
fn display(source: &str) -> Vec<Piece> {
    let mut reader = reader(source, true);
    let mut rows = reader.rows();
    while reader.at < reader.tokens.len() {
        // An end without its beginning is let go.
        reader.at += 1;
        rows.extend(reader.rows());
    }
    if reader.is_too_deep {
        return as_written(source);
    }
    match rows.len() {
        0 => Vec::new(),
        1 if rows[0].len() == 1 => rows.remove(0).remove(0),
        _ => vec![Piece::Rows { open: "", close: "", rows }],
    }
}

/// What somebody hears who cannot see it.
pub fn spoken(pieces: &[Piece]) -> String {
    let mut spans = Vec::new();
    flat(pieces, &mut spans);
    crate::prose::copied_spans(&spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> String {
        crate::prose::copied_spans(&inline(text))
    }

    #[test]
    fn mathematics_is_read_as_a_person_writes_it() {
        for (source, shown) in [
            ("Let $f\\colon X\\to\\mathbb{R}$ be continuous.", "Let f: X → ℝ be continuous."),
            ("$x_{n_k}^2 \\le \\frac{1}{n}$", "x_{n_k}^2 ≤ 1/n"),
            ("$e^{-x^2/2} + a_{i_{pq}}$", "e^{−x^2/2} + a_{i_(pq)}"),
            ("$\\frac{a+b}{2}$", "(a + b)/2"),
            ("$-1 < x-1$", "−1 < x − 1"),
            ("$\\sup_{x\\in X} f(x) < \\infty$", "sup_{x∈X} f(x) < ∞"),
            ("$f'(x)$ and $\\sqrt{2}$ and $\\sqrt{x+1}$", "f^′(x) and √2 and √(x + 1)"),
            ("\\(\\varepsilon > 0\\)", "ε > 0"),
            ("$x \\not\\in A$", "x ∉ A"),
            ("$a \\not\\sim b$", "a ≁ b"),
            ("$a \\not\\le b$", "a ≤\u{338} b"),
            ("$\\myown{x}$", "\\myownx"),
        ] {
            assert_eq!(line(source).replace('\u{2009}', " "), shown, "{source}");
        }
    }

    #[test]
    fn what_nobody_would_nest_so_deep_is_shown_as_it_was_written() {
        for (open, close) in
            [("{", "}"), ("\\sqrt{", "}"), ("\\frac", ""), ("^", ""), ("\\begin{pmatrix}", "\\end{pmatrix}")]
        {
            let deep = format!("{}x{}", open.repeat(200_000), close.repeat(200_000));
            for is_display in [false, true] {
                let pieces = if is_display { display(&deep) } else { formula(&deep, false) };
                assert!(matches!(&pieces[..], [Piece::Run(spans)] if spans[0].text == deep), "{open}");
            }
        }
        let some = format!("{}x{}", "\\sqrt{".repeat(8), "}".repeat(8));
        assert!(!spoken(&display(&some)).contains("sqrt"));
    }

    #[test]
    fn a_price_is_no_formula_and_a_lone_mark_stays() {
        for text in ["It costs $5 or $6.", "2 * 3 * 4", "snake_case_name", "a ** b", "one ` tick", "$ 5 and 6 $"] {
            assert_eq!(line(text), text);
        }
        assert_eq!(line("**Yes**, *no* and `x_1`"), "Yes, no and x_1");
        assert_eq!(line("See [the paper](https://example.org/a)."), "See the paper (https://example.org/a).");
    }

    #[test]
    fn an_answer_is_split_into_what_stands_by_itself() {
        let text = "# The claim\n\nIt is *false*.\n\n$$\n\\sum_{k=0}^{n} x^k = \\frac{1-x^{n+1}}{1-x}\n$$\n\n1. First\n   more\n- Second\n\n```lean\ntheorem x : 1 = 1 := rfl\n```\nDone.";
        let blocks = read(text);
        assert!(matches!(&blocks[0], Block::Heading(spans) if spans[0].text == "The claim"));
        assert!(matches!(&blocks[1], Block::Text(spans) if spans.len() == 3 && spans[1].look == Look::Slanted));
        let Block::Math { source, pieces } = &blocks[2] else { panic!("{:?}", blocks[2]) };
        assert!(source.starts_with("\\sum") && source.ends_with("{1-x}"));
        assert!(matches!(&pieces[0], Piece::Big { sign, .. } if sign == "∑"), "{pieces:?}");
        assert!(matches!(pieces.last(), Some(Piece::Fraction(..))), "{pieces:?}");
        assert!(matches!(&blocks[3], Block::Item { mark, text, .. } if mark == "1." && text[0].text == "First more"));
        assert!(matches!(&blocks[4], Block::Item { mark, .. } if mark == "•"));
        assert!(
            matches!(&blocks[5], Block::Code { language, text } if language == "lean" && text.starts_with("theorem"))
        );
        assert!(matches!(&blocks[6], Block::Text(_)));
        assert_eq!(blocks.len(), 7);
    }

    #[test]
    fn what_has_no_end_yet_is_shown_as_far_as_it_is_there() {
        assert!(matches!(&read("So\n\n\\[ x = \\fra")[1], Block::Math { .. }));
        assert!(matches!(&read("```python\nprint(1)")[0], Block::Code { text, .. } if text == "print(1)"));
        // Every beginning of an answer is read without trouble.
        let text = "A $x^{2}$ **b** \\begin{align} a &= \\begin{cases} 1 & x \\\\ 2 \\end{cases} \\\\ c \\end{align} `d` [e](f) ∑";
        for end in (0..=text.len()).filter(|end| text.is_char_boundary(*end)) {
            read(&text[..end]);
        }
    }

    #[test]
    fn a_page_that_is_named_leads_there_and_is_copied_by_its_name() {
        let text = "See [a\\_b.pdf · p. 17](page:d-1/17 \"x (y) ≤ z\"), and [b.pdf · p. iv](page:d-2/4). Not [e](https://f.g).";
        let Block::Text(spans) = &read(text)[0] else { panic!() };
        let links: Vec<_> = spans.iter().filter_map(|span| Some((span.text.as_str(), span.to.clone()?))).collect();
        assert_eq!(links[0].0, "a_b.pdf · p. 17");
        assert_eq!((links[0].1.document.as_str(), links[0].1.page), ("d-1", 17));
        assert_eq!(links[0].1.words.as_deref(), Some("x (y) ≤ z"));
        assert_eq!((links[1].1.page, links[1].1.words.clone()), (4, None));
        assert_eq!(links.len(), 2);
        assert_eq!(pages(text).len(), 2);
        assert_eq!(without_addresses(text), "See a\\_b.pdf · p. 17, and b.pdf · p. iv. Not [e](https://f.g).");
        // While it is being written, its address is never shown, and it leads nowhere.
        let whole = text.find("), and").unwrap();
        for end in (text.find("page:").unwrap() + 5..whole).filter(|end| text.is_char_boundary(*end)) {
            let Block::Text(spans) = &read(&text[..end])[0] else { panic!() };
            let shown: String = spans.iter().map(|span| span.text.as_str()).collect();
            assert!(!shown.contains("page:") && spans.iter().all(|span| span.to.is_none()), "{shown}");
        }
        // What is no page is no link.
        for wrong in ["[a](page:d-1/0)", "[a](page:d-1/x)", "[a](page:d-1)"] {
            assert!(pages(wrong).is_empty(), "{wrong}");
        }
    }

    #[test]
    fn rows_and_tables_keep_their_cells() {
        let Block::Math { pieces, .. } = &read("\\begin{align*} a &= b \\\\ c &= d \\end{align*}")[0] else { panic!() };
        assert!(matches!(&pieces[0], Piece::Rows { rows, .. } if rows.len() == 2 && rows[0].len() == 2));
        let Block::Table(rows) = &read("| a | b |\n|---|---|\n| $x$ | 2 |")[0] else { panic!() };
        assert_eq!((rows.len(), rows[1].len()), (2, 2));
    }
}
