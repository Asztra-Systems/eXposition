//! The conversation with one language server: which files it has, at which
//! version, what was asked about them, and which answers still count.
//!
//! Lean answers when it has got that far, so an answer can arrive after the
//! text, the caret or the question has moved on. Everything asked carries the
//! file, its version, the place and who is waiting. A question replaces the
//! earlier one of the same kind from the same side, and an answer about an
//! older text is never handed on as a current one.
//!
//! Nothing here knows the interface. A session that ended is thrown away with
//! all it was asked; the next one is opened with the text as it is then.

use std::collections::HashMap;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use serde_json::{Value, json};

use super::frames;
use super::positions::{self, Lines, Position, Span};
use super::project::Project;
use super::server::{self, Expected, Inbox};
use super::uri;
use crate::changes::{ChangeLog, Splice};
use crate::rehearsal::trace;
use crate::server::Server;

/// What to ask about a place in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    /// The open goals of the proof there.
    Goals,
    /// The type expected of the term there.
    Term,
    Hover,
    Definition,
    /// Names that fit what was typed.
    Completions {
        typed: String,
    },
    /// Answered once everything Lean has to say about the text was sent.
    Settled,
}

/// Who waits for the answer. This decides where it is shown, and nothing else
/// does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asker {
    InfoView,
    Editor,
    /// The run of Lemma's that asked.
    Lemma(String),
    /// The session itself.
    Session,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub id: i64,
    pub query: Query,
    pub by: Asker,
    pub file: PathBuf,
    pub version: i64,
    pub position: Position,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// `None` where there is no proof, and no goals where it is complete.
    Goals(Option<Vec<String>>),
    Term(Option<String>),
    /// Markdown.
    Hover(Option<String>),
    Definition(Vec<Place>),
    Completions(Vec<Completion>),
    Settled,
    /// Lean refused, for this reason.
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub file: PathBuf,
    pub position: Position,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    /// Of the protocol's list, such as 23 for a theorem.
    pub kind: u8,
    pub deprecated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

/// Something Lean says about a part of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub severity: Severity,
    pub range: Range<usize>,
    pub text: String,
}

/// What the server sent, read but not judged.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    Ready,
    Reply {
        id: i64,
        reply: Reply,
    },
    /// The question was cancelled, or its text changed too much.
    Dropped {
        id: i64,
    },
    /// The lines that are still being checked.
    Progress {
        uri: String,
        version: i64,
        lines: Vec<Range<u32>>,
        /// Lean gave up on the file.
        stopped: bool,
    },
    Messages {
        uri: String,
        version: i64,
        messages: Vec<(Severity, Span, String)>,
    },
    /// The process is gone, with the last it said.
    Ended(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Ready,
    /// The messages or the progress of a file changed.
    Feedback(PathBuf),
    Answer(Asked, Reply),
    /// This was asked about a text that has changed since, or was given up. The
    /// one who asked can ask again.
    Outdated(Asked),
    Ended(String),
}

/// A file as the server has it.
pub struct File {
    uri: String,
    /// Grows with every edit. The server names it in what it sends.
    pub version: i64,
    pub text: String,
    /// They move with the text, and go when it changes under them.
    pub messages: Vec<Message>,
    /// The lines being checked, by the last report.
    pub checking: Vec<Range<u32>>,
    /// The version that was checked last.
    settled: i64,
}

impl File {
    /// Whether Lean may have more to say about the text as it is. Its reports
    /// of progress do not tell: they run ahead of its messages.
    pub fn is_checking(&self) -> bool {
        self.settled < self.version
    }
}

pub struct Session {
    number: u64,
    to: mpsc::Sender<Vec<u8>>,
    expected: Expected,
    inbox: Inbox,
    /// `None` in tests, which speak for the server.
    server: Option<Server>,
    ready: bool,
    /// What waits for the server to be ready.
    waiting: Vec<Value>,
    files: HashMap<PathBuf, File>,
    open: HashMap<i64, Asked>,
    last: i64,
}

/// The request that starts everything. Questions count from there.
pub const INITIALIZE: i64 = 0;

/// The version of no text, for what was asked about a file closed since.
const CLOSED: i64 = i64::MIN;

/// What a file says that Lean no longer works on, as after a crash.
const STOPPED: &str = "Lean stopped working on this file. The next edit starts it again.";

