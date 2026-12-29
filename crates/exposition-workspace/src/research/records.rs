//! What the public registers answer about a number, as a record to be looked at.
//!
//! Every answer is taken for what a stranger sent. It has to be about the number that
//! was asked for. Its text becomes text and nothing else: a command, a brace or a
//! formula that is not plainly one is written so that it is printed as it stands.

use std::fmt::{self, Display};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use super::entry::Draft;
use super::identifier::{Arxiv, Identifier};

/// More people than this are not one paper.
const PEOPLE: usize = 5000;
/// No title or name is as long as this.
const TEXT: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Crossref,
    DataCite,
    Arxiv,
}

impl Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Crossref => "Crossref",
            Self::DataCite => "DataCite",
            Self::Arxiv => "arXiv",
        })
    }
}

/// Why an answer is not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The register does not know the number.
    Unknown,
    /// It answered about another one.
    Other(String),
    Malformed(&'static str),
}

/// What a register says about a work, ready to be written into a bibliography.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub asked: Identifier,
    pub provider: Provider,
    /// The preprint and the version that was found, which is the newest one if none was
    /// asked for.
    pub arxiv: Option<Arxiv>,
    pub doi: Option<String>,
    /// Where it was published, as arXiv says. That is another work to cite.
    pub published: Option<String>,
    /// As it reads, without any commands.
    pub title: String,
    pub draft: Draft,
    /// What of it the researcher should look at.
    pub doubts: Vec<&'static str>,
}

/// Something in a title had a form that was left out.
const FORMATTING: &str = "Some formatting in the title was left out. Compare it with the paper.";
const NOBODY: &str = "It names no author.";
const NO_YEAR: &str = "It has no year.";

fn text_of<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name)?.as_str().map(str::trim).filter(|text| !text.is_empty() && text.len() <= TEXT)
}

fn first_of<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    let first = value.get(name)?.as_array()?.first()?.as_str()?.trim();
    Some(first).filter(|text| !text.is_empty() && text.len() <= TEXT)
}

// Text

/// An accent as TeX writes it.
fn accent(mark: char) -> Option<(&'static str, bool)> {
    // Whether it is a letter, which needs braces around what it is on.
    Some(match mark {
        '\u{300}' => ("`", false),
        '\u{301}' => ("'", false),
        '\u{302}' => ("^", false),
        '\u{303}' => ("~", false),
        '\u{304}' => ("=", false),
        '\u{307}' => (".", false),
        '\u{308}' => ("\"", false),
        '\u{306}' => ("u", true),
        '\u{30a}' => ("r", true),
        '\u{30b}' => ("H", true),
        '\u{30c}' => ("v", true),
        '\u{323}' => ("d", true),
        '\u{327}' => ("c", true),
        '\u{328}' => ("k", true),
        _ => return None,
    })
}

