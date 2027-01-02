//! What Lemma says about a question, made into what somebody can read.
//!
//! A question comes as numbered events, live or from the saved conversation, and both
//! lead to the same [`Exchange`]. What a model says about its own work is never shown
//! as more than that: only a check of Lemma's makes something checked.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Provider;
use super::desk::is_change;
use super::receipts::fresh;

/// One question with everything that has come of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exchange {
    pub run: String,
    pub conversation: String,
    /// As Lemma got it, with whatever was put below the question.
    pub prompt: String,
    /// The last event that is in here.
    pub seq: u64,
    pub stands: Stands,
    pub parts: Vec<Part>,
    /// What really holds for it, as Lemma says.
    pub settings: Option<Settings>,
    /// What is going on right now. It is on no record.
    pub progress: Option<String>,
    /// That is a download, which can be given up without the question.
    pub is_getting: bool,
    pub approval: Option<Approval>,
    pub work: Work,
    /// What the host has worked out for it, such as builds.
    pub findings: Vec<Finding>,
    /// The documents that were not as they had been when the question was asked.
    pub changed: Vec<String>,
    attempt: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stands {
    /// Nobody has confirmed it yet.
    #[default]
    Sent,
    /// It begins by itself once the one before it is answered.
    Queued,
    /// It waits for somebody, for this reason.
    Held(String),
    Active,
    Paused(End),
    Finished(End),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct End {
    pub reason: String,
    pub code: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text {
        text: String,
        attempt: u32,
    },
    /// What the researcher has added meanwhile.
    Added(String),
    Did(Did),
}

/// Something that was done on the way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Did {
    pub kind: Deed,
    /// In words. `{}` stands for the document.
    pub words: String,
    pub document: Option<String>,
    /// The name of it in Lemma's records: a program, a file or a check.
    pub item: Option<String>,
    pub url: Option<String>,
    pub is_trouble: bool,
    /// The change, whose receipt says more.
    pub operation: Option<String>,
    /// The state of the file that was read.
    pub revision: Option<String>,
}

/// What it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    Read,
    Change,
    Build,
    Lean,
    LookUp,
    Program,
    /// Only this one says that something was checked.
    Check,
    Helper,
    Note,
}

/// Something that waits for a yes or a no.
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    pub name: String,
    pub kind: Wants,
    pub operations: Vec<Operation>,
    /// The line itself, for what is only shown to whoever wants to see all of it.
    pub about: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wants {
    Documents,
    Computation,
    Delegation,
    /// Something has to be downloaded first.
    Acquisition,
}

/// What a program needs and is not here.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub components: Vec<Component>,
    pub download_bytes: Option<u64>,
    pub disk_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Component {
    /// `package`, `library` or `compiler`.
    pub kind: String,
    pub name: String,
    pub version: Option<String>,
    pub from: String,
    /// Lemma knows the name as one that many use.
    pub familiar: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Operation {
    pub tool: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Work {
    pub requests: u64,
    pub checks: u64,
    pub attempts: u64,
    /// At list prices, where there is one.
    pub dollars: Option<String>,
    /// How many additions nobody has dealt with.
    pub unaddressed: u64,
    pub provisional: Option<Provisional>,
}

/// Work that is there although it is no answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Provisional {
    pub attempt: u64,
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Finding {
    pub kind: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub outdated: bool,
}

/// What holds for a question.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub provider: String,
    /// `api_key` or `chatgpt`.
    pub auth: String,
    pub payer: String,
    pub model: String,
    pub effort: Option<String>,
    pub persist: bool,
    pub limits: Limits,
    pub web: String,
    pub workspace: Option<Workspace>,
    pub computation: Option<Value>,
    pub delegation: Option<String>,
}

/// How often a model may be asked for one question.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Count {
    Most(u64),
    Without(Unlimited),
}

/// The word for no count at all. Lemma knows it if it has `unlimited_requests`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unlimited {
    #[serde(rename = "unlimited")]
    Unlimited,
}

impl Count {
    pub const UNLIMITED: Self = Self::Without(Unlimited::Unlimited);

    pub fn said(self) -> String {
        match self {
            Self::Most(count) => format!("{count} requests"),
            Self::Without(_) => "no limit on requests".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests: Option<Count>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dollars: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub project: String,
    pub permission: String,
}

/// What came of reading an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    /// It is in.
    New,
    /// It was there already, or says nothing.
    Nothing,
    /// Some before it are missing. Whoever shows this asks for them.
    Gap,
}

fn text<'a>(event: &'a Value, name: &str) -> &'a str {
    event[name].as_str().unwrap_or_default()
}

fn maybe(event: &Value, name: &str) -> Option<String> {
    event[name].as_str().filter(|text| !text.is_empty()).map(str::to_owned)
}

impl Exchange {
    /// A question that was just sent and that nobody has confirmed.
    pub fn sent(prompt: String, conversation: String) -> Self {
        Self { prompt, conversation, ..Self::default() }
    }

    pub fn is_over(&self) -> bool {
        matches!(self.stands, Stands::Finished(_))
    }

    /// Whether somebody helps with it right now.
    pub fn has_helper(&self) -> bool {
        let of_helpers = || {
            self.parts.iter().filter_map(|part| match part {
                Part::Did(did) if did.kind == Deed::Helper => did.item.as_deref(),
                _ => None,
            })
        };
        // One is named when it begins, and once more when it was read.
        let last = of_helpers().next_back();
        last.is_some() && of_helpers().filter(|one| Some(*one) == last).count() % 2 == 1
    }

    /// Whether Lemma is at it.
    pub fn is_active(&self) -> bool {
        matches!(self.stands, Stands::Active | Stands::Sent)
    }

