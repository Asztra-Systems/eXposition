//! Goals and types with their parts, as Lean writes them for its own InfoView.
//!
//! Lean sends a tree in which every expression is marked. What is shown is
//! plain text, so the tree becomes a text with ranges, the outer before the
//! inner. The ranges are bytes of that text and have nothing to do with places
//! in the file.

use std::ops::Range;
use std::sync::Arc;

use serde_json::Value;

use super::rpc::{Handle, Lease};

/// Text with the parts that Lean can say more about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rich {
    pub text: String,
    /// An outer part comes before those in it.
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub range: Range<usize>,
    pub handle: Handle,
}

impl Rich {
    /// Text of which nothing more can be said.
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), parts: Vec::new() }
    }

    /// Read Lean's tree. What is in it and unknown here keeps its text.
    pub fn of(tree: &Value, lease: &Arc<Lease>) -> Self {
        let mut found = Self::default();
        found.read(tree, lease);
        found
    }

    fn read(&mut self, tree: &Value, lease: &Arc<Lease>) {
        let Value::Object(fields) = tree else { return };
        if let Some(Value::String(text)) = fields.get("text") {
            self.text.push_str(text);
        } else if let Some(Value::Array(items)) = fields.get("append") {
            items.iter().for_each(|item| self.read(item, lease));
        } else if let Some([about, inner]) = fields.get("tag").and_then(Value::as_array).map(Vec::as_slice) {
            let (at, start) = (self.parts.len(), self.text.len());
            let handle = about.get("info").and_then(|info| lease.handle(info));
            self.read(inner, lease);
            if let Some(handle) = handle.filter(|_| self.text.len() > start) {
                self.parts.insert(at, Part { range: start..self.text.len(), handle });
            }
        }
    }

    /// Some of it, with the parts that are all in there.
    pub fn cut(&self, range: Range<usize>) -> Self {
        let is_in = |part: &&Part| range.start <= part.range.start && part.range.end <= range.end;
        let moved = |part: &Part| Part {
            range: part.range.start - range.start..part.range.end - range.start,
            handle: part.handle.clone(),
        };
        Self { text: self.text[range.clone()].to_owned(), parts: self.parts.iter().filter(is_in).map(moved).collect() }
    }

    pub fn push(&mut self, text: &str) {
        self.text.push_str(text);
    }

    pub fn append(&mut self, other: &Self) {
        let start = self.text.len();
        self.text.push_str(&other.text);
        self.parts.extend(
            other.parts.iter().map(|part| Part {
                range: part.range.start + start..part.range.end + start,
                handle: part.handle.clone(),
            }),
        );
    }

    /// The parts around a place, the innermost first. Right behind the last
    /// letter of a part is still in it, unless another begins there.
    pub fn parts_at(&self, offset: usize) -> Vec<&Part> {
        let around = |is_in: &dyn Fn(&Range<usize>) -> bool| {
            let mut found: Vec<&Part> = self.parts.iter().filter(|part| is_in(&part.range)).collect();
            found.reverse();
            found.sort_by_key(|part| part.range.len());
            found
        };
        let inside = around(&|range| range.contains(&offset));
        if inside.is_empty() { around(&|range| range.end == offset) } else { inside }
    }
}

/// Some names of one type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hypothesis {
    pub names: Vec<String>,
    pub kind: Rich,
    pub value: Option<Rich>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    /// The name of its case.
    pub case: Option<String>,
    pub hypotheses: Vec<Hypothesis>,
    /// `⊢ `, or `| ` where an expression is being rewritten.
    pub prefix: String,
    pub target: Rich,
}

impl Goal {
    /// `None` for what is no goal.
    fn of(goal: &Value, lease: &Arc<Lease>) -> Option<Self> {
        let target = Rich::of(goal.get("type")?, lease);
        let hypotheses = goal.get("hyps").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let hypothesis = |found: &Value| {
            let names = found.get("names").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            let is_named = |name: &&str| !name.contains("[anonymous]");
            Some(Hypothesis {
                names: names.iter().filter_map(Value::as_str).filter(is_named).map(str::to_owned).collect(),
                kind: Rich::of(found.get("type")?, lease),
                value: found.get("val").filter(|value| !value.is_null()).map(|value| Rich::of(value, lease)),
            })
        };
        Some(Self {
            case: goal.get("userName").and_then(Value::as_str).filter(|name| !name.is_empty()).map(str::to_owned),
            hypotheses: hypotheses.iter().filter_map(hypothesis).collect(),
            prefix: goal.get("goalPrefix").and_then(Value::as_str).unwrap_or("⊢ ").to_owned(),
            target,
        })
    }

    /// As Lean writes a goal in plain text.
    pub fn laid_out(&self) -> Rich {
        let mut sheet = Rich::default();
        if let Some(case) = &self.case {
            sheet.push(&format!("case {case}\n"));
        }
        for Hypothesis { names, kind, value } in &self.hypotheses {
            if !names.is_empty() {
                sheet.push(&names.join(" "));
                sheet.push(" ");
            }
            sheet.push(": ");
            sheet.append(kind);
            if let Some(value) = value {
                sheet.push(" := ");
                sheet.append(value);
            }
            sheet.push("\n");
        }
        sheet.push(&self.prefix);
        sheet.append(&self.target);
        sheet
    }
}

/// The goals of an answer. `None` where there is no proof.
pub fn goals(answer: &Value, lease: &Arc<Lease>) -> Option<Vec<Goal>> {
    let goals = answer.get("goals")?.as_array()?;
    Some(goals.iter().filter_map(|goal| Goal::of(goal, lease)).collect())
}