/// Text as it is written in a bibliography, so that it is printed as it stands. The
/// letters with accents are those of TeX, since older styles cut others in two.
pub fn written(text: &str) -> String {
    let mut out = String::new();
    let composed: Vec<char> = text.nfc().collect();
    for c in composed {
        let apart: Vec<char> = c.nfd().collect();
        if let [base, mark] = apart.as_slice()
            && base.is_ascii_alphabetic()
            && let Some((sign, is_letter)) = accent(*mark)
        {
            let base = match base {
                'i' if !is_letter => "\\i".to_owned(),
                base => base.to_string(),
            };
            let on = if is_letter || base.len() > 1 { format!("{{{base}}}") } else { base };
            out.push_str(&format!("{{\\{sign}{on}}}"));
            continue;
        }
        match c {
            '&' | '%' | '#' | '_' | '$' => out.extend(['\\', c]),
            '{' => out.push_str("\\textbraceleft{}"),
            '}' => out.push_str("\\textbraceright{}"),
            '\\' => out.push_str("\\textbackslash{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            'ß' => out.push_str("{\\ss}"),
            'ø' => out.push_str("{\\o}"),
            'Ø' => out.push_str("{\\O}"),
            'ł' => out.push_str("{\\l}"),
            'Ł' => out.push_str("{\\L}"),
            'æ' => out.push_str("{\\ae}"),
            'Æ' => out.push_str("{\\AE}"),
            'œ' => out.push_str("{\\oe}"),
            'Œ' => out.push_str("{\\OE}"),
            'ı' => out.push_str("{\\i}"),
            '\u{2010}' | '\u{2011}' => out.push('-'),
            '\u{2013}' => out.push_str("--"),
            '\u{2014}' => out.push_str("---"),
            '\u{2018}' => out.push('`'),
            '\u{2019}' => out.push('\''),
            '\u{201c}' => out.push_str("``"),
            '\u{201d}' => out.push_str("''"),
            c if c.is_whitespace() => out.push(' '),
            // They would be invisible, or turn the text around.
            c if c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') =>
                {}
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Commands that stand for a sign or put one into another alphabet. Others are written
/// as text.
const SIGNS: &str = " alpha beta gamma delta epsilon varepsilon zeta eta theta vartheta iota kappa lambda mu nu xi pi varpi rho \
    varrho sigma varsigma tau upsilon phi varphi chi psi omega Gamma Delta Theta Lambda Xi Pi Sigma Upsilon Phi Psi Omega \
    infty ell to rightarrow leftarrow mapsto times otimes oplus cdot cdots ldots dots leq le geq ge neq ne in subset \
    subseteq cup cap setminus partial nabla pm mp ast star circ bullet dagger sim simeq cong equiv approx wedge vee \
    langle rangle lfloor rfloor lceil rceil hbar int sum prod sqrt frac mathbb mathcal mathfrak mathrm mathbf mathsf \
    mathscr bar hat tilde overline underline widehat widetilde vec dot ddot operatorname text log exp sin cos tan min \
    max sup inf lim det dim ker mod bmod pmod prime quad ";

static FORMULA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\$((?:[^$\\]|\\[a-zA-Z]+|\\[,;:! |{}])+)\$").expect("a pattern"));
static COMMAND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\([a-zA-Z]+)").expect("a pattern"));

/// A formula at the beginning of a text, if it has nothing but signs in it.
fn formula(text: &str) -> Option<&str> {
    let found = FORMULA.captures(text)?;
    let inside = found.get(1)?.as_str();
    let is_plain = inside.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || c == ' '
            || matches!(
                c,
                '^' | '_'
                    | '{'
                    | '}'
                    | '+'
                    | '-'
                    | '='
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | ','
                    | '.'
                    | '<'
                    | '>'
                    | '|'
                    | '/'
                    | '*'
                    | '\''
                    | ':'
                    | ';'
                    | '!'
                    | '\\'
            )
    });
    let mut depth = 0i32;
    let mut before = ' ';
    for c in inside.chars() {
        match c {
            '{' if before != '\\' => depth += 1,
            '}' if before != '\\' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return None;
        }
        before = c;
    }
    let are_signs = COMMAND.captures_iter(inside).all(|command| SIGNS.contains(&format!(" {} ", &command[1])));
    (is_plain && depth == 0 && are_signs).then(|| found.get(0).map(|all| all.as_str()))?
}

/// A piece of a title.
enum Piece {
    Text(String),
    /// With its dollars.
    Formula(String),
}

/// A title from arXiv, which is written in TeX. Other registers have some of these too.
fn from_tex(text: &str) -> Vec<Piece> {
    // Every way to begin a formula is one here.
    let text: &str = &text.replace("$$", "$").replace("\\(", "$").replace("\\)", "$");
    let mut pieces = Vec::new();
    let mut said = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(whole) = formula(rest) {
            pieces.push(Piece::Text(std::mem::take(&mut said)));
            pieces.push(Piece::Formula(whole.to_owned()));
            rest = &rest[whole.len()..];
            continue;
        }
        said.push(c);
        rest = &rest[c.len_utf8()..];
    }
    pieces.push(Piece::Text(said));
    // Accents may be written in TeX as well.
    let read = |piece| match piece {
        Piece::Text(text)
            if text.contains(['\\', '{']) && !text.contains('$') && super::bib::is_only_letters(&text) =>
        {
            Piece::Text(super::bib::plain_keeping_blanks(&text))
        }
        piece => piece,
    };
    pieces.into_iter().map(read).collect()
}

static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</?([a-z][a-z0-9]*(?::[a-z0-9]+)?)(?:\s[^<>]*)?/?>").expect("a pattern"));

/// What the few names of characters in a register's text stand for.
fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// A title from Crossref, with the marks of a web page in it. Of a letter in italics a
/// variable is made. Whether anything else was left out is said.
fn from_marks(text: &str) -> (Vec<Piece>, bool) {
    let mut pieces = Vec::new();
    let mut is_less = false;
    let mut at = 0;
    while let Some(tag) = TAG.captures_at(text, at) {
        let (Some(whole), name) = (tag.get(0), tag[1].to_ascii_lowercase()) else { break };
        pieces.push(Piece::Text(unescaped(&text[at..whole.start()])));
        at = whole.end();
        let close = format!("</{name}>");
        let inside = text[at..].to_ascii_lowercase().find(&close).map(|end| at..at + end);
        let is_short = |inside: &str| {
            !inside.is_empty()
                && inside.len() <= 12
                && inside.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | ',' | '*'))
        };
        match (name.as_str(), inside) {
            ("i" | "em", Some(inside))
                if text[inside.clone()].trim().len() == 1 && is_short(text[inside.clone()].trim()) =>
            {
                pieces.push(Piece::Formula(format!("${}$", text[inside.clone()].trim())));
                at = inside.end + close.len();
            }
            ("sub" | "sup", Some(inside)) if is_short(text[inside.clone()].trim()) => {
                let sign = if name == "sub" { '_' } else { '^' };
                pieces.push(Piece::Formula(format!("${sign}{{{}}}$", text[inside.clone()].trim())));
                at = inside.end + close.len();
            }
            // How it is set changes nothing in what it says.
            ("i" | "em" | "b" | "strong" | "scp" | "sc" | "tt" | "u" | "span", _) => {}
            _ => is_less = true,
        }
    }
    pieces.push(Piece::Text(unescaped(&text[at..])));
    (joined(pieces), is_less)
}

