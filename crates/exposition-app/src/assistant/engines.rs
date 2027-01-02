//! Talking to every Lemma: commands with their answers, and what comes
//! by itself.
//!
//! A command waits until Lemma runs. If Lemma ends before it has answered, one that can
//! be said again under the same name without happening twice is said again to the next
//! process. Any other one fails, and whoever asked looks at how things are. A line with
//! a key is never kept once it has left.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use exposition_workspace::lemma::said::command;
use exposition_workspace::lemma::{Engine, Gone, Lane, Line, Provider};
use exposition_workspace::wire::ToRuntime;
use floem::prelude::*;
use serde_json::Value;

use crate::link::{Link, Status};

/// Why a command was not done: a code of Lemma's, or one of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: String,
    pub detail: String,
}

/// Lemma does not run, and `detail` says why in a sentence.
pub const NO_ENGINE: &str = "no_engine";
/// Nobody knows whether it was done.
pub const LOST: &str = "lost";
/// It was not sent, since Lemma would not take it.
pub const TOO_LONG: &str = "too_long";

impl Fault {
    pub fn new(code: &str, detail: impl Into<String>) -> Self {
        Self { code: code.into(), detail: detail.into() }
    }
}

pub type Answer = Result<Value, Fault>;
type Then = Box<dyn FnOnce(Answer)>;

/// A command without an answer.
struct Open {
    id: String,
    /// Gone once it was sent, if it must not be sent again.
    line: Option<Line>,
    /// The process that it was sent to.
    sent: Option<u64>,
    can_repeat: bool,
    then: Then,
}

/// One Lemma, as this window knows it.
pub struct Side {
    pub lane: Lane,
    pub engine: RwSignal<Engine>,
    open: RefCell<Vec<Open>>,
    /// What takes long, by the names of the commands that began it.
    chores: RefCell<Vec<(String, Then)>>,
    /// What the one that is going on says about itself.
    pub progress: RwSignal<Option<String>>,
    /// The name of the command that began it.
    pub chore: RwSignal<Option<String>>,
    started: Cell<Option<Instant>>,
}

impl Side {
    pub fn has(&self, capability: &str) -> bool {
        self.engine.with(|engine| matches!(engine, Engine::Ready(ready) if ready.has(capability)))
    }

    pub fn is_ready(&self) -> bool {
        self.session().is_some()
    }

    /// Why this Lemma can run no programs and keep no files, if it cannot.
    pub fn no_programs(&self) -> Option<&'static str> {
        self.engine.with(|engine| match engine {
            Engine::Ready(ready) if !ready.has("computation") => Some(match ready.damaged.is_empty() {
                true => "Lemma cannot run programs on this computer.",
                false => {
                    "Lemma runs no programs, because a part of it is missing or was changed. Install eXposition again \
                     to get that back. Everything else works."
                }
            }),
            _ => None,
        })
    }

    fn session(&self) -> Option<u64> {
        self.engine.with_untracked(|engine| match engine {
            Engine::Ready(ready) => Some(ready.session),
            _ => None,
        })
    }
}

/// After a Lemma has ended by itself it is started again at most this often.
const AGAIN: Duration = Duration::from_secs(20);

pub struct Engines {
    pub link: Rc<Link>,
    sides: Vec<Side>,
    /// Whether the researcher lets a ChatGPT plan pay.
    pub with_plan: Cell<bool>,
}

/// Lemma takes no longer line.
const LONGEST_LINE: usize = 1 << 20;

/// Said again under its name, each of these happens once.
fn can_repeat(op: &str) -> bool {
    !matches!(
        op,
        "set_key"
            | "remove_key"
            | "sign_in"
            | "sign_out"
            | "disable_chatgpt"
            | "import_data"
            | "delete"
            | "cancel"
            | "verify"
            | "check"
            | "export"
            | "keep"
            | "add_tool"
            | "remove_tool"
            | "remove_kept"
            | "stop_helper"
            | "check_installation"
            | "set_computation"
            | "set_delegation"
            | "result"
            | "presence"
    )
}

