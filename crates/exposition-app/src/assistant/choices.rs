//! What the researcher has chosen for questions to Lemma, and what follows from that
//! for one of them.
//!
//! Each of these is a thing of its own. None is taken from another: that a project is
//! trusted allows no program, that programs may run allows no download, and nothing in
//! here ever chooses who pays.

use exposition_workspace::lemma::Provider;
use exposition_workspace::lemma::said::{Count, Limits};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The usual limits of a question that a key pays for.
pub const REQUESTS: u64 = 24;
/// How long one may go on by itself. With a plan nobody pays for each request.
pub const SECONDS: u64 = 900;
pub const PLAN_SECONDS: u64 = 3600;
/// How long one program may run.
pub const PROGRAM_SECONDS: u64 = 1800;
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

/// What may be downloaded for a program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Downloads {
    /// Each time, once for all that is missing.
    #[default]
    Ask,
    /// What everybody uses comes by itself, within bounds that Lemma keeps.
    Common,
    Never,
}

impl<'de> Deserialize<'de> for Downloads {
    /// An earlier version had a yes or a no here. Whoever had said yes meant packages.
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(from)? {
            Value::Bool(true) => Self::Common,
            Value::String(word) if word == "common" => Self::Common,
            Value::String(word) if word == "never" => Self::Never,
            _ => Self::Ask,
        })
    }
}