    /// Whether it waits for a yes that only the process which asked can take. Lemma puts a
    /// change of documents on record, but not what a program or a helper was about to do.
    pub fn is_bound(&self) -> bool {
        self.wants_answer() && self.approval.as_ref().is_some_and(|one| one.kind != Wants::Documents)
    }

    /// Whether it goes on only once the researcher has said yes or no.
    pub fn wants_answer(&self) -> bool {
        matches!(self.stands, Stands::Paused(_)) && self.approval.is_some()
    }

    /// The answer so far: what the last attempt has said.
    pub fn answer(&self) -> String {
        let texts = self.parts.iter().filter_map(|part| match part {
            Part::Text { text, attempt } if *attempt == self.attempt => Some(text.as_str()),
            _ => None,
        });
        texts.collect::<Vec<_>>().join("\n\n")
    }

    /// Whether a text is of an attempt that another one has taken the place of.
    pub fn is_earlier(&self, attempt: u32) -> bool {
        attempt < self.attempt
    }

    /// Take in something that Lemma has said about this question.
    pub fn take(&mut self, event: &Value) -> Took {
        if let Some(seq) = event["seq"].as_u64().filter(|_| !matches!(text(event, "event"), "attached" | "run")) {
            if seq <= self.seq {
                return Took::Nothing;
            }
            if seq > self.seq + 1 {
                return Took::Gap;
            }
            self.seq = seq;
        }
        if let Some(settings) = event.get("settings").and_then(|one| serde_json::from_value(one.clone()).ok()) {
            self.settings = Some(settings);
        }
        let did = match text(event, "event") {
            "accepted" => {
                self.run = text(event, "run").to_owned();
                if let Some(conversation) = maybe(event, "conversation") {
                    self.conversation = conversation;
                }
                if let Some(prompt) = maybe(event, "prompt") {
                    self.prompt = prompt;
                }
                self.stands = Stands::Active;
                None
            }
            "text" => {
                self.progress = None;
                let delta = text(event, "delta");
                match self.parts.last_mut() {
                    Some(Part::Text { text, attempt }) if *attempt == self.attempt => text.push_str(delta),
                    _ => self.parts.push(Part::Text { text: delta.to_owned(), attempt: self.attempt }),
                }
                return Took::New;
            }
            "attempt" => {
                self.attempt = event["attempt"].as_u64().unwrap_or(0) as u32;
                Some(Did::note(format!("Began attempt {}.", self.attempt)))
            }
            "amended" => {
                // Where to look was said to the model and not by the researcher.
                let added = Part::Added(super::context::asked(text(event, "text")).to_owned());
                // It can come once more after a process has ended.
                if !self.parts.contains(&added) {
                    self.parts.push(added);
                }
                self.approval = None;
                None
            }
            "addressed" => Some(Did::note(format!("About what you added, the model says: {}", text(event, "how")))),
            "condensed" => Some(Did::note(
                "The conversation is long, so the model now reads a summary of its beginning. It can look up the rest."
                    .into(),
            )),
            "withheld" => Some(Did::note("Three replies got no further, so the next one has to be an answer.".into())),
            "check" => Some(check(event)),
            "research" => research(event),
            "tool" => {
                self.progress = None;
                tool(event)
            }
            "helper" => helper(event),
            "findings" => {
                self.findings = serde_json::from_value(event["findings"].clone()).unwrap_or_default();
                None
            }
            "approval_required" => {
                self.approval = approval(event);
                None
            }
            "progress" => {
                self.changed.extend(
                    event["changed"].as_array().into_iter().flatten().filter_map(|one| Some(one.as_str()?.to_owned())),
                );
                self.progress = progress(event).or(self.progress.take());
                self.is_getting = matches!(text(event, "step"), "choosing" | "downloading" | "unpacking");
                None
            }
            "paused" | "finished" => {
                (self.progress, self.is_getting) = (None, false);
                self.work = serde_json::from_value(event.clone()).unwrap_or_default();
                let end = End::of(event);
                let waits = end.code == "approval_required";
                self.approval.take_if(|_| !waits);
                let is_over = text(event, "event") == "finished";
                self.stands = if is_over { Stands::Finished(end) } else { Stands::Paused(end) };
                None
            }
            "resumed" => {
                (self.stands, self.approval, self.is_getting) = (Stands::Active, None, false);
                self.changed.clear();
                None
            }
            "held" => {
                self.stands = Stands::Held(text(event, "code").to_owned());
                None
            }
            // How it stands by now, whatever its events have said so far.
            "run" | "attached" | "ack" => {
                if let Some(run) = maybe(event, "run") {
                    self.run = run;
                }
                if let Some(conversation) = maybe(event, "conversation") {
                    self.conversation = conversation;
                }
                self.stand_as(text(event, "state"), event);
                let waits = (text(event, "event"), text(event, "state"), text(event, "code"));
                if waits == ("run", "paused", "approval_required") {
                    // What was asked is worth nothing for a Lemma that was started since, and then it is not named.
                    self.approval.take_if(|own| maybe(event, "approval").as_ref() != Some(&own.name));
                }
                None
            }
            _ => return Took::Nothing,
        };
        // After a crash the last thing can be said once more.
        if let Some(did) = did
            && self.parts.last() != Some(&Part::Did(did.clone()))
        {
            self.parts.push(Part::Did(did));
        }
        Took::New
    }

