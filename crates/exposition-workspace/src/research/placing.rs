//! Where a citation goes in a source, and how it is written there.

use std::fmt::{self, Display};
use std::ops::Range;

use super::cites;
use crate::project::Kind;
use crate::tex::syntax::{self, Naming};
use crate::typst::syntax::{Mode, Parsed};

/// One change to a source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placing {
    pub range: Range<usize>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obstacle {
    /// Nothing there is read.
    Aside,
    /// The citation has the key already.
    Again,
    /// Nothing is cited in this kind of file.
    Kind,
    /// LaTeX does not take the key.
    Key,
}

impl Display for Obstacle {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Aside => {
                "The caret is in a comment or in text that is printed as it is. A citation there does nothing."
            }
            Self::Again => "This citation has it already.",
            Self::Kind => "Nothing can be cited in this file.",
            Self::Key => "LaTeX cannot cite this key. Change it in the bibliography first.",
        })
    }
}

/// How `key` is cited at an offset. A key that is there and is not `known` is the one that
/// was missing, and is replaced.
pub fn placing(
    kind: Kind,
    text: &str,
    at: usize,
    key: &str,
    known: &dyn Fn(&str) -> bool,
) -> Result<Placing, Obstacle> {
    match kind {
        Kind::Tex => in_latex(text, at, key, known),
        Kind::Typst => in_typst(text, at, key, known),
        _ => Err(Obstacle::Kind),
    }
}

/// Where someone who wants to cite here has begun with a key.
pub fn begun(kind: Kind, text: &str, at: usize) -> Option<String> {
    let key = match kind {
        Kind::Tex => {
            // In what belongs to the command, but outside its braces, no key was begun.
            let group = cites::group_at(text, at).filter(|group| group.inside.start <= at && at <= group.inside.end)?;
            segment(text, &group.inside, at)
        }
        Kind::Typst => Parsed::of(text).uses().into_iter().find(|key| key.start <= at && at <= key.end)?,
        _ => return None,
    };
    Some(text[key.start..key.end.min(at).max(key.start)].trim().to_owned()).filter(|key| !key.is_empty())
}

/// What is between two commas, without the blanks around it.
fn segment(text: &str, inside: &Range<usize>, at: usize) -> Range<usize> {
    let start = text[inside.start..at].rfind(',').map_or(inside.start, |comma| inside.start + comma + 1);
    let end = text[at..inside.end].find(',').map_or(inside.end, |comma| at + comma);
    let part = &text[start..end];
    let from = start + (part.len() - part.trim_start().len());
    from..from + part.trim().len()
}

fn in_latex(text: &str, at: usize, key: &str, known: &dyn Fn(&str) -> bool) -> Result<Placing, Obstacle> {
    if key.is_empty() || key.contains([',', '{', '}', '%', '#', '\\', '~', '^']) || key.contains(char::is_whitespace) {
        return Err(Obstacle::Key);
    }
    if syntax::is_comment(text, at) || syntax::verbatim(text).iter().any(|range| range.start < at && at < range.end) {
        return Err(Obstacle::Aside);
    }
    let Some(group) = cites::group_at(text, at) else {
        let name = usual_command(text);
        return Ok(Placing { range: at..at, text: format!("\\{name}{{{key}}}") });
    };
    if group.keys.iter().any(|there| &text[there.clone()] == key) {
        return Err(Obstacle::Again);
    }
    let close = if group.is_open { "}" } else { "" };
    let is_in_braces = group.inside.start <= at && at <= group.inside.end;
    if is_in_braces {
        let there = segment(text, &group.inside, at);
        if there.is_empty() {
            return Ok(Placing { range: at..at, text: format!("{key}{close}") });
        }
        // A star, a macro or an argument stands for keys, and stays.
        let is_key = !text[there.clone()].contains(['%', '\\', '#', '{', '}', '*']);
        if is_key && !known(&text[there.clone()]) {
            return Ok(Placing { range: there, text: format!("{key}{close}") });
        }
        if !text[there.clone()].contains('%') {
            return Ok(Placing { range: there.end..there.end, text: format!(", {key}{close}") });
        }
    }
    let whole = text[group.inside.clone()].trim_end();
    if group.keys.is_empty() && !whole.trim().is_empty() && !whole.contains('%') {
        let end = group.inside.start + whole.len();
        return Ok(Placing { range: end..end, text: format!(", {key}{close}") });
    }
    // Behind the key that the caret is at, or else behind the last one.
    let before = group.keys.iter().rfind(|there| is_in_braces && there.start <= at).or(group.keys.last());
    match before {
        Some(before) => Ok(Placing { range: before.end..before.end, text: format!(", {key}{close}") }),
        None => Ok(Placing { range: group.inside.start..group.inside.start, text: format!("{key}{close}") }),
    }
}

