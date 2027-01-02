//! The desktop's end of the connection to its runtime, which has Lemma.
//!
//! Connecting, reading and starting the runtime happen on threads of their own. What
//! comes of it arrives on the UI thread as [`News`], in order. A window has one of
//! these, whatever is open in it.

use std::cell::{Cell, RefCell};
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use exposition_workspace::rehearsal::trace;
use exposition_workspace::state::{FOLDER_VARIABLE, Lock, State};
use exposition_workspace::wire::{self, Sender, ToDesktop, ToRuntime};
use floem::prelude::*;
use floem::reactive::ChannelSignal;

/// How long the runtime may take to start.
const START: Duration = Duration::from_secs(10);
/// How long to wait for the runtime to end after a quit. If a sign-in is just being
/// renewed it may need longer. It goes on with that by itself and ends then.
const END: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// No connection, and none is needed.
    Away,
    Connecting,
    Connected,
}

#[derive(Clone)]
pub enum News {
    Connected(Arc<Sender>),
    /// Nobody listens, or the runtime did not start, for this reason.
    NotConnected(Option<String>),
    Message(ToDesktop),
    /// The connection ended. True when the runtime itself did.
    Lost(bool),
}

pub struct Link {
    state: Arc<State>,
    paper: RefCell<Option<PathBuf>>,
    pub status: RwSignal<Status>,
    to: RefCell<Option<Arc<Sender>>>,
    /// What waits for the connection.
    waiting: RefCell<Vec<ToRuntime>>,
    has_left: Cell<bool>,
    news: mpsc::Sender<News>,
    /// Where everything goes while a test plays the runtime.
    #[cfg(test)]
    played: RefCell<Option<Rc<RefCell<Vec<ToRuntime>>>>>,
}

impl Link {
    /// `hear` is called on the UI thread, after the link took note itself.
    pub fn new(state: Arc<State>, scope: Scope, hear: impl Fn(News) + 'static) -> Rc<Self> {
        let (news, arriving) = mpsc::channel();
        let link = Rc::new(Self {
            state,
            paper: RefCell::default(),
            status: scope.create_rw_signal(Status::Away),
            to: RefCell::default(),
            waiting: RefCell::default(),
            has_left: Cell::new(false),
            news,
            #[cfg(test)]
            played: RefCell::default(),
        });
        let this = link.clone();
        scope.enter(|| {
            let arrived = ChannelSignal::new(arriving);
            Effect::new(move |_| {
                let Some(news) = arrived.get() else { return };
                Effect::untrack(|| {
                    this.note(&news);
                    hear(news);
                });
            });
        });
        link
    }

    fn note(&self, news: &News) {
        match news {
            // It was being made when the window went.
            News::Connected(to) if self.has_left.get() => _ = to.send(&ToRuntime::Leave),
            News::Connected(to) => {
                let _ = to.send(&ToRuntime::Here { paper: self.paper.borrow().clone() });
                for message in self.waiting.take() {
                    let _ = to.send(&message);
                }
                self.to.replace(Some(to.clone()));
                self.status.set(Status::Connected);
            }
            // A request came while this side only looked whether it runs.
            News::NotConnected(None) if !self.waiting.borrow().is_empty() => {
                self.status.set(Status::Away);
                self.connect(true);
            }
            News::NotConnected(_) | News::Lost(_) => {
                self.to.take();
                self.waiting.take();
                self.status.set(Status::Away);
            }
            News::Message(_) => {}
        }
    }

    /// Connect to a runtime that is there, or start one if `start` says so.
    pub fn connect(&self, start: bool) {
        if matches!(self.status.get_untracked(), Status::Connected | Status::Connecting) {
            return;
        }
        self.status.set(Status::Connecting);
        let (state, news) = (self.state.clone(), self.news.clone());
        thread::spawn(move || {
            let (mut from, to) = match reach(&state, start) {
                Ok(connection) => connection,
                Err(error) => {
                    let _ = news.send(News::NotConnected(start.then(|| error.to_string())));
                    return;
                }
            };
            let _ = news.send(News::Connected(Arc::new(to)));
            while let Some(message) = from.receive() {
                if news.send(News::Message(message)).is_err() {
                    return;
                }
            }
            let _ = news.send(News::Lost(has_ended(&state)));
        });
    }

