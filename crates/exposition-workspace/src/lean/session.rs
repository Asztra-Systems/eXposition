//! The conversation with one language server: which files it has, at which
//! version, what was asked about them, and which answers still count.
//!
//! Lean answers when it has got that far, so an answer can arrive after the
//! text, the caret or the question has moved on. Everything asked carries the
//! file, its version, the place and who is waiting. A question replaces the
//! earlier one of the same kind from the same side, and an answer about an
//! older text is never handed on as a current one.
//!
//! Goals whose parts can be looked into need more: Lean holds something for each
//! part, within a conversation about one file. The session begins that one when
//! it is needed, keeps it alive while anything of it is shown, and hands back
//! what nobody holds any more. [`super::rpc`] says how that is counted.
//!
//! Nothing here knows the interface. A session that ended is thrown away with
//! all it was asked; the next one is opened with the text as it is then.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use serde::Deserialize;
use serde_json::{Value, json};

use super::edits::{Action, Change, Refused};
use super::outline::{self, Location, Symbol};
use super::positions::{self, Lines, Position, Span};
use super::project::Project;
use super::rich::{Details, Goal};
use super::rpc::{About, Handle, Ledger, Wire};
use super::server::{self, Capabilities, Expected, Expecting, Inbox};
use super::tokens::Token;
use super::{frames, uri};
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
    /// The open goals, with the parts of what they say.
    Parts,
    /// The same for the type that is expected.
    TermParts,
    /// More about a part: its type, and what is written about it.
    Inspect(Handle),
    /// Where a part is defined.
    Jump(Handle),
    /// Everything the file declares.
    Symbols,
    /// The words of the file, as Lean knows them.
    Tokens,
    /// Where the name at a place is used.
    Uses,
    /// What Lean would change here.
    Actions(Span),
    /// More about one of the names that fit.
    Describe {
        /// As the server wrote it.
        item: Arc<str>,
    },
    /// What the project declares under a name like this. It is about no file.
    Find(String),
    /// Begin the conversation in which Lean holds parts for us.
    Connect,
}

impl Query {
    /// Whether the answer holds something at the server.
    fn holds(&self) -> bool {
        matches!(self, Self::Parts | Self::TermParts | Self::Inspect(_) | Self::Jump(_))
    }

    fn handle(&self) -> Option<&Handle> {
        match self {
            Self::Inspect(handle) | Self::Jump(handle) => Some(handle),
            _ => None,
        }
    }
}

/// Who waits for the answer. This decides where it is shown, and nothing else
/// does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asker {
    InfoView,
    /// The place that was pinned.
    Pin,
    /// The card about a part of a goal.
    Card,
    Editor,
    /// What the window lists: declarations, uses and the like.
    Window,
    /// How the words of a file are shown. Every file asks for itself.
    Words,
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
    /// Tells the file from one that was opened again under the same path.
    pub opening: u64,
    pub position: Position,
}

/// Lean says no.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Refusal {
    /// Of the protocol's list, or 0 for what is not from the server.
    pub code: i64,
    pub message: String,
}

impl Refusal {
    /// The answer makes no sense here. This and the next are not of the protocol.
    pub const UNREAD: i64 = 0;
    const NO_CONVERSATION: i64 = 1;
    const NO_SUCH_METHOD: i64 = -32601;
    /// The conversation about the file is over, and so are its references.
    const RECONNECT: i64 = -32900;
    /// Whoever worked on the file is gone.
    const CRASHED: [i64; 2] = [-32901, -32902];

    fn is_crash(&self) -> bool {
        Self::CRASHED.contains(&self.code)
    }

    /// Whether goals can only be had as plain text: always, or this once.
    pub fn has_no_parts(&self) -> Option<bool> {
        match self.code {
            Self::NO_SUCH_METHOD | Self::NO_CONVERSATION => Some(true),
            Self::UNREAD => Some(false),
            _ => None,
        }
    }

    /// Whether this server cannot do such a thing at all.
    pub fn is_unsupported(&self) -> bool {
        self.code == Self::NO_SUCH_METHOD
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.message)
    }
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
    Parts(Option<Vec<Goal>>),
    TermParts(Option<Box<Goal>>),
    Details(Box<Details>),
    Symbols(Vec<Symbol>),
    /// As the server wrote them.
    Tokens(Value),
    Uses(Vec<Location>),
    Actions(Vec<Action>),
    /// What a name is, and Markdown about it.
    Described {
        kind: Option<String>,
        words: Option<String>,
    },
    Found(Vec<outline::Found>),
    /// The number of the conversation that has begun.
    Connected(String),
    Refused(Refusal),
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
    /// All of it as the server wrote it, which it wants back to say more.
    pub item: Arc<str>,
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
    Ready(Box<Capabilities>),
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
    /// What Lean knows of the words of a file has grown.
    Refresh,
    /// The process is gone, with the last it said.
    Ended(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Ready,
    /// Whoever shows what Lean knows of the words asks again.
    Refresh,
    /// The messages or the progress of a file changed.
    Feedback(PathBuf),
    Answer(Asked, Reply),
    /// This was asked about a text that has changed since, or was given up. The
    /// one who asked can ask again.
    Outdated(Asked),
    Ended(String),
}

