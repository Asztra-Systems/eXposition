//! Lemma in the window, with a runtime that only this test plays. What a question is
//! given, what it may do, and what becomes of it.

use exposition_workspace::lemma::bundle::Variant;
use exposition_workspace::lemma::receipts::namespace;
use exposition_workspace::lemma::{Engine, Line, Provider, Ready};
use exposition_workspace::wire::{ToDesktop, ToRuntime};
use serde_json::{Value, json};

use super::projects::{Desk, desk};
use super::typesetting::answer;
use super::*;
use crate::assistant::choices::{Dollars, Leave};
use crate::assistant::engines::Fault;
use crate::assistant::thread::{Asked, Notice};
use crate::link::News;

const MAIN: &str =
    "\\documentclass{article}\n\\begin{document}\n\\input{parts/spaces}\n\\input{parts/values}\n\\end{document}\n";
const SPACES: &str = "\\begin{definition}\\label{def:space}\nA space is a metric space.\n\\end{definition}\n";
const VALUES: &str = "\\begin{theorem}\\label{thm:max}\nEvery continuous function on a space attains a maximum, see \
                      \\ref{def:space}.\n\\end{theorem}\n";
const THEOREM: &str = "Every continuous function on a space attains a maximum";
const CAPABILITIES: [&str; 14] = [
    "durable",
    "recovery",
    "models",
    "web",
    "services",
    "binding",
    "computation",
    "evidence",
    "tools",
    "delegation",
    "deletion",
    "accounts",
    "approvals",
    "workspace",
];

/// A window with a project, and everything that it has said to Lemma.
struct Played {
    desk: Desk,
    said: Rc<RefCell<Vec<ToRuntime>>>,
    /// The position after each run's last event.
    seq: u64,
}

impl Played {
    fn new() -> Self {
        let desk = desk();
        desk.make(&[("Book/main.tex", MAIN), ("Book/parts/spaces.tex", SPACES), ("Book/parts/values.tex", VALUES)]);
        let mut played = Self { said: desk.test.shell.assistant.engines.link.play(), desk, seq: 0 };
        played.open("Book/main.tex");
        played.open("Book/parts/values.tex");
        played
    }

    fn open(&mut self, name: &str) {
        let path = self.desk.at(name);
        self.desk.open(&path);
        self.desk.until("the file is there", |desk| desk.front().is_some_and(|front| front == path));
    }

    fn select(&mut self, words: &str) {
        let source = Effect::untrack(|| self.desk.test.shell.front_source()).expect("a source");
        let at = source.file.text().find(words).expect(words);
        source.select(at..at + words.len());
        self.desk.test.settle();
    }

    fn lines(&self, op: &str) -> Vec<Value> {
        let read = |one: &ToRuntime| match one {
            ToRuntime::Say { line, .. } => serde_json::from_str::<Value>(line.text()).ok(),
            _ => None,
        };
        self.said.borrow().iter().filter_map(read).filter(|line| line["op"] == op).collect()
    }

    fn last(&self, op: &str) -> Value {
        self.lines(op).pop().unwrap_or_else(|| panic!("{op} was not said"))
    }

    fn hear(&mut self, message: ToDesktop) {
        let assistant = self.desk.test.shell.assistant.clone();
        Effect::untrack(|| assistant.hear(News::Message(message)));
        self.desk.test.settle();
    }

    fn says(&mut self, line: Value) {
        self.hear(ToDesktop::Said { provider: Provider::OpenAi, line: Line::new(line.to_string()) });
    }

    /// Lemma runs, and a key can pay.
    fn is_ready(&mut self) {
        self.is_ready_with(CAPABILITIES.map(str::to_owned).into(), Vec::new());
    }

    fn is_ready_with(&mut self, capabilities: Vec<String>, damaged: Vec<String>) {
        let ready = Ready {
            session: 1,
            process: 1,
            variant: Variant::Full,
            revision: "test".into(),
            capabilities,
            with_plan: true,
            damaged,
        };
        self.hear(ToDesktop::Engine { provider: Provider::OpenAi, engine: Engine::Ready(ready) });
        for asked in self.lines("accounts") {
            self.says(json!({ "event": "accounts", "id": asked["id"], "methods": ["api_key", "chatgpt"],
                "accounts": { "api_key": { "state": "ready", "payer": "p1" }, "chatgpt": { "state": "signed_out" } } }));
        }
    }

