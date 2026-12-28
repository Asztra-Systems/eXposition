//! Finding text in the sources of a project, and what takes its place.
//!
//! What is looked for is text as it stands, unless a pattern is asked for: a
//! backslash is a backslash, as LaTeX needs it. In a pattern a `$` can be the
//! end of a line, but in what replaces it a `$` is a dollar sign unless a
//! group is meant, since that is what mathematics is full of.

use std::ops::Range;
use std::path::Path;

use regex::{Regex, RegexBuilder};

use crate::files;
use crate::project::{self, Kind};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub text: String,
    pub is_case_sensitive: bool,
    pub is_whole_word: bool,
    pub is_pattern: bool,
}

#[derive(Clone, Debug)]
pub struct Search {
    regex: Regex,
    is_whole_word: bool,
    is_pattern: bool,
}

/// A piece of what replaces a match.
#[derive(Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    Group(usize),
}

fn is_word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// Whether no word goes on past either end.
fn is_whole(text: &str, range: &Range<usize>) -> bool {
    let (before, after) = (text[..range.start].chars().next_back(), text[range.end..].chars().next());
    let found = &text[range.clone()];
    !(is_word(before) && is_word(found.chars().next()) || is_word(after) && is_word(found.chars().next_back()))
}

/// Whether a place is between the two characters of one line ending.
fn splits_ending(text: &str, at: usize) -> bool {
    text[..at].ends_with('\r') && text[at..].starts_with('\n')
}

impl Search {
    /// What to look for. `None` when that is nothing, and the reason when it is
    /// no pattern.
    pub fn of(wanted: &Wanted) -> Result<Option<Self>, String> {
        if wanted.text.is_empty() {
            return Ok(None);
        }
        let source = if wanted.is_pattern { wanted.text.clone() } else { regex::escape(&wanted.text) };
        let regex = RegexBuilder::new(&source)
            .case_insensitive(!wanted.is_case_sensitive)
            .multi_line(true)
            .crlf(true)
            .build()
            .map_err(|error| {
                let said = error.to_string();
                let last = said.lines().last().unwrap_or_default().trim_start_matches("error: ").to_owned();
                format!("Not a pattern: {last}")
            })?;
        Ok(Some(Self { regex, is_whole_word: wanted.is_whole_word, is_pattern: wanted.is_pattern }))
    }

