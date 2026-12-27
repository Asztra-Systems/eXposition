//! The connection between the desktop and Lemma: a named pipe that only this
//! user can open, with one JSON message to a line.
//!
//! The desktop can ask, report an edit it was told to make or a goal it was told
//! to look up, stop a run and quit. Nothing here runs a command or writes a file
//! of the sender's choice.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use interprocess::local_socket::traits::{Listener as _, Stream as _};
use interprocess::local_socket::{GenericNamespaced, Listener, ListenerOptions, Name, Stream, ToNsName};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::files::ContentHash;
use crate::os;
use crate::runs::{Inspection, Plan, Run};
use crate::state::State;

/// Longer than any paper; a line beyond it is not one of ours.
const LONGEST_LINE: u64 = 32 << 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToLemma {
    /// Tell me about this paper from now on, and edit it through me.
    Attach {
        paper: PathBuf,
    },
    Ask(Box<Ask>),
    /// What became of the edits of a run that this side was given.
    Applied {
        run: String,
        result: Applied,
    },
    /// What Lean said about a declaration, or why there is no answer.
    Inspected {
        run: String,
        result: Result<Inspection, String>,
    },
    Stop {
        run: String,
    },
    /// This window shows the paper no more. What is not finished goes on without
    /// it.
    Leave,
    /// Stop working, then end.
    Quit,
}

/// A request with the text it is about, which is sent once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub run: Run,
    /// The open document, its revision and its text.
    pub document: String,
    pub revision: u64,
    pub source: String,
    /// The passage in question, in `source`.
    pub passage: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Applied {
    /// In the document and in the file.
    Saved,
    /// In the document, but the file could not be written.
    NotSaved(String),
    /// This part had changed, so nothing was applied.
    Withheld(String),
    /// The researcher stopped the run or is quitting.
    Declined,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToDesktop {
    /// The conversation so far. Every later change follows as a `Run`.
    Attached {
        process: u32,
        runs: Vec<Run>,
    },
    Run(Box<Run>),
    /// Put these edits into the open document.
    Apply {
        run: String,
        plan: Plan,
    },
    /// Look up the goal at the last step of a proof. This changes nothing, in
    /// the files or in the window.
    Inspect {
        run: String,
        declaration: String,
    },
    /// The researcher quit from the tray.
    Quit,
}

/// One for each logon session and state folder.
fn name(state: &State) -> io::Result<Name<'static>> {
    let folder = ContentHash::of(state.folder().to_string_lossy().to_lowercase().as_bytes()).to_string();
    format!("exposition-lemma-{}-{}", os::logon_session(), &folder[..16]).to_ns_name::<GenericNamespaced>()
}

/// Fails when a process already listens.
pub fn listen(state: &State) -> io::Result<Listener> {
    let options = ListenerOptions::new().name(name(state)?);
    #[cfg(windows)]
    let options = {
        use interprocess::os::windows::local_socket::ListenerOptionsExt;
        use interprocess::os::windows::security_descriptor::SecurityDescriptor;
        // Full access for the owner of the pipe, who is this user, and no one
        // else. The default would let everyone read.
        options.security_descriptor(SecurityDescriptor::deserialize(widestring::u16cstr!("D:P(A;;GA;;;OW)"))?)
    };
    options.create_sync()
}

pub fn accept(listener: &Listener) -> io::Result<(Receiver, Sender)> {
    listener.accept().map(split)
}

/// Fails at once when nobody listens.
pub fn connect(state: &State) -> io::Result<(Receiver, Sender)> {
    Stream::connect(name(state)?).map(split)
}

fn split(stream: Stream) -> (Receiver, Sender) {
    let stream = Arc::new(stream);
    (Receiver(BufReader::new(Incoming(stream.clone()))), Sender::new(stream))
}

struct Incoming(Arc<Stream>);

impl Read for Incoming {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buffer)
    }
}

/// The connection closes when both of its ends here are dropped.
pub struct Receiver(BufReader<Incoming>);

impl Receiver {
    /// The next message. `None` when the other side is gone or does not speak
    /// this language.
    pub fn receive<T: DeserializeOwned>(&mut self) -> Option<T> {
        let mut line = Vec::new();
        (&mut self.0).take(LONGEST_LINE).read_until(b'\n', &mut line).ok()?;
        serde_json::from_slice(line.strip_suffix(b"\n")?).ok()
    }
}

/// Sends in order and never waits: a pipe holds little, and the other side may
/// have stopped reading.
pub struct Sender {
    queue: mpsc::Sender<Vec<u8>>,
    waiting: Arc<AtomicUsize>,
}

impl Sender {
    fn new(stream: Arc<Stream>) -> Self {
        let (queue, lines) = mpsc::channel::<Vec<u8>>();
        let waiting = Arc::new(AtomicUsize::new(0));
        let left = waiting.clone();
        thread::spawn(move || {
            for line in lines {
                if (&*stream).write_all(&line).is_err() {
                    break;
                }
                left.fetch_sub(1, Ordering::Release);
            }
        });
        Self { queue, waiting }
    }

    /// Fails once the other side is known to be gone.
    pub fn send(&self, message: &impl Serialize) -> io::Result<()> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        self.waiting.fetch_add(1, Ordering::Release);
        self.queue.send(line).map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    /// Give what was sent a moment to leave, before the process ends.
    pub fn drain(&self, limit: Duration) {
        let started = Instant::now();
        while self.waiting.load(Ordering::Acquire) > 0 && started.elapsed() < limit {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_can_talk_at_once_and_notice_when_the_other_leaves() {
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(dir.path()).unwrap();
        assert!(connect(&state).is_err(), "nobody listens yet");
        let listener = listen(&state).unwrap();
        assert!(listen(&state).is_err(), "one listener at a time");
        let server = std::thread::spawn(move || {
            let (mut from, to) = accept(&listener).unwrap();
            // Waiting for a message must not keep one from being sent.
            let waiting = std::thread::spawn(move || {
                let first = from.receive::<ToLemma>();
                (first, from.receive::<ToLemma>())
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            to.send(&ToDesktop::Quit).unwrap();
            waiting.join().unwrap()
        });
        let (mut from, to) = connect(&state).unwrap();
        assert_eq!(from.receive(), Some(ToDesktop::Quit));
        let long = ToLemma::Attach { paper: "é\n".repeat(100_000).into() };
        to.send(&long).unwrap();
        drop((from, to));
        assert_eq!(server.join().unwrap(), (Some(long), None));
    }
}
