//! The conversation with one server: which texts it has, at which revision, what
//! was asked, and which answers still count.
//!
//! It reads the files of a project from the disk by itself, and takes the text of
//! an open file from here only. It numbers its answers and not what
//! they are about, so an answer about a text that has changed since is dropped
//! here. Places are in the protocol's lines and UTF-16 units: only who has the
//! text of a file can say which bytes they are.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Program, is_bibliography};
use crate::changes::Splice;
use crate::lean::frames;
use crate::lean::positions::{self, Lines, Position, Span};
use crate::lean::uri::{path_to_url, same_path, uri_to_path};
use crate::server::{Inbox, Said, Server, hold};

#[derive(Clone, Debug, PartialEq)]
pub enum Query {
    /// What fits at a place.
    Suggestions,
    /// More about a suggestion, by what it came with.
    Details(Value),
    Definition,
    References,
    Hover,
    /// What a file consists of, and which files it reads.
    Symbols,
    Links,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Suggestions(Vec<Suggestion>),
    Details(Option<String>),
    Places(Vec<Place>),
    /// Markdown.
    Hover(Option<String>),
    Symbols(Vec<Symbol>),
    Links(Vec<(Position, PathBuf)>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub label: String,
    /// Such as `Proposition 2 (Closed endpoint)`, or `user-defined`.
    pub detail: String,
    /// What takes the place of `span`.
    pub text: String,
    /// Where the caret goes in that text, if not after it.
    pub caret: Option<usize>,
    pub span: Span,
    /// What to send back for more about it, if there is more.
    pub more: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub file: PathBuf,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// The key of its label, if it has one.
    pub key: Option<String>,
    /// Of the protocol's list.
    pub kind: u8,
    pub span: Span,
    /// Where its name or its label is.
    pub place: Position,
    pub parts: Vec<Symbol>,
}

/// Something wrong in a source, as far as it can be seen without a build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub is_error: bool,
    pub span: Span,
    pub text: String,
}

#[derive(Debug)]
pub enum Incoming {
    /// With the version of the program.
    Ready(String),
    Reply(i64, Option<Reply>),
    Problems(PathBuf, Vec<Problem>),
    Ended(String),
}

impl Said for Incoming {
    fn replaces(&self, earlier: &Self) -> bool {
        matches!((self, earlier), (Self::Problems(path, _), Self::Problems(of, _)) if path == of)
    }

    fn ended(last_words: String) -> Self {
        Self::Ended(last_words)
    }
}

#[derive(Debug, PartialEq)]
pub enum News {
    Ready(String),
    /// Without a reply, the text has changed since or the server refused.
    Answer(i64, Option<Reply>),
    Problems(PathBuf, Vec<Problem>),
    Ended(String),
}

struct File {
    version: i64,
    text: String,
}

/// What a thread has by itself. Nothing here is read by going deep.
const STACK: usize = 2 << 20;

/// What was asked, about which file at which version. A file that is not open
/// has none.
struct Asked {
    file: PathBuf,
    version: Option<i64>,
}

pub struct Session {
    program: Program,
    to: mpsc::Sender<Vec<u8>>,
    expected: Arc<Mutex<HashMap<i64, Query>>>,
    inbox: Inbox<Incoming>,
    server: Option<Server>,
    is_ready: bool,
    waiting: Vec<Value>,
    files: HashMap<PathBuf, File>,
    open: HashMap<i64, Asked>,
    last: i64,
}

const INITIALIZE: i64 = 0;

/// The text as a program gets it. TexLab does not see a command that nothing at all
/// follows, so every text has one more line for it.
fn sent(program: Program, text: &str) -> String {
    match program {
        Program::TexLab => format!("{text}\n"),
        Program::Tinymist => text.to_owned(),
    }
}

impl Session {
    /// Start the program for a project. `wake` is called on another thread
    /// whenever there is news.
    pub fn start(program: Program, path: &Path, root: &Path, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let expected: Arc<Mutex<HashMap<i64, Query>>> = Arc::default();
        let inbox = Inbox::new(wake);
        let asked = expected.clone();
        let (server, to) =
            Server::start(program.command(path, root), inbox.clone(), STACK, move |body| decode(body, &asked))?;
        let mut session = Self::over(program, root, to, expected, inbox);
        session.server = Some(server);
        Ok(session)
    }