    fn ask(&mut self, words: &str) {
        let assistant = self.desk.test.shell.assistant.clone();
        assistant.thread().set_draft(words);
        Effect::untrack(|| assistant.send());
        self.desk.test.settle();
        // The sources are read on a thread.
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(5));
            self.desk.test.settle();
        }
    }

    /// The first question, which Lemma takes on.
    fn asks_first(&mut self, words: &str) -> Value {
        self.ask(words);
        self.is_ready();
        self.begun("r1")
    }

    /// Lemma takes on the last question under this name.
    fn begun(&mut self, run: &str) -> Value {
        self.until_said("start");
        let start = self.last("start");
        self.seq = 1;
        self.says(json!({ "event": "accepted", "id": start["id"], "run": run, "conversation": "c1", "seq": 1 }));
        start
    }

    fn until_said(&mut self, op: &str) {
        for _ in 0..500 {
            if !self.lines(op).is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
            self.desk.test.settle();
        }
        panic!("{op} was never said");
    }

    fn goes_on(&mut self, run: &str, mut event: Value) {
        self.seq += 1;
        (event["run"], event["seq"]) = (run.into(), self.seq.into());
        self.says(event);
    }

    fn ends(&mut self, run: &str) {
        self.goes_on(run, json!({ "event": "text", "text": "An answer." }));
        self.goes_on(run, json!({ "event": "finished", "reason": "answered", "requests": 1 }));
    }

    fn project(&self) -> String {
        self.desk.test.shell.assistant.thread().project.as_ref().expect("a project").name.clone()
    }

    /// The name that Lemma has for a file.
    fn document(&self, name: &str) -> String {
        self.desk.test.shell.state.document_name(&self.project(), name).unwrap()
    }

    /// Lemma wants something for this question. What it gets is returned.
    fn wants(&mut self, run: &str, operation: &str, tool: &str, arguments: Value) -> Value {
        let (project, selection) = (self.project(), self.last("start")["selection"].clone());
        self.says(json!({ "event": "request", "run": run, "operation": operation, "tool": tool, "project": project,
            "arguments": arguments, "group": { "id": "g1", "index": 0, "count": 1 }, "selection": selection }));
        self.until_answered(operation)
    }

    fn until_answered(&mut self, operation: &str) -> Value {
        for _ in 0..500 {
            if let Some(found) = self.lines("result").into_iter().rfind(|line| line["operation"] == operation) {
                return found;
            }
            std::thread::sleep(Duration::from_millis(5));
            self.desk.test.settle();
        }
        panic!("{operation} was never answered");
    }

    fn read(&mut self, run: &str, operation: &str, name: &str) -> Value {
        let document = self.document(name);
        let got = self.wants(run, operation, "read_document", json!({ "document": document, "start": 0 }));
        assert_eq!(got["outcome"], "completed", "{got}");
        got["result"].clone()
    }

    fn notice(&self) -> Option<Notice> {
        self.desk.test.shell.assistant.thread().notice.get_untracked()
    }

    fn asked(&self) -> Rc<Asked> {
        self.desk.test.shell.assistant.thread().asked.get_untracked().last().expect("a question").clone()
    }

    fn draft(&self) -> String {
        self.desk.test.draft()
    }
}

#[test]
fn a_question_is_about_what_is_marked_and_what_is_on_the_screen() {
    let mut played = Played::new();
    played.open("Book/parts/spaces.tex");
    played.desk.test.focus(Region::Tabs);
    played.select("a metric space");
    played.desk.test.type_in("a compact metric space");
    played.open("Book/parts/values.tex");
    played.select(THEOREM);
    let start = played.asks_first("Is this correct?");
    // The words of the researcher are first and whole.
    assert!(start["prompt"].as_str().unwrap().starts_with("Is this correct?"), "{start}");
    assert!(!start["prompt"].as_str().unwrap().contains("compact"), "places are told, and no text");
    assert_eq!(start["workspace"]["permission"], "read_only", "{start}");
    assert_eq!(start["workspace"]["project"], played.project());
    assert!(start["expects"].as_array().is_some_and(|all| !all.is_empty() && all.len() <= 64), "{start}");
    assert!(!start.to_string().contains("values.tex\"") && !start.to_string().contains("Users"), "no path: {start}");

    let selection = played.wants("r1", "q1", "read_selection", json!({}));
    assert_eq!(selection["result"]["text"], THEOREM, "{selection}");
    let definition = played.read("r1", "q2", "parts/spaces.tex");
    assert!(definition["text"].as_str().unwrap().contains("a compact metric space"), "{definition}");
}

