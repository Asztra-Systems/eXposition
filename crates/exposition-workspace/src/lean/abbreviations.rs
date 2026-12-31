//! Names for the characters Lean uses that keyboards lack, typed after a
//! backslash: `\alpha`, `\le`, `\R`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// A name and its character on each line. `$` is where the caret goes, if not
/// to the end. `ABBREVIATIONS.md` says where the table comes from, with its
/// license.
const TABLE: &str = include_str!("abbreviations.txt");

fn table() -> &'static BTreeMap<&'static str, &'static str> {
    static PARSED: OnceLock<BTreeMap<&str, &str>> = OnceLock::new();
    PARSED.get_or_init(|| TABLE.lines().filter_map(|line| line.split_once(' ')).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// What was typed can still become a name, or a longer one.
    Wait,
    /// Put `before` and then `after` in the place of the backslash and the
    /// `typed` bytes behind it, with the caret between the two.
    Replace { typed: usize, before: &'static str, after: &'static str },
    /// It is not one.
    Stop,
}

/// What to do with the text typed after a backslash. `done` says that nothing
/// more will be typed.
pub fn step(typed: &str, done: bool) -> Step {
    // Names with a common start are neighbours, the start itself first.
    let mut from = table().range(typed..).map(|(name, _)| *name).skip_while(|name| *name == typed);
    if !done && from.next().is_some_and(|name| name.starts_with(typed)) {
        return Step::Wait;
    }
    let ends = typed.char_indices().map(|(at, c)| at + c.len_utf8()).rev();
    let known = ends.into_iter().find_map(|end| Some((end, *table().get(&typed[..end])?)));
    known.map_or(Step::Stop, |(typed, symbol)| {
        let (before, after) = symbol.split_once('$').unwrap_or((symbol, ""));
        Step::Replace { typed, before, after }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replaced(typed: usize, before: &'static str) -> Step {
        Step::Replace { typed, before, after: "" }
    }

    #[test]
    fn a_name_is_replaced_as_soon_as_no_longer_one_can_follow() {
        for wait in ["", "a", "alph", "le", "R", "an", "in", "<"] {
            assert_eq!(step(wait, false), Step::Wait, "{wait}");
        }
        assert_eq!(step("alpha", false), replaced(5, "α"));
        assert_eq!(step("and", false), replaced(3, "∧"));
        assert_eq!(step("leq", false), replaced(3, "≤"));
        assert_eq!(step("\\", false), replaced(1, "\\"));
    }

    #[test]
    fn what_cannot_belong_to_a_name_ends_it() {
        // The character that ended it stays in the text.
        assert_eq!(step("le ", false), replaced(2, "≤"));
        assert_eq!(step("R)", false), replaced(1, "ℝ"));
        assert_eq!(step("R", true), replaced(1, "ℝ"));
        assert_eq!(step("alx", false), Step::Replace { typed: 1, before: "α", after: "" });
        assert_eq!(step("?", false), Step::Stop);
        assert_eq!(step("", true), Step::Stop);
    }

    #[test]
    fn the_caret_goes_between_brackets() {
        assert_eq!(step("<>", false), Step::Replace { typed: 2, before: "⟨", after: "⟩" });
    }

    #[test]
    fn every_line_of_the_table_is_read() {
        assert_eq!(table().len(), TABLE.lines().count());
        assert!(table().iter().all(|(name, symbol)| !name.is_empty() && !symbol.is_empty()));
    }
}
