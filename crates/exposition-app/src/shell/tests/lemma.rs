//! Lemma in the window, with a runtime that only this test plays. What a question is
//! given, what it may do, and what becomes of it.

use exposition_workspace::lemma::bundle::Variant;
use exposition_workspace::lemma::receipts::namespace;
use exposition_workspace::lemma::said::Part;
use exposition_workspace::lemma::{Engine, Lane, Line, Provider, Ready};
use exposition_workspace::tex::PageSpan;
use exposition_workspace::wire::{ToDesktop, ToRuntime};
use serde_json::{Value, json};

use super::projects::{Desk, desk};
use super::typesetting::answer;
use super::*;
use crate::assistant::choices::{Dollars, Leave};
use crate::assistant::engines::Fault;
use crate::assistant::materials::{Material, Stand};
use crate::assistant::thread::{Asked, Notice, Thread};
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
        self.hear(ToDesktop::Said { lane: Provider::OpenAi.into(), line: Line::new(line.to_string()) });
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
        self.hear(ToDesktop::Engine { lane: Provider::OpenAi.into(), engine: Engine::Ready(ready) });
        for asked in self.lines("accounts") {
            self.says(json!({ "event": "accounts", "id": asked["id"], "methods": ["api_key", "chatgpt"],
                "accounts": { "api_key": { "state": "ready", "payer": "p1" }, "chatgpt": { "state": "signed_out" } } }));
        }
    }

    fn ask(&mut self, words: &str) {
        let assistant = self.desk.test.shell.assistant.clone();
        assistant.thread().set_draft(words);
        Effect::untrack(|| assistant.send_in(&assistant.thread()));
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
    Effect::untrack(|| assistant.send_now(&assistant.thread()));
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
        played.all_are_busy();
        assert!(matches!(played.notice(), Some(Notice::Waiting(_))));
    };
    busy(&mut played);
    assert_eq!(played.draft(), "Which assumptions are there?", "it stays where it was written");
    played.says(json!({ "event": "free" }));
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(5));
        played.desk.test.settle();
    }
    let again = played.said_to(0, "start").len();
    assert_eq!(again, 2, "the first one is asked again");
    busy(&mut played);
    let before = played.lines("start").len();
    played.desk.test.shell.assistant.thread().set_draft("Which assum");
    played.says(json!({ "event": "free" }));
    assert_eq!(played.lines("start").len(), before, "nobody sends half a question");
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
    // A key that pays has a limit in dollars, and a search cannot keep to one. Somebody has to say so.
    played.ask("Is the extreme value theorem about compact spaces?");
    played.is_ready();
    assert!(played.lines("start").is_empty());
    assert_eq!(played.notice(), Some(Notice::Uncapped));
    Effect::untrack(|| assistant.search_without_cap(&assistant.thread()));
    let start = played.begun("r1");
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
        lane: Provider::OpenAi.into(),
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
    played.all_are_busy();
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
    played.desk.test.shell.assistant.thread().set_draft("And a metric?");
    played.all_are_busy();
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

/// Cards are there, and their files were looked at.
fn cards(played: &mut Played, count: usize) -> Vec<Rc<Material>> {
    for _ in 0..500 {
        let all = played.desk.test.shell.assistant.thread().materials.get_untracked();
        if all.len() == count && all.iter().all(|one| one.stand.with_untracked(|stand| *stand != Stand::Reading)) {
            played.desk.test.settle();
            return all;
        }
        std::thread::sleep(Duration::from_millis(5));
        played.desk.test.settle();
    }
    panic!("no {count} cards");
}

fn attach(played: &mut Played, name: &str) -> bool {
    let (shell, path) = (played.desk.test.shell.clone(), played.desk.at(name));
    let is_in = Effect::untrack(|| shell.assistant.attach_paths(&shell.assistant.thread(), &[path]));
    played.desk.test.settle();
    is_in
}

#[test]
fn a_table_goes_to_programs_with_the_chosen_columns_and_only_if_that_is_turned_on() {
    let mut played = Played::new();
    played.desk.make(&[("Book/squares.csv", "who,n,square\nPRIVATE,1,1\nPRIVATE,2,4\n")]);
    played.desk.test.control("e");
    let shell = played.desk.test.shell.clone();
    let thread = shell.assistant.thread();
    assert!(attach(&mut played, "Book/squares.csv"));
    let card = cards(&mut played, 1).remove(0);
    assert_eq!(Effect::untrack(|| card.seen()).unwrap().parts, ["who", "n", "square"]);
    // To attach it gives it to no program.
    assert!(card.in_chat.get_untracked() && !Effect::untrack(|| card.has_programs()));
    card.in_chat.set(false);
    card.chosen.set(vec![1, 2]);
    Effect::untrack(|| shell.assistant.use_in_programs(&thread, &card, true));
    played.is_ready();
    played.until_said("evidence");
    let nothing = |played: &mut Played| {
        let asked = played.last("evidence");
        played.says(json!({ "event": "evidence", "id": asked["id"], "files": [], "checks": [], "programs": [] }));
    };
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
    assert!(Effect::untrack(|| card.has_programs()));

    played.ask("What is the largest square?");
    let start = played.begun("r1");
    assert_eq!(start["computation"]["inputs"], json!(["art-1"]), "{start}");
    let prompt = start["prompt"].as_str().unwrap();
    let told = "- art-1: \"squares.csv\", 17 bytes, a table with the columns \"n\", \"square\"";
    assert!(prompt.contains(told), "{prompt}");
    assert!(!start.to_string().contains("PRIVATE") && !prompt.contains("who"), "{prompt}");
    assert!(!prompt.contains("read_pages"), "it is not for the conversation: {prompt}");
    assert_eq!(exposition_workspace::lemma::context::asked(prompt), "What is the largest square?");

    // The next question has it too, until it is taken away. That counts at once.
    assert!(card.is_sent.get_untracked());
    Effect::untrack(|| shell.assistant.remove_material(&thread, &card));
    assert_eq!(played.last("set_computation")["computation"]["inputs"], Value::Null);
    played.ends("r1");
    played.ask("And the smallest?");
    assert_eq!(played.last("start")["computation"]["inputs"], Value::Null);
    // A conversation in public is never given one.
    let public = shell.assistant.begin(false, true);
    assert!(!attach(&mut played, "Book/squares.csv"));
    assert!(
        public.materials.get_untracked().is_empty()
            && matches!(public.notice.get_untracked(), Some(Notice::Trouble(_)))
    );
}

