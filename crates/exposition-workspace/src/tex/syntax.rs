//! As much of LaTeX's syntax as an editor needs while a source is being
//! written: the coloured parts of a line, what the caret is in, which brackets
//! and environments want closing, and whether an edit can change a number.
//!
//! Everything works on text that is half written, and none of it expands a
//! macro.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Command,
    /// A character that a backslash takes the meaning from.
    Escape,
    /// The name of an environment.
    Name,
    /// A label, citation, package or file name.
    Key,
    /// The delimiters of mathematics.
    Math,
    /// Braces and other characters with a meaning.
    Mark,
    Comment,
    /// Text that is printed as it is.
    Verbatim,
}

/// What a command names in its braces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Naming {
    Environment,
    Label,
    Reference,
    Citation,
    File,
    Package,
}

pub fn naming(command: &str) -> Option<Naming> {
    Some(match command {
        "begin" | "end" => Naming::Environment,
        "label" => Naming::Label,
        "input" | "include" | "includeonly" | "subfile" | "subfileinclude" | "includegraphics" | "bibliography"
        | "addbibresource" | "lstinputlisting" => Naming::File,
        "usepackage" | "RequirePackage" | "documentclass" => Naming::Package,
        "href" | "hyperref" | "citestyle" | "setcitestyle" => return None,
        _ if command.ends_with("ref") || command.ends_with("refrange") => Naming::Reference,
        _ if command.to_ascii_lowercase().contains("cite") => Naming::Citation,
        _ => return None,
    })
}

/// Environments that LaTeX reads character by character.
pub const VERBATIM: [&str; 6] = ["verbatim", "verbatim*", "lstlisting", "minted", "Verbatim", "comment"];

/// The contents of verbatim environments, in order.
pub fn verbatim(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(begin) = text[at..].find("\\begin{").map(|begin| at + begin) {
        at = begin + "\\begin{".len();
        let Some(name) =
            VERBATIM.iter().find(|name| text[at..].strip_prefix(**name).is_some_and(|t| t.starts_with('}')))
        else {
            continue;
        };
        let start = at + name.len() + 1;
        if is_comment(text, begin) {
            continue;
        }
        let end = text[start..].find(&format!("\\end{{{name}}}")).map_or(text.len(), |end| start + end);
        found.push(start..end);
        at = end;
    }
    found
}

/// The coloured parts of a line, of which `printed` is the part inside a
/// verbatim environment.
pub fn tokens(line: &str, printed: &Range<usize>) -> Vec<(Range<usize>, Token)> {
    let bytes = line.as_bytes();
    let content = line.trim_end_matches(['\r', '\n']).len();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        if printed.contains(&at) {
            at = printed.end.min(line.len());
            found.push((start..at, Token::Verbatim));
            continue;
        }
        at += 1;
        let token = match bytes[start] {
            b'%' => {
                at = content.max(at);
                Token::Comment
            }
            b'\\' => {
                let letters = letters(&line[at..]);
                if letters == 0 {
                    let escaped = line[at..].chars().next().unwrap_or_default();
                    at += escaped.len_utf8().min(line.len() - at);
                    if matches!(escaped, '(' | ')' | '[' | ']') { Token::Math } else { Token::Escape }
                } else {
                    at += letters;
                    let name = &line[start + 1..at];
                    if name == "verb"
                        && let Some(end) = verb(line, at)
                    {
                        found.push((start..at, Token::Command));
                        found.push((at..end, Token::Verbatim));
                        at = end;
                        continue;
                    }
                    if let Some((naming, range)) = naming(name).and_then(|naming| Some((naming, argument(line, at)?))) {
                        let token = if naming == Naming::Environment { Token::Name } else { Token::Key };
                        found.push((start..at, Token::Command));
                        found.extend(
                            (at..range.start)
                                .map(|i| (i..i + 1, Token::Mark))
                                .filter(|(r, _)| matches!(bytes[r.start], b'{' | b'[' | b']')),
                        );
                        at = range.end;
                        if !range.is_empty() {
                            found.push((range, token));
                        }
                        continue;
                    }
                    Token::Command
                }
            }
            b'$' => {
                at += usize::from(bytes.get(at) == Some(&b'$'));
                Token::Math
            }
            b'{' | b'}' | b'[' | b']' | b'&' | b'~' | b'^' | b'_' | b'#' => Token::Mark,
            _ => continue,
        };
        found.push((start..at, token));
    }
    found
}

