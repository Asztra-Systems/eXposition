//! Lemma's runtime: a process of its own that works on a request and outlives
//! the window it came from.
//!
//! The desktop starts it when a request needs it. It ends when the researcher
//! quits, or a minute after the last window left it with nothing to do.

#![windows_subsystem = "windows"]

mod runtime;
mod script;
#[cfg(windows)]
mod tray;
mod turn;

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
    let folder = State::named_folder().ok_or("the desktop starts Lemma and names its folder")?;
    let state = State::open(&folder)?;
    let started = Instant::now();
    // One runtime at a time.
    let Some(_running) = Lock::wait(&state.lemma_lock(), || started.elapsed() > PATIENCE)? else { return Ok(()) };
    // Whatever an earlier runtime left unfinished, nobody works on now.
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
