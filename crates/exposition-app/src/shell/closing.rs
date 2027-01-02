//! Closing the window, quitting and leaving a project. Everything is saved first. What cannot be is named in one
//! question, and is lost only if the researcher says so there.

use std::rc::Rc;

use exposition_workspace::rehearsal::trace;
use floem::Application;
use floem::prelude::*;
use floem::views::editor::text::Document;

use super::Shell;
use crate::assistant::thread::Passage;
use crate::file::OpenFile;
use crate::link;
use crate::menu::Act;
use crate::opening::say_for_a_while;
use crate::over::{Over, Question};
use crate::reader::reference::Reference;
use crate::source::SourceView;
use crate::sources::Sources;

/// So long Lemma may go on by itself after the window was closed, in seconds.
const ALONE: u64 = 900;

/// How what is open goes away.
#[derive(Clone)]
enum Way {
    /// The window closes, and Lemma finishes what it is doing.
    Window,
    /// Lemma ends too.
    Application,
    /// The window stays, and this comes next.
    Project(Act),
}

impl Way {
    /// What the researcher is about to do, and the button that does it all the same.
    fn words(&self) -> (&'static str, &'static str) {
        match self {
            Self::Window => ("close the window", "Discard and close"),
            Self::Application => ("quit", "Discard and quit"),
            Self::Project(_) => ("leave", "Discard and leave"),
        }
    }
}

/// What is lost if what is open goes away now. It is kept as it was when it was looked at: who gives that up has not
/// given up what is typed later.
#[derive(Default)]
pub(super) struct Losses {
    /// The files that cannot be saved, with their revisions.
    files: Vec<(Rc<OpenFile>, u64)>,
    /// The papers with a note that cannot be saved, and its text.
    notes: Vec<(Rc<Reference>, String)>,
    /// What was written to Lemma and not sent, and the passage beside it.
    message: Option<(String, Option<Passage>)>,
}

impl Losses {
    fn is_empty(&self) -> bool {
        self.files.is_empty() && self.notes.is_empty() && self.message.is_none()
    }

    /// Whether all of it was `given_up`, just as it is.
    fn are_within(&self, given_up: &Self) -> bool {
        let is_known = |(file, revision): &(Rc<OpenFile>, u64)| {
            given_up.files.iter().any(|(known, at)| Rc::ptr_eq(known, file) && at == revision)
        };
        let is_known_note = |(paper, note): &(Rc<Reference>, String)| {
            given_up.notes.iter().any(|(known, text)| Rc::ptr_eq(known, paper) && text == note)
        };
        self.files.iter().all(is_known)
            && self.notes.iter().all(is_known_note)
            && (self.message.is_none() || self.message == given_up.message)
    }

    fn title(&self, sources: &Sources) -> String {
        match (self.files.as_slice(), self.notes.as_slice(), &self.message) {
            ([(file, _)], [], None) => format!("{} is not saved", sources.name(&file.path())),
            ([], [(paper, _)], None) => format!("A note on {} is not saved", paper.name),
            ([], [], Some(_)) => "Leave the message to Lemma unsent?".into(),
            _ => "Not everything is saved".into(),
        }
    }

    /// All of it in words. Of many files only the first have their names there.
    fn list(&self, sources: &Sources) -> String {
        const FEW: usize = 4;
        let mut lost = Vec::new();
        let names: Vec<String> = self.files.iter().take(FEW).map(|(file, _)| sources.name(&file.path())).collect();
        if !names.is_empty() {
            let rest = match self.files.len() - names.len() {
                0 => String::new(),
                1 => " and 1 more file".into(),
                rest => format!(" and {rest} more files"),
            };
            lost.push(format!("the last changes in {}{rest}", names.join(", ")));
        }
        lost.extend(self.notes.iter().map(|(paper, _)| format!("a note on {}", paper.name)));
        if let Some((text, passage)) = &self.message {
            let what = match passage {
                None => "your message to Lemma",
                Some(_) if text.is_empty() => "the passage you chose for Lemma",
                Some(_) => "your message to Lemma with its passage",
            };
            lost.push(what.into());
        }
        lost.join(", ")
    }
}

