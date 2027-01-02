//! Who is connected, which Lemma runs, and who gets what it says.
//!
//! A question belongs to the window that asked it, or to the one that took it over.
//! That window has the files open, so what Lemma wants of them goes there and nowhere
//! else. If there is none, this process answers from what is saved, and changes nothing.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use exposition_workspace::fence;
use exposition_workspace::lemma::receipts::fresh;
use exposition_workspace::lemma::{Engine, Gone, Lane, Line, Provider};
use exposition_workspace::rehearsal::trace;
use exposition_workspace::state::State;
use exposition_workspace::wire::{Receiver, Sender, ToDesktop, ToRuntime};
use serde::{Deserialize, Deserializer};
use serde_json::json;

use crate::alone::Alone;
use crate::engine::{self, Running, Talk};

/// How long a runtime stays with no window and nothing to do.
const LINGER: Duration = Duration::from_secs(60);
/// How long a process beside the first one stays with nothing to do.
const REST: Duration = Duration::from_secs(if fence::IS_ON { 3 } else { 90 });
/// The longest that an orderly end can take.
const LAST_MOMENTS: Duration = Duration::from_secs(80);

pub struct Runtime {
    state: Arc<State>,
    now: Mutex<Now>,
    /// Answers for windows that are gone.
    alone: Mutex<Alone>,
    /// Wakes the thread that owns the tray.
    wake: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

struct Now {
    arrivals: u64,
    /// Counts the processes of Lemma.
    begun: u64,
    windows: Vec<Window>,
    engines: BTreeMap<Lane, Slot>,
    /// The paper worked on last.
    paper: Option<PathBuf>,
    quitting: bool,
    alone_since: Instant,
}

struct Window {
    number: u64,
    to: Arc<Sender>,
}

/// One process of Lemma.
struct Slot {
    stands: Engine,
    /// Another one for each process. What an earlier one still says is not heard.
    number: u64,
    /// What the researcher wants, and not only what it was started with.
    with_plan: bool,
    running: Option<Running>,
    to: Option<Talk>,
    /// Who waits for the answer to a command.
    commands: HashMap<String, Command>,
    /// Who has begun something that takes long.
    chores: HashMap<String, u64>,
    /// Who a question belongs to.
    runs: HashMap<String, u64>,
    /// What it is working on.
    active: HashSet<String>,
    /// The questions that wait for a yes or no. Only this process can go on with some of them.
    waits: HashSet<String>,
    /// What it wants to know and was not told yet. That is one thing at a time.
    asked: Option<Line>,
    /// When it last had something to do.
    used: Instant,
}

struct Command {
    window: u64,
    /// The question belongs to that window if this succeeds.
    claims: bool,
}

/// What tells where a line goes. Nothing else in it is looked at, and a key that it
/// holds is not copied.
#[derive(Deserialize)]
struct Heading<'a> {
    #[serde(borrow, default, deserialize_with = "word")]
    op: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "word")]
    event: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "word")]
    id: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "word")]
    run: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "word")]
    chore: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "word")]
    state: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "word")]
    operation: Cow<'a, str>,
}

/// Nothing is as good as no field.
fn word<'de: 'a, 'a, D: Deserializer<'de>>(from: D) -> Result<Cow<'a, str>, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

/// What the tray shows.
#[derive(Clone, PartialEq, Eq)]
pub struct Status {
    /// A window is connected, or the one that started this has not come yet.
    pub attended: bool,
    pub working: bool,
    pub paper: Option<PathBuf>,
}

impl Slot {
    fn new() -> Self {
        Self {
            stands: Engine::Away,
            number: 0,
            with_plan: false,
            running: None,
            to: None,
            commands: HashMap::new(),
            chores: HashMap::new(),
            runs: HashMap::new(),
            active: HashSet::new(),
            waits: HashSet::new(),
            asked: None,
            used: Instant::now(),
        }
    }

    fn is_idle(&self) -> bool {
        self.active.is_empty() && self.chores.is_empty()
    }

    fn say(&self, line: Line) {
        if let Some(to) = &self.to {
            let _ = to.send(line);
        }
    }

    /// Say something for this process itself. Nobody waits for the answer.
    fn tell(&self, mut command: serde_json::Value) {
        (command["v"], command["id"]) = (json!(1), json!(fresh("t")));
        self.say(Line::new(command.to_string()));
    }