#[test]
fn what_is_marked_later_belongs_to_the_next_question() {
    let mut played = Played::new();
    played.select(THEOREM);
    played.asks_first("Is this correct?");
    played.select("see");
    let selection = played.wants("r1", "q1", "read_selection", json!({}));
    assert_eq!(selection["result"]["text"], THEOREM, "{selection}");
}

#[test]
fn a_question_that_only_asks_changes_nothing() {
    let mut played = Played::new();
    played.select(THEOREM);
    played.asks_first("Is this correct?");
    let text = played.read("r1", "q1", "parts/values.tex");
    let change = json!({ "document": text["document"], "revision": text["revision"],
        "changes": [{ "old": "a space", "new": "a compact space" }] });
    let got = played.wants("r1", "q2", "edit_document", change);
    assert_eq!(got["outcome"], "refused", "{got}");
    assert_eq!(played.desk.read("Book/parts/values.tex").unwrap(), VALUES);
}

#[test]
fn a_change_needs_trust_and_happens_once() {
    let mut played = Played::new();
    played.select(THEOREM);
    played.ask("Repair this theorem.");
    played.is_ready();
    assert!(played.lines("start").is_empty(), "nothing is sent before the project is trusted");
    answer(&mut played.desk, "Allow changes");
    let start = played.begun("r1");
    assert_eq!(start["workspace"]["permission"], "auto", "{start}");
    assert_eq!(start["workspace"]["trusted"], true, "{start}");

    let text = played.read("r1", "q1", "parts/values.tex");
    let change = json!({ "document": text["document"], "revision": text["revision"],
        "changes": [{ "old": "a space", "new": "a compact space" }] });
    let got = played.wants("r1", "q2", "edit_document", change.clone());
    assert_eq!(got["outcome"], "completed", "{got}");
    // The answer was lost on its way, and Lemma asks what became of it. Then it asks once more.
    let project = played.project();
    let asks = |word: &str| {
        json!({ "event": word, "run": "r1", "operation": "q2", "tool": "edit_document", "project": project,
            "arguments": change, "group": { "id": "g1", "index": 0, "count": 1 } })
    };
    for word in ["reconcile", "request"] {
        played.says(asks(word));
        let again = played.until_answered("q2");
        assert_eq!((&again["outcome"], &again["result"]), (&got["outcome"], &got["result"]), "{word}");
    }
    assert_eq!(played.lines("result").iter().filter(|line| line["operation"] == "q2").count(), 3);
    let shown = Effect::untrack(|| played.desk.test.shell.front_source()).unwrap().file.text().to_string();
    assert_eq!(shown.matches("compact").count(), 1, "{shown}");
}

#[test]
fn to_be_asked_each_time_holds_for_the_next_question_as_well() {
    let mut played = Played::new();
    played.ask("Repair the theorem.");
    played.is_ready();
    answer(&mut played.desk, "Ask each time");
    assert_eq!(played.begun("r1")["workspace"]["permission"], "ask");
    played.ends("r1");
    played.said.borrow_mut().clear();
    played.ask("Repair the definition.");
    assert!(played.desk.test.shell.over.get_untracked().is_none(), "it is not asked about a second time");
    assert_eq!(played.begun("r2")["workspace"]["permission"], "ask");
}

#[test]
fn what_follows_waits_and_what_is_added_now_does_not() {
    let mut played = Played::new();
    played.asks_first("Which assumptions are there?");
    played.ask("And which are used?");
    let queued = played.last("queue");
    assert_eq!(queued["conversation"], "c1");
    assert!(queued.get("auth").is_none() && queued.get("model").is_none(), "{queued}");
    assert_eq!(queued["workspace"]["project"], played.project(), "what it may read is said for it again");
    played.says(json!({ "event": "ack", "id": queued["id"], "run": "r2", "conversation": "c1", "state": "queued" }));
    assert_eq!(played.lines("start").len(), 1);

    let assistant = played.desk.test.shell.assistant.clone();
    assistant.thread().set_draft("Only the first one.");
    Effect::untrack(|| assistant.send_now());
    played.desk.test.settle();
    let added = played.last("steer");
    assert_eq!(added["run"], "r1", "{added}");
    assert!(added["prompt"].as_str().unwrap().starts_with("Only the first one."), "{added}");

    // The first one is stopped. Nothing says by itself that the next one is held.
    played.goes_on("r1", json!({ "event": "finished", "reason": "stopped", "requests": 1 }));
    let status = played.last("status");
    assert_eq!(status["run"], "r2", "{status}");
    played.says(json!({ "event": "run", "id": status["id"], "run": "r2", "state": "held", "seq": 0 }));
    let said = played.asked().now.borrow().said(Provider::OpenAi).unwrap_or_default();
    assert!(said.contains("waits"), "{said}");
}