/// The command that this source cites with most of the time.
fn usual_command(text: &str) -> &str {
    const COMMANDS: [&str; 6] = ["cite", "citep", "citet", "parencite", "autocite", "textcite"];
    let mut count = [0usize; COMMANDS.len()];
    for one in cites::citations(text) {
        let end = one.range.start + 1 + syntax::letters(&text[one.range.start + 1..]);
        if let Some(at) = COMMANDS.iter().position(|name| *name == &text[one.range.start + 1..end]) {
            count[at] += 1;
        }
    }
    debug_assert!(COMMANDS.iter().all(|name| syntax::naming(name) == Some(Naming::Citation)));
    // Of two that are used as often, the simpler one.
    let most = (0..COMMANDS.len()).rev().max_by_key(|at| count[*at]).unwrap_or(0);
    COMMANDS[if count[most] == 0 { 0 } else { most }]
}

/// What a label in Typst may be made of when it is written without quotes.
fn is_in_label(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.')
}

fn in_typst(text: &str, at: usize, key: &str, known: &dyn Fn(&str) -> bool) -> Result<Placing, Obstacle> {
    let parsed = Parsed::of(text);
    if parsed.is_literal(at) {
        return Err(Obstacle::Aside);
    }
    let is_plain = !key.is_empty() && key.chars().all(is_in_label) && !key.ends_with([':', '.']);
    let label = if is_plain { format!("<{key}>") } else { format!("label({})", quoted(key)) };
    let used = parsed.uses().into_iter().find(|there| there.start <= at && at <= there.end);
    if let Some(there) = &used {
        if &text[there.clone()] == key {
            return Err(Obstacle::Again);
        }
        // Only the name is missing. How it is cited stays as it is.
        let is_name = text[there.clone()].is_empty() || !known(&text[there.clone()]);
        if is_plain && is_name && parsed.labels().iter().all(|label| text[label.clone()] != text[there.clone()]) {
            return Ok(Placing { range: there.clone(), text: key.to_owned() });
        }
    }
    let call = parsed.citing_call_at(at);
    if let Some(call) = &call {
        let inside = &text[call.inside.clone()];
        if inside.trim().trim_start_matches('<').trim_end_matches('>').trim().is_empty() {
            let close = if call.is_open { ")" } else { "" };
            return Ok(Placing { range: call.inside.clone(), text: format!("{label}{close}") });
        }
        // It cites something, and one call cites one work.
        if !call.is_embedded {
            let end = call.range.end;
            return Ok(Placing { range: end..end, text: format!(" + cite({label})") });
        }
    }
    // Only the sign is there yet.
    if used.is_none() && call.is_none() && text[..at].ends_with('@') && parsed.mode_at(at) == Mode::Markup {
        let is_label = parsed.labels().iter().any(|label| &text[label.clone()] == key);
        if is_plain && !is_label {
            return Ok(Placing { range: at..at, text: key.to_owned() });
        }
        return Ok(Placing { range: at - 1..at, text: format!("#cite({label})") });
    }
    let behind_use = used.map_or(at, |there| there.end + usize::from(text[there.end..].starts_with('>')));
    let (at, is_behind_call) = call.map_or((behind_use, false), |call| (call.range.end, true));
    let place = |text: String| Ok(Placing { range: at..at, text });
    match parsed.mode_at(at) {
        Mode::Code => place(format!("cite({label})")),
        Mode::Math => place(format!("{}#cite({label})", if is_behind_call { " " } else { "" })),
        Mode::Markup => {
            // The same name for a place in the paper would be meant by `@` just as well.
            let is_label = parsed.labels().iter().any(|label| &text[label.clone()] == key);
            let mut next = text[at..].chars();
            let is_glued = match (next.next(), next.next()) {
                (Some('.' | ':'), Some(after)) => is_in_label(after),
                (Some('[' | '('), _) => true,
                (Some(c), _) => is_in_label(c) && !matches!(c, '.' | ':'),
                (None, _) => false,
            };
            // Behind another citation a blank keeps them apart.
            let is_behind = is_behind_call || text[..at].ends_with(is_in_label) && has_mark(text, at);
            let before = if is_behind { " " } else { "" };
            let after = if is_glued { " " } else { "" };
            let cited = if is_plain && !is_label { format!("@{key}") } else { format!("#cite({label})") };
            place(format!("{before}{cited}{after}"))
        }
    }
}