/// A title of Crossref or DataCite. It may have marks of a web page in it as well as TeX.
/// Whether not all of that could be read is said.
fn from_both(raw: &str) -> (Vec<Piece>, bool) {
    let (pieces, is_less) = from_marks(raw);
    let pieces = pieces.into_iter().flat_map(|piece| match piece {
        Piece::Text(text) => from_tex(&text),
        piece => vec![piece],
    });
    let pieces = joined(pieces.collect());
    let is_left = |piece: &Piece| matches!(piece, Piece::Text(text) if text.contains(['$', '\\']));
    let is_less = is_less || pieces.iter().any(is_left);
    (pieces, is_less)
}

/// Two formulas next to each other are one, and so are a letter and its index.
fn joined(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    for piece in pieces {
        match (out.last_mut(), piece) {
            (_, Piece::Text(text)) if text.is_empty() => {}
            // A web page has a line break after the letter in "n-person".
            (Some(Piece::Formula(_)), Piece::Text(text)) if text.trim_start().starts_with('-') => {
                out.push(Piece::Text(text.trim_start().to_owned()));
            }
            (Some(Piece::Formula(last)), Piece::Formula(next)) => {
                last.pop();
                last.push_str(&next[1..]);
            }
            (_, piece) => out.push(piece),
        }
    }
    out
}

/// Whether most of the words of a title begin with a capital, as some journals have it.
fn is_all_capitals(words: &[&str]) -> bool {
    let long: Vec<&&str> =
        words.iter().skip(1).filter(|word| word.chars().filter(|c| c.is_alphabetic()).count() > 3).collect();
    let high =
        long.iter().filter(|word| word.chars().find(|c| c.is_alphabetic()).is_some_and(char::is_uppercase)).count();
    !long.is_empty() && high * 3 > long.len() * 2
}

/// The title as a bibliography has it. Styles make small letters of capitals, so those
/// of a name are kept with braces.
fn title(pieces: &[Piece]) -> (String, String) {
    let words: Vec<&str> = pieces
        .iter()
        .flat_map(|piece| match piece {
            Piece::Text(text) => text.split_whitespace().collect(),
            Piece::Formula(_) => Vec::new(),
        })
        .collect();
    let is_high = is_all_capitals(&words);
    let mut is_first = true;
    let (mut source, mut said) = (String::new(), String::new());
    for piece in pieces {
        match piece {
            Piece::Formula(formula) => {
                source.push_str(formula);
                said.push_str(formula.trim_matches('$'));
                is_first = false;
            }
            Piece::Text(text) => {
                said.push_str(text);
                for part in text.split_inclusive(char::is_whitespace) {
                    let word = part.trim_end();
                    let blank = if word.len() < part.len() { " " } else { "" };
                    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
                    let is_capital = letters.first().is_some_and(|c| c.is_uppercase());
                    let has_more = letters.iter().skip(1).any(|c| c.is_uppercase());
                    let is_kept = has_more || (is_capital && !is_first && !is_high);
                    let word = written(word);
                    source.push_str(&if is_kept && !word.is_empty() {
                        format!("{{{word}}}{blank}")
                    } else {
                        format!("{word}{blank}")
                    });
                    is_first = is_first && letters.is_empty();
                    // What follows a colon begins again.
                    if word.ends_with([':', '?', '!']) {
                        is_first = true;
                    }
                }
            }
        }
    }
    let one_line = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
    (one_line(source), one_line(said))
}

// People

const SUFFIXES: [&str; 7] = ["Jr.", "Jr", "Sr.", "Sr", "II", "III", "IV"];

/// Someone, as a bibliography has it: the family name first.
fn person(family: &str, suffix: Option<&str>, given: Option<&str>) -> String {
    // A comma or an "and" in a name would part it.
    let name = |text: &str| {
        let words = written(text);
        let is_apart = words.contains(',') || words.split_whitespace().any(|word| word.eq_ignore_ascii_case("and"));
        if is_apart { format!("{{{words}}}") } else { words }
    };
    [Some(family), suffix, given].into_iter().flatten().map(name).collect::<Vec<_>>().join(", ")
}

fn group(name: &str) -> String {
    format!("{{{}}}", written(name))
}

/// Someone whose name is written in the usual order.
fn in_order(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    if name.contains("ollaboration") || words.len() < 2 {
        return group(name);
    }
    let (suffix, words) = match words.split_last() {
        Some((last, others)) if SUFFIXES.contains(last) && others.len() > 1 => (Some(*last), others),
        _ => (None, &words[..]),
    };
    // A particle belongs to the family name.
    let is_small = |word: &&str| word.chars().next().is_some_and(char::is_lowercase);
    let family = words.iter().skip(1).position(is_small).map_or(words.len() - 1, |at| at + 1);
    person(&words[family..].join(" "), suffix, Some(&words[..family].join(" ")))
}