    fn stand_as(&mut self, state: &str, event: &Value) {
        let end = End::of(event);
        let stands = match state {
            "queued" => Stands::Queued,
            "held" => Stands::Held(maybe(event, "held").unwrap_or(end.code)),
            "active" => Stands::Active,
            "paused" => Stands::Paused(end),
            "finished" => Stands::Finished(end),
            _ => return,
        };
        // An answer to a command can be behind the events.
        let is_known = matches!((&self.stands, &stands), (Stands::Paused(a) | Stands::Finished(a), Stands::Paused(b) | Stands::Finished(b)) if b.code.is_empty() && b.reason.is_empty() && *a != *b);
        if !is_known {
            self.stands = stands;
        }
    }

    /// How it stands, in a sentence, if there is something to say that the answer does
    /// not.
    pub fn said(&self, provider: Provider) -> Option<String> {
        let end = match &self.stands {
            Stands::Held(code) if code.is_empty() => {
                return Some("This question waits. It is sent when you say so.".into());
            }
            Stands::Held(code) => return Some(format!("This question waits. {}", why(code, "", provider))),
            Stands::Paused(end) | Stands::Finished(end) => end,
            _ => return None,
        };
        let code = end.code.as_str();
        Some(match end.reason.as_str() {
            "answered" => return None,
            "supported" => {
                "The answer cites a check that Lemma has made. It covers what that check says, and nothing else.".into()
            }
            "unverified" if code == "candidate" => "Nobody has checked this. The model calls it a candidate.".into(),
            "unverified" => "Nobody has checked this. A check turned the attempt down.".into(),
            "partial" => "The model says that a part of this is still open.".into(),
            "blocked" if code == "reported" => {
                "The model says that something is in its way that it cannot remove.".into()
            }
            "blocked" => "Lemma ended this, because another attempt would not have got any further.".into(),
            "stopped" if code == "action_unresolved" => why(code, "", provider),
            "stopped" => "Stopped.".into(),
            "refused" => "The model declined to answer.".into(),
            "incomplete" => match code {
                "empty_response" => "The model sent no text. Ask again.".into(),
                "max_output_tokens" => {
                    "The answer is cut short. It reached the most that this model may write at once.".into()
                }
                _ => "The answer is cut short.".into(),
            },
            "limit" => limit(code),
            _ => match code {
                "requests" | "time" | "cost" => limit(code),
                _ => why(code, &end.detail, provider),
            },
        })
    }
}

fn limit(code: &str) -> String {
    match code {
        "time" => "The time for this question is used up.",
        "requests" => "The requests for this question are used up.",
        "cost" => "The limit in dollars is reached: another request could have gone beyond it.",
        _ => "A limit of this question is reached.",
    }
    .into()
}

impl End {
    fn of(event: &Value) -> Self {
        let [reason, code, detail] = ["reason", "code", "detail"].map(|name| text(event, name).to_owned());
        Self { reason, code, detail }
    }
}

impl Did {
    fn new(kind: Deed, words: impl Into<String>) -> Self {
        let words = words.into();
        Self { kind, words, document: None, item: None, url: None, is_trouble: false, operation: None, revision: None }
    }

    fn note(words: String) -> Self {
        Self::new(Deed::Note, words)
    }

    /// With the name of its document, if somebody knows that.
    pub fn said(&self, name: impl Fn(&str) -> Option<String>) -> String {
        let document = self.document.as_deref().and_then(name).unwrap_or_else(|| "a document".into());
        self.words.replace("{}", &document)
    }
}

fn check(event: &Value) -> Did {
    let accepted = event["accepted"] == true;
    let summary = text(event, "summary");
    let words = if accepted { format!("Check accepted: {summary}") } else { format!("Check turned down: {summary}") };
    Did { item: maybe(event, "evidence"), is_trouble: !accepted, ..Did::new(Deed::Check, words) }
}

fn research(event: &Value) -> Option<Did> {
    let url = maybe(event, "url");
    let place = url.as_deref().map(|url| url.trim_start_matches("https://").trim_start_matches("http://"));
    let words = match (text(event, "act"), place) {
        ("search", _) => {
            let queries = event["queries"].as_array().into_iter().flatten().filter_map(Value::as_str);
            let queries: Vec<String> = queries.map(|query| format!("“{query}”")).collect();
            match queries.is_empty() {
                true => "Searched the web.".into(),
                false => format!("Searched the web for {}.", queries.join(", ")),
            }
        }
        ("open", Some(place)) => format!("Opened {place}."),
        ("find", Some(place)) => format!("Looked for “{}” in {place}.", text(event, "pattern")),
        _ => return None,
    };
    let is_trouble = event["failed"] == true;
    let words = if is_trouble { format!("{words} That brought nothing.") } else { words };
    Some(Did { url, is_trouble, ..Did::new(Deed::LookUp, words) })
}

fn helper(event: &Value) -> Option<Did> {
    let who = match text(event, "role") {
        "explorer" => "The helper who looks into a part",
        "solver" => "The helper who works it out alone",
        "reviewer" => "The reviewer",
        _ => return None,
    };
    let words = match text(event, "act") {
        "begun" => match text(event, "task").split_whitespace().collect::<Vec<_>>().join(" ") {
            task if task.is_empty() => format!("{who} has begun."),
            task => format!("{who} has begun: {task}"),
        },
        "read" => format!(
            "The model has read what came of that. {who} {}.",
            match text(event, "how") {
                "" | "finished" => "was done",
                _ => "did not get to the end",
            }
        ),
        _ => return None,
    };
    let number = event["number"].as_u64().unwrap_or(1);
    let item = Some(format!("{}-{number}", text(event, "role")));
    Some(Did { item, ..Did::new(Deed::Helper, words) })
}

