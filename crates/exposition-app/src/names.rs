//! What is known of the names in a project: one language server for each language,
//! started by the first question for it and gone with the project.
//!
//! It answers from the text on the screen, which goes to it with every edit. TexLab
//! says nothing about whether a number is still right. That is seen here, from what
//! the last good build was made of. For Typst, what the sources say by themselves is
//! read here, and Tinymist is asked about functions and symbols only. Nothing a
//! server says is built, saved or edited by itself.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use exposition_workspace::changes::Splice;
use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::language::Program;
use exposition_workspace::language::session::{ITEM_NAME, News, Query, Reply, Session as Server, Symbol};
use exposition_workspace::lean::positions::{Position, Span};
use exposition_workspace::markup;
use exposition_workspace::project::Kind;
use exposition_workspace::rehearsal::trace;
use exposition_workspace::state::{PaperId, State};
use exposition_workspace::tex::log::Severity;
use exposition_workspace::tex::{Diagnostic, Source, syntax};
use exposition_workspace::typst::names::{Known, Project};
use floem::prelude::*;
use floem::reactive::ChannelSignal;

use crate::paper::BuildState;
use crate::reader::is_same;
use crate::session::Session;
use crate::sources::Sources;

/// How long it gets to end by itself. It answers in a moment or not at all.
const GOODBYE: Duration = Duration::from_millis(300);
/// By then TexLab has heard of everything that a build did to its folder.
const SETTLED: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Nothing has needed it yet.
    Off,
    Starting,
    Running,
    /// For this reason. Writing goes on without it.
    Unavailable(String),
}

type Then = Box<dyn FnOnce(Option<Reply>)>;

/// A question that was asked before the server ran.
struct Early {
    query: Query,
    path: PathBuf,
    offset: usize,
    /// The text it was asked about, if that is not open.
    closed: Option<String>,
    revision: Option<u64>,
    then: Then,
}

/// What the paper is made of, as its sources say now.
#[derive(Clone, Default)]
pub struct Map {
    /// In the order they are read.
    pub files: Vec<PathBuf>,
    pub parts: HashMap<PathBuf, Part>,
    /// Every label in them.
    keys: HashSet<String>,
    titles: HashMap<String, String>,
    /// The files that were not open, as they were on disk before anybody was asked.
    closed: HashMap<PathBuf, Option<Stamp>>,
}

/// When a file was written, and how long it is.
type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let about = std::fs::metadata(path).ok()?;
    Some((about.modified().ok()?, about.len()))
}

/// One file of the paper.
#[derive(Clone, Default)]
pub struct Part {
    /// The files it reads, and where.
    pub links: Vec<(Position, PathBuf)>,
    pub symbols: Vec<Symbol>,
}

impl Map {
    /// Whether the paper reads this file. That can be a bibliography too.
    pub fn contains(&self, path: &Path) -> bool {
        let mut read = self.parts.values().flat_map(|part| &part.links).map(|(_, file)| file).chain(&self.files);
        read.any(|file| is_same(file, path))
    }

    pub fn has_label(&self, key: &str) -> bool {
        self.keys.contains(key)
    }

    /// What the paper calls the thing with this label.
    pub fn title(&self, key: &str) -> Option<&str> {
        self.titles.get(key).map(String::as_str)
    }
}

/// A section, or a result or an equation with a label, or a proof.
#[derive(Clone, Debug)]
pub struct Entry {
    /// What it is in the protocol's list, or a proof.
    pub kind: u8,
    pub file: PathBuf,
    pub name: String,
    pub key: Option<String>,
    pub span: Span,
    pub place: Position,
}

/// Of the protocol's list. TexLab has them for sections and for results.
pub const SECTION: u8 = 2;
pub const RESULT: u8 = 13;
/// Not of that list. TexLab says nothing of proofs.
pub const PROOF: u8 = 0;

impl Part {
    /// What is worth listing of a file, from its beginning to its end.
    pub fn entries(&self, file: &Path) -> Vec<Entry> {
        let mut found = Vec::new();
        entries(&self.symbols, file, &mut found);
        found.sort_by_key(|entry| entry.span.start);
        found
    }
}

