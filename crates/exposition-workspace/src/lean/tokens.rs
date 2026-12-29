//! What Lean knows of the words of a file, and where a proof is not finished.
//!
//! Lean marks the tactics that leave something out. It does not mark a `sorry`
//! that stands for a term, says nothing of what it has not read yet, and its
//! warning about a declaration does not say where in it. So the list is made of
//! all three: the words themselves, Lean's marks, and its warnings. `sorry` is
//! no name in Lean, so the word is enough. `admit` and `stop` are names like
//! any other until Lean says that they are tactics.

use std::collections::HashMap;
use std::ops::Range;

use serde::Deserialize;
use serde_json::Value;

use super::code::{Masked, is_word};
use super::positions::{Lines, Position, Span};
use super::session::Message;

/// The names of the kinds of tokens, by their number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Legend(Vec<String>);

/// What a token is, as far as it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keyword,
    Variable,
    Property,
    /// A tactic that leaves a proof unfinished, or a command that ends the file.
    Unfinished,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: Position,
    /// In UTF-16 units.
    pub length: u32,
    pub kind: Kind,
}

impl Legend {
    /// Read it from the capabilities of the server. `None` where it has no
    /// tokens to give.
    pub fn of(capabilities: &Value) -> Option<Self> {
        let types = capabilities.pointer("/semanticTokensProvider/legend/tokenTypes")?.as_array()?;
        Some(Self(types.iter().map(|name| name.as_str().unwrap_or_default().to_owned()).collect()))
    }

    fn kind(&self, number: u32) -> Kind {
        match self.0.get(number as usize).map(String::as_str) {
            Some("keyword") => Kind::Keyword,
            Some("variable") => Kind::Variable,
            Some("property") => Kind::Property,
            Some("leanSorryLike") => Kind::Unfinished,
            _ => Kind::Other,
        }
    }

    /// The tokens of an answer. `None` when it makes no sense, which is not the
    /// same as none.
    pub fn read(&self, answer: &Value) -> Option<Vec<Token>> {
        #[derive(Deserialize)]
        struct Answer {
            data: Vec<u32>,
        }
        if answer.is_null() {
            return Some(Vec::new());
        }
        let Answer { data } = serde_json::from_value(answer.clone()).ok()?;
        let (tokens, []) = data.as_chunks::<5>() else { return None };
        let mut at = Position::default();
        let mut found = Vec::with_capacity(tokens.len());
        for [lines, characters, length, kind, _] in tokens {
            if *lines > 0 {
                at.line = at.line.checked_add(*lines)?;
                at.character = 0;
            }
            at.character = at.character.checked_add(*characters)?;
            found.push(Token { start: at, length: *length, kind: self.kind(*kind) });
        }
        Some(found)
    }
}

/// The keywords of each line, by all that the line says. So they are still right after
/// lines were moved, and unknown for one that was changed.
pub fn keywords(text: &str, tokens: &[Token]) -> HashMap<String, Vec<Range<usize>>> {
    let lines = Lines::of(text);
    let mut found: HashMap<String, Vec<Range<usize>>> = HashMap::new();
    let mut at = usize::MAX;
    for token in tokens.iter().filter(|token| matches!(token.kind, Kind::Keyword | Kind::Unfinished)) {
        let Some(range) = range_of(token, &lines) else { continue };
        let start = text[..range.start].rfind('\n').map_or(0, |end| end + 1);
        let line = text[start..].lines().next().unwrap_or_default();
        let own = found.entry(line.to_owned()).or_default();
        if at != start {
            // The same line may stand elsewhere, too.
            own.clear();
            at = start;
        }
        own.push(range.start - start..range.end - start);
    }
    found
}

/// How a proof is not finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gap {
    Sorry,
    Admit,
    /// The rest of this proof is not run.
    Stop,
    /// The rest of the file is not read.
    Exit,
    /// Lean says that a declaration uses `sorry` and the word is not in it.
    Unwritten,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfinished {
    pub gap: Gap,
    pub range: Range<usize>,
}

/// The bytes of a token in the text it is about. `None` when it is not there.
fn range_of(token: &Token, lines: &Lines) -> Option<Range<usize>> {
    let end = Position { line: token.start.line, character: token.start.character.checked_add(token.length)? };
    let range = lines.range(Span { start: token.start, end });
    (lines.position(range.start) == token.start && lines.position(range.end) == end).then_some(range)
}