    /// Every match in order. They do not overlap, and one may be empty.
    pub fn matches<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        self.regex.find_iter(text).map(|found| found.range()).filter(move |range| {
            (!self.is_whole_word || is_whole(text, range))
                && !splits_ending(text, range.start)
                && !splits_ending(text, range.end)
        })
    }

    /// Read what matches are to be replaced with. Outside a pattern that is the
    /// text itself. In one, `$1` and `${name}` are groups, and `\$` is a dollar
    /// sign.
    fn pieces(&self, with: &str) -> Result<Vec<Piece>, String> {
        if !self.is_pattern {
            return Ok(vec![Piece::Text(with.to_owned())]);
        }
        let (mut pieces, mut text, mut rest) = (Vec::new(), String::new(), with);
        while let Some(c) = rest.chars().next() {
            if let Some(after) = rest.strip_prefix("\\$") {
                text.push('$');
                rest = after;
                continue;
            }
            match self.group(rest)? {
                Some((group, length)) => {
                    pieces.push(Piece::Text(std::mem::take(&mut text)));
                    pieces.push(Piece::Group(group));
                    rest = &rest[length..];
                }
                None => {
                    text.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
        pieces.push(Piece::Text(text));
        Ok(pieces)
    }

    /// The group that `rest` begins with, and how long that is.
    fn group(&self, rest: &str) -> Result<Option<(usize, usize)>, String> {
        let Some(after) = rest.strip_prefix('$') else { return Ok(None) };
        let (name, length) = match after.strip_prefix('{').and_then(|inner| inner.split_once('}')) {
            Some((name, _)) => (name, name.len() + 3),
            None => {
                let digits = after.bytes().take_while(u8::is_ascii_digit).count();
                (&after[..digits], digits + 1)
            }
        };
        if let Some(group) = self.regex.capture_names().position(|known| known == Some(name)) {
            return Ok(Some((group, length)));
        }
        match name.parse::<usize>() {
            Ok(group) if group < self.regex.captures_len() => Ok(Some((group, length))),
            Ok(_) => Err(format!("The pattern has no group {name}.")),
            Err(_) => Ok(None),
        }
    }

    /// The edits that replace these matches of the text.
    pub fn replacements(
        &self,
        text: &str,
        matches: impl IntoIterator<Item = Range<usize>>,
        with: &str,
    ) -> Result<Vec<(Range<usize>, String)>, String> {
        let pieces = self.pieces(with)?;
        let replace = |range: Range<usize>| {
            let mut new = String::new();
            let captures = self.regex.captures_at(text, range.start)?;
            if captures.get(0)?.range() != range {
                return None;
            }
            for piece in &pieces {
                new.push_str(match piece {
                    Piece::Text(text) => text,
                    Piece::Group(group) => captures.get(*group).map_or("", |group| group.as_str()),
                });
            }
            Some((range, new))
        };
        Ok(matches.into_iter().filter_map(replace).collect())
    }
}

/// How much of a project was looked through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extent {
    pub files: usize,
    /// Files that are too large, or are no text.
    pub skipped: usize,
}

/// No project has more files than this that a person writes.
const MOST_FILES: usize = 60_000;
const LARGEST: u64 = 16 << 20;

/// Call `visit` with each source and note that the file list shows, as `open`
/// says it is, or else as it is on disk. Both `visit` and `give_up` can end it.
pub fn each_text(
    root: &Path,
    open: impl Fn(&Path) -> Option<String>,
    give_up: impl Fn() -> bool,
    mut visit: impl FnMut(&Path, &str) -> bool,
) -> Extent {
    let mut extent = Extent::default();
    for entry in project::walk(root, MOST_FILES, &give_up) {
        if !matches!(entry.kind, Kind::Tex | Kind::Typst | Kind::Text | Kind::Lean) {
            continue;
        }
        if give_up() {
            break;
        }
        let is_small = || std::fs::metadata(&entry.path).is_ok_and(|data| data.len() <= LARGEST);
        let text = open(&entry.path)
            .or_else(|| is_small().then(|| files::load(&entry.path).ok()).flatten().map(|file| file.text));
        let Some(text) = text else {
            extent.skipped += 1;
            continue;
        };
        extent.files += 1;
        if !visit(&entry.path, &text) {
            break;
        }
    }
    extent
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(text: &str) -> Wanted {
        Wanted { text: text.into(), ..Wanted::default() }
    }

    fn pattern(text: &str) -> Wanted {
        Wanted { is_pattern: true, is_case_sensitive: true, ..wanted(text) }
    }

    fn found<'a>(wanted: &Wanted, text: &'a str) -> Vec<&'a str> {
        Search::of(wanted).unwrap().unwrap().matches(text).map(|range| &text[range]).collect()
    }

    fn replaced(wanted: &Wanted, text: &str, with: &str) -> Result<String, String> {
        let search = Search::of(wanted).unwrap().unwrap();
        let mut result = text.to_owned();
        for (range, new) in search.replacements(text, search.matches(text), with)?.into_iter().rev() {
            result.replace_range(range, &new);
        }
        Ok(result)
    }

    #[test]
    fn a_backslash_is_itself_unless_a_pattern_is_wanted() {
        assert_eq!(found(&wanted("\\leq"), "x \\leq 1, \\LEQ"), ["\\leq", "\\LEQ"]);
        assert_eq!(replaced(&wanted("a.b"), "a.b axb", "\\frac$1$").unwrap(), "\\frac$1$ axb");
        let exact = Wanted { is_case_sensitive: true, ..wanted("Let") };
        assert_eq!(found(&exact, "Let let"), ["Let"]);
        let whole = Wanted { is_whole_word: true, ..wanted("in") };
        assert_eq!(found(&whole, "in interval \\in in_1 (in)").len(), 3);
        let whole = Wanted { is_whole_word: true, ..wanted("\\in") };
        assert_eq!(found(&whole, "x\\in A, \\int, \\in").len(), 2);
    }

    #[test]
    fn groups_are_put_in_and_what_is_no_group_stays() {
        let numbers = pattern("n_([0-9]+)");
        let text = "n_1 é n_22\r\nn_final 𝔽 n_3\r\n";
        assert_eq!(replaced(&numbers, text, "m_$1").unwrap(), "m_1 é m_22\r\nn_final 𝔽 m_3\r\n");
        // A digit group ends with its digits.
        assert_eq!(replaced(&numbers, "n_1", "$1_n").unwrap(), "1_n");
        assert_eq!(replaced(&pattern("(?P<name>[a-z])_"), "x_", "${name}^").unwrap(), "x^");
        // Mathematics.
        assert_eq!(replaced(&pattern("one"), "one", "$x$ ${\\alpha}$ $$").unwrap(), "$x$ ${\\alpha}$ $$");
        assert_eq!(replaced(&pattern("one"), "one", "\\$1$").unwrap(), "$1$");
        assert!(replaced(&pattern("one"), "one", "$1$").unwrap_err().contains("no group 1"));
    }

    #[test]
    fn empty_matches_end_and_leave_line_endings_whole() {
        assert_eq!(replaced(&pattern("^"), "a\r\nb", "> ").unwrap(), "> a\r\n> b");
        assert_eq!(replaced(&pattern("$"), "a\r\nb", ";").unwrap(), "a;\r\nb;");
        assert_eq!(replaced(&pattern("x*"), "a\r\n", "-").unwrap(), "-a-\r\n-");
        assert_eq!(found(&pattern("x*"), "é").len(), 2);
    }

    #[test]
    fn nothing_and_what_is_no_pattern_are_told_apart() {
        assert!(Search::of(&wanted("")).unwrap().is_none());
        assert_eq!(Search::of(&pattern("n_(")).unwrap_err(), "Not a pattern: unclosed group");
    }

    #[test]
    fn a_project_is_read_as_it_is_on_the_screen_without_what_the_list_hides() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let path = folder.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("main.tex", "on disk");
        write("notes.txt", "a note");
        write("proof.lean", "theorem");
        write("figure.png", "no text");
        write(".lake/hidden.lean", "hidden");
        std::fs::write(folder.path().join("old.txt"), [0xff, 0xfe, 0x00]).unwrap();
        let mut seen = Vec::new();
        let open = |path: &Path| path.ends_with("main.tex").then(|| "on the screen".to_owned());
        let extent = each_text(
            folder.path(),
            open,
            || false,
            |path, text| {
                seen.push((path.file_name().unwrap().to_string_lossy().into_owned(), text.to_owned()));
                true
            },
        );
        seen.sort();
        let seen: Vec<_> = seen.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect();
        assert_eq!(seen, [("main.tex", "on the screen"), ("notes.txt", "a note"), ("proof.lean", "theorem")]);
        assert_eq!(extent, Extent { files: 3, skipped: 1 });
        assert_eq!(each_text(folder.path(), |_| None, || true, |_, _| true).files, 0);
    }
}