impl Shell {
    /// Save everything, and see whether the window may close. If something would be lost, the researcher is asked.
    /// However often this is called, only the answer to that question gives anything up.
    pub fn may_close(self: &Rc<Self>) -> bool {
        if self.is_held_open() {
            return false;
        }
        self.note_places();
        let losses = self.losses();
        if losses.is_empty() {
            let is_at_work = Effect::untrack(|| self.assistant.is_busy()) && !self.quitting.get_untracked();
            if is_at_work {
                self.ask_about_the_rest();
            }
            return !is_at_work;
        }
        // Quitting asks by itself, once Lemma has ended.
        if !self.quitting.get_untracked() {
            self.ask_to_discard(Way::Window, losses);
        }
        false
    }

    /// Lemma is at work, and goes on without this window only if that is allowed.
    fn ask_about_the_rest(self: &Rc<Self>) {
        come_forward();
        let text = format!(
            "Lemma can finish the answer without the window. It keeps to the limits of the question, changes no file \
             meanwhile, and pauses after {} minutes at the latest. If you pause it, nothing more is used until you go on.",
            ALONE / 60
        );
        let close = |shell: &Rc<Self>| {
            shell.wind_up();
            Window::current().close();
        };
        let mut question = Question::new("Lemma is still working", text, "Stay")
            .or("Let it finish", move |shell| {
                let window = shell.clone();
                shell.assistant.allow_background(ALONE, move || close(&window));
            })
            .also("Pause and close", close);
        question.is_about_closing = true;
        self.ask(question);
    }

    /// End this application and Lemma with it. Closing the window can leave Lemma
    /// to finish what it is doing; this does not.
    pub fn quit(self: &Rc<Self>) {
        if self.quitting.get_untracked() || self.is_held_open() {
            return;
        }
        self.note_places();
        self.go(Way::Application, &Losses::default());
    }

    /// Go on with `next` once nothing is lost by leaving what is open. The
    /// researcher may stay.
    pub fn leave_then(self: &Rc<Self>, next: impl Fn(&Rc<Self>) + 'static) {
        self.go(Way::Project(Rc::new(next)), &Losses::default());
    }

    /// Save everything and go, unless something would be lost that was not `given_up`. Then that is asked about.
    fn go(self: &Rc<Self>, way: Way, given_up: &Losses) {
        let mut losses = self.losses();
        if matches!(way, Way::Project(_)) {
            // What was written to Lemma stays with the project that it is about.
            losses.message = None;
        }
        if !losses.are_within(given_up) {
            return self.ask_to_discard(way, losses);
        }
        match way {
            Way::Window => {
                self.given_up.replace(losses);
                self.wind_up();
                Window::current().close();
            }
            Way::Application => self.end_with_lemma(losses),
            Way::Project(next) => {
                self.given_up.replace(losses);
                next(self);
                // The next one may not open. Then this one stays, and all of it with it.
                self.given_up.take();
            }
        }
    }

    /// End Lemma, which may take seconds, and then this application.
    fn end_with_lemma(self: &Rc<Self>, given_up: Losses) {
        let set = |shell: &Self, quitting: bool| {
            shell.quitting.set(quitting);
            shell.assistant.set_quitting(quitting);
            if let Some(session) = shell.session.get_untracked() {
                session.paper.set_quitting(quitting);
            }
        };
        set(self, true);
        let shell = self.clone();
        let ended = self.scope.create_sender(move |()| {
            // Something may have been typed while Lemma ended.
            shell.note_places();
            let losses = shell.losses();
            let is_held = shell.is_held_open();
            if !is_held && losses.are_within(&given_up) {
                shell.given_up.replace(losses);
                shell.wind_up();
                return Application::quit();
            }
            set(&shell, false);
            if !is_held {
                shell.ask_to_discard(Way::Application, losses);
            }
        });
        link::quit_runtime(self.state.clone(), ended);
    }

