//! Where a text and a newer one of it differ, and where a place of the first is in
//! the second. What another program wrote comes in by this, so that nothing moves
//! that did not change.

use std::ops::Range;

use exposition_workspace::history::compare::{self, Row};

/// What makes one text into another, a stretch of the first for each place.
pub struct Differences<'a> {
    before: &'a str,
    after: &'a str,
    /// In their order, with what is there afterwards.
    pub stretches: Vec<(Range<usize>, &'a str)>,
}

impl<'a> Differences<'a> {
    /// Two changes far apart are two stretches. What is between them is the same.
    pub fn between(before: &'a str, after: &'a str) -> Self {
        let (old, new): (Vec<&str>, Vec<&str>) =
            (before.split_inclusive('\n').collect(), after.split_inclusive('\n').collect());
        let mut stretches = Vec::new();
        // Up to here both are gone through, and up to there they differ.
        let (mut from, mut to) = ((0, 0), (0, 0));
        for row in compare::lines(&old, &new).into_iter().map(Some).chain([None]) {
            match row {
                Some(Row::Removed(line)) => to.0 += old[line].len(),
                Some(Row::Added(line)) => to.1 += new[line].len(),
                same => {
                    in_lines(from.0, &before[from.0..to.0], &after[from.1..to.1], &mut stretches);
                    if let Some(Row::Same(line, _)) = same {
                        to = (to.0 + old[line].len(), to.1 + old[line].len());
                    }
                    from = to;
                }
            }
        }
        Self { before, after, stretches }
    }

    /// All of it is another text, whatever stayed.
    pub fn all(before: &'a str, after: &'a str) -> Self {
        Self { before, after, stretches: vec![(0..before.len(), after)] }
    }

    /// Where a place is afterwards. It stays at its text. If that is what changed, it
    /// keeps its line and its column as far as they exist.
    pub fn place(&self, place: usize) -> usize {
        let (mut old, mut new) = (0, 0);
        for (range, text) in &self.stretches {
            let start = new + range.start - old;
            // A caret at the start of a line goes along with it when lines come above.
            let is_line = self.before[..range.start].ends_with('\n') || range.start == 0;
            let goes_along = range.is_empty() && is_line && text.ends_with('\n') && place < self.before.len();
            if place < range.start || place == range.start && !goes_along {
                break;
            }
            if place < range.end {
                return self.within(range.start, start, start + text.len(), place);
            }
            (old, new) = (range.end, start + text.len());
        }
        new + place - old
    }

    /// The same for a place in the stretch from `old`, which is from `new` to `end` now.
    fn within(&self, old: usize, new: usize, end: usize, place: usize) -> usize {
        let line = |text: &str, place: usize| text[..place].rfind('\n').map_or(0, |at| at + 1);
        let column = self.before[line(self.before, place)..place].chars().count();
        let below = self.before[old..place].matches('\n').count();
        let ends = self.after[new..end].match_indices('\n').map(|(at, _)| new + at + 1);
        let start = ends.take(below).last().unwrap_or_else(|| line(self.after, new));
        let text = self.after[start..].split(['\r', '\n']).next().unwrap_or_default();
        start + text.char_indices().nth(column).map_or(text.len(), |(at, _)| at)
    }
}

/// What differs in some lines from `at` on that came in the place of others. As many
/// as there were are taken for the same ones.
fn in_lines<'a>(mut at: usize, before: &str, after: &'a str, stretches: &mut Vec<(Range<usize>, &'a str)>) {
    let (old, new): (Vec<&str>, Vec<&str>) =
        (before.split_inclusive('\n').collect(), after.split_inclusive('\n').collect());
    let is_paired = old.len() == new.len();
    let pairs = if is_paired { old.into_iter().zip(new).collect() } else { vec![(before, after)] };
    for (old, new) in pairs {
        if old != new {
            let (range, text) = difference(old, new, is_paired);
            stretches.push((at + range.start..at + range.end, text));
        }
        at += old.len();
    }
}