impl Session {
    /// Start the project's language server. The number tells this session from
    /// those before it. `wake` is called on another thread whenever there is
    /// news.
    pub fn start(project: &Project, number: u64, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let expected = Expected::default();
        let inbox = Inbox::new(wake);
        let (server, to) = server::start(project, expected.clone(), inbox.clone())?;
        let mut session = Self::over(&project.root, number, to, expected, inbox);
        trace("lean session", &format!("{number} is process {} in {}", server.id(), project.root.display()));
        session.server = Some(server);
        Ok(session)
    }

    fn over(root: &Path, number: u64, to: mpsc::Sender<Vec<u8>>, expected: Expected, inbox: Inbox) -> Self {
        let session = Self {
            number,
            to,
            expected,
            inbox,
            server: None,
            ready: false,
            waiting: Vec::new(),
            files: HashMap::new(),
            open: HashMap::new(),
            last: INITIALIZE,
        };
        session.write(&json!({
            "jsonrpc": "2.0", "id": INITIALIZE, "method": "initialize",
            "params": {
                "processId": std::process::id(),
                "clientInfo": { "name": "eXposition Native", "version": env!("CARGO_PKG_VERSION") },
                "rootUri": uri::path_to_uri(root),
                "initializationOptions": { "hasWidgets": false },
                "capabilities": {
                    "textDocument": {
                        "definition": { "linkSupport": true },
                        "hover": { "contentFormat": ["markdown"] },
                        "publishDiagnostics": { "versionSupport": true },
                    },
                },
            },
        }));
        session
    }