    /// Whether to close changes nothing now, because that is what is asked already, or because files are being written.
    /// If so, the window shows it.
    fn is_held_open(&self) -> bool {
        let is_asked = |over: &Option<Over>| matches!(over, Some(Over::Question(asked)) if asked.is_about_closing);
        let is_held = self.over.with_untracked(is_asked) || self.is_writing();
        if is_held {
            come_forward();
        }
        is_held
    }

    /// Whether files are being written that nothing may interrupt. If so, it is said.
    fn is_writing(&self) -> bool {
        let is_writing = self.over.with_untracked(|over| over.as_ref().is_some_and(Over::is_writing));
        if is_writing {
            let reason = "Files are being written. Try again when that is done.";
            match self.past.get_untracked() {
                Some(past) => past.say(reason),
                None => self.say(reason.into()),
            }
        }
        is_writing
    }

    /// Save everything, and see what cannot be.
    fn losses(&self) -> Losses {
        let files = self.unsaved().into_iter().map(|file| {
            let revision = file.revision.get_untracked();
            (file, revision)
        });
        let notes = self.unsaved_papers().into_iter().map(|paper| {
            let card = paper.reader.marks().and_then(|marks| marks.card.get_untracked());
            let text = card.map(|card| String::from(&card.text.text())).unwrap_or_default();
            (paper, text)
        });
        // What is being written to Lemma is there again the next time.
        let message = if self.assistant.keep() { None } else { self.assistant.unsent() };
        Losses { files: files.collect(), notes: notes.collect(), message }
    }

    /// Say what would be lost, bring it into view, and go only if the researcher gives it up.
    fn ask_to_discard(self: &Rc<Self>, way: Way, losses: Losses) {
        if self.is_writing() {
            return;
        }
        let is_about_closing = !matches!(way, Way::Project(_));
        if is_about_closing {
            come_forward();
        }
        let (act, label) = way.words();
        let text = format!("If you {act} now, this is lost: {}. Everything else is saved.", losses.list(&self.sources));
        if self.over.with_untracked(|over| over.as_ref().is_some_and(Over::is_form)) {
            // The question would take its place, and what was typed there would be gone.
            let reason = format!("Finish or cancel this first. {text}");
            return match self.past.get_untracked() {
                Some(past) => past.say(reason),
                // As trouble it is seen also while the list of files is hidden.
                None => say_for_a_while(self.trouble, reason),
            };
        }
        match (losses.files.first(), losses.notes.first()) {
            (Some((file, _)), _) => self.panes.show(Some(file.number)),
            (None, Some((paper, _))) => self.panes.show_drawn(paper.number),
            (None, None) => {}
        }
        let mut question = Question::about_loss(losses.title(&self.sources), text);
        if let Some((message, _)) = losses.message.as_ref().filter(|(message, _)| !message.is_empty()) {
            question = question.quoting("To Lemma", message);
        }
        question.is_about_closing = is_about_closing;
        self.ask(question.or(label, move |shell| shell.go(way.clone(), &losses)));
    }

    /// What was given up goes now, and is not offered again when the file is opened. One that is `kept` goes on in the
    /// next project as it is.
    pub fn discard(&self, kept: Option<&Rc<SourceView>>) {
        let is_kept = |file: &Rc<OpenFile>| kept.is_some_and(|kept| Rc::ptr_eq(&kept.file, file));
        for (file, _) in self.given_up.take().files.iter().filter(|(file, _)| !is_kept(file)) {
            trace("discarded", &file.document_id);
            file.forget_unsaved();
        }
    }

    /// Keep where the window is, and where one is in everything that is open.
    fn note_places(&self) {
        self.save_places();
        self.frame.note();
        self.record();
    }

    /// End what goes with the window.
    pub fn wind_up(&self) {
        self.discard(None);
        // One may just try again to save, and would tell a window that is gone.
        self.sources.list.with_untracked(|list| list.iter().for_each(|source| source.file.close()));
        self.end_stretch();
        self.lean.stop();
        self.retire_servers();
        self.assistant.leave();
    }
}

/// Bring the window to the front. It can be closed from the taskbar while it is minimized or behind others, and then
/// nobody would see why it stays.
fn come_forward() {
    let window = Window::current();
    window.set_minimized(false);
    window.focus();
}
