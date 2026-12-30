//! The process that typesets: one question, one answer.
//!
//! It keeps what it learned of a paper, so it stays for as long as the paper is
//! open. One that ends by itself is started again for the next question.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use xvc_base::{Family, Leftover};

use super::wire::{self, Answer, Question};
use crate::rehearsal::trace;
use crate::tex::CancelFlag;

/// No paper takes longer. One that does goes round in circles.
const LIMIT: Duration = Duration::from_secs(120);
/// How often to look whether the answer is still wanted.
const LOOK: Duration = Duration::from_millis(8);

pub struct Process {
    number: u32,
    to: mpsc::Sender<Vec<u8>>,
    from: mpsc::Receiver<io::Result<Answer>>,
    /// It ends with this.
    family: Family,
}

/// What became of a question.
pub enum Reply {
    Answer(Box<Answer>),
    /// Nobody wants to know any more. The process is gone, since it cannot be
    /// interrupted.
    Dropped,
}

impl Process {
    pub fn start(program: &Path) -> io::Result<Self> {
        let mut command = Command::new(program);
        // A process keeps the folder it is in from being renamed.
        command.current_dir(program.parent().unwrap_or(Path::new(".")));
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
        let number = child.id();
        trace("typst started", &format!("process {number}"));
        let (Some(mut input), Some(mut output), Some(mut errors)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(io::Error::other("it has no pipes"));
        };
        let (to, questions) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || questions.iter().all(|question| wire::send(&mut input, &question).is_ok()));
        let last_words = thread::spawn(move || {
            let mut said = Vec::new();
            let _ = errors.read_to_end(&mut said);
            String::from_utf8_lossy(&said).trim().to_owned()
        });
        let (answers, from) = mpsc::channel();
        thread::spawn(move || {
            let ended = loop {
                match wire::receive(&mut output) {
                    Ok(Some(answer)) => {
                        let answer = Answer::decode(&answer);
                        let is_nonsense = answer.is_err();
                        if answers.send(answer).is_err() || is_nonsense {
                            break None;
                        }
                    }
                    Ok(None) => break Some(()),
                    Err(error) => {
                        let _ = answers.send(Err(error));
                        break None;
                    }
                }
            };
            let _ = child.kill();
            let _ = child.wait();
            let said = last_words.join().unwrap_or_default();
            if ended.is_some() {
                let last = said.lines().rfind(|line| !line.trim().is_empty() && !line.starts_with("note: "));
                let said = last.map(|line| format!(" It said: {line}")).unwrap_or_default();
                let _ = answers.send(Err(io::Error::other(format!("the program that typesets it stopped.{said}"))));
            }
        });
        Ok(Self { number, to, from, family })
    }

    pub fn id(&self) -> u32 {
        self.number
    }

    /// Whether it still can be asked. It may have ended while nobody did.
    fn is_there(&self) -> bool {
        loop {
            match self.from.try_recv() {
                Ok(Ok(_)) => {}
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => return false,
                Err(TryRecvError::Empty) => return true,
            }
        }
    }

    /// Wait for the answer. After an error or when it was dropped, the process is
    /// of no use any more.
    fn ask(&self, question: &Question, cancel: &CancelFlag) -> io::Result<Reply> {
        let since = Instant::now();
        let _ = self.to.send(question.encode());
        loop {
            match self.from.recv_timeout(LOOK) {
                Ok(answer) => {
                    let answer = answer?;
                    if answer.number == question.number {
                        return Ok(Reply::Answer(Box::new(answer)));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("the program that typesets it is gone"));
                }
                Err(RecvTimeoutError::Timeout) if cancel.is_cancelled() => return Ok(Reply::Dropped),
                Err(RecvTimeoutError::Timeout) if since.elapsed() > LIMIT => {
                    return Err(io::Error::other(format!("it took longer than {} minutes", LIMIT.as_secs() / 60)));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.family.end();
        trace("typst ended", &format!("process {}", self.number));
    }
}

/// The program, with its process once there was a question.
pub struct Program {
    path: PathBuf,
    process: Option<Process>,
    last: u64,
}

impl Program {
    pub fn new(path: PathBuf) -> Self {
        Self { path, process: None, last: 0 }
    }

    pub fn id(&self) -> Option<u32> {
        self.process.as_ref().map(Process::id)
    }

    pub fn end(&mut self) {
        self.process = None;
    }

    pub fn ask(&mut self, mut question: Question, cancel: &CancelFlag) -> io::Result<Reply> {
        if cancel.is_cancelled() {
            return Ok(Reply::Dropped);
        }
        self.last += 1;
        question.number = self.last;
        let process = match self.process.take().filter(Process::is_there) {
            Some(process) => process,
            None => Process::start(&self.path)?,
        };
        let reply = process.ask(&question, cancel);
        if let Ok(Reply::Answer(_)) = &reply {
            self.process = Some(process);
        }
        reply
    }
}
