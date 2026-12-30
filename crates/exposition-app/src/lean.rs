//! Lean in the desktop: the files that are open, one language server for each
//! project, and who is told what Lean says.
//!
//! Every open file has one document, and every edit of it goes to the one
//! session of its project as it is made. A question of Lemma's goes the same
//! way, so it is about the text on the screen and never about an older one on
//! disk. An answer goes only to the side that asked.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use exposition_workspace::files;
use exposition_workspace::lean::edits::{Change, Refused};
use exposition_workspace::lean::inspection::{self, Inspection, Step};
use exposition_workspace::lean::positions::Lines;
use exposition_workspace::lean::project;
use exposition_workspace::lean::rpc::Handle;
use exposition_workspace::lean::session::{Asked, Asker, Message, News, Place, Query, Reply, Session, Severity};
use exposition_workspace::lean::tokens::{self, Token, Unfinished};
use exposition_workspace::rehearsal::{Hold, trace};
use exposition_workspace::runs;
use exposition_workspace::state::State;
use floem::kurbo::Size;
use floem::prelude::*;
use floem::reactive::ChannelSignal;

use crate::file::{OpenError, OpenFile};
use crate::infoview::{self, InfoView};
use crate::inspect::Inspector;
use crate::lean_editor::LeanView;
use crate::session::Panes;
use crate::sources::OnReport;

/// How long a server gets to end by itself.
const GOODBYE: Duration = Duration::from_millis(1500);
const LAST_GOODBYE: Duration = Duration::from_millis(250);
/// How long the file that Lemma asked about last stays with the server, for a
/// further question, and the server of a project whose last tab was closed.
const VISIT: Duration = Duration::from_secs(60);
/// Lean forgets what it holds for us after half a minute without a word.
const KEEPING: Duration = Duration::from_secs(10);
/// Lean says more than once in a moment that it knows more words.
const WORDS: Duration = Duration::from_millis(250);
/// The words of a text are looked through once typing rests.
const READING: Duration = Duration::from_millis(160);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Nothing has needed Lean yet.
    Off,
    Starting,
    Running,
    /// For this reason. Editing goes on without it.
    Unavailable(String),
}

/// A Lake project with its language server.
pub struct Workspace {
    pub root: PathBuf,
    pub status: RwSignal<Status>,
    /// The version of Lean, such as `4.35.0`.
    pub version: RwSignal<String>,
    session: RefCell<Option<Session>>,
    /// Counts the sessions of this project, whatever processes they had.
    number: Cell<u64>,
    /// Lives as long as the session that is listened to.
    listening: Cell<Option<Scope>>,
    /// Files that are with the server for Lemma alone, and since when.
    visits: RefCell<HashMap<PathBuf, Instant>>,
    /// This server gives its goals as text only.
    is_plain: Cell<bool>,
    /// Whether something is being kept alive at the server.
    is_keeping: Cell<bool>,
    /// What the window asked, with what is to be done with the answer.
    waiting: RefCell<HashMap<i64, Then>>,
}

/// Gets nothing when the text has changed since, or Lean is gone.
type Then = Box<dyn FnOnce(&Rc<Lean>, Option<Reply>)>;

impl Workspace {
    pub fn session<T>(&self, act: impl FnOnce(&mut Session) -> T) -> Option<T> {
        self.session.borrow_mut().as_mut().map(act)
    }

    pub fn ask(&self, query: Query, by: Asker, file: &Path, offset: usize) -> Option<i64> {
        self.session(|session| session.ask(query, by, file, offset)).flatten()
    }

    /// Whether the parts of its goals can be looked into.
    pub fn has_parts(&self) -> bool {
        !self.is_plain.get() && self.session(|session| session.capabilities().rpc.is_some()).unwrap_or(false)
    }

    pub fn give_up_parts(&self) {
        self.is_plain.set(true);
    }

    /// Whether a part is one of the text as it is.
    pub fn is_current(&self, handle: &Handle, file: &Path) -> bool {
        self.session(|session| session.is_current(handle, file)).unwrap_or(false)
    }

    /// The edits of something that Lean offers, if they may be made to the text as it is.
    pub fn may_change(&self, change: &Change, file: &Path) -> Result<Vec<(std::ops::Range<usize>, String)>, Refused> {
        self.session(|session| session.may_change(change, file)).unwrap_or(Err(Refused::Stale))
    }

    /// Nothing that was asked is answered any more.
    fn give_up_waiting(&self, lean: &Rc<Lean>) {
        let waiting = self.waiting.take();
        waiting.into_values().for_each(|then| then(lean, None));
    }

    pub fn forget(&self, by: &Asker) {
        self.session(|session| session.forget(by));
    }