/// What became of a request of the model's.
fn tool(event: &Value) -> Option<Did> {
    let (name, outcome, about) = (text(event, "tool"), text(event, "outcome"), &event["about"]);
    let is_done = outcome == "completed";
    let mut did = match name {
        "read_document" | "read_selection" | "list_documents" | "read_changes" | "read_artifact" => {
            let words = match (name, is_done) {
                // That it looked is of no interest as long as it worked.
                ("read_changes", _) => return None,
                ("list_documents", true) => "Looked at what the project contains.".into(),
                ("list_documents", false) => "Could not see what the project contains.".into(),
                ("read_selection", true) => "Read the selected passage in {}.".into(),
                ("read_selection", false) => "Could not read the selected passage.".into(),
                ("read_artifact", true) => "Read what a build has left.".into(),
                ("read_artifact", false) => "Could not read what a build has left.".into(),
                (_, true) => match about["line"].as_u64().filter(|line| *line > 1) {
                    Some(line) => format!("Read {{}} from line {line}."),
                    None => "Read {}.".into(),
                },
                (_, false) => "Could not read a document: {why}.".into(),
            };
            Did::new(Deed::Read, words)
        }
        "list_papers" | "search_papers" | "read_pages" | "view_page" => {
            let paper = maybe(about, "name");
            let words = match (name, is_done, paper) {
                ("list_papers", true, _) => "Looked at which papers there are.".into(),
                ("list_papers", false, _) => "Could not see which papers there are: {why}.".into(),
                ("search_papers", true, Some(paper)) => format!("Searched {paper}."),
                ("search_papers", true, None) => "Searched the papers.".into(),
                ("search_papers", false, _) => "Could not search the papers: {why}.".into(),
                (_, true, paper) => {
                    let paper = paper.unwrap_or_else(|| "a paper".into());
                    let doing = if name == "view_page" { "Looked at" } else { "Read" };
                    match pages(about) {
                        Some(pages) => format!("{doing} {pages} of {paper}."),
                        None => format!("{doing} {paper}."),
                    }
                }
                (_, false, Some(paper)) => format!("Could not read {paper}: {{why}}."),
                (_, false, None) => "Could not read a paper: {why}.".into(),
            };
            Did { revision: maybe(about, "revision"), ..Did::new(Deed::Read, words) }
        }
        "build_document" | "read_build" => {
            let words = match (is_done, text(about, "state")) {
                (true, "failed") => "{} does not build.",
                (true, _) => "{} builds.",
                // It only asked again.
                _ if name == "read_build" => return None,
                _ => "Did not build it: {why}.",
            };
            Did { is_trouble: words.contains("not"), ..Did::new(Deed::Build, words) }
        }
        "read_lean" => {
            Did::new(Deed::Lean, if is_done { "Asked Lean about {}." } else { "Lean had no answer about it: {why}." })
        }
        "edit_document" | "create_document" | "move_document" | "delete_document" | "insert_figure" => {
            let done = match name {
                "edit_document" => ["Changed {}.", "Did not change anything: {why}."],
                "create_document" => ["Made {}.", "Did not make a document: {why}."],
                "move_document" => ["Gave {} its new name.", "Did not rename anything: {why}."],
                "delete_document" => ["Deleted {}.", "Did not delete anything: {why}."],
                _ => ["Put a figure into {}.", "Did not put a figure in: {why}."],
            };
            let words = match outcome {
                "unknown" => "Nobody knows whether this change has happened.",
                _ => done[usize::from(!is_done)],
            };
            let operation = maybe(event, "operation");
            Did { operation, ..Did::new(Deed::Change, words) }
        }
        "run_python" | "run_cpp" | "solve_sat" | "check_lean" | "run_file" => program(event),
        "verify" => Did {
            is_trouble: true,
            item: maybe(event, "evidence"),
            ..Did::new(Deed::Check, "A check could not be confirmed, so the answer does not rest on it.")
        },
        _ => return None,
    };
    if did.words.contains("{why}") {
        did.words = did.words.replace("{why}", refusal(outcome));
    }
    did.is_trouble |= !is_done && did.kind != Deed::Program;
    did.document = maybe(about, "document");
    Some(did)
}

/// Which pages were read, such as `p. 4–6`.
fn pages(about: &Value) -> Option<String> {
    let all: Vec<u64> = match &about["pages"] {
        Value::Array(all) => all.iter().filter_map(Value::as_u64).collect(),
        Value::Null => about["page"].as_u64().into_iter().collect(),
        one => one.as_u64().into_iter().collect(),
    };
    match (all.iter().min()?, all.iter().max()?) {
        (first, last) if first == last => Some(format!("p. {first}")),
        (first, last) => Some(format!("p. {first}–{last}")),
    }
}

