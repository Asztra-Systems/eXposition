//! Who is connected, which run is under way, and when to end.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use exposition_workspace::rehearsal::trace;
use exposition_workspace::runs::{End, Inspection, Plan, Run};
use exposition_workspace::state::{PaperId, State};
use exposition_workspace::tex::CancelFlag;
use exposition_workspace::wire::{Applied, Ask, Receiver, Sender, ToDesktop, ToLemma};

use crate::turn;

/// How long a runtime stays with no window and nothing to do.
const LINGER: Duration = Duration::from_secs(60);
/// How long the end of the running turn may take after a quit.
const LAST_MOMENTS: Duration = Duration::from_secs(4);

pub struct Runtime {
    pub state: Arc<State>,
    now: Mutex<Now>,
    changed: Condvar,
    /// Wakes the thread that owns the tray.
    wake: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

struct Now {
    connections: u64,
    arrivals: u64,
    windows: Vec<Window>,
    turn: Option<Turn>,
    /// The paper worked on last.
    paper: Option<PathBuf>,
    quitting: bool,
    alone_since: Instant,
}

/// A desktop that has a paper open.
struct Window {
    connection: u64,
    paper: PaperId,
    to: Arc<Sender>,
}

struct Turn {
    run: String,
    cancel: CancelFlag,
    /// What the window did with the last thing it was asked to do.
    reply: Option<Reply>,
}

enum Reply {
    Applied(Applied),
    Inspected(Result<Inspection, String>),
}

/// What the tray shows.
#[derive(Clone, PartialEq, Eq)]
pub struct Status {
    /// A window is connected, or the one that started this has not come yet.
    pub attended: bool,
    pub working: bool,
    pub paper: Option<PathBuf>,
}

impl Runtime {
    pub fn new(state: Arc<State>) -> Arc<Self> {
        Arc::new(Self {
            state,
            now: Mutex::new(Now {
                connections: 0,
                arrivals: 0,
                windows: Vec::new(),
                turn: None,
                paper: None,
                quitting: false,
                alone_since: Instant::now(),
            }),
            changed: Condvar::new(),
            wake: OnceLock::new(),
        })
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn notify(&self) {
        self.changed.notify_all();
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
            attended: now.connections > 0 || now.arrivals == 0,
            working: now.turn.is_some(),
            paper: now.paper.clone(),
        }
    }

    /// Whether the process should end.
    pub fn is_done(&self) -> bool {
        let now = self.now();
        let idle = now.connections == 0 && now.alone_since.elapsed() > LINGER;
        now.turn.is_none() && (now.quitting || idle)
    }

    // Connections

    pub fn serve(self: Arc<Self>, mut from: Receiver, to: Sender) {
        let to = Arc::new(to);
        let connection = {
            let mut now = self.now();
            now.connections += 1;
            now.arrivals += 1;
            now.arrivals
        };
        self.notify();
        while let Some(message) = from.receive() {
            match message {
                ToLemma::Attach { paper } => self.attach(connection, &paper, &to),
                ToLemma::Ask(ask) => self.ask(*ask, &to),
                ToLemma::Applied { run, result } => self.replied(&run, Reply::Applied(result)),
                ToLemma::Inspected { run, result } => self.replied(&run, Reply::Inspected(result)),
                ToLemma::Stop { run } => self.stop(&run),
                ToLemma::Leave => break,
                ToLemma::Quit => self.quit(),
            }
        }
        let mut now = self.now();
        now.connections -= 1;
        now.windows.retain(|window| window.connection != connection);
        if now.turn.is_none() {
            now.alone_since = Instant::now();
        }
        drop(now);
        trace("window left", "");
        self.notify();
    }

    /// Send the conversation, then everything that happens after it. A change
    /// made just now may be in both; its number tells.
    fn attach(&self, connection: u64, paper: &Path, to: &Arc<Sender>) {
        let id = PaperId::of(paper);
        let mut now = self.now();
        let runs = self.state.runs(&id).unwrap_or_default();
        if to.send(&ToDesktop::Attached { process: std::process::id(), runs }).is_ok() {
            now.paper = Some(paper.to_path_buf());
            now.windows.push(Window { connection, paper: id, to: to.clone() });
        }
        drop(now);
        trace("window attached", "");
        self.notify();
    }

    /// Tell the windows that show this paper how its run stands.
    pub fn tell(&self, run: &Run) {
        let paper = PaperId::of(&run.paper);
        for window in self.now().windows.iter().filter(|window| window.paper == paper) {
            // One that is gone is taken out by the thread that listens to it.
            let _ = window.to.send(&ToDesktop::Run(Box::new(run.clone())));
        }
    }

    // Requests

