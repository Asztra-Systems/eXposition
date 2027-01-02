//! Bringing an earlier version back, giving versions names, and recovering one into
//! a folder of its own.
//!
//! What would be done is shown first and agreed to once. Then everything that is
//! open is saved, nothing of it is written until the files are back, and each open
//! file takes over what is on disk as one edit.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::files;
use exposition_workspace::history::policy::is_written;
use exposition_workspace::history::restore::{Interrupted, Obstacle, Outcome, Plan, Scope as What, Step, write_file};
use exposition_workspace::history::{Author, Timeline, Version, fold};
use exposition_workspace::os;
use exposition_workspace::project::is_within;
use exposition_workspace::state::{Lock, PaperId, State};
use floem::AnyView;
use floem::prelude::*;
use floem::views::{PlaceholderTextClass, TextInput};

use crate::explorer::{choose, folder_name};
use crate::file::OpenFile;
use crate::opening::is_typeset;
use crate::over::{Over, Question, sheet, stop_button};
use crate::panes::{Kind, OpenDocument};
use crate::paper::BuildState;
use crate::past::{called, moment, people};
use crate::shell::Shell;
use crate::start::shortened;
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, icon, press_button, quiet_scroll, spacer, text};

/// How often it is seen whether Lemma is done.
const PATIENCE: Duration = Duration::from_millis(700);
const WIDTH: f64 = 480.0;

#[derive(Clone)]
pub enum Phase {
    Looking,
    /// It can be agreed to, or says why it cannot be done here. `is_other` tells
    /// that something changed since it was shown before.
    Ready {
        plan: Rc<Plan>,
        is_other: bool,
    },
    /// Lemma is at work in this project.
    Busy(Rc<Plan>),
    Writing,
    Refused(String),
}

pub struct Restoring {
    timeline: Arc<Timeline>,
    version: Rc<Version>,
    what: What,
    pub phase: RwSignal<Phase>,
    turn: Cell<u64>,
    /// The restore that was cut short and that this takes back.
    ends: Option<i64>,
}

impl Restoring {
    /// It cannot be put away while files are written.
    pub fn is_writing(&self) -> bool {
        matches!(self.phase.get_untracked(), Phase::Writing)
    }

    fn called(&self) -> String {
        called(self.version.name.as_deref(), self.version.made)
    }

    /// The same with its time, since two can have one name.
    fn dated(&self) -> String {
        let when = self.version.name.as_ref().map(|_| format!(" of {}", moment(self.version.made)));
        self.called() + &when.unwrap_or_default()
    }
}

/// What came of it, with the bytes of the files that are open.
struct Done {
    outcome: Outcome,
    opened: Vec<(PathBuf, Vec<u8>)>,
}

/// Keep other windows and Lemma from the files that are not open here. None of them
/// is written if somebody has one.
fn reserve(state: &State, timeline: &Timeline, steps: &[Step], own: &[PathBuf]) -> Result<Vec<Lock>, String> {
    let mut locks = Vec::new();
    for step in steps {
        let path = timeline.path(&step.path);
        let id = PaperId::of(&path);
        let lock = state.paper_lock(&id);
        // One that was never open has none.
        if own.iter().any(|own| PaperId::of(own) == id) || !lock.exists() {
            continue;
        }
        match Lock::try_take(&lock) {
            Ok(Some(lock)) => locks.push(lock),
            _ => return Err(format!("{} is open in another window. Close it there first.", step.path)),
        }
    }
    Ok(locks)
}

impl Shell {
    /// Every file of the project that is open.
    pub fn open_files(&self) -> Vec<Rc<OpenFile>> {
        let sources = self.sources.list.get_untracked().into_iter().map(|source| source.file.clone());
        let lean = self.lean.files.get_untracked().into_iter().map(|lean| lean.file.clone());
        sources.chain(lean).collect()
    }

    /// Show what bringing this back would do, and do it if that is agreed to.
    pub fn ask_to_restore(self: &Rc<Self>, version: &Rc<Version>, what: What) {
        self.restore_with(version, what, None);
    }

    fn restore_with(self: &Rc<Self>, version: &Rc<Version>, what: What, ends: Option<i64>) {
        let Some(timeline) = self.state.tracked() else { return };
        let phase = self.scope.create_rw_signal(Phase::Looking);
        let restoring =
            Rc::new(Restoring { timeline, version: version.clone(), what, phase, turn: Cell::default(), ends });
        self.show_over(Over::Restore(restoring.clone()));
        self.look_at_plan(&restoring, None);
    }

    /// Whether this is still what is asked.
    fn is_asking(&self, restoring: &Rc<Restoring>) -> bool {
        self.over.with_untracked(|over| matches!(over, Some(Over::Restore(now)) if Rc::ptr_eq(now, restoring)))
    }