fn program(event: &Value) -> Did {
    let who = match (text(event, "tool"), text(event, "language")) {
        ("run_cpp", _) | (_, "cpp") => "A C++ program",
        ("solve_sat", _) => "The solver",
        ("check_lean", _) => "Lean",
        _ => "A Python program",
    };
    let time = match event["ms"].as_u64() {
        Some(ms @ 1..1_000) => format!(" after {ms} ms"),
        Some(ms @ 1_000..600_000) => format!(" after {:.1} s", ms as f64 / 1000.0),
        Some(ms @ 600_000..) => format!(" after {} min", ms / 60_000),
        _ => String::new(),
    };
    let outcome = text(event, "outcome");
    let words = match outcome {
        "completed" | "source_written" => format!("{who} ran to its end{time}."),
        "exception" | "nonzero_exit" => format!("{who} ended with an error{time}."),
        "not_compiled" => format!("{who} did not compile."),
        "time_limit" | "cpu_limit" => format!("{who} was ended: its time was up."),
        "memory_limit" => format!("{who} was ended: it needed too much memory."),
        "output_limit" | "disk_limit" | "proof_limit" => format!("{who} was ended: it wrote too much."),
        "cancelled" => format!("{who} was stopped."),
        "permission_withdrawn" => format!("{who} was ended, because it is not allowed any more."),
        "unconfirmed" => format!("{who} gave an answer{time} that nobody has confirmed."),
        "elaboration_failed" => format!("{who} does not accept the source."),
        "goals_remain" => format!("{who} accepts what is there, but the proof is not complete."),
        "elaborated" => format!("{who} finds no error, but the statement is not proven."),
        "accepted_with_assumptions" => format!("{who} accepts the proof, but it rests on other axioms."),
        "independently_rechecked" => format!("{who} and two other checkers accept the proof{time}."),
        "unavailable" => format!("{who} did not run. {}", why(text(event, "why"), "", Provider::OpenAi)),
        _ => format!("{who} did not get to its end."),
    };
    // Files that it was to leave.
    let missing: Vec<&str> = event["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let words = if missing.is_empty() { words } else { format!("{words} It left no {}.", missing.join(" and no ")) };
    let is_fine = matches!(outcome, "completed" | "source_written" | "independently_rechecked") && missing.is_empty();
    let item = maybe(event, "job").or_else(|| maybe(event, "item"));
    Did { is_trouble: !is_fine, item, ..Did::new(Deed::Program, words) }
}

/// Why a request about the project was turned down.
fn refusal(code: &str) -> &'static str {
    match code {
        "conflict" => "that passage has changed meanwhile",
        "no_match" => "the text to replace is not there",
        "ambiguous" => "the text to replace is there more than once",
        "not_found" => "there is no such thing in this project",
        "not_allowed" => "that is not allowed here",
        "manual" => "you decide when to build",
        "outdated" => "that was about an earlier text",
        "unavailable" => "it is out of reach right now",
        "unsupported" => "eXposition cannot do that",
        "too_large" => "it is too large",
        "invalid" => "the request made no sense",
        "cancelled" => "it was called off",
        "rejected" => "you said no",
        "unknown" => "nobody knows what came of it",
        _ => "it did not work",
    }
}

fn progress(event: &Value) -> Option<String> {
    let name = text(event, "name");
    let of = |words: &str| if name.is_empty() { format!("{words}…") } else { format!("{words} {name}…") };
    let share = match (event["done"].as_u64(), event["all"].as_u64()) {
        (Some(done), Some(all)) if all > 0 => format!(" {} of {}", bytes(done), bytes(all)),
        _ => String::new(),
    };
    Some(match text(event, "step") {
        "choosing" => "Looking for what the program needs…".into(),
        "downloading" => format!("{}{share}", of("Downloading")),
        "unpacking" => of("Unpacking"),
        "building" => of("Preparing"),
        "compiling" => "Compiling…".into(),
        "running" => match text(event, "language") {
            "" => "A program is running…".into(),
            language => format!("A {language} program is running…"),
        },
        "checking" => "Checking…".into(),
        "waiting" => "Waiting until another program is done…".into(),
        _ => return None,
    })
}

pub fn bytes(count: u64) -> String {
    match count {
        0..1_024 => format!("{count} bytes"),
        1_024..1_048_576 => format!("{} KB", count / 1_024),
        1_048_576..1_073_741_824 => format!("{:.1} MB", count as f64 / 1_048_576.0),
        _ => format!("{:.1} GB", count as f64 / 1_073_741_824.0),
    }
}

fn approval(event: &Value) -> Option<Approval> {
    Some(Approval {
        name: maybe(event, "approval")?,
        kind: match text(event, "kind") {
            "" => Wants::Documents,
            "computation" => Wants::Computation,
            "delegation" => Wants::Delegation,
            "acquisition" => Wants::Acquisition,
            _ => return None,
        },
        operations: serde_json::from_value(event["operations"].clone()).ok()?,
        about: event.clone(),
    })
}

impl Approval {
    /// What a yes would allow, without what a model says about it.
    pub fn asks(&self) -> String {
        let count = self.operations.len();
        match self.kind {
            Wants::Documents if self.operations.iter().any(|one| one.tool == "delete_document") => {
                "Lemma wants to delete a document. Is that all right?".into()
            }
            Wants::Documents if count == 1 => "Lemma wants to make this change. Is that all right?".into(),
            Wants::Documents => format!("Lemma wants to make these {count} changes. Is that all right?"),
            Wants::Computation => "Lemma wants to run this program on your computer, cut off from your files and the \
                                   network. Is that all right?"
                .into(),
            Wants::Delegation => {
                "Lemma wants to have a helper work on a part of this. That uses more of the limits of \
                                  this question. Is that all right?"
                    .into()
            }
            Wants::Acquisition => self.sets_up(),
        }
    }

    pub fn plan(&self) -> Plan {
        serde_json::from_value(self.about["plan"].clone()).unwrap_or_default()
    }

    /// What is to be set up, and for what, in the words of somebody who knows none of the names.
    fn sets_up(&self) -> String {
        let plan = self.plan();
        let has = |names: &[&str]| plan.components.iter().any(|one| names.contains(&one.name.as_str()));
        let what = if plan.components.iter().any(|one| one.kind == "compiler") {
            "a C++ compiler"
        } else if has(&["matplotlib", "seaborn", "plotly"]) {
            "plotting"
        } else if has(&["sympy", "mpmath"]) {
            "symbolic algebra"
        } else if has(&["numpy", "scipy", "pandas"]) {
            "numerical tools"
        } else {
            return match plan.components.as_slice() {
                [only] => format!("Set up “{}” for this calculation?", only.name),
                all => format!("Set up {} components for this calculation?", all.len()),
            };
        };
        let is_picture = |one: &Value| {
            let name = one.as_str().or(one["name"].as_str()).unwrap_or_default().to_lowercase();
            [".png", ".svg", ".pdf", ".jpg"].iter().any(|end| name.ends_with(end))
        };
        let outputs = self.operations.iter().filter_map(|one| one.arguments["outputs"].as_array()).flatten();
        let purpose = if outputs.into_iter().any(is_picture) { "create this figure" } else { "do this calculation" };
        format!("Set up {what} to {purpose}?")
    }
}