/// Letters without accents, for a key.
fn ascii(text: &str) -> String {
    let small = text
        .to_lowercase()
        .replace('ß', "ss")
        .replace('ø', "o")
        .replace('ł', "l")
        .replace('æ', "ae")
        .replace('œ', "oe");
    small.nfd().filter(|c| !is_combining_mark(*c) && c.is_ascii_alphanumeric()).collect()
}

/// A key to begin with: who and when.
fn key(families: &[String], year: &str, title: &str) -> String {
    let who = families.first().map(|name| ascii(name)).filter(|who| !who.is_empty());
    let what = || title.split_whitespace().map(ascii).find(|word| word.len() > 3).unwrap_or_else(|| "paper".into());
    let who = who.unwrap_or_else(what);
    format!("{}{year}", who.chars().take(24).collect::<String>())
}

// Crossref

fn json(body: &[u8]) -> Result<Value, Refusal> {
    serde_json::from_slice(body).map_err(|_| Refusal::Malformed("it is not in the format of the register"))
}

/// The year in the first of these that has one.
fn year(message: &Value) -> Option<String> {
    ["published-print", "issued", "published", "published-online", "created"].iter().find_map(|name| {
        let year = message.get(name)?.get("date-parts")?.as_array()?.first()?.as_array()?.first()?.as_i64()?;
        (1000..=2999).contains(&year).then(|| year.to_string())
    })
}

fn is_same_doi(one: &str, other: &str) -> bool {
    one.eq_ignore_ascii_case(other)
}

/// What Crossref answers about a DOI.
pub fn crossref(asked: &str, body: &[u8]) -> Result<Record, Refusal> {
    let answer = json(body)?;
    let message = answer.get("message").ok_or(Refusal::Malformed("it has no record"))?;
    let doi = text_of(message, "DOI").ok_or(Refusal::Malformed("it has no DOI"))?;
    if !is_same_doi(doi, asked) {
        return Err(Refusal::Other(doi.to_owned()));
    }
    let raw = first_of(message, "title").ok_or(Refusal::Malformed("it has no title"))?;
    let (pieces, is_less) = from_both(raw);
    let (source, said) = title(&pieces);
    let sort = text_of(message, "type").unwrap_or_default();
    let kind = match sort {
        "journal-article" => "article",
        "proceedings-article" => "inproceedings",
        "book-chapter" | "book-section" | "book-part" | "reference-entry" => "incollection",
        "book" | "monograph" | "edited-book" | "reference-book" => "book",
        "dissertation" => "phdthesis",
        "report" => "techreport",
        _ => "misc",
    };
    let (mut persons, mut families) = (Vec::new(), Vec::new());
    let role = if message.get("author").is_some() { "author" } else { "editor" };
    for one in message.get(role).and_then(Value::as_array).into_iter().flatten().take(PEOPLE) {
        match (text_of(one, "family"), text_of(one, "name")) {
            (Some(family), _) => {
                persons.push(person(family, text_of(one, "suffix"), text_of(one, "given")));
                families.push(family.to_owned());
            }
            (None, Some(name)) => {
                persons.push(group(name));
                families.push(name.to_owned());
            }
            _ => {}
        }
    }
    let year = year(message).unwrap_or_default();
    let venue = first_of(message, "container-title").map(|venue| {
        let (pieces, _) = from_marks(venue);
        written(&title(&pieces).1)
    });
    let publisher = text_of(message, "publisher").map(written);
    let pages = text_of(message, "page").map(|pages| written(pages).replace("--", "-").replace('-', "--"));
    let mut fields = vec![(role, persons.join(" and ")), ("title", source)];
    let mut also = |name, value: Option<String>| fields.push((name, value.unwrap_or_default()));
    match kind {
        "article" => also("journal", venue),
        "inproceedings" | "incollection" => {
            also("booktitle", venue);
            also("publisher", publisher);
        }
        "phdthesis" => also("school", publisher),
        "techreport" => also("institution", publisher),
        _ => also("publisher", publisher),
    }
    also("volume", text_of(message, "volume").map(written));
    also("number", text_of(message, "issue").map(written));
    also("pages", pages);
    also("year", Some(year.clone()));
    also("doi", Some(plain_doi(doi)));
    let draft = Draft::new(kind, &key(&families, &year, &said), fields);
    let doubts = doubts(is_less, &persons, &year);
    let arxiv = None;
    let provider = Provider::Crossref;
    Ok(Record {
        asked: Identifier::Doi(asked.into()),
        provider,
        arxiv,
        doi: Some(doi.into()),
        published: None,
        title: said,
        draft,
        doubts,
    })
}

/// A DOI as a field. Its signs are those of an address and are not printed as text, but
/// a brace or a percent sign would break the file.
fn plain_doi(doi: &str) -> String {
    doi.chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .flat_map(|c| match c {
            '{' | '}' | '\\' | '%' => format!("%{:02X}", c as u32).chars().collect::<Vec<_>>(),
            c => vec![c],
        })
        .collect()
}

