//! The entries of a bibliography in BibTeX's format, as they are written.
//!
//! A researcher types in this file, so it is read with a mistake in it too: an entry
//! that is not finished ends where the next one begins, and all others stay known.
//! Every part comes with its place in the text, and nothing here writes a whole file.
//!
//! BibTeX, Biber and Typst do not agree on what an `@` in a comment means. Such an entry
//! is read and set apart: it is not offered, but its key counts as taken.

use std::collections::HashMap;
use std::ops::Range;

use unicode_normalization::UnicodeNormalization;

/// So many words that stand for others are followed.
const DEEPEST: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: Range<usize>,
    /// As it is written, with its braces or quotes.
    pub value: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// From its `@` to its last brace.
    pub range: Range<usize>,
    pub kind: Range<usize>,
    pub key: Range<usize>,
    pub fields: Vec<Field>,
    /// Whether it is closed. Otherwise it ends before the next one.
    pub is_whole: bool,
    /// It is in a comment, which not every program sees as one.
    pub is_aside: bool,
}

/// A text with its entries.
#[derive(Clone, Debug, Default)]
pub struct Bib {
    pub text: String,
    pub entries: Vec<Entry>,
    /// What stands last in it is not closed, be it an entry or something else.
    pub is_open: bool,
    /// What `@string` gives a name, by that name in small letters.
    words: HashMap<String, Range<usize>>,
}

/// Something with a mistake in it, or that is there more than once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It is not closed.
    Unfinished,
    /// Another entry has the same key.
    Again,
    /// Another key differs in its capitals only, which BibTeX takes for the same.
    OnlyCapitals,
}

fn name_letter(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b':' | b'.' | b'+' | b'/' | b'\'' | b'*' | b'!' | b'?')
}

fn is_blank(c: u8) -> bool {
    c.is_ascii_whitespace()
}