    /// The process of the server, or 0.
    pub fn process(&self) -> u32 {
        self.server.as_ref().map_or(0, Server::id)
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn file(&self, path: &Path) -> Option<&File> {
        self.files.get(path)
    }

    fn write(&self, message: &Value) {
        // A server that is gone says so in its own news.
        let _ = self.to.send(frames::encode(message));
    }

    /// Send now, or once the server is ready, in order.
    fn send(&mut self, message: Value) {
        if self.ready { self.write(&message) } else { self.waiting.push(message) }
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    // Files

    /// Hand a file over to the server, which reads the text from here from now
    /// on and never from the disk. The version is the revision of the document,
    /// and like that it grows by one with every edit.
    pub fn open(&mut self, path: &Path, text: &str, version: i64) {
        let uri = uri::path_to_uri(path);
        self.tell(
            "textDocument/didOpen",
            json!({
                "textDocument": { "uri": uri, "languageId": "lean4", "version": version, "text": text },
                // Nothing is built because a file is opened.
                "dependencyBuildMode": "never",
            }),
        );
        let file = File {
            uri,
            version,
            text: text.to_owned(),
            messages: Vec::new(),
            checking: Vec::new(),
            settled: version - 1,
        };
        self.files.insert(path.to_path_buf(), file);
        self.ask(Query::Settled, Asker::Session, path, 0);
    }

    /// See to it that the server has a file with this text and version. One
    /// that it has already is not checked again.
    pub fn hold(&mut self, path: &Path, text: &str, version: i64) {
        if self.files.get(path).is_some_and(|file| file.version == version && file.text == text) {
            return;
        }
        self.close(path);
        self.open(path, text, version);
    }

    /// Pass an edit on. `splices` made `after` out of the text so far.
    pub fn change(&mut self, path: &Path, splices: &[Splice], after: &str) {
        let Some(file) = self.files.get_mut(path) else { return };
        let changes = positions::content_changes(&file.text, after, splices);
        file.version += 1;
        file.text = after.to_owned();
        let mut log = ChangeLog::default();
        log.record(splices.to_vec());
        file.messages.retain_mut(|message| match log.translate(message.range.clone(), 0) {
            // The edit starts Lean on this file again.
            Ok(_) if message.text == STOPPED => false,
            Ok(range) => {
                message.range = range;
                true
            }
            Err(_) => false,
        });
        let document = json!({ "uri": file.uri, "version": file.version });
        self.tell("textDocument/didChange", json!({ "textDocument": document, "contentChanges": changes }));
        self.ask(Query::Settled, Asker::Session, path, 0);
    }

    pub fn close(&mut self, path: &Path) {
        let Some(file) = self.files.remove(path) else { return };
        // Opened again, the file may count from the same number.
        self.open.values_mut().filter(|asked| asked.file == path).for_each(|asked| asked.version = CLOSED);
        self.tell("textDocument/didClose", json!({ "textDocument": { "uri": file.uri } }));
    }

    // Questions

    /// Ask about a place in an open file. This gives up what the same side
    /// asked of this kind before. Returns the number of the question.
    pub fn ask(&mut self, query: Query, by: Asker, path: &Path, offset: usize) -> Option<i64> {
        let file = self.files.get(path)?;
        let position = Lines::of(&file.text).position(file.text.floor_char_boundary(offset));
        let method = match query {
            Query::Goals => "$/lean/plainGoal",
            Query::Term => "$/lean/plainTermGoal",
            Query::Hover => "textDocument/hover",
            Query::Definition => "textDocument/definition",
            Query::Completions { .. } => "textDocument/completion",
            Query::Settled => "textDocument/waitForDiagnostics",
        };
        let (uri, version) = (file.uri.clone(), file.version);
        let kind = std::mem::discriminant(&query);
        // A file is watched for as long as it is open, whatever happens to others.
        let same = |asked: &Asked| by != Asker::Session || asked.file == path;
        self.give_up(|asked| asked.by == by && std::mem::discriminant(&asked.query) == kind && same(asked));
        self.last += 1;
        let id = self.last;
        self.expected.add(id, query.clone());
        let asked = Asked { id, query, by, file: path.to_path_buf(), version, position };
        self.note("lean asks", &asked);
        self.open.insert(id, asked);
        let params = match self.open[&id].query {
            Query::Settled => json!({ "uri": uri, "version": version }),
            _ => json!({ "textDocument": { "uri": uri }, "position": position }),
        };
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        Some(id)
    }

    /// Give up what one side asked, all of it.
    pub fn forget(&mut self, by: &Asker) {
        self.give_up(|asked| asked.by == *by);
    }

    /// Write into the trace what a question is about and whom it is for.
    fn note(&self, what: &str, asked: &Asked) {
        if asked.by == Asker::Session {
            return;
        }
        let Position { line, character } = asked.position;
        let about = format!(
            "session {} process {} question {} {:?} for {:?}: {} revision {} at {}:{}",
            self.number,
            self.process(),
            asked.id,
            asked.query,
            asked.by,
            asked.file.display(),
            asked.version,
            line + 1,
            character + 1,
        );
        trace(what, &about);
    }

    fn give_up(&mut self, which: impl Fn(&Asked) -> bool) {
        let given_up: Vec<i64> = self.open.values().filter(|asked| which(asked)).map(|asked| asked.id).collect();
        for id in given_up {
            if let Some(asked) = self.open.remove(&id) {
                self.note("lean given up", &asked);
            }
            self.expected.take(id);
            self.tell("$/cancelRequest", json!({ "id": id }));
        }
    }

    // Answers

    /// Everything that arrived since the last call.
    pub fn news(&mut self) -> Vec<News> {
        self.inbox.take().into_iter().filter_map(|incoming| self.hear(incoming)).collect()
    }

    fn hear(&mut self, incoming: Incoming) -> Option<News> {
        match incoming {
            Incoming::Ready => {
                self.write(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
                self.waiting.iter().for_each(|message| self.write(message));
                self.waiting.clear();
                self.ready = true;
                Some(News::Ready)
            }
            Incoming::Reply { id, reply } => {
                let asked = self.open.remove(&id)?;
                let current = self.files.get(&asked.file).is_some_and(|file| file.version == asked.version);
                self.note(if current { "lean answers" } else { "lean outdated" }, &asked);
                let file = self.files.get_mut(&asked.file).filter(|_| current);
                Some(match (file, asked.by == Asker::Session) {
                    (Some(file), true) => {
                        file.settled = asked.version;
                        News::Feedback(asked.file)
                    }
                    (Some(_), false) => News::Answer(asked, reply),
                    (None, _) => News::Outdated(asked),
                })
            }
            Incoming::Dropped { id } => {
                let asked = self.open.remove(&id)?;
                if asked.by == Asker::Session {
                    self.ask(asked.query, asked.by, &asked.file, 0);
                    return None;
                }
                Some(News::Outdated(asked))
            }
            Incoming::Progress { uri, version, lines, stopped } => {
                let (path, file) = self.current(&uri, version)?;
                file.checking = lines;
                if stopped && file.messages.iter().all(|message| message.severity != Severity::Error) {
                    file.messages.insert(0, Message { severity: Severity::Error, range: 0..0, text: STOPPED.into() });
                }
                Some(News::Feedback(path))
            }
            Incoming::Messages { uri, version, messages } => {
                let (path, file) = self.current(&uri, version)?;
                let lines = Lines::of(&file.text);
                let place = |(severity, span, text)| Message { severity, range: lines.range(span), text };
                file.messages = messages.into_iter().map(place).collect();
                file.messages.sort_by_key(|message| message.range.start);
                Some(News::Feedback(path))
            }
            Incoming::Ended(last_words) => Some(News::Ended(last_words)),
        }
    }

    /// The file that a report is about, unless it has changed since.
    fn current(&mut self, uri: &str, version: i64) -> Option<(PathBuf, &mut File)> {
        let (path, file) = self.files.iter_mut().find(|(_, file)| file.uri == uri)?;
        (file.version == version).then(|| (path.clone(), file))
    }

    /// End the server, and wait for that no longer than `limit`.
    pub fn stop(mut self, limit: std::time::Duration) {
        if let Some(server) = self.server.take() {
            server.stop(limit);
        }
    }
}

#[cfg(test)]
pub(super) mod testing {
    use super::*;

    pub struct Desk {
        pub session: Session,
        sent: mpsc::Receiver<Vec<u8>>,
        pub path: PathBuf,
        pub text: String,
    }

    const TEXT: &str =
        "theorem A : p ∧ q := by\n  constructor\n  · exact hp\n  · exact hq\n\ntheorem B : r := by\n  exact hr\n";

    impl Desk {
        pub fn before_the_handshake() -> Self {
            let (to, sent) = mpsc::channel();
            let root = std::env::temp_dir().join("proofs");
            let session = Session::over(&root, 1, to, Expected::default(), Inbox::new(|| ()));
            Self { session, sent, path: root.join("Order.lean"), text: TEXT.to_owned() }
        }

        /// A server that is ready and has a file.
        pub fn new() -> Self {
            Self::with(TEXT)
        }

        pub fn with(text: &str) -> Self {
            let mut desk = Self::before_the_handshake();
            desk.text = text.to_owned();
            assert_eq!(desk.session.hear(Incoming::Ready), Some(News::Ready));
            desk.session.open(&desk.path, &desk.text, 1);
            desk
        }

        /// What was sent since the last call.
        pub fn sent(&self) -> Vec<Value> {
            let body = |bytes: Vec<u8>| frames::read(&mut bytes.as_slice()).unwrap().unwrap();
            self.sent.try_iter().map(|bytes| serde_json::from_slice(&body(bytes)).unwrap()).collect()
        }

        /// The question about a goal that is open.
        pub fn asked(&self) -> Asked {
            let mut open = self.session.open.values().filter(|asked| asked.query == Query::Goals);
            let asked = open.next().expect("a question").clone();
            assert!(open.next().is_none(), "one question");
            asked
        }

        /// The question that the server answers when a file is checked.
        pub fn watched(&self) -> i64 {
            let sent = self.sent();
            sent.iter().rfind(|m| m["method"] == "textDocument/waitForDiagnostics").unwrap()["id"].as_i64().unwrap()
        }

        pub fn settle(&mut self, id: i64) -> Option<News> {
            self.session.hear(Incoming::Reply { id, reply: Reply::Settled })
        }

        pub fn methods(&self) -> Vec<String> {
            self.sent().iter().map(|message| message["method"].as_str().unwrap().to_owned()).collect()
        }

        pub fn edit(&mut self, old: &str, new: &str) {
            let start = self.text.find(old).unwrap();
            self.text.replace_range(start..start + old.len(), new);
            self.session.change(&self.path, &[Splice::new(start..start + old.len(), new.len())], &self.text);
        }

        pub fn ask(&mut self, by: Asker, place: &str) -> i64 {
            let offset = self.text.find(place).unwrap();
            self.session.ask(Query::Goals, by, &self.path, offset).unwrap()
        }

        pub fn answer(&mut self, id: i64, goal: &str) -> Option<News> {
            self.session.hear(Incoming::Reply { id, reply: goals(goal) })
        }

        pub fn progress(&mut self, version: i64, lines: Vec<Range<u32>>) -> Option<News> {
            let uri = uri::path_to_uri(&self.path);
            self.session.hear(Incoming::Progress { uri, version, lines, stopped: false })
        }

        pub fn stop(&mut self, version: i64) -> Option<News> {
            let uri = uri::path_to_uri(&self.path);
            self.session.hear(Incoming::Progress { uri, version, lines: vec![], stopped: true })
        }

        pub fn messages(&mut self, version: i64, place: &str, text: &str) -> Option<News> {
            let lines = Lines::of(&self.text);
            let start = self.text.find(place).unwrap();
            let span = Span { start: lines.position(start), end: lines.position(start + place.len()) };
            let uri = uri::path_to_uri(&self.path);
            self.session.hear(Incoming::Messages { uri, version, messages: vec![(Severity::Error, span, text.into())] })
        }

        pub fn shown(&self) -> Vec<(&str, &str)> {
            let file = self.session.file(&self.path).unwrap();
            file.messages.iter().map(|m| (&self.text[m.range.clone()], m.text.as_str())).collect()
        }
    }

    pub fn goals(goal: &str) -> Reply {
        Reply::Goals(Some(vec![goal.to_owned()]))
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Desk, goals};
    use super::*;

    fn lemma() -> Asker {
        Asker::Lemma("run".into())
    }

    #[test]
    fn everything_waits_for_the_handshake_and_keeps_its_order() {
        let mut desk = Desk::before_the_handshake();
        desk.session.open(&desk.path, &desk.text, 1);
        desk.edit("exact hp", "assumption");
        desk.ask(Asker::InfoView, "assumption");
        assert_eq!(desk.methods(), ["initialize"]);
        desk.session.hear(Incoming::Ready);
        let sent = desk.sent();
        let methods: Vec<_> = sent.iter().map(|m| m["method"].as_str().unwrap()).collect();
        let expected = [
            "initialized",
            "textDocument/didOpen",
            "textDocument/waitForDiagnostics",
            "textDocument/didChange",
            "$/cancelRequest",
            "textDocument/waitForDiagnostics",
            "$/lean/plainGoal",
        ];
        assert_eq!(methods, expected);
        assert_eq!(sent[1]["params"]["dependencyBuildMode"], "never");
        assert_eq!(sent[3]["params"]["textDocument"]["version"], 2);
        assert_eq!(sent[6]["params"]["position"], json!({ "line": 2, "character": 4 }));
    }

    #[test]
    fn an_answer_about_an_older_text_is_outdated() {
        let mut desk = Desk::new();
        let id = desk.ask(Asker::InfoView, "exact hp");
        desk.edit("exact hq", "assumption");
        assert!(matches!(desk.answer(id, "⊢ p"), Some(News::Outdated(asked)) if asked.id == id && asked.version == 1));
        assert_eq!(desk.answer(id, "⊢ p"), None, "it was answered");
        let id = desk.ask(Asker::InfoView, "exact hp");
        assert!(matches!(desk.answer(id, "⊢ p"), Some(News::Answer(asked, _)) if asked.version == 2));
    }

    #[test]
    fn a_later_question_of_the_same_side_replaces_the_earlier() {
        let mut desk = Desk::new();
        desk.sent();
        let first = desk.ask(Asker::InfoView, "exact hp");
        let second = desk.ask(Asker::InfoView, "exact hq");
        let sent = desk.sent();
        assert_eq!(sent[1]["method"], "$/cancelRequest");
        assert_eq!(sent[1]["params"]["id"], first);
        // The answers cross.
        let Some(News::Answer(asked, reply)) = desk.answer(second, "⊢ q") else { panic!("the second counts") };
        assert_eq!((asked.position, reply), (Position { line: 3, character: 4 }, goals("⊢ q")));
        assert_eq!(desk.answer(first, "⊢ p"), None);
        // One that was given up as the caret left is not answered either.
        let third = desk.ask(Asker::InfoView, "exact hp");
        desk.session.forget(&Asker::InfoView);
        assert_eq!(desk.answer(third, "⊢ p"), None);
    }

    #[test]
    fn lemmas_question_and_the_researchers_do_not_meet() {
        let mut desk = Desk::new();
        let mine = desk.ask(Asker::InfoView, "exact hp");
        let hers = desk.ask(lemma(), "exact hr");
        let moved = desk.ask(Asker::InfoView, "exact hq");
        assert!(matches!(desk.answer(hers, "⊢ r"), Some(News::Answer(asked, _)) if asked.by == lemma()));
        assert_eq!(desk.answer(mine, "⊢ p"), None);
        assert!(matches!(desk.answer(moved, "⊢ q"), Some(News::Answer(asked, _)) if asked.by == Asker::InfoView));
        let hers = desk.ask(lemma(), "exact hr");
        desk.session.forget(&Asker::InfoView);
        desk.edit("exact hr", "exact hs");
        assert!(matches!(desk.answer(hers, "⊢ r"), Some(News::Outdated(asked)) if asked.by == lemma()));
    }

    #[test]
    fn older_feedback_never_replaces_newer() {
        let mut desk = Desk::new();
        desk.edit("exact hp", "exact oops");
        assert_eq!(desk.progress(1, vec![]), None);
        assert_eq!(desk.progress(2, vec![2..4, 6..7]), Some(News::Feedback(desk.path.clone())));
        assert_eq!(desk.session.file(&desk.path).unwrap().checking, [2..4, 6..7]);
        desk.messages(2, "oops", "unknown identifier");
        assert_eq!(desk.messages(1, "constructor", "from before"), None);
        assert_eq!(desk.shown(), [("oops", "unknown identifier")]);
    }

    #[test]
    fn a_file_that_lean_gave_up_says_so_until_it_is_edited() {
        let mut desk = Desk::new();
        desk.stop(1);
        assert_eq!(desk.shown(), [("", STOPPED)]);
        desk.stop(1);
        assert_eq!(desk.shown().len(), 1, "said once");
        desk.edit("exact hp", "exact hq");
        desk.stop(1);
        assert_eq!(desk.shown(), []);
        desk.messages(2, "exact hq", "wrong");
        desk.stop(2);
        assert_eq!(desk.shown(), [("exact hq", "wrong")], "an error tells more");
    }

    /// The count of the texts starts again with each opening.
    #[test]
    fn an_answer_about_a_closed_file_is_not_one_about_the_file_opened_since() {
        let mut desk = Desk::new();
        let asked = desk.ask(lemma(), "exact hr");
        let path = desk.path.clone();
        desk.session.hold(&path, "theorem B : s := by\n  exact hs\n", 1);
        assert!(matches!(desk.answer(asked, "⊢ r"), Some(News::Outdated(asked)) if asked.by == lemma()));
    }

    /// Lean says that no line is left before it sends the last messages.
    #[test]
    fn a_file_is_checked_once_all_messages_about_it_are_there() {
        let mut desk = Desk::new();
        let checking = |desk: &Desk| desk.session.file(&desk.path).unwrap().is_checking();
        let first = desk.watched();
        desk.progress(1, vec![]);
        assert!(checking(&desk));
        assert_eq!(desk.settle(first), Some(News::Feedback(desk.path.clone())));
        assert!(!checking(&desk));
        desk.edit("exact hp", "exact oops");
        let second = desk.watched();
        assert!(checking(&desk));
        desk.edit("oops", "still_wrong");
        assert_eq!(desk.settle(second), None, "that was about the text before");
        assert!(checking(&desk));
        let third = desk.watched();
        desk.settle(third);
        assert!(!checking(&desk));
    }

    #[test]
    fn a_message_moves_with_its_text_and_goes_when_that_changes() {
        let mut desk = Desk::new();
        desk.messages(1, "exact hr", "wrong");
        desk.edit("theorem A", "theorem 𝔸lpha");
        assert_eq!(desk.shown(), [("exact hr", "wrong")]);
        desk.edit("hr", "hs");
        assert_eq!(desk.shown(), []);
    }

    #[test]
    fn a_question_the_server_drops_can_be_asked_again() {
        let mut desk = Desk::new();
        let id = desk.ask(lemma(), "exact hr");
        assert!(matches!(desk.session.hear(Incoming::Dropped { id }), Some(News::Outdated(asked)) if asked.id == id));
        assert_eq!(desk.session.ask(Query::Goals, lemma(), Path::new("elsewhere"), 0), None);
    }

    /// Lean drops what waits when it starts a file over, as after an edit of
    /// the imports.
    #[test]
    fn a_check_that_was_dropped_is_waited_for_again() {
        let mut desk = Desk::new();
        let first = desk.watched();
        assert_eq!(desk.session.hear(Incoming::Dropped { id: first }), None);
        let second = desk.watched();
        assert_ne!(second, first);
        desk.settle(second);
        assert!(!desk.session.file(&desk.path).unwrap().is_checking());
    }

    #[test]
    fn a_file_the_server_has_is_not_opened_again() {
        let mut desk = Desk::new();
        desk.sent();
        desk.session.hold(&desk.path, &desk.text, 1);
        assert_eq!(desk.methods(), [""; 0]);
        // It was only looked at, and has changed on disk since.
        desk.session.hold(&desk.path, "theorem B : r := hr\n", 0);
        let methods = desk.methods();
        assert!(methods.contains(&"textDocument/didClose".into()) && methods.contains(&"textDocument/didOpen".into()));
        let file = desk.session.file(&desk.path).unwrap();
        assert_eq!((file.version, file.text.as_str(), file.is_checking()), (0, "theorem B : r := hr\n", true));
    }
}
