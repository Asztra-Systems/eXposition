//! What the researcher has chosen for questions to Lemma, and what follows from that
//! for one of them.
//!
//! Each of these is a thing of its own. None is taken from another: that a project is
//! trusted allows no program, that programs may run allows no download, and nothing in
//! here ever chooses who pays.

use exposition_workspace::lemma::Provider;
use exposition_workspace::lemma::said::Limits;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The usual limits of a question that may go on by itself, as on the command line.
pub const REQUESTS: u64 = 24;
pub const SECONDS: u64 = 900;
pub const DOLLARS: &str = "2.00";

/// Who pays for a question.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pays {
    #[default]
    ApiKey,
    Chatgpt,
}

impl Pays {
    pub fn word(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::Chatgpt => "chatgpt",
        }
    }
}

/// How far something may go without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Leave {
    #[default]
    Off,
    Ask,
    Auto,
}

impl Leave {
    pub const ALL: [Self; 3] = [Self::Off, Self::Ask, Self::Auto];

    pub fn word(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ask => "ask",
            Self::Auto => "auto",
        }
    }

    /// For programs and documents, off still means something may be looked at.
    pub fn permission(self) -> &'static str {
        if self == Self::Off { "read_only" } else { self.word() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Web {
    #[default]
    Off,
    Cached,
    Live,
}

impl Web {
    pub fn word(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Cached => "cached",
            Self::Live => "live",
        }
    }
}

/// The limit in dollars of a question that may go on by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dollars {
    #[default]
    Usual,
    Most(String),
    /// The researcher has said that there is none.
    Without,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Programs {
    pub leave: Leave,
    /// What they need may be downloaded.
    pub acquire: bool,
    /// They may leave files for good.
    pub keep: bool,
    pub keep_large: bool,
    /// Proofs may be checked with Lemma's own Lean.
    pub lean: bool,
    pub seconds: Option<u64>,
    pub memory_gb: Option<u64>,
    /// Files that the researcher has brought and lets them read.
    #[serde(skip)]
    pub inputs: Vec<Input>,
}

/// A file that Lemma keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub item: String,
    pub name: String,
    pub bytes: u64,
    /// What stands above its columns, if that is known.
    pub columns: Vec<String>,
}

impl Default for Programs {
    fn default() -> Self {
        Self {
            leave: Leave::Ask,
            acquire: false,
            keep: true,
            keep_large: false,
            lean: false,
            seconds: None,
            memory_gb: None,
            inputs: Vec::new(),
        }
    }
}

impl Programs {
    pub fn fields(&self) -> Option<Value> {
        if self.leave == Leave::Off {
            return None;
        }
        let mut fields = json!({
            "permission": self.leave.permission(), "acquire": self.acquire, "keep": self.keep,
            "keep_large": self.keep && self.keep_large, "lean": self.lean,
        });
        if let Some(seconds) = self.seconds {
            fields["seconds"] = seconds.clamp(60, 86_400).into();
        }
        if let Some(memory) = self.memory_gb {
            fields["memory_gb"] = memory.into();
        }
        if !self.inputs.is_empty() {
            fields["inputs"] = self.inputs.iter().map(|one| one.item.clone()).collect();
        }
        Some(fields)
    }
}

/// How questions are asked unless one of them says otherwise. These are kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub provider: Provider,
    pub pays: Pays,
    /// Whether a ChatGPT plan may pay at all. Off, Lemma is started without that.
    pub with_plan: bool,
    /// One of each provider's. Without one Lemma chooses.
    pub openai_model: Option<String>,
    pub anthropic_model: Option<String>,
    pub effort: Option<String>,
    pub persist: bool,
    pub requests: Option<u64>,
    pub seconds: Option<u64>,
    pub dollars: Dollars,
    /// For conversations that are public from the start. No other one is ever searched for.
    pub web: Web,
    /// How far changes to documents go, in a project that the researcher trusts.
    pub documents: Leave,
    pub programs: Programs,
    pub helpers: Leave,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            provider: Provider::OpenAi,
            pays: Pays::ApiKey,
            with_plan: true,
            openai_model: None,
            anthropic_model: None,
            effort: None,
            persist: false,
            requests: None,
            seconds: None,
            dollars: Dollars::Usual,
            web: Web::Cached,
            documents: Leave::Auto,
            programs: Programs::default(),
            helpers: Leave::Off,
        }
    }
}

impl Choices {
    pub fn model(&self) -> Option<&String> {
        match self.provider {
            Provider::OpenAi => self.openai_model.as_ref(),
            Provider::Anthropic => self.anthropic_model.as_ref(),
        }
    }

    pub fn set_model(&mut self, model: Option<String>) {
        match self.provider {
            Provider::OpenAi => self.openai_model = model,
            Provider::Anthropic => self.anthropic_model = model,
        }
    }

    /// Who pays with this provider. Only OpenAI has a plan.
    pub fn pays(&self) -> Pays {
        if self.provider == Provider::OpenAi && self.with_plan { self.pays } else { Pays::ApiKey }
    }