/// How many letters of a command there are at the start of `rest`.
pub(crate) fn letters(rest: &str) -> usize {
    rest.bytes().take_while(|b| b.is_ascii_alphabetic() || *b == b'@').count()
}

/// Where the text printed by `\verb` ends, which starts at `at`.
pub(crate) fn verb(line: &str, at: usize) -> Option<usize> {
    let rest = &line[at..];
    let star = usize::from(rest.starts_with('*'));
    let mark = rest[star..].chars().next().filter(|c| !c.is_alphabetic() && !c.is_whitespace())?;
    let from = star + mark.len_utf8();
    Some(at + from + rest[from..].find(mark)? + mark.len_utf8())
}

/// Where the braces after a command open, past a star and what is optional.
fn opening(line: &str, mut at: usize) -> Option<usize> {
    at += usize::from(line[at..].starts_with('*'));
    while line[at..].starts_with('[') {
        at += line[at..].find(']')? + 1;
    }
    line[at..].starts_with('{').then_some(at + 1)
}

/// The contents of the braces after a command, if they close on this line.
fn argument(line: &str, at: usize) -> Option<Range<usize>> {
    let open = opening(line, at)?;
    Some(open..open + line[open..].find('}')?)
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |end| end + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    let end = text[at..].find('\n').map_or(text.len(), |end| at + end);
    at + text[at..end].trim_end_matches('\r').len()
}

/// Whether a backslash takes the meaning from the character at `at`.
pub fn is_escaped(text: &str, at: usize) -> bool {
    text[..at].bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
}

pub fn is_comment(text: &str, at: usize) -> bool {
    let start = line_start(text, at);
    text[start..at].match_indices('%').any(|(percent, _)| !is_escaped(text, start + percent))
}

/// Whether LaTeX takes the characters at `at` for what they are.
fn is_literal(text: &str, at: usize) -> bool {
    if is_comment(text, at) || verbatim(text).iter().any(|range| range.start < at && at <= range.end) {
        return true;
    }
    let start = line_start(text, at);
    tokens(&text[start..line_end(text, at)], &(0..0))
        .iter()
        .any(|(range, token)| *token == Token::Verbatim && start + range.start < at && at < start + range.end)
}

/// What is being written at the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Context {
    /// Prose, or something that LaTeX does not read as commands.
    Nothing,
    /// The name of a command, from its backslash on.
    Command(Range<usize>),
    /// A name in the braces of a command, up to the caret.
    Name { naming: Naming, word: Range<usize> },
}

pub fn context(text: &str, caret: usize) -> Context {
    let start = line_start(text, caret);
    let line = &text[start..line_end(text, caret).max(caret)];
    let to = caret - start;
    let mut at = 0;
    while let Some(found) = line[at..to].find(['\\', '%']) {
        let begin = at + found;
        if line.as_bytes()[begin] == b'%' {
            return Context::Nothing;
        }
        let end = begin + 1 + letters(&line[begin + 1..]);
        if end == begin + 1 {
            // An escaped character, or the backslash alone.
            if to == end {
                return inside(text, caret, Context::Command(start + begin..caret));
            }
            at = end + line[end..].chars().next().map_or(0, char::len_utf8);
            if at > to {
                return Context::Nothing;
            }
            continue;
        }
        if to <= end {
            return inside(text, caret, Context::Command(start + begin..caret));
        }
        at = end;
        if &line[begin + 1..end] == "verb" {
            match verb(line, end) {
                Some(after) if after <= to => at = after,
                _ => return Context::Nothing,
            }
            continue;
        }
        let Some(naming) = naming(&line[begin + 1..end]) else { continue };
        let Some(open) = opening(line, end).filter(|open| *open <= to) else { continue };
        if line[open..to].contains(['{', '}', '\\', '%']) {
            continue;
        }
        let word = line[open..to].rfind(',').map_or(open, |comma| open + comma + 1);
        let word = word + line[word..to].len() - line[word..to].trim_start().len();
        return inside(text, caret, Context::Name { naming, word: start + word..caret });
    }
    Context::Nothing
}

fn inside(text: &str, caret: usize, context: Context) -> Context {
    let is_printed = verbatim(text).iter().any(|range| range.contains(&caret));
    if is_printed { Context::Nothing } else { context }
}

