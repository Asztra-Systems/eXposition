//! The conversation about one paper: what was asked, how far Lemma is with it,
//! and what became of each response.
//!
//! Lemma works in another process. This side writes a request down, sends it,
//! makes the edits Lemma asks for in the open document, and shows the state of
//! each run as it arrives. The record on disk outlives both processes, so the
//! conversation is read from there when a paper is opened.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use exposition_workspace::changes::{self, ChangeSet, Rejection};
use exposition_workspace::rehearsal::Hold;
use exposition_workspace::runs::{self, Cause, End, Plan, Run, Stage, Standing};
use exposition_workspace::state::{Lock, PaperId, State};
use exposition_workspace::wire::{Applied, Ask, ToDesktop, ToLemma};
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::views::editor::Editor;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document;
use floem::views::editor::text_document::TextDocument;

use crate::lean::Lean;
use crate::link::{Link, News, Status};
use crate::manuscript::Viewer;
use crate::paper::Paper;
use crate::source::SourceView;

/// Text selected on the page, with the build it was read from.
#[derive(Clone, Debug, PartialEq)]
pub struct Passage {
    pub file: String,
    pub text: String,
    /// Where it is in the source of `revision`; `None` for generated text.
    pub range: Option<Range<usize>>,
    /// The revision the displayed pages were built from.
    pub revision: u64,
}

#[derive(Clone)]
pub enum Message {
    Question {
        prompt: String,
        passage: Option<runs::Passage>,
    },
    Response(Rc<Response>),
    /// Of the demonstration. It is on no record and Lemma knows nothing of it.
    #[cfg(debug_assertions)]
    Staged(Rc<crate::staged::Reply>),
}

/// A part of an answer that takes the place of the conversation for a while.
#[derive(Clone)]
pub struct Enlarged(pub Rc<dyn Fn() -> floem::AnyView>);

/// One answer of Lemma's, and the edits it made.
pub struct Response {
    pub run: RwSignal<Run>,
    pub changes: RwSignal<ChangeSet>,
    /// The researcher asked to stop it.
    pub stopping: RwSignal<bool>,
}

impl Response {
    pub fn is_settled(&self) -> bool {
        self.run.with(|run| run.end.is_some())
    }
}

pub struct Conversation {
    state: Arc<State>,
    paper: Rc<Paper>,
    source: Rc<SourceView>,
    viewer: Rc<Viewer>,
    link: Rc<Link>,
    /// Looks up goals for Lemma, in the sessions that the editors use.
    lean: Rc<Lean>,
    pub messages: RwSignal<Vec<(usize, Message)>>,
    pub draft: Rc<TextDocument>,
    pub composer: RefCell<Option<Editor>>,
    /// The passage the next question is about.
    pub attached: RwSignal<Option<Passage>>,
    /// Why the passage that is selected is not one for Lemma.
    pub refused: RwSignal<Option<String>>,
    /// The passage the last question was about.
    subject: RefCell<Option<(Range<usize>, u64)>>,
    /// Whether a request is open. There is one at a time.
    pub busy: RwSignal<bool>,
    pub link_status: RwSignal<Status>,
    /// The application is ending, so nothing new begins.
    quitting: Cell<bool>,
    /// The paper is shown no more, so nothing is heard or changed for it.
    is_closed: Cell<bool>,
    /// The researcher quit from the tray.
    pub quit_asked: Trigger,
    /// Development only: keep prepared edits waiting until released.
    pub hold: RwSignal<bool>,
    pub enlarged: RwSignal<Option<Enlarged>>,
}