    /// Have a test play the runtime. It gets what this window says, and no process
    /// is started.
    #[cfg(test)]
    pub fn play(&self) -> Rc<RefCell<Vec<ToRuntime>>> {
        let said: Rc<RefCell<Vec<ToRuntime>>> = Rc::default();
        self.played.replace(Some(said.clone()));
        said
    }

    /// Say which paper is open here.
    pub fn show(&self, paper: Option<PathBuf>) {
        if *self.paper.borrow() != paper {
            self.paper.replace(paper.clone());
            if let Some(to) = &*self.to.borrow() {
                let _ = to.send(&ToRuntime::Here { paper });
            }
        }
    }

    /// Tell the runtime that this window goes.
    pub fn leave(&self) {
        self.has_left.set(true);
        self.waiting.take();
        if let Some(to) = self.to.take() {
            let _ = to.send(&ToRuntime::Leave);
        }
    }

    /// Send now, or as soon as there is a connection, which is made if it has to be.
    pub fn send(&self, message: ToRuntime) {
        if self.has_left.get() {
            return;
        }
        #[cfg(test)]
        if let Some(played) = &*self.played.borrow() {
            return played.borrow_mut().push(message);
        }
        match &*self.to.borrow() {
            // If it is broken, the news of that is on its way.
            Some(to) => _ = to.send(&message),
            None => self.waiting.borrow_mut().push(message),
        }
        self.connect(true);
    }
}

fn reach(state: &State, start: bool) -> io::Result<(wire::Receiver, Sender)> {
    let connection = wire::connect(state);
    if connection.is_ok() || !start {
        return connection;
    }
    let mut runtime = launch(state)?;
    let started = Instant::now();
    loop {
        match wire::connect(state) {
            Ok(connection) => return Ok(connection),
            // It leaves at once when another one is running.
            Err(error) if started.elapsed() > START => return Err(error),
            Err(_) => {}
        }
        if runtime.try_wait()?.is_some_and(|status| !status.success()) {
            return Err(io::Error::other("it ended right after it started"));
        }
        thread::sleep(Duration::from_millis(15));
    }
}

/// Start the runtime, which is beside this program and does not end with it.
fn launch(state: &State) -> io::Result<std::process::Child> {
    let name = if cfg!(windows) { "exposition-runtime.exe" } else { "exposition-runtime" };
    let program = std::env::current_exe()?.with_file_name(name);
    let mut runtime = Command::new(&program);
    runtime.env(FOLDER_VARIABLE, state.folder());
    // Its working folder must not keep the paper's from being moved.
    runtime.current_dir(state.folder()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        runtime.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    let runtime = runtime.spawn().map_err(|error| io::Error::other(format!("{}: {error}", program.display())))?;
    trace("runtime launched", &runtime.id().to_string());
    Ok(runtime)
}

/// Whether the runtime is gone, not only the connection. Its lock tells, a moment
/// after its end.
fn has_ended(state: &State) -> bool {
    let since = Instant::now();
    Lock::wait(&state.lemma_lock(), || since.elapsed() > Duration::from_secs(2)).is_ok_and(|lock| lock.is_some())
}

/// Tell the runtime to quit if it is there, wait a while until it did, and then call
/// `done`. This does not depend on any connection of a window.
pub fn quit_runtime(state: Arc<State>, done: impl FnOnce(()) + Send + 'static) {
    thread::spawn(move || {
        let since = Instant::now();
        let mut told = None;
        let _ = Lock::wait(&state.lemma_lock(), || {
            if told.is_none()
                && let Ok((_, to)) = wire::connect(&state)
            {
                let _ = to.send(&ToRuntime::Quit);
                told = Some(to);
            }
            since.elapsed() > END
        });
        done(());
    });
}