    /// Take a file back from the server that was there for Lemma alone.
    fn end_visit(&self, path: &Path) {
        self.visits.borrow_mut().remove(path);
        self.session(|session| session.close(path));
    }
}

/// A Lean file in a tab.
pub struct LeanFile {
    pub file: Rc<OpenFile>,
    pub workspace: Rc<Workspace>,
    pub messages: RwSignal<Rc<Vec<Message>>>,
    /// The lines Lean is working on.
    pub checking: RwSignal<Vec<std::ops::Range<u32>>>,
    /// Whether Lean may have more to say about the text as it is.
    pub is_checking: RwSignal<bool>,
    /// Where it is not finished, as far as that is known.
    pub unfinished: RwSignal<Rc<Vec<Unfinished>>>,
    /// Lean's words, with the revision that they are of.
    words: RefCell<Option<(u64, Vec<Token>)>>,
    /// Tell timers whether they are the last.
    reading: Cell<u64>,
    asking: Cell<u64>,
    pub view: Rc<LeanView>,
}

impl LeanFile {
    /// A file of a package or of Lean itself is shown and nothing else.
    pub fn is_foreign(&self) -> bool {
        self.file.is_read_only()
    }

    /// Take over what the session knows about this file.
    fn refresh(self: &Rc<Self>) {
        let known = self.workspace.session(|session| {
            let file = session.file(&self.file.path())?;
            Some((file.messages.clone(), file.checking.clone(), file.is_checking()))
        });
        let (messages, checking, is_checking) = known.flatten().unwrap_or_default();
        Effect::batch(|| {
            if self.messages.with_untracked(|shown| **shown != messages) {
                self.messages.set(Rc::new(messages));
            }
            if self.checking.with_untracked(|shown| *shown != checking) {
                self.checking.set(checking);
            }
            if self.is_checking.get_untracked() != is_checking {
                self.is_checking.set(is_checking);
                if !is_checking {
                    self.ask_for_words();
                }
            }
        });
        self.read_soon();
    }

    /// Look through the text for what is not finished, once typing rests.
    fn read_soon(self: &Rc<Self>) {
        let turn = self.reading.get() + 1;
        self.reading.set(turn);
        let file = Rc::downgrade(self);
        Timer::after(READING, move || {
            if let Some(file) = file.upgrade().filter(|file| file.reading.get() == turn) {
                file.read();
            }
        });
    }

    fn read(&self) {
        // It is there to be read, not to be finished.
        if self.is_foreign() || self.unfinished.try_get_untracked().is_none() {
            return;
        }
        let revision = self.file.log().revision();
        let words = self.words.borrow();
        let words = words.as_ref().filter(|(of, _)| *of == revision).map(|(_, words)| words.as_slice());
        let found = self.messages.with_untracked(|messages| tokens::unfinished(&self.file.text(), words, messages));
        if self.unfinished.with_untracked(|shown| **shown != found) {
            self.unfinished.set(Rc::new(found));
        }
    }

    /// Ask Lean for its words, once for all that it says in a moment.
    fn ask_for_words(self: &Rc<Self>) {
        let turn = self.asking.get() + 1;
        self.asking.set(turn);
        let file = Rc::downgrade(self);
        Timer::after(WORDS, move || {
            let Some(file) = file.upgrade().filter(|file| file.asking.get() == turn && !file.is_foreign()) else {
                return;
            };
            let has_words = file.workspace.session(|session| session.capabilities().legend.is_some());
            if has_words == Some(true) {
                file.workspace.ask(Query::Tokens, Asker::Words, &file.file.path(), 0);
            }
        });
    }

    fn heard_words(self: &Rc<Self>, reply: Option<Reply>) {
        let Some(Reply::Tokens(answer)) = reply else { return };
        // What makes no sense says nothing. That is not the same as no words.
        let Some(words) = self.workspace.session(|session| session.tokens(&answer)).flatten() else { return };
        self.view.colour(tokens::keywords(&self.file.text(), &words));
        self.words.replace(Some((self.file.log().revision(), words)));
        self.read();
    }

    pub fn count(&self, severity: Severity) -> usize {
        self.messages.with(|messages| messages.iter().filter(|message| message.severity == severity).count())
    }
}

/// A place to come back to.
#[derive(Clone)]
pub struct Spot {
    path: PathBuf,
    workspace: Rc<Workspace>,
    offset: usize,
}

type Deliver = Box<dyn FnOnce(Result<runs::Inspection, String>)>;

/// A question of Lemma's that has no answer yet.
struct Lookup {
    question: Inspection,
    workspace: Rc<Workspace>,
    deliver: Deliver,
}