    /// See what would be done. `before` is what was shown already.
    fn look_at_plan(self: &Rc<Self>, restoring: &Rc<Restoring>, before: Option<Rc<Plan>>) {
        if let Some(file) = self.at_risk().first() {
            let name = self.sources.name(&file.path());
            let reason = format!("{name} cannot be saved now, so nothing can be restored over it. See to it first.");
            return restoring.phase.set(Phase::Refused(reason));
        }
        let turn = restoring.turn.get() + 1;
        restoring.turn.set(turn);
        let (shell, asked) = (self.clone(), restoring.clone());
        let is_talking = self.is_lemma_at_work();
        let seen = self.scope.create_sender(move |seen: Result<(Plan, bool), String>| {
            if asked.turn.get() != turn || !shell.is_asking(&asked) {
                return;
            }
            match seen {
                Err(reason) => asked.phase.set(Phase::Refused(reason)),
                Ok((plan, is_busy)) => {
                    let is_other = before.as_ref().is_some_and(|before| **before != plan);
                    let plan = Rc::new(plan);
                    if is_busy || is_talking {
                        // Its buttons stay as they are while nothing is another.
                        let is_told = asked.phase.with_untracked(|now| matches!(now, Phase::Busy(now) if *now == plan));
                        if !is_told {
                            asked.phase.set(Phase::Busy(plan.clone()));
                        }
                        shell.wait_for_lemma(&asked, turn, plan);
                    } else {
                        asked.phase.set(Phase::Ready { plan, is_other });
                    }
                }
            }
        });
        let (state, timeline, what) = (self.state.clone(), restoring.timeline.clone(), restoring.what.clone());
        let (version, paper) = (restoring.version.number, self.paper_id());
        std::thread::spawn(move || {
            let inputs = paper.map(|paper| state.inputs_of(&paper)).unwrap_or_default();
            let look = || -> Result<(Plan, bool), String> {
                timeline.observe(&inputs, || false).map_err(|error| error.to_string())?;
                let plan = timeline.plan(version, &what).map_err(|error| error.to_string())?;
                let is_busy = state.is_worked_on(&timeline.root).map_err(|error| error.to_string())?;
                Ok((plan, is_busy))
            };
            seen(look().map_err(|reason| format!("Nothing was changed. {reason}")));
        });
    }

    fn wait_for_lemma(self: &Rc<Self>, restoring: &Rc<Restoring>, turn: u64, plan: Rc<Plan>) {
        let (shell, asked) = (self.clone(), restoring.clone());
        Timer::after(PATIENCE, move || {
            if asked.turn.get() == turn && shell.is_asking(&asked) {
                shell.look_at_plan(&asked, Some(plan));
            }
        });
    }

    fn stop_lemma(&self) {
        if let Some(root) = self.sources.folder.get_untracked() {
            self.assistant.pause_for(&root);
        }
    }

    /// Do what was agreed to.
    fn restore(self: &Rc<Self>, restoring: &Rc<Restoring>, plan: &Rc<Plan>) {
        if !self.is_asking(restoring) || restoring.is_writing() {
            return;
        }
        // Lemma may have begun on the project since this was shown.
        if !self.at_risk().is_empty() || self.is_lemma_at_work() {
            return self.look_at_plan(restoring, Some(plan.clone()));
        }
        restoring.turn.set(restoring.turn.get() + 1);
        restoring.phase.set(Phase::Writing);
        let timeline = restoring.timeline.clone();
        let is_meant = |file: &Rc<OpenFile>| {
            let name = timeline.name(&file.path()).map(|name| fold(&name));
            name.is_some_and(|name| plan.steps.iter().any(|step| fold(&step.path) == name))
        };
        let open: Vec<Rc<OpenFile>> = self.open_files().into_iter().filter(is_meant).collect();
        open.iter().for_each(|file| file.leave());
        let is_printed = plan.steps.iter().any(|step| is_printed(&step.path));
        let session = self.session.get_untracked();
        if let Some(session) = session.as_ref().filter(|_| is_printed) {
            session.paper.make_way();
        }
        let own: Vec<PathBuf> = self.open_files().iter().map(|file| file.path()).collect();
        let (shell, asked, agreed, files) = (self.clone(), restoring.clone(), plan.clone(), open.clone());
        let done = self.scope.create_sender(move |done: Done| shell.restored(&asked, &agreed, &files, done));
        let (state, paper, plan) = (self.state.clone(), self.paper_id(), (**plan).clone());
        let opened: Vec<PathBuf> = open.iter().map(|file| file.path()).collect();
        std::thread::spawn(move || {
            let act = || {
                let _locks = match reserve(&state, &timeline, &plan.steps, &own) {
                    Ok(locks) => locks,
                    Err(reason) => return Outcome::Refused(reason),
                };
                match state.is_worked_on(&timeline.root) {
                    Ok(false) => {}
                    // The plan is shown again, and says so.
                    Ok(true) => return Outcome::Changed(plan.clone()),
                    Err(error) => return Outcome::Refused(error.to_string()),
                }
                let inputs = paper.map(|paper| state.inputs_of(&paper)).unwrap_or_default();
                timeline.restore(&plan, &inputs, write_file)
            };
            let outcome = act();
            let is_written = matches!(outcome, Outcome::Done(_) | Outcome::Stopped(_));
            let opened = opened.into_iter().filter(|_| is_written);
            let opened = opened.filter_map(|path| Some((path.clone(), std::fs::read(path).ok()?))).collect();
            done(Done { outcome, opened });
        });
    }

