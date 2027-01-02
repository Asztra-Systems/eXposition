//! What a request of Lemma's about a project means.
//!
//! Lemma knows documents by names that were given out for one project, and states of
//! them by revisions. The text is always the one that the researcher has before them:
//! an open file is asked through its [`Owner`], and only one that nobody has open is
//! read from the disk. Nothing in here writes. What a request would change is worked
//! out to the last byte, or refused, and the window does it then.
//!
//! Every text that was given out is kept for a while. An edit names the revision that
//! it was made for, and what it replaces has to be there exactly once in that text. It
//! is followed from there to where it is now, through edits that left it alone. If that
//! cannot be done, the edit is refused. Nothing is ever looked for in a newer text.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::receipts::{Answer, Code, Expected, Group, Selection, fresh};
use crate::arrange::{self, Project};
use crate::changes::{ChangeLog, Overlap, Splice};
use crate::files::{self, ContentHash};
use crate::passage::{floor_boundary, line_of};
use crate::project::{self, Entry, Kind};
use crate::research::bib::Bib;
use crate::state::{Lock, PaperId, State};
use crate::unsaved;

/// The most of a text that goes out at once, as the protocol has it.
pub const PIECE: usize = 32 * 1024;
/// A result may be 128 KiB as JSON. Nothing here comes near it.
const LARGEST_RESULT: usize = 120 * 1024;

/// Leave out the last entries of these lists until the rest is a result that Lemma takes,
/// and say that there is more.
pub fn shortened(mut result: Value, lists: &[&str]) -> Value {
    let mut size = result.to_string().len();
    while size > LARGEST_RESULT {
        let length = |name: &&&str| {
            result[**name].as_array().filter(|all| !all.is_empty()).map(|_| result[**name].to_string().len())
        };
        let Some(longest) = lists.iter().filter(|name| length(name).is_some()).max_by_key(length) else { break };
        let last = result[*longest].as_array_mut().and_then(Vec::pop);
        size -= last.map_or(0, |last| last.to_string().len());
        result["more"] = true.into();
    }
    result
}
const MOST_LISTED: usize = 200;
const MOST_CHANGES: usize = 200;
const MOST_EDITS: usize = 32;
/// No source that a person writes is as large as this.
const LARGEST: u64 = 16 << 20;
/// How much of what was given out is remembered.
const MOST_SEEN: usize = 400;
const MOST_SEEN_BYTES: usize = 64 << 20;
/// How many files of a project are looked through for what Lean reads.
const MOST_WALKED: usize = 100_000;

/// Who has the files open. This is the window.
pub trait Owner {
    fn held(&self, path: &Path) -> Held;
    /// Show the edits of an open file since it was opened.
    fn with_log(&self, path: &Path, look: &mut dyn FnMut(&ChangeLog));
    /// The file that the researcher has in front of them, and the main document.
    fn active(&self) -> Option<PathBuf>;
    fn main(&self) -> Option<PathBuf>;
    /// What Lean calls its work on a file now, if it does any.
    fn lean_session(&self, _path: &Path) -> Option<String> {
        None
    }
}

pub enum Held {
    /// Not open in this window.
    Closed,
    Live(Live),
    /// It is open and nobody can say which text counts, for example because it changed
    /// on disk as well. The disk does not get to stand in for it.
    Unsure,
}

pub struct Live {
    /// Names the open document. Opened again, it is another one.
    pub document: String,
    pub revision: u64,
    pub text: Arc<str>,
    /// What the file was when it was opened, as revision 0.
    pub opened: ContentHash,
    pub line_ending: &'static str,
    /// Whether it can be written from here.
    pub is_writable: bool,
}

/// A request as Lemma sends it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Request {
    pub run: String,
    pub operation: String,
    pub tool: String,
    pub project: String,
    #[serde(default)]
    pub arguments: Value,
    #[serde(default)]
    pub most_bytes: Option<usize>,
    #[serde(default)]
    pub approval: Option<String>,
    #[serde(default)]
    pub group: Group,
    #[serde(default)]
    pub selection: Option<String>,
    #[serde(default)]
    pub figure: Option<Figure>,
}

/// A picture that one of Lemma's programs has left.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Figure {
    pub item: String,
    pub sha256: String,
    pub bytes: u64,
    #[serde(default)]
    pub name: String,
}

impl Request {
    /// Whether it changes something. Then its name is one for good.
    pub fn is_change(&self) -> bool {
        is_change(&self.tool)
    }

    fn text(&self, name: &str) -> Option<&str> {
        self.arguments.get(name)?.as_str()
    }

    fn start(&self) -> usize {
        self.arguments.get("start").and_then(Value::as_u64).unwrap_or(0) as usize
    }
}