fn entries(symbols: &[Symbol], file: &Path, found: &mut Vec<Entry>) {
    for symbol in symbols {
        if !symbol.name.is_empty() && (matches!(symbol.kind, SECTION | RESULT) || symbol.key.is_some()) {
            let Symbol { name, key, kind, span, place, .. } = symbol.clone();
            found.push(Entry { kind, file: file.to_path_buf(), name, key, span, place });
        }
        entries(&symbol.parts, file, found);
    }
}

impl Map {
    /// What the whole paper consists of, with what `more` knows of a file. What
    /// a file holds comes where the file is read.
    pub fn outline(&self, more: &dyn Fn(&Path) -> Vec<Entry>) -> Vec<Entry> {
        let (mut found, mut seen) = (Vec::new(), Vec::new());
        if let Some(main) = self.files.first() {
            self.list(main, more, &mut seen, &mut found);
        }
        found
    }

    fn list(&self, file: &Path, more: &dyn Fn(&Path) -> Vec<Entry>, seen: &mut Vec<PathBuf>, found: &mut Vec<Entry>) {
        let Some(part) = self.parts.get(file).filter(|_| !seen.iter().any(|known| known == file)) else { return };
        seen.push(file.to_path_buf());
        let mut entries = part.entries(file);
        entries.extend(more(file));
        entries.sort_by_key(|entry| entry.span.start);
        let mut entries = entries.into_iter().peekable();
        for (place, next) in &part.links {
            while let Some(entry) = entries.next_if(|entry| entry.span.start < *place) {
                found.push(entry);
            }
            self.list(next, more, seen, found);
        }
        found.extend(entries);
    }
}

/// The files of a paper that are still being asked about.
struct Walk {
    main: PathBuf,
    edits: u64,
    parts: RefCell<HashMap<PathBuf, Part>>,
    closed: RefCell<HashMap<PathBuf, Option<Stamp>>>,
    left: Cell<usize>,
    then: Cell<Option<Mapped>>,
}

type Mapped = Box<dyn FnOnce(Rc<Map>)>;

/// What numbers depend on in a text, with what tells whether it was read again.
#[derive(Default)]
struct Numberings {
    built: HashMap<ContentHash, u64>,
    open: HashMap<String, (u64, u64)>,
    closed: HashMap<PathBuf, (Option<SystemTime>, u64)>,
}

/// Every open file by its path.
type Texts = HashMap<PathBuf, String>;

pub struct Names {
    program: Program,
    state: Arc<State>,
    scope: Scope,
    sources: Rc<Sources>,
    paper: RwSignal<Option<Rc<Session>>>,
    pub status: RwSignal<Status>,
    server: RefCell<Option<Server>>,
    /// Counts the servers, so that a late one is known.
    number: Cell<u64>,
    /// Lives as long as the server that is listened to.
    listening: Cell<Option<Scope>>,
    waiting: RefCell<HashMap<i64, Then>>,
    early: RefCell<Vec<Early>>,
    /// Counts everything that can change an answer.
    edits: Cell<u64>,
    /// The folder with the numbers that the server was told of.
    numbers: RefCell<Option<Option<PathBuf>>>,
    numberings: RefCell<Numberings>,
    map: RefCell<Option<(u64, Rc<Map>)>>,
    /// Counts the times that names may have got other numbers, or none.
    numbered: Cell<u64>,
    /// Counts the builds, so that only the last is told of again.
    builds: Cell<u64>,
    /// No server may start. Questions wait until one may.
    is_held: Cell<bool>,
    /// What is on the screen, and what was read of Typst before.
    texts: RefCell<Option<(u64, Arc<Texts>)>>,
    known: RefCell<Known>,
}