/// The same for a bibliography: the kind of an entry after its `@`, or the name
/// of a field at the start of a line.
pub fn entry_context(text: &str, caret: usize) -> Context {
    let start = line_start(text, caret);
    let line = &text[start..caret];
    let word = line.trim_start();
    let letters = word.strip_prefix('@').unwrap_or(word);
    let is_name = !word.is_empty() && letters.bytes().all(|byte| byte.is_ascii_alphabetic());
    // A field is one of an entry, which is indented under it.
    if is_name && (word.starts_with('@') || word.len() < line.len()) {
        return Context::Command(caret - word.len()..caret);
    }
    Context::Nothing
}

/// The command or the name at an offset, which something can be said about.
pub fn thing_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let start = line_start(text, offset);
    let line = &text[start..line_end(text, offset).max(offset)];
    let printed = verbatim(text).into_iter().find(|range| range.contains(&offset));
    let at = offset - start;
    if printed.is_some() {
        return None;
    }
    let found = tokens(line, &(0..0)).into_iter().find(|(range, _)| range.start <= at && at < range.end)?;
    let range = match found {
        (range, Token::Command) => range,
        (range, Token::Name | Token::Key) => {
            // One of several, set apart by commas.
            let from = line[range.start..at].rfind(',').map_or(range.start, |comma| range.start + comma + 1);
            let to = line[at..range.end].find(',').map_or(range.end, |comma| at + comma);
            let word = &line[from..to];
            let from = from + word.len() - word.trim_start().len();
            from..from + word.trim().len()
        }
        _ => return None,
    };
    (range.start <= at && at <= range.end).then(|| start + range.start..start + range.end)
}

/// The keys of the labels in a text, with the places of those keys.
pub fn labels(text: &str) -> Vec<Range<usize>> {
    let printed = verbatim(text);
    let name = "\\label{";
    let found = text.match_indices(name).filter_map(|(at, _)| {
        let start = at + name.len();
        let end = start + text[start..].find(['}', '\n'])?;
        let is_read = !is_escaped(text, at) && !is_comment(text, at) && printed.iter().all(|p| !p.contains(&at));
        (is_read && text[end..].starts_with('}')).then_some(start..end)
    });
    found.collect()
}

// Closing what was opened

pub fn closer(opener: char) -> Option<char> {
    Some(match opener {
        '{' => '}',
        '[' => ']',
        '(' => ')',
        _ => return None,
    })
}

/// Whether an opening bracket written at the caret gets its other half.
pub fn wants_closing(text: &str, caret: usize, opener: char) -> bool {
    let Some(closer) = closer(opener) else { return false };
    if is_escaped(text, caret) || is_literal(text, caret) {
        return false;
    }
    let next = text[caret..].chars().next();
    let has_room = next.is_none_or(|next| next.is_whitespace() || "}])$.,;:&%\\~'".contains(next));
    if !has_room {
        // What a key is written for is not already there, whatever comes next.
        let before = &text[line_start(text, caret)..caret];
        let name = before.rfind('\\').map(|at| &before[at + 1..]).unwrap_or_default();
        return opener == '{' && next.is_some_and(char::is_alphanumeric) && naming(name).is_some();
    }
    if next != Some(closer) {
        return true;
    }
    // One that is there already may be the other half.
    let (start, end) = (line_start(text, caret), line_end(text, caret));
    let count = |of: char| {
        let line = &text[start..end];
        line.match_indices(of).filter(|(at, _)| !is_escaped(text, start + at)).count()
    };
    count(opener) >= count(closer)
}

/// An environment that was opened on a line of its own and is not closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub name: String,
    pub indent: String,
}

impl Opened {
    /// What the first line of the environment begins with.
    pub fn inner(&self) -> String {
        const AS_IS: [&str; 1] = ["document"];
        let is_flat = AS_IS.contains(&self.name.as_str()) || VERBATIM.contains(&self.name.as_str());
        let step = match is_flat {
            true => "",
            false if self.indent.contains('\t') => "\t",
            false => "  ",
        };
        format!("{}{step}", self.indent)
    }
}

/// How often an environment of this name begins or ends.
fn count(text: &str, delimiter: &str, name: &str) -> usize {
    let whole = format!("\\{delimiter}{{{name}}}");
    text.match_indices(&whole).filter(|(at, _)| !is_comment(text, *at)).count()
}