    fn over(
        program: Program,
        root: &Path,
        to: mpsc::Sender<Vec<u8>>,
        expected: Arc<Mutex<HashMap<i64, Query>>>,
        inbox: Inbox<Incoming>,
    ) -> Self {
        let session = Self {
            program,
            to,
            expected,
            inbox,
            server: None,
            is_ready: false,
            waiting: Vec::new(),
            files: HashMap::new(),
            open: HashMap::new(),
            last: INITIALIZE,
        };
        let url = path_to_url(root);
        session.write(&json!({
            "jsonrpc": "2.0", "id": INITIALIZE, "method": "initialize",
            "params": {
                "processId": std::process::id(),
                "clientInfo": { "name": "eXposition Native", "version": env!("CARGO_PKG_VERSION") },
                "rootUri": url,
                "workspaceFolders": [{ "uri": url, "name": "project" }],
                "initializationOptions": program.options(),
                "capabilities": {
                    "textDocument": {
                        "definition": { "linkSupport": true },
                        "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                        "hover": { "contentFormat": ["markdown"] },
                        "completion": { "completionItem": { "documentationFormat": ["markdown"] } },
                    },
                },
            },
        }));
        session
    }

    pub fn process(&self) -> u32 {
        self.server.as_ref().map_or(0, Server::id)
    }

    fn write(&self, message: &Value) {
        // A server that is gone says so in its own news.
        let _ = self.to.send(frames::encode(message));
    }