impl Names {
    pub fn new(
        program: Program,
        state: Arc<State>,
        scope: Scope,
        sources: Rc<Sources>,
        paper: RwSignal<Option<Rc<Session>>>,
    ) -> Rc<Self> {
        let names = Rc::new(Self {
            program,
            state,
            scope,
            sources,
            paper,
            status: scope.create_rw_signal(Status::Off),
            server: RefCell::default(),
            number: Cell::default(),
            listening: Cell::default(),
            waiting: RefCell::default(),
            early: RefCell::default(),
            edits: Cell::default(),
            numbers: RefCell::default(),
            numberings: RefCell::default(),
            map: RefCell::default(),
            numbered: Cell::default(),
            builds: Cell::default(),
            is_held: Cell::default(),
            texts: RefCell::default(),
            known: RefCell::default(),
        });
        let this = Rc::downgrade(&names);
        names.sources.on_edited(move |path, splices, after, revision| {
            if let Some(this) = this.upgrade() {
                this.edited(path, splices, after, revision);
            }
        });
        names.follow();
        names
    }

    /// Follow which files are open, which project they are of and its builds.
    fn follow(self: &Rc<Self>) {
        let (list, folder, paper) = (self.sources.list, self.sources.folder, self.paper);
        let this = Rc::downgrade(self);
        self.scope.create_effect(move |before: Option<Option<PathBuf>>| {
            let now = folder.get();
            if let Some(this) = this.upgrade().filter(|_| before.is_some_and(|before| before != now)) {
                Effect::untrack(|| this.retire());
            }
            now
        });
        let this = Rc::downgrade(self);
        self.scope.create_effect(move |_| {
            list.track();
            if let Some(this) = this.upgrade() {
                Effect::untrack(|| this.hand_over());
            }
        });
        let this = Rc::downgrade(self);
        if self.program == Program::Tinymist {
            return self.scope.create_effect(move |_| {
                list.track();
                paper.with(|paper| {
                    paper.as_ref().inspect(|paper| {
                        paper.paper.build_state.track();
                        paper.paper.build.track();
                    });
                });
                if let Some(this) = this.upgrade() {
                    Effect::untrack(|| this.mark());
                }
            });
        }
        self.scope.create_effect(move |_| {
            let build = paper.with(|paper| paper.as_ref().map(|paper| paper.paper.build));
            build.inspect(|build| build.track());
            if let Some(this) = this.upgrade() {
                Effect::untrack(|| this.built());
            }
        });
    }

    fn with_server<T>(&self, act: impl FnOnce(&mut Server) -> T) -> Option<T> {
        self.server.borrow_mut().as_mut().map(act)
    }

    pub fn is_unavailable(&self) -> Option<String> {
        match self.status.get_untracked() {
            Status::Unavailable(reason) => Some(reason),
            _ => None,
        }
    }

    /// Why nothing is known of what the paper consists of. A paper in Typst says
    /// that itself.
    pub fn is_blind(&self) -> Option<String> {
        self.is_unavailable().filter(|_| self.program == Program::TexLab)
    }

    // Texts

    /// See to it that the server has every open file as it is, and none else.
    fn hand_over(&self) {
        self.edits.set(self.edits.get() + 1);
        let list = self.sources.list.get_untracked();
        self.with_server(|server| {
            let open: Vec<_> =
                list.iter().map(|source| &source.file).filter(|file| self.program.knows(&file.path())).collect();
            for path in server.paths() {
                if open.iter().all(|file| file.path() != path) {
                    server.close(&path);
                }
            }
            for file in open {
                server.hold(&file.path(), &file.text(), file.revision.get_untracked() as i64);
            }
        });
    }

    /// Pass an edit on.
    fn edited(&self, path: &Path, splices: &[Splice], after: &str, revision: u64) {
        self.edits.set(self.edits.get() + 1);
        self.with_server(|server| server.change(path, splices, after, revision as i64));
    }

