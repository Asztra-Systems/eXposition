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
//!
//! Typst is quick enough to typeset what is on the screen, saved or not. Every edit
//! asks for a build then, one runs at a time, and the next one takes the text as it
//! is by the time it starts.

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use exposition_workspace::builds::{BuildQueue, Finished, Ticket, Verdict};
use exposition_workspace::files::ContentHash;
use exposition_workspace::rehearsal::trace;
use exposition_workspace::state::{PaperId, State, Typesetting};
use exposition_workspace::tex::{
    Build, CancelFlag, Compiler, Diagnostic, Effort, Engine, Job, Outcome, Taken, Toolchain, Typesetter,
};
use exposition_workspace::typst;
use floem::prelude::*;

use crate::file::OpenFile;
use crate::sources::Sources;

/// Edits this close to each other are typeset together.
const GATHERING: Duration = Duration::from_millis(8);
/// How long typing rests before it is said that the text cannot be typeset. While
/// something is being written, much of it cannot.
const REST: Duration = Duration::from_millis(700);
/// How long someone types on in a text that cannot be typeset before words say that the
/// pages are out of date. Until then only the sign of the build does. In mathematics such a
/// stretch often lasts a second and rarely three, and words that come and go distract.
const LASTING: Duration = Duration::from_secs(3);
/// While typing goes on in a long paper, every build is of a text that is older by
/// the time it is done. Its pages are shown all the same if there were none for this
/// long, or they would stand still until the last letter.
const STANDSTILL: Duration = Duration::from_millis(400);
/// A build of Typst that takes longer is not waited for once there is a newer text.
/// Whatever it learned is lost then, so the next one is given twice as long.
const PATIENCE: Duration = Duration::from_secs(10);
const MOST_PATIENCE: Duration = Duration::from_secs(120);

#[cfg(test)]
thread_local! {
    /// Typesets in place of the real one, to have a build that is slow or fails when a
    /// test needs that.
    pub static STAND_IN: RefCell<Option<Arc<dyn Typesetter>>> = const { RefCell::new(None) };
    /// As if the program for Typst was not there.
    pub static IS_WITHOUT_TYPST: Cell<bool> = const { Cell::new(false) };
}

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
    /// None if its program was not there, which is looked for again with each build.
    engine: RefCell<Option<Arc<dyn Typesetter>>>,
    /// The same one, if it is LaTeX.
    latex: Option<Arc<Engine>>,
    pub is_typst: bool,
    /// What else is open.
    sources: Rc<Sources>,
    /// An edit is about to be typeset.
    is_gathering: Cell<bool>,
    edited_at: Cell<Option<Instant>>,
    started_at: Cell<Option<Instant>>,
    patience: Cell<Duration>,
    shown_at: Cell<Option<Instant>>,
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
    /// Since when no text in Typst could be typeset, so that the pages are of an earlier
    /// one. This is known at once. What is wrong waits for `REST`.
    pub failing_since: RwSignal<Option<Instant>>,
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

fn find_typst(state: &Arc<State>, sources: &Sources, path: &Path) -> Option<Arc<dyn Typesetter>> {
    #[cfg(test)]
    if IS_WITHOUT_TYPST.get() {
        return None;
    }
    let program = typst::locate()?;
    let folder = sources.folder.get_untracked();
    Some(Arc::new(typst::Engine::new(program, state, folder.as_deref(), path)))
}

impl Paper {
    /// Take an open file, all of which is saved, as the main document, and show
    /// its build, which may be there already.
    pub fn of(state: Arc<State>, file: Rc<OpenFile>, sources: Rc<Sources>, scope: Scope) -> Rc<Self> {
        let path = file.path();
        let typesetting = state.typesetting(&PaperId::of(&path));
        let is_typst = typst::is_document(&path);
        let latex = if is_typst { None } else { Toolchain::discover() };
        let latex = latex.map(|toolchain| Arc::new(Engine::new(toolchain, state.clone(), &path)));
        let engine: Option<Arc<dyn Typesetter>> = match &latex {
            Some(latex) => Some(latex.clone()),
            None if is_typst => find_typst(&state, &sources, &path),
            None => None,
        };
        #[cfg(test)]
        let engine = STAND_IN.with_borrow(Clone::clone).or(engine);
        let build_state = if engine.is_some() { BuildState::NotBuilt } else { BuildState::NoToolchain };
        let paper = Rc::new(Self {
            file,
            scope,
            state,
            engine: RefCell::new(engine),
            latex,
            is_typst,
            sources,
            is_gathering: Cell::default(),
            edited_at: Cell::default(),
            started_at: Cell::default(),
            patience: Cell::new(PATIENCE),
            shown_at: Cell::default(),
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
            failing_since: scope.create_rw_signal(None),
            typesetting: scope.create_rw_signal(typesetting),
            build: scope.create_rw_signal(None),
        });
        let source = Arc::from(paper.text());
        paper.main_written(paper.revision.get_untracked(), source, paper.hash());
        paper
    }

