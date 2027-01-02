//! A Lemma that runs: how it is checked, started and ended.
//!
//! It is a child of this process, in a job that ends with it, and talks over its pipes
//! alone. It gets a folder of its own and nothing of the environment that it has no use
//! for.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use exposition_workspace::lemma::bundle::{self, Unfit};
use exposition_workspace::lemma::receipts::fresh;
use exposition_workspace::lemma::{self, Gone, Line, Provider, Ready};
use exposition_workspace::rehearsal::trace;
use exposition_workspace::state::State;
use serde::Deserialize;
use serde_json::{Value, json};
use xvc_base::{Family, Leftover};

/// A line with the longest question and all that is said about it is well below this.
const LONGEST_LINE: u64 = 4 << 20;
/// An update can copy all conversations before it answers.
const GREETING: Duration = Duration::from_secs(90);
/// Ending takes moments, unless OpenAI is just giving out another session to somebody
/// who is signed in. Then it takes a minute, and to cut that off would sign them out.
const ENDING: Duration = Duration::from_secs(8);
const ENDING_WITH_PLAN: Duration = Duration::from_secs(75);

/// What it may know of this computer: where Windows and its folders are, and how to
/// get to the network. Every other variable can hold what is not its business.
const ENVIRONMENT: [&str; 22] = [
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "USERNAME",
    "USERDOMAIN",
    "LOCALAPPDATA",
    "APPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
];

pub struct Running {
    to: mpsc::Sender<Line>,
    ended: Receiver<()>,
    with_plan: bool,
    family: Family,
}

/// Lets others talk to it while it is being ended.
pub type Talk = mpsc::Sender<Line>;

/// The first thing that it says.
#[derive(Deserialize)]
struct Greeting {
    event: String,
    #[serde(default)]
    demo: bool,
    #[serde(default)]
    durable: bool,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    code: Option<String>,
}

#[derive(Deserialize)]
struct Services {
    revision: Option<String>,
    protocol: u64,
    state_formats: bundle::Formats,
}

/// Check what is installed, start it, and see that it is what it should be. Everything
/// that it says afterwards comes out of the receiver, which ends with it.
pub fn start(
    state: &State,
    session: u64,
    provider: Provider,
    with_plan: bool,
) -> Result<(Running, Ready, Receiver<Line>), Gone> {
    let not_started = |error: &dyn std::fmt::Display| Gone::NotStarted(error.to_string());
    let own = std::env::current_exe().map_err(|error| not_started(&error))?;
    let folder = bundle::installed(own.parent().unwrap_or(Path::new("")));
    let bundle = bundle::check(&folder, &bundle::trusted()).map_err(|unfit| match unfit {
        Unfit::Missing => Gone::Missing,
        Unfit::Changed(why) => Gone::Unfit(why),
    })?;
    let home = lemma::home(state);
    std::fs::create_dir_all(&home).map_err(|error| not_started(&error))?;

    let arguments = lemma::arguments(provider, bundle.trusted.variant, with_plan);
    let with_plan = arguments.contains(&"--allow-chatgpt");
    let mut command = Command::new(&bundle.program);
    command.args(&arguments).env_clear().envs(environment()).env("LEMMA_HOME", &home).current_dir(&home);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let family = Family::new(Leftover::End).map_err(|error| not_started(&error))?;
    let mut child = command.spawn().map_err(|error| not_started(&error))?;
    if let Err(error) = family.adopt(&child) {
        let _ = child.kill();
        return Err(not_started(&error));
    }
    let process = child.id();
    let (Some(mut input), Some(output), Some(mut errors)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(Gone::NotStarted("It has no pipes.".into()));
    };

    let (to, queue) = mpsc::channel::<Line>();
    thread::spawn(move || {
        for line in queue {
            let sent = input.write_all(line.text().as_bytes()).and_then(|()| input.write_all(b"\n"));
            if sent.and_then(|()| input.flush()).is_err() {
                break;
            }
        }
    });
    // It says nothing there that anybody has to know, and waits if nobody reads.
    thread::spawn(move || std::io::copy(&mut errors, &mut std::io::sink()));
    let ((said, lines), (gone, ended)) = (mpsc::channel(), mpsc::channel());
    thread::spawn(move || {
        let mut output = BufReader::new(output);
        loop {
            let mut line = Vec::new();
            let read = (&mut output).take(LONGEST_LINE).read_until(b'\n', &mut line);
            if read.is_err() || line.pop() != Some(b'\n') {
                break;
            }
            let Ok(line) = String::from_utf8(line) else { break };
            // Somebody has to read all the time, also when nobody listens.
            let _ = said.send(Line::new(line));
        }
        drop(said);
        let _ = child.kill();
        let _ = child.wait();
        let _ = gone.send(());
        trace("engine ended", &process.to_string());
    });
    let running = Running { to, ended, with_plan, family };
    trace("engine started", &format!("{} {process}", provider.word()));
    match greet(&running, &lines, &bundle, provider) {
        Ok(greeting) => {
            let ready = Ready {
                session,
                process,
                variant: bundle.trusted.variant,
                revision: bundle.trusted.revision.clone(),
                capabilities: greeting.capabilities,
                with_plan,
                damaged: bundle.damaged,
            };
            Ok((running, ready, lines))
        }
        Err(why) => {
            running.end();
            Err(why)
        }
    }
}

