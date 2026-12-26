//! One open paper: a file that is typeset whenever it is saved.
//!
//! Builds run on threads of their own and carry the revision they were started
//! for, so a late one can be told apart.

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use exposition_workspace::builds::{BuildQueue, Finished, Ticket, Verdict};
use exposition_workspace::state::State;
use exposition_workspace::tex::{Build, CancelFlag, Diagnostic, Engine, Job, Outcome, Toolchain};
use floem::prelude::*;

use crate::file::{LAST_WRITE, OpenError, OpenFile};

/// How the newest build ended.
#[derive(Clone, Debug, PartialEq)]
pub enum BuildState {
    NoToolchain,
    NotBuilt,
    Built,
    Failed(Rc<Vec<Diagnostic>>),
}

pub struct Paper {
    file: Rc<OpenFile>,

    engine: Option<Arc<Engine>>,
    queue: RefCell<BuildQueue>,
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
    /// Open a file and show its build, which may be there already.
    pub fn open(state: Arc<State>, path: &Path) -> Result<Rc<Self>, OpenError> {
        let file = OpenFile::open(state.clone(), path, LAST_WRITE)?;
        let scope = file.scope;
        let engine = Toolchain::discover().map(|toolchain| Arc::new(Engine::new(toolchain, state, path)));
        let build_state = if engine.is_some() { BuildState::NotBuilt } else { BuildState::NoToolchain };
        let paper = Rc::new(Self {
            file,
            engine,
            queue: RefCell::default(),
            job: RefCell::default(),
            cancel: RefCell::default(),
            quitting: Cell::new(false),
            building: scope.create_rw_signal(false),
            build_state: scope.create_rw_signal(build_state),
            build: scope.create_rw_signal(None),
        });
        let weak = Rc::downgrade(&paper);
        paper.on_written(move |revision, source, hash| {
            if let Some(paper) = weak.upgrade() {
                paper.request_build(Job { revision, path: paper.path.clone(), source, hash, again: false });
            }
        });
        paper.request_build(Job {
            revision: 0,
            path: paper.path.clone(),
            source: Arc::from(paper.text()),
            hash: paper.hash(),
            again: false,
        });
        Ok(paper)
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
        let revision = job.revision;
        self.job.replace(Some(job));
        let ticket = self.queue.borrow_mut().request(revision);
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
            None => self.building.set(self.queue.borrow().is_busy()),
        }
    }
}