    /// The main document reached the disk.
    pub fn main_written(self: &Rc<Self>, revision: u64, source: Arc<str>, hash: ContentHash) {
        // Most of the time its pages are there already.
        if self.is_typst && self.job.borrow().is_some() {
            return self.see_whether_current();
        }
        self.follow(Job { revision, path: self.path(), source, hash, effort: Effort::Known, texts: Vec::new() });
    }

    /// An open file was edited. LaTeX waits for the save.
    pub fn edited(self: &Rc<Self>) {
        if !self.is_typst || !self.can_compile() {
            return;
        }
        trace("text changed", &format!("revision {}", self.file.log().revision()));
        self.edited_at.set(Some(Instant::now()));
        if self.is_gathering.replace(true) {
            return;
        }
        let paper = Rc::downgrade(self);
        Timer::after(GATHERING, move || {
            let Some(paper) = paper.upgrade() else { return };
            paper.is_gathering.set(false);
            if let Some(job) = paper.job_now().filter(|_| !paper.quitting.get()) {
                paper.follow_edit(job);
            }
        });
    }

    fn follow_edit(self: &Rc<Self>, job: Job) {
        if self.waits() {
            return self.see_whether_current();
        }
        self.request_build(job);
    }

    /// What to build: the text that was saved last, or for Typst what is on the
    /// screen.
    fn job_now(&self) -> Option<Job> {
        let mut job = self.job.borrow_mut();
        let job = job.as_mut()?;
        if self.is_typst {
            let main = self.file.on_screen();
            job.revision = self.file.log().revision();
            (job.path, job.source, job.hash) = (main.path, main.text, main.hash);
            job.texts = self.sources.on_screen();
        }
        Some(job.clone())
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
        // Typst keeps no file open, and notices by itself that one was changed.
        if self.is_typst {
            return;
        }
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
        let job = self.job_now().filter(|_| !self.is_typst);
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
        let (Some(engine), Some(job)) = (self.engine(), self.job_now()) else { return };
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
                Some(_) if newest == paper.shown.get() => {
                    // The newest may be one that failed, without that being said yet.
                    let is_failing =
                        paper.failing_since.get_untracked().is_some_and(|since| since.elapsed() >= LASTING);
                    paper.outdated.set(is_failing && matches!(paper.build_state.get_untracked(), BuildState::Built));
                }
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
        let Some(engine) = self.engine() else { return };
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
        if !self.can_compile() {
            // Nothing was built so far, so there is no job to go by.
            let (revision, source) = (self.revision.get_untracked(), Arc::from(self.text()));
            self.main_written(revision, source, self.hash());
        }
        if let Some(job) = self.job_now() {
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

    /// Whether the pages are known to be of an earlier text than the one on the screen,
    /// which could not be typeset, while nothing else has been said about it yet.
    pub fn is_behind(&self) -> bool {
        self.failing_since.with(Option::is_some) && self.build_state.with(|state| *state == BuildState::Built)
    }

    /// What it is written in.
    pub fn language(&self) -> &'static str {
        if self.is_typst { "Typst" } else { "LaTeX" }
    }

    /// What to do when nothing can typeset it.
    pub fn guidance(&self) -> &'static str {
        if self.is_typst { typst::GUIDANCE } else { exposition_workspace::tex::toolchain::GUIDANCE }
    }

    fn engine(&self) -> Option<Arc<dyn Typesetter>> {
        self.engine.borrow().clone()
    }

    /// Whether there is a program that typesets it.
    pub fn can_compile(&self) -> bool {
        self.engine.borrow().is_some()
    }

    /// The compilers to choose from.
    pub fn compilers(&self) -> Vec<Compiler> {
        let engine = self.latex.as_ref();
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
        let (Some(engine), Some(mut job)) = (self.engine(), self.job_now()) else { return };
        // Everything is saved, and what is given away is what is on disk.
        job.texts.clear();
        if self.waits() {
            // The pages in the window are the same then.
            self.request_build(job.clone());
        }
        let cancel = CancelFlag::default();
        self.taking.replace(cancel.clone()).cancel();
        self.is_overtaken.set(false);
        let (paper, ended) = (Rc::downgrade(self), cancel.clone());
        let taken = self.scope.create_sender(move |mut taken: std::io::Result<Option<Taken>>| {
            let Some(paper) = paper.upgrade() else { return };
            // The earlier version is the one on the screen. In Typst that can be of a text
            // that was never saved, which the engine keeps no pages of.
            if let Ok(Some(taken)) = &mut taken
                && paper.is_typst
                && !taken.errors.is_empty()
                && let Some(shown) = paper.build.get_untracked()
            {
                taken.pages = Some(shown.document.syntax().data().as_ref().to_vec());
            }
            if !ended.is_cancelled() || paper.is_overtaken.take() {
                then(taken);
            }
            // It may have compiled something that the window does not show.
            paper.see_whether_current();
        });
        std::thread::spawn(move || taken(engine.take(&job, &cancel)));
    }