/// Values are only passed on. They are looked at nowhere.
fn environment() -> Vec<(&'static str, OsString)> {
    ENVIRONMENT.into_iter().filter_map(|name| Some((name, std::env::var_os(name)?))).collect()
}

fn greet(
    running: &Running,
    lines: &Receiver<Line>,
    bundle: &bundle::Bundle,
    provider: Provider,
) -> Result<Greeting, Gone> {
    let started = Instant::now();
    let answer = |id: &str| loop {
        let left = GREETING.saturating_sub(started.elapsed());
        let line = match lines.recv_timeout(left) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => return Err(Gone::NotStarted("It did not answer.".into())),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Gone::NotStarted("It ended right after it was started.".into()));
            }
        };
        let said: Value = serde_json::from_str(line.text())
            .map_err(|_| Gone::NotStarted("What it said could not be understood.".into()))?;
        if said["id"] == id {
            return Ok(said);
        }
    };
    // What runs programs has to be as it came. The conversation does not need it.
    let needs_whole = ["computation", "evidence", "tools", "figures"];
    let is_whole = bundle.hindrances().is_empty();
    let wanted: Vec<&str> =
        lemma::WANTED.iter().copied().filter(|name| is_whole || !needs_whole.contains(name)).collect();
    let id = fresh("h");
    let hello = json!({ "v": 1, "op": "hello", "id": id, "capabilities": wanted, "requires": lemma::REQUIRED });
    running.say(Line::new(hello.to_string()));
    let strange = || Gone::NotStarted("It is not the Lemma that this version works with.".into());
    let greeting: Greeting = serde_json::from_value(answer(&id)?).map_err(|_| strange())?;
    if greeting.event != "ready" || greeting.demo {
        return Err(strange());
    }
    if !greeting.durable {
        return Err(Gone::NotDurable(greeting.code.unwrap_or_default()));
    }
    let has = |name: &&str| greeting.capabilities.iter().any(|one| one == name);
    if !lemma::REQUIRED.iter().all(has) || greeting.provider.as_deref() != Some(provider.word()) {
        return Err(strange());
    }
    if has(&"services") {
        let id = fresh("v");
        running.say(Line::new(json!({ "v": 1, "op": "services", "id": id }).to_string()));
        let services: Services = serde_json::from_value(answer(&id)?).map_err(|_| strange())?;
        let known = &bundle.trusted;
        let is_known = services.revision.is_none_or(|revision| known.revision.starts_with(&revision));
        if services.protocol != known.protocol || services.state_formats != known.state_formats || !is_known {
            return Err(strange());
        }
    }
    Ok(greeting)
}

impl Running {
    pub fn talk(&self) -> Talk {
        self.to.clone()
    }

    fn say(&self, line: Line) {
        // If it is gone, that is known in a moment.
        let _ = self.to.send(line);
    }

    /// Ask it to end, and wait until it did. A run is saved as it is then. Whatever it
    /// has started ends with it in any case.
    pub fn end(self) {
        self.say(Line::new(json!({ "v": 1, "op": "shutdown", "id": fresh("z") }).to_string()));
        let limit = if self.with_plan { ENDING_WITH_PLAN } else { ENDING };
        if self.ended.recv_timeout(limit).is_err() {
            trace("engine cut off", "");
        }
        self.family.end();
    }
}