struct Reader<'a> {
    text: &'a str,
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn skip(&self, mut at: usize, is_wanted: impl Fn(u8) -> bool) -> usize {
        while self.bytes.get(at).is_some_and(|c| is_wanted(*c)) {
            at += 1;
        }
        at
    }

    fn blank(&self, at: usize) -> usize {
        self.skip(at, is_blank)
    }

    /// The kind of the entry that begins at an `@`, and where its body begins.
    fn opening(&self, at: usize) -> Option<(Range<usize>, usize)> {
        let from = self.blank(at + 1);
        let to = self.skip(from, |c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
        let open = self.blank(to);
        (to > from && matches!(self.bytes.get(open), Some(b'{' | b'('))).then_some((from..to, open + 1))
    }

    /// Whether an entry begins here that cannot be part of the one before. In a
    /// title no line does.
    fn begins_line(&self, at: usize) -> bool {
        let before = self.bytes[..at].iter().rposition(|c| !matches!(c, b' ' | b'\t'));
        let is_first = before.is_none_or(|before| self.bytes[before] == b'\n');
        is_first && self.opening(at).is_some()
    }

    /// The end of a value in braces or quotes, or where the next entry cuts it off.
    fn closed(&self, open: usize) -> Result<usize, usize> {
        self.balanced(open, true)
    }

    fn balanced(&self, open: usize, is_cut_off: bool) -> Result<usize, usize> {
        let is_quoted = self.bytes[open] == b'"';
        let mut depth = 0usize;
        let mut at = open + 1;
        while let Some(c) = self.bytes.get(at) {
            match c {
                b'\\' if !is_quoted => at += 1,
                b'{' => depth += 1,
                b'}' if depth == 0 && !is_quoted => return Ok(at + 1),
                b'}' if depth == 0 => return Err(at),
                b'}' => depth -= 1,
                b'"' if is_quoted && depth == 0 => return Ok(at + 1),
                b'@' if is_cut_off && self.begins_line(at) => return Err(at),
                _ => {}
            }
            at += 1;
        }
        Err(self.bytes.len())
    }

    /// The value of a field from here on, and whether it is all there.
    fn value(&self, at: usize) -> (Range<usize>, bool) {
        let from = self.blank(at);
        let mut end = from;
        let mut next = from;
        loop {
            let to = match self.bytes.get(next) {
                Some(b'{' | b'"') => match self.closed(next) {
                    Ok(to) => to,
                    Err(to) => return (from..to, false),
                },
                Some(c) if name_letter(*c) => {
                    let to = self.skip(next, name_letter);
                    // It is the name of the next field, and this one has no value yet.
                    if self.bytes.get(self.blank(to)) == Some(&b'=') {
                        return (from..end.max(from), false);
                    }
                    to
                }
                _ => return (from..end.max(from), end > from),
            };
            end = to;
            let joint = self.blank(to);
            if self.bytes.get(joint) != Some(&b'#') {
                return (from..end, true);
            }
            next = self.blank(joint + 1);
        }
    }

    /// Where a key ends. It may have nearly anything in it, as those that were made of a
    /// DOI do.
    fn key_end(&self, from: usize, close: u8) -> usize {
        let mut at = from;
        while let Some(c) = self.bytes.get(at) {
            let is_end = match c {
                b',' | b'{' | b'}' | b'"' => true,
                b')' => close == b')',
                // There is no key, and this is the first field.
                b'=' => matches!(self.bytes.get(self.blank(at + 1)), Some(b'{' | b'"')),
                b'@' => self.opening(at).is_some(),
                c => is_blank(*c),
            };
            if is_end {
                break;
            }
            at += 1;
        }
        at
    }

    /// Read the fields up to the end of the entry.
    fn entry(&self, at: usize, kind: Range<usize>, body: usize) -> Entry {
        let close = if self.bytes[body - 1] == b'(' { b')' } else { b'}' };
        let from = self.blank(body);
        let to = self.key_end(from, close);
        let mut entry =
            Entry { range: at..to, kind, key: from..to, fields: Vec::new(), is_whole: false, is_aside: false };
        let mut next = to;
        let end = loop {
            next = self.blank(next);
            match self.bytes.get(next) {
                None => break next,
                Some(c) if *c == close => {
                    entry.is_whole = true;
                    break next + 1;
                }
                Some(b'@') if self.begins_line(next) => break next,
                // On the same line, as well: a key or a field has none.
                Some(b'@') if self.opening(next).is_some() => break next,
                Some(c) if name_letter(*c) => {
                    let name = next..self.skip(next, name_letter);
                    let sign = self.blank(name.end);
                    if self.bytes.get(sign) != Some(&b'=') {
                        next = name.end;
                        continue;
                    }
                    let (value, _) = self.value(sign + 1);
                    next = value.end.max(sign + 1);
                    if !value.is_empty() {
                        entry.fields.push(Field { name, value });
                    }
                }
                Some(b'{' | b'"') => next = self.closed(next).unwrap_or_else(|to| to),
                Some(_) => next += 1,
            }
        };
        let end = if entry.is_whole { end } else { at + self.text[at..end].trim_end().len() };
        entry.range.end = end.max(to);
        entry
    }
}

impl Bib {
    pub fn of(text: &str) -> Self {
        let mut bib = Self { text: text.to_owned(), ..Self::default() };
        let reader = Reader { text, bytes: text.as_bytes() };
        let mut at = 0;
        while let Some(found) = text[at..].find('@').map(|found| at + found) {
            let Some((kind, body)) = reader.opening(found) else {
                at = found + 1;
                continue;
            };
            // A sign in an entry before it on the same line is not one of a comment.
            let line = text[..found].rfind('\n').map_or(0, |end| end + 1).max(at);
            match text[kind.clone()].to_ascii_lowercase().as_str() {
                "comment" => {
                    // One that is not closed is only the word.
                    let is_braced = reader.bytes[body - 1] == b'{';
                    at = reader.balanced(body - 1, false).ok().filter(|_| is_braced).unwrap_or(body);
                    let mut inside = Self::of(&text[body..at]);
                    for entry in &mut inside.entries {
                        *entry = moved(entry, body);
                        entry.is_aside = true;
                    }
                    bib.entries.append(&mut inside.entries);
                }
                "preamble" => {
                    let end = reader.closed(body - 1);
                    bib.is_open = end.is_err();
                    at = end.unwrap_or_else(|to| to).max(body);
                }
                "string" => {
                    let entry = reader.entry(found, kind, body);
                    // Its first name stands where an entry has its key.
                    let sign = reader.blank(entry.key.end);
                    if reader.bytes.get(sign) == Some(&b'=') {
                        let (value, _) = reader.value(sign + 1);
                        bib.words.insert(text[entry.key.clone()].to_ascii_lowercase(), value);
                    }
                    bib.is_open = !entry.is_whole;
                    at = entry.range.end.max(body);
                }
                _ => {
                    let mut entry = reader.entry(found, kind, body);
                    entry.is_aside = text[line..found].contains('%');
                    bib.is_open = !entry.is_whole;
                    at = entry.range.end.max(body);
                    if !entry.key.is_empty() {
                        bib.entries.push(entry);
                    }
                }
            }
        }
        bib
    }

