//! The real runtime over the real pipe, with this test in the place of the desktop and a
//! [stand-in](../examples/stand_in.rs) in the place of Lemma.
#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use exposition_workspace::fence;
use exposition_workspace::files::ContentHash;
use exposition_workspace::lemma::receipts::{Group, Receipt, Standing, Turn, arguments_hash, namespace};
use exposition_workspace::lemma::{Engine, Gone, Lane, Line, Provider, Ready};
use exposition_workspace::state::{Lock, State};
use exposition_workspace::wire::{self, Sender, ToDesktop, ToRuntime};
use serde_json::{Value, json};

// The runtime would write wherever it is told to.
const _: () = assert!(fence::IS_ON, "tests need exposition-workspace with its feature `disposable`");

/// A state folder, a project, a stand-in for Lemma and the runtimes started for them.
struct Bench {
    state: Arc<State>,
    root: PathBuf,
    runtime: Option<Child>,
    /// Last, so that what is open in it is closed first.
    dir: tempfile::TempDir,
}

struct Window {
    from: mpsc::Receiver<ToDesktop>,
    to: Sender,
}

fn wait_for<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn hash(bytes: &[u8]) -> String {
    ContentHash::of(bytes).to_string()
}

/// A folder as Lemma comes in, with the stand-in as its program, and the list that a
/// build for tests checks it against.
fn bundle(at: &Path, variant: &str) {
    let folder = at.join("lemma");
    fs::create_dir_all(&folder).unwrap();
    let own = std::env::current_exe().unwrap();
    let stand_in = own.parent().unwrap().parent().unwrap().join("examples").join("stand_in.exe");
    let program = fs::read(stand_in).expect("`cargo test` builds the examples as well");
    fs::write(folder.join("lemma.exe"), &program).unwrap();
    let about = json!({ "variant": variant, "revision": "0".repeat(40), "platform": "x86_64-pc-windows-msvc",
        "protocol": 1, "state_formats": { "conversations": 7, "evidence": 1 } });
    let mut manifest = about.clone();
    manifest["files"] = json!([{ "name": "lemma.exe", "bytes": program.len(), "sha256": hash(&program) }]);
    let manifest = manifest.to_string();
    fs::write(folder.join("manifest.json"), &manifest).unwrap();
    let mut trusted = about;
    (trusted["manifest"], trusted["engine"]) = (json!(hash(manifest.as_bytes())), json!(hash(&program)));
    fs::write(at.join("trusted.json"), json!([trusted]).to_string()).unwrap();
}

impl Bench {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(&dir.path().join("state")).unwrap();
        bundle(&dir.path().join("engine"), "full");
        let root = dir.path().join("Study");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("main.tex"), "Saved.\n").unwrap();
        let mut bench = Self { dir, state, root, runtime: None };
        bench.start();
        bench
    }

    fn start(&mut self) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_exposition-runtime"));
        command.env("EXPOSITION_STATE", self.state.folder()).env("EXPOSITION_TRACE", "1");
        command.env("EXPOSITION_TEST_ROOT", self.dir.path()).current_dir(self.dir.path());
        command.env("EXPOSITION_TEST_LEMMA", self.dir.path().join("engine"));
        // What Lemma is never told of.
        command.env("OPENAI_API_KEY", "SYNTHETIC-MARKER").env("LEMMA_TOOLS", "SYNTHETIC-MARKER");
        self.runtime = Some(command.spawn().unwrap());
    }

    fn window(&self) -> Window {
        let (mut pipe, to) = wait_for("the pipe", || wire::connect(&self.state).ok());
        let (said, from) = mpsc::channel();
        std::thread::spawn(move || while pipe.receive().is_some_and(|message| said.send(message).is_ok()) {});
        let mut window = Window { from, to };
        window.send(ToRuntime::Here { paper: Some(self.root.join("main.tex")) });
        let here = window.receive();
        assert!(matches!(here, ToDesktop::Here { .. }), "{here:?}");
        window
    }

    /// Everything that the stand-in was told.
    fn heard(&self) -> Vec<Value> {
        let text = fs::read_to_string(self.state.folder().join("lemma/heard.jsonl")).unwrap_or_default();
        text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
    }

    fn heard_of(&self, op: &str) -> Vec<Value> {
        self.heard().into_iter().filter(|one| one["op"] == op).collect()
    }

    fn end(&mut self) {
        let mut runtime = self.runtime.take().unwrap();
        wait_for("the end of the runtime", || runtime.try_wait().unwrap());
    }

    /// Something that was asked about the project, as the window would have noted it.
    fn turn(&self, run: &str) -> String {
        let project = self.state.project_name(&self.root).unwrap();
        let turn = Turn {
            command: format!("command of {run}"),
            engine: namespace(Provider::OpenAi),
            run: Some(run.to_owned()),
            conversation: Some("c1".into()),
            project: Some(project.clone()),
            root: Some(self.root.clone()),
            main: Some("main.tex".into()),
            selection: None,
            expects: Vec::new(),
            quote: None,
            asked: "look".into(),
            context: None,
            is_public: false,
            given: Vec::new(),
            sent: 0,
        };
        self.state.add_turn(&turn).unwrap();
        project
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        if let Some(mut runtime) = self.runtime.take() {
            let _ = runtime.kill();
            let _ = runtime.wait();
        }
    }
}