    /// Mark in the open sources what the newest build says is wrong with them.
    fn mark(&self) {
        let paper =
            self.paper.get_untracked().filter(|session| session.paper.is_typst).map(|session| session.paper.clone());
        let mut said: Vec<Diagnostic> = Vec::new();
        if let Some(paper) = &paper {
            match paper.build_state.get_untracked() {
                BuildState::Failed(errors) => said.extend(errors.iter().cloned()),
                BuildState::Built => {
                    said.extend(paper.build.get_untracked().iter().flat_map(|build| build.warnings.clone()))
                }
                _ => {}
            }
        }
        for source in self.sources.list.get_untracked().iter().filter(|source| self.program.knows(&source.file.path()))
        {
            let (own, log) = (source.file.path(), source.file.log());
            let place = |said: &Diagnostic| {
                let main = paper.as_ref()?.path();
                let file = said.file.as_ref().unwrap_or(&main);
                let place = said.place.as_ref().filter(|_| is_same(file, &own))?;
                let revision = source.file.revision_of(place.hash)?;
                let range = log.translate(place.offset..place.offset + place.length, revision).ok()?;
                Some((range, said.severity == Severity::Error, said.message.clone()))
            };
            source.writing.mark(said.iter().filter_map(place).collect());
        }
    }

    /// New pages, and with them new numbers.
    fn built(self: &Rc<Self>) {
        self.numberings.borrow_mut().built.clear();
        self.tell_numbers();
        let turn = self.builds.get() + 1;
        self.builds.set(turn);
        let this = Rc::downgrade(self);
        Timer::after(SETTLED, move || {
            if let Some(this) = this.upgrade().filter(|this| this.builds.get() == turn) {
                this.tell_numbers();
            }
        });
    }

    /// Have the files with the numbers read again. TexLab does not see for itself
    /// that a build put others in their place, and forgets them when it hears late
    /// that the old ones are gone.
    fn tell_numbers(&self) {
        self.edits.set(self.edits.get() + 1);
        self.numbered.set(self.numbered.get() + 1);
        if self.server.borrow().is_none() {
            return;
        }
        let Some(folder) = self.numbers_folder() else { return };
        let mut written = Vec::new();
        aux_files(&folder, &mut written);
        self.with_server(|server| server.written(&written));
    }

    // Numbers

    /// Where the last good build of the paper left them.
    fn numbers_folder(&self) -> Option<PathBuf> {
        let paper = self.paper.get_untracked()?.paper.path();
        Some(self.state.good_output(&PaperId::of(&paper)))
    }

    /// Whether the next build would number everything as the last one did.
    pub fn are_numbers_current(&self) -> bool {
        // Of Typst none are shown.
        if self.program == Program::Tinymist {
            return true;
        }
        let Some(session) = self.paper.get_untracked() else { return false };
        let Some(build) = session.paper.build.get_untracked() else { return false };
        !build.sources.is_empty() && build.sources.iter().all(|source| self.is_numbered_alike(source))
    }

    fn is_numbered_alike(&self, built: &Source) -> bool {
        let mut known = self.numberings.borrow_mut();
        let before = *known.built.entry(built.hash).or_insert_with(|| syntax::numbering(&built.text));
        if let Some(source) = self.sources.find(&built.path) {
            let (file, revision) = (&source.file, source.file.revision.get_untracked());
            if file.revision_of(built.hash) == Some(revision) {
                return true;
            }
            let now = known.open.get(&file.document_id).filter(|(seen, _)| *seen == revision).map(|(_, now)| *now);
            let now = now.unwrap_or_else(|| syntax::numbering(&file.text()));
            known.open.insert(file.document_id.clone(), (revision, now));
            return now == before;
        }
        // Another program may have written it. Its date tells when to look.
        let written = std::fs::metadata(&built.path).and_then(|data| data.modified()).ok();
        let now = known.closed.get(&built.path).filter(|(seen, _)| *seen == written).map(|(_, now)| *now);
        let now = now.or_else(|| Some(syntax::numbering(&files::load(&built.path).ok()?.text)));
        let Some(now) = now else { return false };
        known.closed.insert(built.path.clone(), (written, now));
        now == before
    }

    /// Stands for the numbers that names have now. A title that was looked up
    /// before it became another one may have an old one.
    pub fn numbered(&self) -> u64 {
        self.see_to_numbers();
        self.numbered.get()
    }