/// The type expected of a term. It is written like a goal without a name.
pub fn term_goal(answer: &Value, lease: &Arc<Lease>) -> Option<Goal> {
    Goal::of(answer, lease)
}

/// What Lean says about a part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// The expression with everything written out that is usually left out.
    pub expression: Option<Rich>,
    pub kind: Option<Rich>,
    /// Markdown.
    pub words: Option<String>,
}

impl Details {
    pub fn of(answer: &Value, lease: &Arc<Lease>) -> Self {
        let rich = |field: &str| {
            let found = answer.get(field).filter(|value| !value.is_null()).map(|value| Rich::of(value, lease));
            found.filter(|rich| !rich.text.is_empty())
        };
        let words = answer.get("doc").and_then(Value::as_str).filter(|words| !words.trim().is_empty());
        Self { expression: rich("exprExplicit"), kind: rich("type"), words: words.map(str::to_owned) }
    }

    /// `expression : type`, or whichever of them there is.
    pub fn signature(&self) -> Rich {
        match (&self.expression, &self.kind) {
            (Some(expression), Some(kind)) => {
                let mut line = expression.clone();
                line.push(" : ");
                line.append(kind);
                line
            }
            (Some(only), None) | (None, Some(only)) => only.clone(),
            (None, None) => Rich::plain(""),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::rpc::{About, Ledger, Wire};
    use super::*;

    fn part(number: &str, inner: Value) -> Value {
        json!({ "tag": [{ "info": { "__rpcref": number }, "subexprPos": "/" }, inner] })
    }

    fn lease(answer: &Value) -> Arc<Lease> {
        Lease::of(answer, &Ledger::new("1".into(), Wire::V1), About::default())
    }

    /// `shift n = n + 1`, with `shift n` and its `n` as parts of their own.
    fn equation() -> Value {
        let applied = part(
            "2",
            json!({ "append": [part("3", json!({ "text": "shift" })), { "text": " " }, part("4", json!({ "text": "n" }))] }),
        );
        part("1", json!({ "append": [applied, { "text": " = " }, part("5", json!({ "text": "n + 1" }))] }))
    }

    fn around(rich: &Rich, offset: usize) -> Vec<&str> {
        rich.parts_at(offset).into_iter().map(|part| &rich.text[part.range.clone()]).collect()
    }

    #[test]
    fn the_innermost_part_comes_first_and_those_around_it_after() {
        let tree = equation();
        let rich = Rich::of(&tree, &lease(&tree));
        assert_eq!(rich.text, "shift n = n + 1");
        assert_eq!(around(&rich, 6), ["n", "shift n", "shift n = n + 1"]);
        assert_eq!(around(&rich, 0), ["shift", "shift n", "shift n = n + 1"]);
        // Right behind the word, where the caret is after it was typed.
        assert_eq!(around(&rich, 5), ["shift n", "shift n = n + 1"]);
        assert_eq!(around(&rich, 8), ["shift n = n + 1"]);
        assert_eq!(around(&rich, 15), ["n + 1", "shift n = n + 1"]);
        assert_eq!(rich.parts[0].handle.reference(), &json!({ "__rpcref": "1" }), "the outer is first");
    }

    #[test]
    fn two_parts_around_the_same_text_keep_their_order() {
        let tree = part("1", part("2", json!({ "text": "x" })));
        let rich = Rich::of(&tree, &lease(&tree));
        let numbers: Vec<_> = rich.parts_at(0).iter().map(|part| part.handle.reference()["__rpcref"].clone()).collect();
        assert_eq!(numbers, ["2", "1"]);
    }

    #[test]
    fn a_goal_reads_as_lean_writes_it_in_plain_text() {
        let answer = json!({ "goals": [{
            "userName": "left", "goalPrefix": "⊢ ", "ctx": { "__rpcref": "9" }, "mvarId": "_uniq.1",
            "hyps": [
                { "names": ["x", "y"], "fvarIds": ["a", "b"], "type": { "text": "ℝ" }, "isInstance": null },
                { "names": ["z"], "type": { "text": "ℝ" }, "val": { "text": "x + y" } },
                { "names": ["[anonymous]"], "type": { "text": "Group G" } },
                { "names": ["broken"] },
            ],
            "type": equation(),
            "of a later version": { "kind": "proof" },
        }] });
        let goals = goals(&answer, &lease(&answer)).unwrap();
        let sheet = goals[0].laid_out();
        assert_eq!(sheet.text, "case left\nx y : ℝ\nz : ℝ := x + y\n: Group G\n⊢ shift n = n + 1");
        let n = sheet.text.find("n = n").unwrap();
        assert_eq!(around(&sheet, n), ["n", "shift n", "shift n = n + 1"]);
        assert_eq!(super::goals(&json!({ "goals": [] }), &lease(&answer)), Some(vec![]));
        assert_eq!(super::goals(&Value::Null, &lease(&answer)), None);
    }

    #[test]
    fn details_have_what_there_is_and_no_more() {
        let answer = json!({ "exprExplicit": { "text": "Paper.shift n" }, "type": { "text": "Nat" }, "doc": null });
        let details = Details::of(&answer, &lease(&answer));
        assert_eq!((details.signature().text.as_str(), &details.words), ("Paper.shift n : Nat", &None));
        let answer = json!({ "exprExplicit": null, "type": null, "doc": "Adds one." });
        let details = Details::of(&answer, &lease(&answer));
        assert_eq!((details.signature().text.as_str(), details.words.as_deref()), ("", Some("Adds one.")));
    }
}