#[test]
fn a_question_goes_out_once_lemma_is_free_unless_it_is_another_by_then() {
    let mut played = Played::new();
    played.ask("Which assumptions are there?");
    played.is_ready();
    played.until_said("start");
    let busy = |played: &mut Played| {
        let start = played.last("start");
        played.says(json!({ "event": "error", "id": start["id"], "code": "busy" }));
        assert!(matches!(played.notice(), Some(Notice::Waiting(_))));
    };
    busy(&mut played);
    assert_eq!(played.draft(), "Which assumptions are there?", "it stays where it was written");
    played.says(json!({ "event": "free" }));
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(5));
        played.desk.test.settle();
    }
    assert_eq!(played.lines("start").len(), 2);
    busy(&mut played);
    played.desk.test.shell.assistant.thread().set_draft("Which assum");
    played.says(json!({ "event": "free" }));
    assert_eq!(played.lines("start").len(), 2, "nobody sends half a question");
    assert!(matches!(played.notice(), Some(Notice::Trouble(_))));
    assert_eq!(played.draft(), "Which assum");
}

#[test]
fn another_account_pays_only_if_somebody_says_so() {
    let mut played = Played::new();
    played.asks_first("Which assumptions are there?");
    played.ends("r1");
    played.said.borrow_mut().clear();
    played.ask("And which are used?");
    let start = played.last("start");
    assert!(start["payer"].is_null(), "{start}");
    played.says(json!({ "event": "error", "id": start["id"], "code": "payer_changed" }));
    assert_eq!(played.notice(), Some(Notice::Payer));
    assert_eq!(played.draft(), "And which are used?");
    assert_eq!(played.lines("start").len(), 1, "it is not sent again by itself");
}

#[test]
fn what_is_looked_up_in_public_has_nothing_of_the_project() {
    let mut played = Played::new();
    played.select(THEOREM);
    let assistant = played.desk.test.shell.assistant.clone();
    Effect::untrack(|| assistant.begin(false, true));
    let start = played.asks_first("Is the extreme value theorem about compact spaces?");
    assert_eq!(start["web"], "cached", "{start}");
    for absent in ["workspace", "selection", "expects"] {
        assert!(start.get(absent).is_none_or(Value::is_null), "{absent}: {start}");
    }
    assert_eq!(start["prompt"], "Is the extreme value theorem about compact spaces?");
    played.ends("r1");
    // It is still that after it was closed.
    let (state, engine) = (&played.desk.test.shell.state, namespace(Provider::OpenAi));
    assert!(state.is_public(&engine, "c1"));
    // No project gets into it, and a limit in dollars cannot be kept there.
    let thread = assistant.thread();
    assert!(thread.project.is_none() && thread.is_public);
    thread.choices.update(|one| one.dollars = Dollars::Most("1".into()));
    played.said.borrow_mut().clear();
    played.ask("And about others?");
    assert!(played.lines("start").is_empty());
    assert_eq!(played.notice(), Some(Notice::Uncapped));
}

#[test]
fn a_question_that_nobody_confirmed_is_not_asked_twice() {
    let mut played = Played::new();
    played.ask("Which assumptions are there?");
    played.is_ready();
    played.until_said("start");
    let first = played.last("start");
    // Lemma is gone before it has said a word, and another one comes.
    let gone = ToDesktop::Engine {
        provider: Provider::OpenAi,
        engine: Engine::Gone(exposition_workspace::lemma::Gone::Ended),
    };
    played.hear(gone);
    let names: Vec<Value> = played.lines("start").into_iter().map(|line| line["id"].clone()).collect();
    assert!(names.iter().all(|name| *name == first["id"]), "{names:?}");
    assert!(played.draft().is_empty() || played.asked().is_unsure.get_untracked());
}

#[test]
fn a_refused_question_keeps_everything_it_was_given() {
    let mut played = Played::new();
    played.select(THEOREM);
    played.ask("Repair this.");
    played.is_ready();
    answer(&mut played.desk, "Allow changes");
    let assistant = played.desk.test.shell.assistant.clone();
    played.begun("r1");
    played.ends("r1");
    played.said.borrow_mut().clear();
    assistant.thread().leave.set(Some(Leave::Ask));
    played.ask("Repair it once more.");
    let start = played.last("start");
    assert_eq!(start["workspace"]["permission"], "ask");
    played.says(json!({ "event": "error", "id": start["id"], "code": "busy" }));
    let thread = assistant.thread();
    assert_eq!(thread.leave.get_untracked(), Some(Leave::Ask));
    assert!(thread.attached.get_untracked().or(thread.subject.get_untracked()).is_some());
}