impl Conversation {
    /// Read the conversation about a paper that was just opened, and connect to
    /// Lemma if it is running. The paper's lock is held, so nobody edits it.
    pub fn open(
        state: Arc<State>,
        paper: Rc<Paper>,
        source: Rc<SourceView>,
        viewer: Rc<Viewer>,
        lean: Rc<Lean>,
    ) -> Rc<Self> {
        let scope = paper.scope;
        let conversation = Rc::new_cyclic(|this: &Weak<Self>| {
            let hear = this.clone();
            let link = Link::new(state.clone(), &paper.path(), scope, move |news| {
                if let Some(conversation) = hear.upgrade() {
                    conversation.hear(news);
                }
            });
            Self {
                hold: scope.create_rw_signal(Hold::Edits.is_set(state.folder())),
                state,
                paper,
                source,
                viewer,
                link_status: link.status,
                link,
                lean,
                messages: scope.create_rw_signal(Vec::new()),
                draft: scope.enter(|| Rc::new(TextDocument::new(scope, ""))),
                composer: RefCell::default(),
                attached: scope.create_rw_signal(None),
                refused: scope.create_rw_signal(None),
                subject: RefCell::default(),
                busy: scope.create_rw_signal(false),
                quitting: Cell::new(false),
                is_closed: Cell::new(false),
                quit_asked: scope.create_trigger(),
                enlarged: scope.create_rw_signal(None),
            }
        });
        conversation.recall();
        conversation.link.connect(false);
        conversation
    }

    /// Show what is on record. Runs nobody works on any more are ended first.
    fn recall(&self) {
        // Taking Lemma's lock proves that it is not running.
        if let Ok(Some(_ended)) = Lock::try_take(&self.state.lemma_lock()) {
            let _ = self.state.end_abandoned_runs();
        }
        let id = PaperId::of(&self.paper.path());
        for run in self.state.runs(&id).unwrap_or_default() {
            // Written down by a window that ended before Lemma confirmed it.
            let unsent = run.stage == Stage::Sent && run.end.is_none();
            let run = if unsent { self.end(&run, End::Interrupted(Cause::NeverReceived)) } else { run };
            self.show(run);
        }
    }

    /// Put an end on record from this side.
    fn end(&self, run: &Run, end: End) -> Run {
        let changed = self.state.change_run(&run.id, |run| run.end = Some(end.clone()));
        changed.ok().flatten().unwrap_or_else(|| Run { seq: run.seq + 1, end: Some(end), ..run.clone() })
    }

    // What is shown

    fn response(&self, run: &str) -> Option<Rc<Response>> {
        self.messages.with_untracked(|messages| {
            messages.iter().rev().find_map(|(_, message)| match message {
                Message::Response(response) if response.run.with_untracked(|known| known.id == run) => {
                    Some(response.clone())
                }
                _ => None,
            })
        })
    }

    /// Show how a run stands, unless something newer is shown.
    fn show(&self, run: Run) {
        let response = match self.response(&run.id) {
            Some(response) => {
                if run.seq > response.run.with_untracked(|known| known.seq) {
                    response.run.set(run);
                }
                response
            }
            None => self.add(run),
        };
        let run = response.run.get_untracked();
        // Edits that this window did not make itself: the record says what they
        // were, and the text says which of them still stand.
        if let Some(edit) = run.edit.filter(|edit| edit.standing == Standing::Written)
            && response.changes.with_untracked(|changes| changes.changes().is_empty())
        {
            response.changes.set(ChangeSet::restore(edit.changes, &self.paper.text()));
            self.paper.follow(response.changes);
        }
        self.count_open();
        self.hold.set(Hold::Edits.is_set(self.state.folder()));
    }

    /// See whether anything is still being answered.
    pub fn count_open(&self) {
        self.busy.set(self.messages.with_untracked(|messages| {
            messages.iter().any(|(_, message)| match message {
                Message::Question { .. } => false,
                Message::Response(response) => !response.is_settled(),
                #[cfg(debug_assertions)]
                Message::Staged(reply) => !reply.is_settled(),
            })
        }));
    }

