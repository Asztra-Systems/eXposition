//! One new entry for a bibliography, and where it goes.
//!
//! It is put behind everything that is there. Nothing else in the file is touched, and
//! nothing is taken apart and written again.

use std::fmt::{self, Display};

use std::ops::Range;

use super::bib::{Bib, plain};
use super::cites::{self, Read};
use super::placing::Placing;
use crate::project::Kind;

/// An entry that is still to be looked at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub kind: String,
    pub key: String,
    /// The names and the values as they are written between the braces.
    pub fields: Vec<(String, String)>,
}

impl Draft {
    /// A field without anything in it is left out.
    pub fn new(kind: &str, key: &str, fields: Vec<(&str, String)>) -> Self {
        let fields = fields.into_iter().filter(|(_, value)| !value.is_empty());
        let fields = fields.map(|(name, value)| (name.to_owned(), value)).collect();
        Self { kind: kind.into(), key: key.into(), fields }
    }

    pub fn written(&self) -> String {
        let widest = self.fields.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
        let field = |(name, value): &(String, String)| format!("  {name:widest$} = {{{value}}}");
        let fields = self.fields.iter().map(field).collect::<Vec<_>>().join(",\n");
        format!("@{}{{{},\n{fields}\n}}", self.kind, self.key)
    }
}

/// Why something cannot be added as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flaw {
    NoEntry,
    Several,
    Unfinished,
    /// The key has a letter that some program does not take.
    Key,
    /// It has a key and says nothing.
    Empty,
    /// The bibliography ends in the middle of something.
    OpenEnd,
}

impl Display for Flaw {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::NoEntry => "This is not an entry. It begins with @ and what it is, such as @article{key, …}.",
            Self::Several => "Only one entry can be added at a time.",
            Self::Unfinished => "A brace is missing, or one too many.",
            Self::Key => "The key may have letters, digits and - _ : . + / in it.",
            Self::Empty => "Nothing is written in this entry yet.",
            Self::OpenEnd => "The bibliography ends in something that is not closed. Close it first.",
        })
    }
}

/// Whether LaTeX, Biber and Typst all take a key.
pub fn is_key(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.' | '+' | '/'))
}

/// The key of a text that is one whole entry and nothing else.
pub fn check(text: &str) -> Result<String, Flaw> {
    let text = text.trim();
    let bib = Bib::of(text);
    let entry = match bib.entries.as_slice() {
        [] => return Err(Flaw::NoEntry),
        [entry] => entry,
        _ => return Err(Flaw::Several),
    };
    if entry.is_aside || entry.range.start != 0 {
        return Err(Flaw::NoEntry);
    }
    if !entry.is_whole || entry.range.end != text.len() || !is_even(text) {
        return Err(Flaw::Unfinished);
    }
    let key = bib.key(entry);
    // A blank would end the key for one program and belong to it for another.
    if !text[entry.key.end..].trim_start().starts_with([',', '}', ')']) {
        return Err(Flaw::Key);
    }
    if !is_key(key) {
        return Err(Flaw::Key);
    }
    let is_empty = entry.fields.iter().all(|field| plain(&text[field.value.clone()]).trim().is_empty());
    if is_empty { Err(Flaw::Empty) } else { Ok(key.to_owned()) }
}

/// Whether its braces go in pairs, those that are printed included. BibTeX counts all.
fn is_even(text: &str) -> bool {
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' if depth == 0 => return false,
            '}' => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

/// What is put where in a bibliography.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Addition {
    pub at: usize,
    pub text: String,
}

/// Put an entry behind all others. It is made sure that every other entry stays what it
/// was, and that the new one is read as what it is.
pub fn addition(book: &str, entry: &str) -> Result<Addition, Flaw> {
    let key = check(entry)?;
    let end = if book.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = entry.trim().lines().collect();
    let tail = book.trim_end_matches([' ', '\t']);
    let apart = match () {
        () if book.trim_start_matches('\u{feff}').trim().is_empty() => "",
        () if tail.ends_with("\n\n") || tail.ends_with("\n\r\n") => "",
        () if tail.ends_with('\n') => end,
        () => &end.repeat(2),
    };
    let text = format!("{apart}{}{end}", lines.join(end));
    let (before, after) = (Bib::of(book), Bib::of(&format!("{book}{text}")));
    let is_whole = after.entries.len() == before.entries.len() + 1
        && after
            .entries
            .iter()
            .zip(&before.entries)
            .all(|(now, was)| now.key == was.key && now.is_whole == was.is_whole)
        && after.entries.last().is_some_and(|last| last.is_whole && !last.is_aside && after.key(last) == key)
        && !before.is_open;
    if is_whole { Ok(Addition { at: book.len(), text }) } else { Err(Flaw::OpenEnd) }
}

/// The styles that came with BibTeX and those like them, which leave out where a preprint
/// is. With them it has to be said in a note.
const WITHOUT_PREPRINTS: [&str; 10] =
    ["plain", "abbrv", "alpha", "unsrt", "amsplain", "amsalpha", "siam", "acm", "ieeetr", "apalike"];