pub struct Lean {
    state: Arc<State>,
    scope: Scope,
    pub files: RwSignal<Vec<Rc<LeanFile>>>,
    /// The Lean file in front, while one is.
    pub front: RwSignal<Option<PathBuf>>,
    panes: Panes,
    workspaces: RefCell<Vec<Rc<Workspace>>>,
    pub info: InfoView,
    /// What is said about a part of a goal.
    pub card: Rc<Inspector>,
    /// Where definitions were followed from, the last on top.
    pub trail: RwSignal<Vec<Spot>>,
    lookups: RefCell<Vec<Lookup>>,
    pub trouble: RwSignal<Option<String>>,
    /// Counts what was asked for and what was done since, in all of the window.
    pub asking: Rc<Cell<u64>>,
    /// The size of the window, which popups stay inside of.
    pub window: RwSignal<Size>,
    on_report: RefCell<Option<OnReport>>,
}

impl Lean {
    pub fn new(state: Arc<State>, scope: Scope, panes: Panes, trouble: RwSignal<Option<String>>) -> Rc<Self> {
        let lean = Rc::new(Self {
            state,
            scope,
            files: scope.create_rw_signal(Vec::new()),
            front: panes.front,
            panes,
            workspaces: RefCell::default(),
            info: InfoView::new(scope, panes.layout),
            card: Rc::new(Inspector::new(scope)),
            trail: scope.create_rw_signal(Vec::new()),
            lookups: RefCell::default(),
            trouble,
            asking: Rc::default(),
            window: scope.create_rw_signal(Size::new(1440.0, 900.0)),
            on_report: RefCell::default(),
        });
        infoview::follow(&lean, scope);
        lean
    }

    /// The file in front.
    pub fn front_file(&self) -> Option<Rc<LeanFile>> {
        let front = self.front.get()?;
        self.files.with(|files| files.iter().find(|file| file.file.path() == front).cloned())
    }

    fn tab(&self, path: &Path) -> Option<Rc<LeanFile>> {
        self.files.with_untracked(|files| files.iter().find(|file| file.file.path() == path).cloned())
    }

    // Files

    pub fn on_report(&self, reported: OnReport) {
        self.on_report.replace(Some(reported));
    }

    /// Open a file, or bring it to the front.
    pub fn open(self: &Rc<Self>, path: &Path) -> Option<Rc<LeanFile>> {
        let workspace = self.workspace_of(path);
        self.show(path, &workspace)
    }

    fn show(self: &Rc<Self>, path: &Path, workspace: &Rc<Workspace>) -> Option<Rc<LeanFile>> {
        self.trouble.set(None);
        let own = project::own(&workspace.root, path);
        let path = own.as_deref().unwrap_or(path);
        let file = match self.tab(path) {
            Some(file) => file,
            None => match self.scope.enter(|| self.load(path, workspace, own.is_none())) {
                Ok(file) => file,
                Err(error) => {
                    self.trouble.set(Some(error.to_string()));
                    return None;
                }
            },
        };
        self.panes.show(Some(file.file.path()));
        file.view.focus();
        Some(file)
    }

    fn load(self: &Rc<Self>, path: &Path, workspace: &Rc<Workspace>, foreign: bool) -> Result<Rc<LeanFile>, OpenError> {
        let state = self.state.clone();
        // Only windows write Lean files, and what a window holds it keeps.
        let file = if foreign { OpenFile::read(state, path) } else { OpenFile::open(state, path, Duration::ZERO) }?;
        let scope = file.scope;
        let lean = Rc::new_cyclic(|this: &Weak<LeanFile>| LeanFile {
            workspace: workspace.clone(),
            messages: scope.create_rw_signal(Rc::default()),
            checking: scope.create_rw_signal(Vec::new()),
            is_checking: scope.create_rw_signal(false),
            unfinished: scope.create_rw_signal(Rc::default()),
            words: RefCell::default(),
            reading: Cell::default(),
            asking: Cell::default(),
            view: LeanView::new(scope, this.clone(), Rc::downgrade(self)),
            file,
        });
        if foreign {
            // One tab is enough for looking things up.
            let shown = self.files.with_untracked(|files| files.iter().find(|file| file.is_foreign()).cloned());
            self.files.update(|files| {
                files.retain(|file| !file.is_foreign());
                files.push(lean.clone());
            });
            if let Some(shown) = shown {
                let_go(&shown);
            }
            return Ok(lean);
        }
        if let Some(reported) = self.on_report.borrow().clone() {
            lean.file.on_report(move |file, report| reported(file, report));
        }
        let (this, path) = (Rc::downgrade(&lean), path.to_path_buf());
        lean.file.on_edit(move |splices, after| {
            if let Some(lean) = this.upgrade() {
                lean.workspace.session(|session| session.change(&path, splices, after));
                lean.view.note_edit(splices);
                lean.refresh();
            }
        });
        self.files.update(|files| files.push(lean.clone()));
        workspace.visits.borrow_mut().remove(&lean.file.path());
        match workspace.status.get_untracked() {
            Status::Off => self.start(workspace),
            _ => hand_over(&lean),
        }
        Ok(lean)
    }