    fn restored(self: &Rc<Self>, restoring: &Rc<Restoring>, plan: &Rc<Plan>, open: &[Rc<OpenFile>], done: Done) {
        let Done { outcome, opened } = done;
        let written: Vec<String> = match &outcome {
            Outcome::Done(_) => plan.steps.iter().map(|step| fold(&step.path)).collect(),
            Outcome::Stopped(stopped) => stopped.written.iter().map(|path| fold(path)).collect(),
            _ => Vec::new(),
        };
        let is_done = |path: &Path| restoring.timeline.name(path).is_some_and(|name| written.contains(&fold(&name)));
        let mut again = Vec::new();
        for file in open {
            let path = file.path();
            let bytes = opened.iter().find(|(known, _)| *known == path).map(|(_, bytes)| bytes.clone());
            match bytes.filter(|_| is_done(&path)) {
                Some(bytes) => {
                    let restored = files::decode(bytes);
                    if !restored.is_some_and(|restored| file.take_over(&restored, Author::Restored)) {
                        if file.is_only_gone() {
                            // What is open next would offer it.
                            file.forget_unsaved();
                        }
                        file.stay();
                        again.push(file);
                    }
                }
                None => {
                    file.stay();
                    file.look_at_disk();
                }
            }
        }
        let has_written = !written.is_empty();
        if has_written && open.len() < plan.steps.len() {
            // It knows files that are not open only from reading them earlier.
            self.retire_servers();
        }
        for file in again {
            if !self.open_anew(&file.path()) {
                // Its text is not that of the file any more, so it is asked which one stays.
                file.look_at_disk();
            }
        }
        self.build_restored(plan, open, &written);
        if has_written {
            self.tree.refresh(self.scope);
            self.record();
            // Nothing that Lemma has read counts for what is there now.
            self.assistant.forget_revisions(&restoring.timeline.root);
        }
        match outcome {
            Outcome::Done(number) => {
                if let Some(ended) = restoring.ends {
                    self.end_interrupted(&restoring.timeline, ended);
                }
                self.close_over();
                let from = restoring.called();
                let what = match &restoring.what {
                    What::File(path) => format!("{path} is as it was in {from}."),
                    What::Project => format!("The project is as it was in {from}."),
                    What::Files(_) if plan.staying.is_empty() => {
                        "The files are as they were before the restore.".into()
                    }
                    What::Files(_) => {
                        format!(
                            "The files are as they were before the restore, but {} still there.",
                            are(&plan.staying)
                        )
                    }
                };
                let text = format!("{what} What it was until now is kept as “Before restore”.");
                match self.past.get_untracked() {
                    Some(past) => {
                        past.refresh();
                        past.choose(number);
                        past.say(text);
                    }
                    None => self.say(text),
                }
            }
            Outcome::Changed(_) => self.look_at_plan(restoring, Some(plan.clone())),
            Outcome::Refused(reason) => restoring.phase.set(Phase::Refused(reason)),
            Outcome::Stopped(stopped) => {
                self.close_over();
                if let Some(past) = self.past.get_untracked() {
                    past.refresh();
                }
                self.tell_of_interrupted(&restoring.timeline, stopped);
            }
        }
    }

    /// Typeset what is there now, once for all that was written.
    fn build_restored(&self, plan: &Plan, open: &[Rc<OpenFile>], written: &[String]) {
        let Some(session) = self.session.get_untracked() else { return };
        let is_printed = |path: &String| is_printed(path);
        if !plan.steps.iter().any(|step| is_printed(&step.path)) {
            return;
        }
        let paper = &session.paper;
        let has_main = open.iter().any(|file| Rc::ptr_eq(file, &session.source.file));
        if written.is_empty() {
            paper.resume();
        } else if has_main {
            paper.main_written(paper.revision.get_untracked(), Arc::from(paper.text()), paper.hash());
        } else {
            paper.other_written(true);
        }
    }

    /// The lines of this file end otherwise now, which its editor cannot take over.
    /// It is read again, and whoever writes in it goes on in the same place. If it
    /// cannot be read, it is said why and everything stays as it is. Returns
    /// whether it was read.
    pub fn open_anew(self: &Rc<Self>, path: &Path) -> bool {
        let Some(old) = self.document_at(path) else { return false };
        let read = match &old {
            OpenDocument::Source(source) => self.sources.read_anew(source).map(OpenDocument::Source),
            OpenDocument::Lean(lean) => self.lean.read_anew(lean).map(OpenDocument::Lean),
            OpenDocument::Reference(_) => return false,
        };
        let new = match read {
            Ok(new) => new,
            Err(error) => {
                self.trouble.set(Some(error.to_string()));
                return false;
            }
        };
        // What one looks for in it has another field then too.
        let field = self.finder.field_with(self.keyboard.view.get());
        // They know the file by the text it had.
        self.retire_servers();
        let session = self.session.get_untracked().filter(|session| session.source.file.number == old.number());
        Effect::batch(|| {
            let was_main = session.is_some();
            if let Some(session) = session {
                self.save_places();
                self.session.set(None);
                session.close();
            }
            self.panes.replace(&old, new.clone());
            match &new {
                OpenDocument::Lean(lean) => self.lean.introduce(lean),
                OpenDocument::Source(source) if was_main => self.begin(source),
                _ => {}
            }
        });
        let is_searched = || Effect::untrack(|| self.panes.seen(Kind::Source)) == Some(new.number());
        match field.filter(|_| is_searched()) {
            Some(field) => self.finder.focus(field),
            None => self.catch_keyboard(),
        }
        true
    }

    // A restore that was cut short

    /// Say what a restore that was cut short had done, and what can be done now.
    pub fn tell_of_interrupted(self: &Rc<Self>, timeline: &Arc<Timeline>, stopped: Interrupted) {
        let Ok(before) = timeline.version(stopped.before) else { return };
        let target = timeline.version(stopped.target).ok();
        let to = target.as_ref().map_or_else(|| "a version".into(), |to| called(to.name.as_deref(), to.made));
        let mut text = format!("Bringing back {to} did not come to its end. ");
        if let Some(trouble) = &stopped.trouble {
            text += &format!("{} ", trouble.trim_end());
        }
        text += &match stopped.written.as_slice() {
            [] if stopped.unread.is_empty() => "No file was changed.".to_owned(),
            [] => "No file is known to be changed.".to_owned(),
            written => format!("{} as it was then.", are(written)),
        };
        if !stopped.waiting.is_empty() {
            text += &format!(" {} still as before.", are(&stopped.waiting));
        }
        if !stopped.other.is_empty() {
            text += &format!(" {} changed since by something else.", were(&stopped.other));
        }
        let is_known = stopped.unread.is_empty();
        if !is_known {
            text += &format!(
                " {} be read now, so it is not known how far the restore came. This is asked again when the \
                 project is opened the next time.",
                cannot(&stopped.unread)
            );
        }
        // Going back deletes nothing.
        let can_go_back = stopped.written.len() > stopped.made.len();
        if !stopped.made.is_empty() {
            let stays = if can_go_back { " and stays if you go back" } else { "" };
            text += &format!(" {} not there before{stays}.", were(&stopped.made));
        }
        text += " What the project was before is kept as “Before restore”.";
        let number = stopped.number;
        let mut question = Question::new("A restore was cut short", text, "Decide later");
        let (dismissed, written) = (timeline.clone(), stopped.written.clone());
        if is_known {
            question = question.also("Leave it so", move |shell| shell.end_interrupted(&dismissed, number));
        }
        if let Some(target) = target.map(Rc::new) {
            question = question.also("Recover to new folder…", move |shell| shell.ask_to_recover(&target));
        }
        if can_go_back {
            let before = Rc::new(before);
            question = question.or("Go back…", move |shell| {
                shell.restore_with(&before, What::Files(written.clone()), Some(number));
            });
        }
        self.ask(question);
    }