impl Engines {
    pub fn new(link: Rc<Link>, scope: Scope, with_plan: bool) -> Self {
        let side = |lane| Side {
            lane,
            engine: scope.create_rw_signal(Engine::Away),
            open: RefCell::default(),
            chores: RefCell::default(),
            progress: scope.create_rw_signal(None),
            chore: scope.create_rw_signal(None),
            started: Cell::default(),
        };
        Self { link, sides: Lane::all().map(side).collect(), with_plan: Cell::new(with_plan) }
    }

    pub fn side(&self, lane: impl Into<Lane>) -> &Side {
        let lane = lane.into();
        self.sides.iter().find(|side| side.lane == lane).expect("there is one for each")
    }

    /// Have a Lemma run.
    pub fn start(&self, lane: impl Into<Lane>) {
        let lane = lane.into();
        let side = self.side(lane);
        if side.engine.with_untracked(|engine| matches!(engine, Engine::Ready(_) | Engine::Starting)) {
            return;
        }
        side.engine.set(Engine::Starting);
        side.started.set(Some(Instant::now()));
        self.link.send(ToRuntime::Start { lane, with_plan: self.with_plan.get() });
    }

    /// Say whether a plan may pay from now on. A Lemma that runs hears of it at once.
    pub fn set_with_plan(&self, with_plan: bool) {
        if self.with_plan.replace(with_plan) == with_plan || self.link.status.get_untracked() == Status::Away {
            return;
        }
        for side in self.sides.iter().filter(|side| side.lane.provider == Provider::OpenAi) {
            if side.engine.with_untracked(|engine| !matches!(engine, Engine::Away)) {
                self.link.send(ToRuntime::Start { lane: side.lane, with_plan });
            }
        }
    }

    /// Ask for something, and have `then` get what comes of it. This is the name of the
    /// command.
    pub fn ask(&self, lane: impl Into<Lane>, op: &str, fields: Value, then: impl FnOnce(Answer) + 'static) -> String {
        let (id, line) = command(op, fields);
        self.ask_line(lane, op, id, Line::new(line), then)
    }

    /// The same for a command that has its name already.
    pub fn ask_line(
        &self,
        lane: impl Into<Lane>,
        op: &str,
        id: String,
        line: Line,
        then: impl FnOnce(Answer) + 'static,
    ) -> String {
        let lane = lane.into();
        // Lemma could not say which one it was that it did not take.
        if line.text().len() >= LONGEST_LINE {
            then(Err(Fault::new(TOO_LONG, "")));
            return id;
        }
        let open =
            Open { id: id.clone(), line: Some(line), sent: None, can_repeat: can_repeat(op), then: Box::new(then) };
        self.side(lane).open.borrow_mut().push(open);
        self.start(lane);
        self.flush(lane);
        id
    }

    /// Say something that needs no answer. If nobody is there to hear it, it is let go.
    pub fn tell(&self, lane: impl Into<Lane>, line: String) {
        let lane = lane.into();
        if self.side(lane).session().is_some() {
            self.link.send(ToRuntime::Say { lane, line: Line::new(line) });
        }
    }

    /// Send what was not sent yet to the process that is there.
    fn flush(&self, lane: Lane) {
        let side = self.side(lane);
        let Some(session) = side.session() else { return };
        let mut lines = Vec::new();
        for open in &mut *side.open.borrow_mut() {
            if open.sent == Some(session) {
                continue;
            }
            open.sent = Some(session);
            lines.extend(if open.can_repeat { open.line.clone() } else { open.line.take() });
        }
        for line in lines {
            self.link.send(ToRuntime::Say { lane, line });
        }
    }

    /// A Lemma stands like this from now on. Returns whether another process is there
    /// than before.
    pub fn stands(&self, lane: Lane, engine: Engine) -> bool {
        let side = self.side(lane);
        let before = side.session();
        let gone = match &engine {
            Engine::Gone(gone) => Some(gone.clone()),
            _ => None,
        };
        side.engine.set(engine);
        let now = side.session();
        if before.is_some() && now != before {
            self.lose(side);
        }
        if let Some(gone) = gone {
            self.ended(side, &gone);
        }
        self.flush(lane);
        now.is_some() && now != before
    }