    /// Close a tab. What cannot be saved stays open.
    pub fn close(self: &Rc<Self>, path: &Path) {
        let Some(lean) = self.tab(path) else { return };
        if !lean.file.settle() && !lean.file.is_only_gone() {
            lean.file.save();
            return self.trouble.set(Some(format!("{} could not be saved, so it stays open.", lean.file.name())));
        }
        self.put_away(&lean);
    }

    /// Close a tab whose text is saved, or whose file is gone.
    pub fn put_away(self: &Rc<Self>, lean: &Rc<LeanFile>) {
        let path = &lean.file.path();
        let next = self.files.with_untracked(|files| {
            let at = files.iter().position(|file| file.file.path() == *path)?;
            files.get(at + 1).or_else(|| files.get(at.checked_sub(1)?)).map(|file| file.file.path())
        });
        lean.workspace.session(|session| session.close(path));
        self.info.closed(lean);
        let_go(lean);
        if self.front.get_untracked().as_deref() == Some(path) {
            self.front.set(next);
        }
        self.files.update(|files| files.retain(|file| file.file.path() != *path));
        let (this, workspace) = (self.clone(), lean.workspace.clone());
        Timer::after(VISIT, move || this.end_unused(&workspace));
    }

    /// Read a file again that is another text now. Its tab and its place stay.
    pub fn open_anew(self: &Rc<Self>, lean: &Rc<LeanFile>) {
        let (path, workspace, front) = (lean.file.path(), &lean.workspace, self.front.get_untracked());
        let (before, left) = (lean.file.text(), lean.view.left());
        let at = self.files.with_untracked(|files| files.iter().position(|one| Rc::ptr_eq(one, lean)));
        self.put_away(lean);
        let new = match self.scope.enter(|| self.load(&path, workspace, false)) {
            Ok(new) => new,
            Err(error) => return self.trouble.set(Some(error.to_string())),
        };
        new.view.start_at(left.in_other(&before, &new.file.text()));
        self.files.update(|files| {
            files.retain(|one| !Rc::ptr_eq(one, &new));
            files.insert(at.unwrap_or(files.len()).min(files.len()), new);
        });
        self.front.set(front);
    }

    /// Close every tab, whatever is not saved.
    pub fn close_all(self: &Rc<Self>) {
        self.trail.update(Vec::clear);
        self.info.unpin();
        for lean in self.files.try_update(std::mem::take).unwrap_or_default() {
            lean.workspace.session(|session| session.close(&lean.file.path()));
            let_go(&lean);
            let (this, workspace) = (self.clone(), lean.workspace.clone());
            Timer::after(VISIT, move || this.end_unused(&workspace));
        }
    }

    // Finding one's way

    /// Go to a place that Lean named, and remember this one.
    pub fn go(self: &Rc<Self>, place: &Place) {
        let Some(from) = Effect::untrack(|| self.front_file()) else { return };
        let here = self.spot(&from);
        if let Some(file) = self.show(&place.file, &from.workspace) {
            self.trail.update(|trail| trail.push(here));
            let offset = Lines::of(&file.file.text()).offset(place.position);
            file.view.reveal(offset);
        }
    }

    /// Where the caret of a file is, to come back to.
    pub fn spot(&self, file: &LeanFile) -> Spot {
        let offset = file.view.caret.get_untracked();
        Spot { path: file.file.path(), workspace: file.workspace.clone(), offset }
    }

    /// Open a file that was found from a project. If it is not one of its own, it is
    /// shown as one of its packages and gets no server.
    pub fn open_in(self: &Rc<Self>, path: &Path, from: &Rc<Workspace>) -> Option<Rc<LeanFile>> {
        self.show(path, from)
    }

    /// Go to a place in a file that is open, and remember this one.
    pub fn go_to(self: &Rc<Self>, file: &Rc<LeanFile>, offset: usize) {
        if let Some(from) = Effect::untrack(|| self.front_file()) {
            let here = self.spot(&from);
            self.trail.update(|trail| trail.push(here));
        }
        if let Some(file) = self.show(&file.file.path(), &file.workspace) {
            file.view.reveal(offset);
        }
    }

