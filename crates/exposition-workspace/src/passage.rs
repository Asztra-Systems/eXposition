//! Finding the passage around a position in LaTeX source.

use std::ops::Range;

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// The paragraph around `offset`: the lines between the nearest blank lines,
/// without the final line break. On a blank line this is that empty line.
pub fn paragraph_at(text: &str, offset: usize) -> Range<usize> {
    let offset = floor_boundary(text, offset);
    let line_start = |at: usize| text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = |at: usize| text[at..].find('\n').map_or(text.len(), |i| at + i);
    let (mut start, mut end) = (line_start(offset), line_end(offset));
    if is_blank(&text[start..end]) {
        return start..start;
    }
    while start > 0 {
        let previous = line_start(start - 1);
        if is_blank(&text[previous..start]) {
            break;
        }
        start = previous;
    }
    while end < text.len() {
        let next = line_end(end + 1);
        if is_blank(&text[end + 1..next]) {
            break;
        }
        end = next;
    }
    if text[start..end].ends_with('\r') {
        end -= 1;
    }
    start..end
}

/// An environment in the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment {
    pub name: String,
    /// From `\begin` to the end of `\end{…}`.
    pub range: Range<usize>,
}

/// The environments of `text` outside comments, in the order they begin.
/// Unbalanced ones are left out.
pub fn environments(text: &str) -> Vec<Environment> {
    let mut open: Vec<(String, usize)> = Vec::new();
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'%' => at = text[at..].find('\n').map_or(text.len(), |i| at + i),
            b'\\' => {
                let rest = &text[at..];
                if let Some((name, len)) = delimiter(rest, "\\begin{") {
                    open.push((name.to_owned(), at));
                    at += len;
                } else if let Some((name, len)) = delimiter(rest, "\\end{") {
                    at += len;
                    if let Some(index) = open.iter().rposition(|(opened, _)| opened == name) {
                        let (name, start) = open.swap_remove(index);
                        open.truncate(index);
                        found.push(Environment { name, range: start..at });
                    }
                } else {
                    // An escaped character, such as `\%`.
                    at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                }
            }
            _ => at += 1,
        }
    }
    found.sort_by_key(|environment| environment.range.start);
    found
}

fn delimiter<'a>(rest: &'a str, opening: &str) -> Option<(&'a str, usize)> {
    let body = rest.strip_prefix(opening)?;
    let close = body.find('}')?;
    Some((&body[..close], opening.len() + close + 1))
}

/// The largest character boundary at or before `offset`.
pub fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// The 1-based line `offset` is on.
pub fn line_of(text: &str, offset: usize) -> u32 {
    text.as_bytes()[..offset.min(text.len())].iter().filter(|b| **b == b'\n').count() as u32 + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paragraph_ends_at_blank_lines() {
        let text = "One.\n\n\\begin{theorem}\nEvery é.\n\\end{theorem}\n  \nLast";
        let inside = text.find("Every").unwrap();
        assert_eq!(&text[paragraph_at(text, inside)], "\\begin{theorem}\nEvery é.\n\\end{theorem}");
        assert_eq!(&text[paragraph_at(text, 0)], "One.");
        assert_eq!(&text[paragraph_at(text, text.len())], "Last");
        assert_eq!(paragraph_at(text, 5), 5..5);
        let windows = text.replace('\n', "\r\n");
        let inside = windows.find("Every").unwrap();
        assert_eq!(&windows[paragraph_at(&windows, inside)], "\\begin{theorem}\r\nEvery é.\r\n\\end{theorem}");
        assert_eq!(&windows[paragraph_at(&windows, 0)], "One.");
    }

    #[test]
    fn environments_nest_and_skip_comments() {
        let text = "\\begin{a}x % \\end{a}\n\\begin{b}50\\% y\\end{b}\\end{a}\\begin{c}";
        let found = environments(text);
        let names: Vec<(&str, &str)> = found.iter().map(|e| (e.name.as_str(), &text[e.range.clone()])).collect();
        assert_eq!(names[1], ("b", "\\begin{b}50\\% y\\end{b}"));
        assert_eq!(names[0].0, "a");
        assert_eq!(names.len(), 2);
    }
}