fn doubts(is_less: bool, persons: &[String], year: &str) -> Vec<&'static str> {
    [(is_less, FORMATTING), (persons.is_empty(), NOBODY), (year.is_empty(), NO_YEAR)]
        .into_iter()
        .filter(|(is_so, _)| *is_so)
        .map(|(_, said)| said)
        .collect()
}

/// What DataCite answers about a DOI.
pub fn datacite(asked: &str, body: &[u8]) -> Result<Record, Refusal> {
    let answer = json(body)?;
    let about =
        answer.get("data").and_then(|data| data.get("attributes")).ok_or(Refusal::Malformed("it has no record"))?;
    let doi = text_of(about, "doi").ok_or(Refusal::Malformed("it has no DOI"))?;
    if !is_same_doi(doi, asked) {
        return Err(Refusal::Other(doi.to_owned()));
    }
    let titles = about.get("titles").and_then(Value::as_array).into_iter().flatten();
    // A translated title or a subtitle says so.
    let raw =
        titles.filter(|one| one.get("titleType").is_none_or(Value::is_null)).find_map(|one| text_of(one, "title"));
    let raw = raw.ok_or(Refusal::Malformed("it has no title"))?;
    let (pieces, is_less) = from_both(raw);
    let (source, said) = title(&pieces);
    let (mut persons, mut families) = (Vec::new(), Vec::new());
    for one in about.get("creators").and_then(Value::as_array).into_iter().flatten().take(PEOPLE) {
        match (text_of(one, "familyName"), text_of(one, "name")) {
            (Some(family), _) => {
                persons.push(person(family, None, text_of(one, "givenName")));
                families.push(family.to_owned());
            }
            (None, Some(name)) => {
                persons.push(group(name));
                families.push(name.to_owned());
            }
            _ => {}
        }
    }
    let year = about.get("publicationYear").and_then(Value::as_i64).filter(|year| (1000..=2999).contains(year));
    let year = year.map(|year| year.to_string()).unwrap_or_default();
    let types = about.get("types");
    let sort = types.and_then(|types| text_of(types, "resourceTypeGeneral")).unwrap_or_default();
    let kind = match sort {
        "JournalArticle" => "article",
        "ConferencePaper" => "inproceedings",
        "Book" => "book",
        "BookChapter" => "incollection",
        "Dissertation" => "phdthesis",
        "Report" => "techreport",
        _ => "misc",
    };
    let lower = doi.to_ascii_lowercase();
    // The version is DataCite's own word for the newest. The DOI stands for all of them.
    let arxiv = lower.strip_prefix("10.48550/arxiv.").and_then(Arxiv::of);
    let publisher = about
        .get("publisher")
        .and_then(|one| one.as_str().map(str::to_owned).or_else(|| text_of(one, "name").map(str::to_owned)));
    let venue = about.get("container").and_then(|one| text_of(one, "title")).map(written);
    let mut fields = vec![("author", persons.join(" and ")), ("title", source)];
    match kind {
        "article" => fields.push(("journal", venue.unwrap_or_default())),
        "inproceedings" | "incollection" => fields.push(("booktitle", venue.unwrap_or_default())),
        "phdthesis" => fields.push(("school", publisher.as_deref().map(written).unwrap_or_default())),
        "techreport" => fields.push(("institution", publisher.as_deref().map(written).unwrap_or_default())),
        _ if arxiv.is_none() => fields.push(("publisher", publisher.as_deref().map(written).unwrap_or_default())),
        _ => {}
    }
    fields.push(("year", year.clone()));
    if let Some(arxiv) = &arxiv {
        fields.extend([("eprint", arxiv.to_string()), ("archivePrefix", "arXiv".into())]);
    }
    fields.push(("doi", plain_doi(asked)));
    let draft = Draft::new(kind, &key(&families, &year, &said), fields);
    let doubts = doubts(is_less, &persons, &year);
    let provider = Provider::DataCite;
    Ok(Record {
        asked: Identifier::Doi(asked.into()),
        provider,
        arxiv,
        doi: Some(doi.into()),
        published: None,
        title: said,
        draft,
        doubts,
    })
}

// arXiv

const ATOM: &str = "http://www.w3.org/2005/Atom";
const OWN: &str = "http://arxiv.org/schemas/atom";

