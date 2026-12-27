//! The paper that is built: its main document, which is typeset whenever one of
//! the files it is made of is saved.
//!
//! What is built and what is edited are two things. The main document may lie
//! unopened behind a chapter, and a chapter that is saved makes new pages though
//! the main document stays as it is. Builds run on threads of their own and are
//! numbered by what asked for them, so a late one can be told apart.
//!
//! A researcher may rather say when to compile. Then a save only says whether
//! the pages are out of date, and so it is after a build that was stopped.

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use exposition_workspace::builds::{BuildQueue, Finished, Ticket, Verdict};
use exposition_workspace::files::ContentHash;
use exposition_workspace::state::{PaperId, State, Typesetting};
use exposition_workspace::tex::{
    Build, CancelFlag, Compiler, Diagnostic, Effort, Engine, Job, Outcome, Taken, Toolchain,
};
use floem::prelude::*;

use crate::file::OpenFile;

/// How the newest build ended.
#[derive(Clone, Debug, PartialEq)]
pub enum BuildState {
    NoToolchain,
    NotBuilt,
    Built,
    Failed(Rc<Vec<Diagnostic>>),
}

pub struct Paper {
    /// The main document, which is open like any other file.
    file: Rc<OpenFile>,
    /// Lives as long as this is the paper. The file may stay open after it.
    pub scope: Scope,

    state: Arc<State>,
    engine: Option<Arc<Engine>>,
    queue: RefCell<BuildQueue>,
    /// Counts what asked for a build.
    requests: Cell<u64>,
    /// Counts the times a build was looked up without asking for one.
    checks: Cell<u64>,
    /// Something was saved during a build that may have read it.
    is_unsure: Cell<bool>,
    /// More than usual was asked for, and no build has done it yet.
    owed: Cell<Effort>,
    /// A build was stopped. The next save starts one again.
    is_stopped: Cell<bool>,
    /// The running build was cancelled for a save, which asks for the next.
    made_way: Cell<bool>,
    /// The running build only fetches pages that are there already.
    is_fetching: Cell<bool>,
    /// The build that the window shows the outcome of. An export compiles as well,
    /// and so does Lemma, so the newest one may be another.
    shown: Cell<Option<i64>>,
    /// Stops what is made to be taken away.
    taking: RefCell<CancelFlag>,
    /// What is made to be taken away was cancelled for a save.
    is_overtaken: Cell<bool>,
    job: RefCell<Option<Job>>,
    cancel: RefCell<CancelFlag>,
    quitting: Cell<bool>,
    pub building: RwSignal<bool>,
    pub build_state: RwSignal<BuildState>,
    /// What is saved is not what was built last, and waits to be.
    pub outdated: RwSignal<bool>,
    pub typesetting: RwSignal<Typesetting>,
    /// The newest successful build, or pages of one from before the paper was
    /// opened.
    pub build: RwSignal<Option<Arc<Build>>>,
}

impl Deref for Paper {
    type Target = Rc<OpenFile>;

    fn deref(&self) -> &Self::Target {
        &self.file
    }
}

impl Paper {
    /// Take an open file, all of which is saved, as the main document, and show
    /// its build, which may be there already.
    pub fn of(state: Arc<State>, file: Rc<OpenFile>, scope: Scope) -> Rc<Self> {
        let typesetting = state.typesetting(&PaperId::of(&file.path()));
        let engine = Toolchain::discover();
        let engine = engine.map(|toolchain| Arc::new(Engine::new(toolchain, state.clone(), &file.path())));
        let build_state = if engine.is_some() { BuildState::NotBuilt } else { BuildState::NoToolchain };
        let paper = Rc::new(Self {
            file,
            scope,
            state,
            engine,
            queue: RefCell::default(),
            requests: Cell::default(),
            checks: Cell::default(),
            is_unsure: Cell::default(),
            owed: Cell::default(),
            is_stopped: Cell::default(),
            made_way: Cell::default(),
            is_fetching: Cell::default(),
            shown: Cell::default(),
            taking: RefCell::default(),
            is_overtaken: Cell::default(),
            job: RefCell::default(),
            cancel: RefCell::default(),
            quitting: Cell::new(false),
            building: scope.create_rw_signal(false),
            build_state: scope.create_rw_signal(build_state),
            outdated: scope.create_rw_signal(false),
            typesetting: scope.create_rw_signal(typesetting),
            build: scope.create_rw_signal(None),
        });
        let source = Arc::from(paper.text());
        paper.main_written(paper.revision.get_untracked(), source, paper.hash());
        paper
    }