/// What Lemma can do that reads papers.
fn reads_papers(played: &mut Played) {
    let mut capabilities: Vec<String> = CAPABILITIES.map(str::to_owned).into();
    capabilities.push("papers".into());
    played.is_ready_with(capabilities, Vec::new());
}

const PROBLEM: &str = "Open problem. Does every such space have a countable base?";

fn paper(pages: &[&[&str]]) -> Vec<u8> {
    exposition_workspace::tex::pdf::pdf_of("", pages)
}

/// From a question to a page of a PDF that nobody opened or attached, and back to that page.
#[test]
fn a_question_finds_the_paper_in_the_project_and_the_answer_leads_to_its_page() {
    let mut played = Played::new();
    let at = |played: &Played, name: &str| played.desk.at(name);
    for folder in ["Book/reading/old", "Elsewhere"] {
        fs::create_dir_all(at(&played, folder)).unwrap();
    }
    let real = paper(&[&["On bases", "An introduction."], &["Some lemmas."], &["Concluding remarks.", PROBLEM]]);
    fs::write(at(&played, "Book/reading/bases.pdf"), &real).unwrap();
    fs::write(at(&played, "Book/reading/old/bases.pdf"), paper(&[&["On bases", "A draft without problems."]])).unwrap();
    fs::write(at(&played, "Elsewhere/secret.pdf"), paper(&[&["PRIVATE-MARKER open problem countable base"]])).unwrap();

    played.ask("Find the open problem in the paper in this project.");
    reads_papers(&mut played);
    let start = played.begun("r1");
    assert_eq!(start["workspace"]["permission"], "read_only", "{start}");
    let listed = played.wants("r1", "q1", "list_papers", json!({}));
    let papers = listed["result"]["papers"].as_array().unwrap().clone();
    let names: Vec<&str> = papers.iter().filter_map(|one| one["name"].as_str()).collect();
    assert!(names.contains(&"reading/bases.pdf") && names.contains(&"reading/old/bases.pdf"), "{listed}");
    let found = played.wants("r1", "q2", "search_papers", json!({ "query": "open problem" }));
    let [one] = found["result"]["matches"].as_array().unwrap().as_slice() else { panic!("{found}") };
    assert_eq!((&one["name"], &one["page"]), (&json!("reading/bases.pdf"), &json!(3)), "{found}");
    let wanted = json!({ "document": one["document"], "revision": one["revision"], "first": 3, "last": 3 });
    let read = played.wants("r1", "q3", "read_pages", wanted);
    assert!(read["result"]["pages"][0]["text"].as_str().unwrap().contains(PROBLEM), "{read}");
    let all = format!("{listed}{found}{read}{start}");
    assert!(!all.contains("PRIVATE-MARKER") && !all.contains("secret") && !all.contains("Elsewhere"), "{all}");

    let (document, revision) = (one["document"].as_str().unwrap().to_owned(), one["revision"].clone());
    let about = json!({ "document": document, "name": "reading/bases.pdf", "revision": revision, "pages": [3] });
    played.goes_on("r1", json!({ "event": "tool", "tool": "read_pages", "outcome": "completed", "about": about }));
    let answer = format!("It asks whether [bases.pdf · p. 3](page:{document}/3 \"{PROBLEM}\").");
    played.goes_on("r1", json!({ "event": "text", "delta": answer }));
    played.goes_on("r1", json!({ "event": "finished", "reason": "answered", "requests": 1 }));
    let said = played.asked().said.get_untracked();
    assert!(
        said.parts.iter().any(|part| matches!(part, Part::Did(did) if did.words == "Read p. 3 of reading/bases.pdf."))
    );

    // The row below the answer leads there, as the words in it do.
    played.desk.test.control("e");
    let names = || played.desk.named().into_iter().map(|one| one.name).collect::<Vec<_>>();
    let place = played
        .desk
        .place_of("Open bases.pdf · p. 3")
        .unwrap_or_else(|| panic!("{:?} {:?} {:?}", names(), said.answer(), crate::markup::pages(&said.answer())));
    played.desk.click(place.center());
    let path = played.desk.at("Book/reading/bases.pdf");
    let at_page = |desk: &Desk, page: usize| {
        let paper = Effect::untrack(|| desk.test.shell.reference()).filter(|one| one.path == path);
        paper.is_some_and(|paper| Effect::untrack(|| paper.reader.page_shown()) == page)
    };
    played.desk.until("the third page is there", |desk| at_page(desk, 2));
    let opened = Effect::untrack(|| played.desk.test.shell.reference()).unwrap();
    played.desk.until("the words are pointed out", |_| Effect::untrack(|| opened.reader.is_pointing()));

    // Another file takes its place. Lemma cannot read on in it unawares, and the link says it.
    fs::write(&path, paper(&[&["Another paper"], &["Nothing"], &["A third page without it."], &["More"]])).unwrap();
    let wanted = json!({ "document": document, "revision": revision, "first": 2, "last": 2 });
    let stale = played.wants("r1", "q4", "read_pages", wanted);
    assert_eq!(stale["code"], "outdated", "{stale}");
    let asked = played.asked();
    let link = crate::markup::pages(&said.answer()).remove(0).1;
    let assistant = played.desk.test.shell.assistant.clone();
    Effect::untrack(|| assistant.follow_page(&asked, &link));
    played.desk.until("it is said that the file was replaced", |desk| {
        desk.test
            .shell
            .note
            .get_untracked()
            .is_some_and(|note| note.contains("was replaced since this answer. Page 3 is shown as it is now"))
    });
}