#[test]
fn a_refused_question_goes_before_the_one_that_was_begun_since() {
    let mut played = Played::new();
    played.asks_first("Is this correct?");
    played.ends("r1");
    played.ask("What is a space?");
    let start = played.last("start");
    played.desk.test.shell.assistant.thread().set_draft("And a metric?");
    played.says(json!({ "event": "error", "id": start["id"], "code": "busy" }));
    assert_eq!(played.draft(), "What is a space?\nAnd a metric?");
}

#[test]
fn a_question_that_is_too_long_comes_back_at_once() {
    let mut played = Played::new();
    played.asks_first("Is this correct?");
    played.ends("r1");
    let (asked, long) = (played.lines("start").len(), "x".repeat(1 << 20));
    played.ask(&long);
    assert_eq!(played.lines("start").len(), asked);
    assert_eq!(played.draft(), long);
    assert!(matches!(played.notice(), Some(Notice::Trouble(text)) if text.contains("too long")));
    assert!(!played.desk.test.shell.assistant.thread().is_busy());
}

#[test]
fn more_of_what_is_used_up_is_allowed_with_a_click() {
    for (code, label, row, limits) in [
        ("requests", "Allow more requests", "6 more requests", json!({ "requests": 6 })),
        ("time", "Allow more time", "5 more minutes", json!({ "seconds": 300 })),
        ("cost", "Allow more cost", "$0.50 more", json!({ "dollars": "0.50" })),
    ] {
        let mut played = Played::new();
        played.asks_first("Which assumptions are there?");
        played.goes_on("r1", json!({ "event": "paused", "reason": "limit", "code": code, "requests": 24 }));
        played.desk.test.control("e");
        for name in [label, row] {
            let place = played.desk.place_of(name).unwrap_or_else(|| panic!("no {name}"));
            played.desk.click(place.center());
        }
        let resume = played.last("resume");
        assert_eq!((&resume["run"], &resume["limits"]), (&json!("r1"), &limits), "{resume}");
        // What it may do is said again, and only that.
        assert_eq!(resume["workspace"]["permission"], "read_only", "{resume}");
    }
}

#[test]
fn enter_that_is_held_asks_once() {
    let mut played = Played::new();
    played.select(THEOREM);
    played.desk.test.control("e");
    played.desk.test.type_in("Is this correct?");
    for _ in 0..4 {
        played.desk.test.press(NamedKey::Enter);
    }
    played.is_ready();
    played.begun("r1");
    for _ in 0..4 {
        played.desk.test.press(NamedKey::Enter);
    }
    assert_eq!((played.lines("start").len(), played.lines("queue").len()), (1, 0));
    let prompt = played.last("start")["prompt"].as_str().unwrap().to_owned();
    assert!(prompt.starts_with("Is this correct?"), "{prompt}");
}