/// The limit in dollars of a question that a key pays for.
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
    #[serde(alias = "acquire")]
    pub downloads: Downloads,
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
            downloads: Downloads::Ask,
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
    /// As Lemma is told. `asks` says whether it can ask before it downloads something.
    pub fn fields(&self, asks: bool) -> Option<Value> {
        if self.leave == Leave::Off {
            return None;
        }
        let acquire = match self.downloads {
            Downloads::Ask if asks => json!("ask"),
            Downloads::Common if asks => json!("common"),
            _ => json!(false),
        };
        let mut fields = json!({
            "permission": self.leave.permission(), "acquire": acquire, "keep": self.keep,
            "keep_large": self.keep && self.keep_large, "lean": self.lean,
        });
        fields["seconds"] = self.seconds.unwrap_or(PROGRAM_SECONDS).clamp(60, 86_400).into();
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
    /// What a conversation that goes on has once the settings are others. A conversation chooses its model, its effort
    /// and who pays by itself. What it may do by itself is never more than it was, and less if the settings say less.
    pub fn after(&self, before: &Self, now: &Self) -> Self {
        fn take<T: Clone + PartialEq>(own: &mut T, before: &T, now: &T) {
            if before != now {
                *own = now.clone();
            }
        }
        let mut own = self.clone();
        take(&mut own.requests, &before.requests, &now.requests);
        take(&mut own.seconds, &before.seconds, &now.seconds);
        take(&mut own.dollars, &before.dollars, &now.dollars);
        take(&mut own.documents, &before.documents, &now.documents);
        take(&mut own.programs.downloads, &before.programs.downloads, &now.programs.downloads);
        take(&mut own.programs.keep, &before.programs.keep, &now.programs.keep);
        take(&mut own.programs.keep_large, &before.programs.keep_large, &now.programs.keep_large);
        take(&mut own.programs.lean, &before.programs.lean, &now.programs.lean);
        take(&mut own.programs.seconds, &before.programs.seconds, &now.programs.seconds);
        take(&mut own.programs.memory_gb, &before.programs.memory_gb, &now.programs.memory_gb);
        if before.programs.leave != now.programs.leave {
            own.programs.leave = own.programs.leave.min(now.programs.leave);
        }
        if before.helpers != now.helpers {
            own.helpers = own.helpers.min(now.helpers);
        }
        own
    }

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

    /// The limits of a question. Every one that a key pays for has some in requests and
    /// dollars, and one that can go on by itself has one in time. With a plan requests are
    /// not counted, if Lemma can do that: `uncounted`.
    pub fn limits(&self, uncounted: bool) -> Limits {
        let goes_on = self.persist || self.helpers != Leave::Off;
        let by_plan = self.pays() == Pays::Chatgpt;
        let requests = match self.requests {
            Some(most) => Some(Count::Most(most)),
            None if by_plan => uncounted.then_some(Count::UNLIMITED),
            None => Some(Count::Most(REQUESTS)),
        };
        let dollars = match &self.dollars {
            _ if by_plan => None,
            Dollars::Without => None,
            Dollars::Most(most) => Some(most.clone()),
            Dollars::Usual => Some(DOLLARS.to_owned()),
        };
        let usual = if by_plan { PLAN_SECONDS } else { SECONDS };
        Limits { requests, seconds: self.seconds.or(goes_on.then_some(usual)), dollars }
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

/// The words that somebody says, without the code that they quote. What a piece of code is
/// called, such as `socket.create_connection()`, is no wish.
fn spoken(question: &str) -> String {
    let mut said = String::new();
    for (at, block) in question.split("```").enumerate() {
        if at % 2 == 1 {
            said.push_str(" code \n");
            continue;
        }
        for line in block.split_inclusive('\n') {
            let bare = line.trim_end();
            let mut words = bare.split_whitespace();
            let is_code = bare.ends_with([';', '{', '}'])
                || line.starts_with("    ")
                || line.starts_with('\t')
                || words.next().is_some() && matches!(words.next(), Some("=" | ":=" | "==" | "+="));
            if is_code {
                said.push_str("code\n");
                continue;
            }
            for (at, part) in line.split('`').enumerate() {
                if at % 2 == 1 {
                    said.push_str("code");
                    continue;
                }
                for word in part.split_inclusive(char::is_whitespace) {
                    let inner = word.trim_matches(|one: char| !one.is_alphanumeric() && !matches!(one, '(' | ')'));
                    let has_joint = inner.char_indices().any(|(at, one)| {
                        let next = inner[at + one.len_utf8()..].chars().next();
                        matches!(one, '.' | '_' | ':' | '(' | '\\') && next.is_some_and(|next| !next.is_whitespace())
                    });
                    if has_joint && inner.chars().any(char::is_alphabetic) && !inner.starts_with('(') {
                        said.push_str(&word.replace(inner, "code"));
                    } else {
                        said.push_str(word);
                    }
                }
            }
        }
    }
    said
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
    let lower = spoken(question).to_lowercase().replace(['\'', '’'], "");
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
    fn a_conversation_that_goes_on_follows_the_settings_and_is_never_allowed_more_by_them() {
        let before = Choices::default();
        let mut own = before.clone();
        own.set_model(Some("its own".into()));
        own.programs.leave = Leave::Auto;
        let mut now = before.clone();
        now.set_model(Some("another".into()));
        (now.programs.downloads, now.programs.leave, now.helpers) = (Downloads::Never, Leave::Off, Leave::Auto);
        let after = own.after(&before, &now);
        assert_eq!((after.programs.downloads, after.programs.leave), (Downloads::Never, Leave::Off));
        assert_eq!((after.helpers, after.model()), (Leave::Off, own.model()));
        assert_eq!(own.after(&now, &now), own, "what was not changed stays");
    }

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
        for quoted in [
            "What does `socket.create_connection()` do here?",
            "Why does socket.create_connection() fail?",
            "Explain this.\n```python\nadd(x)\ndelete(y)\n```",
            "What happens here:\n    remove(x)\n    update = make(y)",
            "`fix_all()`, is that right?",
            "Is this right? create_connection(host) returns a socket.",
        ] {
            assert_ne!(wish(quoted), Wish::Change, "{quoted}");
        }
        assert_eq!(wish("Replace `a` with `b`."), Wish::Change);
        assert_eq!(wish("Fix socket.create_connection() in the appendix."), Wish::Change);
        assert_eq!(wish("The second case"), Wish::Unclear);
        assert_eq!(leave(Wish::Explain, Leave::Auto, true), Leave::Off);
        assert_eq!(leave(Wish::Change, Leave::Auto, true), Leave::Auto);
        assert_eq!(leave(Wish::Change, Leave::Auto, false), Leave::Off);
        assert_eq!(leave(Wish::Unclear, Leave::Auto, true), Leave::Ask);
        assert_eq!(leave(Wish::Unclear, Leave::Off, true), Leave::Off);
    }

    #[test]
    fn a_key_has_limits_and_a_plan_has_no_count() {
        let most = |count| Some(Count::Most(count));
        let usual = Choices::default();
        let once = Limits { requests: most(24), seconds: None, dollars: Some("2.00".into()) };
        assert_eq!(usual.limits(true), once);
        let all = Limits { seconds: Some(900), ..once };
        assert_eq!(Choices { persist: true, ..usual.clone() }.limits(true), all);
        assert_eq!(Choices { helpers: Leave::Ask, ..usual.clone() }.limits(true), all);
        let plan = Choices { persist: true, pays: Pays::Chatgpt, ..usual.clone() };
        let free = Limits { requests: Some(Count::UNLIMITED), seconds: Some(3600), dollars: None };
        assert_eq!(plan.limits(true), free);
        assert_eq!(serde_json::to_value(&free).unwrap()["requests"], "unlimited");
        // A Lemma that cannot do that keeps to its own count, and nobody makes one up for it.
        assert_eq!(plan.limits(false).requests, None);
        assert_eq!(Choices { requests: Some(5), ..plan.clone() }.limits(true).requests, most(5));
        // A plan that was switched off does not pay, and neither does one at Anthropic.
        assert_eq!(Choices { with_plan: false, ..plan.clone() }.limits(true), all);
        assert_eq!(Choices { provider: Provider::Anthropic, ..plan }.pays(), Pays::ApiKey);
        let without = Choices { persist: true, dollars: Dollars::Without, seconds: Some(60), ..usual };
        assert_eq!(without.limits(true), Limits { requests: most(24), seconds: Some(60), dollars: None });
    }

    #[test]
    fn what_was_chosen_about_downloads_is_never_widened() {
        let read = |text: &str| serde_json::from_str::<Programs>(text).unwrap().downloads;
        assert_eq!(read(r#"{"acquire":false}"#), Downloads::Ask);
        assert_eq!(read(r#"{"acquire":true}"#), Downloads::Common);
        assert_eq!(read(r#"{"downloads":"never"}"#), Downloads::Never);
        let fields =
            |downloads, asks| Programs { downloads, ..Programs::default() }.fields(asks).unwrap()["acquire"].clone();
        assert_eq!(fields(Downloads::Ask, true), "ask");
        assert_eq!(fields(Downloads::Common, true), "common");
        for one in [Downloads::Ask, Downloads::Common, Downloads::Never] {
            assert_eq!(fields(one, false), false, "one that cannot ask gets nothing");
        }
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
        let usual = Programs::default().fields(true).unwrap();
        assert_eq!((usual["permission"].as_str(), usual["acquire"].as_str()), (Some("ask"), Some("ask")));
        assert_eq!(Programs { leave: Leave::Off, ..Programs::default() }.fields(true), None);
        let large = Programs { keep: false, keep_large: true, seconds: Some(5), ..Programs::default() };
        let large = large.fields(true).unwrap();
        assert_eq!((large["keep_large"].as_bool(), large["seconds"].as_u64()), (Some(false), Some(60)));
    }

    #[test]
    fn choices_from_another_version_are_read() {
        let kept: Choices = serde_json::from_str(r#"{"persist":true,"later":1,"programs":{"lean":true}}"#).unwrap();
        assert!(kept.persist && kept.programs.lean && kept.programs.keep && kept.with_plan);
    }
}