    /// Show numbers only while they are those of the text as it is.
    fn see_to_numbers(&self) {
        if self.program == Program::Tinymist {
            return;
        }
        let folder = self.are_numbers_current().then(|| self.numbers_folder()).flatten();
        if self.server.borrow().is_none() || self.numbers.borrow().as_ref() == Some(&folder) {
            return;
        }
        self.with_server(|server| server.configure(folder.as_deref()));
        self.edits.set(self.edits.get() + 1);
        self.numbered.set(self.numbered.get() + 1);
        if folder.is_some() {
            self.tell_numbers();
        }
        self.numbers.replace(Some(folder));
    }

    // Questions

    /// Ask about an open file and a place in it, or about all of any file. The
    /// first question starts the server. `then` hears nothing when the text
    /// changes before there is an answer, and when there is no server to give one.
    pub fn ask(self: &Rc<Self>, query: Query, path: &Path, offset: usize, then: impl FnOnce(Option<Reply>) + 'static) {
        self.ask_in(query, path, None, offset, then);
    }

    /// The same about a place in a file that need not be open. `closed` is what is
    /// on disk then, and the place is one of that text.
    pub fn ask_in(
        self: &Rc<Self>,
        query: Query,
        path: &Path,
        closed: Option<String>,
        offset: usize,
        then: impl FnOnce(Option<Reply>) + 'static,
    ) {
        // Without the text there is no place, and the first line is not meant.
        if needs_place(&query) && closed.is_none() && self.sources.find(path).is_none() {
            return then(None);
        }
        match self.program {
            Program::TexLab => self.ask_server(query, path, closed, offset, Box::new(then)),
            Program::Tinymist => self.look_up(query, path, closed, offset, Box::new(then)),
        }
    }

    /// Answer from the sources what they say by themselves, and ask the server about
    /// the rest.
    fn look_up(self: &Rc<Self>, query: Query, path: &Path, closed: Option<String>, offset: usize, then: Then) {
        let Some(root) = self.sources.folder.get_untracked() else { return then(None) };
        let mut open = self.texts_now();
        if let Some(closed) = &closed {
            Arc::make_mut(&mut open).entry(path.to_path_buf()).or_insert_with(|| closed.clone());
        }
        let main =
            self.paper.get_untracked().filter(|session| session.paper.is_typst).map(|session| session.paper.path());
        let project = Project { root, main, open, known: self.known.borrow().clone() };
        let (this, own, revision) = (self.clone(), path.to_path_buf(), self.revision_of(path));
        let asked = query.clone();
        let found = self.scope.create_sender(move |reply: Option<Reply>| {
            if needs_place(&asked) && this.revision_of(&own) != revision {
                return then(None);
            }
            match reply {
                Some(reply) => then(Some(reply)),
                None => this.ask_server(asked, &own, closed, offset, then),
            }
        });
        let path = path.to_path_buf();
        thread::spawn(move || found(project.answer(&query, &path, offset)));
    }

    fn texts_now(&self) -> Arc<Texts> {
        let edits = self.edits.get();
        let mut texts = self.texts.borrow_mut();
        if let Some((_, texts)) = texts.as_ref().filter(|(seen, _)| *seen == edits) {
            return texts.clone();
        }
        let open = self.sources.list.get_untracked();
        let now: Arc<Texts> = Arc::new(open.iter().map(|source| (source.file.path(), source.file.text())).collect());
        texts.replace((edits, now.clone()));
        now
    }

    fn ask_server(self: &Rc<Self>, query: Query, path: &Path, closed: Option<String>, offset: usize, then: Then) {
        match self.status.get_untracked() {
            Status::Unavailable(_) => return then(None),
            Status::Running => {}
            Status::Off | Status::Starting => {
                let (path, revision) = (path.to_path_buf(), self.revision_of(path));
                self.early.borrow_mut().push(Early { query, path, offset, closed, revision, then });
                return self.start();
            }
        }
        if matches!(query, Query::Suggestions | Query::Hover | Query::Symbols) {
            self.see_to_numbers();
        }
        let id = self.with_server(|server| server.ask(query, path, offset, closed.as_deref()));
        match id {
            Some(id) => _ = self.waiting.borrow_mut().insert(id, then),
            None => then(None),
        }
    }