pub fn is_change(tool: &str) -> bool {
    matches!(
        tool,
        "edit_document" | "create_document" | "move_document" | "delete_document" | "insert_figure" | "edit_notebook"
    )
}

/// What is to be done about a request.
#[derive(Debug, PartialEq)]
pub enum Step {
    Answer(Answer),
    /// Read the folder on another thread, then call [`Desk::listed`].
    List,
    /// The file has to be open first. Then the request is looked at again.
    Open(PathBuf),
    Edit(Edit),
    Create {
        path: PathBuf,
        text: String,
        answer: Answer,
    },
    Move {
        document: String,
        from: PathBuf,
        to: PathBuf,
        answer: Answer,
    },
    Delete {
        document: String,
        path: PathBuf,
        hash: ContentHash,
    },
    Figure {
        picture: PathBuf,
        figure: Figure,
        edit: Edit,
    },
    Build {
        document: String,
        path: PathBuf,
    },
    ReadBuild {
        document: String,
        path: PathBuf,
    },
    Lean {
        document: String,
        path: PathBuf,
        offset: usize,
    },
    Artifact {
        name: String,
        start: usize,
        most: usize,
    },
}

/// An edit that fits the text as it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub path: PathBuf,
    /// As it was named in the request.
    pub document: String,
    pub revision: String,
    /// Where each part is now, what stands there, and what comes there, in the order
    /// of the request.
    pub parts: Vec<Part>,
    pub answer: Answer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub range: Range<usize>,
    pub old: String,
    pub new: String,
    /// Where the new text is once all parts are in.
    pub after: Range<usize>,
}

/// A text that was given out.
struct Seen {
    revision: String,
    path: PathBuf,
    text: Arc<str>,
}

/// What a revision names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    Live { session: usize, revision: u64 },
    Closed { number: usize },
}

/// A file that nobody has open, as it was read last.
struct Closed {
    path: PathBuf,
    hash: ContentHash,
    /// When it was written. Written again with the same text, it is another state.
    written: Option<std::time::SystemTime>,
}

/// A text with everything that is said about it.
struct Text {
    document: String,
    path: PathBuf,
    revision: String,
    of: Of,
    text: Arc<str>,
}

/// The documents of one project, as Lemma is shown them by one window.
pub struct Desk {
    state: Arc<State>,
    /// The name of the project.
    pub project: String,
    pub root: PathBuf,
    /// In every revision, so that none of an earlier window or of one from before a
    /// restored version is taken for one of these.
    salt: String,
    /// The open documents, by their numbers in revisions.
    sessions: Vec<String>,
    closed: Vec<Closed>,
    seen: VecDeque<Seen>,
    /// Which edits of an open document are whose.
    own: HashMap<usize, Vec<(u64, String)>>,
    /// The names of files that Lean may read besides its own, in small letters. `None`
    /// before anybody has looked.
    lean_reads: Option<HashSet<String>>,
}

impl Desk {
    pub fn new(state: Arc<State>, root: &Path) -> Result<Self, crate::state::StateError> {
        Ok(Self {
            project: state.project_name(root)?,
            state,
            root: root.to_path_buf(),
            salt: salt(),
            sessions: Vec::new(),
            closed: Vec::new(),
            seen: VecDeque::new(),
            own: HashMap::new(),
            lean_reads: None,
        })
    }

    /// Nothing that was said before counts any more. Whatever Lemma relies on, it has to
    /// read again.
    pub fn forget(&mut self) {
        self.salt = salt();
        self.sessions.clear();
        self.closed.clear();
        self.seen.clear();
        self.own.clear();
    }

    // Names

    fn relative(&self, path: &Path) -> Option<String> {
        project::is_within(&self.root, path).then(|| project::relative(&self.root, path))
    }

    /// The name of a file for Lemma, if it is one that Lemma may see.
    pub fn document(&self, path: &Path) -> Option<String> {
        let name = self.relative(path)?;
        let is_hidden = name.split('/').any(|part| part.starts_with('.')) || project::is_hidden(&name);
        if is_hidden || name.len() > 400 || self.word(path).is_none() {
            return None;
        }
        self.state.document_name(&self.project, &name).ok()
    }