    /// Return to where the last definition was followed from.
    pub fn go_back(self: &Rc<Self>) {
        let Some(spot) = self.trail.try_update(Vec::pop).flatten() else { return };
        if let Some(file) = self.show(&spot.path, &spot.workspace) {
            file.view.reveal(spot.offset);
        }
    }

    // Questions

    /// Ask about a place, and keep alive what Lean holds for the answer.
    pub fn ask(
        self: &Rc<Self>,
        workspace: &Rc<Workspace>,
        query: Query,
        by: Asker,
        path: &Path,
        offset: usize,
    ) -> Option<i64> {
        let id = workspace.ask(query, by, path, offset)?;
        if !workspace.is_keeping.replace(true) {
            self.keep_later(workspace);
        }
        Some(id)
    }

    /// Nothing runs any more once nothing is held.
    fn keep_later(self: &Rc<Self>, workspace: &Rc<Workspace>) {
        let (lean, workspace) = (Rc::downgrade(self), workspace.clone());
        Timer::after(KEEPING, move || {
            let is_held = workspace.session(Session::keep_alive).unwrap_or(false);
            match lean.upgrade().filter(|_| is_held) {
                Some(lean) => lean.keep_later(&workspace),
                None => workspace.is_keeping.set(false),
            }
        });
    }

    /// Ask for something that the window shows. It asks for one thing of a kind at a
    /// time. Without a server there is no answer, which `then` is told at once.
    pub fn ask_then(
        self: &Rc<Self>,
        file: &Rc<LeanFile>,
        query: Query,
        offset: usize,
        then: impl FnOnce(&Rc<Self>, Option<Reply>) + 'static,
    ) {
        let id = file.workspace.ask(query, Asker::Window, &file.file.path(), offset);
        self.wait_for(&file.workspace, id, then);
    }

    /// Look for a declaration in all that Lean knows of a project.
    pub fn find(
        self: &Rc<Self>,
        workspace: &Rc<Workspace>,
        text: &str,
        then: impl FnOnce(&Rc<Self>, Option<Reply>) + 'static,
    ) {
        let id = workspace.session(|session| session.is_ready().then(|| session.find(text, Asker::Window))).flatten();
        self.wait_for(workspace, id, then);
    }

    fn wait_for(
        self: &Rc<Self>,
        workspace: &Rc<Workspace>,
        id: Option<i64>,
        then: impl FnOnce(&Rc<Self>, Option<Reply>) + 'static,
    ) {
        let Some(id) = id else { return then(self, None) };
        // What was asked before of the same kind gets no answer any more.
        let is_open = |id: &i64| workspace.session(|session| session.is_asked(*id)).unwrap_or(false);
        workspace.waiting.borrow_mut().retain(|id, _| is_open(id));
        workspace.waiting.borrow_mut().insert(id, Box::new(then));
    }

    // Servers

    fn workspace_of(&self, path: &Path) -> Rc<Workspace> {
        match project::root_of(path) {
            Some(root) => self.workspace(&root, Status::Off),
            None => {
                let reason = "This file is not in a Lake project. Lean needs a folder with a lakefile and a \
                              lean-toolchain file above it.";
                self.workspace(path.parent().unwrap_or(path), Status::Unavailable(reason.into()))
            }
        }
    }

    fn workspace(&self, root: &Path, status: Status) -> Rc<Workspace> {
        let mut workspaces = self.workspaces.borrow_mut();
        if let Some(known) = workspaces.iter().find(|known| known.root == root) {
            return known.clone();
        }
        let workspace = Rc::new(Workspace {
            root: root.to_path_buf(),
            status: self.scope.create_rw_signal(status),
            version: self.scope.create_rw_signal(String::new()),
            session: RefCell::default(),
            number: Cell::new(0),
            listening: Cell::new(None),
            visits: RefCell::default(),
            is_plain: Cell::default(),
            is_keeping: Cell::default(),
            waiting: RefCell::default(),
        });
        workspaces.push(workspace.clone());
        workspace
    }

    fn start(self: &Rc<Self>, workspace: &Rc<Workspace>) {
        let number = workspace.number.get() + 1;
        workspace.number.set(number);
        workspace.is_plain.set(false);
        workspace.status.set(Status::Starting);
        let scope = self.scope.create_child();
        if let Some(before) = workspace.listening.replace(Some(scope)) {
            before.dispose();
        }
        let (knock, knocks) = mpsc::channel();
        scope.enter(|| {
            let arrived = ChannelSignal::new(knocks);
            let (lean, workspace) = (self.clone(), workspace.clone());
            Effect::new(move |_| {
                if arrived.get().is_some() {
                    Effect::untrack(|| lean.hear(&workspace, number));
                }
            });
        });
        let started = {
            let (lean, workspace) = (self.clone(), workspace.clone());
            self.scope.create_sender(move |result| lean.started(&workspace, number, result))
        };
        let root = workspace.root.clone();
        thread::spawn(move || {
            let project = project::check(&root, project::elan_home().as_deref());
            started(project.and_then(|project| {
                let session = Session::start(&project, number, move || knock.send(()).unwrap_or_default());
                session
                    .map(|session| (project.toolchain, session))
                    .map_err(|error| format!("Lean did not start: {error}"))
            }));
        });
    }