/// Its other half still waits at the pipe, so it has to say that it goes.
impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.to.send(&ToRuntime::Leave);
    }
}

impl Window {
    fn receive(&self) -> ToDesktop {
        self.from.recv_timeout(Duration::from_secs(30)).expect("the runtime says something")
    }

    fn send(&mut self, message: ToRuntime) {
        self.to.send(&message).unwrap();
    }

    fn say(&mut self, line: Value) {
        let mut line = line;
        line["v"] = json!(1);
        self.send(ToRuntime::Say { lane: Provider::OpenAi.into(), line: Line::new(line.to_string()) });
    }

    fn engine(&mut self) -> Engine {
        loop {
            if let ToDesktop::Engine { engine, .. } = self.receive() {
                return engine;
            }
        }
    }

    fn ready(&mut self, with_plan: bool) -> Ready {
        self.send(ToRuntime::Start { lane: Provider::OpenAi.into(), with_plan });
        loop {
            match self.engine() {
                Engine::Starting => {}
                Engine::Ready(ready) => return ready,
                engine => panic!("{engine:?}"),
            }
        }
    }

    /// The next thing that Lemma says with this name.
    fn event(&mut self, name: &str) -> Value {
        loop {
            if let ToDesktop::Said { line, .. } = self.receive() {
                let said: Value = serde_json::from_str(line.text()).unwrap();
                if said["event"] == name {
                    return said;
                }
            }
        }
    }
}

#[test]
fn lemma_runs_once_it_is_needed_and_knows_only_what_it_has_to() {
    let mut bench = Bench::new();
    let mut window = bench.window();
    assert!(bench.heard().is_empty(), "nobody has asked for it yet");
    let ready = window.ready(true);
    assert!(ready.with_plan && ready.has("durable") && ready.damaged.is_empty());
    let begun = &bench.heard_of("begun")[0];
    let arguments =
        json!(["serve", "--stdio", "--profile", "exposition", "--provider", "openai", "--allow-chatgpt", "eXposition"]);
    assert_eq!(begun["arguments"], arguments);
    let environment = begun["environment"].to_string();
    assert!(environment.contains("LEMMA_HOME") && environment.contains("SystemRoot"));
    for secret in ["OPENAI_API_KEY", "LEMMA_TOOLS", "EXPOSITION_STATE", "\"PATH\""] {
        assert!(!environment.to_lowercase().contains(&secret.to_lowercase()), "{secret}");
    }
    let hello = &bench.heard_of("hello")[0];
    assert_eq!(hello["requires"], json!(["durable", "recovery"]));
    let asked = hello["capabilities"].to_string();
    assert!(!asked.contains("compute\"") && !asked.contains("chatgpt"));
    // Asked again, it is the same one.
    assert_eq!(window.ready(true).process, ready.process);
    window.say(json!({ "op": "start", "id": "s1", "prompt": "Hello." }));
    assert_eq!(window.event("accepted")["id"], "s1");
    assert_eq!(window.event("text")["delta"], "Hello.");
    assert_eq!(window.event("finished")["reason"], "answered");
    window.send(ToRuntime::Quit);
    bench.end();
    assert_eq!(bench.heard_of("shutdown").len(), 1);
}