    /// The main document reached the disk.
    pub fn main_written(self: &Rc<Self>, revision: u64, source: Arc<str>, hash: ContentHash) {
        self.follow(Job { revision, path: self.path(), source, hash, effort: Effort::Known });
    }

    /// Go by what is saved now: build it, or see whether that would be needed.
    fn follow(self: &Rc<Self>, job: Job) {
        self.is_stopped.set(false);
        if self.waits() && !self.is_compiling() && !self.made_way.get() {
            self.job.replace(Some(job));
            return self.see_whether_current();
        }
        self.request_build(job);
    }

    /// A source is about to be written. LaTeX keeps the main document open for as
    /// long as it runs, and Windows replaces no file that is open. What it makes of
    /// the text before is of no use anyway.
    pub fn make_way(&self) {
        if self.is_compiling() {
            self.made_way.set(true);
            self.cancel.borrow().cancel();
        }
        self.is_overtaken.set(true);
        self.taking.borrow().cancel();
    }

    /// It could not be written, so what is on disk is still what to build.
    pub fn resume(self: &Rc<Self>) {
        let job = self.job.borrow().clone();
        if let Some(job) = job.filter(|_| self.made_way.get()) {
            self.request_build(job);
        }
    }

    /// A build runs that may have read what is saved now as it was before.
    fn is_compiling(&self) -> bool {
        self.building.get_untracked() && !self.is_fetching.get()
    }

    /// Nothing is compiled until the researcher asks for it.
    fn waits(&self) -> bool {
        self.typesetting.get_untracked().by_hand || self.is_stopped.get()
    }

    /// Another file of the project reached the disk. Only a build knows what it
    /// read, so that is what says whether the pages are out of date.
    /// `is_typeset` says that it is of a kind most manuscripts are made of.
    pub fn other_written(self: &Rc<Self>, is_typeset: bool) {
        if is_typeset {
            self.is_stopped.set(false);
        }
        let job = self.job.borrow().clone();
        match job {
            // The build may have read it as it was before.
            Some(job) if is_typeset && (self.is_compiling() || self.made_way.get()) => self.request_build(job),
            _ => self.see_whether_current(),
        }
    }

    /// Build again if a file that the last build read is not what it was, or is
    /// there now when it was missing. This compiles nothing by itself. A paper that
    /// waits is only marked.
    pub fn see_whether_current(self: &Rc<Self>) {
        if self.building.get_untracked() {
            return self.is_unsure.set(true);
        }
        let (Some(engine), Some(job)) = (self.engine.clone(), self.job.borrow().clone()) else { return };
        let check = self.checks.get() + 1;
        self.checks.set(check);
        let paper = self.clone();
        let seen = self.scope.create_sender(move |newest: Option<i64>| {
            // A build that was asked for since knows better.
            if paper.checks.get() != check {
                return;
            }
            let Some(job) = paper.job.borrow().clone() else { return };
            let waits = paper.waits();
            match newest {
                Some(_) if newest == paper.shown.get() => paper.outdated.set(false),
                // Until those are here, the pages in the window are the old ones.
                Some(_) => {
                    paper.request_build(job);
                    paper.is_fetching.set(true);
                }
                None if waits => {
                    paper.outdated.set(true);
                    if paper.build.with_untracked(Option::is_none) {
                        paper.show_last_good(job);
                    }
                }
                None => paper.request_build(job),
            }
        });
        std::thread::spawn(move || seen(engine.newest(&job)));
    }