    pub fn key<'a>(&'a self, entry: &Entry) -> &'a str {
        &self.text[entry.key.clone()]
    }

    pub fn kind(&self, entry: &Entry) -> String {
        self.text[entry.kind.clone()].to_ascii_lowercase()
    }

    /// Those that are offered: with a key, and in no comment.
    pub fn shown(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|entry| !entry.is_aside)
    }

    /// A key that is there already, as BibTeX compares them.
    pub fn is_taken(&self, key: &str) -> bool {
        self.entries.iter().any(|entry| self.key(entry).to_lowercase() == key.to_lowercase())
    }

    /// The value of a field with every word and joint resolved, but still in TeX. Of
    /// a field that is given twice, BibTeX reads the first.
    pub fn value(&self, entry: &Entry, name: &str) -> Option<String> {
        let is_it = |field: &&Field| self.text[field.name.clone()].eq_ignore_ascii_case(name);
        let field = entry.fields.iter().find(is_it)?;
        Some(self.resolved(&field.value, 0)).filter(|value| !value.is_empty())
    }

    fn resolved(&self, value: &Range<usize>, depth: usize) -> String {
        let text = &self.text[..value.end];
        let reader = Reader { text, bytes: text.as_bytes() };
        let mut said = String::new();
        let mut at = value.start;
        while at < value.end {
            at = match reader.bytes[at] {
                b'{' | b'"' => {
                    let (to, inside) = match reader.closed(at) {
                        Ok(to) => (to, to - 1),
                        Err(to) => (to, to),
                    };
                    said.push_str(&text[at + 1..inside.max(at + 1)]);
                    to.max(at + 1)
                }
                c if name_letter(c) => {
                    let to = reader.skip(at, name_letter);
                    let word = &text[at..to];
                    match self.words.get(&word.to_ascii_lowercase()).filter(|_| depth < DEEPEST) {
                        Some(value) => said.push_str(&self.resolved(value, depth + 1)),
                        None => said.push_str(word),
                    }
                    to
                }
                _ => at + 1,
            };
        }
        said.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The same as it is read.
    pub fn said(&self, entry: &Entry, name: &str) -> Option<String> {
        Some(plain(&self.value(entry, name)?)).filter(|said| !said.is_empty())
    }

    pub fn year(&self, entry: &Entry) -> Option<String> {
        let date = || Some(self.said(entry, "date")?.chars().take_while(char::is_ascii_digit).collect::<String>());
        self.said(entry, "year").or_else(date).filter(|year| !year.is_empty())
    }
}

fn moved(entry: &Entry, by: usize) -> Entry {
    let to = |range: &Range<usize>| range.start + by..range.end + by;
    let fields = entry.fields.iter().map(|field| Field { name: to(&field.name), value: to(&field.value) }).collect();
    Entry { range: to(&entry.range), kind: to(&entry.kind), key: to(&entry.key), fields, ..*entry }
}

/// The persons of a field, each as it is written.
pub fn persons(value: &str) -> Vec<String> {
    let mut found = vec![String::new()];
    let mut depth = 0usize;
    for word in value.split_whitespace() {
        if depth == 0 && word.eq_ignore_ascii_case("and") {
            found.push(String::new());
            continue;
        }
        depth = (depth + word.matches('{').count()).saturating_sub(word.matches('}').count());
        let last = found.last_mut().expect("there is one from the start");
        if !last.is_empty() {
            last.push(' ');
        }
        last.push_str(word);
    }
    found.retain(|person| !person.is_empty());
    found
}

