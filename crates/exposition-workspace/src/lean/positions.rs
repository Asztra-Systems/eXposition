//! Places in a text as the language server counts them: by lines, and within a
//! line by UTF-16 code units. Offsets are bytes everywhere else.
//!
//! The server reads `\r\n` as `\n`, so a line ends before its `\r` here too.

use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::changes::Splice;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    pub start: Position,
    pub end: Position,
}

/// A text with the starts of its lines, for converting many places at once.
pub struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub fn of(text: &'a str) -> Self {
        let starts = std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect();
        Self { text, starts }
    }

    /// Where the content of a line ends.
    fn end(&self, line: usize) -> usize {
        let Some(next) = self.starts.get(line + 1) else { return self.text.len() };
        let start = self.starts[line];
        start + self.text[start..next - 1].trim_end_matches('\r').len()
    }

    /// The place of a byte offset.
    pub fn position(&self, offset: usize) -> Position {
        let line = self.starts.partition_point(|start| *start <= offset) - 1;
        let before = &self.text[self.starts[line]..offset.min(self.end(line))];
        Position { line: line as u32, character: before.encode_utf16().count() as u32 }
    }

    /// The byte offset of a place. One past the end of its line means that
    /// end, and one past the last line means the end of the text.
    pub fn offset(&self, position: Position) -> usize {
        let line = position.line as usize;
        let Some(&start) = self.starts.get(line) else { return self.text.len() };
        let content = &self.text[start..self.end(line)];
        let mut units = 0;
        let past = content.char_indices().find(|(_, c)| {
            units += c.len_utf16();
            units > position.character as usize
        });
        start + past.map_or(content.len(), |(at, _)| at)
    }

    pub fn range(&self, span: Span) -> Range<usize> {
        let start = self.offset(span.start);
        start..self.offset(span.end).max(start)
    }
}

/// An edit as the server wants to be told about it. `splices` made `after`
/// out of `before`. Each change counts in the text that those before it in the
/// list left, so the last one comes first.
pub fn content_changes(before: &str, after: &str, splices: &[Splice]) -> Vec<Value> {
    let splits = |text: &str, at: usize| text[..at].ends_with('\r') && text[at..].starts_with('\n');
    let lines = Lines::of(before);
    let mut grown = 0;
    let mut changes = Vec::with_capacity(splices.len());
    for Splice { range, new_len } in splices {
        let start = range.start.strict_add_signed(grown);
        let new = start..start + new_len;
        if [range.start, range.end].iter().any(|at| splits(before, *at))
            || splits(after, new.start)
            || splits(after, new.end)
        {
            // The server has no place between the two halves of a line ending.
            return vec![json!({ "text": after })];
        }
        let span = Span { start: lines.position(range.start), end: lines.position(range.end) };
        changes.push(json!({ "range": span, "text": &after[new] }));
        grown += *new_len as isize - range.len() as isize;
    }
    changes.reverse();
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: u32, character: u32) -> Position {
        Position { line, character }
    }

    #[test]
    fn columns_count_utf16_units_and_lines_end_before_their_ending() {
        // 𝔽 takes four bytes and two units.
        let unix = "variable (𝔽 : Type) -- α ≤ β\nexample : ∀ x ∈ S, x = x\n";
        for text in [unix.to_owned(), unix.replace('\n', "\r\n")] {
            let lines = Lines::of(&text);
            let colon = text.find(": Type").unwrap();
            assert_eq!(lines.position(colon), at(0, 13));
            assert_eq!(lines.offset(at(0, 13)), colon);
            let member = text.find('∈').unwrap();
            assert_eq!(lines.position(member), at(1, 14));
            assert_eq!(lines.offset(at(1, 14)), member);
            // Between the two units of a character: its start.
            assert_eq!(lines.offset(at(0, 11)), text.find('𝔽').unwrap());
            // Past the end of a line, and past the last one.
            assert_eq!(lines.offset(at(0, 999)), text.find(['\r', '\n']).unwrap());
            assert_eq!(lines.offset(at(9, 0)), text.len());
            // Every boundary of a character goes there and back.
            for (offset, c) in text.char_indices().filter(|(_, c)| *c != '\n' || !text.contains('\r')) {
                assert_eq!(lines.offset(lines.position(offset)), offset, "{c:?} at {offset}");
            }
            assert_eq!(lines.position(text.len()), at(2, 0));
        }
    }

    /// Edit a text the way the server does.
    fn replay(text: &str, changes: &[Value]) -> String {
        changes.iter().fold(text.replace("\r\n", "\n"), |mut text, change| {
            let new = change["text"].as_str().unwrap().replace("\r\n", "\n");
            match serde_json::from_value::<Span>(change["range"].clone()) {
                Ok(span) => text.replace_range(Lines::of(&text).range(span), &new),
                Err(_) => text = new,
            }
            text
        })
    }

    #[test]
    fn the_server_ends_up_with_the_same_text() {
        let before = "theorem t (𝔽 : Type) : ℕ := by\r\n  simp\r\n  exact h\r\n";
        let name = before.find('𝔽').unwrap();
        let simp = before.find("simp").unwrap();
        let line_break = before.find("\r\n  exact").unwrap();
        type Edits<'a> = Vec<(Range<usize>, &'a str)>;
        let cases: [(&str, Edits); 5] = [
            ("one edit after a wide character", vec![(simp..simp + 4, "omega")]),
            (
                "several at once",
                vec![(name..name + 4, "K"), (simp..simp, "norm_"), (line_break + 4..line_break + 9, "apply")],
            ),
            ("a line is joined to the next", vec![(line_break..line_break + 4, "; ")]),
            ("a line is split", vec![(simp + 4..simp + 4, "\r\n  ring")]),
            ("half of a line ending goes", vec![(line_break..line_break + 1, "")]),
        ];
        for (what, edits) in cases {
            let splices: Vec<_> = edits.iter().map(|(range, new)| Splice::new(range.clone(), new.len())).collect();
            let mut after = before.to_owned();
            edits.iter().rev().for_each(|(range, new)| after.replace_range(range.clone(), new));
            let changes = content_changes(before, &after, &splices);
            assert_eq!(replay(before, &changes), after.replace("\r\n", "\n"), "{what}");
        }
    }
}
