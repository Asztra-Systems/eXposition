//! How Lean is set: its font, and the colours of its source and of its goals.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use exposition_workspace::lean::names;
use floem::prelude::*;
use floem::text::{Attrs, AttrsList, FamilyOwned, FontStyle, FontWeight};
use floem::views::editor::EditorStyle;
use floem::views::editor::core::buffer::rope_text::RopeText;
use floem::views::editor::id::EditorId;
use floem::views::editor::layout::TextLayoutLine;
use floem::views::editor::text::{Document, Styling};

use crate::theme;
use crate::wrapping::break_wide_words;

pub const ROW: f32 = 20.0;

/// The keywords of each line that Lean told of, by what the line says.
pub type Words = Rc<RefCell<HashMap<String, Vec<Range<usize>>>>>;

pub struct LeanStyle {
    document: Rc<dyn Document>,
    words: Words,
    family: Vec<FamilyOwned>,
    /// How many block comments deep each line begins, for one state of the text.
    comments: RefCell<(u64, Vec<u32>)>,
}

impl LeanStyle {
    pub fn new(document: Rc<dyn Document>, words: Words) -> Self {
        Self { document, words, family: theme::families(theme::MONO), comments: RefCell::new((u64::MAX, Vec::new())) }
    }

    fn depth(&self, line: usize) -> u32 {
        let state = self.document.cache_rev().get_untracked();
        let mut comments = self.comments.borrow_mut();
        if comments.0 != state {
            let text = String::from(&self.document.text());
            let depths = text.split('\n').scan(0, |depth, line| {
                let start = *depth;
                *depth = tokens(line, start).1;
                Some(start)
            });
            *comments = (state, depths.collect());
        }
        comments.1.get(line).copied().unwrap_or(0)
    }
}

impl Styling for LeanStyle {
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

    fn apply_layout_styles(&self, id: EditorId, look: &EditorStyle, line: usize, made: &mut TextLayoutLine) {
        break_wide_words(self, id, look, line, made);
    }

    fn apply_attr_styles(&self, _: EditorId, _: &EditorStyle, line: usize, default: Attrs, attrs: &mut AttrsList) {
        attrs.clear_spans();
        let text = self.document.rope_text();
        if line <= text.last_line() {
            let content = text.line_content(line);
            let mut found = tokens(&content, self.depth(line)).0;
            if let Some(words) = self.words.borrow().get(content.trim_end_matches(['\r', '\n'])) {
                let is_new = |word: &&Range<usize>| {
                    found.iter().all(|(known, _)| known.end <= word.start || word.end <= known.start)
                };
                let new: Vec<_> = words.iter().filter(is_new).map(|word| (word.clone(), Token::Keyword)).collect();
                found.extend(new);
            }
            paint(&found, &default, attrs);
        }
    }
}

fn paint(tokens: &[(Range<usize>, Token)], default: &Attrs, attrs: &mut AttrsList) {
    for (range, token) in tokens {
        let span = default.clone();
        attrs.add_span(
            range.clone(),
            match token {
                Token::Keyword => span.color(theme::info().text),
                Token::Name => span.color(theme::accent_text()),
                Token::Sort => span.color(theme::warning().text),
                Token::Literal => span.color(theme::success().text),
                Token::Sorry => span.color(theme::danger().text).weight(FontWeight::MEDIUM),
                Token::Attribute => span.color(theme::muted()),
                Token::Comment => span.color(theme::subtle()).font_style(FontStyle::Italic),
            },
        );
    }
}

/// How goals are set. Each line tells by its start what it is.
pub struct GoalStyle {
    document: Rc<dyn Document>,
    family: Vec<FamilyOwned>,
    sans: Vec<FamilyOwned>,
}

/// The line above the type that a term should have.
pub const EXPECTED: &str = "Expected type";

impl GoalStyle {
    pub fn new(document: Rc<dyn Document>) -> Self {
        Self { document, family: theme::families(theme::MONO), sans: theme::families(theme::SANS) }
    }
}

impl Styling for GoalStyle {
    fn id(&self) -> u64 {
        0
    }

    fn font_size(&self, _: EditorId, _: usize) -> usize {
        13
    }

    fn line_height(&self, _: EditorId, _: usize) -> f32 {
        ROW
    }