#[test]
fn a_plan_that_is_switched_off_ends_at_once_and_stays_off() {
    let bench = Bench::new();
    let mut window = bench.window();
    let first = window.ready(true);
    window.say(json!({ "op": "start", "id": "s1", "prompt": "wait" }));
    let run = window.event("accepted")["run"].clone();
    window.send(ToRuntime::Start { lane: Provider::OpenAi.into(), with_plan: false });
    wait_for("the plan to end", || (!bench.heard_of("disable_chatgpt").is_empty()).then_some(()));
    // The question is not cut off for that.
    assert_eq!(bench.heard_of("begun").len(), 1);
    window.say(json!({ "op": "stop", "id": "s2", "run": run }));
    window.event("finished");
    let ready = loop {
        if let Engine::Ready(ready) = window.engine() {
            break ready;
        }
    };
    assert!(!ready.with_plan && ready.process != first.process && ready.session != first.session);
    let begun = bench.heard_of("begun");
    assert!(begun.len() == 2 && !begun[1]["arguments"].to_string().contains("chatgpt"));
}

#[test]
fn anything_but_the_lemma_that_came_along_is_not_started() {
    let bench = Bench::new();
    let program = bench.dir.path().join("engine/lemma/lemma.exe");
    let mut window = bench.window();
    let good = fs::read(&program).unwrap();
    fs::write(&program, [good.as_slice(), b"!"].concat()).unwrap();
    let start = ToRuntime::Start { lane: Provider::OpenAi.into(), with_plan: false };
    window.send(start.clone());
    assert_eq!(window.engine(), Engine::Starting);
    assert!(matches!(window.engine(), Engine::Gone(Gone::Unfit(_))));
    fs::remove_dir_all(program.parent().unwrap()).unwrap();
    window.send(start.clone());
    assert_eq!((window.engine(), window.engine()), (Engine::Starting, Engine::Gone(Gone::Missing)));
    assert!(bench.heard().is_empty());
    // Once it is there, it works, unless it cannot save anything.
    bundle(&bench.dir.path().join("engine"), "key-only");
    assert!(!window.ready(true).with_plan, "this one has no plans");
}

#[test]
fn a_lemma_that_cannot_do_what_it_takes_is_ended() {
    let bench = Bench::new();
    let ready = bench.state.folder().join("lemma/ready.json");
    fs::create_dir_all(ready.parent().unwrap()).unwrap();
    let mut window = bench.window();
    for (said, gone) in [
        (json!({ "durable": false, "code": "history_newer" }), Some("history_newer")),
        (json!({ "demo": true }), None),
        (json!({ "provider": "anthropic" }), None),
        (json!({ "capabilities": ["durable"] }), None),
    ] {
        fs::write(&ready, said.to_string()).unwrap();
        window.send(ToRuntime::Start { lane: Provider::OpenAi.into(), with_plan: false });
        assert_eq!(window.engine(), Engine::Starting);
        match (window.engine(), gone) {
            (Engine::Gone(Gone::NotDurable(code)), Some(gone)) => assert_eq!(code, gone),
            (Engine::Gone(Gone::NotStarted(_)), None) => {}
            (engine, _) => panic!("{said}: {engine:?}"),
        }
    }
    window.say(json!({ "op": "start", "id": "s1", "prompt": "Hello." }));
    assert_eq!(window.event("error")["code"], "not_running");
}

#[test]
fn a_question_belongs_to_the_window_that_asked_it() {
    let bench = Bench::new();
    let (mut first, mut second) = (bench.window(), bench.window());
    first.ready(false);
    second.ready(false);
    bench.turn("run-s1");
    first.say(json!({ "op": "start", "id": "s1", "prompt": "look", "workspace": { "project": "p" } }));
    let asked = first.event("request");
    assert_eq!((&asked["operation"], &asked["tool"]), (&json!("q1"), &json!("list_documents")));
    // Another one cannot take it over, and hears nothing of what it asks for.
    second.say(json!({ "op": "attach", "id": "x1", "run": "run-s1" }));
    assert_eq!(second.event("error")["code"], "conversation_busy");
    first.say(json!({ "op": "result", "id": "s2", "run": "run-s1", "operation": "q1", "outcome": "completed",
        "result": { "documents": [] } }));
    assert_eq!(first.event("tool")["outcome"], "completed");
    first.event("finished");
    assert_eq!(bench.heard_of("result").len(), 1);
    // Somebody may wait for that.
    second.event("free");
}

