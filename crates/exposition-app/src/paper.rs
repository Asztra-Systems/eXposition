//! The paper that is built: its main document, which is typeset whenever one of
//! the files it is made of is saved.
//!
//! What is built and what is edited are two things. The main document may lie
//! unopened behind a chapter, and a chapter that is saved makes new pages though
//! the main document stays as it is. Builds run on threads of their own and are
//! numbered by what asked for them, so a late one can be told apart.

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use exposition_workspace::builds::{BuildQueue, Finished, Ticket, Verdict};
use exposition_workspace::files::ContentHash;
use exposition_workspace::project::Kind;
use exposition_workspace::state::State;
use exposition_workspace::tex::{Build, CancelFlag, Diagnostic, Engine, Job, Outcome, Toolchain};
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

    engine: Option<Arc<Engine>>,
    queue: RefCell<BuildQueue>,
    /// Counts what asked for a build.
    requests: Cell<u64>,
    /// Counts the times a build was looked up without asking for one.
    checks: Cell<u64>,
    /// Something was saved during a build that may have read it.
    is_unsure: Cell<bool>,
    job: RefCell<Option<Job>>,
    cancel: RefCell<CancelFlag>,
    quitting: Cell<bool>,
    pub building: RwSignal<bool>,
    pub build_state: RwSignal<BuildState>,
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
        let engine = Toolchain::discover().map(|toolchain| Arc::new(Engine::new(toolchain, state, &file.path())));
        let build_state = if engine.is_some() { BuildState::NotBuilt } else { BuildState::NoToolchain };
        let paper = Rc::new(Self {
            file,
            scope,
            engine,
            queue: RefCell::default(),
            requests: Cell::default(),
            checks: Cell::default(),
            is_unsure: Cell::default(),
            job: RefCell::default(),
            cancel: RefCell::default(),
            quitting: Cell::new(false),
            building: scope.create_rw_signal(false),
            build_state: scope.create_rw_signal(build_state),
            build: scope.create_rw_signal(None),
        });
        let source = Arc::from(paper.text());
        paper.main_written(paper.revision.get_untracked(), source, paper.hash());
        paper
    }

    /// The main document reached the disk.
    pub fn main_written(self: &Rc<Self>, revision: u64, source: Arc<str>, hash: ContentHash) {
        self.request_build(Job { revision, path: self.path(), source, hash, again: false });
    }

    /// Another file of the project reached the disk. Only a build knows what it
    /// read, so that is what says whether the pages are out of date.
    pub fn other_written(self: &Rc<Self>, kind: Kind) {
        let job = self.job.borrow().clone();
        match job {
            // It is part of most manuscripts, and the build may have read it as it
            // was before.
            Some(job) if self.building.get_untracked() && kind == Kind::Tex => self.request_build(job),
            _ => self.see_whether_current(),
        }
    }

    /// Build again if a file that the last build read is not what it was, or is
    /// there now when it was missing. This compiles nothing by itself.
    pub fn see_whether_current(self: &Rc<Self>) {
        if self.building.get_untracked() {
            return self.is_unsure.set(true);
        }
        let (Some(engine), Some(job)) = (self.engine.clone(), self.job.borrow().clone()) else { return };
        let check = self.checks.get() + 1;
        self.checks.set(check);
        let paper = self.clone();
        let seen = self.scope.create_sender(move |is_current: bool| {
            // A build that was asked for since knows better.
            if !is_current && paper.checks.get() == check {
                let job = paper.job.borrow().clone();
                job.into_iter().for_each(|job| paper.request_build(job));
            }
        });
        std::thread::spawn(move || seen(engine.is_current(&job)));
    }

    /// Build what was saved last once more.
    pub fn rebuild(self: &Rc<Self>) {
        self.save();
        let job = self.job.borrow().clone();
        if let Some(job) = job {
            self.request_build(Job { again: true, ..job });
        }
    }

    /// Compile no more, since this process is about to end, or do so after all.
    pub fn set_quitting(self: &Rc<Self>, quitting: bool) {
        self.quitting.set(quitting);
        if quitting {
            return self.cancel.borrow().cancel();
        }
        let job = self.job.borrow().clone();
        if let Some(job) = job {
            self.request_build(job);
        }
    }

    fn request_build(self: &Rc<Self>, job: Job) {
        if self.engine.is_none() {
            return;
        }
        self.job.replace(Some(job));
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
        let cancel = CancelFlag::default();
        if self.quitting.get() {
            cancel.cancel();
        }
        self.cancel.replace(cancel.clone());
        self.building.set(true);
        let paper = self.clone();
        let finished = self.scope.create_sender(move |(outcome, earlier)| paper.built(ticket, outcome, earlier));
        let bare = self.build.with_untracked(Option::is_none);
        std::thread::spawn(move || {
            let outcome = engine.run(&job, &cancel);
            let failed = matches!(outcome, Outcome::Failed(_));
            let earlier = (bare && failed).then(|| engine.last_good(&job, &cancel)).flatten();
            finished((outcome, earlier));
        });
    }

    /// `earlier` are pages to read meanwhile when there are none and the build
    /// failed.
    fn built(self: &Rc<Self>, ticket: Ticket, outcome: Outcome, earlier: Option<Arc<Build>>) {
        let result = match outcome {
            Outcome::Built(_) => Finished::Built,
            Outcome::Failed(_) => Finished::Failed,
            Outcome::Discarded => Finished::Discarded,
        };
        let (verdict, next) = self.queue.borrow_mut().finished(ticket, result);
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
                if self.is_unsure.take() {
                    self.see_whether_current();
                }
            }
        }
    }
}
