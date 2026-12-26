//! What Lemma says, which is scripted.
//!
//! It answers two questions about one passage of the sample paper. It finds
//! that passage by its wording, never by a line number, and proposes edits the
//! way a model would: against the revision it read, to be checked again when
//! they are applied.
//!
//! It also recognises a question about the goal of a proof. Only the words
//! around the answer are from the script. The goal is Lean's.

use std::ops::Range;

use exposition_workspace::changes::{Proposal, ProposedEdit};
use exposition_workspace::passage::{self, Environment};
use exposition_workspace::runs::{Inspection, QUESTION, REQUEST};

const CLAIM: &str = "Every continuous real-valued function on a nonempty metric space attains a maximum.";
const CORRECTED: &str = "Every continuous real-valued function on a nonempty compact\nmetric space attains a maximum.";
/// What the flawed proof is recognised by.
const FLAW: &str = "These points accumulate at some $x^{*}$ in $X$";
const PROOF: &str = r"Let $X$ be a nonempty compact metric space and let $f \colon X
\to \mathbb{R}$ be continuous. By Lemma~\ref{lem:image}, the
image $f(X)$ is a compact subset of $\mathbb{R}$. It is nonempty
because $X$ is, so it contains its supremum $M$. Hence there is
a point $x^{*}$ in $X$ with $f(x^{*}) = M$, and $f(x) \leq
f(x^{*})$ for every $x$ in $X$.";

/// What the researcher asked, about which text.
pub struct Question<'a> {
    pub prompt: &'a str,
    pub source: &'a str,
    pub revision: u64,
    /// The passage in question, in `source`.
    pub passage: Option<Range<usize>>,
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    /// Paragraphs; `$…$` marks mathematics.
    Answer(Vec<&'static str>),
    /// Look up the goal at the last step of this declaration.
    Inspect(String),
    Edits {
        intent: &'static str,
        done: &'static str,
        proposal: Proposal,
    },
}

/// The theorem the script is about, and the proof that follows it.
struct Sample {
    statement: Range<usize>,
    proof: Option<Range<usize>>,
}

pub fn reply(question: &Question) -> Reply {
    if let Some(declaration) = goal_of(question.prompt) {
        return Reply::Inspect(declaration);
    }
    let prompt = plain(question.prompt);
    let (asks, requests) = (prompt == plain(QUESTION), prompt == plain(REQUEST));
    if !asks && !requests {
        return Reply::Answer(vec![
            "This demo is scripted. It answers “Is this true?” and “Add the missing hypothesis and correct the \
             proof.” about the theorem in the section “Attaining a maximum”. It also looks up the goal of a Lean \
             proof when you ask “What is the goal in NAME?”.",
        ]);
    }
    let Some(passage) = &question.passage else {
        return Reply::Answer(vec!["Select the theorem on the page first, then ask again."]);
    };
    let environments = passage::environments(question.source);
    let Some(sample) = sample(question.source, &environments, passage) else {
        return Reply::Answer(vec![
            "This demo is scripted, and that passage is not in its script. Select the theorem in the section \
             “Attaining a maximum” that says every continuous function on a nonempty metric space attains a maximum.",
        ]);
    };
    if asks {
        return Reply::Answer(vec![
            "No. As stated, the theorem is false.",
            "Take $f(x) = x$ on the open interval $(0,1)$. The interval is a nonempty metric space and $f$ is \
             continuous. Its supremum is $1$, but $f(x) < 1$ for every $x$ in $(0,1)$, so the maximum is never \
             attained.",
            "The proof fails where it says that the points $xₙ$ accumulate in $X$. Here $xₙ → 1$, which is not in \
             the interval. Compactness is the missing hypothesis.",
        ]);
    }
    let Some(proof) = sample.proof else {
        return Reply::Answer(vec![
            "The proof after this theorem is not the one in the script, so there is no prepared correction for it.",
        ]);
    };
    let edit = |label: &str, target: Range<usize>, after: &str| {
        let before = question.source[target.clone()].to_owned();
        let after = if question.source.contains("\r\n") { after.replace('\n', "\r\n") } else { after.to_owned() };
        ProposedEdit { label: label.to_owned(), target, before, after }
    };
    Reply::Edits {
        intent: "I’ll add compactness to the statement, then rewrite the proof so that it uses it.",
        done: "The theorem now assumes that the space is compact. The proof uses this: $f(X)$ is a nonempty compact \
               subset of $ℝ$, so it contains its supremum.",
        proposal: Proposal {
            revision: question.revision,
            edits: vec![edit("Theorem", sample.statement, CORRECTED), edit("Proof", proof, PROOF)],
        },
    }
}