    /// A restore that was cut short is settled, unless a file cannot be read by now.
    fn end_interrupted(&self, timeline: &Timeline, number: i64) {
        if self.state.note_gap(timeline.dismiss(number)) == Some(false) {
            self.trouble.set(Some(
                "A file of the restore that was cut short cannot be read now. This is asked again when the project is \
                 opened the next time."
                    .into(),
            ));
        }
    }

    // Names

    /// Ask for the name of a version, or of the project as it is now.
    pub fn ask_for_name(self: &Rc<Self>, version: Option<&Rc<Version>>) {
        let Some(timeline) = self.state.tracked() else { return };
        let can_keep = version.is_none()
            && self
                .session
                .get_untracked()
                .is_some_and(|session| session.paper.build_state.get_untracked() == BuildState::Built);
        let before = version.and_then(|version| version.name.clone()).unwrap_or_default();
        self.show_over(Over::Name(Rc::new(NameForm {
            timeline,
            version: version.cloned(),
            name: self.scope.create_rw_signal(before),
            keeps_pages: self.scope.create_rw_signal(false),
            can_keep,
            trouble: self.scope.create_rw_signal(None),
        })));
    }

    /// The version goes by its time again, and can be thinned out like others.
    pub fn remove_name(self: &Rc<Self>, version: &Version) {
        let Some(timeline) = self.state.tracked() else { return };
        let done = timeline.set_name(version.number, None);
        if let Some(past) = self.past.get_untracked() {
            if let Err(error) = done {
                past.say(error.to_string());
            }
            past.refresh();
        }
    }

    fn name_version(self: &Rc<Self>, form: &Rc<NameForm>) {
        let name = form.name.get_untracked().trim().to_owned();
        if name.is_empty() {
            return form.trouble.set(Some("Give it a name to find it by.".into()));
        }
        if let Some(version) = &form.version {
            if let Err(error) = form.timeline.set_name(version.number, Some(&name)) {
                return form.trouble.set(Some(error.to_string()));
            }
            self.close_over();
            return self.named(version.number, format!("This version is called “{name}” now."));
        }
        if let Some(file) = self.at_risk().first() {
            let reason =
                format!("{} is not saved yet, so this version would lack it.", self.sources.name(&file.path()));
            return form.trouble.set(Some(reason));
        }
        let keeps = form.keeps_pages.get_untracked();
        let (shell, asked, called) = (self.clone(), form.clone(), name.clone());
        let made = self.scope.create_sender(move |made: Result<i64, String>| match made {
            Err(reason) => asked.trouble.set(Some(reason)),
            Ok(number) => {
                shell.close_over();
                shell.named(number, format!("The project as it is now is kept as “{called}”."));
                if keeps {
                    shell.keep_pages(&asked.timeline, number);
                }
            }
        });
        let (state, timeline, paper) = (self.state.clone(), form.timeline.clone(), self.paper_id());
        std::thread::spawn(move || {
            let inputs = paper.map(|paper| state.inputs_of(&paper)).unwrap_or_default();
            let make = || -> Result<i64, String> {
                let text = |error: exposition_workspace::history::HistoryError| error.to_string();
                timeline.observe(&inputs, || false).map_err(text)?;
                timeline.keep_as(&name).map_err(text)?.ok_or_else(|| "There is no version yet. Try again.".to_owned())
            };
            made(make());
        });
    }

    fn named(self: &Rc<Self>, number: i64, text: String) {
        match self.past.get_untracked() {
            Some(past) => {
                past.refresh();
                past.choose(number);
                past.say(text);
            }
            None => self.say(text),
        }
    }

    /// Keep the pages with a version, if they are made of just what is in it.
    fn keep_pages(self: &Rc<Self>, timeline: &Arc<Timeline>, version: i64) {
        const OTHER: &str = "The compiled PDF was not kept, because it is not of just this version.";
        let Some(session) = self.session.get_untracked() else { return };
        let (shell, timeline) = (self.clone(), timeline.clone());
        session.paper.take(move |taken| {
            let Ok(Some(taken)) = taken else { return shell.tell_in_history(OTHER) };
            let after = shell.clone();
            let kept = shell.scope.create_sender(move |kept: Result<bool, String>| match kept {
                Ok(true) => {
                    after.tell_in_history("The compiled PDF is kept with it.");
                    if let Some(past) = after.past.get_untracked() {
                        past.refresh();
                    }
                }
                Ok(false) => after.tell_in_history(OTHER),
                Err(reason) => after.tell_in_history(&format!("The compiled PDF was not kept: {reason}")),
            });
            let timeline = timeline.clone();
            std::thread::spawn(move || {
                kept(timeline.keep_pages(version, &taken).map_err(|error| error.to_string()));
            });
        });
    }