#[test]
fn a_file_goes_to_lemma_with_the_chosen_columns_and_is_read_only_where_it_is_ticked() {
    let mut played = Played::new();
    played.desk.make(&[("Book/squares.csv", "who,n,square\nPRIVATE,1,1\nPRIVATE,2,4\n")]);
    played.desk.test.control("e");
    let (shell, path) = (played.desk.test.shell.clone(), played.desk.at("Book/squares.csv"));
    let panel = Effect::untrack(|| crate::bring::files(&shell, &shell.assistant.thread()));
    played.is_ready();
    let nothing = |played: &mut Played| {
        let asked = played.last("evidence");
        played.says(json!({ "event": "evidence", "id": asked["id"], "files": [], "checks": [], "programs": [] }));
    };
    nothing(&mut played);
    Effect::untrack(|| panel.stage(&path));
    for _ in 0..500 {
        if played.desk.place_of("Keep a copy").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
        played.desk.test.settle();
    }
    let click = |played: &mut Played, name: &str| {
        let place = played.desk.place_of(name).unwrap_or_else(|| panic!("no {name}"));
        played.desk.click(place.center());
    };
    // Without a column there is nothing to keep.
    click(&mut played, "Keep a copy");
    assert!(played.desk.place_of("Keep a copy").is_some() && played.lines("import").is_empty());
    for name in ["n", "square", "Keep a copy"] {
        click(&mut played, name);
    }
    // What becomes of the file now makes no difference.
    std::fs::write(&path, "changed").unwrap();
    let asked = played.lines("evidence").len();
    for _ in 0..500 {
        if played.lines("evidence").len() > asked.min(1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
        played.desk.test.settle();
    }
    nothing(&mut played);
    let taken = "n,square\n1,1\n2,4\n";
    for try_ in 0..2 {
        let import = played.last("import");
        assert_eq!(import["bytes"], taken.len(), "{import}");
        played.says(json!({ "event": "import", "id": import["id"], "offset": 0 }));
        let data = played.last("import_data");
        let sent = exposition_workspace::lemma::kept::decode(data["data"].as_str().unwrap()).unwrap();
        assert_eq!(String::from_utf8(sent).unwrap(), taken);
        if try_ == 0 {
            // Another Lemma is there now, which has to hear of it first.
            played.says(json!({ "event": "error", "id": data["id"], "code": "unknown_transfer" }));
            nothing(&mut played);
        } else {
            played.says(json!({ "event": "import_data", "id": data["id"], "offset": taken.len() }));
        }
    }
    let keep = played.last("keep");
    assert_eq!(keep["name"], "squares.csv");
    let file = json!({ "item": "art-1", "name": "squares.csv", "bytes": 17, "sha256": "0", "state": "present", "brought": true });
    played.says(json!({ "event": "ack", "id": keep["id"], "state": "started" }));
    played.says(json!({ "event": "done", "chore": keep["id"], "op": "keep", "result": file }));
    let listed = played.last("evidence");
    played.says(json!({ "event": "evidence", "id": listed["id"], "files": [file] }));

    played.ask("What is the largest square?");
    let start = played.begun("r1");
    assert_eq!(start["computation"]["inputs"], json!(["art-1"]), "{start}");
    let prompt = start["prompt"].as_str().unwrap();
    assert!(
        prompt.contains("- art-1: \"squares.csv\", 17 bytes, a table with the columns \"n\", \"square\""),
        "{prompt}"
    );
    assert!(!start.to_string().contains("PRIVATE") && !prompt.contains("who"), "{prompt}");
    assert_eq!(exposition_workspace::lemma::context::asked(prompt), "What is the largest square?");

    // Without the tick, what is going on may not read it any more, and neither may the next one.
    Effect::untrack(|| crate::bring::files(&shell, &shell.assistant.thread()));
    let listed = played.last("evidence");
    played.says(json!({ "event": "evidence", "id": listed["id"], "files": [file] }));
    click(&mut played, "squares.csv");
    assert_eq!(played.last("set_computation")["computation"]["inputs"], Value::Null);
    played.ends("r1");
    played.ask("And the smallest?");
    assert_eq!(played.last("start")["computation"]["inputs"], Value::Null);
    // A conversation in public is never offered one.
    let public = shell.assistant.begin(false, true);
    assert!(Effect::untrack(|| public.choices.get_untracked().programs.inputs.is_empty()));
}

#[test]
fn less_trust_counts_for_what_was_chosen_before_and_for_what_is_at_work() {
    let mut played = Played::new();
    let assistant = played.desk.test.shell.assistant.clone();
    let project = assistant.thread().project.clone().unwrap();
    Effect::untrack(|| assistant.set_trust(&project, Leave::Auto));
    assistant.thread().leave.set(Some(Leave::Auto));
    let start = played.asks_first("Repair this theorem.");
    assert_eq!(start["workspace"]["permission"], "auto", "{start}");
    let text = played.read("r1", "q1", "parts/values.tex");
    Effect::untrack(|| assistant.set_trust(&project, Leave::Ask));
    played.desk.test.settle();
    let said = played.last("set_permission");
    assert_eq!((&said["permission"], &said["trusted"]), (&json!("ask"), &json!(true)), "{said}");
    // Lemma may have asked before it heard of that.
    let change = json!({ "document": text["document"], "revision": text["revision"],
        "changes": [{ "old": "a space", "new": "a compact space" }] });
    let got = played.wants("r1", "r1.1", "edit_document", change);
    assert_eq!((&got["outcome"], &got["code"]), (&json!("refused"), &json!("not_allowed")), "{got}");
    assert_eq!(played.desk.read("Book/parts/values.tex").unwrap(), VALUES);
    played.ends("r1");
    // The conversation still says that files may be changed.
    assistant.thread().leave.set(Some(Leave::Auto));
    played.said.borrow_mut().clear();
    played.ask("Repair this theorem.");
    assert_eq!(played.begun("r2")["workspace"]["permission"], "ask");
}

#[test]
fn what_was_taken_back_does_not_come_again_with_the_next_yes() {
    let mut played = Played::new();
    let assistant = played.desk.test.shell.assistant.clone();
    assistant.thread().choices.update(|one| {
        one.helpers = Leave::Auto;
        one.programs.leave = Leave::Auto;
    });
    let start = played.asks_first("Is this correct?");
    assert_eq!(
        (&start["delegation"], &start["computation"]["permission"]),
        (&json!("auto"), &json!("auto")),
        "{start}"
    );
    let settings = json!({ "provider": "openai", "auth": "api_key", "payer": "p1", "model": "m", "effort": null,
        "persist": false, "limits": {}, "web": "off", "computation": { "permission": "auto" }, "delegation": "auto" });
    played.goes_on("r1", json!({ "event": "settings", "settings": settings }));
    let asked = played.asked();
    asked.now.borrow_mut().settings = serde_json::from_value(settings).unwrap();
    Effect::untrack(|| {
        let mut programs = assistant.thread().choices.get();
        programs.programs.leave = Leave::Off;
        assistant.set_programs(&asked, &programs.programs);
        assistant.set_helpers(&asked, Leave::Off);
    });
    played.goes_on("r1", json!({ "event": "paused", "code": "user", "reason": "paused" }));
    Effect::untrack(|| assistant.resume(&asked, None));
    played.desk.test.settle();
    let resume = played.last("resume");
    assert_eq!((&resume["delegation"], &resume["computation"]), (&Value::Null, &Value::Null), "{resume}");
}

#[test]
fn another_lemma_gets_no_answer_that_was_meant_for_the_last_one() {
    let mut played = Played::new();
    played.asks_first("Is this correct?");
    let project = played.project();
    let list = json!({ "event": "request", "run": "r1", "operation": "q1", "tool": "list_documents", "project": project,
        "arguments": {}, "group": { "id": "g1", "index": 0, "count": 1 } });
    // The folder is read on a thread, and Lemma ends before that is done.
    let heard = |played: &Played| played.lines("result").iter().filter(|line| line["operation"] == "q1").count();
    let assistant = played.desk.test.shell.assistant.clone();
    Effect::untrack(|| {
        assistant
            .hear(News::Message(ToDesktop::Said { provider: Provider::OpenAi, line: Line::new(list.to_string()) }));
        assistant.hear(News::Message(ToDesktop::Engine {
            provider: Provider::OpenAi,
            engine: Engine::Gone(exposition_workspace::lemma::Gone::Ended),
        }));
    });
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(5));
        played.desk.test.settle();
    }
    assert_eq!(heard(&played), 0);
    played.is_ready();
    played.says(list);
    assert_eq!(played.until_answered("q1")["outcome"], "completed");
    assert_eq!(heard(&played), 1);
}