impl Operation {
    pub fn is_change(&self) -> bool {
        is_change(&self.tool)
    }
}

/// What a code of Lemma's means, and what helps.
pub fn why(code: &str, detail: &str, provider: Provider) -> String {
    let who = provider.name();
    let may_cost = "It may still count toward your usage.";
    match code {
        "" => "It did not get to the end.".into(),
        "held" => "Paused.".into(),
        "consent_required" => "Nobody was there, so Lemma waited before it asked again.".into(),
        "interrupted" => "Lemma ended before this was finished. Everything up to there is saved.".into(),
        "request_unresolved" => format!("Lemma ended while a request was on its way. {may_cost} It is not sent again."),
        "input_changed" => {
            "The documents changed between your question and the first request, so nothing was sent.".into()
        }
        "approval_required" => {
            "This waited for a yes, and that is not open any more. Lemma asks again if it goes on.".into()
        }
        "approval_outdated" => "That was about something else by now. Nothing was done.".into(),
        "action_unresolved" => "Nobody knows yet whether a change has happened. Go on, and eXposition looks it up. \
                                Nothing is done twice."
            .into(),
        "host_unavailable" => "The project was out of reach. Nothing was changed.".into(),
        "payer_changed" => "Somebody else has paid for this conversation so far. Nothing was sent.".into(),
        "connection_changed" => "The key was changed meanwhile, so nothing more was sent.".into(),
        "api_key_required" => format!("There is no {who} key yet. Add one in the settings."),
        "auth_not_allowed" => "Paying with a ChatGPT plan is switched off here.".into(),
        "workspace_required" => {
            "This key is for a whole organization. Add the workspace that pays in the settings.".into()
        }
        "storage_unavailable" => {
            "The protected storage of Windows is out of reach right now, so there is no key.".into()
        }
        "key_unusable" => "That cannot be a key.".into(),
        "invalid_api_key" | "authentication_error" | "http_401" => format!("{who} did not accept this key."),
        "missing_scope" | "insufficient_permissions" | "permission_error" => {
            format!("This key is not allowed to ask a model. Its owner can change that at {who}.")
        }
        "insufficient_quota" | "credit_balance_exhausted" | "billing_error" => {
            format!("There is no credit left for this key. Whoever pays for it can add some at {who}.")
        }
        "organization_spend_limit_exceeded"
        | "enforced_spend_limit_reached"
        | "project_spend_limit_exceeded"
        | "api_key_spend_limit_exceeded"
        | "organization_usage_limit_exceeded" => format!("A spending limit at {who} is reached."),
        "rate_limit_exceeded" | "rate_limit_error" | "slow_down" => {
            format!("{who} gets too many requests from this account right now. Go on in a moment.")
        }
        "unsupported_country_region_territory" | "data_residency_mismatch" | "http_403" | "forbidden" => {
            format!("{who} does not allow this from this account or region.")
        }
        "bio_policy"
        | "content_policy_violation"
        | "cyber_policy"
        | "inference_hook_denied"
        | "misalignment_policy_violation"
        | "invalid_prompt" => {
            format!("{who} has turned this down under its rules. Ask anything else in a new conversation.")
        }
        "model_not_found" | "not_found_error" | "model_unsupported" => {
            "This model is not available to you. Choose another one in the settings.".into()
        }
        "model_changed" => "A conversation keeps its model. Begin a new one to use another.".into(),
        "effort_unsupported" => "This model does not know that effort. Choose another one.".into(),
        "persist_unsupported" => "This model cannot work with Persist.".into(),
        "tools_unsupported" => "This model cannot use tools.".into(),
        "context_full" | "context_length_exceeded" | "request_too_large" => {
            "This is more than the model can read at once. Begin a new conversation.".into()
        }
        "server_is_overloaded"
        | "policy_capacity_unavailable"
        | "server_error"
        | "overloaded_error"
        | "api_error"
        | "timeout_error"
        | "http_500"
        | "http_502"
        | "http_503"
        | "http_504"
        | "http_529" => format!("{who} cannot answer right now. Go on later."),
        "request_timeout" => format!("{who} says that the request took too long. {may_cost}"),
        "unreachable" => {
            format!("{who} could not be reached, so nothing was sent. Is there a connection to the internet?")
        }
        "untrusted" => format!("The connection could not be confirmed as {who}'s, so nothing was sent."),
        "connection_lost" => format!("The connection was cut before the answer was complete. {may_cost}"),
        "stream_ended" => format!("The answer ended before it was complete. {may_cost}"),
        "connection_silent" => format!("The connection was silent for too long. {may_cost}"),
        "unreadable_response" | "response_too_large" | "unsupported_content" | "unexpected_stop" => {
            format!("The answer could not be read. {may_cost}")
        }
        "schema_enforcement_failed" => format!("The model did not complete its answer. {may_cost}"),
        "web_sealed" => {
            "This conversation has something in it that was not meant for a public search. Look it up in a \
                         new conversation."
                .into()
        }
        "web_unsupported" => "There is no web search for this model or account.".into(),
        "web_not_cached" => format!("{who} has only live search."),
        "web_uncapped" => "Nobody can say what a search costs at most, so it does not go together with a limit in \
                           dollars."
            .into(),
        "cost_of_plan" => "A plan has no price for each request, so there is no limit in dollars.".into(),
        "cost_unsupported" | "cost_unknown" | "cost_uncounted" => {
            "Lemma does not know what this costs, so it cannot keep to a limit in dollars.".into()
        }
        "prices_outdated" => "The prices that Lemma knows are too old for a limit in dollars.".into(),
        "trust_required" => "This takes a project that you trust.".into(),
        "run_open" => "An earlier question of this conversation is not over yet.".into(),
        "conversation_busy" => "Another window has this conversation.".into(),
        "busy" | "history_busy" => "Lemma is at something else right now. Try again in a moment.".into(),
        "not_running" | "closing" | "internal" => "Lemma was not running, so nothing was sent.".into(),
        "history_full" | "disk_full" | "disk_low" | "storage" => "There is no room left on the disk.".into(),
        "grants_required" => "What programs, helpers and the project may do has to be said again.".into(),
        "project_required" | "project_changed" | "no_workspace" => {
            "This question belongs to another project. Open that one to go on.".into()
        }
        "capability_missing" => "This question needs something that is not there right now.".into(),
        "no_such_limit" => "This question has no such limit.".into(),
        "computation_unavailable" | "helper_modified" | "helper_missing" | "runtime_modified" | "runtime_missing" => {
            "No program can run here, because a part of Lemma is missing or was changed.".into()
        }
        "memory_unavailable" => "This computer does not have enough memory free for that.".into(),
        "has_artifacts" => "Programs have left files in this conversation.".into(),
        "still_needed" => "Something else that is kept needs it.".into(),
        "item_removed" | "artifact_gone" => "That file was removed.".into(),
        "item_damaged" | "artifact_damaged" => "That file is missing or was changed.".into(),
        "unknown_item" | "artifact_unknown" | "evidence_unknown" => {
            "There is nothing with this name among the files and checks of Lemma.".into()
        }
        "artifact_in_use" => "Something is using that file right now.".into(),
        "file_unfit" | "too_large" => "That file is empty, or larger than what Lemma keeps.".into(),
        "file_changed" | "file_unreadable" | "incomplete" | "hash_differs" => {
            "That file could not be read as a whole. Nothing was kept.".into()
        }
        "unknown_checker" => "There is no checker with this name.".into(),
        "unknown_run" | "unknown_conversation" => "Lemma has no such conversation any more.".into(),
        "history_newer" => "A newer Lemma has saved these conversations, so this one leaves them alone.".into(),
        "history_damaged" | "history_unavailable" => "The saved conversations cannot be read right now.".into(),
        "tools_busy" | "tools_locked" => "Something is using that right now.".into(),
        "unknown_package" | "tool_unknown" => "There is no package with this name.".into(),
        "cancelled" | "stopped" => "Called off. Nothing has changed.".into(),
        "signed_out" => "You are signed out of ChatGPT. Sign in again in the settings.".into(),
        "already_signed_in" => "You are signed in already.".into(),
        "plan_off" | "subscription_sharing_user_not_eligible" | "account_rejected" => {
            "This ChatGPT account does not let its plan be used here.".into()
        }
        "browser_unavailable" => "The browser did not open, so there was no sign-in.".into(),
        "sign_in_declined" => "The browser says that you declined. Nothing has changed.".into(),
        "sign_in_timed_out" | "invalid_grant" => "The sign-in took too long. Nothing has changed.".into(),
        "other_account" => "That was another ChatGPT account.".into(),
        "sign_in_renewed" => "OpenAI wanted the sign-in renewed, and that is done. Go on.".into(),
        "renewal_failed" | "registration_gone" => {
            "Your ChatGPT sign-in has run out. Sign in again in the settings.".into()
        }
        "clock_wrong" => "The sign-in could not be confirmed. Is the clock of this computer right?".into(),
        "subscription_sharing_usage_limit_exceeded" => "The usage limit of your ChatGPT plan is reached.".into(),
        code if code.starts_with("subscription_sharing") || code.starts_with("chatpass") => {
            "ChatGPT does not allow this with your plan right now.".into()
        }
        code if code.starts_with("sign_in") || code.starts_with("registration") || code == "identity_unverified" => {
            "The sign-in did not work. Nothing has changed.".into()
        }
        code if code.starts_with("evidence") => "Lemma's records of files and checks cannot be read right now.".into(),
        // What is meant for a terminal helps nobody here.
        code if detail.is_empty() || detail.contains('`') => format!("That did not work ({}).", plain(code)),
        code => format!("That did not work ({}, {}).", plain(code), plain(detail)),
    }
}