/// What a person is called among others: the name of the family.
pub fn family(person: &str) -> String {
    let is_group = person.starts_with('{') && person.ends_with('}');
    if is_group {
        return plain(person);
    }
    let name = match person.split_once(',') {
        Some((family, _)) => family,
        None => {
            let words: Vec<&str> = person.split(' ').collect();
            // A small word before it, as in "van der Waerden", belongs to it.
            let is_small = |word: &&str| word.starts_with(char::is_lowercase);
            let from = words.iter().skip(1).position(is_small).map_or(words.len() - 1, |at| at + 1);
            return plain(&words[from..].join(" "));
        }
    };
    plain(name)
}

/// The persons of a field in a few words.
pub fn people(value: &str) -> String {
    let persons = persons(value);
    let (named, others): (Vec<_>, Vec<_>) = persons.iter().partition(|person| !person.eq_ignore_ascii_case("others"));
    let named: Vec<String> = named.into_iter().map(|person| family(person)).collect();
    match named.as_slice() {
        [] => String::new(),
        [one] if others.is_empty() => one.clone(),
        [one, two] if others.is_empty() => format!("{one} and {two}"),
        [one, ..] => format!("{one} et al."),
    }
}

/// A combining mark for an accent of TeX.
fn accent(c: char) -> Option<char> {
    Some(match c {
        '`' => '\u{300}',
        '\'' => '\u{301}',
        '^' => '\u{302}',
        '~' => '\u{303}',
        '=' => '\u{304}',
        'u' => '\u{306}',
        '.' => '\u{307}',
        '"' => '\u{308}',
        'r' => '\u{30a}',
        'H' => '\u{30b}',
        'v' => '\u{30c}',
        'd' => '\u{323}',
        'c' => '\u{327}',
        'k' => '\u{328}',
        'b' => '\u{331}',
        _ => return None,
    })
}

fn letter(name: &str) -> Option<&'static str> {
    Some(match name {
        "ss" => "ß",
        "o" => "ø",
        "O" => "Ø",
        "l" => "ł",
        "L" => "Ł",
        "ae" => "æ",
        "AE" => "Æ",
        "oe" => "œ",
        "OE" => "Œ",
        "aa" => "å",
        "AA" => "Å",
        "i" => "i",
        "j" => "j",
        "textendash" => "–",
        "textemdash" => "—",
        "textquoteright" => "’",
        "TeX" => "TeX",
        "LaTeX" => "LaTeX",
        _ => return None,
    })
}

/// TeX as it is read: letters with their accents, without braces and commands. It is
/// for a list and for comparing, never for writing back.
pub fn plain(value: &str) -> String {
    let mut said = String::new();
    let mut rest = value.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '{' | '}' | '$' => {}
            '~' => said.push(' '),
            '-' if rest.peek() == Some(&'-') => {
                while rest.next_if_eq(&'-').is_some() {}
                said.push('–');
            }
            '\\' => {
                let Some(first) = rest.next() else { break };
                let is_word = first.is_ascii_alphabetic();
                let mut name = String::from(first);
                while is_word && let Some(next) = rest.next_if(char::is_ascii_alphabetic) {
                    name.push(next);
                }
                let mark = accent(first).filter(|_| name.len() == 1);
                match (mark, letter(&name)) {
                    (Some(mark), _) => {
                        while rest.next_if(|c| *c == '{' || c.is_whitespace()).is_some() {}
                        // An i or a j below an accent has lost its dot.
                        rest.next_if_eq(&'\\');
                        if let Some(base) = rest.next_if(|c| *c != '}') {
                            said.push(base);
                            said.push(mark);
                        }
                    }
                    (None, Some(letter)) => {
                        said.push_str(letter);
                        rest.next_if(|c| c.is_whitespace());
                    }
                    (None, None) if is_word => _ = rest.next_if(|c| c.is_whitespace()),
                    (None, None) => said.push(first),
                }
            }
            c => said.push(c),
        }
    }
    said.split_whitespace().collect::<Vec<_>>().join(" ").nfc().collect()
}

