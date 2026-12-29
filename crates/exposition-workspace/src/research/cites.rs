//! Where a source in LaTeX cites, and which files it reads.
//!
//! This needs neither a build nor TexLab, and it expands no macro. Of a command that a
//! paper makes itself, `\mycite` say, the name is taken for what it seems to be. A key
//! or a path that a macro makes is left alone.

use std::ops::Range;

use crate::tex::syntax::{self, Naming};

/// One command that cites, or a reference in Typst.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Citation {
    /// From its backslash to its last brace.
    pub range: Range<usize>,
    pub keys: Vec<Range<usize>>,
}

impl Citation {
    /// The key that an offset is in. Right after its last letter still counts.
    pub fn key_at(&self, offset: usize) -> Option<Range<usize>> {
        self.keys.iter().find(|key| key.start <= offset && offset <= key.end).cloned()
    }
}

/// A file that a source reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    Source(String),
    /// A source below a folder that is named with it.
    From(String, String),
    Bibliography(String),
}

/// Commands that have `cite` in their names and no keys in their braces.
const NO_KEYS: [&str; 6] =
    ["citetext", "DeclareCiteCommand", "DeclareMultiCiteCommand", "AtEveryCite", "AtNextCite", "bibcite"];

/// The commands in a text with what follows them, without comments and what is printed
/// as it is.
pub(super) fn commands(text: &str) -> Vec<(&str, Range<usize>)> {
    let printed = syntax::verbatim(text);
    let mut printed = printed.iter().peekable();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(begin) = text[at..].find(['\\', '%']).map(|found| at + found) {
        while printed.next_if(|range| range.end <= begin).is_some() {}
        if let Some(range) = printed.peek().filter(|range| range.contains(&begin)) {
            at = range.end;
            continue;
        }
        if text.as_bytes()[begin] == b'%' {
            at = line_end(text, begin);
            continue;
        }
        let end = begin + 1 + syntax::letters(&text[begin + 1..]);
        if end == begin + 1 {
            at = end + text[end..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        let name = &text[begin + 1..end];
        at = end;
        if name == "verb" {
            let line = &text[..line_end(text, end)];
            at = syntax::verb(line, end).unwrap_or(end);
            continue;
        }
        found.push((name, begin..end));
    }
    found
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |end| at + end)
}

/// Past blanks and comments. An empty line ends a command.
fn gap(text: &str, mut at: usize) -> usize {
    let mut lines = 0;
    while let Some(c) = text[at..].chars().next() {
        match c {
            '\n' if lines == 1 => return at,
            '\n' => lines += 1,
            // The end of its line goes with a comment.
            '%' => {
                at = (line_end(text, at) + 1).min(text.len());
                continue;
            }
            c if c.is_whitespace() => {}
            _ => return at,
        }
        at += c.len_utf8();
    }
    at
}

/// The contents of a group that opens at `at`, if it is closed in its paragraph.
fn group(text: &str, at: usize, close: char) -> Option<Range<usize>> {
    let mut depth = 0usize;
    let mut inside = text[at + 1..].char_indices().map(|(i, c)| (at + 1 + i, c)).peekable();
    while let Some((i, c)) = inside.next() {
        match c {
            '\\' => _ = inside.next(),
            '%' => while inside.next_if(|(_, c)| *c != '\n').is_some() {},
            '\n' if text[i + 1..].trim_start_matches([' ', '\t', '\r']).starts_with('\n') => return None,
            c if c == close && depth == 0 => return Some(at + 1..i),
            '{' => depth += 1,
            '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

/// The braces that follow a command, past a star and what is optional.
fn braces(text: &str, after: usize, has_parentheses: bool) -> Option<Range<usize>> {
    let mut at = gap(text, after);
    at = gap(text, at + usize::from(text[at..].starts_with('*')));
    loop {
        let close = match text[at..].chars().next()? {
            '[' => ']',
            '(' if has_parentheses => ')',
            '{' => return group(text, at, '}'),
            _ => return None,
        };
        at = gap(text, group(text, at, close)?.end + 1);
    }
}

/// The names in braces, set apart by commas.
fn listed(text: &str, inside: Range<usize>) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut key: Option<Range<usize>> = None;
    let mut letters = text[inside.clone()].char_indices().map(|(i, c)| (inside.start + i, c)).peekable();
    while let Some((i, c)) = letters.next() {
        match c {
            '%' => while letters.next_if(|(_, c)| *c != '\n').is_some() {},
            ',' => found.extend(key.take()),
            c if c.is_whitespace() => {}
            c => key = Some(key.map_or(i, |key| key.start)..i + c.len_utf8()),
        }
    }
    found.extend(key);
    // What a macro makes is not known.
    found.retain(|key| !text[key.clone()].contains(['\\', '#', '{', '}', '%']) && &text[key.clone()] != "*");
    found
}

/// The braces of a citation, with the keys that are in it already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub inside: Range<usize>,
    pub keys: Vec<Range<usize>>,
    /// Its brace is not closed yet.
    pub is_open: bool,
}

/// The braces of the citation that an offset is in. If it is not in the braces but in
/// what belongs to the command, they are the last ones.
pub fn group_at(text: &str, at: usize) -> Option<Group> {
    let is_it = |name: &str| syntax::naming(name) == Some(Naming::Citation) && !NO_KEYS.contains(&name);
    for (name, range) in commands(text).into_iter().filter(|(name, range)| is_it(name) && range.start < at) {
        let has_more = name.to_ascii_lowercase().ends_with("cites");
        let (mut end, mut found) = (range.end, None);
        while let Some(inside) = braces(text, end, has_more) {
            end = inside.end + 1;
            let is_there = at <= inside.end;
            found = Some(Group { keys: listed(text, inside.clone()), inside, is_open: false });
            if !has_more || is_there {
                break;
            }
        }
        if found.is_some() && at < end {
            return found;
        }
        if found.is_none()
            && let Some(inside) = open_braces(text, range.end, at)
        {
            return Some(Group { keys: listed(text, inside.clone()), inside, is_open: true });
        }
    }
    None
}

/// What is between a brace that is not closed in its paragraph and an offset.
fn open_braces(text: &str, after: usize, at: usize) -> Option<Range<usize>> {
    let mut from = gap(text, after);
    from = gap(text, from + usize::from(text[from..].starts_with('*')));
    while text[from..].starts_with('[') {
        from = gap(text, group(text, from, ']')?.end + 1);
    }
    let is_there = text[from..].starts_with('{') && from < at && !text[from + 1..at].contains(['\\', '{', '\n']);
    is_there.then_some(from + 1..at)
}

/// Everything that cites in a text, in its order.
pub fn citations(text: &str) -> Vec<Citation> {
    let mut found = Vec::new();
    for (name, range) in commands(text) {
        if syntax::naming(name) != Some(Naming::Citation) || NO_KEYS.contains(&name) {
            continue;
        }
        // `\cites[1]{a}[2]{b}` has several.
        let has_more = name.to_ascii_lowercase().ends_with("cites");
        let mut citation = Citation { range, keys: Vec::new() };
        while let Some(inside) = braces(text, citation.range.end, has_more) {
            citation.range.end = inside.end + 1;
            citation.keys.extend(listed(text, inside));
            if !has_more {
                break;
            }
        }
        if !citation.keys.is_empty() {
            found.push(citation);
        }
    }
    found
}

/// The commands that name a bibliography.
const BOOKS: [&str; 5] = ["bibliography", "nobibliography", "addbibresource", "addglobalbib", "addsectionbib"];

/// Whether a text names a bibliography in a way that is not followed here: with a macro, or
/// one from the network.
pub fn has_unknown_book(text: &str) -> bool {
    commands(text).into_iter().filter(|(name, _)| BOOKS.contains(name)).any(|(_, range)| {
        let Some(inside) = braces(text, range.end, false) else { return false };
        let named = listed(text, inside.clone()).len();
        let count = text[inside.clone()].split(',').filter(|name| !name.trim().is_empty()).count();
        named < count || text[range.end..inside.start].contains("location=remote")
    })
}

/// Whether a text reads a source by a name that is not followed here, since a macro makes
/// it.
pub fn has_unknown_source(text: &str) -> bool {
    // Behind the braces, and whether all in them can be read.
    let group = |after: usize| {
        let inside = braces(text, after, false)?;
        let is_known = text[inside.clone()].trim().is_empty() || !listed(text, inside.clone()).is_empty();
        Some((inside.end + 1, is_known))
    };
    commands(text).into_iter().any(|(name, range)| match name {
        "input" | "include" | "subfile" | "subfileinclude" => match group(range.end) {
            Some((_, is_known)) => !is_known,
            None => text[gap(text, range.end)..].starts_with('\\') && !is_let(&text[..range.start]),
        },
        "import" | "subimport" | "includefrom" | "inputfrom" | "subincludefrom" | "subinputfrom" => {
            let Some((end, folder)) = group(range.end) else { return false };
            !folder || group(end).is_some_and(|(_, file)| !file)
        }
        _ => false,
    })
}

/// Whether a command that comes next only gets another name.
fn is_let(before: &str) -> bool {
    let before = before.trim_end().trim_end_matches('=').trim_end();
    let name = before.rfind('\\').map(|at| before[..at].trim_end());
    before.ends_with("\\let") || name.is_some_and(|before| before.ends_with("\\let"))
}

/// Behind the command that loads a package, if a text has one.
pub fn loads(text: &str, package: &str) -> Option<usize> {
    let mut loading = commands(text).into_iter().filter(|(name, _)| matches!(*name, "usepackage" | "RequirePackage"));
    loading.find_map(|(_, range)| {
        let inside = braces(text, range.end, false)?;
        let is_it = listed(text, inside.clone()).into_iter().any(|name| &text[name] == package);
        is_it.then_some(inside.end + 1)
    })
}

/// What a text reads, in its order. The endings may be missing.
pub fn reads(text: &str) -> Vec<Read> {
    let mut found = Vec::new();
    for (name, range) in commands(text) {
        let names = |after: usize| {
            let inside = braces(text, after, false)?;
            let names = listed(text, inside.clone()).into_iter().map(|name| text[name].trim_matches('"').to_owned());
            Some((names.collect::<Vec<_>>(), inside.end + 1))
        };
        match name {
            "input" | "include" | "subfile" | "subfileinclude" => {
                // TeX itself reads a name without braces up to the next blank.
                let bare = || {
                    let at = gap(text, range.end);
                    let name = text[at..].split([' ', '\n', '\r', '\t', '%', '\\', '{', '}']).next()?;
                    (name.len() > 1 && at > range.end).then(|| vec![name.to_owned()])
                };
                let named = names(range.end).map(|(names, _)| names).or_else(bare).unwrap_or_default();
                found.extend(named.into_iter().map(Read::Source));
            }
            "import" | "subimport" | "includefrom" | "inputfrom" | "subincludefrom" | "subinputfrom" => {
                let Some((folder, end)) = names(range.end) else { continue };
                let Some((file, _)) = names(end) else { continue };
                if let (Some(folder), Some(file)) = (folder.into_iter().next(), file.into_iter().next()) {
                    found.push(Read::From(folder, file));
                }
            }
            name if BOOKS.contains(&name) => {
                let Some((names, end)) = names(range.end) else { continue };
                // One from the network is not on this computer.
                if !text[range.end..end].contains("location=remote") {
                    found.extend(names.into_iter().map(Read::Bibliography));
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<Vec<&str>> {
        let keys = |one: Citation| one.keys.into_iter().map(|key| &text[key]).collect();
        citations(text).into_iter().map(keys).collect()
    }

    #[test]
    fn every_way_to_cite_has_its_keys() {
        assert_eq!(keys("By~\\cite{gauss} and \\citep[see][p.~2]{nash, vonN}."), [vec!["gauss"], vec!["nash", "vonN"]]);
        assert_eq!(keys("\\Textcite*{a} \\autocite [Thm. {\\rm 2]}] {b}"), [["a"], ["b"]]);
        assert_eq!(keys("\\parencites(see)()[1]{a}[2]{b,c} {d}"), [["a", "b", "c", "d"]]);
        assert_eq!(keys("\\cite{one,% \\cite{no}\n  two\n}"), [["one", "two"]]);
        assert_eq!(keys("\\citefield{a}{title}"), [["a"]]);
        let text = "\\cite{a, b}";
        let one = &citations(text)[0];
        assert_eq!((one.range.clone(), one.key_at(9), one.key_at(7)), (0..text.len(), Some(9..10), Some(6..7)));
    }

    #[test]
    fn what_does_not_cite_is_left_alone() {
        for text in [
            "% \\cite{a}",
            "\\begin{verbatim}\n\\cite{a}\n\\end{verbatim}",
            "\\verb|\\cite{a}|",
            "\\newcommand{\\see}[1]{\\cite{#1}}",
            "\\nocite{*}",
            "\\citetext{see}",
            "\\\\cite{a}",
            "\\cite{a\n\nnext}",
            "\\cite",
            "\\cite[",
            "\\citestyle{plain}",
        ] {
            assert_eq!(keys(text), Vec::<Vec<&str>>::new(), "{text}");
        }
        assert_eq!(keys("50\\% \\cite{a}"), [["a"]]);
    }

    #[test]
    fn a_bibliography_that_is_not_followed_is_noticed() {
        for text in ["\\bibliography{\\refs}", "\\bibliography{a,\\b}", "\\addbibresource[location=remote]{http://a}"] {
            assert!(has_unknown_book(text), "{text}");
        }
        assert!(!has_unknown_book("\\bibliography{a, b}\n% \\bibliography{\\c}"));
        let text = "\\usepackage{amsmath,\n biblatex}";
        assert_eq!((loads(text, "biblatex"), loads(text, "natbib")), (Some(text.len()), None));
    }

    #[test]
    fn the_files_of_a_text_are_read_by_name() {
        let text = "\\input{a}\n\\include{parts/b}\\input c.tex\n\\import{../x/}{d}% \\input{no}\n\\bibliography{one,two}\n\\addbibresource[label=x]{three.bib}\n\\addbibresource[location=remote]{http://a}\n\\input{\\jobname}";
        let source = |name: &str| Read::Source(name.into());
        let book = |name: &str| Read::Bibliography(name.into());
        let from = Read::From("../x/".into(), "d".into());
        let expected =
            [source("a"), source("parts/b"), source("c.tex"), from, book("one"), book("two"), book("three.bib")];
        assert_eq!(reads(text), expected);
    }
}