#[test]
fn a_paper_without_a_project_is_read_alone() {
    let mut played = Played::new();
    fs::create_dir_all(played.desk.at("Papers")).unwrap();
    fs::write(played.desk.at("Papers/alone.pdf"), paper(&[&["One"], &["The constant is seven."]])).unwrap();
    fs::write(played.desk.at("Papers/neighbour.pdf"), paper(&[&["PRIVATE-NEIGHBOUR constant"]])).unwrap();
    let assistant = played.desk.test.shell.assistant.clone();
    Effect::untrack(|| assistant.begin(false, false));
    assert!(attach(&mut played, "Papers/alone.pdf"));
    cards(&mut played, 1);
    played.ask("What is the constant?");
    reads_papers(&mut played);
    let start = played.begun("r1");
    let project = start["workspace"]["project"].clone();
    assert_eq!(start["workspace"]["permission"], "read_only", "{start}");
    assert!(start["prompt"].as_str().unwrap().contains("\"alone.pdf\", a PDF with 2 pages"), "{start}");
    assert!(!start.to_string().contains("Papers"), "no path: {start}");
    let wants = |played: &mut Played, operation: &str, tool: &str, arguments: Value| {
        played.says(json!({ "event": "request", "run": "r1", "operation": operation, "tool": tool, "project": project,
            "arguments": arguments, "group": { "id": "g1", "index": 0, "count": 1 } }));
        played.until_answered(operation)
    };
    let found = wants(&mut played, "q1", "search_papers", json!({ "query": "constant" }));
    let matches = found["result"]["matches"].as_array().unwrap();
    assert_eq!((matches.len(), &matches[0]["page"]), (1, &json!(2)), "{found}");
    assert!(!found.to_string().contains("NEIGHBOUR"), "{found}");
    let listed = wants(&mut played, "q2", "list_documents", json!({}));
    assert!(!listed.to_string().contains("neighbour") && !listed.to_string().contains("main.tex"), "{listed}");
}

#[test]
fn a_long_paste_is_a_card_that_keeps_every_letter() {
    let mut played = Played::new();
    let (shell, thread) = (played.desk.test.shell.clone(), played.desk.test.shell.assistant.thread());
    let paste = |text: &str| Effect::untrack(|| crate::materials::paste_text(&shell, &thread, text));
    assert!(!paste("x ∈ X") && !paste(&"x".repeat(3_000)) && !paste(&"x\n".repeat(50)), "a short one is typed");
    let proof = format!("Beweis.\r\n\t∀ε>0 ∃δ>0:  |f(x)−f(y)|<ε  \r\n{}∎", "Zeile $x_1\\le y$\r\n".repeat(60));
    assert!(paste(&proof));
    let card = cards(&mut played, 1).remove(0);
    assert_eq!(card.name.get_untracked(), "Pasted text.txt");
    assert_eq!(shell.assistant.text_of(&card).unwrap(), proof);
    assert!(!card.path.get_untracked().starts_with(played.desk.at("Book")), "nothing is put into the project");

    // It is edited, given another name, taken away and brought back.
    let edited = proof.replace("∎", "□");
    Effect::untrack(|| shell.assistant.edit_pasted(&thread, &card, &edited)).unwrap();
    card.name.set("Beweis.txt".into());
    cards(&mut played, 1);
    Effect::untrack(|| shell.assistant.remove_material(&thread, &card));
    assert!(thread.materials.get_untracked().is_empty());
    Effect::untrack(|| shell.assistant.put_material_back(&thread));
    played.ask("Is this right?");
    reads_papers(&mut played);
    let start = played.begun("r1");
    let prompt = start["prompt"].as_str().unwrap();
    assert!(prompt.contains("\"Beweis.txt\"") && !prompt.contains("Zeile"), "{prompt}");
    let given = played.asked().turn.borrow().as_ref().unwrap().given.clone();
    let wanted = json!({ "document": given[0].document, "first": 1, "last": 8 });
    let read = played.wants("r1", "q1", "read_pages", wanted);
    let pages = read["result"]["pages"].as_array().unwrap();
    let text: String = pages.iter().filter_map(|page| page["text"].as_str()).collect();
    assert_eq!(text, edited, "every letter is there");

    // As plain text it is in the message, and there is no card.
    let again = Effect::untrack(|| shell.assistant.begin(true, false));
    Effect::untrack(|| crate::materials::paste_text(&shell, &again, &proof));
    let card = cards(&mut played, 1).remove(0);
    Effect::untrack(|| shell.assistant.put_into_message(&again, &card));
    assert!(again.materials.get_untracked().is_empty());
    // A message ends its lines as every text that is written here.
    let draft = String::from(&floem::views::editor::text::Document::text(&*again.draft));
    assert_eq!(draft, proof.replace("\r\n", "\n"));
}