    fn tell_in_history(&self, text: &str) {
        match self.past.get_untracked() {
            Some(past) => past.say(text),
            None => self.say(text.to_owned()),
        }
    }

    // A folder of its own

    pub fn ask_to_recover(self: &Rc<Self>, version: &Rc<Version>) {
        let Some(timeline) = self.state.tracked() else { return };
        let root = timeline.root.clone();
        let when = os::local_time(version.made);
        let fallback = format!("{}-{:02}-{:02} {:02}.{:02}", when.year, when.month, when.day, when.hour, when.minute);
        let suffix = version.name.as_deref().map(plain_name).filter(|name| !name.is_empty()).unwrap_or(fallback);
        let place = root.parent().unwrap_or(&root).to_path_buf();
        let name = free_name(&place, &format!("{} ({suffix})", folder_name(&root)));
        self.show_over(Over::Recover(Rc::new(RecoverForm {
            timeline,
            version: version.clone(),
            name: self.scope.create_rw_signal(name),
            place: self.scope.create_rw_signal(place),
            trouble: self.scope.create_rw_signal(None),
            is_making: self.scope.create_rw_signal(false),
        })));
    }

    fn recover(self: &Rc<Self>, form: &Rc<RecoverForm>) {
        if form.is_making.get_untracked() {
            return;
        }
        let (place, name) = (form.place.get_untracked(), form.name.get_untracked().trim().to_owned());
        if is_within(&form.timeline.root, &place) || place == form.timeline.root {
            let reason = "Choose a place outside of this project, so that the two stay apart.";
            return form.trouble.set(Some(reason.into()));
        }
        form.is_making.set(true);
        let (shell, asked) = (self.clone(), form.clone());
        let done = self.scope.create_sender(move |made: Result<PathBuf, String>| {
            asked.is_making.set(false);
            match made {
                Err(reason) => asked.trouble.set(Some(reason)),
                Ok(folder) => shell.recovered(&asked, folder),
            }
        });
        let (timeline, version) = (form.timeline.clone(), form.version.number);
        std::thread::spawn(move || done(timeline.recover(version, &place, &name)));
    }

    fn recovered(self: &Rc<Self>, form: &Rc<RecoverForm>, folder: PathBuf) {
        self.close_over();
        let lacks = match form.version.omitted.len() {
            0 => String::new(),
            1 => format!(" {} is not in it.", form.version.omitted[0].path),
            count => format!(" {count} files that are not kept in the history are not in it."),
        };
        let text = format!("It is in {}.{lacks} This project stays as it is.", shortened(&folder, 48));
        let question = Question::new("The version was recovered", text, "Stay here");
        self.ask(question.or("Open it", move |shell| shell.open(&folder)));
    }
}

fn are(paths: &[String]) -> String {
    counted(paths, "is", "are")
}

pub fn were(paths: &[String]) -> String {
    counted(paths, "was", "were")
}

fn cannot(paths: &[String]) -> String {
    counted(paths, "cannot", "cannot")
}

fn counted(paths: &[String], one_is: &str, they_are: &str) -> String {
    match paths {
        [one] => format!("{one} {one_is}"),
        [one, other] => format!("{one} and {other} {they_are}"),
        [one, rest @ ..] => format!("{one} and {} others {they_are}", rest.len()),
        [] => String::new(),
    }
}

/// Whether pages can be made of a file.
fn is_printed(path: &str) -> bool {
    is_typeset(Path::new(path)) || !is_written(path)
}

/// A name of a version without what a folder cannot be called.
fn plain_name(name: &str) -> String {
    let allowed = |sign: char| if r#"<>:"/\|?*"#.contains(sign) || sign.is_control() { ' ' } else { sign };
    let name: String = name.chars().map(allowed).take(60).collect();
    name.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').to_owned()
}

/// This name, or the first one with a number after it that is not taken.
fn free_name(place: &Path, name: &str) -> String {
    let is_free = |name: &String| place.join(name).symlink_metadata().is_err();
    let numbered = (2..1000).map(|number| format!("{name} {number}"));
    std::iter::once(name.to_owned()).chain(numbered).find(is_free).unwrap_or_else(|| name.to_owned())
}

// Views

fn title(content: String) -> AnyView {
    Label::new(content)
        .style(|s| s.semibold().font_size(15.0).line_height(1.35).max_width_full().text_wrap())
        .into_any()
}

fn paragraph(content: impl Fn() -> String + 'static, color: impl Fn() -> Color + 'static) -> AnyView {
    text(content)
        .style(move |s| s.color(color()).font_size(13.0).line_height(1.5).max_width_full().text_wrap())
        .into_any()
}

/// What happens to each file, one below the other.
fn listed(lines: Vec<(String, String)>) -> AnyView {
    const LINE: f64 = 22.0;
    let count = lines.len();
    let rows = lines.into_iter().map(|(path, what)| {
        Stack::horizontal()
            .children((
                Label::new(path)
                    .style(|s| s.font_family(theme::MONO.to_owned()).font_size(12.0).min_width(0.0).text_ellipsis()),
                spacer(),
                Label::new(what).style(|s| s.color(theme::muted()).font_size(12.0).flex_shrink(0.0)),
            ))
            .style(|s| s.width_full().height(LINE).gap(12.0).items_center())
    });
    let rows = Stack::vertical().children(rows.map(IntoView::into_any).collect::<Vec<_>>()).style(|s| s.width_full());
    quiet_scroll(Scroll::new(rows.style(|s| s.padding_horiz(10.0).padding_vert(4.0))))
        .style(move |s| {
            s.width_full()
                .height((count as f64 * LINE + 10.0).min(7.5 * LINE))
                .flex_shrink(0.0)
                .border_radius(8.0)
                .background(theme::sunken())
                .ring(theme::border())
        })
        .into_any()
}