/// Whether the environment that begins at `begin` has its end already, under the
/// name that it had before it was changed here.
pub fn has_end(text: &str, begin: usize) -> bool {
    let mut depth = 0;
    for (at, _) in text[begin..].match_indices('\\') {
        let at = begin + at;
        let rest = &text[at..];
        let (is_begin, is_end) = (rest.starts_with("\\begin{"), rest.starts_with("\\end{"));
        if !(is_begin || is_end) || is_escaped(text, at) || is_comment(text, at) {
            continue;
        }
        if is_begin {
            depth += 1;
            continue;
        }
        depth -= 1;
        if depth == 0 {
            // An end that has a beginning of its own is that of what is around this.
            let name = rest["\\end{".len()..].split('}').next().unwrap_or_default();
            return count(text, "begin", name) < count(text, "end", name);
        }
    }
    false
}

/// The environment whose opening the caret is at the end of, if it is sure that
/// its end is missing. Text right below one that `is_new` was there before it.
pub fn opened(text: &str, caret: usize, is_new: bool) -> Option<Opened> {
    let (start, end) = (line_start(text, caret), line_end(text, caret));
    let line = &text[start..caret];
    if !text[caret..end].trim().is_empty() || is_literal(text, caret) {
        return None;
    }
    let indent = &line[..line.len() - line.trim_start().len()];
    let rest = line.trim_start().strip_prefix("\\begin{")?;
    let (name, mut rest) = rest.split_once('}')?;
    if name.is_empty() || name.contains(['{', '\\', ' ']) {
        return None;
    }
    // Arguments and a label may follow. Anything else is text of its own.
    loop {
        rest = rest.trim_start().trim_start_matches("\\label");
        let close = match rest.chars().next() {
            None => break,
            Some('[') => ']',
            Some('{') => '}',
            Some(_) => return None,
        };
        rest = &rest[rest.find(close)? + 1..];
    }
    if count(text, "begin", name) <= count(text, "end", name) {
        return None;
    }
    // Text right below may be meant to go inside. That is not ours to decide.
    let below = text[end..].trim_start_matches('\r').strip_prefix('\n').unwrap_or_default();
    let below = below.lines().next().unwrap_or_default().trim();
    (is_new || below.is_empty() || below.starts_with('\\')).then(|| Opened { name: name.into(), indent: indent.into() })
}

// Numbers

/// Commands that number nothing, whatever is in their braces.
fn is_plain(command: &str) -> bool {
    matches!(naming(command), Some(Naming::Reference | Naming::Citation))
        || matches!(command, "emph" | "textbf" | "textit" | "texttt" | "textsc" | "text" | "underline" | "mbox")
}

/// Commands whose arguments decide what is numbered, and how.
fn is_structure(command: &str) -> bool {
    matches!(naming(command), Some(Naming::Environment | Naming::Label | Naming::File | Naming::Package))
        || command.ends_with("counter")
        || command.starts_with("newtheorem")
        || matches!(command, "numberwithin" | "counterwithin" | "counterwithout" | "tag" | "theoremstyle")
}