#[test]
fn a_file_that_has_changed_since_is_not_sent_unawares() {
    let mut played = Played::new();
    played.desk.make(&[("Book/notes.txt", "first")]);
    assert!(attach(&mut played, "Book/notes.txt"));
    let card = cards(&mut played, 1).remove(0);
    fs::write(played.desk.at("Book/notes.txt"), "second, and longer").unwrap();
    played.ask("What does it say?");
    reads_papers(&mut played);
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(5));
        played.desk.test.settle();
    }
    assert!(played.lines("start").is_empty());
    assert!(
        matches!(played.notice(), Some(Notice::Trouble(words)) if words.contains("has changed since you chose it"))
    );
    assert_eq!(played.draft(), "What does it say?");
    cards(&mut played, 1);
    assert!(Effect::untrack(|| card.is_other()));
    Effect::untrack(|| {
        played.desk.test.shell.assistant.take_as_it_is(&played.desk.test.shell.assistant.thread(), &card)
    });
    played.ask("What does it say?");
    assert!(played.begun("r1")["prompt"].as_str().unwrap().contains("notes.txt"));
}

#[test]
fn an_open_document_goes_along_as_it_is_on_the_screen() {
    let mut played = Played::new();
    played.open("Book/parts/spaces.tex");
    played.desk.test.focus(Region::Tabs);
    played.select("a metric space");
    let before = played.desk.read("Book/parts/spaces.tex").unwrap();
    let source = Effect::untrack(|| played.desk.test.shell.front_source()).unwrap();
    played.desk.test.window.type_text("a compact metric space");
    let path = played.desk.at("Book/parts/spaces.tex");
    let (shell, thread) = (played.desk.test.shell.clone(), played.desk.test.shell.assistant.thread());
    let was_unsaved = !source.file.is_saved();
    Effect::untrack(|| shell.assistant.attach_paths(&thread, std::slice::from_ref(&path)));
    let card = cards(&mut played, 1).remove(0);
    assert!(shell.assistant.text_of(&card).unwrap().contains("a compact metric space"));
    if was_unsaved {
        assert_eq!(card.from.as_deref(), Some(path.as_path()));
        assert!(before.contains("a metric space"));
    }
    // A folder is no file, and nothing of it is taken.
    assert!(!attach(&mut played, "Book/parts"));
    assert_eq!(thread.materials.get_untracked().len(), 1);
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
            .hear(News::Message(ToDesktop::Said { lane: Provider::OpenAi.into(), line: Line::new(list.to_string()) }));
        assistant.hear(News::Message(ToDesktop::Engine {
            lane: Provider::OpenAi.into(),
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
    played.hear(ToDesktop::Engine { lane: Provider::OpenAi.into(), engine: gone });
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
        played.hear(ToDesktop::Engine { lane: Provider::OpenAi.into(), engine: gone });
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

/// What Lemma says from another of its processes.
impl Played {
    fn says_at(&mut self, seat: u8, line: Value) {
        let lane = Lane { provider: Provider::OpenAi, seat };
        self.hear(ToDesktop::Said { lane, line: Line::new(line.to_string()) });
    }

    fn is_ready_at(&mut self, seat: u8) {
        let ready = Ready {
            session: 10 + u64::from(seat),
            process: 10 + u32::from(seat),
            variant: Variant::Full,
            revision: "test".into(),
            capabilities: CAPABILITIES.map(str::to_owned).into(),
            with_plan: true,
            damaged: Vec::new(),
        };
        self.hear(ToDesktop::Engine { lane: Lane { provider: Provider::OpenAi, seat }, engine: Engine::Ready(ready) });
    }

    /// Every process is at the question of another window.
    fn all_are_busy(&mut self) {
        for seat in 0..exposition_workspace::lemma::SEATS {
            if seat > 0 {
                self.is_ready_at(seat);
            }
            let start = self.said_to(seat, "start").pop().expect("each is asked");
            self.says_at(seat, json!({ "event": "error", "id": start["id"], "code": "busy" }));
        }
    }

    /// The commands of this kind that went to a process, with the conversation of each.
    fn said_to(&self, seat: u8, op: &str) -> Vec<Value> {
        let read = |one: &ToRuntime| match one {
            ToRuntime::Say { line, lane } if lane.seat == seat => serde_json::from_str::<Value>(line.text()).ok(),
            _ => None,
        };
        self.said.borrow().iter().filter_map(read).filter(|line| line["op"] == op).collect()
    }
}

#[test]
fn two_conversations_are_answered_at_once_and_each_is_stopped_alone() {
    let mut played = Played::new();
    played.desk.test.control("e");
    played.asks_first("The first question.");
    let assistant = played.desk.test.shell.assistant.clone();
    let left = assistant.thread();
    played.desk.test.shell.split_lemma(xvc_core::Side::Right);
    played.desk.test.settle();
    let right = assistant.thread();
    assert!(!Rc::ptr_eq(&left, &right), "another one is used now");
    assert_eq!(assistant.in_window().len(), 2, "both are in view");

    played.ask("The second question.");
    played.is_ready_at(1);
    let start = played.said_to(1, "start").pop().expect("another process was asked");
    assert!(start["prompt"].as_str().unwrap().starts_with("The second question."));
    assert_eq!(played.said_to(0, "start").len(), 1, "the first one was left alone");
    played.says_at(1, json!({ "event": "accepted", "id": start["id"], "run": "r2", "conversation": "c2", "seq": 1 }));
    played.says_at(1, json!({ "event": "text", "run": "r2", "seq": 2, "delta": "Right." }));
    played.goes_on("r1", json!({ "event": "text", "delta": "Left." }));
    let answer = |thread: &Rc<Thread>| thread.asked.get_untracked()[0].now.borrow().answer();
    assert_eq!((answer(&left), answer(&right)), ("Left.".into(), "Right.".into()));

    // What one of them wants is answered to the process that asked.
    let asked = right.asked.get_untracked()[0].clone();
    Effect::untrack(|| assistant.stop(&asked));
    played.desk.test.settle();
    assert_eq!(played.said_to(1, "stop")[0]["run"], "r2");
    assert!(played.said_to(0, "stop").is_empty() && Effect::untrack(|| left.is_busy()));

    // What is selected goes to the one that is used, and closing one leaves the other alone.
    played.desk.test.shell.assistant.turn_to(&left);
    played.desk.test.settle();
    assert!(Rc::ptr_eq(&assistant.thread(), &left));
    assistant.put_away(right.number);
    played.desk.test.settle();
    assert_eq!(assistant.in_window().len(), 1);
    assert!(Effect::untrack(|| left.is_busy()));
}

#[test]
fn a_third_question_waits_only_where_all_processes_are_at_work() {
    let mut played = Played::new();
    played.asks_first("The first question.");
    let assistant = played.desk.test.shell.assistant.clone();
    for seat in 1..exposition_workspace::lemma::SEATS {
        Effect::untrack(|| assistant.begin(true, false));
        played.ask(&format!("Question {seat}."));
        played.is_ready_at(seat);
        let start = played.said_to(seat, "start").pop().expect("a process of its own");
        let (run, conversation) = (format!("s{seat}"), format!("d{seat}"));
        played.says_at(
            seat,
            json!({ "event": "accepted", "id": start["id"], "run": run, "conversation": conversation, "seq": 1 }),
        );
    }
    Effect::untrack(|| assistant.begin(true, false));
    played.ask("The last question.");
    let asked = played.said_to(0, "start").pop().unwrap();
    assert!(asked["prompt"].as_str().unwrap().starts_with("The last question."));
}

#[test]
fn what_is_written_and_where_it_is_comes_back_without_asking_anything() {
    let mut played = Played::new();
    played.desk.test.control("e");
    let shell = played.desk.test.shell.clone();
    shell.assistant.thread().set_draft("The left draft.\n  Two lines.");
    shell.split_lemma(xvc_core::Side::Right);
    played.desk.test.settle();
    shell.assistant.thread().set_draft("The right draft.");
    let table = played.desk.at("table.csv");
    std::fs::write(&table, "a,b\n1,2\n").unwrap();
    let right = shell.assistant.thread();
    shell.assistant.attach_paths(&right, &[table]);
    played.desk.until("it is looked into", |_| {
        right.materials.with_untracked(|all| all.iter().any(|one| one.seen().is_some()))
    });
    drop((shell, right));

    let mut desk = played.desk.again();
    let assistant = desk.test.shell.assistant.clone();
    let said = assistant.engines.link.play();
    desk.open(&desk.at("Book"));
    let shown = assistant.in_window();
    let drafts: Vec<String> = shown.iter().map(|one| one.draft_text()).collect();
    assert_eq!(drafts.len(), 2, "{drafts:?}");
    assert!(drafts.contains(&"The right draft.".into()));
    let with_card = shown.iter().find(|one| one.draft_text() == "The right draft.").unwrap();
    assert_eq!(with_card.materials.with_untracked(|all| all[0].name.get_untracked()), "table.csv");
    assert!(said.borrow().is_empty(), "nobody was asked");

    // Another project has its own, and this one comes back.
    let other = desk.book("Other");
    desk.open(&other);
    desk.until("the other one is open", |_| assistant.in_window().len() == 1);
    assert_eq!(assistant.thread().draft_text(), "");
    desk.open(&desk.at("Book"));
    desk.until("both are back", |_| assistant.in_window().len() == 2);
}

fn to_set_up() -> Value {
    json!({
        "event": "approval_required", "approval": "a1", "kind": "acquisition", "who": "model",
        "purpose": { "language": "Python" },
        "plan": { "components": [
            { "kind": "package", "name": "matplotlib", "version": null, "from": "pypi.org", "familiar": true },
            { "kind": "package", "name": "numpy", "version": null, "from": "pypi.org", "familiar": true },
        ], "download_bytes": 30_000_000, "disk_bytes": 120_000_000, "most_download": 60_000_000, "most_disk": 240_000_000 },
        "amendments": 0,
        "operations": [{ "tool": "run_python", "arguments": { "code": "import matplotlib", "outputs": ["plot.png"] } }],
    })
}

#[test]
fn what_a_figure_needs_is_asked_about_once_and_the_question_goes_on() {
    let mut played = Played::new();
    played.ask("Plot this.");
    let more = ["unlimited_requests", "papers", "acquisition"].map(str::to_owned);
    played.is_ready_with(CAPABILITIES.map(str::to_owned).into_iter().chain(more).collect(), Vec::new());
    let start = played.begun("r1");
    assert_eq!(start["computation"]["acquire"], "ask");
    assert_eq!((&start["limits"]["requests"], &start["limits"]["dollars"]), (&json!(24), &json!("2.00")));
    played.goes_on("r1", to_set_up());
    played.goes_on("r1", json!({ "event": "paused", "code": "approval_required", "requests": 1 }));
    let asked = played.desk.test.shell.assistant.thread().asked.get_untracked()[0].clone();
    let wants = asked.now.borrow().approval.clone().expect("it is asked about");
    assert_eq!(wants.asks(), "Set up plotting to create this figure?");
    assert_eq!(wants.plan().download_bytes, Some(30_000_000));

    let assistant = played.desk.test.shell.assistant.clone();
    Effect::untrack(|| assistant.answer(&asked, &wants, true));
    played.desk.test.settle();
    let yes = played.last("approve");
    assert_eq!((&yes["approval"], &yes["computation"]["acquire"]), (&json!("a1"), &json!("ask")));
    played.says(json!({ "event": "ack", "id": yes["id"], "run": "r1", "state": "active" }));
    played.goes_on("r1", json!({ "event": "resumed" }));
    played.goes_on("r1", json!({ "event": "progress", "step": "downloading", "name": "numpy", "done": 1, "all": 2 }));
    assert!(asked.now.borrow().is_getting);
    // To give up the download is not to give up the question.
    Effect::untrack(|| assistant.stop_download(&asked));
    played.desk.test.settle();
    assert_eq!(played.last("set_computation")["computation"]["acquire"], false);
    assert!(played.lines("stop").is_empty());
    assert_eq!((played.lines("start").len(), played.lines("approve").len()), (1, 1), "nothing is asked twice");
}

#[test]
fn what_waited_for_a_yes_when_lemma_ended_can_be_gone_on_with() {
    let mut played = Played::new();
    played.ask("Plot this.");
    let more = ["acquisition"].map(str::to_owned);
    played.is_ready_with(CAPABILITIES.map(str::to_owned).into_iter().chain(more).collect(), Vec::new());
    played.begun("r1");
    played.goes_on("r1", to_set_up());
    played.goes_on("r1", json!({ "event": "paused", "code": "approval_required", "requests": 1 }));
    let assistant = played.desk.test.shell.assistant.clone();
    let asked = assistant.thread().asked.get_untracked()[0].clone();
    let wants = asked.now.borrow().approval.clone().unwrap();
    Effect::untrack(|| assistant.answer(&asked, &wants, true));
    played.desk.test.settle();
    let yes = played.last("approve");
    played.says(json!({ "event": "error", "id": yes["id"], "code": "approval_outdated" }));
    let status = played.last("status");
    let seq = asked.now.borrow().seq;
    for (named, is_open) in [(json!("a1"), true), (Value::Null, false)] {
        if !is_open {
            Effect::untrack(|| assistant.catch_up(&asked));
        }
        let status = if is_open { status.clone() } else { played.last("status") };
        played.says(json!({ "event": "run", "id": status["id"], "run": "r1", "conversation": "c1", "state": "paused",
            "code": "approval_required", "seq": seq, "approval": named }));
        assert_eq!(asked.now.borrow().approval.is_some(), is_open);
        assert_eq!(crate::assistant::can_resume(&asked.now.borrow()), !is_open);
    }
    Effect::untrack(|| assistant.resume(&asked, None));
    played.desk.test.settle();
    assert_eq!(played.lines("resume").len(), 1);
}

#[test]
fn a_plan_has_no_count_of_requests_and_an_older_lemma_keeps_its_own() {
    for (has_it, expected) in [(true, json!("unlimited")), (false, Value::Null)] {
        let mut played = Played::new();
        let assistant = played.desk.test.shell.assistant.clone();
        assistant.choices.update(|one| (one.pays, one.persist) = (crate::assistant::choices::Pays::Chatgpt, true));
        played.ask("Is this right?");
        let more = has_it.then(|| "unlimited_requests".to_owned());
        played.is_ready_with(CAPABILITIES.map(str::to_owned).into_iter().chain(more).collect(), Vec::new());
        for asked in played.lines("accounts") {
            played.says(json!({ "event": "accounts", "id": asked["id"], "methods": ["api_key", "chatgpt"],
                "accounts": { "api_key": { "state": "none" }, "chatgpt": { "state": "ready", "payer": "p2" } } }));
        }
        assistant.look_at_accounts(Provider::OpenAi);
        played.desk.test.settle();
        let asked = played.last("accounts");
        played.says(json!({ "event": "accounts", "id": asked["id"], "methods": ["api_key", "chatgpt"],
            "accounts": { "api_key": { "state": "none" }, "chatgpt": { "state": "ready", "payer": "p2" } } }));
        if played.lines("start").is_empty() {
            played.ask("Is this right?");
        }
        played.until_said("start");
        let limits = played.last("start")["limits"].clone();
        assert_eq!((&limits["requests"], &limits["seconds"]), (&expected, &json!(3600)), "{limits}");
        assert_eq!(limits["dollars"], Value::Null);
    }
}

/// Select a whole page of the PDF in front, as the pointer would.
fn select_page(desk: &mut Desk, page: usize) {
    let shell = desk.test.shell.clone();
    let paper = Effect::untrack(|| shell.reference()).expect("a PDF in front");
    desk.until("it is read", |_| paper.reader.shown.with_untracked(Option::is_some));
    let document = paper.reader.shown.with_untracked(|shown| shown.as_ref().unwrap().document.clone());
    document.load(page);
    let end = document.passing(page, |glyphs| glyphs.len());
    let point = |slot| exposition_workspace::tex::PagePoint { page, slot };
    paper.reader.selection.set(Some(PageSpan { start: point(0), end: point(end) }));
    shell.assistant.select_in_paper(&paper);
    desk.test.settle();
}

#[test]
fn what_is_selected_in_a_pdf_goes_along_with_its_page_and_never_from_another_version() {
    let mut played = Played::new();
    let path = played.desk.at("Book/bases.pdf");
    fs::write(&path, paper(&[&["On bases"], &["Every such space is small."]])).unwrap();
    played.desk.open(&path);
    select_page(&mut played.desk, 1);
    let thread = played.desk.test.shell.assistant.thread();
    let passage = thread.attached.get_untracked().expect("it is what the question is about");
    assert_eq!(passage.text.trim(), "Every such space is small.");
    let place = played.desk.test.shell.assistant.place(&played.desk.test.shell, &passage);
    assert_eq!(place, "bases.pdf · p. 2");

    played.ask("Why?");
    reads_papers(&mut played);
    played.until_said("start");
    let start = played.begun("r1");
    let prompt = start["prompt"].as_str().unwrap();
    assert!(prompt.contains("on page 2") && prompt.contains("Every such space is small."), "{prompt}");
    assert!(!prompt.contains("typesetting made this text"), "{prompt}");
    let asked = played.asked();
    assert_eq!(asked.quote.as_ref().unwrap().place, "bases.pdf · p. 2");
    let given = asked.turn.borrow().as_ref().unwrap().given.clone();
    assert_eq!((given.len(), given[0].path.clone()), (1, path.clone()));
    assert!(thread.attached.get_untracked().is_none(), "the next question is not about that by itself");
    played.ends("r1");

    // The file is another one by the time it is sent. Nothing goes out in its name.
    thread.attach(passage);
    fs::write(&path, paper(&[&["Another paper"], &["With other words on that page."]])).unwrap();
    let before = played.lines("start").len();
    played.ask("And now?");
    played.desk.until("it is refused", |_| matches!(thread.notice.get_untracked(), Some(Notice::Trouble(_))));
    assert_eq!((played.lines("start").len(), played.draft()), (before, "And now?".into()));
}

#[test]
fn a_pdf_by_itself_goes_along_where_it_can_be_seen_and_taken_away() {
    let mut desk = desk();
    fs::create_dir_all(desk.at("Papers")).unwrap();
    fs::write(desk.at("Papers/alone.pdf"), paper(&[&["One"], &["The constant is seven."]])).unwrap();
    fs::write(desk.at("Papers/neighbour.pdf"), paper(&[&["PRIVATE-NEIGHBOUR"]])).unwrap();
    desk.open(&desk.at("Papers/alone.pdf"));
    let shell = desk.test.shell.clone();
    let thread = shell.assistant.thread();
    assert!(shell.assistant.project.get_untracked().is_none());
    let names =
        || thread.materials.with_untracked(|all| all.iter().map(|one| one.name.get_untracked()).collect::<Vec<_>>());
    desk.until("it is there", |_| names() == ["alone.pdf"]);
    assert!(!thread.has_words(), "nobody has written anything");
    let card = thread.materials.get_untracked()[0].clone();
    Effect::untrack(|| shell.assistant.remove_material(&thread, &card));
    desk.test.settle();
    assert!(names().is_empty(), "taken away it stays away");
}

/// Programs have this of a card.
fn for_programs(card: &Rc<Material>, item: &str) {
    card.inputs.set(vec![crate::assistant::choices::Input {
        item: item.into(),
        name: format!("{item}.txt"),
        bytes: 5,
        columns: Vec::new(),
    }]);
}

#[test]
fn programs_get_what_a_file_says_now_or_nothing() {
    let mut played = Played::new();
    played.desk.make(&[("Book/notes.txt", "first")]);
    assert!(attach(&mut played, "Book/notes.txt"));
    let (assistant, thread) = (played.desk.test.shell.assistant.clone(), played.desk.test.shell.assistant.thread());
    let card = cards(&mut played, 1).remove(0);
    for_programs(&card, "old");
    fs::write(played.desk.at("Book/notes.txt"), "second, and longer").unwrap();
    Effect::untrack(|| assistant.look_into(&card));
    cards(&mut played, 1);
    assert!(Effect::untrack(|| card.is_other()));
    // The old copy is gone at once, and another one is on its way.
    Effect::untrack(|| assistant.take_as_it_is(&thread, &card));
    assert!(Effect::untrack(|| !card.has_programs() && card.is_on_its_way()));
    assert!(thread.choices.with_untracked(|one| one.programs.inputs.is_empty()));
    played.ask("What does it say?");
    reads_papers(&mut played);
    assert!(matches!(played.notice(), Some(Notice::Trouble(words)) if words.contains("still on its way")));

    // The same counts for a text that is edited and for a file that is attached once more.
    Effect::untrack(|| assistant.use_in_programs(&thread, &card, false));
    assert!(!Effect::untrack(|| card.is_for_programs()));
    for_programs(&card, "old");
    assert!(attach(&mut played, "Book/notes.txt"));
    assert!(Effect::untrack(|| !card.has_programs()));
    Effect::untrack(|| assistant.use_in_programs(&thread, &card, false));
    for_programs(&card, "old");
    Effect::untrack(|| assistant.edit_pasted(&thread, &card, "third")).unwrap();
    assert!(Effect::untrack(|| !card.has_programs()));
}

#[test]
fn a_question_at_work_gets_no_file_that_was_added_for_the_next_one() {
    let mut played = Played::new();
    played.desk.make(&[("Book/one.txt", "1"), ("Book/two.txt", "2"), ("Book/three.txt", "3")]);
    let (assistant, thread) = (played.desk.test.shell.assistant.clone(), played.desk.test.shell.assistant.thread());
    assert!(attach(&mut played, "Book/one.txt") && attach(&mut played, "Book/two.txt"));
    let all = cards(&mut played, 2);
    for (card, item) in all.iter().zip(["one", "two"]) {
        card.in_chat.set(false);
        for_programs(card, item);
    }
    Effect::untrack(|| assistant.tell_programs(&thread));
    let start = played.asks_first("What is their sum?");
    assert_eq!(start["computation"]["inputs"], json!(["one", "two"]), "{start}");

    assert!(attach(&mut played, "Book/three.txt"));
    let third = cards(&mut played, 3).pop().unwrap();
    for_programs(&third, "three");
    Effect::untrack(|| assistant.tell_programs(&thread));
    assert!(played.lines("set_computation").is_empty(), "more is for the next question");
    let asked = played.asked();
    Effect::untrack(|| assistant.stop_download(&asked));
    assert_eq!(played.last("set_computation")["computation"]["inputs"], json!(["one", "two"]));
    Effect::untrack(|| assistant.remove_material(&thread, &third));
    assert_eq!(played.lines("set_computation").len(), 1, "it never had that one");
    Effect::untrack(|| assistant.remove_material(&thread, &all[0]));
    assert_eq!(played.last("set_computation")["computation"]["inputs"], json!(["two"]));
}

#[test]
fn a_question_that_waits_goes_on_wherever_there_is_room() {
    for (kind, seat) in [("computation", 0), ("", 1)] {
        let mut played = Played::new();
        played.asks_first("The first question.");
        let (assistant, first) = (played.desk.test.shell.assistant.clone(), played.asked());
        // One waits for a yes that only the process can take which asked. The other has used up
        // what it was given.
        let code = if kind.is_empty() { "max_requests" } else { "approval_required" };
        if !kind.is_empty() {
            let wants = json!({ "event": "approval_required", "approval": "a1", "kind": kind, "who": "model",
                "amendments": 0, "operations": [{ "tool": "run_python", "arguments": { "code": "1" } }] });
            played.goes_on("r1", wants);
        }
        played.goes_on("r1", json!({ "event": "paused", "code": code, "requests": 1 }));
        Effect::untrack(|| assistant.begin(true, false));
        played.ask("The second question.");
        played.is_ready_at(1);
        let taken = u8::from(!kind.is_empty());
        let start = played.said_to(taken, "start").pop().expect("there is room");
        let accepted = json!({ "event": "accepted", "id": start["id"], "run": "r2", "conversation": "c2", "seq": 1 });
        played.says_at(taken, accepted);
        let wants = first.now.borrow().approval.clone();
        match &wants {
            Some(wants) => Effect::untrack(|| assistant.answer(&first, wants, true)),
            None => Effect::untrack(|| assistant.resume(&first, None)),
        }
        played.desk.test.settle();
        let op = if wants.is_some() { "approve" } else { "resume" };
        assert_eq!(played.said_to(seat, op).len(), 1, "{op} goes to {seat}");
    }
}

#[test]
fn a_question_that_is_refused_in_another_project_is_a_draft_there() {
    let mut played = Played::new();
    played.ask("A question with many words.");
    played.is_ready();
    let start = played.last("start");
    let (other, book) = (played.desk.book("Other"), played.desk.at("Book"));
    played.desk.open(&other);
    played.says(json!({ "event": "error", "id": start["id"], "code": "rate_limited" }));
    assert!(played.desk.test.shell.assistant.keep());
    let mut desk = played.desk.again();
    desk.open(&book);
    assert_eq!(desk.test.shell.assistant.thread().draft_text(), "A question with many words.");
}

#[test]
fn a_paper_that_came_along_is_known_as_such_after_another_provider_and_another_start() {
    let mut played = Played::new();
    let assistant = played.desk.test.shell.assistant.clone();
    assert!(attach(&mut played, "Book/main.tex"));
    let card = cards(&mut played, 1).remove(0);
    let thread = assistant.thread();
    thread.offered.replace(Some(card.path.get_untracked()));
    let choices = assistant.choices.get_untracked();
    let provider = Provider::Anthropic;
    assistant.choices.set(crate::assistant::choices::Choices { provider, ..choices });
    played.desk.test.settle();
    let next = assistant.thread();
    assert!(!Rc::ptr_eq(&thread, &next) && next.is_offered(&card), "another provider, the same paper");
    next.set_draft("What is in it?");
    assert!(assistant.keep());
    let book = played.desk.at("Book");
    let mut desk = played.desk.again();
    desk.open(&book);
    let thread = desk.test.shell.assistant.thread();
    assert!(thread.materials.with_untracked(|all| all.len() == 1 && thread.is_offered(&all[0])));
}
