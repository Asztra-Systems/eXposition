//! Stands in for Lemma in the tests of the runtime. It speaks as much of the protocol as
//! they need, asks nobody anything, and does what a question tells it to.
//!
//! It writes down what it was started with and every command that it got, except for what
//! is in a key.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{Value, json};

struct StandIn {
    notes: File,
    runs: HashMap<String, u64>,
    ready: Value,
}

fn main() {
    let home = PathBuf::from(std::env::var_os("LEMMA_HOME").expect("a folder of its own"));
    let notes = File::options().create(true).append(true).open(home.join("heard.jsonl")).unwrap();
    let ready = fs::read(home.join("ready.json")).ok().and_then(|text| serde_json::from_slice(&text).ok());
    let mut all = StandIn { notes, runs: HashMap::new(), ready: ready.unwrap_or_else(|| json!({})) };
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let environment: Vec<String> = std::env::vars().map(|(name, _)| name).collect();
    all.note(&json!({ "op": "begun", "arguments": arguments, "environment": environment }));
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let command: Value = serde_json::from_str(&line).unwrap();
        let mut noted = command.clone();
        if let Some(key) = noted.get("key").and_then(Value::as_str).map(str::len) {
            noted["key"] = json!(key);
        }
        all.note(&noted);
        if !all.obey(&command) {
            break;
        }
    }
}

fn say(mut line: Value) {
    line["v"] = json!(1);
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush()).unwrap();
}

impl StandIn {
    fn note(&mut self, what: &Value) {
        writeln!(self.notes, "{what}").unwrap();
    }

    /// Something about a run, with the next number.
    fn tell(&mut self, run: &str, mut event: Value) {
        let seq = self.runs.entry(run.to_owned()).or_default();
        *seq += 1;
        (event["run"], event["seq"]) = (json!(run), json!(*seq));
        say(event);
    }

    /// Far more than a pipe holds, on both of them, with letters that are cut in two.
    fn flood(&mut self, run: &str) {
        let noise = std::thread::spawn(|| {
            let line = [b'x'; 1024];
            (0..8192).for_each(|_| std::io::stderr().write_all(&line).unwrap());
        });
        for at in 0..2000 {
            self.tell(run, json!({ "event": "text", "delta": format!("{at} 𝔭∑ ") }));
        }
        let long = json!({ "v": 1, "event": "text", "run": run, "seq": 2002, "delta": "𝔭".repeat(250_000) });
        let (long, mut out) = (format!("{long}\n"), std::io::stdout());
        for part in long.as_bytes().chunks(8191) {
            out.write_all(part).and_then(|()| out.flush()).unwrap();
        }
        noise.join().unwrap();
        self.runs.insert(run.to_owned(), 2002);
        self.tell(run, json!({ "event": "finished", "reason": "answered" }));
    }

    fn obey(&mut self, command: &Value) -> bool {
        let id = &command["id"];
        let run = command["run"].as_str().unwrap_or_default().to_owned();
        let ack = |state: &str| say(json!({ "event": "ack", "id": id, "run": command["run"], "state": state }));
        match command["op"].as_str().unwrap() {
            "hello" => {
                let provider = std::env::args().skip_while(|one| one != "--provider").nth(1);
                let mut ready = json!({ "event": "ready", "id": id, "demo": false, "durable": true,
                    "provider": provider, "auth_methods": ["api_key"], "capabilities": command["capabilities"] });
                for (name, value) in self.ready.as_object().into_iter().flatten() {
                    ready[name] = value.clone();
                }
                say(ready);
            }
            "services" => say(json!({ "event": "services", "id": id, "revision": null, "protocol": 1,
                "state_formats": { "conversations": 7, "evidence": 1 } })),
            "shutdown" => {
                ack("closing");
                return false;
            }
            "start" => {
                let run = format!("run-{}", id.as_str().unwrap());
                self.runs.insert(run.clone(), 1);
                say(json!({ "event": "accepted", "id": id, "run": run, "conversation": "c1", "seq": 1 }));
                let asks = |operation: &str, tool: &str, arguments: Value| {
                    say(json!({ "event": "request", "run": run, "operation": operation, "tool": tool,
                        "project": command["workspace"]["project"], "arguments": arguments }));
                };
                match command["prompt"].as_str().unwrap() {
                    "wait" => {}
                    "may I" => {
                        self.tell(
                            &run,
                            json!({ "event": "approval_required", "approval": "a1", "kind": "computation" }),
                        );
                        self.tell(&run, json!({ "event": "paused", "code": "approval_required" }));
                    }
                    "crash" => std::process::exit(3),
                    "look" => asks("q1", "list_documents", json!({})),
                    "flood" => self.flood(&run),
                    "garbage" => {
                        let mut out = std::io::stdout().lock();
                        out.write_all(b"{\"v\": 1, \xff\xfe\n").and_then(|()| out.flush()).unwrap();
                    }
                    "change" => {
                        asks("r1.1", "edit_document", json!({ "document": "d", "revision": "r", "changes": [] }))
                    }
                    prompt => {
                        self.tell(&run, json!({ "event": "text", "delta": prompt }));
                        self.tell(&run, json!({ "event": "finished", "reason": "answered" }));
                    }
                }
            }
            "result" => {
                ack("received");
                self.tell(
                    &run,
                    json!({ "event": "tool", "operation": command["operation"], "outcome": command["outcome"] }),
                );
                self.tell(&run, json!({ "event": "finished", "reason": "answered" }));
            }
            "stop" => {
                ack("stopping");
                self.tell(&run, json!({ "event": "finished", "reason": "stopped" }));
            }
            "attach" => say(json!({ "event": "attached", "id": id, "run": run, "state": "active", "seq": 1 })),
            "sign_in" => ack("started"),
            _ => ack("done"),
        }
        true
    }
}