/// Whether a main document prints its references in a style that leaves out the number of
/// a preprint.
pub fn leaves_out_preprints(text: &str) -> bool {
    let is_one = |end: usize| WITHOUT_PREPRINTS.iter().any(|style| names(text, end, style));
    cites::commands(text).iter().any(|(command, range)| *command == "bibliographystyle" && is_one(range.end))
}

/// Why a paper that has a bibliography is given no other one.
pub const UNKNOWN: &str = "This paper names its bibliography in a way that is not followed here, as with a macro or \
    an address. Add the entry to that file by hand, or name a .bib file in the paper.";

/// How a paper is told of a bibliography that it does not have yet: what is written into
/// its main document, or why that is not known.
///
/// `has_biblatex` is for a package that another file of the paper loads.
pub fn declaration(kind: Kind, text: &str, name: &str, has_biblatex: bool) -> Result<Vec<Placing>, &'static str> {
    if kind == Kind::Typst {
        let apart = match () {
            () if text.is_empty() || text.ends_with("\n\n") => "",
            () if text.ends_with('\n') => "\n",
            () => "\n\n",
        };
        let line = format!("{apart}#bibliography(\"{name}\")\n");
        return Ok(vec![Placing { range: text.len()..text.len(), text: line }]);
    }
    let commands = cites::commands(text);
    let find = |wanted: &str| commands.iter().any(|(command, _)| *command == wanted);
    let has = |wanted: &str, name: &str| {
        let is_it = |(command, found): &&(&str, Range<usize>)| *command == wanted && names(text, found.end, name);
        commands.iter().find(is_it).map(|(_, found)| found)
    };
    if has("begin", "thebibliography").is_some() {
        return Err("This paper has its references in itself, in thebibliography. An entry is added there by hand.");
    }
    let Some(end) = has("end", "document") else {
        return Err("The main document has no \\end{document}, so it is not known where its bibliography goes.");
    };
    let line_of = |at: usize| text[..at].rfind('\n').map_or(0, |end| end + 1);
    let at = |at: usize, text: String| Placing { range: at..at, text };
    // Before the end, on a line of its own.
    let close = if text[line_of(end.start)..end.start].trim().is_empty() { line_of(end.start) } else { end.start };
    let end_of_line = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if cites::has_unknown_book(text) || cites::reads(text).iter().any(|read| matches!(read, Read::Bibliography(_))) {
        return Err(UNKNOWN);
    }
    let package = cites::loads(text, "biblatex");
    if package.is_none() && !has_biblatex && !find("printbibliography") {
        let style = if find("bibliographystyle") {
            String::new()
        } else {
            format!("\\bibliographystyle{{plain}}{end_of_line}")
        };
        let stem = name.strip_suffix(".bib").unwrap_or(name);
        return Ok(vec![at(close, format!("{style}\\bibliography{{{stem}}}{end_of_line}"))]);
    }
    // On a line of its own behind the package, or at the end of what is before the text.
    let behind = match (package, has("begin", "document")) {
        (Some(package), _) => text[package..].find('\n').map_or(text.len(), |end| package + end + 1),
        (None, Some(begin)) => line_of(begin.start),
        (None, None) => {
            return Err("The main document has no \\begin{document}, so it is not known where its bibliography goes.");
        }
    };
    let mut placings = vec![at(behind, format!("\\addbibresource{{{name}}}{end_of_line}"))];
    if !find("printbibliography") {
        placings.push(at(close, format!("\\printbibliography{end_of_line}")));
    }
    Ok(placings)
}