/// What arXiv answers about a preprint.
pub fn arxiv(asked: &Arxiv, body: &[u8]) -> Result<Record, Refusal> {
    let text = std::str::from_utf8(body).map_err(|_| Refusal::Malformed("it is not text"))?;
    let options = roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 100_000, ..Default::default() };
    let feed = roxmltree::Document::parse_with_options(text, options);
    let feed = feed.map_err(|_| Refusal::Malformed("it is not in the format of the register"))?;
    let root = feed.root_element();
    if !root.has_tag_name((ATOM, "feed")) {
        return Err(Refusal::Malformed("it has no record"));
    }
    let entries: Vec<_> = root.children().filter(|node| node.has_tag_name((ATOM, "entry"))).collect();
    let entry = match entries.as_slice() {
        [] => return Err(Refusal::Unknown),
        [entry] => *entry,
        _ => return Err(Refusal::Malformed("it has more than one record")),
    };
    let said = |name: (&str, &str)| {
        let node = entry.children().find(|node| node.has_tag_name(name))?;
        let text: String = node.descendants().filter_map(|node| node.text().filter(|_| node.is_text())).collect();
        Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|text| !text.is_empty() && text.len() <= TEXT)
    };
    let id = said((ATOM, "id")).ok_or(Refusal::Malformed("it has no number"))?;
    if id.contains("arxiv.org/api/errors") {
        return Err(Refusal::Unknown);
    }
    let found = match Identifier::parse(&id) {
        Some(Identifier::Arxiv(found)) => found,
        _ => return Err(Refusal::Malformed("its number is not one of arXiv")),
    };
    // Its section was once part of an old number and is left out of the answer.
    let short = |id: &str| match id.split_once('/') {
        Some((archive, number)) => format!("{}/{number}", archive.split('.').next().unwrap_or(archive)),
        None => id.to_owned(),
    };
    let is_it = short(&asked.id).eq_ignore_ascii_case(&short(&found.id))
        && asked.version.is_none_or(|version| found.version == Some(version));
    if !is_it {
        return Err(Refusal::Other(found.to_string()));
    }
    let raw = said((ATOM, "title")).ok_or(Refusal::Unknown)?;
    let (source, plain) = title(&joined(from_tex(&raw)));
    let names: Vec<String> = entry
        .children()
        .filter(|node| node.has_tag_name((ATOM, "author")))
        .take(PEOPLE)
        .filter_map(|author| author.children().find(|node| node.has_tag_name((ATOM, "name")))?.text())
        .map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|name| !name.is_empty() && name.len() <= TEXT)
        .collect();
    let persons: Vec<String> = names.iter().map(|name| in_order(name)).collect();
    let families: Vec<String> = persons.iter().map(|person| super::bib::family(person)).collect();
    // A version is of the day it was sent in, and a work of the day of its first.
    let own = asked.version.and_then(|_| said((ATOM, "updated")));
    let date = own.or_else(|| said((ATOM, "published"))).unwrap_or_default();
    let year = date.get(..4).filter(|year| year.chars().all(|c| c.is_ascii_digit())).unwrap_or_default().to_owned();
    let class = entry
        .children()
        .find(|node| node.has_tag_name((OWN, "primary_category")))
        .and_then(|node| node.attribute("term"));
    let class = class
        .filter(|class| class.len() < 40 && class.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')));
    let fields = vec![
        ("author", persons.join(" and ")),
        ("title", source),
        ("year", year.clone()),
        // What was asked for: this version, or the work in all of them.
        ("eprint", asked.to_string()),
        ("archivePrefix", "arXiv".into()),
        ("primaryClass", class.unwrap_or_default().into()),
        ("url", format!("https://arxiv.org/abs/{asked}")),
    ];
    let draft = Draft::new("misc", &key(&families, &year, &plain), fields);
    let doubts = doubts(false, &persons, &year);
    let published = said((OWN, "doi")).and_then(|doi| match Identifier::parse(&doi) {
        Some(Identifier::Doi(doi)) => Some(doi),
        _ => None,
    });
    let provider = Provider::Arxiv;
    Ok(Record {
        asked: Identifier::Arxiv(asked.clone()),
        provider,
        arxiv: Some(found),
        doi: None,
        published,
        title: plain,
        draft,
        doubts,
    })
}

#[cfg(test)]
mod tests {
    use super::super::entry;
    use super::*;