    fn ask(self: &Arc<Self>, ask: Ask, to: &Sender) {
        let id = ask.run.id.clone();
        let mut now = self.now();
        let known = match self.state.accept(&ask.run) {
            Ok(true) if now.turn.is_none() && !now.quitting => {
                let cancel = CancelFlag::default();
                now.turn = Some(Turn { run: id, cancel: cancel.clone(), reply: None });
                now.paper = Some(ask.run.paper.clone());
                drop(now);
                self.notify();
                let runtime = self.clone();
                std::thread::spawn(move || turn::take(&runtime, &ask, cancel));
                return;
            }
            Ok(true) => {
                let reason = "Lemma is still working on another request. Ask again when it is done.";
                self.state.change_run(&id, |run| run.end = Some(End::Failed(reason.into())))
            }
            // It is known: this is how it stands. Nothing is done twice.
            Ok(false) => self.state.run(&id),
            Err(error) => Err(error),
        };
        let run = match known {
            Ok(Some(run)) => run,
            Ok(None) => return,
            Err(error) => {
                let end = End::Failed(format!("Lemma could not write the request down, so it did nothing: {error}"));
                Run { seq: ask.run.seq + 1, end: Some(end), ..ask.run }
            }
        };
        let _ = to.send(&ToDesktop::Run(Box::new(run)));
    }

    fn stop(&self, run: &str) {
        if let Some(turn) = self.now().turn.as_ref().filter(|turn| turn.run == run) {
            trace("stop", run);
            turn.cancel.cancel();
        }
        self.notify();
    }

    pub fn turn_ended(&self) {
        let mut now = self.now();
        now.turn = None;
        now.alone_since = Instant::now();
        drop(now);
        self.notify();
    }

    // Through a window

    /// Have the window that has the paper open make the edits. `None` when
    /// there is no such window, or it left without saying what it did.
    pub fn apply_in_window(&self, paper: &PaperId, run: &str, plan: &Plan) -> Option<Applied> {
        // Not given up on a stop: the window may be writing the file.
        match self.through_window(paper, &ToDesktop::Apply { run: run.to_owned(), plan: plan.clone() }, |_| false)? {
            Reply::Applied(result) => Some(result),
            Reply::Inspected(_) => None,
        }
    }

    /// Have the window look up a goal. `None` when there is no window, it left,
    /// or nobody waits for this any more.
    pub fn inspect_in_window(
        &self,
        paper: &PaperId,
        run: &str,
        declaration: &str,
    ) -> Option<Result<Inspection, String>> {
        let request = ToDesktop::Inspect { run: run.to_owned(), declaration: declaration.to_owned() };
        match self.through_window(paper, &request, |turn| turn.cancel.is_cancelled())? {
            Reply::Inspected(result) => Some(result),
            Reply::Applied(_) => None,
        }
    }

    fn through_window(&self, paper: &PaperId, request: &ToDesktop, give_up: impl Fn(&Turn) -> bool) -> Option<Reply> {
        let mut now = self.now();
        let window = now.windows.iter().find(|window| window.paper == *paper)?;
        let connection = window.connection;
        window.to.send(request).ok()?;
        loop {
            if let Some(reply) = now.turn.as_mut().and_then(|turn| turn.reply.take()) {
                return Some(reply);
            }
            let left = !now.windows.iter().any(|window| window.connection == connection);
            if left || now.turn.as_ref().is_some_and(&give_up) {
                return None;
            }
            now = self.changed.wait(now).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn replied(&self, run: &str, reply: Reply) {
        if let Some(turn) = self.now().turn.as_mut().filter(|turn| turn.run == run) {
            turn.reply = Some(reply);
        }
        self.notify();
    }

    // Ending

    pub fn is_quitting(&self) -> bool {
        self.now().quitting
    }

    /// Take no more requests, stop the running one and end.
    pub fn quit(&self) {
        let mut now = self.now();
        if now.quitting {
            return;
        }
        trace("quit", "");
        now.quitting = true;
        if let Some(turn) = &now.turn {
            turn.cancel.cancel();
        }
        drop(now);
        self.notify();
        // The turn ends within moments. If something keeps it, the process ends
        // all the same, and its children with it.
        std::thread::spawn(|| {
            std::thread::sleep(LAST_MOMENTS);
            std::process::exit(1);
        });
    }

    /// Let the last messages reach the windows.
    pub fn drain(&self) {
        let windows: Vec<_> = self.now().windows.iter().map(|window| window.to.clone()).collect();
        windows.iter().for_each(|to| to.drain(Duration::from_millis(300)));
    }

    /// Quit from the tray, where a window may have just come back.
    pub fn quit_everything(&self) {
        for window in &self.now().windows {
            let _ = window.to.send(&ToDesktop::Quit);
        }
        self.quit();
    }
}