    /// The pages to read until the first build.
    fn show_last_good(self: &Rc<Self>, job: Job) {
        let Some(engine) = self.engine.clone() else { return };
        let paper = self.clone();
        let found = self.scope.create_sender(move |build| {
            if paper.build.with_untracked(Option::is_none) {
                paper.build.set(build);
            }
        });
        std::thread::spawn(move || found(engine.last_good(&job, &CancelFlag::default())));
    }

    /// Build what was saved last, with more effort than after a save.
    pub fn compile(self: &Rc<Self>, effort: Effort) {
        self.save();
        let job = self.job.borrow().clone();
        if let Some(job) = job {
            self.request_build(Job { effort, ..job });
        }
    }

    /// Stop the build that runs, until something is saved again.
    pub fn stop(&self) {
        if self.building.get_untracked() {
            self.made_way.set(false);
            self.is_stopped.set(true);
            self.cancel.borrow().cancel();
        }
        self.taking.borrow().cancel();
    }

    /// The compiler this paper is typeset with, and whether its main document
    /// says so itself.
    pub fn compiler(&self) -> (Compiler, bool) {
        let named = self.job.borrow().as_ref().and_then(|job| Compiler::named_in(&job.source));
        let chosen = self.typesetting.get_untracked().compiler;
        (chosen.or(named).unwrap_or_default(), chosen.is_none() && named.is_some())
    }

    /// Whether there is a LaTeX installation.
    pub fn can_compile(&self) -> bool {
        self.engine.is_some()
    }

    /// The compilers to choose from.
    pub fn compilers(&self) -> Vec<Compiler> {
        let engine = self.engine.as_ref();
        Compiler::ALL.into_iter().filter(|one| engine.is_some_and(|engine| engine.has(*one))).collect()
    }

    /// Typeset this paper with another compiler from now on. What its document
    /// says is not chosen again, so a later change there still counts.
    pub fn choose_compiler(self: &Rc<Self>, compiler: Compiler) {
        let named = self.job.borrow().as_ref().and_then(|job| Compiler::named_in(&job.source));
        let compiler = (compiler != named.unwrap_or_default()).then_some(compiler);
        self.set_typesetting(Typesetting { compiler, ..self.typesetting.get_untracked() });
        let job = self.job.borrow().clone();
        job.into_iter().for_each(|job| self.request_build(job));
    }

    pub fn set_by_hand(self: &Rc<Self>, by_hand: bool) {
        self.set_typesetting(Typesetting { by_hand, ..self.typesetting.get_untracked() });
        if !by_hand {
            self.is_stopped.set(false);
            self.see_whether_current();
        }
    }

    fn set_typesetting(&self, wanted: Typesetting) {
        // It holds for as long as the paper is open, whether it can be kept or not.
        let _ = self.state.set_typesetting(&PaperId::of(&self.path()), wanted);
        self.typesetting.set(wanted);
    }

    /// The pages of what is saved now, and what they are made of, for someone who
    /// takes them away. `then` gets nothing if the paper changed meanwhile, and is
    /// not called at all if this was stopped or something else is taken.
    pub fn take(self: &Rc<Self>, then: impl Fn(std::io::Result<Option<Taken>>) + 'static) {
        let (Some(engine), Some(job)) = (self.engine.clone(), self.job.borrow().clone()) else { return };
        if self.waits() {
            // The pages in the window are the same then.
            self.request_build(job.clone());
        }
        let cancel = CancelFlag::default();
        self.taking.replace(cancel.clone()).cancel();
        self.is_overtaken.set(false);
        let (paper, ended) = (Rc::downgrade(self), cancel.clone());
        let taken = self.scope.create_sender(move |taken| {
            let Some(paper) = paper.upgrade() else { return };
            if !ended.is_cancelled() || paper.is_overtaken.take() {
                then(taken);
            }
            // It may have compiled something that the window does not show.
            paper.see_whether_current();
        });
        std::thread::spawn(move || taken(engine.take(&job, &cancel)));
    }

    /// Read everything that the compiler said last.
    pub fn read_output(&self, then: impl Fn(String) + 'static) {
        let (Some(engine), Some(job)) = (self.engine.clone(), self.job.borrow().clone()) else { return };
        let read = self.scope.create_sender(then);
        std::thread::spawn(move || read(engine.said(&job)));
    }