    fn started(self: &Rc<Self>, workspace: &Rc<Workspace>, number: u64, result: Result<(String, Session), String>) {
        let (toolchain, session) = match result {
            _ if workspace.number.get() != number => {
                // It was given up while it started.
                return end(result.ok().map(|(_, session)| session));
            }
            Err(reason) => return self.fail(workspace, reason),
            Ok(started) => started,
        };
        let version = toolchain.rsplit(':').next().unwrap_or_default().trim_start_matches('v');
        workspace.version.set(version.to_owned());
        workspace.session.replace(Some(session));
        self.files.with_untracked(|files| {
            files.iter().filter(|file| Rc::ptr_eq(&file.workspace, workspace)).for_each(hand_over);
        });
        let waiting: Vec<_> = self.runs_of(workspace);
        waiting.iter().for_each(|run| self.look_up(run));
        self.hear(workspace, number);
    }

    /// Lean cannot be used. What was waiting for it is told.
    fn fail(self: &Rc<Self>, workspace: &Rc<Workspace>, reason: String) {
        trace("lean unavailable", &reason);
        workspace.session.take();
        workspace.visits.borrow_mut().clear();
        workspace.status.set(Status::Unavailable(reason.clone()));
        for file in self.files.get_untracked().iter().filter(|file| Rc::ptr_eq(&file.workspace, workspace)) {
            file.refresh();
        }
        workspace.give_up_waiting(self);
        for run in self.runs_of(workspace) {
            self.deliver(&run, Err(format!("Lean is not available: {reason}")));
        }
    }

    /// End the server and start another, with the text as it is now.
    pub fn restart(self: &Rc<Self>, workspace: &Rc<Workspace>) {
        if workspace.status.get_untracked() == Status::Starting {
            return;
        }
        trace("lean restart", &workspace.root.display().to_string());
        for run in self.runs_of(workspace) {
            self.deliver(&run, Err("Lean was restarted before it could answer. Ask again.".into()));
        }
        end(workspace.session.take());
        workspace.give_up_waiting(self);
        for file in self.files.get_untracked().iter().filter(|file| Rc::ptr_eq(&file.workspace, workspace)) {
            file.refresh();
        }
        self.start(workspace);
    }

    /// End a server that no file needs. It holds more memory than all else
    /// here, and the next file or question starts it again in a second or two.
    fn end_unused(&self, workspace: &Rc<Workspace>) {
        let is_open = |file: &Rc<LeanFile>| Rc::ptr_eq(&file.workspace, workspace);
        let is_used = self.files.with_untracked(|files| files.iter().any(is_open))
            || !workspace.visits.borrow().is_empty()
            || !self.runs_of(workspace).is_empty();
        if is_used || workspace.session.borrow().is_none() {
            return;
        }
        trace("lean unused", &workspace.root.display().to_string());
        workspace.number.set(workspace.number.get() + 1);
        end(workspace.session.take());
        workspace.status.set(Status::Off);
    }

    /// End every server, as this application is about to. The window is still
    /// there, so this is short: what has not ended by itself is ended.
    pub fn stop(&self) {
        let workspaces = self.workspaces.borrow();
        let sessions = workspaces.iter().filter_map(|workspace| {
            workspace.number.set(workspace.number.get() + 1);
            workspace.session.take()
        });
        thread::scope(|threads| {
            for session in sessions {
                threads.spawn(move || {
                    let since = Instant::now();
                    session.stop(LAST_GOODBYE);
                    trace("lean stopped", &format!("in {} ms", since.elapsed().as_millis()));
                });
            }
        });
    }

    // What Lean says

    fn hear(self: &Rc<Self>, workspace: &Rc<Workspace>, number: u64) {
        if workspace.number.get() != number {
            return;
        }
        let news = workspace.session(Session::news).unwrap_or_default();
        for news in news {
            match news {
                News::Ready => {
                    trace("lean ready", &format!("session {number}"));
                    workspace.status.set(Status::Running);
                }
                News::Feedback(path) => {
                    if let Some(file) = self.tab(&path) {
                        file.refresh();
                    }
                }
                News::Refresh => self.files.with_untracked(|files| {
                    let own = files.iter().filter(|file| Rc::ptr_eq(&file.workspace, workspace));
                    own.for_each(LeanFile::ask_for_words);
                }),
                News::Answer(asked, reply) => self.answered(workspace, asked, Some(reply)),
                News::Outdated(asked) => self.answered(workspace, asked, None),
                News::Ended(said) => {
                    let said = said.lines().last().map(|line| format!(" It said: {line}")).unwrap_or_default();
                    return self.fail(workspace, format!("The language server stopped.{said}"));
                }
            }
        }
    }

