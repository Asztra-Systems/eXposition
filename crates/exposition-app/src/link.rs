//! The desktop's end of the connection to Lemma.
//!
//! Connecting, reading and starting Lemma happen on threads of their own. What
//! comes of it arrives on the UI thread as [`News`], in order.

use std::cell::{Cell, RefCell};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use exposition_workspace::rehearsal::trace;
use exposition_workspace::state::{FOLDER_VARIABLE, Lock, State};
use exposition_workspace::wire::{self, Sender, ToDesktop, ToLemma};
use floem::prelude::*;
use floem::reactive::ChannelSignal;

/// How long Lemma may take to start.
const START: Duration = Duration::from_secs(10);
/// How long to wait for Lemma to end after a quit. It gives itself less.
const END: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// No connection, and none is needed.
    Away,
    Connecting,
    Connected,
    /// The connection broke while a request was open.
    Lost,
}

#[derive(Clone)]
pub enum News {
    Connected(Arc<Sender>),
    /// Nobody listens, or Lemma did not start, for this reason.
    NotConnected(Option<String>),
    Message(ToDesktop),
    /// The connection ended. True when Lemma itself did.
    Lost(bool),
}

pub struct Link {
    state: Arc<State>,
    paper: PathBuf,
    pub status: RwSignal<Status>,
    to: RefCell<Option<Arc<Sender>>>,
    /// What waits for the connection.
    waiting: RefCell<Vec<ToLemma>>,
    has_left: Cell<bool>,
    news: mpsc::Sender<News>,
}

impl Link {
    /// `hear` is called on the UI thread, after the link took note itself.
    pub fn new(state: Arc<State>, paper: &Path, scope: Scope, hear: impl Fn(News) + 'static) -> Rc<Self> {
        let (news, arriving) = mpsc::channel();
        let link = Rc::new(Self {
            state,
            paper: paper.to_path_buf(),
            status: scope.create_rw_signal(Status::Away),
            to: RefCell::default(),
            waiting: RefCell::default(),
            has_left: Cell::new(false),
            news,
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
            // It was being made when the paper was closed.
            News::Connected(to) if self.has_left.get() => _ = to.send(&ToLemma::Leave),
            _ if self.has_left.get() => {}
            News::Connected(to) => {
                for message in self.waiting.take() {
                    let _ = to.send(&message);
                }
                self.to.replace(Some(to.clone()));
                self.status.set(Status::Connected);
            }
            // A request came while this side only looked whether Lemma runs.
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

    /// Connect to a Lemma that runs, or start one if `start` says so.
    pub fn connect(&self, start: bool) {
        if matches!(self.status.get_untracked(), Status::Connected | Status::Connecting) {
            return;
        }
        self.status.set(Status::Connecting);
        let (state, paper, news) = (self.state.clone(), self.paper.clone(), self.news.clone());
        thread::spawn(move || {
            let (mut from, to) = match reach(&state, start) {
                Ok(connection) => connection,
                Err(error) => {
                    let _ = news.send(News::NotConnected(start.then(|| error.to_string())));
                    return;
                }
            };
            let to = Arc::new(to);
            let _ = to.send(&ToLemma::Attach { paper });
            let _ = news.send(News::Connected(to));
            while let Some(message) = from.receive() {
                if news.send(News::Message(message)).is_err() {
                    return;
                }
            }
            let _ = news.send(News::Lost(has_ended(&state)));
        });
    }

    /// Tell Lemma that this window is done with the paper. Lemma ends the
    /// connection, and nothing is made of what still arrives.
    pub fn leave(&self) {
        self.has_left.set(true);
        self.waiting.take();
        if let Some(to) = self.to.take() {
            let _ = to.send(&ToLemma::Leave);
        }
    }

    /// Send now, or as soon as the connection being made is there.
    pub fn send(&self, message: ToLemma) {
        if self.has_left.get() {
            return;
        }
        match &*self.to.borrow() {
            Some(to) => {
                // If it is broken, the news of that is on its way.
                let _ = to.send(&message);
            }
            None => self.waiting.borrow_mut().push(message),
        }
    }
}

fn reach(state: &State, start: bool) -> io::Result<(wire::Receiver, Sender)> {
    let connection = wire::connect(state);
    if connection.is_ok() || !start {
        return connection;
    }
    let mut lemma = launch(state)?;
    let started = Instant::now();
    loop {
        match wire::connect(state) {
            Ok(connection) => return Ok(connection),
            // It leaves at once when another one is running.
            Err(error) if started.elapsed() > START => return Err(error),
            Err(_) => {}
        }
        if lemma.try_wait()?.is_some_and(|status| !status.success()) {
            return Err(io::Error::other("it ended right after it started"));
        }
        thread::sleep(Duration::from_millis(15));
    }
}

/// Start Lemma, which is beside this program and does not end with it.
fn launch(state: &State) -> io::Result<std::process::Child> {
    let program = std::env::current_exe()?.with_file_name(if cfg!(windows) { "lemma.exe" } else { "lemma" });
    let mut lemma = Command::new(&program);
    lemma.env(FOLDER_VARIABLE, state.folder());
    // Its working folder must not keep the paper's from being moved.
    lemma.current_dir(state.folder()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        lemma.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    let lemma = lemma.spawn().map_err(|error| io::Error::other(format!("{}: {error}", program.display())))?;
    trace("lemma launched", &lemma.id().to_string());
    Ok(lemma)
}

/// Whether Lemma is gone, not only the connection. Its lock tells, a moment
/// after its end.
fn has_ended(state: &State) -> bool {
    let since = Instant::now();
    Lock::wait(&state.lemma_lock(), || since.elapsed() > Duration::from_secs(2)).is_ok_and(|lock| lock.is_some())
}

/// Tell Lemma to quit if it runs, wait until it did, and then call `done`.
/// This does not depend on any paper being connected.
pub fn quit_lemma(state: Arc<State>, done: impl FnOnce(()) + Send + 'static) {
    thread::spawn(move || {
        let since = Instant::now();
        let mut told = None;
        let _ = Lock::wait(&state.lemma_lock(), || {
            if told.is_none()
                && let Ok((_, to)) = wire::connect(&state)
            {
                let _ = to.send(&ToLemma::Quit);
                told = Some(to);
            }
            since.elapsed() > END
        });
        done(());
    });
}