/// Where the text is not finished, from its beginning to its end. `tokens` are
/// Lean's for this text, or `None` before there are any.
pub fn unfinished(text: &str, tokens: Option<&[Token]>, messages: &[Message]) -> Vec<Unfinished> {
    let (code, lines) = (Masked::of(text), Lines::of(text));
    let mut found = Vec::new();
    for (word, gap) in [("sorry", Gap::Sorry), ("admit", Gap::Admit), ("#exit", Gap::Exit)] {
        // A name can be called admit. Only Lean knows better.
        if gap == Gap::Admit && tokens.is_some() {
            continue;
        }
        let places = code.text.match_indices(word).map(|(at, _)| at..at + word.len());
        let is_whole = |range: &Range<usize>| is_word(&code.text, range);
        found.extend(places.filter(is_whole).map(|range| Unfinished { gap, range }));
    }
    let marked = tokens.unwrap_or_default().iter().filter(|token| token.kind == Kind::Unfinished);
    for range in marked.filter_map(|token| range_of(token, &lines)) {
        let gap = match &text[range.clone()] {
            "admit" => Gap::Admit,
            "stop" => Gap::Stop,
            "#exit" => Gap::Exit,
            _ => Gap::Sorry,
        };
        if found.iter().all(|other| other.range != range) {
            found.push(Unfinished { gap, range });
        }
    }
    // What stands below is not read by Lean.
    let end = found.iter().filter(|found| found.gap == Gap::Exit).map(|found| found.range.start).min();
    if let Some(end) = end {
        found.retain(|found| found.range.start <= end);
    }
    let warned = messages.iter().filter(|message| message.text.starts_with("declaration uses"));
    for message in warned.filter(|message| ["`sorry`", "'sorry'"].iter().any(|word| message.text.contains(word))) {
        // The warning stands at the name. The declaration ends where the next begins.
        let start = message.range.start;
        let end = code.next_command(start);
        if !found.iter().any(|found| (start..end).contains(&found.range.start)) {
            found.push(Unfinished { gap: Gap::Unwritten, range: message.range.clone() });
        }
    }
    found.sort_by_key(|found| found.range.start);
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::session::Severity;
    use super::*;

    fn legend() -> Legend {
        let provider = json!({ "legend": { "tokenTypes": ["keyword", null, "leanSorryLike"] }, "full": true });
        Legend::of(&json!({ "semanticTokensProvider": provider })).unwrap()
    }

    fn token(text: &str, place: &str) -> Token {
        let lines = Lines::of(text);
        let at = text.find(place).unwrap();
        let word = place.trim();
        let start = lines.position(at + place.find(word).unwrap());
        Token { start, length: word.encode_utf16().count() as u32, kind: Kind::Unfinished }
    }

    fn listed(text: &str, tokens: Option<&[Token]>, messages: &[Message]) -> Vec<(Gap, u32)> {
        let lines = Lines::of(text);
        let found = unfinished(text, tokens, messages);
        found.iter().map(|found| (found.gap, lines.position(found.range.start).line + 1)).collect()
    }

    #[test]
    fn tokens_are_counted_from_the_one_before() {
        let data = json!({ "data": [0, 3, 5, 2, 0, 0, 7, 1, 0, 0, 2, 4, 5, 9, 0] });
        let at = |line, character, length, kind| Token { start: Position { line, character }, length, kind };
        let expected = vec![at(0, 3, 5, Kind::Unfinished), at(0, 10, 1, Kind::Keyword), at(2, 4, 5, Kind::Other)];
        assert_eq!(legend().read(&data), Some(expected));
        assert_eq!(legend().read(&Value::Null), Some(vec![]));
        for broken in [json!({ "data": [0, 1, 2, 0] }), json!({ "data": [0, 1, -2, 0, 0] }), json!({ "items": [] })] {
            assert_eq!(legend().read(&broken), None, "{broken}");
        }
        assert_eq!(Legend::of(&json!({ "semanticTokensProvider": null })), None);
    }

    const FILE: &str = "/-- sorry, as in `sorry` -/
theorem one : p := sorry
theorem two : p := by
  sorry
-- sorry
def text := \"sorry\"
def admit := 1
def use := admit
theorem three : p := by
  admit
theorem four : p := by
  stop
  exact oops_sorry.sorry'
#exit
theorem never : p := sorry
";

    #[test]
    fn the_word_counts_outside_of_comments_strings_and_names() {
        use Gap::*;
        // Before Lean says anything, every word that may be one is told.
        let early = [(Sorry, 2), (Sorry, 4), (Admit, 7), (Admit, 8), (Admit, 10), (Exit, 14)];
        assert_eq!(listed(FILE, None, &[]), early);
        let marked =
            [token(FILE, "\n  sorry"), token(FILE, "\n  admit"), token(FILE, "\n  stop"), token(FILE, "#exit")];
        let known = [(Sorry, 2), (Sorry, 4), (Admit, 10), (Stop, 12), (Exit, 14)];
        assert_eq!(listed(FILE, Some(&marked), &[]), known);
        let crlf = FILE.replace('\n', "\r\n").replace("one :", "𝔽ne :");
        assert_eq!(listed(&crlf, None, &[]), early);
    }

    #[test]
    fn a_warning_counts_where_the_word_is_not_written() {
        let text = "theorem a : p := by hidden\n\ntheorem b : p := by\n  sorry\n";
        let warning = |name: &str| {
            let at = text.find(name).unwrap() + 8;
            let said = "declaration uses `sorry`".to_owned();
            Message { severity: Severity::Warning, range: at..at + 1, text: said }
        };
        let messages = [warning("theorem a"), warning("theorem b")];
        assert_eq!(listed(text, Some(&[]), &messages), [(Gap::Unwritten, 1), (Gap::Sorry, 4)]);
        let other = Message { text: "unused variable `sorry`".into(), ..warning("theorem a") };
        assert_eq!(listed(text, Some(&[]), &[other]), [(Gap::Sorry, 4)]);
    }

    /// Lean's answer can be about a text that is shorter or longer by now.
    #[test]
    fn a_token_that_is_not_in_the_text_is_left_out() {
        let far = Token { start: Position { line: 9, character: 0 }, length: 5, kind: Kind::Unfinished };
        let wide = Token { start: Position { line: 0, character: 5 }, length: 99, kind: Kind::Unfinished };
        assert_eq!(listed("def x := 1\n", Some(&[far, wide]), &[]), []);
    }
}