    /// Whoever had these has gone.
    fn lose(&self, side: &Side) {
        side.progress.set(None);
        side.chore.set(None);
        let chores = side.chores.take();
        let lost: Vec<Open> = {
            let mut open = side.open.borrow_mut();
            open.extract_if(.., |open| open.sent.is_some() && !open.can_repeat).collect()
        };
        let all = chores.into_iter().map(|(_, then)| then).chain(lost.into_iter().map(|open| open.then));
        for then in all {
            then(Err(Fault::new(LOST, "")));
        }
    }

    fn ended(&self, side: &Side, gone: &Gone) {
        let waits = !side.open.borrow().is_empty();
        let may_start = side.started.get().is_none_or(|at| at.elapsed() > AGAIN);
        if waits && matches!(gone, Gone::Ended | Gone::Closed) && may_start {
            return self.start(side.lane);
        }
        for open in side.open.take() {
            // What has left may have arrived.
            let code = if open.sent.is_some() { LOST } else { NO_ENGINE };
            (open.then)(Err(Fault::new(code, gone.said())));
        }
    }

    /// The runtime itself is gone or did not start, and every Lemma with it.
    pub fn unplugged(&self, reason: Option<&str>) {
        for side in &self.sides {
            let was = side.engine.get_untracked();
            if matches!(was, Engine::Away) && side.open.borrow().is_empty() {
                continue;
            }
            let gone = match reason {
                Some(reason) => Gone::NotStarted(reason.to_owned()),
                None => Gone::Ended,
            };
            self.stands(side.lane, Engine::Gone(gone));
        }
    }

    /// The runtime has ended because everything was to end. What was asked stays, and is
    /// asked again if somebody starts Lemma after all.
    pub fn let_go(&self) {
        for side in &self.sides {
            side.engine.set(Engine::Away);
            self.lose(side);
        }
    }

    /// Take the answer to a command. What is none is given back.
    pub fn take(&self, lane: Lane, said: Value) -> Option<Value> {
        let side = self.side(lane);
        let word = said["event"].as_str().unwrap_or_default();
        if word == "done" {
            let name = said["chore"].as_str().unwrap_or_default();
            let at = side.chores.borrow().iter().position(|(chore, _)| chore == name);
            let (_, then) = side.chores.borrow_mut().remove(at?);
            side.progress.set(None);
            side.chore.set(None);
            then(match said["code"].as_str() {
                Some(code) => Err(Fault::new(code, said["about"].as_str().unwrap_or_default())),
                None => Ok(said),
            });
            return None;
        }
        // Events of a question have no name of a command, and neither has a request.
        let Some(id) = said["id"].as_str() else { return Some(said) };
        let at = side.open.borrow().iter().position(|open| open.id == id);
        // It is for another window, or the second time.
        let Some(at) = at else { return Some(said) };
        let mut open = side.open.borrow_mut().remove(at);
        if said["code"] == "not_running" && open.can_repeat && side.lane.seat > 0 {
            // It went to rest while this was on its way.
            open.sent = None;
            side.open.borrow_mut().push(open);
            side.engine.set(Engine::Away);
            self.start(side.lane);
            return None;
        }
        if word == "error" {
            let code = said["code"].as_str().unwrap_or("internal");
            (open.then)(Err(Fault::new(code, said["detail"].as_str().unwrap_or_default())));
        } else if word == "ack" && said["state"] == "started" {
            side.chore.set(Some(open.id.clone()));
            side.chores.borrow_mut().push((open.id, open.then));
        } else {
            (open.then)(Ok(said));
        }
        None
    }

    /// End what takes long.
    pub fn cancel(&self, lane: impl Into<Lane>) {
        let lane = lane.into();
        if let Some(chore) = self.side(lane).chore.get_untracked() {
            self.ask(lane, "cancel", serde_json::json!({ "chore": chore }), |_| {});
        }
    }
}
