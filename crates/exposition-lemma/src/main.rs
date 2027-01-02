//! The runtime of eXposition: a process of its own that starts Lemma, passes on what
//! it says, and outlives the window that a question came from.
//!
//! The desktop starts it when a question or the settings need it. It ends when the
//! researcher quits, or a minute after the last window left it with nothing to do.
//! What Lemma is and knows comes in a folder of its own, see [`engine`].

#![windows_subsystem = "windows"]

mod alone;
mod engine;
mod runtime;
#[cfg(windows)]
mod tray;

use std::error::Error;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use exposition_workspace::fence;
use exposition_workspace::rehearsal::trace;
use exposition_workspace::state::{Lock, State};
use exposition_workspace::wire;

use crate::runtime::Runtime;

/// How long to wait for a runtime that is ending.
const PATIENCE: Duration = Duration::from_secs(5);

fn main() -> ExitCode {
    if let Err(why) = fence::start() {
        eprintln!("{why}");
        return ExitCode::from(2);
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            trace("trouble", &error.to_string());
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let folder = State::named_folder().ok_or("the desktop starts this and names its folder")?;
    let state = State::open(&folder)?;
    let started = Instant::now();
    // One runtime at a time.
    let mut is_told = false;
    let give_up = || {
        // One of an earlier version has to go first. What it was at ends like with a quit.
        is_told = is_told || wire::end_earlier(&state);
        started.elapsed() > PATIENCE
    };
    let Some(_running) = Lock::wait(&state.lemma_lock(), give_up)? else { return Ok(()) };
    // Whatever one of an earlier version left unfinished, nobody works on now.
    state.end_abandoned_runs()?;
    let listener = wire::listen(&state)?;
    trace("started", "");
    let runtime = Runtime::new(state);
    let host = runtime.clone();
    std::thread::spawn(move || {
        loop {
            // A connection can fail by itself; the next one may not.
            match wire::accept(&listener) {
                Ok((from, to)) => {
                    let host = host.clone();
                    std::thread::spawn(move || host.serve(from, to));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    });
    #[cfg(windows)]
    tray::attend(&runtime);
    #[cfg(not(windows))]
    while !runtime.is_done() {
        std::thread::sleep(Duration::from_millis(100));
    }
    runtime.drain();
    trace("ended", "");
    Ok(())
}