/// The one stretch in which two texts differ, and what the second has there. They
/// may end alike by chance, and then both have it up to their ends.
fn difference<'a>(before: &str, after: &'a str, end_alike: bool) -> (Range<usize>, &'a str) {
    let pairs = |(one, other): &(char, char)| one == other;
    let same = |pairs: &mut dyn Iterator<Item = (char, char)>| pairs.map(|(sign, _)| sign.len_utf8()).sum::<usize>();
    let mut start = same(&mut before.chars().zip(after.chars()).take_while(pairs));
    // A line end is one sign.
    if before[..start].ends_with('\r') {
        start -= 1;
    }
    if !end_alike {
        return (start..before.len(), &after[start..]);
    }
    let (old, new) = (&before[start..], &after[start..]);
    let mut end = same(&mut old.chars().rev().zip(new.chars().rev()).take_while(pairs));
    let is_cut = [old, new].iter().any(|text| text[..text.len() - end].ends_with('\r'));
    if is_cut && old[old.len() - end..].starts_with('\n') {
        end -= 1;
    }
    (start..before.len() - end, &new[..new.len() - end])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the caret, a `|` in the first text, is in the second.
    fn moved(before: &str, after: &str) -> String {
        let at = before.find('|').unwrap();
        let before = before.replace('|', "");
        let differences = Differences::between(&before, after);
        let mut made = String::new();
        let mut done = 0;
        for (range, text) in &differences.stretches {
            made += &before[done..range.start];
            made += text;
            done = range.end;
        }
        assert_eq!(made + &before[done..], after);
        let at = differences.place(at);
        format!("{}|{}", &after[..at], &after[at..])
    }

    #[test]
    fn a_place_between_two_changes_stays_at_its_text() {
        let after = "ONE\nmore\ntwo\nthree\nfour\n";
        assert_eq!(moved("one\ntwo\nth|ree\nfive\n", after), "ONE\nmore\ntwo\nth|ree\nfour\n");
        assert_eq!(moved("one\ntwo\nthree\nfive\n|", after), "ONE\nmore\ntwo\nthree\nfour\n|");
        assert_eq!(moved("on|e\ntwo\nthree\nfive\n", after), "ON|E\nmore\ntwo\nthree\nfour\n");
        let (before, after) = ("a\r\nb\r\nc\r\n", "A\r\nb\r\nC\r\n");
        assert_eq!(Differences::between(before, after).stretches, [(0..1, "A"), (6..7, "C")]);
        let (before, after) = ("a\r\nb\n", "a\nb\r\n");
        assert_eq!(Differences::between(before, after).stretches, [(1..3, "\n"), (4..5, "\r\n")]);
        assert_eq!(moved("one of two| of three\nx\n", "one or two of three\ny\n"), "one or two| of three\ny\n");
    }

    #[test]
    fn a_place_in_what_changed_keeps_its_line_and_column() {
        assert_eq!(moved("a\nlönger line|\nb\n", "a\nß\nb\n"), "a\nß|\nb\n");
        assert_eq!(moved("a\none\ntwo th|ree\nb\n", "a\nuno\ndos tres\nb\n"), "a\nuno\ndos tr|es\nb\n");
        assert_eq!(moved("a\none\ntwo\nthr|ee", "a\nx"), "a\nx|");
        assert_eq!(moved("a|", ""), "|");
    }

    #[test]
    fn lines_that_come_above_push_the_caret_down_with_its_line() {
        assert_eq!(moved("a\n|b\n", "a\nnew\nb\n"), "a\nnew\n|b\n");
        assert_eq!(moved("a\n|b\n", "a\n% b\n"), "a\n|% b\n");
        // What is added at the end leaves it where the text ended.
        assert_eq!(moved("a\n|", "a\nnew\n"), "a\n|new\n");
        assert_eq!(moved("a|", "ab"), "a|b");
    }

    #[test]
    fn other_line_ends_leave_a_place_in_its_line() {
        let (before, after) = ("one\ntwo\nthree\n", "one\r\ntwo\r\nthree\r\n");
        let differences = Differences::all(before, after);
        assert_eq!([0, 6, 9, 14].map(|place| differences.place(place)), [0, 7, 11, 17]);
    }
}