/// Stands for everything in a text that a number can depend on. While it is the
/// same, the numbers of the last build are those of the next.
pub fn numbering(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    let mut at = 0;
    while let Some(found) = text[at..].find(['\\', '%']) {
        let begin = at + found;
        if text.as_bytes()[begin] == b'%' {
            at = text[begin..].find('\n').map_or(text.len(), |end| begin + end);
            continue;
        }
        let name = letters(&text[begin + 1..]);
        if name == 0 {
            let next = text[begin + 1..].chars().next();
            if let Some(next) = next.filter(|next| matches!(next, '\\' | '[' | ']')) {
                next.hash(&mut hasher);
            }
            at = begin + 1 + next.map_or(0, char::len_utf8);
            continue;
        }
        at = begin + 1 + name;
        let command = &text[begin + 1..at];
        if is_plain(command) {
            continue;
        }
        command.hash(&mut hasher);
        // With a star it numbers nothing, and an item with a name of its own neither.
        let next = text[at..].trim_start_matches([' ', '\t']).chars().next();
        (next == Some('*') || (command == "item" && next == Some('['))).hash(&mut hasher);
        if !is_structure(command) {
            continue;
        }
        // Its arguments, up to the first that does not close on the line.
        let end = line_end(text, at);
        while let Some(close) = match text[at..end].chars().next() {
            Some('{') => Some('}'),
            Some('[') => Some(']'),
            Some('*') => Some('*'),
            _ => None,
        } {
            let Some(length) = text[at..end].find(close) else { break };
            text[at..=at + length].hash(&mut hasher);
            at += length + 1;
        }
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(line: &str) -> Vec<(&str, Token)> {
        tokens(line, &(0..0)).into_iter().map(|(range, token)| (&line[range], token)).collect()
    }

    /// A text with the caret at the bar.
    fn at_bar(marked: &str) -> (String, usize) {
        let caret = marked.find('|').unwrap();
        (marked.replacen('|', "", 1), caret)
    }

    #[test]
    fn a_line_is_split_into_its_coloured_parts() {
        use Token::*;
        assert_eq!(
            seen("\\begin{theorem}\\label{thm:é} % Söme\r\n"),
            [
                ("\\begin", Command),
                ("{", Mark),
                ("theorem", Name),
                ("}", Mark),
                ("\\label", Command),
                ("{", Mark),
                ("thm:é", Key),
                ("}", Mark),
                ("% Söme", Comment)
            ]
        );
        assert_eq!(seen("50\\% of $x$"), [("\\%", Escape), ("$", Math), ("$", Math)]);
        assert_eq!(seen("\\"), [("\\", Escape)]);
        assert_eq!(seen("\\é"), [("\\é", Escape)]);
        assert_eq!(seen("\\[x\\]"), [("\\[", Math), ("\\]", Math)]);
        assert_eq!(seen("\\usepackage[T1]{fontenc}")[3..], [("{", Mark), ("fontenc", Key), ("}", Mark)]);
        assert_eq!(seen("\\parencite[see][12]{a}")[5..], [("{", Mark), ("a", Key), ("}", Mark)]);
        assert_eq!(seen("\\verb|a%\\b| c"), [("\\verb", Command), ("|a%\\b|", Verbatim)]);
        assert_eq!(seen("\\ref{}"), [("\\ref", Command), ("{", Mark), ("}", Mark)]);
    }

    #[test]
    fn verbatim_text_is_left_alone() {
        let text = "\\begin{verbatim}\n\\ref{x} % y\n\\end{verbatim}\n% \\begin{verbatim}\n\\ref{z}\n";
        let found = verbatim(text);
        assert_eq!(found.len(), 1);
        assert_eq!(&text[found[0].clone()], "\n\\ref{x} % y\n");
        let inside = text.find("ref{x").unwrap() + 4;
        assert_eq!(context(text, inside), Context::Nothing);
        assert_eq!(thing_at(text, inside), None);
        assert!(!wants_closing(text, inside, '{'));
        assert!(matches!(context(text, text.find("ref{z").unwrap() + 4), Context::Name { .. }));
        assert_eq!(tokens("\\ref{x}", &(0..7)), [(0..7, Token::Verbatim)]);
    }

    #[test]
    fn the_caret_is_in_a_command_a_name_or_neither() {
        let named = |marked: &str| {
            let (text, caret) = at_bar(marked);
            match context(&text, caret) {
                Context::Nothing => String::new(),
                Context::Command(range) => text[range].to_owned(),
                Context::Name { naming, word } => format!("{naming:?} {}", &text[word]),
            }
        };
        assert_eq!(named("See \\re|"), "\\re");
        assert_eq!(named("See \\|"), "\\");
        assert_eq!(named("A line \\\\|"), "");
        assert_eq!(named("\\ref{prop:|}"), "Reference prop:");
        assert_eq!(named("\\ref{prop:| and more"), "Reference prop:");
        assert_eq!(named("\\emph{see \\eqref{|}}"), "Reference ");
        assert_eq!(named("\\citep[p.~4]{rudin, tao|}"), "Citation tao");
        assert_eq!(named("\\begin{pro|"), "Environment pro");
        assert_eq!(named("\\input{chapters/|}"), "File chapters/");
        assert_eq!(named("\\ref{a} and |"), "");
        assert_eq!(named("\\emph{word|}"), "");
        assert_eq!(named("% \\ref{|"), "");
        assert_eq!(named("50\\% \\ref{|"), "Reference ");
        assert_eq!(named("\\verb+\\ref{|"), "");
        assert_eq!(named("𝕏 \\ref{é|}"), "Reference é");
    }

    #[test]
    fn what_can_be_followed_is_found_under_the_pointer() {
        let text = "\\cite{rudin1976, tao} \\foo word";
        assert_eq!(&text[thing_at(text, 8).unwrap()], "rudin1976");
        assert_eq!(&text[thing_at(text, 19).unwrap()], "tao");
        assert_eq!(&text[thing_at(text, 24).unwrap()], "\\foo");
        assert_eq!(thing_at(text, text.len() - 1), None);
        assert_eq!(thing_at("", 0), None);
    }

    #[test]
    fn brackets_are_closed_where_that_helps() {
        let wants = |marked: &str, opener| {
            let (text, caret) = at_bar(marked);
            wants_closing(&text, caret, opener)
        };
        assert!(wants("\\ref|", '{'));
        assert!(wants("\\ref| and", '{'));
        assert!(wants("$f|$", '('));
        assert!(wants("\\frac{\\sqrt|}", '{'));
        assert!(!wants("\\emph|word", '{'), "before a word it is the word's");
        assert!(wants("\\ref|word", '{'), "a sentence is not a key");
        assert!(!wants("\\|", '{'), "it is a printed brace");
        assert!(!wants("% \\ref|", '{'));
        assert!(!wants("\\ref|}", '{'), "the other half is there");
        assert!(wants("\\\\|", '['));
    }

    #[test]
    fn only_an_environment_that_is_surely_open_is_closed() {
        let name = |marked: &str| {
            let (text, caret) = at_bar(marked);
            opened(&text, caret, false).map(|opened| (opened.name.clone(), opened.inner()))
        };
        assert!(opened("\\begin{proof}\nThis is it.", 13, true).is_some());
        assert!(opened("\\begin{proof}\nThis is it.\n\\end{proof}", 13, true).is_none());
        // An old one that gets another name keeps its end. A new one has none, even inside another.
        assert!(has_end("\\begin{prop}\nA.\n\\end{theorem}", 0));
        assert!(has_end("\\begin{prop}\n\\begin{a}\n\\end{a}\n\\end{theorem}", 0));
        assert!(!has_end("\\begin{theorem}\n\\begin{}\n\\end{theorem}", 16));
        assert!(!has_end("\\begin{}\n\\begin{a}\n\\end{a}\n% \\end{b}", 0));
        assert_eq!(name("\\begin{proof}|"), Some(("proof".into(), "  ".into())));
        assert_eq!(name("  \\begin{lemma}[Short]\\label{l}|\n\nMore"), Some(("lemma".into(), "    ".into())));
        assert_eq!(name("\\begin{verbatim}|"), Some(("verbatim".into(), String::new())));
        assert_eq!(name("\\begin{proof}|\n\\end{proof}"), None);
        assert_eq!(name("\\begin{proof}|\nThis is it."), None, "the text may belong inside");
        assert_eq!(name("\\begin{proof}|\n\n\\begin{proof}\n\\end{proof}").unwrap().0, "proof");
        assert_eq!(name("So \\begin{proof}|"), None);
        assert_eq!(name("\\begin{proof} So|"), None);
        assert_eq!(name("% \\begin{proof}|"), None);
        assert_eq!(name("\\begin{proof}| So"), None);
        assert_eq!(name("\\begin{proof}|\r\n\r\n").unwrap().0, "proof");
    }

    #[test]
    fn numbers_stay_while_only_the_words_change() {
        let text = "\\input{a}\n\\begin{prop}[T]\\label{p}\nSome \\emph{words} about $x_1$, by~\\ref{q}.\n\\end{prop}";
        let same = |from: &str, to: &str| numbering(text) == numbering(&text.replace(from, to));
        assert!(same("words", "other words"));
        assert!(same("\\ref{q}", "\\ref{q} and \\cite{b}"));
        assert!(same("Some", "% \\section{No}\nSome"));
        assert!(same("Some", "50\\% of"));
        assert!(!same("\\input{a}", "\\input{b}"));
        assert!(!same("Some", "\\section{New} Some"));
        assert!(!same("\\label{p}", "\\label{r}"));
        assert!(!same("\\input{a}\n", ""));
        assert!(!same("Some", "\\setcounter{prop}{4} Some"));
        let is_alike = |one: &str, other: &str| numbering(one) == numbering(other);
        assert!(is_alike("\\section{A}", "\\section{B}") && !is_alike("\\section{A}", "\\section*{A}"));
        assert!(!is_alike("\\item a", "\\item[(a)] a"));
    }

    #[test]
    fn labels_are_found_where_latex_reads_them() {
        let text = "\\label{a} % \\label{b}\n\\label{é:c}\\label{open\n\\begin{verbatim}\n\\label{d}\n\\end{verbatim}";
        let found: Vec<&str> = labels(text).into_iter().map(|range| &text[range]).collect();
        assert_eq!(found, ["a", "é:c"]);
    }
}
