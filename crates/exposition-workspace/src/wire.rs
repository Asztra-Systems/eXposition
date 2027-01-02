//! The connection between the desktop and its runtime: a named pipe that only this
//! user can open, with one JSON message to a line.
//!
//! The desktop can have Lemma started, pass on what it says to it, and quit. Nothing
//! here runs a command or writes a file of the sender's choice. A line for Lemma can
//! hold a key, so what was sent or read is wiped from memory afterwards.

use std::io::{self, BufRead, BufReader, Read, Write};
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
use crate::lemma::{Engine, Lane, Line, wipe};
use crate::os;
use crate::state::State;

/// Longer than any paper; a line beyond it is not one of ours.
const LONGEST_LINE: u64 = 32 << 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToRuntime {
    /// This window is there, and has this paper open. It can say so again with
    /// another paper or with none.
    Here { paper: Option<PathBuf> },
    /// Have a Lemma run. `with_plan` says whether the researcher
    /// has left it on that a ChatGPT plan may pay. A Lemma that was started with
    /// another answer ends first, once it has nothing to do.
    Start { lane: Lane, with_plan: bool },
    /// Say this to it.
    Say { lane: Lane, line: Line },
    /// This window goes. What is not finished goes on as far as the researcher has
    /// allowed it.
    Leave,
    /// Stop working, then end.
    Quit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToDesktop {
    /// The answer to `Here`.
    Here { process: u32, engines: Vec<(Lane, Engine)> },
    /// How a Lemma stands from now on.
    Engine { lane: Lane, engine: Engine },
    /// It has said this.
    Said { lane: Lane, line: Line },
    /// The researcher quit from the tray.
    Quit,
}

/// One for each logon session and state folder.
fn name(state: &State, kind: &str) -> io::Result<Name<'static>> {
    let folder = ContentHash::of(state.folder().to_string_lossy().to_lowercase().as_bytes()).to_string();
    format!("exposition-{kind}-{}-{}", os::logon_session(), &folder[..16]).to_ns_name::<GenericNamespaced>()
}

/// What a runtime listens on, and what one of an earlier version did.
const KIND: &str = "runtime-2";
const EARLIER: [&str; 2] = ["runtime", "lemma"];

/// Tell a runtime of an earlier version to end, if one is there. It speaks another
/// language, of which this word is the same.
pub fn end_earlier(state: &State) -> bool {
    let end = |kind| {
        let connection = name(state, kind).and_then(Stream::connect);
        connection.is_ok_and(|mut stream| stream.write_all(b"\"Quit\"\n").is_ok())
    };
    EARLIER.into_iter().filter(|kind| end(kind)).count() > 0
}

/// Fails when a process already listens.
pub fn listen(state: &State) -> io::Result<Listener> {
    let options = ListenerOptions::new().name(name(state, KIND)?);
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
    Stream::connect(name(state, KIND)?).map(split)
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
        let read = (&mut self.0).take(LONGEST_LINE).read_until(b'\n', &mut line);
        let message = read.ok().and_then(|_| serde_json::from_slice(line.strip_suffix(b"\n")?).ok());
        wipe(line);
        message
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
                let sent = (&*stream).write_all(&line);
                wipe(line);
                if sent.is_err() {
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
    use crate::lemma::Provider;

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
                let first = from.receive::<ToRuntime>();
                (first, from.receive::<ToRuntime>())
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            to.send(&ToDesktop::Quit).unwrap();
            waiting.join().unwrap()
        });
        let (mut from, to) = connect(&state).unwrap();
        assert_eq!(from.receive(), Some(ToDesktop::Quit));
        let long = ToRuntime::Say { lane: Provider::OpenAi.into(), line: Line::new("é\n".repeat(100_000)) };
        to.send(&long).unwrap();
        drop((from, to));
        assert_eq!(server.join().unwrap(), (Some(long), None));
    }
}