fn why(obstacle: &Obstacle) -> String {
    match obstacle {
        Obstacle::Later => "came later".into(),
        Obstacle::MovedTo(to) => format!("is {to} now"),
        Obstacle::Taken => "another file has its place".into(),
        Obstacle::Unsafe(_) => "cannot be reached safely".into(),
    }
}

/// What the plan means, in sentences.
fn explained(restoring: &Restoring, plan: &Plan) -> String {
    let from = restoring.dated();
    if plan.is_empty() {
        return format!("Nothing would change: it is as it was in {from} already.");
    }
    if !plan.is_possible() {
        let reason = plan.obstacles.iter().find_map(|(_, obstacle)| match obstacle {
            Obstacle::Unsafe(why) => Some(format!(" {why}")),
            _ => None,
        });
        return format!(
            "{} cannot be brought back here without deleting, moving or replacing files that are not part of it.{} You \
             can recover it into a folder of its own.",
            capital(&from),
            reason.unwrap_or_default()
        );
    }
    let count = plan.steps.len();
    let files = if count == 1 { "This file becomes".into() } else { format!("These {count} files become") };
    let mut text = format!("{files} what {} in {from}.", if count == 1 { "it was" } else { "they were" });
    text += " Everything else stays, and what is there now is kept as “Before restore”.";
    if let Some(also) = &plan.also_at {
        text += &format!(" The file was moved to {also} since, and stays there too.");
    }
    text
}

fn capital(text: &str) -> String {
    let mut signs = text.chars();
    signs.next().map_or_else(String::new, |first| first.to_uppercase().chain(signs).collect())
}

/// What else there is to know before agreeing.
fn warned(plan: &Plan) -> Option<String> {
    let by: Vec<Author> = plan.by.iter().copied().filter(|author| *author != Author::Restored).collect();
    let mut lines = Vec::new();
    if by.len() > 1 {
        lines.push(format!("Later work by more than one is replaced: {}.", people(&by)));
    }
    match plan.omitted.as_slice() {
        [] => {}
        [one] => lines.push(format!("{} was never kept, so it stays as it is now: {}.", one.path, one.why.text())),
        [one, rest @ ..] => {
            lines.push(format!("{} and {} more were never kept, so they stay as they are now.", one.path, rest.len()))
        }
    }
    (!lines.is_empty()).then(|| lines.join(" "))
}

fn heading(restoring: &Restoring) -> String {
    match &restoring.what {
        What::File(path) => format!("Restore {}?", path.rsplit('/').next().unwrap_or(path)),
        What::Project => "Restore this version?".into(),
        What::Files(_) => "Go back to before the restore?".into(),
    }
}

pub fn restore_view(shell: &Rc<Shell>, restoring: &Rc<Restoring>) -> impl IntoView + use<> {
    let phase = restoring.phase;
    let (made, asked) = (shell.clone(), restoring.clone());
    let content = Stack::vertical()
        .children(move || {
            let phase = phase.get();
            Effect::untrack(|| parts(&made, &asked, &phase))
        })
        .style(|s| s.width_full().gap(12.0));
    sheet(vec![title(heading(restoring)), content.into_any()], WIDTH)
        .accessible_role(floem::accesskit::Role::AlertDialog)
        .accessible_label(heading(restoring))
        .style(|s| s.padding(20.0).gap(8.0))
}

fn parts(shell: &Rc<Shell>, restoring: &Rc<Restoring>, phase: &Phase) -> Vec<AnyView> {
    let say = |text: &str| {
        let text = text.to_owned();
        paragraph(move || text.clone(), theme::muted)
    };
    let gives_up = shell.clone();
    let cancel = move |label: &str| {
        let gives_up = gives_up.clone();
        stop_button(label.into(), Emphasis::Plain, move || gives_up.close_over())
    };
    let mut views = Vec::new();
    let mut buttons = Vec::new();
    match phase {
        Phase::Looking => {
            views.push(say("Looking at what is there now…"));
            buttons.push(cancel("Cancel"));
        }
        Phase::Writing => views.push(say("The files are being written…")),
        Phase::Refused(reason) => {
            views.push(say(reason));
            buttons.push(cancel("Close"));
        }
        Phase::Ready { plan, is_other } => {
            if *is_other {
                views.push(paragraph(
                    || "Something changed since this was shown. This is what would be done now.".into(),
                    || theme::warning().text,
                ));
            }
            views.extend(about(restoring, plan));
            if plan.is_empty() {
                buttons.push(cancel("Close"));
            } else if plan.is_possible() {
                buttons.push(cancel("Cancel"));
                let (shell, restoring, plan) = (shell.clone(), restoring.clone(), plan.clone());
                let act = move || shell.restore(&restoring, &plan);
                buttons.push(stop_button("Restore".into(), Emphasis::Primary, act));
            } else {
                buttons.push(cancel("Cancel"));
                let (shell, version) = (shell.clone(), restoring.version.clone());
                let act = move || shell.ask_to_recover(&version);
                buttons.push(stop_button("Recover to new folder…".into(), Emphasis::Primary, act));
            }
        }
        Phase::Busy(plan) => {
            views.extend(about(restoring, plan));
            views.push(paragraph(
                || "Lemma is still at work in this project. Wait until it is done, or stop it.".into(),
                || theme::warning().text,
            ));
            buttons.push(cancel("Cancel"));
            let stops = shell.clone();
            buttons.push(stop_button("Stop Lemma".into(), Emphasis::Plain, move || stops.stop_lemma()));
        }
    }
    let (row, ids): (Vec<AnyView>, Vec<_>) = buttons.into_iter().unzip();
    let first = ids.first().copied();
    shell.stops_over.replace(ids);
    if let Some(first) = first {
        Timer::next_frame(move || first.request_focus());
    }
    views.push(
        Stack::horizontal().children(row).style(|s| s.width_full().justify_end().gap(8.0).padding_top(4.0)).into_any(),
    );
    views
}