    fn field<'a>(record: &'a Record, name: &str) -> Option<&'a str> {
        record.draft.fields.iter().find(|(there, _)| there == name).map(|(_, value)| value.as_str())
    }

    const NASH: &str = r#"{"message":{"DOI":"10.1073/pnas.36.1.48","type":"journal-article",
        "title":["Equilibrium points in\n      <i>n</i>\n      -person games"],"container-title":["Proceedings of the National Academy of Sciences"],
        "volume":"36","issue":"1","page":"48-49","issued":{"date-parts":[[1950,1]]},"publisher":"PNAS",
        "author":[{"suffix":"Jr.","given":"John F.","family":"Nash"}]}}"#;

    #[test]
    fn a_paper_from_crossref_is_written_as_a_bibliography_has_it() {
        let record = crossref("10.1073/PNAS.36.1.48", NASH.as_bytes()).unwrap();
        let expected = "@article{nash1950,\n  author  = {Nash, Jr., John F.},\n  title   = {Equilibrium points in $n$-person games},\n  \
            journal = {Proceedings of the National Academy of Sciences},\n  volume  = {36},\n  number  = {1},\n  \
            pages   = {48--49},\n  year    = {1950},\n  doi     = {10.1073/pnas.36.1.48}\n}";
        assert_eq!(record.draft.written(), expected);
        assert_eq!(record.title, "Equilibrium points in n-person games");
        assert_eq!(entry::check(expected).as_deref(), Ok("nash1950"));
        assert!(record.doubts.is_empty());
    }

    #[test]
    fn an_answer_about_another_work_is_not_taken() {
        assert_eq!(crossref("10.1073/other", NASH.as_bytes()), Err(Refusal::Other("10.1073/pnas.36.1.48".into())));
        for body in [
            "",
            "<html>",
            "[]",
            "{}",
            r#"{"message":{}}"#,
            r#"{"message":{"DOI":7}}"#,
            r#"{"message":{"DOI":"10.1073/pnas.36.1.48"}}"#,
        ] {
            assert!(matches!(crossref("10.1073/pnas.36.1.48", body.as_bytes()), Err(Refusal::Malformed(_))), "{body}");
        }
    }

    #[test]
    fn nothing_in_an_answer_becomes_a_command() {
        let body = r##"{"message":{"DOI":"10.1/x","type":"journal-article","title":["\\input{secret} 100% of {x} & $\\write18{y}$ #1_2"],
            "author":[{"family":"A} , title={B","given":"\\immediate"},{"name":"Bourbaki and Friends"}],"volume":"1},\n note={x"}}"##;
        let record = crossref("10.1/x", body.as_bytes()).unwrap();
        let written = record.draft.written();
        for bad in ["\\input", "\\write", "\\immediate"] {
            assert!(!written.contains(bad), "{written}");
        }
        assert!(entry::check(&written).is_ok(), "{written}");
        let bib = super::super::bib::Bib::of(&written);
        assert_eq!(bib.entries[0].fields.len(), record.draft.fields.len(), "{written}");
        assert!(field(&record, "author").unwrap().ends_with(" and {Bourbaki and Friends}"));
        assert!(field(&record, "title").unwrap().contains("100\\% of"));
    }

    #[test]
    fn letters_with_accents_are_those_of_tex() {
        let expected = "Erd{\\H{o}}s, Poincar{\\'e}, {\\v{C}}ech, Wei{\\ss}, {\\L}o{\\'s}, G{\\\"o}del, Ha{\\\"{\\i}}m";
        assert_eq!(written("Erdős, Poincaré, Čech, Weiß, Łoś, Gödel, Haïm"), expected);
        for name in ["Erdős", "Poincaré", "Čech", "Łoś", "Haïm", "Nguyễn", "Чебышёв", "陈省身"] {
            assert_eq!(super::super::bib::plain(&written(name)), name);
        }
        // It would turn the rest of the line around.
        assert_eq!(written("a\u{202e}b\u{200b}c"), "abc");
    }

    #[test]
    fn capitals_of_a_name_are_kept_and_those_of_a_heading_are_not() {
        let of = |text: &str| title(&[Piece::Text(text.into())]).0;
        assert_eq!(of("The entropy formula for the Ricci flow"), "The entropy formula for the {Ricci} flow");
        assert_eq!(of("Attention Is All You Need"), "Attention Is All You Need");
        assert_eq!(of("On K3 surfaces: Some remarks on DNA"), "On {K3} surfaces: Some remarks on {DNA}");
    }

    #[test]
    fn formulas_of_crossref_are_read_however_they_are_marked() {
        let record = |title: &str| {
            let title = serde_json::to_string(title).unwrap();
            let body = format!(
                r#"{{"message":{{"DOI":"10.1/x","type":"journal-article","issued":{{"date-parts":[[1990]]}},"author":[{{"family":"A"}}],"title":[{title}]}}}}"#
            );
            crossref("10.1/x", body.as_bytes()).unwrap()
        };
        for title in ["The $$L^p$$ boundedness", "The $L^p$ boundedness", "The \\(L^p\\) boundedness"] {
            let record = record(title);
            assert!(record.draft.written().contains("The $L^p$ boundedness"), "{}", record.draft.written());
            assert_eq!(record.doubts, [""; 0]);
        }
        // What cannot be read is written as it is, and it is said.
        let odd = record("The $\\evil{x}$ case");
        assert!(!odd.draft.written().contains("\\evil"), "{}", odd.draft.written());
        assert_eq!(odd.doubts.len(), 1);
    }

    #[test]
    fn formulas_in_a_title_are_kept_if_they_are_nothing_but_signs() {
        let of = |text: &str| title(&joined(from_tex(text)));
        assert_eq!(of("On $L^2(\\mathbb{R}^n)$ and more").0, "On $L^2(\\mathbb{R}^n)$ and more");
        assert_eq!(
            of("Costs $\\input{x}$").0,
            "Costs \\$\\textbackslash{}input\\textbraceleft{}x\\textbraceright{}\\$"
        );
        assert_eq!(of("A $x$ of $5 and 6").0, "A $x$ of \\$5 and 6");
        assert_eq!(of("On $x}{y$").0, "On \\$x\\textbraceright{}\\textbraceleft{}y\\$");
        assert_eq!(of("Poincar\\'e and Erd\\H{o}s").1, "Poincaré and Erdős");
        let marks = |text: &str| {
            let (pieces, is_less) = from_marks(text);
            (title(&pieces).0, is_less)
        };
        assert_eq!(marks("On H<sub>2</sub>O &amp; <b>more</b>"), ("On {H}$_{2}${O} \\& more".into(), false));
        assert_eq!(marks("On <i>L</i><sup>2</sup>"), ("On $L^{2}$".into(), false));
        assert_eq!(marks("On <mml:math><mml:mi>x</mml:mi></mml:math>"), ("On x".into(), true));
        assert_eq!(marks("If a < b then"), ("If a < b then".into(), false));
    }

    fn feed(entries: &str) -> Vec<u8> {
        format!(
            "<?xml version='1.0'?><feed xmlns='http://www.w3.org/2005/Atom' xmlns:arxiv='http://arxiv.org/schemas/atom'>\
             <title>The title of the feed</title><id>http://arxiv.org/api/x</id>{entries}</feed>"
        )
        .into_bytes()
    }

    fn preprint(id: &str, more: &str) -> String {
        format!(
            "<entry><id>http://arxiv.org/abs/{id}</id><title>Attention Is\n  All You Need</title><updated>2023-08-02T00:41:18Z</updated>\
             <published>2017-06-12T17:57:34Z</published><author><name>Ashish Vaswani</name></author>\
             <author><name>Aidan N. van der Berg Jr.</name></author><arxiv:primary_category term='cs.CL'/>{more}</entry>"
        )
    }

    #[test]
    fn a_preprint_keeps_the_version_that_was_asked_for() {
        let asked = |text: &str| Arxiv::of(text).unwrap();
        let published = "<arxiv:doi>10.1000/published</arxiv:doi>";
        let newest = arxiv(&asked("1706.03762"), &feed(&preprint("1706.03762v7", published))).unwrap();
        assert_eq!((field(&newest, "eprint"), field(&newest, "year")), (Some("1706.03762"), Some("2017")));
        assert_eq!(newest.arxiv, Some(asked("1706.03762v7")));
        // It was published as another work, and that is only said.
        assert_eq!((newest.published.as_deref(), field(&newest, "doi")), (Some("10.1000/published"), None));
        assert_eq!(field(&newest, "author"), Some("Vaswani, Ashish and van der Berg, Jr., Aidan N."));
        assert_eq!(field(&newest, "title"), Some("Attention Is All You Need"));
        assert_eq!(newest.draft.key, "vaswani2017");
        let pinned = arxiv(&asked("1706.03762v7"), &feed(&preprint("1706.03762v7", ""))).unwrap();
        assert_eq!((field(&pinned, "eprint"), field(&pinned, "year")), (Some("1706.03762v7"), Some("2023")));
        assert_eq!(field(&pinned, "url"), Some("https://arxiv.org/abs/1706.03762v7"));
        let other = arxiv(&asked("1706.03762v1"), &feed(&preprint("1706.03762v7", "")));
        assert_eq!(other, Err(Refusal::Other("1706.03762v7".into())));
        // An old number may have its section in it, which the answer leaves out.
        assert!(arxiv(&asked("math.DG/0211159"), &feed(&preprint("math/0211159v1", ""))).is_ok());
    }

    #[test]
    fn what_arxiv_does_not_know_is_told_from_what_is_broken() {
        let asked = Arxiv::of("1706.03762").unwrap();
        let of = |entries: &str| arxiv(&asked, &feed(entries));
        assert_eq!(of(""), Err(Refusal::Unknown));
        let error = "<entry><id>http://arxiv.org/api/errors#x</id><title>Error</title></entry>";
        assert_eq!(of(error), Err(Refusal::Unknown));
        let two = preprint("1706.03762v7", "").repeat(2);
        assert!(matches!(of(&two), Err(Refusal::Malformed(_))));
        let tricks = "<!DOCTYPE x [<!ENTITY a 'b'>]><feed xmlns='http://www.w3.org/2005/Atom'>&a;</feed>";
        for body in ["", "<html/>", "<feed/>", tricks] {
            assert!(matches!(arxiv(&asked, body.as_bytes()), Err(Refusal::Malformed(_))), "{body}");
        }
    }

    #[test]
    fn datacite_knows_the_doi_of_a_preprint() {
        let body = r#"{"data":{"attributes":{"doi":"10.48550/arxiv.1706.03762","titles":[{"title":"Attention Is All You Need"}],
            "creators":[{"name":"Vaswani, Ashish","givenName":"Ashish","familyName":"Vaswani"},{"name":"A Group"}],"publicationYear":2017,
            "publisher":"arXiv","types":{"resourceTypeGeneral":"Preprint"},"version":"7"}}}"#;
        let record = datacite("10.48550/arXiv.1706.03762", body.as_bytes()).unwrap();
        assert_eq!(field(&record, "eprint"), Some("1706.03762"));
        assert_eq!(field(&record, "author"), Some("Vaswani, Ashish and {A Group}"));
        assert_eq!((record.draft.kind.as_str(), field(&record, "publisher")), ("misc", None));
        assert!(datacite("10.48550/arXiv.1706.03763", body.as_bytes()).is_err());
    }
}