/// Whether a name is in the braces after a command.
fn names(text: &str, end: usize, name: &str) -> bool {
    let mut rest = text[end..].trim_start();
    if let Some(options) = rest.strip_prefix('[') {
        rest = options.split_once(']').map_or("", |(_, rest)| rest).trim_start();
    }
    let inside = rest.strip_prefix('{').and_then(|rest| rest.split_once('}')).map_or("", |(inside, _)| inside);
    inside.split(',').any(|part| part.trim() == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        Draft::new(
            "article",
            "nash1950",
            vec![("author", "Nash, Jr., John F.".into()), ("title", "Points".into()), ("note", String::new())],
        )
    }

    fn added(book: &str) -> String {
        let addition = addition(book, &draft().written()).unwrap();
        assert_eq!(addition.at, book.len());
        format!("{book}{}", addition.text)
    }

    const WRITTEN: &str = "@article{nash1950,\n  author = {Nash, Jr., John F.},\n  title  = {Points}\n}";

    #[test]
    fn an_entry_goes_behind_what_is_there_and_changes_nothing_of_it() {
        assert_eq!(draft().written(), WRITTEN);
        assert_eq!(added(""), format!("{WRITTEN}\n"));
        assert_eq!(added("@book{a,}"), format!("@book{{a,}}\n\n{WRITTEN}\n"));
        assert_eq!(
            added("% mine\n@string{j = {J}}\n@book{a,\n}\n"),
            format!("% mine\n@string{{j = {{J}}}}\n@book{{a,\n}}\n\n{WRITTEN}\n")
        );
        assert_eq!(added("@book{a,}\n\n"), format!("@book{{a,}}\n\n{WRITTEN}\n"));
        let windows = added("@book{a,}\r\n");
        assert_eq!(windows, format!("@book{{a,}}\r\n\r\n{}\r\n", WRITTEN.replace('\n', "\r\n")));
    }

    #[test]
    fn a_file_that_ends_in_the_middle_of_something_gets_nothing() {
        for book in ["@book{a,title={Open\n", "@book{a,}\n@misc{b,title={x}", "@string{j = {open\n"] {
            assert_eq!(addition(book, WRITTEN), Err(Flaw::OpenEnd), "{book}");
        }
    }

    #[test]
    fn only_one_whole_entry_with_a_good_key_is_taken() {
        assert_eq!(check(&format!("\n{WRITTEN}\n")).as_deref(), Ok("nash1950"));
        assert_eq!(check("@article{key,\n  author = {},\n  title = {}\n}"), Err(Flaw::Empty));
        assert_eq!(check("Nash 1950"), Err(Flaw::NoEntry));
        assert_eq!(check("see @book{a,}"), Err(Flaw::NoEntry));
        assert_eq!(check("@book{a,}\n@book{b,}"), Err(Flaw::Several));
        assert_eq!(check("@book{a,title={x}"), Err(Flaw::Unfinished));
        assert_eq!(check("@book{a,title={x}}}"), Err(Flaw::Unfinished));
        assert_eq!(check("@book{a,title={x \\{ y}}"), Err(Flaw::Unfinished));
        assert_eq!(check("@book{a b,title={x}}"), Err(Flaw::Key));
        assert_eq!(check("@string{a = {x}}"), Err(Flaw::NoEntry));
    }

    #[test]
    fn a_style_that_leaves_out_preprints_is_known() {
        assert!(leaves_out_preprints("\\bibliographystyle{amsplain}"));
        assert!(!leaves_out_preprints("\\bibliographystyle{plainnat}"));
        assert!(!leaves_out_preprints("% \\bibliographystyle{plain}"));
    }

    #[test]
    fn a_paper_without_a_bibliography_is_told_of_its_first() {
        let told = |kind, text: &str| {
            let mut after = text.to_owned();
            for placing in declaration(kind, text, "references.bib", false)?.iter().rev() {
                after.replace_range(placing.range.clone(), &placing.text);
            }
            Ok::<_, &str>(after)
        };
        assert_eq!(
            told(Kind::Tex, "% \\end{document}\n\\begin{document}\nHi\n\\end{document}\n").as_deref(),
            Ok(
                "% \\end{document}\n\\begin{document}\nHi\n\\bibliographystyle{plain}\n\\bibliography{references}\n\\end{document}\n"
            )
        );
        assert_eq!(
            told(Kind::Tex, "\\usepackage[backend=biber]{biblatex}\n\\begin{document}\n\\end{document}").as_deref(),
            Ok(
                "\\usepackage[backend=biber]{biblatex}\n\\addbibresource{references.bib}\n\\begin{document}\n\\printbibliography\n\\end{document}"
            )
        );
        assert_eq!(told(Kind::Typst, "= Hi").as_deref(), Ok("= Hi\n\n#bibliography(\"references.bib\")\n"));
        assert!(told(Kind::Tex, "no end").is_err());
        assert!(told(Kind::Tex, "\\begin{thebibliography}{9}\\end{thebibliography}\\end{document}").is_err());
    }

    #[test]
    fn a_bibliography_is_named_where_its_package_can_take_it() {
        let told = |text: &str, has_biblatex| {
            let mut after = text.to_owned();
            for placing in declaration(Kind::Tex, text, "r.bib", has_biblatex)?.iter().rev() {
                after.replace_range(placing.range.clone(), &placing.text);
            }
            Ok::<_, &str>(after)
        };
        let body = "\\begin{document}\n\\printbibliography\n\\end{document}";
        let package = "\\usepackage[\n  backend=biber,\n  style=alphabetic\n]{biblatex}\n";
        assert_eq!(told(&format!("{package}{body}"), true), Ok(format!("{package}\\addbibresource{{r.bib}}\n{body}")));
        // Another file loads it, and what prints the list tells the same.
        let elsewhere = format!("\\input{{preamble}}\n{body}");
        for has_biblatex in [true, false] {
            let expected = Ok(format!("\\input{{preamble}}\n\\addbibresource{{r.bib}}\n{body}"));
            assert_eq!(told(&elsewhere, has_biblatex), expected);
        }
        // It has one already that is not known here.
        for book in ["\\bibliography{\\refs}", "\\bibliography{gone}", "\\addbibresource{\\refs}"] {
            assert_eq!(told(&format!("\\begin{{document}}\n{book}\n\\end{{document}}"), false), Err(UNKNOWN), "{book}");
        }
    }
}