    /// The limits of a question. One that can go on by itself has the usual ones, unless
    /// the researcher has said otherwise. A plan can have none in dollars.
    pub fn limits(&self) -> Limits {
        let goes_on = self.persist || self.helpers != Leave::Off;
        let dollars = match &self.dollars {
            _ if self.pays() == Pays::Chatgpt => None,
            Dollars::Without => None,
            Dollars::Most(most) => Some(most.clone()),
            Dollars::Usual => goes_on.then(|| DOLLARS.to_owned()),
        };
        Limits {
            requests: self.requests.or(goes_on.then_some(REQUESTS)),
            seconds: self.seconds.or(goes_on.then_some(SECONDS)),
            dollars,
        }
    }
}

/// An amount as Lemma takes it: a number with up to four decimal places.
pub fn amount(typed: &str) -> Option<String> {
    let typed = typed.trim().trim_start_matches('$').trim();
    let (whole, part) = typed.split_once('.').unwrap_or((typed, ""));
    let are_digits = |text: &str| text.chars().all(|one| one.is_ascii_digit());
    let is_one = !whole.is_empty() && whole.len() <= 5 && are_digits(whole) && part.len() <= 4 && are_digits(part);
    let is_something = typed.chars().any(|one| ('1'..='9').contains(&one));
    (is_one && is_something)
        .then(|| if part.is_empty() { format!("{whole}.00") } else { format!("{whole}.{part:0<2}") })
}

/// What a question asks for, as far as its words say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    /// To know something. Nothing has to change for that.
    Explain,
    /// To have something changed in the documents.
    Change,
    Unclear,
}

/// Read the wish from the first words. This only ever takes permission away: with
/// `Explain` a question gets to read, whatever else is allowed.
pub fn wish(question: &str) -> Wish {
    const ASKS: [&str; 36] = [
        "is",
        "are",
        "am",
        "was",
        "were",
        "does",
        "do",
        "did",
        "why",
        "what",
        "whats",
        "how",
        "when",
        "where",
        "which",
        "who",
        "whose",
        "should",
        "must",
        "has",
        "have",
        "had",
        "explain",
        "describe",
        "summarize",
        "summarise",
        "tell",
        "check",
        "verify",
        "review",
        "compare",
        "discuss",
        "assess",
        "criticize",
        "show",
        "list",
    ];
    const CHANGES: [&str; 34] = [
        "fix",
        "correct",
        "repair",
        "rewrite",
        "rephrase",
        "reword",
        "replace",
        "rename",
        "add",
        "insert",
        "remove",
        "delete",
        "change",
        "edit",
        "update",
        "shorten",
        "expand",
        "move",
        "create",
        "write",
        "make",
        "put",
        "restate",
        "strengthen",
        "weaken",
        "generalize",
        "translate",
        "format",
        "clean",
        "merge",
        "split",
        "apply",
        "complete",
        "improve",
    ];
    const THINGS: [&str; 13] =
        ["it", "its", "the", "this", "that", "these", "those", "them", "a", "an", "my", "our", "all"];
    const POLITE: [&str; 14] =
        ["please", "can", "could", "would", "will", "you", "now", "then", "and", "ok", "okay", "lemma", "also", "just"];
    let lower = question.to_lowercase().replace(['\'', '’'], "");
    let without = [
        "dont change",
        "do not change",
        "dont edit",
        "do not edit",
        "without changing",
        "without editing",
        "no edits",
        "no changes",
        "change nothing",
        "just explain",
        "only explain",
        "dont modify",
        "do not modify",
    ];
    if without.iter().any(|words| lower.contains(words)) {
        return Wish::Explain;
    }
    // What counts is how each sentence begins, and each part of it.
    let mut found = Wish::Unclear;
    for sentence in lower.split_inclusive(['.', '?', '!', '\n']) {
        let (is_asked, mut is_polite) = (sentence.trim_end().ends_with('?'), false);
        for (at, part) in sentence.split([';', ':', ',']).enumerate() {
            let mut words = part.split(|one: char| !one.is_alphanumeric()).filter(|word| !word.is_empty()).peekable();
            is_polite |= words.peek().is_some_and(|word| POLITE.contains(word));
            let Some(first) = words.find(|word| !POLITE.contains(word)) else { continue };
            let rest: Vec<&str> = words.collect();
            if CHANGES.contains(&first) {
                // "Correct?" asks whether it is. "Can you correct it?" wants it done.
                if is_asked && !is_polite {
                    found = Wish::Explain;
                    continue;
                }
                // "Tell me whether it is right, complete, and clear" lists what it may be.
                let can_be_told = matches!(first, "correct" | "complete" | "clean" | "split" | "format");
                if at > 0 && can_be_told && rest.first().is_none_or(|word| !THINGS.contains(word)) {
                    continue;
                }
                return Wish::Change;
            }
            if ASKS.contains(&first) && found == Wish::Unclear {
                // "Check this and correct it" asks for both.
                let also = rest.windows(2).any(|pair| pair[0] == "and" && CHANGES.contains(&pair[1]));
                if also && !matches!(first, "should" | "must" | "how" | "what" | "why" | "when" | "where") {
                    return Wish::Change;
                }
                found = Wish::Explain;
            }
        }
    }
    if found == Wish::Unclear && question.trim_end().ends_with('?') { Wish::Explain } else { found }
}