    /// Send now, or once the server is ready, in order.
    fn send(&mut self, message: Value) {
        if self.is_ready { self.write(&message) } else { self.waiting.push(message) }
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    /// The numbers of what is labelled are read from the files LaTeX left in
    /// `numbers`. Without that folder there are none.
    pub fn configure(&mut self, numbers: Option<&Path>) {
        // One that is not there. TexLab looks beside the source otherwise.
        let nowhere = Path::new(if cfg!(windows) { "C:/no numbers/" } else { "/no numbers/" });
        // Without the bar at the end the folder above would be meant.
        let folder = format!("{}/", path_to_url(numbers.unwrap_or(nowhere)).trim_end_matches('/'));
        let build = json!({ "onSave": false, "forwardSearchAfter": false, "auxDirectory": folder });
        let checks = json!({ "onOpenAndSave": false, "onEdit": false });
        self.tell(
            "workspace/didChangeConfiguration",
            json!({ "settings": { "texlab": { "build": build, "chktex": checks } } }),
        );
    }

    // Files

    pub fn has(&self, path: &Path) -> bool {
        self.files.contains_key(path)
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.files.keys().cloned().collect()
    }

    /// See to it that the server has this text for a file. The version grows with
    /// every edit.
    pub fn hold(&mut self, path: &Path, text: &str, version: i64) {
        if self.files.get(path).is_some_and(|file| file.version == version && file.text == text) {
            return;
        }
        if self.has(path) {
            self.close(path);
        }
        let language = match self.program {
            Program::Tinymist => "typst",
            Program::TexLab if is_bibliography(path) => "bibtex",
            Program::TexLab => "latex",
        };
        let sent = sent(self.program, text);
        let document = json!({ "uri": path_to_url(path), "languageId": language, "version": version, "text": sent });
        self.tell("textDocument/didOpen", json!({ "textDocument": document }));
        self.files.insert(path.to_path_buf(), File { version, text: text.to_owned() });
    }

    /// Pass an edit on. `splices` made `after` out of the text so far.
    pub fn change(&mut self, path: &Path, splices: &[Splice], after: &str, version: i64) {
        let Some(file) = self.files.get_mut(path) else { return };
        let changes = positions::content_changes(&sent(self.program, &file.text), &sent(self.program, after), splices);
        file.version = version;
        after.clone_into(&mut file.text);
        let document = json!({ "uri": path_to_url(path), "version": version });
        self.tell("textDocument/didChange", json!({ "textDocument": document, "contentChanges": changes }));
    }

    /// Give a file back to the disk, which is read again.
    pub fn close(&mut self, path: &Path) {
        if self.files.remove(path).is_some() {
            self.tell("textDocument/didClose", json!({ "textDocument": { "uri": path_to_url(path) } }));
            self.written(&[path.to_path_buf()]);
        }
    }

    /// Files changed on disk, or are not there any more.
    pub fn written(&mut self, paths: &[PathBuf]) {
        const CHANGED: u8 = 2;
        const DELETED: u8 = 3;
        let kind = |path: &PathBuf| if path.is_file() { CHANGED } else { DELETED };
        let changes: Vec<Value> =
            paths.iter().map(|path| json!({ "uri": path_to_url(path), "type": kind(path) })).collect();
        self.tell("workspace/didChangeWatchedFiles", json!({ "changes": changes }));
    }

    // Questions

    /// Ask about a file, and about a place in it. `closed` is the text of one
    /// that is not open, in which the place is meant. Returns the number of the
    /// question.
    pub fn ask(&mut self, query: Query, path: &Path, offset: usize, closed: Option<&str>) -> i64 {
        let file = self.files.get(path);
        let text = file.map(|file| file.text.as_str()).or(closed).unwrap_or_default();
        let position = Lines::of(text).position(text.floor_char_boundary(offset));
        let version = file.map(|file| file.version);
        self.last += 1;
        let id = self.last;
        hold(&self.expected).insert(id, query.clone());
        self.open.insert(id, Asked { file: path.to_path_buf(), version });
        let document = json!({ "uri": path_to_url(path) });
        let (method, params) = match query {
            Query::Suggestions => {
                let asked = json!({ "triggerKind": 1 });
                ("textDocument/completion", json!({ "textDocument": document, "position": position, "context": asked }))
            }
            Query::Details(item) => ("completionItem/resolve", item),
            Query::Definition => ("textDocument/definition", json!({ "textDocument": document, "position": position })),
            Query::Hover => ("textDocument/hover", json!({ "textDocument": document, "position": position })),
            Query::References => (
                "textDocument/references",
                json!({
                    "textDocument": document, "position": position,
                    "context": { "includeDeclaration": true },
                }),
            ),
            Query::Symbols => ("textDocument/documentSymbol", json!({ "textDocument": document })),
            Query::Links => ("textDocument/documentLink", json!({ "textDocument": document })),
        };
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    /// Everything that arrived since the last call.
    pub fn news(&mut self) -> Vec<News> {
        self.inbox.take().into_iter().filter_map(|incoming| self.hear(incoming)).collect()
    }

    fn hear(&mut self, incoming: Incoming) -> Option<News> {
        Some(match incoming {
            Incoming::Ready(version) => {
                self.write(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
                self.is_ready = true;
                std::mem::take(&mut self.waiting).iter().for_each(|message| self.write(message));
                News::Ready(version)
            }
            Incoming::Reply(id, reply) => {
                let asked = self.open.remove(&id)?;
                let version = self.files.get(&asked.file).map(|file| file.version);
                News::Answer(id, reply.filter(|_| version == asked.version))
            }
            // They would come without a build, and be about less than one says.
            Incoming::Problems(..) if self.program == Program::Tinymist => return None,
            Incoming::Problems(path, problems) => {
                let path = self.files.keys().find(|open| same_path(open, &path))?.clone();
                News::Problems(path, problems)
            }
            Incoming::Ended(last_words) => News::Ended(last_words),
        })
    }

    /// End the server, and be sure that it is gone.
    pub fn stop(mut self, limit: Duration) {
        if let Some(server) = self.server.take() {
            server.stop(limit);
        }
    }
}

// Reading

fn decode(body: &[u8], expected: &Mutex<HashMap<i64, Query>>) -> serde_json::Result<Option<Incoming>> {
    let envelope: Envelope = serde_json::from_slice(body)?;
    let number = envelope.id.as_ref().and_then(Value::as_i64);
    Ok(match (envelope.method.as_deref(), number) {
        (Some("textDocument/publishDiagnostics"), _) => {
            let published: Published = serde_json::from_value(envelope.params)?;
            let problems = published.diagnostics.into_iter().filter_map(Diagnostic::read).collect();
            uri_to_path(&published.uri).map(|path| Incoming::Problems(path, problems))
        }
        // What it asks itself is answered where it is read.
        (Some(_), _) | (None, None) => None,
        (None, Some(INITIALIZE)) => {
            let version = envelope.result["serverInfo"]["version"].as_str().unwrap_or_default();
            Some(Incoming::Ready(version.to_owned()))
        }
        (None, Some(id)) => {
            let Some(query) = hold(expected).remove(&id) else { return Ok(None) };
            let reply = if envelope.error.is_some() { None } else { Some(answer(&query, envelope.result)?) };
            Some(Incoming::Reply(id, reply))
        }
    })
}

fn answer(query: &Query, result: Value) -> serde_json::Result<Reply> {
    Ok(match query {
        Query::Suggestions => {
            let list = serde_json::from_value::<Option<List>>(result)?;
            let items = match list {
                Some(List::Whole(items) | List::Part { items }) => items,
                None => Vec::new(),
            };
            Reply::Suggestions(items.into_iter().filter_map(suggestion).collect())
        }
        Query::Details(_) => Reply::Details(markdown(&result["documentation"])),
        Query::Definition => {
            let links = serde_json::from_value::<Option<Vec<Link>>>(result)?.unwrap_or_default();
            let place =
                |link: Link| Some(Place { file: uri_to_path(&link.target_uri)?, span: link.target_selection_range });
            Reply::Places(links.into_iter().filter_map(place).collect())
        }
        Query::References => {
            let found = serde_json::from_value::<Option<Vec<Location>>>(result)?.unwrap_or_default();
            let place = |found: Location| Some(Place { file: uri_to_path(&found.uri)?, span: found.range });
            Reply::Places(found.into_iter().filter_map(place).collect())
        }
        Query::Hover => {
            let said = markdown(&result["contents"]).map(|said| in_short(&said));
            Reply::Hover(said.filter(|said| !said.is_empty()))
        }
        Query::Symbols => {
            let symbols = serde_json::from_value::<Option<Vec<DocumentSymbol>>>(result)?.unwrap_or_default();
            Reply::Symbols(symbols.into_iter().map(DocumentSymbol::read).collect())
        }
        Query::Links => {
            let links = serde_json::from_value::<Option<Vec<DocumentLink>>>(result)?.unwrap_or_default();
            let read = |link: DocumentLink| Some((link.range.start, uri_to_path(&link.target?)?));
            Reply::Links(links.into_iter().filter_map(read).collect())
        }
    })
}

fn markdown(contents: &Value) -> Option<String> {
    let text = contents.as_str().or_else(|| contents["value"].as_str())?.trim();
    // Pictures of symbols come as text of their own.
    (!text.is_empty() && !text.contains("data:image")).then(|| upright(&unlinked(text)))
}

/// The same text with what its links are called, and not where they lead.
fn unlinked(text: &str) -> String {
    let (mut kept, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(middle) = rest.find("](http") {
        let (Some(open), Some(length)) = (rest[..middle].rfind('['), rest[middle..].find(')')) else { break };
        kept.push_str(&rest[..open]);
        kept.push_str(&rest[open + 1..middle]);
        rest = &rest[middle + length + 1..];
    }
    kept + rest
}

/// What Tinymist says of a name, up to where its manual goes into details.
fn in_short(said: &str) -> String {
    const VALUES: &str = "### Sampled Values";
    let (mut kept, mut is_code) = (Vec::new(), false);
    for line in said.lines() {
        if line.starts_with("```") {
            is_code = !is_code;
        } else if line == VALUES {
            continue;
        } else if !is_code && line.starts_with('#') {
            break;
        }
        kept.push(line);
    }
    let kept = kept.join("\n");
    let kept = kept.trim_end();
    kept.strip_suffix("---").unwrap_or(kept).trim_end().to_owned()
}

/// A text with places to fill in, such as `image(${1:})`: what it is without them,
/// and where the first one is.
fn filled_in(snippet: &str) -> (String, Option<usize>) {
    let (mut text, mut caret, mut rest) = (String::with_capacity(snippet.len()), None, snippet);
    while let Some(open) = rest.find("${") {
        let Some(length) = rest[open..].find('}') else { break };
        text.push_str(&rest[..open]);
        caret.get_or_insert(text.len());
        let inside = &rest[open + 2..open + length];
        text.push_str(inside.split_once(':').map_or("", |(_, usual)| usual));
        rest = &rest[open + length + 1..];
    }
    text.push_str(rest);
    let caret = caret.filter(|caret| *caret < text.len());
    (text, caret)
}

/// The same text without the stars around the name of a journal. The one in
/// "C*-algebras" stays.
fn upright(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let (mut before, mut is_inside) = (None, false);
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        let after = rest.peek().copied();
        let is_mark = c == '*' && before != Some('*') && after != Some('*');
        let opens =
            !is_inside && before.is_none_or(|c| !c.is_alphanumeric()) && after.is_some_and(char::is_alphanumeric);
        let closes = is_inside && after.is_none_or(|c| c.is_whitespace() || ".,;:)".contains(c));
        if is_mark && (opens || closes) {
            is_inside = opens;
        } else {
            kept.push(c);
        }
        before = Some(c);
    }
    // One without its other half is a star.
    if is_inside { text.to_owned() } else { kept }
}

fn suggestion(mut item: Value) -> Option<Suggestion> {
    const SNIPPET: u64 = 2;
    let edit = &item["textEdit"];
    let text = edit["newText"].as_str()?.to_owned();
    let is_snippet = item["insertTextFormat"].as_u64() == Some(SNIPPET);
    let (text, caret) = if is_snippet { filled_in(&text) } else { (text, None) };
    let span: Span = serde_json::from_value(edit["range"].clone()).ok()?;
    let mut label = item["label"].as_str()?.to_owned();
    // What Tinymist calls `figure.paren` is a call with its brackets.
    for (name, brackets) in [(".paren", "()"), (".bracket", "[]")] {
        if let Some(called) = label.strip_suffix(name).filter(|_| is_snippet) {
            label = format!("{called}{brackets}");
        }
    }
    // An entry of a bibliography says who wrote what in what it is found by.
    let is_citation = !item["data"]["citation"].is_null();
    let found_by = item["filterText"].as_str().unwrap_or_default().trim_start_matches(label.as_str()).trim();
    let entry = found_by.split_once(' ').filter(|(kind, _)| kind.starts_with('@')).map_or(found_by, |(_, rest)| rest);
    let short = item["labelDetails"]["description"].as_str().or_else(|| item["detail"].as_str()).unwrap_or_default();
    let detail = if is_citation { entry } else { short.lines().next().unwrap_or_default() }.to_owned();
    if let Some(item) = item.as_object_mut() {
        item.remove("documentation");
    }
    Some(Suggestion { label, detail, text, caret, span, more: is_citation.then_some(item) })
}

#[derive(Deserialize)]
struct Envelope {
    id: Option<Value>,
    method: Option<String>,
    #[serde(default)]
    params: Value,
    #[serde(default)]
    result: Value,
    error: Option<Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum List {
    Whole(Vec<Value>),
    Part { items: Vec<Value> },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Link {
    target_uri: String,
    target_selection_range: Span,
}

#[derive(Deserialize)]
struct Location {
    uri: String,
    range: Span,
}

#[derive(Deserialize)]
struct DocumentLink {
    range: Span,
    target: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocumentSymbol {
    name: String,
    detail: Option<String>,
    kind: u8,
    range: Span,
    selection_range: Span,
    #[serde(default)]
    children: Option<Vec<DocumentSymbol>>,
}

impl DocumentSymbol {
    fn read(self) -> Symbol {
        // The number of an item is that of its page if LaTeX wrote it with a
        // command in it, as it does for (i). That cannot be told from here.
        let is_item = self.kind == ITEM;
        Symbol {
            name: if is_item { ITEM_NAME.into() } else { self.name },
            key: self.detail.filter(|key| !key.is_empty()),
            kind: self.kind,
            span: self.range,
            place: self.selection_range.start,
            parts: self.children.unwrap_or_default().into_iter().map(Self::read).collect(),
        }
    }
}

/// An item of a list, in the protocol's list.
const ITEM: u8 = 22;
/// What every item is called.
pub const ITEM_NAME: &str = "Item";

#[derive(Deserialize)]
struct Published {
    uri: String,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Deserialize)]
struct Diagnostic {
    severity: Option<u8>,
    range: Span,
    message: String,
}

impl Diagnostic {
    /// What nobody uses yet is no problem in a text that is being written.
    fn read(self) -> Option<Problem> {
        const ERROR: u8 = 1;
        const WARNING: u8 = 2;
        let severity = self.severity.unwrap_or(ERROR);
        (severity <= WARNING).then(|| Problem {
            is_error: severity == ERROR,
            span: self.range,
            text: self.message.trim().to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> (Session, mpsc::Receiver<Vec<u8>>) {
        session_with(Program::TexLab)
    }

    fn session_with(program: Program) -> (Session, mpsc::Receiver<Vec<u8>>) {
        let (to, sent) = mpsc::channel();
        let mut session = Session::over(program, Path::new(ROOT), to, Arc::default(), Inbox::new(|| {}));
        session.hear(Incoming::Ready("5".into()));
        (session, sent)
    }

    const ROOT: &str = if cfg!(windows) { r"C:\A (b)" } else { "/A (b)" };

    fn messages(sent: &mpsc::Receiver<Vec<u8>>) -> Vec<Value> {
        let read = |frame: Vec<u8>| {
            let text = String::from_utf8(frame).unwrap();
            serde_json::from_str(text.split_once("\r\n\r\n").unwrap().1).unwrap()
        };
        sent.try_iter().map(read).collect()
    }

    fn reply(query: &Query, result: &str) -> Reply {
        answer(query, serde_json::from_str(result).unwrap()).unwrap()
    }

    #[test]
    fn an_answer_about_an_older_text_is_no_answer() {
        let (mut session, _sent) = session();
        let path = Path::new(ROOT).join("a.tex");
        session.hold(&path, "\\ref{", 3);
        let id = session.ask(Query::Suggestions, &path, 5, None);
        let found = Reply::Suggestions(Vec::new());
        assert_eq!(session.hear(Incoming::Reply(id, Some(found.clone()))), Some(News::Answer(id, Some(found.clone()))));
        let id = session.ask(Query::Suggestions, &path, 5, None);
        session.change(&path, &[Splice::new(5..5, 1)], "\\ref{p", 4);
        assert_eq!(session.hear(Incoming::Reply(id, Some(found.clone()))), Some(News::Answer(id, None)));
        let id = session.ask(Query::Symbols, &path, 0, None);
        session.close(&path);
        assert_eq!(session.hear(Incoming::Reply(id, Some(found.clone()))), Some(News::Answer(id, None)));
        // Nothing here was asked under this number.
        assert_eq!(session.hear(Incoming::Reply(99, Some(found))), None);
    }

    #[test]
    fn every_text_goes_over_with_a_line_after_its_last() {
        let (mut session, sent) = session();
        let path = Path::new(ROOT).join("a.tex");
        session.hold(&path, "𝕏 \\re", 0);
        session.change(&path, &[Splice::new(8..8, 1)], "𝕏 \\ref", 1);
        session.hold(&path, "𝕏 \\ref", 1);
        let messages = messages(&sent);
        let (opened, changed) = (&messages[messages.len() - 2], &messages[messages.len() - 1]);
        assert_eq!(opened["params"]["textDocument"]["text"], "𝕏 \\re\n");
        assert!(opened["params"]["textDocument"]["uri"].as_str().unwrap().ends_with("/A%20(b)/a.tex"));
        let change = &changed["params"]["contentChanges"][0];
        assert_eq!((change["text"].as_str(), change["range"]["start"]["character"].as_i64()), (Some("f"), Some(6)));
    }

    #[test]
    fn a_place_in_a_file_that_is_not_open_is_that_of_its_text() {
        let (mut session, sent) = session();
        let (path, text) = (Path::new(ROOT).join("b.tex"), "One.\r\n𝕏 é \\label{a}\r\n");
        session.ask(Query::References, &path, text.find("a}").unwrap(), Some(text));
        let asked = messages(&sent).pop().unwrap();
        assert_eq!(asked["params"]["position"], json!({ "line": 1, "character": 12 }));
    }

    #[test]
    fn suggestions_come_with_what_they_replace() {
        let list = r#"{"isIncomplete": false, "items": [
            {"label": "prop:closed", "detail": "Proposition 2 (Closed endpoint)", "documentation": "x",
             "textEdit": {"newText": "prop:closed", "range": {"start": {"line": 1, "character": 5}, "end": {"line": 1, "character": 10}}}},
            {"label": "rudin1976", "filterText": "rudin1976 @book Rudin, Walter Principles 1976", "data": {"citation": {"key": "rudin1976"}},
             "textEdit": {"newText": "rudin1976", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}}},
            {"label": "no edit"}
        ]}"#;
        let Reply::Suggestions(found) = reply(&Query::Suggestions, list) else { panic!() };
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].text.as_str(), found[0].span.start.character), ("prop:closed", 5));
        assert_eq!(found[0].more, None);
        assert_eq!(found[1].detail, "Rudin, Walter Principles 1976");
        assert!(found[1].more.as_ref().unwrap()["data"]["citation"]["key"] == "rudin1976");
        assert_eq!(reply(&Query::Suggestions, "null"), Reply::Suggestions(Vec::new()));
    }

    #[test]
    fn what_is_to_be_filled_in_is_where_the_caret_goes() {
        assert_eq!(filled_in("image(${1:})"), ("image()".into(), Some(6)));
        assert_eq!(filled_in("func()${1:}"), ("func()".into(), None));
        assert_eq!(filled_in("(${1:1, 2, 3})"), ("(1, 2, 3)".into(), Some(1)));
        assert_eq!(filled_in("alpha"), ("alpha".into(), None));
    }

    #[test]
    fn tinymist_says_nothing_of_problems() {
        let (mut session, sent) = session_with(Program::Tinymist);
        let path = Path::new(ROOT).join("a.typ");
        session.hold(&path, "= A", 3);
        let asked = r#"{"jsonrpc": "2.0", "id": "x", "method": "workspace/configuration", "params": {}}"#;
        assert!(decode(asked.as_bytes(), &Mutex::default()).unwrap().is_none());
        assert_eq!(session.hear(Incoming::Problems(path, Vec::new())), None);
        let messages = messages(&sent);
        let document = &messages.last().unwrap()["params"]["textDocument"];
        assert_eq!((document["languageId"].as_str(), document["text"].as_str()), (Some("typst"), Some("= A")));
        assert_eq!(messages[0]["params"]["initializationOptions"]["syntaxOnly"], "enable");
    }

    #[test]
    fn a_manual_is_told_in_short() {
        let said = "```typc\nlet f(a: any) = block;\n```\n\n---\n\nWith a [name](https://typst.app/x).\n\n# Positional Parameters\n\n## a";
        assert_eq!(in_short(&unlinked(said)), "```typc\nlet f(a: any) = block;\n```\n\n---\n\nWith a name.");
        assert_eq!(in_short("### Sampled Values\n```typc\n1\n```\n\n---\n"), "```typc\n1\n```");
    }

    #[test]
    fn an_item_has_no_number_of_which_nobody_can_be_sure() {
        let symbol = |name: &str, kind: u8| {
            let range = r#"{"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}"#;
            let rest = format!(r#""detail": "a", "kind": {kind}, "range": {range}, "selectionRange": {range}"#);
            let Reply::Symbols(found) = reply(&Query::Symbols, &format!(r#"[{{"name": "{name}", {rest}}}]"#)) else {
                panic!()
            };
            found[0].name.clone()
        };
        assert_eq!((symbol("1", ITEM), symbol("Theorem 1", 13)), (ITEM_NAME.into(), "Theorem 1".into()));
    }

    #[test]
    fn a_picture_is_no_explanation() {
        assert_eq!(reply(&Query::Hover, "null"), Reply::Hover(None));
        assert_eq!(
            reply(&Query::Hover, r#"{"contents": {"kind": "markdown", "value": "![](data:image/png;base64,A)"}}"#),
            Reply::Hover(None)
        );
        assert_eq!(
            reply(&Query::Hover, r#"{"contents": {"kind": "markdown", "value": "Equation (1)\n"}}"#),
            Reply::Hover(Some("Equation (1)".into()))
        );
    }

    #[test]
    fn a_reference_has_no_marks_around_its_journal() {
        let said = "A. Connes: \"On C*-algebras\". *Journal of C*-algebras* (1994).";
        assert_eq!(upright(said), "A. Connes: \"On C*-algebras\". Journal of C*-algebras (1994).");
        for as_it_is in ["Let $a * b$ and $a^*$.", "The *-product", "**Bold** words", "`x`"] {
            assert_eq!(upright(as_it_is), as_it_is);
        }
    }

    #[test]
    fn what_is_not_used_yet_is_no_problem() {
        let body = r#"{"method": "textDocument/publishDiagnostics", "params": {"uri": "file:///C:/a.tex", "diagnostics": [
            {"severity": 4, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}, "message": "Unused label"},
            {"severity": 1, "range": {"start": {"line": 2, "character": 0}, "end": {"line": 2, "character": 1}}, "message": "Undefined reference"}
        ]}}"#;
        let Some(Incoming::Problems(_, problems)) = decode(body.as_bytes(), &Mutex::default()).unwrap() else {
            panic!()
        };
        assert_eq!(problems.len(), 1);
        assert!(problems[0].is_error && problems[0].span.start.line == 2);
    }
}
