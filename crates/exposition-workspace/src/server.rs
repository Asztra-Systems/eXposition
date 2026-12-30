//! The process of a language server: its pipes, its threads, and what arrived
//! from it and was not looked at yet.
//!
//! Three threads serve its pipes. Everything is read into what it means there,
//! since an answer can be megabytes long and the interface should not wait.

use std::borrow::Cow;
use std::io::{self, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use xvc_base::{Family, Leftover};

use crate::lean::frames;

pub(crate) fn hold<T: ?Sized>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a server says, once it is read.
pub trait Said: Send + 'static {
    /// Whether an earlier one that nobody read yet says nothing any more.
    fn replaces(&self, earlier: &Self) -> bool;
    /// The process is gone, with the last it said.
    fn ended(last_words: String) -> Self;
}

/// What arrived and was not looked at yet.
pub struct Inbox<S> {
    waiting: Arc<Mutex<Vec<S>>>,
    wake: Arc<Mutex<dyn Fn() + Send>>,
}

impl<S> Clone for Inbox<S> {
    fn clone(&self) -> Self {
        Self { waiting: self.waiting.clone(), wake: self.wake.clone() }
    }
}

impl<S: Said> Inbox<S> {
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        Self { waiting: Arc::default(), wake: Arc::new(Mutex::new(wake)) }
    }

    /// Have someone look, though nothing has arrived.
    pub fn wake(&self) {
        hold(&self.wake)();
    }

    pub fn take(&self) -> Vec<S> {
        std::mem::take(&mut *hold(&self.waiting))
    }

    pub fn put(&self, said: S) {
        let was_empty = {
            let mut waiting = hold(&self.waiting);
            let was_empty = waiting.is_empty();
            waiting.retain(|earlier| !said.replaces(earlier));
            waiting.push(said);
            was_empty
        };
        if was_empty {
            hold(&self.wake)();
        }
    }
}

/// What tells a request of the server from its other messages.
#[derive(Deserialize)]
struct Request<'a> {
    id: Option<Value>,
    #[serde(borrow)]
    method: Option<Cow<'a, str>>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
}

impl Request<'_> {
    /// How many settings it asks for.
    fn settings(&self) -> usize {
        let params = self.params.and_then(|params| serde_json::from_str::<Value>(params.get()).ok());
        params.and_then(|params| Some(params.get("items")?.as_array()?.len())).unwrap_or(0)
    }
}

pub struct Server {
    process: u32,
    to: mpsc::Sender<Vec<u8>>,
    /// Told when the process has ended.
    ended: mpsc::Receiver<()>,
    /// The server and its workers, which end with this.
    family: Family,
}

impl Server {
    /// Start a server. `read` makes something of each message, or nothing of one
    /// that matters to nobody. What it cannot read ends the conversation. It runs
    /// on a thread with this much stack.
    pub fn start<S: Said>(
        mut command: Command,
        inbox: Inbox<S>,
        stack: usize,
        read: impl Fn(&[u8]) -> serde_json::Result<Option<S>> + Send + 'static,
    ) -> io::Result<(Self, mpsc::Sender<Vec<u8>>)> {
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let family = Family::new(Leftover::End)?;
        let mut child = command.spawn()?;
        if let Err(error) = family.adopt(&child) {
            let _ = child.kill();
            return Err(error);
        }
        let process = child.id();
        let (Some(mut input), Some(output), Some(mut errors)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(io::Error::other("the language server has no pipes"));
        };
        let (to, queue) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            for message in queue {
                if input.write_all(&message).and_then(|()| input.flush()).is_err() {
                    break;
                }
            }
        });
        let last_words = thread::spawn(move || {
            let mut said = Vec::new();
            let _ = errors.read_to_end(&mut said);
            String::from_utf8_lossy(&said).trim().to_owned()
        });
        let (gone, ended) = mpsc::channel();
        let answers = to.clone();
        let reading = thread::Builder::new().stack_size(stack).spawn(move || {
            let mut output = BufReader::new(output);
            // A message that makes no sense ends the conversation like the end
            // of the process.
            while let Ok(Some(body)) = frames::read(&mut output) {
                let Ok(request) = serde_json::from_slice::<Request>(&body) else { break };
                if let (Some(id), Some(method)) = (&request.id, &request.method) {
                    // The server offers to watch files, wants views redrawn or
                    // the text edited. None of that is its to decide.
                    let result = match method.as_ref() {
                        "workspace/applyEdit" => json!({ "applied": false }),
                        "workspace/configuration" => json!(vec![Value::Null; request.settings()]),
                        _ => Value::Null,
                    };
                    let _ = answers.send(frames::encode(&json!({ "jsonrpc": "2.0", "id": id, "result": result })));
                }
                match read(&body) {
                    Ok(Some(said)) => inbox.put(said),
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            let _ = gone.send(());
            inbox.put(S::ended(last_words.join().unwrap_or_default()));
        });
        reading?;
        Ok((Self { process, to: to.clone(), ended, family }, to))
    }

    pub fn id(&self) -> u32 {
        self.process
    }

    /// Ask it to end, and make it if it takes longer than `limit`. It is gone
    /// when this returns, and holds no folder any more.
    pub fn stop(self, limit: Duration) {
        const KILLED: Duration = Duration::from_millis(500);
        let _ = self.to.send(frames::encode(&json!({ "jsonrpc": "2.0", "id": "stop", "method": "shutdown" })));
        let _ = self.to.send(frames::encode(&json!({ "jsonrpc": "2.0", "method": "exit" })));
        if self.ended.recv_timeout(limit).is_err() {
            drop(self.family);
            let _ = self.ended.recv_timeout(KILLED);
        }
    }
}