    /// What kind of document a file is, in a word. `None` for what is not shown.
    fn word(&self, path: &Path) -> Option<&'static str> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        if matches!(name.as_str(), "lean-toolchain" | "lake-manifest.json") || name.starts_with("lakefile.") {
            return Some("lean-setup");
        }
        if self.lean_reads.as_ref().is_some_and(|read| read.contains(&name)) {
            return Some("lean-input");
        }
        Some(match Kind::of(path) {
            Kind::Tex => "tex",
            Kind::Typst => "typst",
            Kind::Lean => "lean",
            Kind::Text if name.ends_with(".bib") => "bibliography",
            Kind::Text if name.ends_with(".md") => "markdown",
            Kind::Text => "text",
            _ => return None,
        })
    }

    fn path(&self, document: &str) -> Result<PathBuf, Code> {
        let name = self.state.document_path(&self.project, document).map_err(|_| Code::Unavailable)?;
        let path = self.root.join(name.ok_or(Code::NotFound)?);
        // Only a file that exists can be the wrong one.
        match (Project { root: &self.root }).check_plain(&path) {
            Ok(()) => Ok(path),
            Err(arrange::ArrangeError::Gone(_)) => Err(Code::NotFound),
            Err(_) => Err(Code::NotAllowed),
        }
    }

    fn session(&mut self, document: &str) -> usize {
        match self.sessions.iter().position(|known| known == document) {
            Some(number) => number,
            None => {
                self.sessions.push(document.to_owned());
                self.sessions.len() - 1
            }
        }
    }

    fn revision(&self, of: Of) -> String {
        match of {
            Of::Live { session, revision } => format!("{}o{session}.{revision}", self.salt),
            Of::Closed { number } => format!("{}c{number}", self.salt),
        }
    }

    /// What a revision of this desk names. `None` for that of another one.
    fn read_revision(&self, revision: &str) -> Option<Of> {
        let rest = revision.strip_prefix(&self.salt)?;
        if let Some(number) = rest.strip_prefix('c') {
            return number.parse().ok().map(|number| Of::Closed { number });
        }
        let (session, revision) = rest.strip_prefix('o')?.split_once('.')?;
        Some(Of::Live { session: session.parse().ok()?, revision: revision.parse().ok()? })
    }

    // Texts

    /// The text of a document as it is now.
    fn now(&mut self, owner: &dyn Owner, document: &str) -> Result<Text, Code> {
        let path = self.path(document)?;
        match owner.held(&path) {
            Held::Unsure => Err(Code::Unavailable),
            Held::Live(live) => {
                let of = Of::Live { session: self.session(&live.document), revision: live.revision };
                let revision = self.revision(of);
                self.remember(&revision, &path, &live.text);
                Ok(Text { document: document.to_owned(), path, revision, of, text: live.text })
            }
            Held::Closed => {
                let id = PaperId::of(&path);
                // Another window may have more in it than the disk.
                let lock = self.state.paper_lock(&id);
                if lock.exists() && !matches!(Lock::try_take(&lock), Ok(Some(_))) {
                    return Err(Code::Unavailable);
                }
                // So may a window that is gone. The researcher has yet to say what becomes of that.
                if unsaved::find(&self.state, &id).is_some() {
                    return Err(Code::Unavailable);
                }
                let data = fs::metadata(&path).map_err(|_| Code::NotFound)?;
                if data.len() > LARGEST {
                    return Err(Code::TooLarge);
                }
                let file = files::load(&path).map_err(|_| Code::Unsupported)?;
                let (hash, written) = (file.hash, data.modified().ok());
                let is_known = |known: &Closed| known.path == path && known.hash == hash && known.written == written;
                let number = self.closed.iter().rposition(is_known).unwrap_or_else(|| {
                    self.closed.push(Closed { path: path.clone(), hash, written });
                    self.closed.len() - 1
                });
                let of = Of::Closed { number };
                let revision = self.revision(of);
                let text: Arc<str> = Arc::from(file.text);
                self.remember(&revision, &path, &text);
                Ok(Text { document: document.to_owned(), path, revision, of, text })
            }
        }
    }

    fn remember(&mut self, revision: &str, path: &Path, text: &Arc<str>) {
        if self.seen.iter().any(|seen| seen.revision == revision) {
            return;
        }
        self.seen.push_back(Seen { revision: revision.to_owned(), path: path.to_path_buf(), text: text.clone() });
        let mut bytes: usize = self.seen.iter().map(|seen| seen.text.len()).sum();
        while self.seen.len() > MOST_SEEN || bytes > MOST_SEEN_BYTES && self.seen.len() > 1 {
            bytes -= self.seen.pop_front().map_or(0, |seen| seen.text.len());
        }
    }

    /// The revision of the log of an open file that a name stands for. A text that was
    /// read from the disk right before the file was opened is its first one.
    fn in_log(&self, of: Of, now: Of, opened: Option<ContentHash>) -> Option<u64> {
        match (of, now) {
            (Of::Live { session, revision }, Of::Live { session: open, revision: last }) => {
                (session == open && revision <= last).then_some(revision)
            }
            (Of::Closed { number }, Of::Live { .. }) => {
                (self.closed.get(number).map(|closed| closed.hash) == opened && opened.is_some()).then_some(0)
            }
            _ => None,
        }
    }

    fn opened(&self, owner: &dyn Owner, path: &Path) -> Option<ContentHash> {
        match owner.held(path) {
            Held::Live(live) => Some(live.opened),
            _ => None,
        }
    }

    /// An edit of a run was made, and the document has this revision since.
    pub fn note_own(&mut self, document: &str, revision: u64, run: &str) {
        let session = self.session(document);
        self.own.entry(session).or_default().push((revision, run.to_owned()));
    }

    /// What a document is called now, to compare with later.
    pub fn expected(&mut self, owner: &dyn Owner, path: &Path) -> Option<Expected> {
        let document = self.document(path)?;
        let revision = self.now(owner, &document).ok()?.revision;
        Some(Expected { document, revision })
    }

    /// Note what is selected now, under a name of its own. An empty range is the caret.
    pub fn select(&mut self, owner: &dyn Owner, path: &Path, range: Range<usize>) -> Option<Selection> {
        let document = self.document(path)?;
        let text = self.now(owner, &document).ok()?;
        let start = floor_boundary(&text.text, range.start);
        let end = floor_boundary(&text.text, range.end).max(start);
        let selection = Selection {
            name: fresh("s"),
            project: self.project.clone(),
            kind: self.word(path)?.to_owned(),
            document,
            revision: text.revision,
            start,
            end,
            line: line_of(&text.text, start),
            total: text.text.len(),
            text: text.text[start..end].to_owned(),
        };
        self.state.keep_selection(&selection).ok()?;
        Some(selection)
    }

    /// Where something that was selected is now, with whatever was written into it since.
    pub fn follow(&mut self, owner: &dyn Owner, selection: &Selection) -> Option<Range<usize>> {
        let now = self.now(owner, &selection.document).ok()?;
        if now.revision == selection.revision {
            return Some(selection.start..selection.end);
        }
        let opened = self.opened(owner, &now.path);
        let from = self.in_log(self.read_revision(&selection.revision)?, now.of, opened)?;
        let mut found = None;
        owner.with_log(&now.path, &mut |log| {
            let at = |offset| log.translate_offset(offset, from, log.revision());
            found = Some(at(selection.start)..at(selection.end).max(at(selection.start)));
        });
        found
    }

    /// What an open document was called at a revision that the window counts.
    pub fn revision_of(&mut self, owner: &dyn Owner, path: &Path, revision: u64) -> Option<String> {
        let Held::Live(live) = owner.held(path) else { return None };
        let session = self.session(&live.document);
        (revision <= live.revision).then(|| self.revision(Of::Live { session, revision }))
    }

    /// Where a document is that was given out.
    pub fn path_of(&self, document: &str) -> Option<PathBuf> {
        self.path(document).ok()
    }

    // Requests

    /// What is to be done about a request. The caller has looked whether the run may
    /// have it at all, and answers a name that it knows from its receipt.
    pub fn ask(&mut self, owner: &dyn Owner, request: &Request) -> Step {
        if request.project != self.project {
            return Step::Answer(Answer::refused(Code::NotAllowed));
        }
        // A file that Lean has just begun to read counts from the next change on.
        if request.is_change() || self.lean_reads.is_none() {
            let found = project::walk(&self.root, MOST_WALKED, || false);
            self.look_at_lean(owner, &found);
        }
        self.work_out(owner, request).unwrap_or_else(|code| Step::Answer(Answer::refused(code)))
    }

    fn work_out(&mut self, owner: &dyn Owner, request: &Request) -> Result<Step, Code> {
        let named = request.text("document").unwrap_or_default();
        let most = request.most_bytes.unwrap_or(PIECE).min(PIECE);
        Ok(match request.tool.as_str() {
            "list_documents" => Step::List,
            "read_document" => {
                let text = self.now(owner, named)?;
                Step::Answer(Answer::completed(self.piece(&text, request.start(), most)?))
            }
            "read_selection" => Step::Answer(self.selected(owner, request, most)?),
            "read_changes" => Step::Answer(self.changes(owner, request)?),
            "edit_document" => match self.edit(owner, request)? {
                Ok(edit) => Step::Edit(edit),
                Err(step) => step,
            },
            "insert_figure" => self.figure(owner, request)?,
            "create_document" => self.create(request)?,
            "move_document" => self.relocate(owner, request)?,
            "delete_document" => {
                let text = self.unchanged(owner, request)?;
                if owner.main().is_some_and(|main| PaperId::of(&main) == PaperId::of(&text.path)) {
                    return Err(Code::NotAllowed);
                }
                let hash = fs::read(&text.path).map(|bytes| ContentHash::of(&bytes)).map_err(|_| Code::Unavailable)?;
                Step::Delete { document: text.document, path: text.path, hash }
            }
            "build_document" => Step::Build { document: named.to_owned(), path: self.manuscript(named)? },
            "read_build" => Step::ReadBuild { document: named.to_owned(), path: self.manuscript(named)? },
            "read_lean" => {
                let text = self.now(owner, named)?;
                if Kind::of(&text.path) != Kind::Lean {
                    return Err(Code::Unsupported);
                }
                if request.text("revision") != Some(&text.revision) {
                    return Err(Code::Outdated);
                }
                let offset = request.start();
                if !text.text.is_char_boundary(offset) {
                    return Err(Code::Invalid);
                }
                Step::Lean { document: text.document, path: text.path, offset }
            }
            "read_artifact" => {
                let name = request.text("artifact").ok_or(Code::Invalid)?.to_owned();
                Step::Artifact { name, start: request.start(), most }
            }
            _ => return Err(Code::Unsupported),
        })
    }

    fn manuscript(&self, document: &str) -> Result<PathBuf, Code> {
        let path = self.path(document)?;
        if Kind::of(&path).is_manuscript() { Ok(path) } else { Err(Code::Unsupported) }
    }

    /// Answer `list_documents` with what was found in the folder: what the researcher
    /// has before them first, then the main document, then the rest.
    pub fn listed(&mut self, owner: &dyn Owner, request: &Request, mut entries: Vec<Entry>) -> Answer {
        let is = |one: &Option<PathBuf>, path: &Path| {
            one.as_ref().is_some_and(|one| one == path || PaperId::of(one) == PaperId::of(path))
        };
        let (active, main) = (owner.active(), owner.main());
        self.look_at_lean(owner, &entries);
        entries.retain(|entry| self.word(&entry.path).is_some());
        entries.sort_by_key(|entry| (!is(&active, &entry.path), !is(&main, &entry.path)));
        let mut listed = Vec::new();
        for entry in &entries {
            let (Some(document), Some(name), Some(kind)) =
                (self.document(&entry.path), self.relative(&entry.path), self.word(&entry.path))
            else {
                continue;
            };
            let mut one = json!({ "document": document, "name": name, "kind": kind });
            if is(&main, &entry.path) {
                one["main"] = true.into();
            }
            if is(&active, &entry.path) {
                one["active"] = true.into();
            }
            listed.push(one);
        }
        let after = request.text("after").filter(|after| !after.is_empty());
        let from = match after {
            None => 0,
            Some(after) => match listed.iter().position(|one| one["document"] == after) {
                Some(at) => at + 1,
                None => return Answer::refused(Code::Invalid),
            },
        };
        let (mut page, mut size) = (Vec::new(), 0);
        for one in listed.iter().skip(from).take(MOST_LISTED) {
            size += one.to_string().len() + 1;
            if size > LARGEST_RESULT {
                break;
            }
            page.push(one.clone());
        }
        let mut result = json!({});
        if from + page.len() < listed.len()
            && let Some(last) = page.last()
        {
            result["next"] = last["document"].clone();
        }
        result["documents"] = page.into();
        Answer::completed(result)
    }

    /// Find out which files Lean reads besides its own. Nobody but the researcher changes
    /// one of them. The path can be put together in Lean, so in a file that includes
    /// something every name in quotes counts, in whatever folder. That is too many rather
    /// than too few.
    fn look_at_lean(&mut self, owner: &dyn Owner, entries: &[Entry]) {
        let mut names = HashSet::new();
        for entry in entries.iter().filter(|entry| entry.kind == Kind::Lean) {
            if let Held::Live(live) = owner.held(&entry.path) {
                included(&live.text, &mut names);
            }
            // Lean may still have what is on the disk.
            if let Ok(bytes) = fs::read(&entry.path) {
                included(&String::from_utf8_lossy(&bytes), &mut names);
            }
        }
        self.lean_reads = Some(names);
    }

    fn piece(&self, text: &Text, start: usize, most: usize) -> Result<Value, Code> {
        let kind = self.word(&text.path).ok_or(Code::NotAllowed)?;
        let whole = &text.text;
        if start > whole.len() || !whole.is_char_boundary(start) {
            return Err(Code::Invalid);
        }
        let mut length = most;
        loop {
            let end = floor_boundary(whole, start.saturating_add(length)).max(start);
            let result = json!({
                "document": text.document, "kind": kind, "revision": text.revision, "start": start, "end": end,
                "line": line_of(whole, start), "total": whole.len(), "text": whole[start..end],
            });
            // Some characters take six times their length as JSON.
            if result.to_string().len() <= LARGEST_RESULT {
                return Ok(result);
            }
            length /= 2;
        }
    }

    /// What was selected when the question was asked, and never what is by now.
    fn selected(&mut self, owner: &dyn Owner, request: &Request, most: usize) -> Result<Answer, Code> {
        let Some(name) = &request.selection else {
            // A question without one is about wherever the researcher is.
            let active = owner.active().ok_or(Code::NotFound)?;
            let document = self.document(&active).ok_or(Code::NotFound)?;
            let text = self.now(owner, &document)?;
            let mut result = self.piece(&text, 0, 0)?;
            result["text"] = "".into();
            return Ok(Answer::completed(result));
        };
        let known = self.state.selection(&self.project, name).map_err(|_| Code::Unavailable)?.ok_or(Code::NotFound)?;
        // It may be one that nobody may see any more.
        self.path(&known.document)?;
        let shown = floor_boundary(&known.text, most.min(PIECE));
        Ok(Answer::completed(json!({
            "document": known.document, "kind": known.kind, "revision": known.revision, "start": known.start,
            "end": known.end, "line": known.line, "total": known.total, "text": known.text[..shown],
        })))
    }

    fn changes(&mut self, owner: &dyn Owner, request: &Request) -> Result<Answer, Code> {
        let named = request.text("document").ok_or(Code::Invalid)?.to_owned();
        let asked = request.text("revision").ok_or(Code::Invalid)?;
        let now = self.now(owner, &named)?;
        let mut result = json!({ "document": named, "revision": now.revision });
        if let Some(session) = owner.lean_session(&now.path) {
            result["session"] = session.into();
        }
        if asked == now.revision {
            result["changes"] = json!([]);
            return Ok(Answer::completed(result));
        }
        let opened = self.opened(owner, &now.path);
        let from = self.read_revision(asked).and_then(|of| self.in_log(of, now.of, opened));
        let (Some(from), Of::Live { session, .. }) = (from, now.of) else {
            result["reset"] = true.into();
            return Ok(Answer::completed(result));
        };
        let empty = Vec::new();
        let own = self.own.get(&session).unwrap_or(&empty);
        let is_own = |revision: u64| own.iter().any(|(made, run)| *made == revision && *run == request.run);
        let mut stretches = Vec::new();
        owner.with_log(&now.path, &mut |log| stretches = log.since(from, is_own));
        if stretches.len() > MOST_CHANGES {
            result["reset"] = true.into();
            return Ok(Answer::completed(result));
        }
        result["changes"] = stretches
            .into_iter()
            .map(|one| json!({ "start": one.range.start, "end": one.range.end, "length": one.length, "own": one.own }))
            .collect();
        Ok(Answer::completed(result))
    }

    /// The text that a request was made for, if it is still that one.
    fn unchanged(&mut self, owner: &dyn Owner, request: &Request) -> Result<Text, Code> {
        let now = self.now(owner, request.text("document").ok_or(Code::Invalid)?)?;
        if self.word(&now.path).is_none_or(|word| word.starts_with("lean")) {
            return Err(Code::NotAllowed);
        }
        if request.text("revision") != Some(&now.revision) {
            return Err(Code::Conflict);
        }
        Ok(now)
    }

    /// Work out an edit. The inner error is what else is to be done.
    fn edit(&mut self, owner: &dyn Owner, request: &Request) -> Result<Result<Edit, Step>, Code> {
        let named = request.text("document").ok_or(Code::Invalid)?.to_owned();
        let asked = request.text("revision").ok_or(Code::Invalid)?.to_owned();
        let path = self.path(&named)?;
        // What Lean reads is run by that.
        if self.word(&path).is_none_or(|word| word.starts_with("lean")) {
            return Err(Code::NotAllowed);
        }
        let changes = request.arguments.get("changes").and_then(Value::as_array).ok_or(Code::Invalid)?;
        if changes.is_empty() || changes.len() > MOST_EDITS {
            return Err(Code::Invalid);
        }
        // In the text that the model had, and nowhere else.
        let base =
            self.seen.iter().find(|seen| seen.revision == asked && PaperId::of(&seen.path) == PaperId::of(&path));
        let base = base.map(|seen| seen.text.clone()).ok_or(Code::Outdated)?;
        let mut wanted = Vec::new();
        for change in changes {
            let part = |name: &str| change.get(name).and_then(Value::as_str).ok_or(Code::Invalid);
            let (old, new) = (part("old")?, part("new")?);
            if old == new {
                return Err(Code::Invalid);
            }
            wanted.push((once(&base, old)?, old.to_owned(), new.to_owned()));
        }
        let mut order: Vec<Range<usize>> = wanted.iter().map(|(range, ..)| range.clone()).collect();
        order.sort_by_key(|range| range.start);
        if order.windows(2).any(|pair| pair[1].start < pair[0].end) {
            return Err(Code::Invalid);
        }

        let live = match owner.held(&path) {
            Held::Unsure => return Err(Code::Unavailable),
            Held::Live(live) => live,
            Held::Closed => {
                // It may not be readable any more, or not from here.
                self.now(owner, &named)?;
                return Ok(Err(Step::Open(path)));
            }
        };
        if !live.is_writable {
            return Err(Code::NotAllowed);
        }
        let now = Of::Live { session: self.session(&live.document), revision: live.revision };
        let of = self.read_revision(&asked).ok_or(Code::Outdated)?;
        let conflict = |at: Option<Range<usize>>| {
            let mut answer = Answer::refused(Code::Conflict);
            if let Some(at) = at {
                answer.result = Some(json!({ "revision": self.revision(now), "start": at.start, "end": at.end }));
            }
            Ok(Err(Step::Answer(answer)))
        };
        // Nobody can say what happened to it in between.
        let Some(from) = self.in_log(of, now, Some(live.opened)) else { return conflict(None) };
        let mut parts = Vec::new();
        for (range, old, new) in wanted {
            let mut moved = Err(Overlap);
            let mut around = range.clone();
            owner.with_log(&path, &mut |log| {
                moved = log.translate(range.clone(), from);
                let at = |offset| log.translate_offset(offset, from, log.revision());
                around = at(range.start)..at(range.end);
            });
            let whole = |at: usize| floor_boundary(&live.text, at);
            let range = match moved {
                Ok(range) if live.text.get(range.clone()) == Some(old.as_str()) => range,
                _ => {
                    let start = whole(around.start);
                    return conflict(Some(start..whole(around.end).max(start)));
                }
            };
            let new = with_line_ends(&new, live.line_ending);
            parts.push(Part { range, old, new, after: 0..0 });
        }
        if let Some(taken) = key_taken(&path, &live.text, &parts) {
            return conflict(Some(taken));
        }
        place(&mut parts);
        let session = self.session(&live.document);
        let revision = self.revision(Of::Live { session, revision: live.revision + 1 });
        let places: Vec<Value> =
            parts.iter().map(|part| json!({ "start": part.after.start, "end": part.after.end })).collect();
        let answer = Answer::completed(json!({ "document": named, "revision": revision, "changes": places }));
        Ok(Ok(Edit { path, document: named, revision: asked, parts, answer }))
    }

    fn figure(&mut self, owner: &dyn Owner, request: &Request) -> Result<Step, Code> {
        let figure = request.figure.clone().ok_or(Code::Invalid)?;
        let name = request.text("name").ok_or(Code::Invalid)?.to_owned();
        let ending = Path::new(&name).extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if !["png", "jpg", "jpeg", "pdf", "svg"].contains(&ending.as_str()) {
            return Err(Code::Unsupported);
        }
        let picture = self.new_path(&self.found_from(owner, request, &name)?)?;
        Ok(match self.edit(owner, request)? {
            Ok(edit) => Step::Figure { picture, figure, edit },
            Err(step) => step,
        })
    }

    /// Where a figure has to be for the document to find it by its name, from the folder
    /// of the project. Typst looks beside the document itself, and TeX beside the main
    /// one. A name after a slash is one from the folder of the project in Typst.
    fn found_from(&self, owner: &dyn Owner, request: &Request, name: &str) -> Result<String, Code> {
        let document = self.path(request.text("document").ok_or(Code::Invalid)?)?;
        let changes = request.arguments.get("changes").and_then(Value::as_array);
        let is_from_root = changes.into_iter().flatten().any(|change| {
            change.get("new").and_then(Value::as_str).is_some_and(|new| new.contains(&format!("\"/{name}\"")))
        });
        let beside = match Kind::of(&document) {
            Kind::Typst if is_from_root => None,
            Kind::Typst => document.parent().map(Path::to_path_buf),
            _ => owner
                .main()
                .filter(|main| Kind::of(main) == Kind::Tex)
                .and_then(|main| main.parent().map(Path::to_path_buf)),
        };
        let below = beside.filter(|folder| PaperId::of(folder) != PaperId::of(&self.root));
        let below = below.and_then(|folder| self.relative(&folder));
        Ok(below.map_or_else(|| name.to_owned(), |below| format!("{below}/{name}")))
    }

    /// A path in the project that does not exist yet, for a name that a model would
    /// like.
    fn new_path(&self, name: &str) -> Result<PathBuf, Code> {
        let below = Path::new(name);
        let is_plain = !name.contains(':') && below.components().all(|part| matches!(part, Component::Normal(_)));
        if name.is_empty() || name.len() > 400 || !is_plain {
            return Err(Code::NotAllowed);
        }
        let parts: Vec<String> =
            below.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
        if parts.iter().any(|part| part.starts_with('.') || arrange::check_name(part).is_err())
            || project::is_hidden(name)
        {
            return Err(Code::NotAllowed);
        }
        let path = self.root.join(below);
        // A folder that is there must not lead elsewhere. Of those that are not, one may be made.
        let folder = path.parent().ok_or(Code::NotAllowed)?;
        let known = folder.ancestors().find(|folder| folder.exists()).ok_or(Code::NotAllowed)?;
        if !project::is_within(&self.root, known) || (Project { root: &self.root }).check_plain(known).is_err() {
            return Err(Code::NotAllowed);
        }
        if fs::symlink_metadata(&path).is_ok() {
            return Err(Code::Conflict);
        }
        Ok(path)
    }

    fn new_document(&self, name: &str) -> Result<PathBuf, Code> {
        let path = self.new_path(name)?;
        match self.word(&path) {
            Some(word) if !word.starts_with("lean") => Ok(path),
            _ => Err(Code::NotAllowed),
        }
    }

    fn create(&mut self, request: &Request) -> Result<Step, Code> {
        let name = request.text("name").ok_or(Code::Invalid)?;
        let path = self.new_document(name)?;
        let text = request.text("text").unwrap_or_default().to_owned();
        // Who reads it next finds it under these names.
        let document =
            self.state.document_name(&self.project, &name.replace('\\', "/")).map_err(|_| Code::Unavailable)?;
        let answer = Answer::completed(json!({ "document": document, "name": name, "revision": null }));
        Ok(Step::Create { path, text, answer })
    }

    fn relocate(&mut self, owner: &dyn Owner, request: &Request) -> Result<Step, Code> {
        let now = self.unchanged(owner, request)?;
        let name = request.text("name").ok_or(Code::Invalid)?;
        let to = self.new_document(name)?;
        if Kind::of(&to) != Kind::of(&now.path) {
            return Err(Code::NotAllowed);
        }
        let answer = Answer::completed(json!({ "document": now.document, "name": name, "revision": now.revision }));
        Ok(Step::Move { document: now.document, from: now.path, to, answer })
    }

    /// The revision that a document has now, for an answer about something that was
    /// just made.
    pub fn revision_now(&mut self, owner: &dyn Owner, document: &str) -> Option<String> {
        self.now(owner, document).ok().map(|text| text.revision)
    }
}