    /// Hand an answer to the side that asked. Without a reply, the text has
    /// changed since, and it can ask again.
    fn answered(self: &Rc<Self>, workspace: &Rc<Workspace>, asked: Asked, reply: Option<Reply>) {
        match &asked.by {
            Asker::InfoView | Asker::Pin => infoview::answered(self, &asked, reply),
            Asker::Card => self.card.answered(self, &asked, reply),
            Asker::Window => {
                let then = workspace.waiting.borrow_mut().remove(&asked.id);
                if let Some(then) = then {
                    then(self, reply);
                }
            }
            Asker::Words => {
                if let Some(file) = self.tab(&asked.file) {
                    file.heard_words(reply);
                }
            }
            Asker::Editor => {
                if let (Some(file), Some(reply)) = (self.tab(&asked.file), reply) {
                    file.view.answered(&asked, reply);
                }
            }
            Asker::Lemma(run) => match reply {
                Some(reply) => self.looked_up(workspace, run.clone(), asked, reply),
                None => self.look_up(run),
            },
            Asker::Session => {}
        }
    }

    // Lemma's questions

    /// Look up the goal at the last step of a proof, wherever in the project
    /// it is. Nothing that the researcher sees changes by this.
    pub fn inspect(
        self: &Rc<Self>,
        run: &str,
        name: &str,
        paper: &Path,
        deliver: impl FnOnce(Result<runs::Inspection, String>) + 'static,
    ) {
        let front = Effect::untrack(|| self.front_file()).map(|file| file.workspace.clone());
        // The project in use, or else the one that the paper is in.
        let used = front.or_else(|| self.files.with_untracked(|files| Some(files.last()?.workspace.clone())));
        let around = || project::root_of(paper).map(|root| self.workspace(&root, Status::Off));
        let Some(workspace) = used.or_else(around) else {
            return deliver(Err("This paper is not in a Lean project, so there is no proof to look into.".into()));
        };
        if let Status::Unavailable(reason) = workspace.status.get_untracked() {
            return deliver(Err(format!("Lean is not available: {reason}")));
        }
        let live = self.files.with_untracked(|files| {
            let own = files.iter().filter(|file| Rc::ptr_eq(&file.workspace, &workspace) && !file.is_foreign());
            own.map(|file| (file.file.path(), file.file.text())).collect::<Vec<_>>()
        });
        let found = {
            let (lean, workspace, run, name) = (self.clone(), workspace.clone(), run.to_owned(), name.to_owned());
            self.scope.create_sender(move |found: Result<PathBuf, String>| {
                let path = match found {
                    Ok(path) => path,
                    Err(reason) => return deliver(Err(reason)),
                };
                // The server may have failed during the search.
                if let Status::Unavailable(reason) = workspace.status.get_untracked() {
                    return deliver(Err(format!("Lean is not available: {reason}")));
                }
                let question = Inspection::new(&run, &name, &path, &workspace.root);
                let lookup = Lookup { question, workspace: workspace.clone(), deliver: Box::new(deliver) };
                lean.lookups.borrow_mut().push(lookup);
                match workspace.status.get_untracked() {
                    Status::Off => lean.start(&workspace),
                    _ => lean.look_up(&run),
                }
            })
        };
        let (root, name) = (workspace.root.clone(), name.to_owned());
        thread::spawn(move || found(inspection::search(&root, &name, &live)));
    }

    /// Lemma does not wait for this any more.
    pub fn give_up(&self, run: &str) {
        let given_up = self.take(run);
        if let Some(lookup) = given_up {
            lookup.workspace.forget(&Asker::Lemma(run.to_owned()));
        }
    }

    fn take(&self, run: &str) -> Option<Lookup> {
        let mut lookups = self.lookups.borrow_mut();
        let at = lookups.iter().position(|lookup| lookup.question.run == run)?;
        Some(lookups.remove(at))
    }

    fn runs_of(&self, workspace: &Rc<Workspace>) -> Vec<String> {
        let lookups = self.lookups.borrow();
        let own = lookups.iter().filter(|lookup| Rc::ptr_eq(&lookup.workspace, workspace));
        own.map(|lookup| lookup.question.run.clone()).collect()
    }