    // The server

    fn start(self: &Rc<Self>) {
        if self.is_held.get() || self.status.get_untracked() == Status::Starting {
            return;
        }
        let Some(root) = self.sources.folder.get_untracked() else {
            return self.fail(format!("{} needs a project folder.", self.program.name()));
        };
        let number = self.number.get() + 1;
        self.number.set(number);
        self.status.set(Status::Starting);
        let scope = self.scope.create_child();
        if let Some(before) = self.listening.replace(Some(scope)) {
            before.dispose();
        }
        let (knock, knocks) = mpsc::channel();
        scope.enter(|| {
            let arrived = ChannelSignal::new(knocks);
            let this = self.clone();
            Effect::new(move |_| {
                if arrived.get().is_some() {
                    Effect::untrack(|| this.hear(number));
                }
            });
        });
        let since = Instant::now();
        let started = {
            let this = self.clone();
            self.scope.create_sender(move |result| this.started(number, since, result))
        };
        let program = self.program;
        thread::spawn(move || {
            started(program.locate().and_then(|path| {
                let server = Server::start(program, &path, &root, move || knock.send(()).unwrap_or_default());
                server.map_err(|error| format!("{} did not start: {error}", program.name()))
            }));
        });
    }

    fn started(self: &Rc<Self>, number: u64, since: Instant, result: Result<Server, String>) {
        if self.number.get() != number {
            // It was given up while it started.
            return end(result.ok());
        }
        match result {
            Err(reason) => self.fail(reason),
            Ok(server) => {
                self.trace("started", &format!("process {} in {} ms", server.process(), since.elapsed().as_millis()));
                self.server.replace(Some(server));
                self.numbers.take();
                self.see_to_numbers();
                self.hand_over();
                self.hear(number);
            }
        }
    }

    fn hear(self: &Rc<Self>, number: u64) {
        if self.number.get() != number {
            return;
        }
        for news in self.with_server(Server::news).unwrap_or_default() {
            match news {
                News::Ready(version) => {
                    self.trace("ready", &version);
                    self.status.set(Status::Running);
                    for early in self.early.take() {
                        // Only while the text is the one it was asked about.
                        let is_same = early.revision == self.revision_of(&early.path);
                        match is_same || !needs_place(&early.query) {
                            true => self.ask_server(early.query, &early.path, early.closed, early.offset, early.then),
                            false => (early.then)(None),
                        }
                    }
                }
                News::Answer(id, reply) => {
                    let then = self.waiting.borrow_mut().remove(&id);
                    if let Some(then) = then {
                        then(reply);
                    }
                }
                News::Problems(path, problems) => {
                    if let Some(source) = self.sources.find(&path) {
                        source.writing.report(problems);
                    }
                }
                News::Ended(said) => {
                    self.trace("ended", &said);
                    return self.fail(why_it_stopped(self.program, &said));
                }
            }
        }
    }

    fn trace(&self, what: &str, more: &str) {
        trace(&format!("{} {what}", self.program.name().to_lowercase()), more);
    }

    /// It cannot be used. Who waits for it is told, and what it said is gone.
    fn fail(self: &Rc<Self>, reason: String) {
        self.trace("unavailable", &reason);
        end(self.server.take());
        self.status.set(Status::Unavailable(reason));
        self.forget();
    }

    fn forget(&self) {
        self.edits.set(self.edits.get() + 1);
        self.map.take();
        self.numbers.take();
        let early = self.early.take().into_iter().map(|early| early.then);
        let waiting = self.waiting.take().into_values();
        early.chain(waiting).collect::<Vec<_>>().into_iter().for_each(|then| then(None));
        let list = self.sources.list.get_untracked();
        let own = list.iter().filter(|source| self.program.knows(&source.file.path()));
        own.for_each(|source| match self.program {
            Program::TexLab => source.writing.forget_server(),
            // What is wrong was said by a build, and still is.
            Program::Tinymist => source.writing.close_menu(),
        });
    }