/// The conversation about a file in which Lean holds parts for us.
#[derive(Default)]
enum Talk {
    #[default]
    None,
    /// It was asked for, so many times.
    Begins(u32),
    On(Arc<Ledger>),
    /// It cannot be had for this text.
    Failed(Refusal),
}

/// A file as the server has it.
pub struct File {
    uri: String,
    /// Grows with every edit.
    pub version: i64,
    /// Counts the times that a file was handed over.
    pub opening: u64,
    /// The server hears of no version twice, also not after a file was closed
    /// and opened again. So its number can be this much larger than ours.
    ahead: i64,
    talk: Talk,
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

    pub fn about(&self) -> About {
        About { opening: self.opening, version: self.version }
    }

    /// The version as the server knows it.
    fn sent(&self) -> i64 {
        self.version + self.ahead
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
    capabilities: Capabilities,
    files: HashMap<PathBuf, File>,
    /// The highest version that the server heard of a file, open or not.
    heard: HashMap<PathBuf, i64>,
    openings: u64,
    open: HashMap<i64, Asked>,
    last: i64,
    /// What there is to tell besides the answer that is being read.
    more: Vec<News>,
}

/// The request that starts everything. Questions count from there.
pub const INITIALIZE: i64 = 0;

/// How often a conversation about a file is asked for when the server puts it off.
const BEGINNINGS: u32 = 3;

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
            capabilities: Capabilities::default(),
            files: HashMap::new(),
            heard: HashMap::new(),
            openings: 0,
            open: HashMap::new(),
            last: INITIALIZE,
            more: Vec::new(),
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
                        "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                        "codeAction": {
                            "codeActionLiteralSupport": { "codeActionKind": { "valueSet": ["quickfix", "refactor"] } },
                            "dataSupport": true,
                        },
                        "completion": {
                            "completionItem": { "resolveSupport": { "properties": ["detail", "documentation"] } },
                        },
                    },
                    "workspace": {
                        "workspaceEdit": { "documentChanges": true },
                        "semanticTokens": { "refreshSupport": true },
                    },
                    // Without this, the server writes references the older way,
                    // whatever it says that it can do.
                    "lean": { "rpcWireFormat": "v1" },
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

    /// What the server can do. Nothing is known before it is ready.
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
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
        // A late report about the file as it was before could not be told from
        // one about this text if both had the same number.
        let ahead = self.heard.get(path).map_or(0, |heard| (heard + 1 - version).max(0));
        self.openings += 1;
        self.tell(
            "textDocument/didOpen",
            json!({
                "textDocument": { "uri": uri, "languageId": "lean4", "version": version + ahead, "text": text },
                // Nothing is built because a file is opened.
                "dependencyBuildMode": "never",
            }),
        );
        let file = File {
            uri,
            version,
            opening: self.openings,
            ahead,
            talk: Talk::None,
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
        // Whoever works on it is started again by an edit.
        if matches!(file.talk, Talk::Failed(_)) {
            file.talk = Talk::None;
        }
        let document = json!({ "uri": file.uri, "version": file.sent() });
        self.tell("textDocument/didChange", json!({ "textDocument": document, "contentChanges": changes }));
        self.ask(Query::Settled, Asker::Session, path, 0);
    }

    pub fn close(&mut self, path: &Path) {
        let Some(file) = self.files.remove(path) else { return };
        self.heard.insert(path.to_path_buf(), file.sent());
        if let Talk::On(ledger) = &file.talk {
            self.end_talk(ledger);
        }
        // What waits for a conversation about it was never asked.
        let waited = |asked: &Asked| asked.query.holds() && asked.opening == file.opening;
        if !matches!(file.talk, Talk::On(_)) {
            let waiting: Vec<i64> = self.open.values().filter(|asked| waited(asked)).map(|asked| asked.id).collect();
            self.more.extend(waiting.into_iter().filter_map(|id| self.open.remove(&id)).map(News::Outdated));
        }
        self.tell("textDocument/didClose", json!({ "textDocument": { "uri": file.uri } }));
    }

    // Questions

    /// Ask about a place in an open file. This gives up what the same side
    /// asked of this kind before. Returns the number of the question, or nothing
    /// for a part of a text that is not there any more.
    pub fn ask(&mut self, query: Query, by: Asker, path: &Path, offset: usize) -> Option<i64> {
        let file = self.files.get(path)?;
        if query.handle().is_some_and(|handle| !self.is_current(handle, path)) {
            return None;
        }
        let position = Lines::of(&file.text).position(file.text.floor_char_boundary(offset));
        let (version, opening) = (file.version, file.opening);
        let kind = std::mem::discriminant(&query);
        // A file is watched for as long as it is open, whatever happens to others.
        let same = |asked: &Asked| !matches!(by, Asker::Session | Asker::Words) || asked.file == path;
        self.give_up(|asked| asked.by == by && std::mem::discriminant(&asked.query) == kind && same(asked));
        self.last += 1;
        let id = self.last;
        let holds = query.holds();
        let asked = Asked { id, query, by, file: path.to_path_buf(), version, opening, position };
        self.note("lean asks", &asked);
        self.open.insert(id, asked);
        if holds {
            self.call(id);
        } else {
            self.request(id);
        }
        Some(id)
    }

    /// Ask what the project declares under a name like this.
    pub fn find(&mut self, text: &str, by: Asker) -> i64 {
        self.give_up(|asked| asked.by == by && matches!(asked.query, Query::Find(_)));
        self.last += 1;
        let (id, query) = (self.last, Query::Find(text.to_owned()));
        let (file, position) = (PathBuf::new(), Position::default());
        self.open.insert(id, Asked { id, query, by, file, version: 0, opening: 0, position });
        self.expected.add(id, Expecting { query: Query::Find(String::new()), ledger: None });
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": "workspace/symbol", "params": { "query": text } }));
        id
    }

    /// Whether somebody still waits for the answer to this question.
    pub fn is_asked(&self, id: i64) -> bool {
        self.open.contains_key(&id)
    }

    /// Whether a part is one of the text as it is, so that it may be asked about.
    pub fn is_current(&self, handle: &Handle, path: &Path) -> bool {
        self.files.get(path).is_some_and(|file| match &file.talk {
            Talk::On(ledger) => handle.is_of(ledger) && handle.about() == file.about(),
            _ => false,
        })
    }

    /// Send a question that Lean answers without holding anything.
    fn request(&mut self, id: i64) {
        let Some((asked, file)) = self.open.get(&id).and_then(|asked| Some((asked, self.files.get(&asked.file)?)))
        else {
            return;
        };
        let (uri, position) = (&file.uri, asked.position);
        let document = json!({ "uri": uri });
        let there = || json!({ "textDocument": document, "position": position });
        let (method, params) = match &asked.query {
            Query::Goals => ("$/lean/plainGoal", there()),
            Query::Term => ("$/lean/plainTermGoal", there()),
            Query::Hover => ("textDocument/hover", there()),
            Query::Definition => ("textDocument/definition", there()),
            Query::Completions { .. } => ("textDocument/completion", there()),
            Query::Settled => ("textDocument/waitForDiagnostics", json!({ "uri": uri, "version": file.sent() })),
            Query::Symbols => ("textDocument/documentSymbol", json!({ "textDocument": document })),
            Query::Tokens => ("textDocument/semanticTokens/full", json!({ "textDocument": document })),
            Query::Uses => {
                let mut params = there();
                params["context"] = json!({ "includeDeclaration": true });
                ("textDocument/references", params)
            }
            Query::Actions(span) => {
                let context = json!({ "diagnostics": [] });
                ("textDocument/codeAction", json!({ "textDocument": document, "range": span, "context": context }))
            }
            Query::Describe { item } => ("completionItem/resolve", serde_json::from_str(item).unwrap_or_default()),
            Query::Connect => ("$/lean/rpc/connect", json!({ "uri": uri })),
            Query::Find(_) | Query::Parts | Query::TermParts | Query::Inspect(_) | Query::Jump(_) => return,
        };
        self.expected.add(id, Expecting { query: asked.query.clone(), ledger: None });
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }

    // What Lean holds for us

    /// Ask within the conversation about the file. Without one, it is begun, and
    /// this is asked once it is there.
    fn call(&mut self, id: i64) {
        let Some(asked) = self.open.get(&id) else { return };
        let Some(file) = self.files.get_mut(&asked.file) else { return };
        let ledger = match &file.talk {
            Talk::On(ledger) => ledger.clone(),
            Talk::Begins(_) => return,
            Talk::None => {
                let path = asked.file.clone();
                file.talk = Talk::Begins(1);
                return self.connect(&path);
            }
            Talk::Failed(refusal) => {
                let refusal = refusal.clone();
                self.more.extend(self.open.remove(&id).map(|asked| News::Answer(asked, Reply::Refused(refusal))));
                return self.inbox.wake();
            }
        };
        let there = json!({ "textDocument": { "uri": file.uri }, "position": asked.position });
        let (method, inner) = match &asked.query {
            Query::Parts => ("Lean.Widget.getInteractiveGoals", there.clone()),
            Query::TermParts => ("Lean.Widget.getInteractiveTermGoal", there.clone()),
            Query::Inspect(handle) => {
                ("Lean.Widget.InteractiveDiagnostics.infoToInteractive", handle.reference().clone())
            }
            Query::Jump(handle) => {
                ("Lean.Widget.getGoToLocation", json!({ "kind": "definition", "info": handle.reference() }))
            }
            _ => return,
        };
        let mut params = there;
        params["sessionId"] = json!(ledger.session);
        params["method"] = json!(method);
        params["params"] = inner;
        let about = About { opening: asked.opening, version: asked.version };
        self.expected.add(id, Expecting { query: asked.query.clone(), ledger: Some((ledger, about)) });
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": "$/lean/rpc/call", "params": params }));
    }

    fn connect(&mut self, path: &Path) {
        self.ask(Query::Connect, Asker::Session, path, 0);
    }

    /// The questions about a file that wait for its conversation.
    fn waiting_for(&self, path: &Path) -> Vec<i64> {
        let waits = |asked: &&Asked| asked.query.holds() && asked.file == path;
        let mut waiting: Vec<i64> = self.open.values().filter(waits).map(|asked| asked.id).collect();
        waiting.sort_unstable();
        waiting
    }

    /// The server answered the request for a conversation. `None` when it put it
    /// off.
    fn connected(&mut self, asked: &Asked, reply: Option<Reply>) {
        let wire = self.capabilities.rpc.unwrap_or(Wire::V1);
        let Some(file) = self.files.get_mut(&asked.file).filter(|file| file.opening == asked.opening) else { return };
        let Talk::Begins(times) = file.talk else { return };
        file.talk = match reply {
            Some(Reply::Connected(number)) => Talk::On(Ledger::new(number, wire)),
            None if times < BEGINNINGS => {
                file.talk = Talk::Begins(times + 1);
                return self.connect(&asked.file);
            }
            Some(Reply::Refused(refusal)) => Talk::Failed(refusal),
            _ => Talk::Failed(Refusal {
                code: Refusal::NO_CONVERSATION,
                message: "Lean does not begin a conversation about this file.".into(),
            }),
        };
        // They were asked for a text that may be another by now.
        let version = file.version;
        for id in self.waiting_for(&asked.file) {
            if self.open[&id].version == version {
                self.call(id);
            } else {
                self.more.extend(self.open.remove(&id).map(News::Outdated));
            }
        }
    }

    fn end_talk(&self, ledger: &Arc<Ledger>) {
        ledger.end();
        self.expected.end(ledger);
    }

    /// Hand back what nobody looks at any more.
    fn hand_back(&mut self) {
        let talks = self.files.values().filter_map(|file| match &file.talk {
            Talk::On(ledger) => Some((&file.uri, ledger)),
            _ => None,
        });
        let mut messages = Vec::new();
        for (uri, ledger) in talks {
            let returned = ledger.take_returned();
            if !returned.is_empty() {
                messages.push(json!({ "uri": uri, "sessionId": ledger.session, "refs": returned }));
            }
        }
        messages.into_iter().for_each(|params| self.tell("$/lean/rpc/release", params));
    }

    /// Keep the conversations alive of which something is shown, and leave the
    /// others to end by themselves. To be called every ten seconds for as long as
    /// this returns that there is one.
    pub fn keep_alive(&mut self) -> bool {
        self.hand_back();
        let mut alive = Vec::new();
        let mut left = Vec::new();
        let asked = |path: &Path| self.open.values().any(|asked| asked.query.holds() && asked.file == path);
        for (path, file) in &self.files {
            let Talk::On(ledger) = &file.talk else { continue };
            if ledger.held() > 0 || asked(path) {
                alive.push(json!({ "uri": file.uri, "sessionId": ledger.session }));
                trace(
                    "lean holds",
                    &format!(
                        "session {} {} parts, {} open questions",
                        self.number,
                        ledger.held(),
                        self.expected.count()
                    ),
                );
            } else {
                left.push(path.clone());
            }
        }
        for path in left {
            if let Some(file) = self.files.get_mut(&path)
                && let Talk::On(ledger) = std::mem::take(&mut file.talk)
            {
                self.end_talk(&ledger);
            }
        }
        let is_any = !alive.is_empty();
        alive.into_iter().for_each(|params| self.tell("$/lean/rpc/keepAlive", params));
        is_any
    }

    /// How much is held for us, and how many answers are still expected.
    pub fn held(&self) -> (usize, usize) {
        let held = self.files.values().map(|file| match &file.talk {
            Talk::On(ledger) => ledger.held(),
            _ => 0,
        });
        (held.sum(), self.expected.count())
    }

    /// The edits of something that Lean offers, if they may be made now.
    pub fn may_change(&self, change: &Change, path: &Path) -> Result<Vec<(Range<usize>, String)>, Refused> {
        let file = self.files.get(path).ok_or(Refused::Stale)?;
        change.check(&file.uri, file.sent(), &file.text)
    }

    /// Read what Lean knows of the words. `None` when it makes no sense.
    pub fn tokens(&self, answer: &Value) -> Option<Vec<Token>> {
        self.capabilities.legend.as_ref()?.read(answer)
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
            // Lean may have answered already. What it holds for that answer is
            // handed back once it is here.
            self.expected.forget(id);
            self.tell("$/cancelRequest", json!({ "id": id }));
        }
    }

    // Answers

    /// Everything that arrived since the last call.
    pub fn news(&mut self) -> Vec<News> {
        let mut news = std::mem::take(&mut self.more);
        for incoming in self.inbox.take() {
            news.extend(self.hear(incoming));
            news.append(&mut self.more);
        }
        self.hand_back();
        news
    }

    fn hear(&mut self, incoming: Incoming) -> Option<News> {
        match incoming {
            Incoming::Ready(capabilities) => {
                self.capabilities = *capabilities;
                self.write(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
                self.waiting.iter().for_each(|message| self.write(message));
                self.waiting.clear();
                self.ready = true;
                Some(News::Ready)
            }
            Incoming::Reply { id, mut reply } => {
                let asked = self.open.remove(&id)?;
                if asked.query == Query::Connect {
                    self.connected(&asked, Some(reply));
                    return None;
                }
                let about = About { opening: asked.opening, version: asked.version };
                let is_about_text = !matches!(asked.query, Query::Find(_));
                let current = !is_about_text || self.files.get(&asked.file).is_some_and(|file| file.about() == about);
                if let (true, Reply::Refused(refusal)) = (asked.query.holds(), &reply)
                    && let Some(file) = self.files.get_mut(&asked.file).filter(|file| file.opening == asked.opening)
                    && (refusal.code == Refusal::RECONNECT || refusal.is_crash())
                {
                    // Everything held in it is gone. Another begins with the next question.
                    let talk = if refusal.is_crash() { Talk::Failed(refusal.clone()) } else { Talk::None };
                    if let Talk::On(ledger) = std::mem::replace(&mut file.talk, talk) {
                        self.end_talk(&ledger);
                    }
                    if refusal.code == Refusal::RECONNECT {
                        return Some(News::Outdated(asked));
                    }
                }
                self.note(if current { "lean answers" } else { "lean outdated" }, &asked);
                if !is_about_text {
                    return Some(News::Answer(asked, reply));
                }
                let file = self.files.get_mut(&asked.file).filter(|_| current);
                if let (Some(file), Reply::Symbols(symbols)) = (&file, &mut reply) {
                    outline::without_sections(symbols, &file.text);
                }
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
                if asked.query == Query::Connect {
                    self.connected(&asked, None);
                    return None;
                }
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
            Incoming::Refresh => Some(News::Refresh),
            Incoming::Ended(last_words) => Some(News::Ended(last_words)),
        }
    }

    /// The file that a report is about, unless it has changed since.
    fn current(&mut self, uri: &str, version: i64) -> Option<(PathBuf, &mut File)> {
        let (path, file) = self.files.iter_mut().find(|(_, file)| file.uri == uri)?;
        (file.sent() == version).then(|| (path.clone(), file))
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
            assert_eq!(desk.session.hear(Incoming::Ready(Box::default())), Some(News::Ready));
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

        /// A server whose goals can be looked into, and the messages of its start.
        pub fn with_parts() -> Self {
            let mut desk = Self::before_the_handshake();
            let capabilities = Capabilities { rpc: Some(Wire::V1), ..Capabilities::default() };
            desk.session.hear(Incoming::Ready(Box::new(capabilities)));
            desk.session.open(&desk.path, &desk.text, 1);
            desk
        }

        pub fn ask_for(&mut self, query: Query, by: Asker, place: &str) -> Option<i64> {
            let offset = self.text.find(place).unwrap();
            self.session.ask(query, by, &self.path, offset)
        }

        /// What was asked last under this method, with its number.
        pub fn last(&self, sent: &[Value], method: &str) -> (i64, Value) {
            let is_it = |message: &&Value| message["method"] == method;
            let found = sent.iter().rfind(is_it).unwrap_or_else(|| panic!("no {method} in {sent:?}"));
            (found["id"].as_i64().unwrap_or(-1), found["params"].clone())
        }

        /// Answer as the server does, by way of the reader.
        pub fn hears(&mut self, message: &Value) -> Vec<News> {
            let read = server::testing::read(message, &self.session.expected);
            read.into_iter().for_each(|incoming| self.session.inbox.put(incoming));
            self.session.news()
        }

        pub fn replies(&mut self, id: i64, result: &Value) -> Vec<News> {
            self.hears(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
        }

        pub fn refuses(&mut self, id: i64, code: i64) -> Vec<News> {
            self.hears(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": "no" } }))
        }

        /// Ask for goals and begin the conversation that this needs.
        pub fn connected(&mut self, session: &str) -> i64 {
            self.sent();
            self.ask_for(Query::Parts, Asker::InfoView, "exact hp").unwrap();
            let (id, _) = self.last(&self.sent(), "$/lean/rpc/connect");
            assert_eq!(self.replies(id, &json!({ "sessionId": session })), []);
            self.last(&self.sent(), "$/lean/rpc/call").0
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
        desk.session.hear(Incoming::Ready(Box::default()));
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

    /// A goal `p`, with these references: the goal's own, and one or more parts.
    fn parts(references: &[&str]) -> Value {
        let part = |inner: Value, number: &&str| json!({ "tag": [{ "info": { "__rpcref": number } }, inner] });
        let kind = references[1..].iter().fold(json!({ "text": "p" }), part);
        json!({ "goals": [{ "ctx": { "__rpcref": references[0] }, "hyps": [], "type": kind }] })
    }

    fn part_of(news: &[News]) -> Handle {
        let [News::Answer(_, Reply::Parts(Some(goals)))] = news else { panic!("goals, not {news:?}") };
        goals[0].target.parts[0].handle.clone()
    }

    /// The numbers that were handed back, in order.
    fn returned(sent: &[Value]) -> Vec<String> {
        let releases = sent.iter().filter(|message| message["method"] == "$/lean/rpc/release");
        let number = |reference: &Value| reference["__rpcref"].as_str().unwrap().to_owned();
        let mut all: Vec<_> =
            releases.flat_map(|message| message["params"]["refs"].as_array().unwrap().iter().map(number)).collect();
        all.sort();
        all
    }

    #[test]
    fn the_first_question_about_parts_begins_a_conversation() {
        let mut desk = Desk::with_parts();
        desk.sent();
        let mine = desk.ask_for(Query::Parts, Asker::InfoView, "exact hp").unwrap();
        let pinned = desk.ask_for(Query::Parts, Asker::Pin, "exact hr").unwrap();
        let sent = desk.sent();
        assert_eq!(sent.len(), 1, "one conversation for both, and nothing before it is there: {sent:?}");
        let (connect, params) = desk.last(&sent, "$/lean/rpc/connect");
        assert_eq!(params, json!({ "uri": uri::path_to_uri(&desk.path) }));
        // The number is larger than a number of JSON can be sure to be.
        desk.replies(connect, &json!({ "sessionId": "18446744073709551615" }));
        let sent = desk.sent();
        assert_eq!(sent.iter().map(|m| m["id"].as_i64().unwrap()).collect::<Vec<_>>(), [mine, pinned]);
        let call = &sent[0]["params"];
        assert_eq!(call["sessionId"], "18446744073709551615");
        assert_eq!(call["method"], "Lean.Widget.getInteractiveGoals");
        assert_eq!(call["params"]["position"], json!({ "line": 2, "character": 4 }));
        assert!(
            matches!(&desk.replies(mine, &parts(&["1", "2"]))[..], [News::Answer(asked, _)] if asked.by == Asker::InfoView)
        );
        assert!(
            matches!(&desk.replies(pinned, &json!(null))[..], [News::Answer(asked, Reply::Parts(None))] if asked.by == Asker::Pin)
        );
    }

    #[test]
    fn a_part_is_asked_about_as_long_as_its_text_is_there() {
        let mut desk = Desk::with_parts();
        let call = desk.connected("5");
        let part = part_of(&desk.replies(call, &parts(&["1", "7"])));
        let card = desk.ask_for(Query::Inspect(part.clone()), Asker::Card, "exact hp").unwrap();
        let (_, params) = desk.last(&desk.sent(), "$/lean/rpc/call");
        assert_eq!(params["method"], "Lean.Widget.InteractiveDiagnostics.infoToInteractive");
        assert_eq!(params["params"], json!({ "__rpcref": "7" }));
        // The goal changes while the answer is on its way.
        desk.edit("p ∧ q", "q ∧ q");
        let details = json!({ "exprExplicit": null, "type": { "text": "Prop" }, "doc": null });
        assert!(matches!(&desk.replies(card, &details)[..], [News::Outdated(asked)] if asked.by == Asker::Card));
        // And someone still has the old part before them. Lean would answer.
        assert!(!desk.session.is_current(&part, &desk.path));
        assert_eq!(desk.ask_for(Query::Inspect(part.clone()), Asker::Card, "exact hp"), None);
        assert_eq!(desk.ask_for(Query::Jump(part), Asker::Card, "exact hp"), None);
        assert!(desk.sent().iter().all(|message| message["method"] != "$/lean/rpc/call"));
    }

    /// The revision counts from the same number again, and the text is the same.
    #[test]
    fn a_part_of_a_closed_file_is_none_of_the_file_opened_since() {
        let mut desk = Desk::with_parts();
        let call = desk.connected("5");
        let part = part_of(&desk.replies(call, &parts(&["1", "7"])));
        let late = desk.ask_for(Query::Parts, Asker::InfoView, "exact hp").unwrap();
        desk.session.close(&desk.path);
        desk.session.open(&desk.path, &desk.text, 1);
        assert!(!desk.session.is_current(&part, &desk.path));
        assert_eq!(desk.ask_for(Query::Inspect(part.clone()), Asker::Card, "exact hp"), None);
        assert!(!matches!(&desk.replies(late, &parts(&["1", "7"]))[..], [News::Answer(..)]));
        // The new conversation gives out the same numbers.
        let call = desk.connected("6");
        let new = part_of(&desk.replies(call, &parts(&["1", "7"])));
        assert_eq!(new.reference(), part.reference());
        assert!(desk.session.is_current(&new, &desk.path) && !desk.session.is_current(&part, &desk.path));
        // What the old one held is not handed back to the new one.
        desk.sent();
        drop(part);
        desk.session.news();
        assert_eq!(returned(&desk.sent()), [""; 0]);
    }

    #[test]
    fn a_part_of_one_server_is_none_of_the_next() {
        let (mut first, mut second) = (Desk::with_parts(), Desk::with_parts());
        let call = first.connected("5");
        let part = part_of(&first.replies(call, &parts(&["1", "7"])));
        let call = second.connected("5");
        second.replies(call, &parts(&["1", "7"]));
        assert!(!second.session.is_current(&part, &second.path));
        assert_eq!(second.ask_for(Query::Jump(part), Asker::Card, "exact hp"), None);
    }

    #[test]
    fn what_was_given_up_is_handed_back_when_it_arrives_all_the_same() {
        let mut desk = Desk::with_parts();
        let first = desk.connected("5");
        // The caret moves on. Lean has answered already.
        let second = desk.ask_for(Query::Parts, Asker::InfoView, "exact hq").unwrap();
        assert_eq!(desk.replies(first, &parts(&["1", "2", "2"])), []);
        assert_eq!(returned(&desk.sent()), ["1", "2", "2"], "each as often as it came");
        // One about a text that has changed since.
        desk.edit("exact hr", "exact hs");
        assert!(matches!(&desk.replies(second, &parts(&["3", "2"]))[..], [News::Outdated(_)]));
        desk.session.news();
        assert_eq!(returned(&desk.sent()), ["2", "3"]);
        // One that was really cancelled holds nothing, and is not waited for.
        let third = desk.ask_for(Query::Parts, Asker::InfoView, "exact hq").unwrap();
        desk.session.forget(&Asker::InfoView);
        desk.refuses(third, -32800);
        assert_eq!(desk.session.held(), (0, 1), "only the end of the check is waited for");
    }

    #[test]
    fn what_is_shown_is_kept_and_goes_back_when_it_is_replaced() {
        let mut desk = Desk::with_parts();
        let call = desk.connected("5");
        let mut shown = desk.replies(call, &parts(&["0", "0"]));
        for round in 1..200 {
            assert!(desk.session.keep_alive());
            let id = desk.ask_for(Query::Parts, Asker::InfoView, "exact hp").unwrap();
            let number = round.to_string();
            shown = desk.replies(id, &parts(&[&number, &number]));
            assert_eq!(desk.session.held().0, 2, "of the last answer alone");
            assert!(desk.session.held().1 <= 1);
        }
        desk.session.news();
        assert_eq!(returned(&desk.sent()).len(), 2 * 199);
        drop(shown);
        // The last look finds nothing, says so, and then nobody needs to look again.
        assert!(!desk.session.keep_alive());
        let sent = desk.sent();
        assert_eq!(returned(&sent).len(), 2);
        assert!(sent.iter().all(|message| message["method"] != "$/lean/rpc/keepAlive"));
        desk.ask_for(Query::Parts, Asker::InfoView, "exact hp");
        desk.last(&desk.sent(), "$/lean/rpc/connect");
    }

    #[test]
    fn after_a_conversation_ended_the_question_is_asked_in_a_new_one() {
        let mut desk = Desk::with_parts();
        let call = desk.connected("5");
        let part = part_of(&desk.replies(call, &parts(&["1", "7"])));
        let card = desk.ask_for(Query::Inspect(part.clone()), Asker::Card, "exact hp").unwrap();
        assert!(matches!(&desk.refuses(card, -32900)[..], [News::Outdated(asked)] if asked.by == Asker::Card));
        // The old part means nothing now, whatever has its number.
        assert_eq!(desk.ask_for(Query::Inspect(part), Asker::Card, "exact hp"), None);
        let again = desk.connected("6");
        assert!(matches!(&desk.replies(again, &parts(&["1", "7"]))[..], [News::Answer(..)]));
        desk.session.news();
        assert_eq!(returned(&desk.sent()), ["1", "7"], "of the new one");
    }

    #[test]
    fn a_crash_is_told_at_once_until_the_text_changes() {
        let mut desk = Desk::with_parts();
        let call = desk.connected("5");
        assert!(
            matches!(&desk.refuses(call, -32902)[..], [News::Answer(_, Reply::Refused(refusal))] if refusal.is_crash())
        );
        desk.sent();
        // Nobody would answer this one.
        desk.ask_for(Query::Parts, Asker::InfoView, "exact hp");
        assert!(matches!(&desk.session.news()[..], [News::Answer(_, Reply::Refused(_))]));
        assert_eq!(desk.sent(), [Value::Null; 0]);
        desk.edit("exact hq", "exact hp");
        desk.connected("6");
    }

    #[test]
    fn a_server_that_has_no_parts_says_so_and_the_rest_works() {
        let mut desk = Desk::new();
        desk.sent();
        let mine = desk.ask_for(Query::Parts, Asker::InfoView, "exact hp").unwrap();
        let (connect, _) = desk.last(&desk.sent(), "$/lean/rpc/connect");
        let news = desk.refuses(connect, Refusal::NO_SUCH_METHOD);
        assert!(
            matches!(&news[..], [News::Answer(asked, Reply::Refused(refusal))] if asked.id == mine && refusal.is_unsupported())
        );
        let plain = desk.ask(Asker::InfoView, "exact hp");
        assert!(matches!(desk.answer(plain, "⊢ p"), Some(News::Answer(..))));
    }

    #[test]
    fn a_conversation_that_is_put_off_is_asked_for_a_few_times() {
        let mut desk = Desk::with_parts();
        desk.sent();
        desk.ask_for(Query::Parts, Asker::InfoView, "exact hp");
        for _ in 1..BEGINNINGS {
            let (connect, _) = desk.last(&desk.sent(), "$/lean/rpc/connect");
            assert_eq!(desk.refuses(connect, -32801), []);
        }
        let (connect, _) = desk.last(&desk.sent(), "$/lean/rpc/connect");
        assert!(matches!(&desk.refuses(connect, -32801)[..], [News::Answer(_, Reply::Refused(_))]));
        assert_eq!(desk.sent(), [Value::Null; 0]);
        // Those that wait when the file is closed can ask again.
        desk.edit("exact hq", "exact hp");
        desk.ask_for(Query::Parts, Asker::Pin, "exact hp");
        desk.session.close(&desk.path);
        assert!(desk.session.news().iter().any(|news| matches!(news, News::Outdated(asked) if asked.by == Asker::Pin)));
    }

    /// The server may still report about the file as it was before it was closed.
    #[test]
    fn a_report_about_an_earlier_opening_is_not_one_about_this_text() {
        let mut desk = Desk::new();
        desk.sent();
        desk.session.close(&desk.path);
        desk.session.open(&desk.path, &desk.text, 1);
        assert_eq!(desk.messages(1, "exact hp", "of the text before"), None);
        assert_eq!(desk.shown(), []);
        let sent = desk.sent();
        let (_, opened) = desk.last(&sent, "textDocument/didOpen");
        assert_eq!(opened["textDocument"]["version"], 2, "the server hears of no version twice");
        assert!(desk.messages(2, "exact hp", "of this one").is_some());
        desk.edit("exact hq", "exact hp");
        let (_, changed) = desk.last(&desk.sent(), "textDocument/didChange");
        assert_eq!(
            (changed["textDocument"]["version"].clone(), desk.session.file(&desk.path).unwrap().version),
            (json!(3), 2)
        );
    }

    #[test]
    fn a_search_belongs_to_no_file_and_outlives_an_edit() {
        let mut desk = Desk::new();
        let first = desk.session.find("pai", Asker::Window);
        let second = desk.session.find("pair", Asker::Window);
        desk.edit("exact hq", "exact hp");
        assert_eq!(desk.replies(first, &json!([])), []);
        assert!(
            matches!(&desk.replies(second, &json!([]))[..], [News::Answer(asked, Reply::Found(_))] if asked.id == second)
        );
    }

    #[test]
    fn an_offered_change_is_made_to_the_text_it_was_offered_for() {
        let mut desk = Desk::new();
        let span = Span { start: Position { line: 2, character: 4 }, end: Position { line: 2, character: 12 } };
        let id = desk.ask_for(Query::Actions(span), Asker::Editor, "exact hp").unwrap();
        let edit = json!({ "documentChanges": [{
            "textDocument": { "uri": uri::path_to_uri(&desk.path), "version": 1 },
            "edits": [{ "range": span, "newText": "assumption" }],
        }] });
        let news = desk.replies(id, &json!([{ "title": "Try this: assumption", "edit": edit }]));
        let [News::Answer(_, Reply::Actions(actions))] = &news[..] else { panic!("{news:?}") };
        let change = actions[0].change.as_ref().unwrap();
        let start = desk.text.find("exact hp").unwrap();
        assert_eq!(desk.session.may_change(change, &desk.path), Ok(vec![(start..start + 8, "assumption".into())]));
        desk.edit("exact hr", "exact hs");
        assert_eq!(desk.session.may_change(change, &desk.path), Err(Refused::Stale));
        desk.session.close(&desk.path);
        desk.session.open(&desk.path, &desk.text, 1);
        assert_eq!(desk.session.may_change(change, &desk.path), Err(Refused::Stale));
    }
}
