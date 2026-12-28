//! Keeping the history of the project that is open.
//!
//! What is saved here is kept as it is saved. This looks after the rest: what
//! other programs did, what is moved and deleted, and where one stretch of
//! writing ends. None of it is waited for.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use exposition_workspace::history::preview::{self, Recent};
use exposition_workspace::history::restore::Interrupted;
use exposition_workspace::history::{self, Context, Timeline};
use exposition_workspace::state::PaperId;
use exposition_workspace::tex::CancelFlag;
use floem::prelude::*;

use crate::shell::Shell;

/// How often old versions are thinned out while the window stays open.
const THINNING: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub struct Tracking {
    /// Stops what goes through the project.
    look: RefCell<CancelFlag>,
    is_looking: Cell<bool>,
    /// Something may have changed since it began.
    is_wanted: Cell<bool>,
    thinned: Cell<Option<Instant>>,
    /// The restore that was cut short and that was told of.
    told: Cell<Option<i64>>,
    /// Held while an earlier version is typeset. There is one at a time.
    pub typesetting: Arc<Mutex<()>>,
    /// Pages of versions that were looked at last.
    pub recent: Arc<Recent>,
}

/// What was found by going through a project.
struct Seen {
    is_whole: bool,
    interrupted: Option<Interrupted>,
}

impl Shell {
    /// Say once when the history cannot be written, and clear away what previews
    /// left behind. Called once.
    pub fn begin_tracking(self: &Rc<Self>) {
        self.hear_of_gaps();
        let folder = self.state.folder().to_path_buf();
        std::thread::spawn(move || preview::clean(&folder));
        let (shell, session) = (Rc::downgrade(self), self.session);
        self.scope.create_effect(move |_| {
            if let Some(session) = session.get() {
                session.paper.typesetting.track();
            }
            if let Some(shell) = shell.upgrade() {
                Effect::untrack(|| shell.tell_context());
            }
        });
    }

    fn hear_of_gaps(self: &Rc<Self>) {
        let shell = Rc::downgrade(self);
        let told = self.scope.create_sender(move |reason: String| {
            let Some(shell) = shell.upgrade() else { return };
            shell.hear_of_gaps();
            shell.trouble.set(Some(format!(
                "{reason} Your files are saved as usual. Versions go on once it can be written again."
            )));
        });
        let told = Mutex::new(Some(told));
        self.state.on_gap(move |reason| {
            if let Some(told) = told.lock().ok().and_then(|mut told| told.take()) {
                told(reason);
            }
        });
    }

    /// Say what the next version is typeset from.
    pub fn tell_context(&self) {
        let Some(timeline) = self.state.tracked() else { return };
        let session = self.session.get_untracked();
        timeline.set_context(Context {
            main: session.as_ref().and_then(|session| timeline.name(&session.paper.path())),
            typesetting: session.map(|session| session.paper.typesetting.get_untracked()).unwrap_or_default(),
        });
    }

    /// Keep the history of this project from now on.
    pub fn track(self: &Rc<Self>, folder: Option<&Path>) {
        self.tracking.look.borrow().cancel();
        self.tracking.is_wanted.set(false);
        self.tracking.told.set(None);
        self.state.track(folder);
        self.tell_context();
        self.look_through();
    }

    /// Everything is saved and this stretch of writing is over.
    pub fn end_stretch(&self) {
        if let Some(timeline) = self.state.tracked() {
            self.state.note_gap(timeline.close());
        }
    }

    /// The paper that is open. Builds know what it is made of.
    pub fn paper_id(&self) -> Option<PaperId> {
        Some(PaperId::of(&self.session.get_untracked()?.paper.path()))
    }

    /// See what other programs did in the project, or keep all of it if this is the
    /// first time.
    pub fn look_through(self: &Rc<Self>) {
        let Some(timeline) = self.state.tracked() else { return };
        if self.tracking.is_looking.replace(true) {
            return self.tracking.is_wanted.set(true);
        }
        let cancel = CancelFlag::default();
        self.tracking.look.replace(cancel.clone());
        let is_thinned = self.tracking.thinned.get().is_some_and(|when| when.elapsed() < THINNING);
        if !is_thinned {
            self.tracking.thinned.set(Some(Instant::now()));
        }
        let (shell, of) = (self.clone(), timeline.clone());
        let seen = self.scope.create_sender(move |seen: Option<Seen>| {
            shell.tracking.is_looking.set(false);
            let is_here = shell.state.tracked().is_some_and(|now| Arc::ptr_eq(&now, &of));
            if shell.tracking.is_wanted.take() || !is_here {
                shell.look_through();
            }
            if let Some(seen) = seen.filter(|_| is_here) {
                shell.looked_through(&of, seen);
            }
        });
        let (state, paper) = (self.state.clone(), self.paper_id());
        std::thread::spawn(move || {
            let look = || -> history::Result<Seen> {
                let inputs = paper.map(|paper| state.inputs_of(&paper)).unwrap_or_default();
                let is_whole = timeline.observe(&inputs, || cancel.is_cancelled())?;
                if is_whole && !is_thinned {
                    timeline.history.thin()?;
                }
                Ok(Seen { is_whole, interrupted: timeline.interrupted()? })
            };
            seen(state.note_gap(look()));
        });
    }

    fn looked_through(self: &Rc<Self>, timeline: &Arc<Timeline>, seen: Seen) {
        if let Some(past) = self.past.get_untracked() {
            past.refresh();
        }
        let is_new = |one: &Interrupted| self.tracking.told.get() != Some(one.number);
        if let Some(interrupted) = seen.interrupted.filter(|one| seen.is_whole && is_new(one)) {
            // A question that is open already waits for its answer first.
            if self.over.with_untracked(Option::is_none) {
                self.tracking.told.set(Some(interrupted.number));
                self.tell_of_interrupted(timeline, interrupted);
            }
        }
    }
}