    /// The main document as it was given to the typesetter last.
    pub fn tried(&self) -> Option<ContentHash> {
        self.job.borrow().as_ref().map(|job| job.hash)
    }

    /// Read everything that the compiler said last.
    pub fn read_output(&self, then: impl Fn(String) + 'static) {
        let (Some(engine), Some(job)) = (self.engine(), self.job.borrow().clone()) else { return };
        let read = self.scope.create_sender(then);
        std::thread::spawn(move || read(engine.said(&job)));
    }

    /// Compile no more, since this process is about to end, or do so after all.
    pub fn set_quitting(self: &Rc<Self>, quitting: bool) {
        self.quitting.set(quitting);
        if quitting {
            self.taking.borrow().cancel();
            self.cancel.borrow().cancel();
            // What was cancelled may take a moment to end.
            if let Some(engine) = self.engine() {
                std::thread::spawn(move || engine.rest());
            }
            return;
        }
        let job = self.job.borrow().clone();
        if let Some(job) = job {
            self.follow(job);
        }
    }

    fn request_build(self: &Rc<Self>, job: Job) {
        if !self.can_compile() {
            // Somebody may have put the program there since.
            let found = if self.is_typst { find_typst(&self.state, &self.sources, &self.path()) } else { None };
            if found.is_none() {
                return;
            }
            self.engine.replace(found);
            self.build_state.set(BuildState::NotBuilt);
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
            // To begin anew would take Typst longer than to finish.
            None if self.is_typst && self.started_at.get().is_some_and(|at| at.elapsed() < self.patience.get()) => {}
            None => {
                let cancel = self.cancel.borrow().clone();
                if self.is_typst && !cancel.is_cancelled() {
                    self.patience.set((self.patience.get() * 2).min(MOST_PATIENCE));
                }
                cancel.cancel();
            }
        }
    }

    fn start_build(self: &Rc<Self>, ticket: Ticket) {
        let (Some(engine), Some(job)) = (self.engine(), self.job_now()) else { return };
        self.started_at.set(Some(Instant::now()));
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

    /// Say what is wrong. In a text that is just being written that may be over with
    /// the next letter, so it can wait.
    fn failed(self: &Rc<Self>, errors: Rc<Vec<Diagnostic>>) {
        let state = BuildState::Failed(errors);
        let since = self.edited_at.get().filter(|_| self.is_typst).map_or(REST, |at| at.elapsed());
        let is_known = self.build_state.with_untracked(|state| matches!(state, BuildState::Failed(_)));
        if since >= REST || is_known {
            return self.build_state.set(state);
        }
        if self.failing_since.get_untracked().is_some_and(|failing| failing.elapsed() >= LASTING) {
            self.outdated.set(true);
        }
        let (paper, request) = (Rc::downgrade(self), self.requests.get());
        Timer::after(REST - since, move || {
            if let Some(paper) = paper.upgrade().filter(|paper| paper.requests.get() == request) {
                paper.build_state.set(state);
            }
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
        match result {
            Finished::Discarded => self.owed.set(self.owed.get().max(effort)),
            _ => self.patience.set(PATIENCE),
        }
        if self.is_typst && result == Finished::Failed && self.failing_since.with_untracked(Option::is_none) {
            // The pages are of another text from now on, which is no secret.
            self.failing_since.set(Some(Instant::now()));
        }
        let (verdict, next) = self.queue.borrow_mut().finished(ticket, result);
        if matches!(verdict, Verdict::Show | Verdict::Report) {
            self.outdated.set(false);
            self.shown.set(number);
            self.is_stopped.set(false);
        }
        match (verdict, outcome) {
            (Verdict::Show, Outcome::Built(build)) => {
                self.failing_since.set(None);
                self.shown_at.set(Some(Instant::now()));
                self.build_state.set(BuildState::Built);
                self.build.set(Some(build));
            }
            (_, Outcome::Built(build))
                if self.is_typst && self.shown_at.get().is_some_and(|at| at.elapsed() >= STANDSTILL) =>
            {
                self.shown_at.set(Some(Instant::now()));
                self.outdated.set(true);
                self.build.set(Some(build));
            }
            (Verdict::Report, Outcome::Failed(errors)) => {
                if earlier.is_some() {
                    self.build.set(earlier);
                }
                self.failed(Rc::new(errors));
            }
            _ => {}
        }
        match next {
            Some(next) => self.start_build(next),
            None => {
                if result == Finished::Discarded && !self.quitting.get() {
                    // The files changed while it ran, again and again.
                    if self.is_typst {
                        self.outdated.set(true);
                    }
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