    fn forget(&mut self) {
        (self.running, self.to, self.asked) = (None, None, None);
        self.commands.clear();
        self.chores.clear();
        self.runs.clear();
        self.active.clear();
        self.waits.clear();
    }
}

impl Now {
    fn tell_all(&self, message: &ToDesktop) {
        for window in &self.windows {
            // One that is gone is taken out by the thread that listens to it.
            let _ = window.to.send(message);
        }
    }

    fn window(&self, number: u64) -> Option<&Arc<Sender>> {
        self.windows.iter().find(|window| window.number == number).map(|window| &window.to)
    }

    fn set(&mut self, lane: Lane, engine: Engine) {
        self.tell_all(&ToDesktop::Engine { lane, engine: engine.clone() });
        self.slot(lane).stands = engine;
    }

    /// The number of another process that begins here.
    fn begin(&mut self, lane: Lane) -> u64 {
        self.begun += 1;
        let number = self.begun;
        self.slot(lane).number = number;
        number
    }

    fn slot(&mut self, lane: Lane) -> &mut Slot {
        self.engines.entry(lane).or_insert_with(Slot::new)
    }

    fn is_idle(&self) -> bool {
        self.engines.values().all(Slot::is_idle)
    }
}

impl Runtime {
    pub fn new(state: Arc<State>) -> Arc<Self> {
        Arc::new(Self {
            alone: Mutex::new(Alone::new(state.clone())),
            state,
            now: Mutex::new(Now {
                arrivals: 0,
                begun: 0,
                windows: Vec::new(),
                engines: BTreeMap::new(),
                paper: None,
                quitting: false,
                alone_since: Instant::now(),
            }),
            wake: OnceLock::new(),
        })
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn notify(&self) {
        if let Some(wake) = self.wake.get() {
            wake();
        }
    }

    pub fn wake_with(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.wake.set(Box::new(wake));
    }

    pub fn status(&self) -> Status {
        let now = self.now();
        Status {
            attended: !now.windows.is_empty() || now.arrivals == 0,
            working: now.engines.values().any(|slot| !slot.active.is_empty()),
            paper: now.paper.clone(),
        }
    }

    /// Whether the process should end.
    pub fn is_done(&self) -> bool {
        let now = self.now();
        if now.quitting {
            return now.engines.values().all(|slot| matches!(slot.stands, Engine::Away | Engine::Gone(_)));
        }
        now.windows.is_empty() && now.is_idle() && now.alone_since.elapsed() > LINGER
    }

    // Windows

    pub fn serve(self: Arc<Self>, mut from: Receiver, to: Sender) {
        let to = Arc::new(to);
        let mut number = None;
        while let Some(message) = from.receive() {
            match (message, number) {
                (ToRuntime::Here { paper }, _) => number = Some(self.arrived(number, paper, &to)),
                (ToRuntime::Start { lane, with_plan }, Some(_)) => self.start(lane, with_plan),
                (ToRuntime::Say { lane, line }, Some(window)) => self.pass_on(window, lane, line),
                (ToRuntime::Leave, _) => break,
                (ToRuntime::Quit, _) => self.quit(),
                // Who has not said that they are there is not listened to.
                (_, None) => {}
            }
        }
        if let Some(number) = number {
            self.left(number);
        }
    }

    fn arrived(&self, known: Option<u64>, paper: Option<PathBuf>, to: &Arc<Sender>) -> u64 {
        let mut now = self.now();
        now.paper = paper.or(now.paper.take());
        let number = known.unwrap_or_else(|| {
            now.arrivals += 1;
            let number = now.arrivals;
            now.windows.push(Window { number, to: to.clone() });
            number
        });
        let engines = now.engines.iter().map(|(lane, slot)| (*lane, slot.stands.clone())).collect();
        let _ = to.send(&ToDesktop::Here { process: std::process::id(), engines });
        for (lane, slot) in &now.engines {
            for run in &slot.active {
                let line = Line::new(json!({ "v": 1, "event": "works", "run": run }).to_string());
                let _ = to.send(&ToDesktop::Said { lane: *lane, line });
            }
        }
        if now.windows.len() == 1 && known.is_none() {
            now.engines.values().for_each(|slot| slot.tell(json!({ "op": "presence", "present": true })));
        }
        drop(now);
        trace("window attached", "");
        self.notify();
        number
    }

    fn left(self: &Arc<Self>, number: u64) {
        let mut waiting = Vec::new();
        let mut now = self.now();
        now.windows.retain(|window| window.number != number);
        let is_last = now.windows.is_empty();
        for (lane, slot) in &mut now.engines {
            let was_theirs: Vec<String> =
                slot.runs.iter().filter(|(_, window)| **window == number).map(|(run, _)| run.clone()).collect();
            was_theirs.iter().for_each(|run| _ = slot.runs.remove(run));
            if is_last {
                slot.tell(json!({ "op": "presence", "present": false }));
            }
            // Lemma waits for an answer that this window cannot give any more.
            let is_theirs = |line: &Line| heading(line).is_some_and(|heading| was_theirs.contains(&heading.run.into()));
            if slot.asked.as_ref().is_some_and(is_theirs) {
                waiting.extend(slot.asked.take().map(|line| (*lane, slot.number, line)));
            }
        }
        now.alone_since = Instant::now();
        drop(now);
        trace("window left", "");
        for (lane, session, line) in waiting {
            self.answer_alone(lane, session, line);
        }
        self.notify();
    }

    // Lemma

    fn start(self: &Arc<Self>, lane: Lane, with_plan: bool) {
        let mut now = self.now();
        if now.quitting {
            return;
        }
        let slot = now.slot(lane);
        let was_with_plan = std::mem::replace(&mut slot.with_plan, with_plan);
        match &slot.stands {
            Engine::Starting => return,
            Engine::Ready(ready) => {
                let engine = slot.stands.clone();
                if ready.with_plan && !with_plan && was_with_plan {
                    // It counts from now on, whatever is going on.
                    slot.tell(json!({ "op": "disable_chatgpt" }));
                }
                now.tell_all(&ToDesktop::Engine { lane, engine });
                drop(now);
                return self.start_again(lane);
            }
            Engine::Away | Engine::Gone(_) => {}
        }
        let number = now.begin(lane);
        now.set(lane, Engine::Starting);
        drop(now);
        self.notify();
        let runtime = self.clone();
        thread::spawn(move || runtime.attend(lane, number, with_plan));
    }

    /// If what may pay was changed, begin again as soon as nothing is under way. Every
    /// question that waits is saved.
    fn start_again(self: &Arc<Self>, lane: Lane) {
        let mut now = self.now();
        let slot = now.slot(lane);
        let Engine::Ready(ready) = &slot.stands else { return };
        let can_have = ready.variant == exposition_workspace::lemma::bundle::Variant::Full;
        let wanted = slot.with_plan && can_have && lane.provider == Provider::OpenAi;
        if ready.with_plan == wanted || !slot.is_idle() {
            return;
        }
        let with_plan = slot.with_plan;
        let running = slot.running.take();
        slot.forget();
        let number = now.begin(lane);
        now.set(lane, Engine::Starting);
        drop(now);
        let runtime = self.clone();
        thread::spawn(move || {
            // Two of them never work with the same folder.
            if let Some(running) = running {
                running.end();
            }
            runtime.attend(lane, number, with_plan);
        });
    }

    /// Start it and listen to it until it ends.
    fn attend(self: &Arc<Self>, lane: Lane, number: u64, with_plan: bool) {
        let session = u64::from(std::process::id()) << 20 | number;
        let started = engine::start(&self.state, session, lane.provider, with_plan);
        let mut now = self.now();
        let (running, ready, lines) = match started {
            Ok(started) => started,
            Err(why) => {
                if now.slot(lane).number == number {
                    now.set(lane, Engine::Gone(why));
                }
                drop(now);
                return self.notify();
            }
        };
        if now.quitting {
            drop(now);
            running.end();
            self.now().set(lane, Engine::Gone(Gone::Closed));
            return self.notify();
        }
        let is_attended = !now.windows.is_empty();
        let slot = now.slot(lane);
        (slot.to, slot.running) = (Some(running.talk()), Some(running));
        if !is_attended {
            slot.tell(json!({ "op": "presence", "present": false }));
        }
        now.set(lane, Engine::Ready(ready));
        drop(now);
        self.notify();
        // It can have been changed while it started.
        self.start_again(lane);
        self.let_rest(lane, number);
        for line in lines {
            self.hear(lane, number, line);
        }
        let mut now = self.now();
        if now.slot(lane).number == number {
            let why = if now.quitting { Gone::Closed } else { Gone::Ended };
            now.slot(lane).forget();
            now.set(lane, Engine::Gone(why));
            now.alone_since = Instant::now();
        }
        drop(now);
        self.notify();
    }

    /// End a process beside the first one once it had nothing to do for a while. What it has
    /// answered is saved, and the next question starts another one.
    fn let_rest(self: &Arc<Self>, lane: Lane, number: u64) {
        if lane.seat == 0 {
            return;
        }
        let runtime = self.clone();
        thread::spawn(move || {
            let mut left = REST;
            loop {
                thread::sleep(left);
                let mut now = runtime.now();
                let slot = now.slot(lane);
                if slot.number != number || !slot.is_idle() {
                    return;
                }
                if !slot.waits.is_empty() {
                    left = REST;
                    continue;
                }
                left = REST.saturating_sub(slot.used.elapsed());
                if !left.is_zero() || !slot.commands.is_empty() {
                    left = left.max(Duration::from_secs(1));
                    continue;
                }
                let running = slot.running.take();
                slot.forget();
                // What it still says is not heard.
                now.begin(lane);
                now.set(lane, Engine::Away);
                drop(now);
                trace("engine rests", "");
                if let Some(running) = running {
                    running.end();
                }
                return runtime.notify();
            }
        });
    }

    /// Something that a window says to it.
    fn pass_on(&self, window: u64, lane: Lane, line: Line) {
        let Some(said) = heading(&line) else { return };
        let (op, id, run) = (said.op.into_owned(), said.id.into_owned(), said.run.into_owned());
        let operation = said.operation.into_owned();
        let mut now = self.now();
        let others: Vec<u64> = now.windows.iter().map(|one| one.number).filter(|one| *one != window).collect();
        let refuse = |code: &str| {
            let error = json!({ "v": 1, "event": "error", "id": id, "code": code, "retryable": true });
            ToDesktop::Said { lane, line: Line::new(error.to_string()) }
        };
        let slot = now.slot(lane);
        let claims =
            matches!(op.as_str(), "start" | "queue" | "review" | "attach" | "resume" | "steer" | "approve" | "reject");
        let answer = match op.as_str() {
            // These are for this process to say.
            "hello" | "shutdown" | "presence" => return,
            _ if slot.to.is_none() => Some(refuse("not_running")),
            _ if claims && slot.runs.get(&run).is_some_and(|owner| others.contains(owner)) => {
                Some(refuse("conversation_busy"))
            }
            _ => None,
        };
        if let Some(answer) = answer {
            if let Some(to) = now.window(window) {
                let _ = to.send(&answer);
            }
            return;
        }
        if op == "result" {
            let is_it = |asked: &Line| heading(asked).is_some_and(|asked| asked.operation == operation);
            slot.asked.take_if(|asked| is_it(asked));
        }
        slot.used = Instant::now();
        slot.commands.insert(id, Command { window, claims });
        slot.say(line);
        trace("said", &op);
    }

    /// Something that it says.
    fn hear(self: &Arc<Self>, lane: Lane, number: u64, line: Line) {
        let Some(said) = heading(&line) else { return };
        let mut now = self.now();
        let slot = now.slot(lane);
        if slot.number != number {
            return;
        }
        let event = said.event.as_ref();
        let (was_idle, was_at_one) = (slot.is_idle(), !slot.active.is_empty());
        let command = if said.id.is_empty() { None } else { slot.commands.remove(said.id.as_ref()) };
        let mut to = command.as_ref().map(|command| command.window);
        if let Some(command) = &command
            && event != "error"
        {
            if command.claims && !said.run.is_empty() {
                slot.runs.insert(said.run.clone().into_owned(), command.window);
            }
            if said.state == "started" {
                slot.chores.insert(said.id.clone().into_owned(), command.window);
            }
        }
        if event == "done" {
            to = slot.chores.remove(said.chore.as_ref());
        } else if event == "progress" && !said.chore.is_empty() {
            to = slot.chores.get(said.chore.as_ref()).copied();
        }
        let run = said.run.as_ref();
        match event {
            // A command that is repeated is told how the question stands by now.
            "accepted" if said.state.is_empty() => _ = slot.active.insert(run.to_owned()),
            "resumed" => _ = slot.active.insert(run.to_owned()),
            "accepted" | "ack" | "attached" if said.state == "active" => _ = slot.active.insert(run.to_owned()),
            "paused" | "finished" | "held" => _ = slot.active.remove(run),
            _ => {}
        }
        match event {
            "approval_required" => _ = slot.waits.insert(run.to_owned()),
            "accepted" | "resumed" | "finished" | "held" => _ = slot.waits.remove(run),
            _ => {}
        }
        // An answer to this process itself is for nobody else.
        let is_own = !said.id.is_empty() && command.is_none();
        let owner = slot.runs.get(run).copied();
        let to = to.or(owner);
        let asks = matches!(event, "request" | "reconcile" | "withdraw");
        if event == "finished" {
            slot.runs.remove(run);
        }
        if asks {
            trace("asked", &format!("{event} {}", said.operation));
            if event != "withdraw" {
                slot.asked = Some(line.clone());
            }
        }
        let is_idle = !was_idle && slot.is_idle();
        let is_free = was_at_one && slot.active.is_empty();
        drop(said);
        let message = ToDesktop::Said { lane, line };
        match to.map(|to| now.window(to)) {
            _ if is_own => {}
            Some(Some(window)) => _ = window.send(&message),
            _ if asks => {
                let ToDesktop::Said { line, .. } = message else { return };
                now.slot(lane).asked = None;
                drop(now);
                return self.answer_alone(lane, number, line);
            }
            // Whoever knows the question can show how it goes on.
            _ => now.tell_all(&message),
        }
        if is_free {
            // Only one question is worked on at a time, and another window can wait.
            let line = Line::new(json!({ "v": 1, "event": "free" }).to_string());
            now.tell_all(&ToDesktop::Said { lane, line });
        }
        if is_idle {
            now.alone_since = Instant::now();
        }
        drop(now);
        if is_idle {
            self.let_rest(lane, number);
            self.start_again(lane);
            self.notify();
        }
    }

    /// Answer for a window that is not there.
    fn answer_alone(&self, lane: Lane, number: u64, line: Line) {
        let answer = self.alone.lock().unwrap_or_else(PoisonError::into_inner).answer(lane.provider, &line);
        let Some(answer) = answer else { return };
        let mut now = self.now();
        let slot = now.slot(lane);
        if slot.number == number {
            slot.say(Line::new(answer));
        }
    }

    // Ending

    /// Take no more requests, have what runs saved as it is, and end.
    pub fn quit(self: &Arc<Self>) {
        let mut now = self.now();
        if now.quitting {
            return;
        }
        trace("quit", "");
        now.quitting = true;
        let running: Vec<(Lane, Running)> =
            now.engines.iter_mut().filter_map(|(lane, slot)| Some((*lane, slot.running.take()?))).collect();
        drop(now);
        for (lane, running) in running {
            let runtime = self.clone();
            thread::spawn(move || {
                running.end();
                let mut now = runtime.now();
                now.slot(lane).forget();
                now.set(lane, Engine::Gone(Gone::Closed));
                drop(now);
                runtime.notify();
            });
        }
        self.notify();
        // If something keeps one of them, the process ends all the same, and its
        // children with it.
        thread::spawn(|| {
            thread::sleep(LAST_MOMENTS);
            std::process::exit(1);
        });
    }

    /// Have everything end that still runs, and let the last messages reach the windows.
    pub fn drain(self: &Arc<Self>) {
        self.quit();
        while !self.is_done() {
            thread::sleep(Duration::from_millis(15));
        }
        let windows: Vec<_> = self.now().windows.iter().map(|window| window.to.clone()).collect();
        windows.iter().for_each(|to| to.drain(Duration::from_millis(300)));
    }

    /// Quit from the tray, where a window may have just come back.
    pub fn quit_everything(self: &Arc<Self>) {
        self.now().tell_all(&ToDesktop::Quit);
        self.quit();
    }
}

fn heading(line: &Line) -> Option<Heading<'_>> {
    serde_json::from_str(line.text()).ok()
}

/// The name of a paper, for the tray.
pub fn name(paper: Option<&Path>) -> String {
    paper.and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned()
}