    /// Compile no more, since this process is about to end, or do so after all.
    pub fn set_quitting(self: &Rc<Self>, quitting: bool) {
        self.quitting.set(quitting);
        if quitting {
            self.taking.borrow().cancel();
            return self.cancel.borrow().cancel();
        }
        let job = self.job.borrow().clone();
        if let Some(job) = job {
            self.follow(job);
        }
    }

    fn request_build(self: &Rc<Self>, job: Job) {
        if self.engine.is_none() {
            return;
        }
        self.owed.set(self.owed.get().max(job.effort));
        self.is_stopped.set(false);
        self.is_fetching.set(false);
        self.made_way.set(false);
        self.job.replace(Some(Job { effort: Effort::Known, ..job }));
        self.checks.set(self.checks.get() + 1);
        self.requests.set(self.requests.get() + 1);
        let ticket = self.queue.borrow_mut().request(self.requests.get());
        match ticket {
            Some(ticket) => self.start_build(ticket),
            None => self.cancel.borrow().cancel(),
        }
    }

    fn start_build(self: &Rc<Self>, ticket: Ticket) {
        let (Some(engine), Some(job)) = (self.engine.clone(), self.job.borrow().clone()) else { return };
        let effort = self.owed.take();
        let job = Job { effort, ..job };
        let cancel = CancelFlag::default();
        if self.quitting.get() || self.is_stopped.get() {
            cancel.cancel();
        }
        self.cancel.replace(cancel.clone());
        self.building.set(true);
        let paper = self.clone();
        let finished = self.scope.create_sender(move |(run, earlier)| paper.built(ticket, effort, run, earlier));
        let bare = self.build.with_untracked(Option::is_none);
        std::thread::spawn(move || {
            let run = engine.run_numbered(&job, &cancel);
            let failed = matches!(run.0, Outcome::Failed(_));
            let earlier = (bare && failed).then(|| engine.last_good(&job, &cancel)).flatten();
            finished((run, earlier));
        });
    }

    /// `earlier` are pages to read meanwhile when there are none and the build
    /// failed.
    fn built(
        self: &Rc<Self>,
        ticket: Ticket,
        effort: Effort,
        run: (Outcome, Option<i64>),
        earlier: Option<Arc<Build>>,
    ) {
        let (outcome, number) = run;
        let result = match outcome {
            Outcome::Built(_) => Finished::Built,
            Outcome::Failed(_) => Finished::Failed,
            Outcome::Discarded => Finished::Discarded,
        };
        if result == Finished::Discarded {
            self.owed.set(self.owed.get().max(effort));
        }
        let (verdict, next) = self.queue.borrow_mut().finished(ticket, result);
        if matches!(verdict, Verdict::Show | Verdict::Report) {
            self.outdated.set(false);
            self.shown.set(number);
            self.is_stopped.set(false);
        }
        match (verdict, outcome) {
            (Verdict::Show, Outcome::Built(build)) => {
                self.build_state.set(BuildState::Built);
                self.build.set(Some(build));
            }
            (Verdict::Report, Outcome::Failed(errors)) => {
                if earlier.is_some() {
                    self.build.set(earlier);
                }
                self.build_state.set(BuildState::Failed(Rc::new(errors)));
            }
            _ => {}
        }
        match next {
            Some(next) => self.start_build(next),
            None => {
                if result == Finished::Discarded && !self.quitting.get() {
                    // The main document may not be what is open here.
                    self.file.look_at_disk();
                }
                self.building.set(self.queue.borrow().is_busy());
                if result == Finished::Discarded && self.is_stopped.get() {
                    self.owed.take();
                    self.outdated.set(true);
                    let job = self.job.borrow().clone();
                    if let Some(job) = job.filter(|_| self.build.with_untracked(Option::is_none)) {
                        self.show_last_good(job);
                    }
                }
                if self.made_way.get() && self.waits() {
                    // Until the save gets there.
                    self.outdated.set(true);
                }
                if self.is_unsure.take() {
                    self.see_whether_current();
                }
            }
        }
    }
}
