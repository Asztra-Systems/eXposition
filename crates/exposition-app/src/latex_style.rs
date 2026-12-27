//! How the source is set: its font, and the colours of LaTeX.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use floem::text::{Attrs, AttrsList, FamilyOwned, FontStyle};
use floem::views::editor::EditorStyle;
use floem::views::editor::core::buffer::rope_text::RopeText;
use floem::views::editor::id::EditorId;
use floem::views::editor::text::{Document, Styling};

use crate::theme;

pub struct LatexStyle {
    document: Rc<dyn Document>,
    family: Vec<FamilyOwned>,
    /// Plain text has the same font and no colours.
    is_tex: bool,
}

impl LatexStyle {
    pub fn new(document: Rc<dyn Document>, is_tex: bool) -> Self {
        Self { document, family: theme::families(theme::MONO), is_tex }
    }
}

impl Styling for LatexStyle {
    fn id(&self) -> u64 {
        0
    }

    fn font_size(&self, _: EditorId, _: usize) -> usize {
        theme::code_size()
    }

    fn line_height(&self, _: EditorId, _: usize) -> f32 {
        theme::code_row()
    }

    fn font_family(&self, _: EditorId, _: usize) -> Cow<'_, [FamilyOwned]> {
        Cow::Borrowed(&self.family)
    }

    fn tab_width(&self, _: EditorId, _: usize) -> usize {
        2
    }

    fn apply_attr_styles(&self, _: EditorId, _: &EditorStyle, line: usize, default: Attrs, attrs: &mut AttrsList) {
        attrs.clear_spans();
        let text = self.document.rope_text();
        if !self.is_tex || line > text.last_line() {
            return;
        }
        for (range, kind) in tokens(&text.line_content(line)) {
            let span = default.clone();
            attrs.add_span(
                range,
                match kind {
                    Token::Command => span.color(theme::info().text),
                    Token::Name => span.color(theme::accent_text()),
                    Token::Key => span.color(theme::success().text),
                    Token::Math => span.color(theme::warning().text),
                    Token::Mark => span.color(theme::subtle()),
                    Token::Comment => span.color(theme::subtle()).font_style(FontStyle::Italic),
                },
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Command,
    /// The name of an environment.
    Name,
    /// A label, citation, package or file name.
    Key,
    /// The delimiters of mathematics.
    Math,
    /// Braces and other characters with a meaning.
    Mark,
    Comment,
}

/// The coloured parts of a line.
fn tokens(line: &str) -> Vec<(Range<usize>, Token)> {
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        at += 1;
        let token = match bytes[start] {
            b'%' => {
                at = line.trim_end_matches(['\r', '\n']).len().max(at);
                Token::Comment
            }
            b'\\' => {
                let letters = bytes[at..].iter().take_while(|b| b.is_ascii_alphabetic() || **b == b'@').count();
                if letters == 0 {
                    let escaped = line[at..].chars().next().unwrap_or_default();
                    at += escaped.len_utf8().min(line.len() - at);
                    if matches!(escaped, '(' | ')' | '[' | ']') { Token::Math } else { Token::Command }
                } else {
                    at += letters;
                    let argument = match &line[start + 1..at] {
                        "begin" | "end" => Some(Token::Name),
                        "label" | "ref" | "eqref" | "cite" | "usepackage" | "documentclass" | "input" | "include"
                        | "includegraphics" | "bibliography" => Some(Token::Key),
                        _ => None,
                    };
                    if let Some((token, range)) = argument.and_then(|token| Some((token, argument_at(line, at)?))) {
                        found.push((start..at, Token::Command));
                        found.extend(
                            (at..range.start)
                                .map(|i| (i..i + 1, Token::Mark))
                                .filter(|(r, _)| matches!(bytes[r.start], b'{' | b'[' | b']')),
                        );
                        at = range.end;
                        found.push((range, token));
                        continue;
                    }
                    Token::Command
                }
            }
            b'$' => {
                at += usize::from(bytes.get(at) == Some(&b'$'));
                Token::Math
            }
            b'{' | b'}' | b'[' | b']' | b'&' | b'~' | b'^' | b'_' => Token::Mark,
            _ => continue,
        };
        found.push((start..at, token));
    }
    found
}

/// The contents of the braces after a command, past an optional argument.
fn argument_at(line: &str, at: usize) -> Option<Range<usize>> {
    let rest = &line[at..];
    let open = match rest.strip_prefix('[') {
        Some(options) => {
            let close = options.find(']')? + 2;
            rest[close..].starts_with('{').then_some(close + 1)?
        }
        None => rest.starts_with('{').then_some(1)?,
    };
    let close = rest[open..].find('}')?;
    (close > 0).then(|| at + open..at + open + close)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(line: &str) -> Vec<(&str, Token)> {
        tokens(line).into_iter().map(|(range, token)| (&line[range], token)).collect()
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
        assert_eq!(seen("50\\% of $x$"), [("\\%", Command), ("$", Math), ("$", Math)]);
        assert_eq!(seen("\\"), [("\\", Command)]);
        assert_eq!(seen("\\é"), [("\\é", Command)]);
        assert_eq!(seen("\\usepackage[T1]{fontenc}")[3..], [("{", Mark), ("fontenc", Key), ("}", Mark)]);
    }
}