/// Whether what ends at an offset is a reference.
fn has_mark(text: &str, at: usize) -> bool {
    let word = text[..at].trim_end_matches(is_in_label);
    word.ends_with('@')
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text after `new` is cited where the bar is. Keys of one letter are known.
    fn after(kind: Kind, text: &str) -> Result<String, Obstacle> {
        let at = text.find('|').unwrap();
        let text = text.replacen('|', "", 1);
        let placing = placing(kind, &text, at, "new", &|key| key.len() == 1)?;
        Ok(format!("{}{}{}", &text[..placing.range.start], placing.text, &text[placing.range.end..]))
    }

    #[test]
    fn a_citation_in_latex_gets_only_the_key_that_is_missing() {
        for (before, expected) in [
            ("By | we", "By \\cite{new} we"),
            ("\\cite{|}", "\\cite{new}"),
            ("\\cite[Thm. 2]{a|}", "\\cite[Thm. 2]{a, new}"),
            ("\\cite[Thm|. 2]{a, b}", "\\cite[Thm. 2]{a, b, new}"),
            ("\\cite{a|, b}", "\\cite{a, new, b}"),
            ("\\cite{a, |}", "\\cite{a, new}"),
            ("\\cite{a, |, b}", "\\cite{a, new, b}"),
            ("\\cite{a, miss|ing}", "\\cite{a, new}"),
            ("\\ci|te{a}", "\\cite{a, new}"),
            ("see \\cite{| for", "see \\cite{new} for"),
            ("see \\cite{a, |\n\nNext.", "see \\cite{a, new}\n\nNext."),
            ("\\citep{a} \\citep{b} \\cite{a} |", "\\citep{a} \\citep{b} \\cite{a} \\citep{new}"),
            ("\\parencites[1]{a}[2]{b|}", "\\parencites[1]{a}[2]{b, new}"),
            ("50\\% |", "50\\% \\cite{new}"),
            ("\\nocite{*|}", "\\nocite{*, new}"),
            ("\\newcommand{\\see}[1]{\\cite{#1|}}", "\\newcommand{\\see}[1]{\\cite{#1, new}}"),
            ("\\cite[|p]{\\mine}", "\\cite[p]{\\mine, new}"),
            ("\\cite{\\mine|, a}", "\\cite{\\mine, new, a}"),
        ] {
            assert_eq!(after(Kind::Tex, before).as_deref(), Ok(expected), "{before}");
        }
        assert_eq!(after(Kind::Tex, "\\cite{new, a|}"), Err(Obstacle::Again));
        assert_eq!(after(Kind::Tex, "% here |"), Err(Obstacle::Aside));
        assert_eq!(after(Kind::Tex, "\\begin{verbatim}\n|\n\\end{verbatim}"), Err(Obstacle::Aside));
        assert_eq!(after(Kind::Text, "|"), Err(Obstacle::Kind));
        assert_eq!(placing(Kind::Tex, "", 0, "a b", &|_| true), Err(Obstacle::Key));
    }

    #[test]
    fn a_citation_in_typst_is_written_as_the_place_needs_it() {
        for (before, expected) in [
            ("By | we", "By @new we"),
            ("By |.", "By @new."),
            ("By |we", "By @new we"),
            ("By @|", "By @new"),
            ("By @miss|ing[p. 2] we", "By @new[p. 2] we"),
            ("By @a| we", "By @a @new we"),
            ("$ x | $", "$ x #cite(<new>) $"),
            ("#let c = |", "#let c = cite(<new>)"),
            ("#cite(<missing|>, form: \"prose\")", "#cite(<new>, form: \"prose\")"),
            ("By #cite(<a|>) we", "By #cite(<a>) @new we"),
            ("By #cite(<a>, fo|rm: \"prose\") we", "By #cite(<a>, form: \"prose\") @new we"),
            ("By #cite(|) we", "By #cite(<new>) we"),
            ("By #cite(<|>) we", "By #cite(<new>) we"),
            ("By #cite(|", "By #cite(<new>)"),
            ("$ x #cite(<a|>) $", "$ x #cite(<a>) #cite(<new>) $"),
            ("#let c = cite(<a|>)", "#let c = cite(<a>) + cite(<new>)"),
            ("= Here <new>\nBy | we", "= Here <new>\nBy #cite(<new>) we"),
        ] {
            assert_eq!(after(Kind::Typst, before).as_deref(), Ok(expected), "{before}");
        }
        assert_eq!(after(Kind::Typst, "// here |"), Err(Obstacle::Aside));
        assert_eq!(after(Kind::Typst, "By @new|"), Err(Obstacle::Again));
        let odd = placing(Kind::Typst, "By ", 3, "a/b", &|_| true).unwrap();
        assert_eq!(odd.text, "#cite(label(\"a/b\"))");
    }

    #[test]
    fn the_caret_may_be_anywhere() {
        let latex = "é \\cite[Sätze~2, 3][x]{ä, b} \\citep*[a]{b\n} \\parencites[1]{a}[2]{b} % \\cite[é]{ü}\n\
            \\cite[a \\cite{b}]{c} \\nocite{*} \\begin{verbatim}\\cite{é}\\end{verbatim} \\cite[é]{ü, \\x{é";
        let typst = "é @ä[S. 2] @b. #cite(<ü>, form: \"é\") $ α @a $ // @é\n#let c = cite(label(\"é\")) `@é` = é <é> @";
        for (kind, whole) in [(Kind::Tex, latex), (Kind::Typst, typst)] {
            // Also with an end that is cut off anywhere, as it is while someone writes.
            for end in (0..=whole.len()).filter(|end| whole.is_char_boundary(*end)) {
                let text = &whole[..end];
                for at in (0..=end).filter(|at| text.is_char_boundary(*at)) {
                    let _ = begun(kind, text, at);
                    if let Ok(placing) = placing(kind, text, at, "new", &|key| key.len() == 1) {
                        assert!(text.get(placing.range).is_some(), "{text:?} at {at}");
                    }
                }
            }
        }
    }

    #[test]
    fn what_was_begun_is_known() {
        let begun = |kind, text: &str| {
            let at = text.find('|').unwrap();
            begun(kind, &text.replacen('|', "", 1), at)
        };
        assert_eq!(begun(Kind::Tex, "\\cite{a, na|}").as_deref(), Some("na"));
        assert_eq!(begun(Kind::Tex, "\\cite{|}"), None);
        assert_eq!(begun(Kind::Tex, "na|"), None);
        assert_eq!(begun(Kind::Tex, "\\cite[Section~|2]{na}"), None);
        assert_eq!(begun(Kind::Tex, "\\ci|te{na}"), None);
        assert_eq!(begun(Kind::Typst, "By @na|").as_deref(), Some("na"));
    }
}