    /// Try again, with every text as it is now.
    pub fn retry(self: &Rc<Self>) {
        if self.is_unavailable().is_some() {
            self.start();
        }
    }

    /// End the server and be sure that it is gone. It watches the folders of a
    /// project, and Windows moves none that is watched. The next question starts
    /// another.
    pub fn retire(&self) {
        self.number.set(self.number.get() + 1);
        if let Some(server) = self.server.take() {
            let since = Instant::now();
            server.stop(GOODBYE);
            self.trace("retired", &format!("in {} ms", since.elapsed().as_millis()));
        }
        self.status.set(Status::Off);
        self.numberings.take();
        self.texts.take();
        self.known.take();
        self.forget();
    }

    /// Have no server until `release`, while folders are moved out of the way.
    pub fn hold(&self) {
        self.retire();
        self.is_held.set(true);
    }

    pub fn release(self: &Rc<Self>) {
        self.is_held.set(false);
        if !self.early.borrow().is_empty() {
            self.start();
        }
    }

    // The paper

    /// Find out what the paper is made of, and tell `then`. Without a paper or a
    /// server, that is nothing.
    pub fn map(self: &Rc<Self>, then: impl FnOnce(Rc<Map>) + 'static) {
        let main = self.paper.get_untracked().map(|session| session.paper.path());
        let Some(main) = main.filter(|main| self.is_blind().is_none() && self.program.knows(main)) else {
            return then(Rc::default());
        };
        self.see_to_numbers();
        let edits = self.edits.get();
        let known = self.map.borrow().as_ref().filter(|(seen, _)| *seen == edits).map(|(_, map)| map.clone());
        if let Some(known) = known {
            // Another program may have written one meanwhile.
            let changed = known.closed.iter().filter(|(path, before)| stamp(path) != **before);
            let changed: Vec<PathBuf> = changed.map(|(path, _)| path.clone()).collect();
            if changed.is_empty() {
                return then(known);
            }
            self.with_server(|server| server.written(&changed));
            self.edits.set(edits + 1);
        }
        let edits = self.edits.get();
        let walk = Rc::new(Walk {
            main: main.clone(),
            edits,
            parts: RefCell::default(),
            closed: RefCell::default(),
            left: Cell::new(0),
            then: Cell::new(Some(Box::new(then))),
        });
        self.visit(&walk, &main);
    }

    fn visit(self: &Rc<Self>, walk: &Rc<Walk>, path: &Path) {
        walk.parts.borrow_mut().insert(path.to_path_buf(), Part::default());
        if self.sources.find(path).is_none() {
            walk.closed.borrow_mut().insert(path.to_path_buf(), stamp(path));
        }
        walk.left.set(walk.left.get() + 2);
        for query in [Query::Links, Query::Symbols] {
            let (this, walk, own) = (self.clone(), walk.clone(), path.to_path_buf());
            self.ask(query, path, 0, move |reply| {
                let mut links = Vec::new();
                match reply {
                    Some(Reply::Links(mut found)) => {
                        found.sort_by_key(|(place, _)| *place);
                        links = found.iter().map(|(_, path)| path.clone()).collect();
                        walk.parts.borrow_mut().entry(own).or_default().links = found;
                    }
                    Some(Reply::Symbols(symbols)) => walk.parts.borrow_mut().entry(own).or_default().symbols = symbols,
                    _ => {}
                }
                for path in links.iter().filter(|path| Kind::of(path).is_manuscript()) {
                    let is_new = !walk.parts.borrow().contains_key(path);
                    if is_new {
                        this.visit(&walk, path);
                    }
                }
                walk.left.set(walk.left.get() - 1);
                if walk.left.get() == 0 {
                    this.finish(&walk);
                }
            });
        }
    }