#[test]
fn without_a_window_the_saved_files_are_read_and_nothing_is_changed() {
    let bench = Bench::new();
    let mut window = bench.window();
    window.ready(false);
    let project = bench.turn("run-s1");
    bench.turn("run-s2");
    window.say(json!({ "op": "start", "id": "s1", "prompt": "look", "workspace": { "project": project } }));
    window.event("request");
    // It goes without an answer.
    drop(window);
    let results =
        |count: usize| wait_for("the answer", || Some(bench.heard_of("result")).filter(|all| all.len() == count));
    let listed = results(1).remove(0);
    assert_eq!(
        (&listed["outcome"], &listed["result"]["documents"][0]["name"]),
        (&json!("completed"), &json!("main.tex"))
    );
    let presence: Vec<Value> = bench.heard_of("presence").into_iter().map(|one| one["present"].clone()).collect();
    assert_eq!(presence, [json!(false)]);

    let mut window = bench.window();
    window.ready(false);
    window.say(json!({ "op": "start", "id": "s2", "prompt": "change", "workspace": { "project": project } }));
    window.event("request");
    drop(window);
    let changed = results(2).remove(1);
    assert_eq!((&changed["outcome"], &changed["code"]), (&json!("refused"), &json!("cancelled")));
    assert_eq!(fs::read_to_string(bench.root.join("main.tex")).unwrap(), "Saved.\n");
    // It stays called off.
    let receipt = bench.state.receipt(&namespace(Provider::OpenAi), "r1.1").unwrap().unwrap();
    assert_eq!((receipt.standing, receipt.run.as_str()), (Standing::Refused, "run-s2"));
}

#[test]
fn what_a_window_had_begun_is_looked_up_when_it_is_gone() {
    let bench = Bench::new();
    let mut window = bench.window();
    window.ready(false);
    let project = bench.turn("run-s1");
    window.say(json!({ "op": "start", "id": "s1", "prompt": "change", "workspace": { "project": project } }));
    let asked = window.event("request");
    // The window has written the file, and ends before it says so.
    let (path, engine) = (bench.root.join("main.tex"), namespace(Provider::OpenAi));
    let receipt = json!({ "engine": engine, "operation": "r1.1", "run": "run-s1", "tool": "edit_document",
        "project": project, "arguments": arguments_hash("edit_document", &project, &asked["arguments"]),
        "document": "d", "revision": "r", "approval": null, "group": Group::default(), "standing": "Begun",
        "effect": { "Edit": { "path": path, "before": hash(b"Saved.\n"), "after": null, "changes": [] } },
        "answer": { "outcome": "completed", "result": { "document": "d", "revision": "r2", "changes": [] } } });
    let mut receipt: Receipt = serde_json::from_value(fixed(receipt)).unwrap();
    receipt.standing = Standing::Begun;
    bench.state.begin_receipt(&receipt).unwrap();
    let hashes = (ContentHash::of(b"Saved.\n"), ContentHash::of(b"Changed.\n"));
    bench.state.announce_text(&engine, "r1.1", hashes, Vec::new()).unwrap();
    fs::write(&path, "Changed.\n").unwrap();
    drop(window);
    let result = wait_for("the answer", || bench.heard_of("result").pop());
    assert_eq!((&result["outcome"], &result["result"]["revision"]), (&json!("completed"), &json!("r2")));
}

/// A hash as it is saved.
fn fixed(mut receipt: Value) -> Value {
    receipt["effect"]["Edit"]["before"] = serde_json::to_value(ContentHash::of(b"Saved.\n")).unwrap();
    receipt
}

#[test]
fn everybody_hears_when_lemma_ends_and_it_can_begin_again() {
    let bench = Bench::new();
    let mut window = bench.window();
    let first = window.ready(false);
    window.say(json!({ "op": "start", "id": "s1", "prompt": "crash" }));
    window.event("accepted");
    assert_eq!(window.engine(), Engine::Gone(Gone::Ended));
    let second = window.ready(false);
    assert_ne!((first.process, first.session), (second.process, second.session));
}