/// The same for a part of a text, which keeps the blanks at its ends.
pub fn plain_keeping_blanks(value: &str) -> String {
    let blank = |is_so: bool| if is_so { " " } else { "" };
    let (before, after) = (value.starts_with(char::is_whitespace), value.ends_with(char::is_whitespace));
    let said = plain(value);
    if said.is_empty() { blank(before).into() } else { format!("{}{said}{}", blank(before), blank(after)) }
}

/// Whether all commands in a text only stand for letters.
pub fn is_only_letters(value: &str) -> bool {
    value.split('\\').skip(1).all(|rest| {
        let name: String = rest.chars().take_while(char::is_ascii_alphabetic).collect();
        match name.len() {
            0 => rest.starts_with(['`', '\'', '^', '~', '=', '.', '"', '&', '%', '#', '_', '$', '{', '}', ' ']),
            1 => accent(rest.chars().next().unwrap_or(' ')).is_some() || letter(&name).is_some(),
            _ => letter(&name).is_some(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<String> {
        let bib = Bib::of(text);
        bib.shown().map(|entry| bib.key(entry).to_owned()).collect()
    }

    fn said(text: &str, key: &str, field: &str) -> Option<String> {
        let bib = Bib::of(text);
        let entry = bib.shown().find(|entry| bib.key(entry) == key)?;
        bib.said(entry, field)
    }

    #[test]
    fn entries_are_found_however_they_are_set() {
        assert_eq!(keys("@book{a,title={A}} @book{b,title={B}}"), ["a", "b"], "two on a line");
        assert_eq!(keys("@book{\n  below,\n  title={A}}"), ["below"]);
        assert_eq!(keys("@article(gauss,title=\"Arithmetic\",year=1801)"), ["gauss"]);
        assert_eq!(keys("@Book { spaced , title = {A} }\n@misc{bare}"), ["spaced", "bare"]);
        assert_eq!(keys("@string{j = {J}}\n@preamble{\"\\newcommand{\\x}{@}\"}\n@book{a,}"), ["a"]);
        assert_eq!(keys("write to a@b.org\n@book{a,}"), ["a"]);
        // Those of older DOIs have nearly everything in them.
        let doi = "doi:10.1002/(SICI)1097-0312(199607)49:7<637::AID-CPA1>3.0.CO;2-M";
        assert_eq!(
            keys(&format!("@article{{{doi},\n title={{A}}}}\n@misc{{a=b, year=1}} @misc{{a@b,}} @misc(c)")),
            [doi, "a=b", "a@b", "c"]
        );
        assert_eq!(keys("@book{title={No key}}\n@book{title = \"None\"}"), ["title"; 2]);
    }

    #[test]
    fn a_field_is_the_entry_s_own_and_no_nested_one() {
        let text = "@misc{m, note={Wait, title={Trap}}, title={Real}}";
        assert_eq!(said(text, "m", "title").as_deref(), Some("Real"));
        assert_eq!(said("@misc{m,title={One},title={Two}}", "m", "title").as_deref(), Some("One"));
    }

    #[test]
    fn words_and_joints_are_resolved() {
        let text =
            "@string{j = \"Algebra\"}\n@string{k = j # \" now\"}\n@article{A,title=J # { II}, journal=k, month=jan}";
        assert_eq!(said(text, "A", "title").as_deref(), Some("Algebra II"));
        assert_eq!(said(text, "A", "journal").as_deref(), Some("Algebra now"));
        assert_eq!(said(text, "A", "month").as_deref(), Some("jan"));
        // One that stands for itself ends.
        assert_eq!(said("@string{a = a}@misc{m,title=a}", "m", "title").as_deref(), Some("a"));
    }

    #[test]
    fn an_entry_that_is_not_finished_leaves_the_others_alone() {
        let bib = Bib::of("@book{a,title={First}}\n@misc{b,title={Open\n@book{c,title={Third}}\n");
        let found: Vec<_> = bib.shown().map(|entry| (bib.key(entry), entry.is_whole)).collect();
        assert_eq!(found, [("a", true), ("b", false), ("c", true)]);
        assert_eq!(&bib.text[bib.entries[1].range.clone()], "@misc{b,title={Open");
        assert_eq!(keys("@book{a,title={First}}\n@misc{b,title=}\n@book{c,title={Third}}"), ["a", "b", "c"]);
        // A value is missing and the next field is there.
        assert_eq!(said("@misc{b, title=\n author={Gauss}}", "b", "author").as_deref(), Some("Gauss"));
        assert_eq!(said("@misc{b, title author={Gauss}}", "b", "author").as_deref(), Some("Gauss"));
    }

    #[test]
    fn what_is_in_a_comment_is_not_offered_but_its_key_is_taken() {
        let text =
            "@comment{\n@book{ghost, title={Not a record}}\n}\n@article{ok,title={Real}}\n% @book{no,title={H}}\n";
        let bib = Bib::of(text);
        assert_eq!(keys(text), ["ok"]);
        assert!(bib.is_taken("ghost") && bib.is_taken("no") && bib.is_taken("OK") && !bib.is_taken("new"));
        assert_eq!(bib.key(&bib.entries[0]), "ghost");
        assert_eq!(keys("@comment{ not closed\n@book{a,}\n"), ["a"]);
        assert_eq!(keys("@misc{a,url={x%20y}} @misc{b,}"), ["a", "b"]);
    }

    #[test]
    fn tex_is_read_as_letters() {
        assert_eq!(
            plain("Erd{\\H{o}}s and Poincar\\'e, \\\"{U}ber {\\ss} \\v{C}ech"),
            "Erdős and Poincaré, Über ß Čech"
        );
        assert_eq!(plain("Equilibrium points in {$n$}-person games"), "Equilibrium points in n-person games");
        assert_eq!(plain("pp. 1--2, \\emph{Gauss} \\& Co~X \\'{\\i}"), "pp. 1–2, Gauss & Co X í");
        assert_eq!(plain("The {\\TeX}book \\"), "The TeXbook");
    }

    #[test]
    fn persons_are_told_apart() {
        assert_eq!(people("Nash, Jr., John F."), "Nash");
        assert_eq!(people("Carl Friedrich Gauss and Euler, Leonhard"), "Gauss and Euler");
        assert_eq!(people("Vaswani, Ashish and Shazeer, Noam and others"), "Vaswani et al.");
        assert_eq!(people("B. L. van der Waerden"), "van der Waerden");
        assert_eq!(people("{Barnes and Noble}"), "Barnes and Noble");
        assert_eq!(people(""), "");
    }

    /// From the retired application.
    #[test]
    fn nothing_that_is_typed_breaks_it() {
        let texts = [
            "",
            "@",
            "@{",
            "@a",
            "@a{",
            "@a{k",
            "@a{k,",
            "@a{k, t",
            "@a{k, t=",
            "@a{k, t={",
            "@a{k, t=\"",
            "@a(k, t=x)",
            "@string(",
            "@comment{",
            "@comment(",
            "@a{k, t = a # }",
            "@é{k}",
            "@a{é, t={é}}",
            "@a{k, t={\\",
            "@a{k,@b{l,",
        ];
        texts.iter().for_each(|text| {
            let bib = Bib::of(text);
            bib.entries.iter().for_each(|entry| _ = bib.said(entry, "t"));
        });
        let sample = "@string{j={J}}\n@article{é, title={A {B} \\'e}, year = 1999 # j}\n@book(b, title=\"x{\"}y\")";
        for (at, _) in sample.char_indices() {
            Bib::of(&sample[..at]);
            Bib::of(&sample[at..]);
        }
        let parts = ["@", "article", "{", "}", "(", ")", ",", "=", "\"", "#", "key", " ", "\n", "é", "title", "\\"];
        let mut state = 7usize;
        for _ in 0..200 {
            let mut text = String::new();
            for _ in 0..200 {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                text.push_str(parts[(state >> 33) % parts.len()]);
            }
            let bib = Bib::of(&text);
            bib.entries.iter().for_each(|entry| _ = bib.said(entry, "title"));
        }
        let long = std::time::Instant::now();
        Bib::of(&"@a{k, t={".repeat(20_000));
        Bib::of(&"@a{".repeat(20_000));
        assert!(long.elapsed().as_secs() < 5, "{:?}", long.elapsed());
    }
}
