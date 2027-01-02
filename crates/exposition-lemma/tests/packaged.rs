//! The runtime and the Lemma of a folder that is ready to be used, without any provider:
//! nobody signs in, the only key is made up and nothing is asked with it.
//!
//! `packaging\windows\build.ps1` makes such a folder, and `lemma.ps1` makes one of
//! `target\debug`. It is tried with
//!
//! ```powershell
//! $env:EXPOSITION_TEST_PACKAGE = 'FOLDER WITH exposition-runtime.exe'
//! cargo test -p exposition-lemma --test packaged -- --ignored
//! ```

#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use exposition_workspace::fence;
use exposition_workspace::files::ContentHash;
use exposition_workspace::lemma::bundle::{Trusted, Variant};
use exposition_workspace::lemma::{Engine, Gone, Line, Provider, Ready};
use exposition_workspace::state::State;
use exposition_workspace::wire::{self, Sender, ToDesktop, ToRuntime};
use serde_json::{Value, json};

const _: () = assert!(fence::IS_ON, "tests need exposition-workspace with its feature `disposable`");

/// Somebody who looks for this finds nothing that was ever a key.
const KEY: &str = "sk-synthetic-key-1";

struct Desk {
    state: Arc<State>,
    runtime: Child,
    from: mpsc::Receiver<ToDesktop>,
    to: Sender,
    commands: u32,
    _dir: tempfile::TempDir,
}

fn wait_for<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let group = |part: &[u8]| {
        let whole = part.iter().chain([&0, &0]).take(3).fold(0_u32, |all, byte| all << 8 | u32::from(*byte));
        let sign =
            |at: usize| if at <= part.len() { SIGNS[(whole >> (18 - 6 * at)) as usize & 63] as char } else { '=' };
        [sign(0), sign(1), sign(2), sign(3)]
    };
    bytes.chunks(3).flat_map(group).collect()
}

fn is_running(process: u32) -> bool {
    let list =
        Command::new("tasklist").args(["/NH", "/FO", "CSV", "/FI", &format!("PID eq {process}")]).output().unwrap();
    String::from_utf8_lossy(&list.stdout).contains(&format!("\"{process}\""))
}

impl Desk {
    fn new(package: &Path) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(&dir.path().join("state")).unwrap();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        // Nothing of this computer: no tools of anybody, and no Lemma that is installed.
        let windows = std::env::var("SystemRoot").unwrap();
        let mut runtime = Command::new(package.join("exposition-runtime.exe"));
        runtime.env_clear().env("SystemRoot", &windows).env("PATH", format!("{windows}\\System32"));
        for name in ["TEMP", "TMP", "USERPROFILE", "LOCALAPPDATA", "APPDATA"] {
            runtime.env(name, &elsewhere);
        }
        runtime.env("EXPOSITION_STATE", state.folder()).env("EXPOSITION_TEST_ROOT", dir.path());
        runtime.env("EXPOSITION_TRACE", "1").current_dir(&elsewhere);
        let runtime = runtime.spawn().unwrap();
        let (mut pipe, to) = wait_for("the pipe", || wire::connect(&state).ok());
        let (said, from) = mpsc::channel();
        std::thread::spawn(move || while pipe.receive().is_some_and(|message| said.send(message).is_ok()) {});
        let desk = Self { state, runtime, from, to, commands: 0, _dir: dir };
        desk.to.send(&ToRuntime::Here { paper: None }).unwrap();
        desk
    }

    fn receive(&self) -> ToDesktop {
        self.from.recv_timeout(Duration::from_secs(120)).expect("the runtime says something")
    }

    fn start(&mut self, provider: Provider, with_plan: bool) -> Ready {
        self.to.send(&ToRuntime::Start { lane: provider.into(), with_plan }).unwrap();
        loop {
            match self.receive() {
                // One that could use a plan gives way to one that cannot as soon as it is idle.
                ToDesktop::Engine { engine: Engine::Ready(ready), lane: one }
                    if one == provider.into() && (with_plan || !ready.with_plan) =>
                {
                    return ready;
                }
                ToDesktop::Engine { engine: Engine::Gone(Gone::Ended), .. } => {}
                ToDesktop::Engine { engine: Engine::Gone(why), .. } => panic!("{why:?}"),
                _ => {}
            }
        }
    }

    /// Ask something, and wait for the end of it if it takes a while.
    fn call(&mut self, provider: Provider, mut command: Value) -> Value {
        self.commands += 1;
        let id = format!("c{}", self.commands);
        (command["v"], command["id"]) = (1.into(), id.clone().into());
        self.to.send(&ToRuntime::Say { lane: provider.into(), line: Line::new(command.to_string()) }).unwrap();
        loop {
            let ToDesktop::Said { line, .. } = self.receive() else { continue };
            let said: Value = serde_json::from_str(line.text()).unwrap();
            let is_begun = said["state"] == "started";
            if said["chore"] == *id && said["event"] == "done" || said["id"] == *id && !is_begun {
                return said;
            }
        }
    }

    fn openai(&mut self, command: Value) -> Value {
        self.call(Provider::OpenAi, command)
    }

    /// Hand over a file as the window does.
    fn bring(&mut self, name: &str, text: &str) -> String {
        let hash = ContentHash::of(text.as_bytes()).to_string();
        let begun = self.openai(json!({ "op": "import", "sha256": hash, "bytes": text.len() }));
        assert!(begun["offset"] == 0, "{begun}");
        self.openai(json!({ "op": "import_data", "transfer": hash, "offset": 0, "data": base64(text.as_bytes()) }));
        let kept = self.openai(json!({ "op": "keep", "transfer": hash, "name": name }));
        kept["result"]["item"].as_str().unwrap_or_else(|| panic!("{kept}")).to_owned()
    }

    fn outcome(&mut self, checker: &str, items: [&str; 2]) -> Value {
        self.openai(json!({ "op": "check", "checker": checker, "items": items }))["result"].clone()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = self.runtime.kill();
        let _ = self.runtime.wait();
    }
}