fn about(restoring: &Restoring, plan: &Plan) -> Vec<AnyView> {
    let explained = explained(restoring, plan);
    let mut views = vec![paragraph(move || explained.clone(), theme::muted)];
    let mut lines: Vec<(String, String)> = if plan.is_possible() {
        let what = |step: &Step| if step.before.is_some() { "is replaced" } else { "is made again" };
        plan.steps.iter().map(|step| (step.path.clone(), what(step).to_owned())).collect()
    } else {
        plan.obstacles.iter().map(|(path, obstacle)| (path.clone(), why(obstacle))).collect()
    };
    lines.extend(plan.staying.iter().map(|path| (path.clone(), "stays, was not there before".to_owned())));
    if !lines.is_empty() {
        views.push(listed(lines));
    }
    if let Some(warning) = warned(plan) {
        views.push(paragraph(move || warning.clone(), || theme::warning().text));
    }
    views
}

pub struct NameForm {
    timeline: Arc<Timeline>,
    /// Nothing for the project as it is now.
    version: Option<Rc<Version>>,
    name: RwSignal<String>,
    keeps_pages: RwSignal<bool>,
    can_keep: bool,
    trouble: RwSignal<Option<String>>,
}

pub struct RecoverForm {
    timeline: Arc<Timeline>,
    version: Rc<Version>,
    name: RwSignal<String>,
    place: RwSignal<PathBuf>,
    trouble: RwSignal<Option<String>>,
    is_making: RwSignal<bool>,
}

/// A field for a name, which has the keyboard first.
fn name_field(
    name: RwSignal<String>,
    hint: &'static str,
    label: &'static str,
    enter: impl Fn() + 'static,
) -> (AnyView, floem::ViewId) {
    let input = TextInput::new_rw(name);
    let id = input.id();
    Timer::next_frame(move || id.request_focus());
    let input = input.placeholder(hint).on_enter(move |_| enter()).accessible_label(label).style(|s| {
        s.width_full()
            .height(32.0)
            .padding_horiz(10.0)
            .items_center()
            .font_size(14.0)
            .border_radius(7.0)
            .background(theme::base())
            .ring(theme::border())
            .color(theme::text())
            .keyboard_navigable()
            .focus(|s| s.border_color(theme::focus()))
            .class(PlaceholderTextClass, |s| s.color(theme::subtle()))
    });
    (input.into_any(), id)
}

pub fn name_view(shell: &Rc<Shell>, form: &Rc<NameForm>) -> impl IntoView + use<> {
    let (name, trouble, keeps) = (form.name, form.trouble, form.keeps_pages);
    Effect::new(move |_| {
        name.track();
        trouble.set(None);
    });
    let act = {
        let (shell, form) = (shell.clone(), form.clone());
        move || shell.name_version(&form)
    };
    let (input, first) = name_field(name, "Before the rewrite", "Name of the version", act.clone());
    let mut stops = vec![first];
    let about = match &form.version {
        Some(version) => {
            format!("The version of {}. A version with a name is kept until you remove the name.", moment(version.made))
        }
        None => "The project as it is now. A version with a name is kept until you remove the name.".into(),
    };
    let is_named = form.version.as_ref().is_some_and(|version| version.name.is_some());
    let heading = if is_named { "Rename this version" } else { "Name this version" };
    let mut views = vec![title(heading.into()), paragraph(move || about.clone(), theme::muted), input];
    if form.can_keep {
        let (check, id) =
            checkbox(keeps, "Preserve compiled PDF", "Its pages stay the same, whatever is made of the files later.");
        views.push(check);
        stops.push(id);
    }
    views.push(
        Stack::new()
            .children(paragraph(move || trouble.get().unwrap_or_default(), || theme::danger().text))
            .style(move |s| s.apply_if(trouble.with(Option::is_none), |s| s.hide()))
            .into_any(),
    );
    let gives_up = shell.clone();
    let (cancel, second) = stop_button("Cancel".into(), Emphasis::Plain, move || gives_up.close_over());
    let (keep, third) = stop_button("Keep".into(), Emphasis::Primary, act);
    stops.extend([second, third]);
    shell.stops_over.replace(stops);
    let row = Stack::horizontal().children((cancel, keep));
    views.push(row.style(|s| s.width_full().justify_end().gap(8.0).padding_top(4.0)).into_any());
    sheet(views, 440.0)
        .accessible_role(floem::accesskit::Role::Dialog)
        .accessible_label(heading)
        .style(|s| s.padding(20.0).gap(12.0))
}