#[test]
fn a_damaged_part_costs_the_programs_and_it_is_said_why() {
    let mut played = Played::new();
    let may_run = |start: &Value| start.get("computation").is_some_and(|one| !one.is_null());
    assert!(may_run(&played.asks_first("Is this correct?")));
    played.ends("r1");
    let assistant = played.desk.test.shell.assistant.clone();
    let no_programs = || Effect::untrack(|| assistant.engines.side(Provider::OpenAi).no_programs());
    let refused = Fault { code: "unsupported_operation".into(), detail: String::new() };
    assert_eq!(no_programs(), None);
    assert!(!assistant.explain(&refused, Provider::OpenAi).contains("Install eXposition again"));

    let gone = Engine::Gone(exposition_workspace::lemma::Gone::Ended);
    played.hear(ToDesktop::Engine { provider: Provider::OpenAi, engine: gone });
    assert_eq!(no_programs(), None, "nothing is known of one that is not there");
    let left = CAPABILITIES.into_iter().filter(|one| !matches!(*one, "computation" | "evidence" | "tools"));
    played.is_ready_with(left.map(str::to_owned).collect(), vec!["sat/cadical.exe".into()]);
    assert!(no_programs().is_some_and(|why| why.contains("missing or was changed")));
    assert!(assistant.explain(&refused, Provider::OpenAi).contains("Install eXposition again"));

    Effect::untrack(|| assistant.begin(true, false));
    assistant.thread().choices.update(|one| one.programs.leave = Leave::Auto);
    played.said.borrow_mut().clear();
    played.ask("Is the next one correct as well?");
    played.until_said("start");
    assert!(!may_run(&played.last("start")), "nothing is asked of it");
}