/// The names in quotes in a Lean file that includes others.
fn included(text: &str, names: &mut HashSet<String>) {
    if text.contains("include_str") || text.contains("include_bytes") {
        // Whether a quote opens or closes cannot be told for sure, so all between two counts.
        let last = text.split('"').filter_map(|part| part.rsplit(['/', '\\']).next());
        names.extend(last.filter(|name| !name.is_empty() && !name.contains('\n')).map(str::to_lowercase));
    }
}

/// Short, and new each time.
fn salt() -> String {
    format!("{}-", &uuid::Uuid::new_v4().simple().to_string()[..10])
}

/// The only place of a text in another. It may overlap itself.
fn once(text: &str, wanted: &str) -> Result<Range<usize>, Code> {
    if wanted.is_empty() {
        return Err(Code::NoMatch);
    }
    let at = text.find(wanted).ok_or(Code::NoMatch)?;
    let next = at + wanted.chars().next().map_or(1, char::len_utf8);
    if text[next..].contains(wanted) { Err(Code::Ambiguous) } else { Ok(at..at + wanted.len()) }
}

fn with_line_ends(text: &str, line_ending: &str) -> String {
    let text = text.replace("\r\n", "\n");
    if line_ending == "\n" { text } else { text.replace('\n', line_ending) }
}