    fn add(&self, run: Run) -> Rc<Response> {
        let scope = self.paper.scope;
        let question = Message::Question { prompt: run.prompt.clone(), passage: run.passage.clone() };
        if let Some(source) = run.passage.as_ref().and_then(|passage| passage.source.as_ref()) {
            // The next question may be about the same passage.
            let range = changes::only(&self.paper.text(), source);
            self.subject.replace(range.map(|range| (range, self.paper.revision.get_untracked())));
        }
        let response = Rc::new(Response {
            run: scope.create_rw_signal(run),
            changes: scope.create_rw_signal(ChangeSet::default()),
            stopping: scope.create_rw_signal(false),
        });
        self.exchange(question, Message::Response(response.clone()));
        response
    }

    /// Put a question and its answer at the end.
    pub fn exchange(&self, question: Message, answer: Message) {
        self.enlarged.set(None);
        self.messages.update(|messages| {
            let next = messages.len();
            messages.push((next, question));
            messages.push((next + 1, answer));
        });
    }

    /// Whether this is the last message.
    pub fn is_newest(&self, id: usize) -> bool {
        self.messages.with(|messages| messages.last().is_some_and(|(last, _)| *last == id))
    }

    // The composer

    pub fn attach(&self, passage: Passage) {
        self.refused.set(None);
        self.attached.set(Some(passage));
    }

    /// Say why a passage that was selected is not handed over. The one before it
    /// is not meant any more either.
    pub fn refuse(&self, reason: String) {
        self.attached.set(None);
        // Something else was pointed at, so what is asked next is not about the
        // earlier passage.
        self.subject.take();
        self.refused.set(Some(reason));
    }

    /// Leave the paper to Lemma, which goes on by itself.
    pub fn close(&self) {
        self.is_closed.set(true);
        self.messages.with_untracked(|messages| {
            for (_, message) in messages {
                if let Message::Response(response) = message
                    && !response.is_settled()
                {
                    self.lean.give_up(&response.run.with_untracked(|run| run.id.clone()));
                }
            }
        });
        self.link.leave();
    }

    pub fn draft_text(&self) -> String {
        String::from(&self.draft.text()).trim().to_owned()
    }

    pub fn set_draft(&self, text: &str) {
        let all = Selection::region(0, self.draft.text().len(), CursorAffinity::Backward);
        self.draft.edit_single(all, text, EditType::Other);
        if let Some(composer) = &*self.composer.borrow() {
            let end = Selection::caret(text.len(), CursorAffinity::Backward);
            composer.cursor.set(Cursor::new(CursorMode::Insert(end), None, None));
        }
    }

    /// Put a prompt into the composer, ready to be sent.
    pub fn suggest(&self, prompt: &str) {
        self.set_draft(prompt);
        self.focus_composer();
    }

    pub fn focus_composer(&self) {
        if let Some(view) =
            self.composer.borrow().as_ref().and_then(|editor| editor.editor_view_id.try_get_untracked()?)
        {
            view.request_focus();
        }
    }

    /// Where a passage is now, such as `main.tex · line 96`.
    pub fn place(&self, passage: &Passage) -> String {
        let place = match &passage.range {
            None => "generated text".into(),
            Some(range) => match self.paper.log().translate(range.clone(), passage.revision) {
                Ok(range) => self.paper.lines(&range),
                Err(_) => "changed since".into(),
            },
        };
        format!("{} · {place}", passage.file)
    }

    // Requests

    pub fn send(&self) {
        let prompt = self.draft_text();
        if prompt.is_empty() || self.busy.get_untracked() || self.quitting.get() {
            return;
        }
        self.set_draft("");
        let passage = self.attached.get_untracked();
        self.attached.set(None);
        if let Some(passage) = &passage {
            self.subject.replace(passage.range.clone().map(|range| (range, passage.revision)));
        }
        self.refused.set(None);
        let subject = self.subject.borrow().clone();
        let range = subject.map(|(range, revision)| self.paper.log().translate(range, revision));
        let passage = passage.map(|passage| runs::Passage {
            place: self.place(&passage),
            source: range.clone().and_then(Result::ok).map(|range| self.paper.text()[range].to_owned()),
            file: passage.file,
            text: passage.text,
        });
        self.ask(prompt, passage, range.transpose().map_err(|_| ()));
    }

