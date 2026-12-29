//! The names under the caret: which part was typed, and which part a
//! suggestion takes the place of.

use std::ops::Range;

use super::session::Completion;

/// More suggestions than this are of no use to anyone.
const SUGGESTIONS: usize = 200;

/// Whether a character can belong to a Lean name. The dot joins its parts.
pub fn is_part(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '\'' | '.' | '!' | '?') || ('₀'..='ₜ').contains(&c)
}

/// The name that ends at `at`, which is empty after anything else.
pub fn before(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].char_indices().rev().take_while(|(_, c)| is_part(*c)).last();
    start.map_or(at, |(start, _)| start)..at
}

/// The name or the sign at `at`, such as one under the pointer. Empty between
/// words.
pub fn around(text: &str, at: usize) -> Range<usize> {
    let start = before(text, at).start;
    let end = text[at..].find(|c| !is_part(c)).map_or(text.len(), |len| at + len);
    match text[at..].chars().next() {
        Some(c) if !is_part(c) && !c.is_whitespace() => at..at + c.len_utf8(),
        Some(c) if is_part(c) => start..end,
        _ => at..at,
    }
}

/// The part of a name that is still being typed.
pub fn typed(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or_default()
}

/// Where in `name` the text begins that `label` takes the place of. Lean
/// gives the last part alone when the parts before it are typed, and the whole
/// name otherwise.
pub fn replaced(name: &str, label: &str) -> usize {
    let own = name.len() - typed(name).len();
    let around = name[..own].trim_end_matches('.');
    let whole = !around.is_empty() && label.contains('.') && label.starts_with(around);
    if whole { 0 } else { own }
}

/// The best of the names that fit, best first. The server's own order means
/// nothing.
pub fn rank(mut found: Vec<Completion>, typed: &str) -> Vec<Completion> {
    let lower = typed.to_lowercase();
    found.sort_by_cached_key(|item| {
        let own = item.label.rsplit('.').next().unwrap_or_default();
        let fit = if item.label.starts_with(typed) {
            0
        } else if own.starts_with(typed) {
            1
        } else if own.to_lowercase().starts_with(&lower) {
            2
        } else if item.label.to_lowercase().contains(&lower) {
            3
        } else {
            4
        };
        (item.deprecated, fit, item.label.len(), item.label.clone())
    });
    found.truncate(SUGGESTIONS);
    found
}

/// What is left of ranked suggestions once more is typed: those that have its
/// characters in this order.
pub fn narrow(found: &[Completion], typed: &str) -> Vec<Completion> {
    let typed_lower = typed.to_lowercase();
    let fits = |item: &&Completion| {
        let label = item.label.to_lowercase();
        let mut rest = label.chars();
        typed_lower.chars().all(|c| rest.any(|other| other == c))
    };
    rank(found.iter().filter(fits).cloned().collect(), typed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_that_start_with_what_was_typed_come_first() {
        let item = |label: &str| Completion { label: label.into(), kind: 23, deprecated: false, item: "{}".into() };
        let old = Completion { deprecated: true, ..item("sq_nonneg_old") };
        let found = vec![
            item("Std.Rio.is_requested_nonneg"),
            old,
            item("Int.sq_nonneg"),
            item("sq_nonneg_of_something"),
            item("sq_nonneg"),
            item("Sq_nonneg'"),
        ];
        let labels: Vec<_> = rank(found, "sq_n").into_iter().map(|item| item.label).collect();
        assert_eq!(
            labels,
            [
                "sq_nonneg",
                "sq_nonneg_of_something",
                "Int.sq_nonneg",
                "Sq_nonneg'",
                "Std.Rio.is_requested_nonneg",
                "sq_nonneg_old"
            ]
        );
        assert_eq!(rank(vec![item("add_comm"); 5000], "").len(), SUGGESTIONS);
    }

    #[test]
    fn typing_on_leaves_the_names_that_still_fit() {
        let item = |label: &str| Completion { label: label.into(), kind: 23, deprecated: false, item: "{}".into() };
        let found = [item("sub_nonneg"), item("Nat.sub_one"), item("sum_comm")];
        let left = |typed: &str| narrow(&found, typed).into_iter().map(|item| item.label).collect::<Vec<_>>();
        assert_eq!(left("sub_n"), ["sub_nonneg", "Nat.sub_one"]);
        assert_eq!(left("SUBNN"), ["sub_nonneg"]);
        assert_eq!(left("sux"), [""; 0]);
        assert_eq!(left("").len(), 3);
    }

    #[test]
    fn a_name_reaches_back_to_what_cannot_be_part_of_one() {
        let name = |text: &str| text[before(text, text.len())].to_owned();
        assert_eq!(name("  exact Nat.add_c"), "Nat.add_c");
        assert_eq!(name("𝔽 h₁'"), "h₁'");
        assert_eq!(name("(x : ℝ).sq"), ".sq");
        assert_eq!(name("exact "), "");
        assert_eq!(name("αβ"), "αβ");
        assert_eq!(before("add comm", 2), 0..2);
    }

    #[test]
    fn the_pointer_is_over_a_name_or_a_sign() {
        let over = |text: &str, at: usize| text[around(text, at)].to_owned();
        assert_eq!(over("h : Nat.succ ≤ y", 6), "Nat.succ");
        assert_eq!(over("h : Nat.succ ≤ y", 13), "≤");
        assert_eq!(over("h : Nat.succ ≤ y", 12), "");
        assert_eq!(over("hk", 2), "");
    }

    #[test]
    fn a_suggestion_replaces_what_it_stands_for() {
        assert_eq!(replaced("Nat.add_c", "add_comm"), 4);
        assert_eq!(replaced("sq_nonn", "Int.sq_nonneg"), 0);
        assert_eq!(replaced("sub_n", "sub_nonneg"), 0);
        assert_eq!(replaced("h.", "left"), 2);
        assert_eq!(replaced("Nat.add_c", "Nat.add_comm"), 0);
        assert_eq!(replaced("Real.sq", "NNReal.sqrt.foo"), 5);
    }
}