/// The declaration in “What is the goal in NAME?”.
fn goal_of(prompt: &str) -> Option<String> {
    let words: Vec<&str> = prompt.split_whitespace().collect();
    let (name, asked) = words.split_last()?;
    let name = name.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '\'');
    (!name.is_empty() && plain(&asked.join(" ")) == "what is the goal in").then(|| name.to_owned())
}

/// What goes with a goal that Lean reported.
pub fn inspected(found: &Inspection) -> String {
    let name = &found.declaration;
    match &found.goals {
        None => format!("Lean knows of no proof state at the last step of {name}."),
        Some(goals) if goals.is_empty() => format!("Lean reports that no goals remain at the last step of {name}."),
        Some(goals) if goals.len() == 1 => format!("This is the goal in {name} just before its last step."),
        Some(goals) => format!("These are the {} goals in {name} just before its last step.", goals.len()),
    }
}

fn sample(source: &str, environments: &[Environment], passage: &Range<usize>) -> Option<Sample> {
    let index = environments.iter().position(|e| {
        e.name == "theorem" && e.range.start < passage.end.max(passage.start + 1) && passage.start < e.range.end
    })?;
    let statement = find(source, &environments[index].range, CLAIM)?;
    let proof = environments.get(index + 1).filter(|e| e.name == "proof").and_then(|proof| {
        find(source, &proof.range, FLAW)?;
        body(source, &proof.range)
    });
    Some(Sample { statement, proof })
}

/// The text between the delimiters of an environment, without the white space
/// around it.
fn body(source: &str, environment: &Range<usize>) -> Option<Range<usize>> {
    let text = &source[environment.clone()];
    let open = text.find('}')? + 1;
    let inner = &text[open..text.rfind("\\end{")?];
    let start = environment.start + open + (inner.len() - inner.trim_start().len());
    Some(start..start + inner.trim().len())
}

/// Where `needle` is within `range`, with any white space for each space.
fn find(source: &str, range: &Range<usize>, needle: &str) -> Option<Range<usize>> {
    let text = &source[range.clone()];
    text.char_indices().find_map(|(start, _)| {
        let mut rest = &text[start..];
        for (index, word) in needle.split(' ').enumerate() {
            let trimmed = if index > 0 { rest.trim_start() } else { rest };
            if index > 0 && trimmed.len() == rest.len() {
                return None;
            }
            rest = trimmed.strip_prefix(word)?;
        }
        let end = text.len() - rest.len();
        Some(range.start + start..range.start + end)
    })
}

/// A prompt without case, punctuation or extra spaces.
fn plain(prompt: &str) -> String {
    let words = prompt.split_whitespace().map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase());
    words.filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAPER: &str = include_str!("../../../examples/first-manuscript/main.tex");

    fn at(source: &str, needle: &str) -> Range<usize> {
        let start = source.find(needle).unwrap();
        start..start + needle.len()
    }

    fn ask(prompt: &str, source: &str, passage: Option<Range<usize>>) -> Reply {
        reply(&Question { prompt, source, revision: 3, passage })
    }

    #[test]
    fn the_correction_targets_the_statement_and_the_whole_proof() {
        for source in [PAPER.replace("\r\n", "\n"), PAPER.replace("\r\n", "\n").replace('\n', "\r\n")] {
            let passage = at(&source, "real-valued function");
            let Reply::Edits { proposal, .. } =
                ask("add the missing hypothesis, and correct the proof", &source, Some(passage))
            else {
                panic!("the sample has a prepared correction")
            };
            let mut corrected = source.clone();
            for edit in proposal.edits.iter().rev() {
                assert_eq!(source[edit.target.clone()], edit.before);
                corrected.replace_range(edit.target.clone(), &edit.after);
            }
            assert_eq!(proposal.revision, 3);
            assert!(
                corrected
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .contains("nonempty compact metric space attains")
            );
            assert!(!corrected.contains("accumulate"));
            assert_eq!(corrected.contains("\r\n"), source.contains("\r\n"));
            assert_eq!(passage::environments(&corrected).len(), passage::environments(&source).len());
        }
    }

    #[test]
    fn other_passages_and_prompts_get_no_edit() {
        let theorem = at(PAPER, "Every continuous real-valued");
        assert!(
            matches!(ask(QUESTION, PAPER, Some(theorem.clone())), Reply::Answer(text) if text[0].starts_with("No."))
        );
        assert!(matches!(ask("Shorten the abstract", PAPER, Some(theorem.clone())), Reply::Answer(_)));
        assert!(matches!(ask(REQUEST, PAPER, None), Reply::Answer(_)));
        assert!(matches!(ask(REQUEST, PAPER, Some(at(PAPER, "is \\emph{compact}"))), Reply::Answer(_)));
        let corrected = PAPER.replace("real-valued function on", "real-valued function here on");
        assert!(matches!(ask(REQUEST, &corrected, Some(theorem)), Reply::Answer(_)));
    }
}