/// What somebody else has written, short and on one line.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// A command with a name that no other one had.
pub fn command(op: &str, mut fields: Value) -> (String, String) {
    let id = fresh("x");
    (fields["v"], fields["op"], fields["id"]) = (json!(1), json!(op), json!(id));
    // A field that is empty counts as left out.
    if let Some(fields) = fields.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    (id, fields.to_string())
}

/// What a question would have to go without the amount that it may use up by itself.
pub fn is_plan(auth: &str) -> bool {
    auth == "chatgpt"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(events: &[Value]) -> Exchange {
        let mut exchange = Exchange::sent("Is this correct?".into(), String::new());
        for (number, event) in events.iter().enumerate() {
            let mut event = event.clone();
            (event["run"], event["seq"]) = (json!("r1"), json!(number + 1));
            assert_eq!(exchange.take(&event), Took::New, "{event}");
        }
        exchange
    }

    #[test]
    fn an_answer_is_read_from_its_events() {
        let exchange = all(&[
            json!({ "event": "accepted", "prompt": "Is this correct?", "conversation": "c1" }),
            json!({ "event": "tool", "tool": "read_selection", "operation": "q1", "outcome": "completed",
                    "about": { "document": "d-1", "line": 4 } }),
            json!({ "event": "text", "delta": "No. " }),
            json!({ "event": "text", "delta": "It takes compactness." }),
            json!({ "event": "finished", "reason": "answered", "requests": 2, "checks": 0, "attempts": 1 }),
        ]);
        assert_eq!(exchange.answer(), "No. It takes compactness.");
        assert!(exchange.is_over() && exchange.said(Provider::OpenAi).is_none());
        let Part::Did(did) = &exchange.parts[0] else { panic!() };
        assert_eq!(did.said(|name| (name == "d-1").then(|| "one.tex".into())), "Read the selected passage in one.tex.");
        assert_eq!((exchange.conversation.as_str(), exchange.work.requests), ("c1", 2));
    }

    #[test]
    fn nothing_comes_twice_and_a_gap_is_noticed() {
        let mut exchange = all(&[json!({ "event": "accepted" }), json!({ "event": "text", "delta": "a" })]);
        let text = |seq: u64| json!({ "event": "text", "delta": "b", "run": "r1", "seq": seq });
        assert_eq!(exchange.take(&text(2)), Took::Nothing);
        assert_eq!(exchange.take(&text(4)), Took::Gap);
        assert_eq!(exchange.take(&text(3)), Took::New);
        assert_eq!(exchange.answer(), "ab");
        // What has no number and says nothing is nothing.
        assert_eq!(exchange.take(&json!({ "event": "another_kind", "run": "r1" })), Took::Nothing);
    }

    #[test]
    fn only_the_last_attempt_is_the_answer() {
        let exchange = all(&[
            json!({ "event": "accepted" }),
            json!({ "event": "text", "delta": "First." }),
            json!({ "event": "attempt", "attempt": 2 }),
            json!({ "event": "text", "delta": "Second." }),
            json!({ "event": "paused", "reason": "limit", "code": "requests", "requests": 24,
                    "provisional": { "attempt": 2, "complete": true } }),
        ]);
        assert_eq!(exchange.answer(), "Second.");
        assert!(exchange.is_earlier(0) && !exchange.is_over());
        assert_eq!(exchange.said(Provider::OpenAi).unwrap(), "The requests for this question are used up.");
        assert_eq!(exchange.work.provisional, Some(Provisional { attempt: 2, complete: true }));
    }

    #[test]
    fn what_waits_for_a_yes_goes_once_it_is_over() {
        let wants = json!({ "event": "approval_required", "approval": "a1", "project": "p", "amendments": 0,
            "operations": [{ "tool": "edit_document", "arguments": { "document": "d-1" } }] });
        let begun = [json!({ "event": "accepted" }), wants, json!({ "event": "paused", "code": "approval_required" })];
        let mut exchange = all(&begun);
        let approval = exchange.approval.clone().unwrap();
        assert_eq!((approval.name.as_str(), approval.kind), ("a1", Wants::Documents));
        assert_eq!(approval.asks(), "Lemma wants to make this change. Is that all right?");
        exchange.take(&json!({ "event": "resumed", "run": "r1", "seq": 4 }));
        assert_eq!((exchange.approval.as_ref(), &exchange.stands), (None, &Stands::Active));
    }

    #[test]
    fn a_model_checks_nothing() {
        let did = |event: Value| match all(&[json!({ "event": "accepted" }), event]).parts.pop() {
            Some(Part::Did(did)) => did,
            part => panic!("{part:?}"),
        };
        let left = did(json!({ "event": "tool", "tool": "run_python", "outcome": "completed", "ms": 15,
            "missing": ["a.svg", "b.csv"] }));
        assert!(left.is_trouble);
        assert_eq!(left.said(|_| None), "A Python program ran to its end after 15 ms. It left no a.svg and no b.csv.");
        let ran = did(json!({ "event": "tool", "tool": "run_python", "outcome": "completed", "ms": 1500 }));
        assert_eq!((ran.kind, ran.words.as_str()), (Deed::Program, "A Python program ran to its end after 1.5 s."));
        let accepted = did(json!({ "event": "check", "accepted": true, "summary": "n = 7", "evidence": "ev-1" }));
        assert_eq!((accepted.kind, accepted.item.as_deref()), (Deed::Check, Some("ev-1")));
        let edit = json!({ "event": "tool", "tool": "edit_document", "operation": "r1.1", "outcome": "conflict" });
        let edit = did(edit);
        assert!(edit.is_trouble && edit.words.contains("has changed meanwhile"));
        let all = [ran.words, accepted.words];
        assert!(all.iter().all(|words| !words.to_lowercase().contains("verified") && !words.contains("proof")));
    }

    #[test]
    fn a_state_of_a_question_does_not_hide_why_it_ended() {
        let mut exchange = all(&[
            json!({ "event": "accepted" }),
            json!({ "event": "paused", "reason": "interrupted", "code": "connection_lost" }),
        ]);
        exchange.take(&json!({ "event": "ack", "id": "x", "run": "r1", "state": "paused" }));
        assert!(exchange.said(Provider::Anthropic).unwrap().contains("may still count"));
        exchange.take(&json!({ "event": "ack", "id": "x", "run": "r1", "state": "active" }));
        assert_eq!(exchange.stands, Stands::Active);
    }

    #[test]
    fn a_code_that_nobody_knows_is_shown_as_such() {
        assert_eq!(why("brand_new", "", Provider::OpenAi), "That did not work (brand_new).");
        assert_eq!(why("brand_new", "See `lemma x`.", Provider::OpenAi), "That did not work (brand_new).");
        assert!(why("invalid_api_key", "", Provider::Anthropic).starts_with("Anthropic"));
        let (id, line) = command("start", json!({ "prompt": "x", "model": null }));
        assert!(line.contains(&id) && !line.contains("model"));
    }
}