#[test]
fn whoever_comes_back_sees_what_is_still_at_work() {
    for (state, is_shown) in [("active", true), ("finished", false)] {
        let mut played = Played::new();
        played.asks_first("Is this correct?");
        let assistant = played.desk.test.shell.assistant.clone();
        // As in another window: this one has not heard of the question.
        Effect::untrack(|| assistant.begin(true, false));
        assistant.threads.update(|all| all.retain(|one| one.conversation.get_untracked().is_none()));
        let gone = Engine::Gone(exposition_workspace::lemma::Gone::Ended);
        played.hear(ToDesktop::Engine { provider: Provider::OpenAi, engine: gone });
        played.said.borrow_mut().clear();
        played.is_ready();
        let asked = played.last("status");
        assert_eq!(asked["run"], "r1");
        played.says(json!({ "event": "run", "id": asked["id"], "run": "r1", "conversation": "c1", "state": state,
            "seq": 1 }));
        assert_eq!(assistant.thread().conversation.get_untracked().is_some(), is_shown, "{state}");
    }
}

#[test]
fn a_question_that_lemma_had_already_is_caught_up_with() {
    let mut played = Played::new();
    played.ask("Is this correct?");
    played.is_ready();
    played.until_said("start");
    let start = played.last("start");
    assert!(played.lines("status").is_empty());
    played.says(json!({ "event": "accepted", "id": start["id"], "run": "r1", "conversation": "c1", "seq": 1,
        "state": "finished" }));
    assert_eq!(played.last("status")["run"], "r1");
}

#[test]
fn files_are_taken_back_one_after_the_other_and_a_changed_one_is_not_deleted_again() {
    let mut played = Played::new();
    let assistant = played.desk.test.shell.assistant.clone();
    let project = assistant.thread().project.clone().unwrap();
    Effect::untrack(|| assistant.set_trust(&project, Leave::Auto));
    played.asks_first("Add two chapters, and delete the one about spaces.");
    for (operation, name) in [("r1.1", "parts/one.tex"), ("r1.2", "parts/two.tex")] {
        let arguments = json!({ "name": name, "text": "New.\n" });
        let got = played.wants("r1", operation, "create_document", arguments);
        assert_eq!(got["outcome"], "completed", "{got}");
    }
    let asked = played.asked();
    let until = |played: &mut Played, what: &str, is_done: &dyn Fn(&Played) -> bool| {
        for _ in 0..1000 {
            if is_done(played) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
            played.desk.test.settle();
        }
        panic!("{what}: {:?}", played.asked().trouble.get_untracked());
    };
    Effect::untrack(|| assistant.undo_all(&asked));
    let is_there = |played: &Played, name: &str| played.desk.at(name).exists();
    until(&mut played, "both are gone", &|played| {
        !is_there(played, "Book/parts/one.tex") && !is_there(played, "Book/parts/two.tex")
    });
    until(&mut played, "both are said to be gone", &|played| {
        played.asked().changes.get_untracked().iter().all(|one| one.is_undone.get_untracked())
    });

    // A file that Lemma deleted comes back, is changed, and stays then.
    let text = played.read("r1", "q1", "parts/spaces.tex");
    asked.approved.borrow_mut().insert("a1".into());
    let wish = json!({ "event": "request", "run": "r1", "operation": "r1.3", "tool": "delete_document",
        "project": project.name, "arguments": { "document": text["document"], "revision": text["revision"] },
        "approval": "a1", "group": { "id": "g1", "index": 0, "count": 1 } });
    played.says(wish);
    assert_eq!(played.until_answered("r1.3")["outcome"], "completed");
    let change = asked.changes.get_untracked().pop().unwrap();
    assert!(!is_there(&played, "Book/parts/spaces.tex"));
    Effect::untrack(|| assistant.turn(&asked, &change, true));
    played.desk.test.settle();
    assert_eq!(played.desk.read("Book/parts/spaces.tex").unwrap(), SPACES);
    let mine = format!("{SPACES}% Mine.\n");
    std::fs::write(played.desk.at("Book/parts/spaces.tex"), &mine).unwrap();
    Effect::untrack(|| assistant.turn(&asked, &change, false));
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(5));
        played.desk.test.settle();
    }
    assert_eq!(played.desk.read("Book/parts/spaces.tex").unwrap(), mine);
    assert!(asked.trouble.get_untracked().is_some_and(|words| words.contains("was changed since, so it stays")));
    // As it was, it goes again.
    std::fs::write(played.desk.at("Book/parts/spaces.tex"), SPACES).unwrap();
    asked.trouble.set(None);
    Effect::untrack(|| assistant.turn(&asked, &change, false));
    until(&mut played, "it is gone again", &|played| !is_there(played, "Book/parts/spaces.tex"));
}
