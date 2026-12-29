//! A theorem found by its name, and the step of its proof to look at.
//!
//! This reads the text as it is now. What the proof means is for Lean to say.

use std::ops::Range;

use super::code::{self, Masked};

/// A named declaration with a tactic proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub range: Range<usize>,
    /// The last tactic of the proof. The goal before it is what is left to
    /// prove there.
    pub closing: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    One(Declaration),
    Nothing,
    /// This many declarations have the name.
    Several(usize),
    /// It has no `by` with a tactic after it.
    NoTactic,
}

/// Find the declaration called `name`, which may leave out the namespaces.
pub fn find(text: &str, name: &str) -> Found {
    let code = Masked::of(text);
    let is_meant = |full: &str| {
        full == name || full.strip_suffix(name).is_some_and(|rest| rest.ends_with('.') && !name.is_empty())
    };
    let found: Vec<_> = code::declarations(&code).into_iter().filter(|found| is_meant(&found.name)).collect();
    match &found[..] {
        [] => Found::Nothing,
        [only] => closing(&code.text, &only.range)
            .map_or(Found::NoTactic, |closing| Found::One(Declaration { range: only.range.clone(), closing })),
        several => Found::Several(several.len()),
    }
}

/// The last tactic after the first `by` of a declaration.
fn closing(code: &str, declaration: &Range<usize>) -> Option<Range<usize>> {
    let text = &code[declaration.clone()];
    let body = text.find(":=")? + 2;
    let is_part = |c: char| c.is_alphanumeric() || "_'.".contains(c);
    let by = text[body..]
        .match_indices("by")
        .map(|(at, _)| body + at)
        .find(|at| !text[..*at].ends_with(is_part) && !text[at + 2..].starts_with(is_part))?;
    let proof = &text[by + 2..];
    let end = by + 2 + proof.trim_end().len();
    let line = text[..end].rfind('\n').map_or(0, |at| at + 1).max(by + 2);
    let tactic = text[line..end].trim_start_matches([' ', '\t', '·']);
    (!tactic.is_empty()).then(|| declaration.start + end - tactic.len()..declaration.start + end)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "import Mathlib.Basic.Real.Basic

/-- theorem B is mentioned here, and /- nested -/ too. -/
theorem A (x y : ℝ) (h : x ≤ y) : 0 ≤ y - x ∧ 0 ≤ x ^ 2 := by
  constructor
  · exact sub_nonneg.mpr h
  · exact sq_nonneg x

-- theorem B := by simp
/-- Addition commutes. -/
@[simp] protected theorem B (m n : ℕ) :
    m + n = n + m := by
  apply Eq.symm
  exact Nat.add_comm n m -- the end

  -- theorem A again

namespace Deep
lemma C : \"by theorem B\" = \"by theorem B\" := by rfl
def D : ℕ := 3
end Deep
";

    fn closing(text: &str, name: &str) -> String {
        match find(text, name) {
            Found::One(found) => text[found.closing].to_owned(),
            other => panic!("{name}: {other:?}"),
        }
    }

    #[test]
    fn the_last_tactic_of_a_named_proof_is_found() {
        for text in [FILE.to_owned(), FILE.replace('\n', "\r\n")] {
            assert_eq!(closing(&text, "A"), "exact sq_nonneg x");
            assert_eq!(closing(&text, "B"), "exact Nat.add_comm n m");
            assert_eq!(closing(&text, "C"), "rfl");
            assert_eq!(closing(&text, "Deep.C"), "rfl");
            assert_eq!(find(&text, "D"), Found::NoTactic);
            assert_eq!(find(&text, "E"), Found::Nothing);
            assert_eq!(find(&text, ""), Found::Nothing);
        }
    }

    #[test]
    fn a_name_that_two_declarations_have_is_not_decided() {
        let text = format!("{FILE}\ntheorem Other.B : True := by\n  trivial\n");
        assert_eq!(find(&text, "B"), Found::Several(2));
        assert_eq!(closing(&text, "Other.B"), "trivial");
    }
}