    fn deliver(&self, run: &str, result: Result<runs::Inspection, String>) {
        if let Some(lookup) = self.take(run) {
            trace("lookup delivered", &format!("{run} {}", if result.is_ok() { "a goal" } else { "a reason" }));
            (lookup.deliver)(result);
        }
    }

    /// Ask Lean about a proof as its text is now.
    fn look_up(self: &Rc<Self>, run: &str) {
        self.step(run, |question, session| question.ask(session));
    }

    /// Go on with a question of Lemma's, if its session is there.
    fn step(self: &Rc<Self>, run: &str, act: impl FnOnce(&mut Inspection, &mut Session) -> Step) {
        let known = |lookup: &&Lookup| lookup.question.run == run;
        let about = |lookup: &Lookup| (lookup.workspace.clone(), lookup.question.file.clone());
        let Some((workspace, path)) = self.lookups.borrow().iter().find(known).map(about) else { return };
        if self.tab(&path).is_none() {
            self.end_other_visits(&path);
            self.visit(&workspace, &path);
        }
        let step = {
            let mut lookups = self.lookups.borrow_mut();
            let Some(lookup) = lookups.iter_mut().find(|lookup| lookup.question.run == run) else { return };
            workspace.session(|session| act(&mut lookup.question, session))
        };
        if let Some(Step::Done(result)) = step {
            self.deliver(run, result);
        }
    }

    /// Give the server a file that is in no tab, for a while.
    fn visit(self: &Rc<Self>, workspace: &Rc<Workspace>, path: &Path) {
        let Ok(file) = files::load(path) else { return };
        workspace.session(|session| {
            // Another text is another version, so that no answer about the
            // earlier one can pass for one about this.
            let version = session.file(path).map_or(0, |known| known.version + i64::from(known.text != file.text));
            session.hold(path, &file.text, version);
        });
        let now = Instant::now();
        workspace.visits.borrow_mut().insert(path.to_path_buf(), now);
        self.end_visit_later(workspace.clone(), path.to_path_buf(), now);
    }

    fn end_visit_later(self: &Rc<Self>, workspace: Rc<Workspace>, path: PathBuf, since: Instant) {
        let lean = self.clone();
        Timer::after(VISIT, move || {
            // It may have been asked about again, or opened in a tab.
            if workspace.visits.borrow().get(&path) != Some(&since) {
                return;
            }
            // Lean can take longer than this to get to the question.
            if lean.is_asked_about(&path) {
                return lean.end_visit_later(workspace, path, since);
            }
            workspace.end_visit(&path);
            lean.end_unused(&workspace);
        });
    }

    /// Lean runs a process for each file, so questions about one file after
    /// another would leave as many behind.
    fn end_other_visits(&self, path: &Path) {
        for workspace in self.workspaces.borrow().iter() {
            let mut over: Vec<PathBuf> = workspace.visits.borrow().keys().cloned().collect();
            over.retain(|visited| visited != path && !self.is_asked_about(visited));
            over.iter().for_each(|visited| workspace.end_visit(visited));
        }
    }

    /// Whether Lemma still waits for an answer about a file.
    fn is_asked_about(&self, path: &Path) -> bool {
        self.lookups.borrow().iter().any(|lookup| lookup.question.file == path)
    }

    /// Lean answered. A development build can keep the answer back here, to
    /// show that nothing which happens meanwhile gets into it.
    fn looked_up(self: &Rc<Self>, workspace: &Rc<Workspace>, run: String, asked: Asked, reply: Reply) {
        if Hold::Inspection.is_set(self.state.folder()) {
            let (lean, workspace) = (self.clone(), workspace.clone());
            Timer::after(Duration::from_millis(30), move || lean.looked_up(&workspace, run, asked, reply));
            return;
        }
        self.step(&run, |question, session| question.answer(session, &asked, reply));
    }
}

/// Close the file of a tab, and free what it owned once nothing moves in its
/// views any more.
fn let_go(lean: &LeanFile) {
    lean.file.close();
    let scope = lean.file.scope;
    Timer::after(Duration::from_secs(5), move || scope.dispose());
}

/// See to it that the server has the text of a tab, as it is now.
fn hand_over(lean: &Rc<LeanFile>) {
    if lean.is_foreign() {
        return;
    }
    let revision = lean.file.revision.get_untracked() as i64;
    lean.workspace.session(|session| session.hold(&lean.file.path(), &lean.file.text(), revision));
    lean.refresh();
}

/// Let a server end without waiting for it.
fn end(session: Option<Session>) {
    if let Some(session) = session {
        thread::spawn(move || session.stop(GOODBYE));
    }
}