    fn font_family(&self, _: EditorId, _: usize) -> Cow<'_, [FamilyOwned]> {
        Cow::Borrowed(&self.family)
    }

    fn apply_layout_styles(&self, id: EditorId, look: &EditorStyle, line: usize, made: &mut TextLayoutLine) {
        break_wide_words(self, id, look, line, made);
    }

    fn apply_attr_styles(&self, _: EditorId, _: &EditorStyle, line: usize, default: Attrs, attrs: &mut AttrsList) {
        attrs.clear_spans();
        let text = self.document.rope_text();
        if line > text.last_line() {
            return;
        }
        let content = text.line_content(line);
        let content = content.trim_end();
        let whole = 0..content.len();
        if content == EXPECTED {
            attrs.add_span(whole, default.family(&self.sans).font_size(12.0).color(theme::subtle()));
        } else if content.starts_with("case ") {
            attrs.add_span(whole, default.color(theme::subtle()));
        } else if content.starts_with('⊢') {
            let strong = default.color(theme::strong()).weight(FontWeight::SEMI_BOLD);
            attrs.add_span(whole, strong.clone());
            attrs.add_span(0..'⊢'.len_utf8(), strong.color(theme::accent_line()));
        } else {
            let (mut tokens, _) = tokens(content, 0);
            tokens.retain(|(_, token)| *token == Token::Sort);
            paint(&tokens, &default, attrs);
            attrs.add_span(0..hypotheses(content), default.color(theme::accent_text()));
        }
    }
}