    /// Ask again what an ended run was asked. This is a new request.
    pub fn retry(&self, response: &Response) {
        if self.busy.get_untracked() || self.quitting.get() {
            return;
        }
        let run = response.run.get_untracked();
        let source = run.passage.as_ref().and_then(|passage| passage.source.as_ref());
        let range = match source {
            Some(source) => changes::only(&self.paper.text(), source).map(Some).ok_or(()),
            None => Ok(None),
        };
        self.ask(run.prompt, run.passage, range);
    }

    /// Send a request about `range` of the text as it is now. An error means
    /// that the passage changed.
    fn ask(&self, prompt: String, passage: Option<runs::Passage>, range: Result<Option<Range<usize>>, ()>) {
        let mut run = Run::new(&self.paper.path(), prompt, passage);
        run.project = self.state.tracked().map(|timeline| timeline.root.clone());
        let changed = "That passage has changed since you selected it. Select it again on the current pages, then \
                       ask once more.";
        if range.is_err() {
            run.end = Some(End::Failed(changed.into()));
        }
        // On record before it is sent, so that a window that opens after a
        // crash knows about it.
        if let Err(error) = self.state.add_run(&run) {
            run.end = Some(End::Failed(format!("The request could not be written down, so it was not sent: {error}")));
        }
        self.show(run.clone());
        let (Ok(passage), None) = (range, &run.end) else { return };
        // If this window goes, Lemma goes on from the saved file.
        self.paper.save();
        self.link.send(ToLemma::Ask(Box::new(Ask {
            run,
            document: self.paper.document_id.clone(),
            revision: self.paper.revision.get_untracked(),
            source: self.paper.text(),
            passage,
        })));
        self.link.connect(true);
    }

    pub fn stop(&self, response: &Response) {
        response.stopping.set(true);
        let run = response.run.with_untracked(|run| run.id.clone());
        self.lean.give_up(&run);
        self.link.send(ToLemma::Stop { run });
    }

    /// Stop whatever Lemma is at.
    pub fn stop_all(&self) {
        let open: Vec<Rc<Response>> = self.messages.with_untracked(|messages| {
            let runs = messages.iter().filter_map(|(_, message)| match message {
                Message::Response(response) => Some(response.clone()),
                _ => None,
            });
            runs.filter(|response| response.run.with_untracked(|run| run.end.is_none())).collect()
        });
        open.iter().for_each(|response| self.stop(response));
    }

    /// Start Lemma again after it was lost. Nothing is sent again.
    pub fn reconnect(&self) {
        self.link.connect(true);
    }

    // News from Lemma

    fn hear(&self, news: News) {
        if self.is_closed.get() {
            return;
        }
        match news {
            News::Connected(_) => {}
            News::NotConnected(None) => {}
            News::NotConnected(Some(reason)) => {
                self.settle(|run| match run.stage {
                    Stage::Sent => End::Failed(format!("Lemma could not be started: {reason}")),
                    _ => End::Interrupted(Cause::LemmaEnded),
                });
            }
            News::Message(ToDesktop::Attached { runs, .. }) => runs.into_iter().for_each(|run| self.show(run)),
            News::Message(ToDesktop::Run(run)) => self.show(*run),
            News::Message(ToDesktop::Apply { run, plan }) => self.apply(&run, &plan),
            News::Message(ToDesktop::Inspect { run, declaration }) => self.inspect(run, &declaration),
            News::Message(ToDesktop::Quit) => self.quit_asked.notify(),
            News::Lost(_) if self.quitting.get() => {}
            News::Lost(true) => {
                let open = self.busy.get_untracked();
                self.settle(|run| {
                    End::Interrupted(if run.stage == Stage::Sent { Cause::NeverReceived } else { Cause::LemmaEnded })
                });
                if open {
                    self.link_status.set(Status::Lost);
                }
            }
            // It still runs, so only the connection broke.
            News::Lost(false) => self.link.connect(false),
        }
    }

