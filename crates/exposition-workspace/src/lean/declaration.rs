//! A theorem found by its name, and the step of its proof to look at.
//!
//! This reads the text as it is now. It knows enough of Lean's surface to skip
//! comments and strings and to see where a declaration ends; what the proof
//! means is for Lean to say.

use std::ops::Range;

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
    let code = code_only(text);
    let mut namespaces: Vec<&str> = Vec::new();
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut current: Option<usize> = None;
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let (start, words) = (at, Words(line));
        at += line.len();
        if !begins_command(line) {
            continue;
        }
        // Something new begins, so the declaration before it is over.
        if let Some(from) = current.take() {
            found.push(from..start);
        }
        let mut words = words.skip_while(|word| word.starts_with('@') || MODIFIERS.contains(word));
        match words.next() {
            Some("namespace") => namespaces.extend(words.next()),
            // It closes a section as well, which is on the list with no name.
            Some("section") => namespaces.push(""),
            Some("end") => drop(namespaces.pop()),
            Some(word) if DECLARATIONS.contains(&word) => {
                let Some(own) = words.next() else { continue };
                let around = namespaces.iter().filter(|name| !name.is_empty());
                let full = around.copied().chain([own]).collect::<Vec<_>>().join(".");
                if !name.is_empty() && (full == name || full.strip_suffix(name).is_some_and(|rest| rest.ends_with('.')))
                {
                    current = Some(start);
                }
            }
            _ => {}
        }
    }
    found.extend(current.map(|from| from..code.len()));
    match &found[..] {
        [] => Found::Nothing,
        [range] => closing(&code, range).map_or(Found::NoTactic, |closing| {
            Found::One(Declaration { range: range.start..range.start + code[range.clone()].trim_end().len(), closing })
        }),
        several => Found::Several(several.len()),
    }
}

const DECLARATIONS: &[&str] =
    &["theorem", "lemma", "def", "abbrev", "instance", "opaque", "axiom", "structure", "inductive"];
const MODIFIERS: &[&str] =
    &["private", "protected", "public", "noncomputable", "partial", "unsafe", "nonrec", "scoped", "local", "meta"];

/// Whether a line begins a command. What belongs to the one before is indented,
/// or is one of these.
fn begins_command(line: &str) -> bool {
    let word = Words(line).next().unwrap_or_default();
    line.starts_with(|c: char| c.is_alphabetic() || c == '@' || c == '#')
        && !matches!(word, "where" | "by" | "with" | "termination_by" | "decreasing_by")
}

/// The names, keywords and attributes of a line.
struct Words<'a>(&'a str);

impl<'a> Iterator for Words<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let rest = self.0.trim_start();
        let end = if rest.starts_with("@[") {
            rest.find(']').map_or(rest.len(), |at| at + 1)
        } else {
            let part = |c: char| c.is_alphanumeric() || "_'.!?«»".contains(c);
            let len = rest.find(|c: char| !part(c)).unwrap_or(rest.len());
            // Anything else counts as a word of one character.
            len.max(rest.chars().next()?.len_utf8())
        };
        let (word, rest) = rest.split_at(end);
        self.0 = rest;
        Some(word)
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

/// The text with spaces in the place of comments and of what is in strings, so
/// that every offset stays what it was.
fn code_only(text: &str) -> String {
    let mut code = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let len = if rest.starts_with("--") {
            rest.find(['\r', '\n']).unwrap_or(rest.len())
        } else if rest.starts_with("/-") {
            comment(rest)
        } else if c == '"' {
            string(rest)
        } else {
            // A quotation mark as a character is not the start of a string.
            let len = if rest.starts_with("'\"'") { 3 } else { c.len_utf8() };
            code.push_str(&rest[..len]);
            rest = &rest[len..];
            continue;
        };
        let (hidden, after) = rest.split_at(len);
        hidden.chars().for_each(|c| match c {
            '\r' | '\n' => code.push(c),
            c => code.extend(std::iter::repeat_n(' ', c.len_utf8())),
        });
        rest = after;
    }
    code
}

/// The length of a block comment, with those inside it.
fn comment(text: &str) -> usize {
    let mut depth = 0;
    let mut at = 0;
    while at < text.len() {
        if text[at..].starts_with("/-") {
            (depth, at) = (depth + 1, at + 2);
        } else if text[at..].starts_with("-/") {
            (depth, at) = (depth - 1, at + 2);
            if depth == 0 {
                return at;
            }
        } else {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    text.len()
}

fn string(text: &str) -> usize {
    let mut escaped = false;
    let end = text.char_indices().skip(1).find(|(_, c)| {
        let ends = *c == '"' && !escaped;
        escaped = *c == '\\' && !escaped;
        ends
    });
    end.map_or(text.len(), |(at, _)| at + 1)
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