/// The files below a folder that have this in them, in either way that Windows writes it.
fn with_marker(folder: &Path, marker: &str) -> Vec<PathBuf> {
    let wide: Vec<u8> = marker.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let has = |bytes: &[u8], sought: &[u8]| bytes.windows(sought.len()).any(|one| one == sought);
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(with_marker(&path, marker));
        } else if fs::read(&path).is_ok_and(|bytes| has(&bytes, marker.as_bytes()) || has(&bytes, &wide)) {
            found.push(path);
        }
    }
    found
}

#[test]
#[ignore = "needs a folder that packaging\\windows\\build.ps1 or lemma.ps1 has made, see above"]
fn a_folder_that_is_ready_to_be_used_works_without_anything_else() {
    let package = PathBuf::from(std::env::var_os("EXPOSITION_TEST_PACKAGE").expect("EXPOSITION_TEST_PACKAGE names it"));
    let all: Vec<Trusted> =
        serde_json::from_str(include_str!("../../exposition-workspace/src/lemma/trusted.json")).unwrap();
    let list = ContentHash::of(&fs::read(package.join("tools/lemma/manifest.json")).unwrap()).to_string();
    let trusted = all.into_iter().find(|one| one.manifest == list).expect("one of those that are known");
    let has_plans = trusted.variant == Variant::Full;
    let mut desk = Desk::new(&package);

    // Who it is, and that nobody can pay before somebody has said how.
    let ready = desk.start(Provider::OpenAi, true);
    assert_eq!((&ready.revision, ready.variant, ready.with_plan), (&trusted.revision, trusted.variant, has_plans));
    assert!(ready.damaged.is_empty(), "{:?}", ready.damaged);
    let accounts = desk.openai(json!({ "op": "accounts" }));
    let methods = if has_plans { json!(["api_key", "chatgpt"]) } else { json!(["api_key"]) };
    assert_eq!((&accounts["methods"], &accounts["accounts"]["api_key"]["state"]), (&methods, &json!("missing")));
    assert_eq!(desk.openai(json!({ "op": "start", "prompt": "x" }))["code"], "api_key_required");
    let refused = desk.openai(json!({ "op": "start", "prompt": "x", "auth": "chatgpt" }));
    assert_eq!(refused["code"], if has_plans { "signed_out" } else { "auth_not_allowed" });
    // Without the plan it is another process, which has never heard of one.
    let ready = if has_plans {
        let without = desk.start(Provider::OpenAi, false);
        assert!(without.process != ready.process && !without.with_plan);
        without
    } else {
        ready
    };
    assert_eq!(desk.openai(json!({ "op": "accounts" }))["methods"], json!(["api_key"]));
    assert_eq!(desk.openai(json!({ "op": "sign_in" }))["code"], "auth_not_allowed");

    // Programs can run although this is a job within a job, and only with what came along.
    let services = desk.openai(json!({ "op": "services" }));
    assert_eq!(
        (&services["computation"]["state"], &services["computation"]["solver"]),
        (&json!("ready"), &json!(true))
    );
    let whole = desk.openai(json!({ "op": "check_installation" }));
    assert_eq!(whole["result"]["state"], "ready", "{whole}");
    // What can be had is on the list too, and says that it is not here.
    let tools = desk.openai(json!({ "op": "tools" }));
    let packages = tools["packages"].as_array().unwrap();
    assert!(packages.iter().all(|one| one["installed"] == false), "nothing is fetched by itself: {packages:?}");

    // A triangle takes three colors. What is right for one graph says nothing about another.
    let triangle =
        |colors: u8| format!("{{\"vertices\": [1, 2, 3], \"edges\": [[1, 2], [2, 3], [1, 3]], \"k\": {colors}}}");
    let three = desk.bring("triangle-3.json", &triangle(3));
    let two = desk.bring("triangle-2.json", &triangle(2));
    let path = desk.bring("path.json", "{\"vertices\": [1, 2, 3], \"edges\": [[1, 2], [2, 3]], \"k\": 2}");
    let (colors, few) =
        (desk.bring("c3.json", "{\"colors\": [1, 2, 3]}"), desk.bring("c2.json", "{\"colors\": [1, 2, 1]}"));
    let accepted = desk.outcome("coloring", [&three, &colors]);
    assert_eq!(accepted["outcome"], "accepted", "{accepted}");
    assert_eq!(desk.outcome("coloring", [&path, &few])["outcome"], "accepted");
    for (graph, witness) in [(&two, &few), (&two, &colors), (&three, &few)] {
        assert_eq!(desk.outcome("coloring", [graph, witness])["outcome"], "rejected");
    }
    let formula = desk.bring("formula.cnf", "p cnf 1 2\n1 0\n-1 0\n");
    let (proof, broken) = (desk.bring("proof.lrat", "3 0 1 2 0\n"), desk.bring("broken.lrat", "3 0 1 0\n"));
    assert_eq!(desk.outcome("refutation", [&formula, &proof])["outcome"], "accepted");
    assert_ne!(desk.outcome("refutation", [&formula, &broken])["outcome"], "accepted");
    let check = accepted["evidence"].as_str().unwrap().to_owned();
    let again = desk.openai(json!({ "op": "verify", "item": check }));
    assert_eq!(again["result"]["outcome"], "confirmed", "{again}");
    assert_eq!(desk.openai(json!({ "op": "remove_kept", "item": three }))["code"], "still_needed");
    let exported = desk.openai(json!({ "op": "export", "item": check }));
    let location = PathBuf::from(exported["result"]["location"].as_str().unwrap());
    assert!(location.starts_with(desk.state.folder()) && location.exists(), "{exported}");

    // A key is kept where nobody can read it, and nobody learns of it on its way.
    let saved = desk.openai(json!({ "op": "set_key", "key": KEY }));
    assert_eq!(saved["code"], Value::Null, "the account says");
    assert_eq!(desk.openai(json!({ "op": "accounts" }))["accounts"]["api_key"]["state"], "ready");
    assert_eq!(with_marker(desk.state.folder(), KEY), [] as [PathBuf; 0]);
    desk.openai(json!({ "op": "remove_key" }));
    assert_eq!(desk.openai(json!({ "op": "accounts" }))["accounts"]["api_key"]["state"], "missing");

    // The other provider has a process of its own, and knows nothing of plans.
    let other = desk.start(Provider::Anthropic, has_plans);
    assert!(other.process != ready.process);
    assert_eq!(desk.call(Provider::Anthropic, json!({ "op": "accounts" }))["methods"], json!(["api_key"]));
    assert_eq!(desk.call(Provider::Anthropic, json!({ "op": "start", "prompt": "x" }))["code"], "api_key_required");

    // What was kept is there again after a crash.
    let killed = Command::new("taskkill").args(["/F", "/PID", &ready.process.to_string()]).output().unwrap();
    assert!(killed.status.success());
    let ready = desk.start(Provider::OpenAi, false);
    let kept = desk.openai(json!({ "op": "evidence", "limit": 1 }));
    assert_eq!(kept["totals"]["checks"], 8, "{kept}");

    // And nobody stays behind.
    desk.to.send(&ToRuntime::Quit).unwrap();
    wait_for("the end of the runtime", || desk.runtime.try_wait().unwrap());
    wait_for("the end of both", || (!is_running(ready.process) && !is_running(other.process)).then_some(()));
}