/// Something that can be wanted as well, with what it means below it.
pub fn checkbox(is_on: RwSignal<bool>, label: impl Into<String>, about: impl Into<String>) -> (AnyView, floem::ViewId) {
    let (label, about) = (label.into(), about.into());
    let has_more = !about.is_empty();
    let mark =
        Stack::new()
            .children(icon(crate::widgets::icon::CHECK, 13.0, move || {
                if is_on.get() { Color::WHITE } else { Color::TRANSPARENT }
            }))
            .style(move |s| {
                let s = s.size(18.0, 18.0).flex_shrink(0.0).items_center().justify_center().border_radius(5.0);
                if is_on.get() { s.background(theme::accent()) } else { s.ring(theme::border_strong()) }
            });
    let words = Stack::vertical()
        .children((
            Label::new(label.clone()).style(|s| s.medium().font_size(13.0).max_width_full().text_wrap()),
            Label::new(about).style(move |s| {
                let s = s.color(theme::muted()).font_size(12.0).line_height(1.45).max_width_full().text_wrap();
                s.apply_if(!has_more, |s| s.hide())
            }),
        ))
        .style(|s| s.gap(2.0).min_width(0.0).flex_grow(1.0).flex_basis(0.0));
    let view = press_button()
        .children((mark, words))
        .on_click(move |_| is_on.update(|is_on| *is_on = !*is_on))
        .semantics(move |node| {
            node.set_role(floem::accesskit::Role::CheckBox);
            node.set_label(label.clone());
            node.set_toggled(is_on.get().into());
        })
        .style(|s| {
            s.width_full()
                .gap(10.0)
                .items_start()
                .padding_vert(6.0)
                .border_radius(8.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    let id = view.id();
    (view.into_any(), id)
}

pub fn recover_view(shell: &Rc<Shell>, form: &Rc<RecoverForm>) -> impl IntoView + use<> {
    let (name, place, trouble, is_making) = (form.name, form.place, form.trouble, form.is_making);
    Effect::new(move |_| {
        name.track();
        place.track();
        trouble.set(None);
    });
    let act = {
        let (shell, form) = (shell.clone(), form.clone());
        move || shell.recover(&form)
    };
    let (input, first) = name_field(name, "", "Name of the folder", act.clone());
    let elsewhere = {
        let shell = shell.clone();
        move || {
            let mut dialog = floem::FileDialog::new().title("Where to put the folder").select_directories();
            let now = place.get_untracked();
            if now.is_dir() {
                dialog = dialog.force_starting_directory(now);
            }
            choose(dialog, &shell, move |_, path| place.set(path.to_path_buf()));
        }
    };
    let (elsewhere, second) = stop_button("Choose…".into(), Emphasis::Plain, elsewhere);
    let location = Stack::horizontal()
        .children((
            icon(crate::widgets::icon::FOLDER, 15.0, theme::muted),
            text(move || place.with(|place| shortened(place, 46))).style(|s| s.min_width(0.0).text_ellipsis()),
            spacer(),
            elsewhere,
        ))
        .style(|s| s.width_full().gap(8.0).items_center());
    let label = |label: &'static str| Label::new(label).style(|s| s.color(theme::muted()).medium().font_size(12.5));
    let field = |name: &'static str, control: AnyView| {
        Stack::vertical().children((label(name), control)).style(|s| s.width_full().gap(6.0)).into_any()
    };
    let from = capital(&called(form.version.name.as_deref(), form.version.made));
    let about = format!("{from} goes into a new folder. This project and its history stay as they are.");
    let mut views = vec![title("Recover to new folder".into()), paragraph(move || about.clone(), theme::muted)];
    views.extend([field("Name", input), field("Location", location.into_any())]);
    let omitted = &form.version.omitted;
    if !omitted.is_empty() {
        views.push(paragraph(
            || "These belong to it and were never kept, so they will be missing:".into(),
            || theme::warning().text,
        ));
        views.push(listed(omitted.iter().map(|one| (one.path.clone(), one.why.text().to_owned())).collect()));
    }
    views.push(
        Stack::new()
            .children(paragraph(move || trouble.get().unwrap_or_default(), || theme::danger().text))
            .style(move |s| s.apply_if(trouble.with(Option::is_none), |s| s.hide()))
            .into_any(),
    );
    let gives_up = shell.clone();
    let (cancel, third) = stop_button("Cancel".into(), Emphasis::Plain, move || gives_up.close_over());
    let label = move || if is_making.get() { "Recovering…" } else { "Recover" }.into();
    let make = button(None, label, Emphasis::Primary, move || !is_making.get(), act).into_view();
    shell.stops_over.replace(vec![first, second, third, make.id()]);
    let row = Stack::horizontal().children((cancel, make));
    views.push(row.style(|s| s.width_full().justify_end().gap(8.0)).into_any());
    sheet(views, WIDTH)
        .accessible_role(floem::accesskit::Role::Dialog)
        .accessible_label("Recover to new folder")
        .style(|s| s.padding(20.0).gap(12.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_gets_a_name_that_windows_takes() {
        assert_eq!(plain_name("Before: the \"rewrite\"/2?"), "Before the rewrite 2");
        assert_eq!(plain_name("..."), "");
        let place = tempfile::tempdir().unwrap();
        assert_eq!(free_name(place.path(), "Knots (A)"), "Knots (A)");
        std::fs::create_dir(place.path().join("Knots (A)")).unwrap();
        assert_eq!(free_name(place.path(), "Knots (A)"), "Knots (A) 2");
    }

    #[test]
    fn files_are_counted_in_words() {
        let paths = |count: usize| (0..count).map(|at| format!("{at}.tex")).collect::<Vec<_>>();
        assert_eq!([are(&paths(1)), are(&paths(2))], ["0.tex is", "0.tex and 1.tex are"]);
        assert_eq!([are(&paths(4)), were(&paths(1))], ["0.tex and 3 others are", "0.tex was"]);
    }

    #[test]
    fn only_what_goes_into_pages_needs_a_build() {
        assert!(["main.tex", "a/refs.bib", "fig/plot.pdf", "data.csv", "own.sty"].iter().all(|path| is_printed(path)));
        assert!(!["notes.md", "Proof.lean"].iter().any(|path| is_printed(path)));
    }
}