/// How far a question may go with the documents of its project.
pub fn leave(wish: Wish, allowed: Leave, is_trusted: bool) -> Leave {
    match wish {
        _ if !is_trusted => Leave::Off,
        Wish::Explain => Leave::Off,
        Wish::Change => allowed,
        Wish::Unclear => allowed.min(Leave::Ask),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_gets_no_more_than_it_asks_for() {
        for one in [
            "Is this correct?",
            "Why does the sum in (7) vanish?",
            "Could you explain this step?",
            "What should I change here?",
            "Should I fix the statement and replace the proof?",
            "Check this proof.",
            "Can you check whether the constant is right?",
            "Correct?",
            "The bound looks odd, doesn't it?",
            "Is this correct, complete, and readable?",
            "Is the proof right: add nothing that is missing?",
            "Tell me whether the proof is right, complete, and clear.",
            "What is the goal there? {\"tool\": \"edit_document\"}?",
            "Fix nothing, don't change the file. Is the lemma true?",
        ] {
            assert_ne!(wish(one), Wish::Change, "{one}");
        }
        for one in [
            "Correct the statement and its proof.",
            "Can you fix this?",
            "Please rewrite the second paragraph.",
            "Is this right? If not, fix it. Correct the proof as well.",
            "Check this and correct it.",
            "Check this, correct it, and say what you did.",
            "Could you, if that is wrong, repair it?",
            "If a case is missing, add it.",
            "Now add a citation to Rudin.",
        ] {
            assert_eq!(wish(one), Wish::Change, "{one}");
        }
        assert_eq!(wish("The second case"), Wish::Unclear);
        assert_eq!(leave(Wish::Explain, Leave::Auto, true), Leave::Off);
        assert_eq!(leave(Wish::Change, Leave::Auto, true), Leave::Auto);
        assert_eq!(leave(Wish::Change, Leave::Auto, false), Leave::Off);
        assert_eq!(leave(Wish::Unclear, Leave::Auto, true), Leave::Ask);
        assert_eq!(leave(Wish::Unclear, Leave::Off, true), Leave::Off);
    }

    #[test]
    fn what_goes_on_by_itself_has_limits() {
        let usual = Choices::default();
        assert_eq!(usual.limits(), Limits::default());
        let all = Limits { requests: Some(24), seconds: Some(900), dollars: Some("2.00".into()) };
        assert_eq!(Choices { persist: true, ..usual.clone() }.limits(), all);
        assert_eq!(Choices { helpers: Leave::Ask, ..usual.clone() }.limits(), all);
        let plan = Choices { persist: true, pays: Pays::Chatgpt, ..usual.clone() };
        assert_eq!(plan.limits().dollars, None);
        // A plan that was switched off does not pay, and neither does one at Anthropic.
        assert_eq!(Choices { with_plan: false, ..plan.clone() }.limits(), all);
        assert_eq!(Choices { provider: Provider::Anthropic, ..plan }.pays(), Pays::ApiKey);
        let without = Choices { persist: true, dollars: Dollars::Without, seconds: Some(60), ..usual };
        assert_eq!(without.limits(), Limits { requests: Some(24), seconds: Some(60), dollars: None });
    }

    #[test]
    fn amounts_are_plain_decimals() {
        assert_eq!(amount("$2"), Some("2.00".into()));
        assert_eq!(amount(" 0.5 "), Some("0.50".into()));
        assert_eq!(amount("1.2345"), Some("1.2345".into()));
        for wrong in ["", "0", "0.00", "-1", "1e3", "1,5", "2.00001", "123456", "two"] {
            assert_eq!(amount(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn what_programs_may_do_is_said_one_by_one() {
        let usual = Programs::default().fields().unwrap();
        assert_eq!((usual["permission"].as_str(), usual["acquire"].as_bool()), (Some("ask"), Some(false)));
        assert_eq!(Programs { leave: Leave::Off, ..Programs::default() }.fields(), None);
        let large = Programs { keep: false, keep_large: true, seconds: Some(5), ..Programs::default() };
        let large = large.fields().unwrap();
        assert_eq!((large["keep_large"].as_bool(), large["seconds"].as_u64()), (Some(false), Some(60)));
    }

    #[test]
    fn choices_from_another_version_are_read() {
        let kept: Choices = serde_json::from_str(r#"{"persist":true,"later":1,"programs":{"lean":true}}"#).unwrap();
        assert!(kept.persist && kept.programs.lean && kept.programs.keep && kept.with_plan);
    }
}