/// The length of the names that a line of a goal introduces. Lines that go on
/// from the one before are indented.
fn hypotheses(line: &str) -> usize {
    if line.starts_with(char::is_whitespace) { 0 } else { line.find(" :").unwrap_or(0) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Keyword,
    /// What a declaration is called where it is made.
    Name,
    /// `Type`, `Prop` and `Sort`.
    Sort,
    Literal,
    /// A hole in a proof.
    Sorry,
    Attribute,
    Comment,
}

const DECLARATIONS: &[&str] =
    &["theorem", "lemma", "def", "abbrev", "structure", "class", "inductive", "axiom", "opaque"];
const KEYWORDS: &[&str] = &[
    "at",
    "by",
    "calc",
    "deriving",
    "do",
    "else",
    "end",
    "example",
    "export",
    "extends",
    "for",
    "from",
    "fun",
    "have",
    "if",
    "import",
    "in",
    "instance",
    "let",
    "local",
    "macro",
    "match",
    "mutual",
    "namespace",
    "noncomputable",
    "notation",
    "nonrec",
    "obtain",
    "open",
    "partial",
    "private",
    "protected",
    "public",
    "return",
    "scoped",
    "section",
    "set_option",
    "show",
    "suffices",
    "syntax",
    "then",
    "universe",
    "unsafe",
    "using",
    "variable",
    "where",
    "with",
];
/// Words that are tactics where one can begin, and may be names elsewhere.
const TACTICS: &[&str] = &[
    "aesop",
    "all_goals",
    "any_goals",
    "apply",
    "assumption",
    "by_cases",
    "by_contra",
    "case",
    "cases",
    "change",
    "clear",
    "constructor",
    "contradiction",
    "convert",
    "decide",
    "exact",
    "exfalso",
    "ext",
    "field_simp",
    "first",
    "funext",
    "gcongr",
    "generalize",
    "induction",
    "infer_instance",
    "intro",
    "intros",
    "left",
    "linarith",
    "next",
    "nlinarith",
    "norm_cast",
    "norm_num",
    "nth_rw",
    "omega",
    "positivity",
    "push_cast",
    "push_neg",
    "rcases",
    "refine",
    "rename_i",
    "repeat",
    "revert",
    "rfl",
    "right",
    "ring",
    "ring_nf",
    "rintro",
    "rw",
    "set",
    "simp",
    "simp_all",
    "simpa",
    "skip",
    "specialize",
    "split",
    "subst",
    "symm",
    "tauto",
    "trans",
    "trivial",
    "try",
    "unfold",
    "use",
];

/// The coloured parts of a line that begins `depth` block comments deep, and
/// how deep it ends.
fn tokens(line: &str, mut depth: u32) -> (Vec<(Range<usize>, Token)>, u32) {
    let mut found = Vec::new();
    // Whether a tactic can begin here, and whether a declaration gets its name.
    let (mut begins, mut names) = (true, false);
    let mut at = 0;
    while let Some(c) = line[at..].chars().next() {
        let start = at;
        let rest = &line[at..];
        if depth > 0 || rest.starts_with("/-") {
            while at < line.len() {
                let rest = &line[at..];
                let (step, change) = if rest.starts_with("/-") {
                    (2, 1)
                } else if rest.starts_with("-/") {
                    (2, -1)
                } else {
                    (rest.chars().next().map_or(1, char::len_utf8), 0)
                };
                at += step;
                depth = depth.saturating_add_signed(change);
                if depth == 0 {
                    break;
                }
            }
            found.push((start..at, Token::Comment));
            continue;
        }
        at += c.len_utf8();
        if c.is_whitespace() {
            continue;
        }
        let could_begin = std::mem::take(&mut begins);
        let token = if rest.starts_with("--") {
            at = start + rest.trim_end().len();
            Token::Comment
        } else if rest.starts_with("@[") {
            at = start + rest.find(']').map_or(rest.len(), |end| end + 1);
            begins = could_begin;
            Token::Attribute
        } else if c == '"' {
            let mut escaped = false;
            let end = rest.char_indices().skip(1).find(|(_, c)| {
                let ends = *c == '"' && !escaped;
                escaped = *c == '\\' && !escaped;
                ends
            });
            at = start + end.map_or(rest.len(), |(end, _)| end + 1);
            Token::Literal
        } else if c.is_ascii_digit() {
            at = start + rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '.').unwrap_or(rest.len());
            Token::Literal
        } else if c.is_alphabetic() || matches!(c, '_' | '#') {
            let part = |c: char| names::is_part(c) || c == '#';
            let word = rest[..rest.find(|c| !part(c)).unwrap_or(rest.len())].trim_end_matches('.');
            at = start + word.len().max(c.len_utf8());
            if std::mem::take(&mut names) {
                Token::Name
            } else if matches!(word, "sorry" | "admit") {
                Token::Sorry
            } else if matches!(word, "Type" | "Prop" | "Sort") {
                Token::Sort
            } else if DECLARATIONS.contains(&word) {
                names = true;
                Token::Keyword
            } else if KEYWORDS.contains(&word) || c == '#' || word == "λ" {
                begins = word == "by";
                Token::Keyword
            } else if could_begin && TACTICS.contains(&word) {
                begins = matches!(word, "all_goals" | "any_goals" | "first" | "repeat" | "try");
                Token::Keyword
            } else {
                continue;
            }
        } else if matches!(c, '∀' | '∃') {
            Token::Keyword
        } else {
            begins = matches!(c, '·' | ';' | '|') || (could_begin && c == '(');
            // After `=>` and `<;>`.
            begins |= c == '>' && line[..start].ends_with(['=', ';']);
            continue;
        };
        found.push((start..at, token));
    }
    (found, depth)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(line: &str) -> Vec<(&str, Token)> {
        tokens(line, 0).0.into_iter().map(|(range, token)| (&line[range], token)).collect()
    }

    #[test]
    fn a_line_is_split_into_its_coloured_parts() {
        use Token::*;
        assert_eq!(
            seen("theorem A (n : Type) : n = 2 := by simp -- easy\r"),
            [
                ("theorem", Keyword),
                ("A", Name),
                ("Type", Sort),
                ("2", Literal),
                ("by", Keyword),
                ("simp", Keyword),
                ("-- easy", Comment)
            ]
        );
        assert_eq!(seen("  · exact left h.symm; sorry"), [("exact", Keyword), ("sorry", Sorry)]);
        assert_eq!(seen("  constructor <;> simp"), [("constructor", Keyword), ("simp", Keyword)]);
        assert_eq!(seen("@[simp] lemma h₁' : 𝔽"), [("@[simp]", Attribute), ("lemma", Keyword), ("h₁'", Name)]);
        assert_eq!(seen("#check \"a \\\" b\""), [("#check", Keyword), ("\"a \\\" b\"", Literal)]);
        assert_eq!(seen("section."), [("section", Keyword)]);
    }

    #[test]
    fn a_block_comment_goes_on_until_all_of_it_is_closed() {
        let open = "/- é /- in -/";
        assert_eq!(tokens(open, 0), (vec![(0..open.len(), Token::Comment)], 1));
        assert_eq!(tokens("out -/ by", 1), (vec![(0..6, Token::Comment), (7..9, Token::Keyword)], 0));
    }

    #[test]
    fn the_names_of_a_goal_end_before_their_type() {
        assert_eq!(hypotheses("x y : ℝ"), 3);
        assert_eq!(hypotheses("n : ℕ := 3"), 1);
        assert_eq!(hypotheses("    f : g"), 0);
        assert_eq!(hypotheses("inst✝"), 0);
    }
}