    /// Put the files in order, and read their labels off the interface thread.
    fn finish(self: &Rc<Self>, walk: &Rc<Walk>) {
        let Some(then) = walk.then.take() else { return };
        // What was asked of a file that changed since has no answer.
        if self.edits.get() != walk.edits {
            return match self.status.get_untracked() {
                Status::Running => self.map(then),
                _ if self.program == Program::Tinymist => self.map(then),
                _ => then(Rc::default()),
            };
        }
        let mut map = Map { parts: walk.parts.take(), closed: walk.closed.take(), ..Map::default() };
        order(&walk.main, &map.parts, &mut map.files);
        for part in map.parts.values() {
            titles(&part.symbols, &mut map.titles);
        }
        let texts: Vec<_> = map.files.iter().map(|path| (path.clone(), self.sources.text_of(path))).collect();
        let (this, edits) = (self.clone(), walk.edits);
        let read = self.scope.create_sender(move |keys: HashSet<String>| {
            map.keys = keys;
            let map = Rc::new(map);
            if this.edits.get() == edits {
                this.map.replace(Some((edits, map.clone())));
            }
            then(map);
        });
        thread::spawn(move || {
            let mut keys = HashSet::new();
            for (path, text) in texts {
                if let Some(text) = text.or_else(|| Some(files::load(&path).ok()?.text)) {
                    let labels = markup::labels(Kind::of(&path), &text);
                    keys.extend(labels.into_iter().map(|range| text[range].trim().to_owned()));
                }
            }
            read(keys);
        });
    }

    fn revision_of(&self, path: &Path) -> Option<u64> {
        self.sources.find(path).map(|source| source.file.log().revision())
    }
}

/// What to tell of a server that ended by itself, from the last it said.
fn why_it_stopped(program: Program, said: &str) -> String {
    let name = program.name();
    // 5.26.0 cannot read such an address, though it made it itself.
    if program == Program::TexLab && said.contains("valid URL: ParseError") {
        return "TexLab stopped. It cannot work with files whose path has [, ] or ^ in it.".into();
    }
    let line = said.lines().rfind(|line| !line.trim().is_empty() && !line.starts_with("note: "));
    line.map_or_else(|| format!("{name} stopped."), |line| format!("{name} stopped. It said: {line}"))
}

/// Whether an answer is about one place in the text.
fn needs_place(query: &Query) -> bool {
    matches!(query, Query::Suggestions | Query::Definition | Query::References | Query::Hover)
}

fn order(path: &Path, parts: &HashMap<PathBuf, Part>, found: &mut Vec<PathBuf>) {
    if found.iter().any(|known| known == path) {
        return;
    }
    let Some(part) = parts.get(path) else { return };
    found.push(path.to_path_buf());
    part.links.iter().for_each(|(_, next)| order(next, parts, found));
}

fn titles(symbols: &[Symbol], found: &mut HashMap<String, String>) {
    for symbol in symbols {
        // What many things are called says less than the key.
        if let Some(key) = symbol.key.as_ref().filter(|_| symbol.name != ITEM_NAME) {
            found.insert(key.clone(), symbol.name.clone());
        }
        titles(&symbol.parts, found);
    }
}

fn aux_files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            aux_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "aux") {
            found.push(path);
        }
    }
}

/// Let a server end without waiting for it.
fn end(server: Option<Server>) {
    if let Some(server) = server {
        thread::spawn(move || server.stop(GOODBYE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_is_what_the_program_said_and_not_a_hint_for_its_makers() {
        let said = "thread 'main' (7) panicked at crates\\texlab\\src\\util\\to_proto.rs:22:44:\nvalid URL: ParseError { index: 85, \
                    kind: UnexpectedChar }\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace";
        assert!(why_it_stopped(Program::TexLab, said).contains("[, ] or ^"));
        let other = said.replace("valid URL: ParseError { index: 85, kind: UnexpectedChar }", "out of ideas");
        assert_eq!(why_it_stopped(Program::TexLab, &other), "TexLab stopped. It said: out of ideas");
        assert_eq!(why_it_stopped(Program::Tinymist, ""), "Tinymist stopped.");
    }
}