#[test]
fn nothing_is_lost_when_lemma_says_very_much_at_once() {
    let bench = Bench::new();
    let mut window = bench.window();
    window.ready(false);
    window.say(json!({ "op": "start", "id": "s1", "prompt": "flood" }));
    window.event("accepted");
    // Nobody looks for a while.
    std::thread::sleep(Duration::from_secs(2));
    for at in 0..2000 {
        let said = window.event("text");
        assert_eq!((&said["seq"], &said["delta"]), (&json!(at + 2), &json!(format!("{at} 𝔭∑ "))));
    }
    assert_eq!(window.event("text")["delta"].as_str().unwrap().chars().count(), 250_000);
    assert_eq!(window.event("finished")["seq"], 2003);
}

#[test]
fn what_cannot_be_read_ends_lemma_and_nothing_else() {
    let bench = Bench::new();
    let mut window = bench.window();
    window.ready(false);
    window.say(json!({ "op": "start", "id": "s1", "prompt": "garbage" }));
    window.event("accepted");
    assert_eq!(window.engine(), Engine::Gone(Gone::Ended));
    window.ready(false);
}

#[test]
fn a_key_is_passed_on_and_left_nowhere() {
    let mut bench = Bench::new();
    let mut window = bench.window();
    window.ready(false);
    window.say(json!({ "op": "set_key", "id": "k1", "key": "SYNTHETIC-KEY-0123456789" }));
    window.event("ack");
    assert_eq!(bench.heard_of("set_key")[0]["key"], 24);
    window.send(ToRuntime::Quit);
    bench.end();
    drop(window);
    let mut waiting = vec![bench.dir.path().to_path_buf()];
    while let Some(folder) = waiting.pop() {
        for entry in fs::read_dir(folder).unwrap().map(Result::unwrap) {
            if entry.path().is_dir() {
                waiting.push(entry.path());
            } else {
                let bytes = fs::read(entry.path()).unwrap();
                let has = bytes.windows(13).any(|part| part == b"SYNTHETIC-KEY");
                assert!(!has, "{}", entry.path().display());
            }
        }
    }
}

#[test]
fn there_is_one_runtime_and_it_ends_with_everything_it_has_started() {
    let mut bench = Bench::new();
    let mut window = bench.window();
    let ready = window.ready(false);
    let lock = bench.state.lemma_lock();
    assert!(Lock::try_take(&lock).unwrap().is_none());
    // Killed like by the task manager, it takes Lemma along.
    let mut runtime = bench.runtime.take().unwrap();
    runtime.kill().unwrap();
    runtime.wait().unwrap();
    while let Ok(message) = window.from.recv_timeout(Duration::from_secs(30)) {
        assert!(!matches!(message, ToDesktop::Engine { engine: Engine::Gone(_), .. }));
    }
    wait_for("Lemma to end as well", || (!is_running(ready.process)).then_some(()));
    wait_for("the lock", || Lock::try_take(&lock).unwrap());
    bench.start();
    bench.window().ready(false);
}

fn is_running(process: u32) -> bool {
    let list =
        Command::new("tasklist").args(["/FI", &format!("PID eq {process}"), "/NH", "/FO", "CSV"]).output().unwrap();
    String::from_utf8_lossy(&list.stdout).contains(&format!("\"{process}\""))
}

#[test]
fn a_process_beside_the_first_rests_but_not_while_it_waits_for_a_yes() {
    let bench = Bench::new();
    let mut window = bench.window();
    let lane = Lane { provider: Provider::OpenAi, seat: 1 };
    window.send(ToRuntime::Start { lane, with_plan: true });
    while !matches!(window.engine(), Engine::Ready(_)) {}
    let say = |window: &mut Window, line: Value| {
        window.send(ToRuntime::Say { lane, line: Line::new(line.to_string()) });
    };
    say(&mut window, json!({ "v": 1, "op": "start", "id": "one", "prompt": "may I" }));
    window.event("paused");
    // Only this process knows what it was about to do.
    let until = Instant::now() + Duration::from_secs(7);
    while let Ok(heard) = window.from.recv_timeout(until.saturating_duration_since(Instant::now())) {
        assert!(!matches!(heard, ToDesktop::Engine { .. }), "{heard:?}");
    }
    say(&mut window, json!({ "v": 1, "op": "stop", "id": "two", "run": "run-one" }));
    window.event("finished");
    assert!(matches!(window.engine(), Engine::Away));
}