    /// End the open runs, now that nobody works on them.
    fn settle(&self, end: impl Fn(&Run) -> End) {
        let open = self.messages.with_untracked(|messages| {
            let runs = messages.iter().filter_map(|(_, message)| match message {
                Message::Response(response) => Some(response.run.get_untracked()),
                _ => None,
            });
            runs.filter(|run| run.end.is_none()).collect::<Vec<_>>()
        });
        for run in open {
            self.lean.give_up(&run.id);
            // The record may be ahead of what is shown.
            let known = self.state.run(&run.id).ok().flatten().unwrap_or(run);
            let run = if known.end.is_none() { self.end(&known, end(&known)) } else { known };
            self.show(run);
        }
    }

    /// Make the edits of a run in the text as it is now, or none of them, and
    /// tell Lemma once they are on disk.
    fn apply(&self, id: &str, plan: &Plan) {
        let report = {
            let (link, run) = (self.link.clone(), id.to_owned());
            move |result| link.send(ToLemma::Applied { run: run.clone(), result })
        };
        let response = self.response(id).filter(|r| !r.stopping.get_untracked() && !r.is_settled());
        let Some(response) = response.filter(|_| !self.quitting.get()) else { return report(Applied::Declined) };
        // After a broken connection Lemma asks again. They are made once.
        if response.changes.with_untracked(|changes| changes.changes().is_empty()) {
            match self.paper.apply(&plan.document, &plan.proposal, response.changes) {
                Ok(()) => {
                    let ranges = response.changes.with_untracked(|changes| {
                        changes.changes().iter().map(|change| change.range.clone()).collect::<Vec<_>>()
                    });
                    self.source.point_out(ranges.clone());
                    self.viewer.announce(self.paper.revision.get_untracked(), ranges);
                }
                Err(Rejection::TargetChanged(part)) => return report(Applied::Withheld(part)),
                Err(Rejection::EditsOverlap) => return report(Applied::Withheld("passage".into())),
            }
        }
        self.paper.save_edit(id, response.changes, move |saved| {
            report(saved.map_or_else(Applied::NotSaved, |()| Applied::Saved));
        });
    }

    /// Look up the goal of a proof for Lemma. The answer goes into the
    /// conversation; what the researcher works on is left alone.
    fn inspect(&self, run: String, declaration: &str) {
        let wanted = self.response(&run).is_some_and(|r| !r.stopping.get_untracked() && !r.is_settled());
        let (link, id) = (self.link.clone(), run.clone());
        let deliver = move |result| link.send(ToLemma::Inspected { run: id, result });
        if !wanted || self.quitting.get() {
            return deliver(Err("The question was given up.".into()));
        }
        // After a broken connection Lemma asks again. One answer is enough.
        self.lean.give_up(&run);
        self.lean.inspect(&run, declaration, &self.paper.path(), deliver);
    }

    pub fn undo_remaining(&self, response: &Response) {
        self.paper.undo_remaining(response.changes);
    }

    /// While the application is ending, begin and accept nothing more.
    pub fn set_quitting(&self, quitting: bool) {
        self.quitting.set(quitting);
    }

    pub fn set_hold(&self, hold: bool) {
        Hold::Edits.set(self.state.folder(), hold);
        self.hold.set(hold);
    }

    /// Whether a response is the newest one, which is the one to go on from.
    pub fn is_last(&self, response: &Rc<Response>) -> bool {
        self.messages.with(
            |messages| matches!(messages.last(), Some((_, Message::Response(last))) if Rc::ptr_eq(last, response)),
        )
    }
}