/// Where an entry of a bibliography is whose key an edit would give a second time. No
/// reference could tell the two apart.
fn key_taken(path: &Path, now: &str, parts: &[Part]) -> Option<Range<usize>> {
    path.extension().filter(|ending| ending.eq_ignore_ascii_case("bib"))?;
    let mut later = now.to_owned();
    let mut order: Vec<&Part> = parts.iter().collect();
    order.sort_by_key(|part| std::cmp::Reverse(part.range.start));
    order.iter().for_each(|part| later.replace_range(part.range.clone(), &part.new));
    let count = |bib: &Bib, key: &str| bib.shown().filter(|one| bib.key(one).eq_ignore_ascii_case(key)).count();
    let (now, later) = (Bib::of(now), Bib::of(&later));
    let taken = now.shown().find(|entry| {
        let key = now.key(entry);
        count(&later, key) > count(&now, key)
    });
    taken.map(|entry| entry.range.clone())
}

/// Work out where every new text will be.
fn place(parts: &mut [Part]) {
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by_key(|part| parts[*part].range.start);
    let mut grown = 0_isize;
    for part in order {
        let part = &mut parts[part];
        let start = part.range.start.saturating_add_signed(grown);
        part.after = start..start + part.new.len();
        grown += part.new.len() as isize - part.range.len() as isize;
    }
}

impl Edit {
    /// What the edits do to a log, in order.
    pub fn splices(&self) -> Vec<Splice> {
        let mut splices: Vec<Splice> =
            self.parts.iter().map(|part| Splice::new(part.range.clone(), part.new.len())).collect();
        splices.sort_by_key(|splice| splice.range.start);
        splices
    }
}

#[cfg(test)]
mod tests;
