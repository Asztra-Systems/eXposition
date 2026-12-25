//! The conversation about one paper, and what became of each response.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use exposition_workspace::changes::{ChangeSet, Proposal, Rejection};
use floem::prelude::*;
use floem::views::editor::Editor;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document;
use floem::views::editor::text_document::TextDocument;

use crate::manuscript::Viewer;
use crate::paper::Paper;
use crate::responder::{self, Question, Reply};
use crate::source::SourceView;

/// The scripted responder takes a moment, as a model would.
const THINKING: Duration = Duration::from_millis(700);
const EDITING: Duration = Duration::from_millis(1100);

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
    Question { prompt: String, passage: Option<(Passage, String)> },
    Response(Rc<Response>),
}

/// One answer of Lemma's, and the edits it made.
pub struct Response {
    pub progress: RwSignal<Progress>,
    pub changes: RwSignal<ChangeSet>,
}

#[derive(Clone, PartialEq)]
pub enum Progress {
    Thinking,
    Answered(Vec<&'static str>),
    /// Edits are prepared and about to be applied, or held.
    Prepared(&'static str),
    Applied(&'static str),
    /// A target changed meanwhile, so nothing was applied.
    Withheld(String),
}

impl Progress {
    pub fn is_settled(&self) -> bool {
        !matches!(self, Self::Thinking | Self::Prepared(_))
    }
}

struct Pending {
    response: Rc<Response>,
    proposal: Proposal,
    done: &'static str,
}

pub struct Conversation {
    paper: Rc<Paper>,
    source: Rc<SourceView>,
    viewer: Rc<Viewer>,
    pub messages: RwSignal<Vec<(usize, Message)>>,
    pub draft: Rc<TextDocument>,
    pub composer: RefCell<Option<Editor>>,
    /// The passage the next question is about.
    pub attached: RwSignal<Option<Passage>>,
    /// The passage the last question was about.
    subject: RefCell<Option<(Range<usize>, u64)>>,
    pending: RefCell<Option<Pending>>,
    turn: Cell<u64>,
    pub busy: RwSignal<bool>,
    /// Development only: keep prepared edits waiting until released.
    pub hold: RwSignal<bool>,
}

impl Conversation {
    pub fn new(paper: Rc<Paper>, source: Rc<SourceView>, viewer: Rc<Viewer>) -> Rc<Self> {
        let scope = paper.scope;
        Rc::new(Self {
            paper,
            source,
            viewer,
            messages: scope.create_rw_signal(Vec::new()),
            draft: scope.enter(|| Rc::new(TextDocument::new(scope, ""))),
            composer: RefCell::default(),
            attached: scope.create_rw_signal(None),
            subject: RefCell::default(),
            pending: RefCell::default(),
            turn: Cell::new(0),
            busy: scope.create_rw_signal(false),
            hold: scope.create_rw_signal(false),
        })
    }

    pub fn attach(&self, passage: Passage) {
        self.attached.set(Some(passage));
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
        if let Some(view) = self.composer.borrow().as_ref().and_then(|editor| editor.editor_view_id.get_untracked()) {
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

    pub fn send(self: &Rc<Self>) {
        let prompt = self.draft_text();
        if prompt.is_empty() || self.busy.get_untracked() {
            return;
        }
        self.set_draft("");
        let passage = self.attached.get_untracked();
        self.attached.set(None);
        if let Some(passage) = &passage {
            self.subject.replace(passage.range.clone().map(|range| (range, passage.revision)));
        }
        let shown = passage.map(|passage| {
            let place = self.place(&passage);
            (passage, place)
        });
        let reply = self.reply(&prompt);
        let response = Rc::new(Response {
            progress: self.paper.scope.create_rw_signal(Progress::Thinking),
            changes: self.paper.scope.create_rw_signal(ChangeSet::default()),
        });
        self.messages.update(|messages| {
            let next = messages.len();
            messages.push((next, Message::Question { prompt, passage: shown }));
            messages.push((next + 1, Message::Response(response.clone())));
        });
        self.busy.set(true);
        let this = self.clone();
        Timer::after(THINKING, move || this.answer(response, reply));
    }

    /// What the responder says about the text as it is now.
    fn reply(&self, prompt: &str) -> Reply {
        let subject = self.subject.borrow().clone();
        let passage = match subject.map(|(range, revision)| self.paper.log().translate(range, revision)) {
            Some(Ok(range)) => Some(range),
            None => None,
            Some(Err(_)) => {
                return Reply::Answer(vec![
                    "That passage has changed since you selected it. Select it again on the current pages, then ask \
                     once more.",
                ]);
            }
        };
        let source = self.paper.text();
        responder::reply(&Question { prompt, source: &source, revision: self.paper.revision.get_untracked(), passage })
    }

    fn answer(self: &Rc<Self>, response: Rc<Response>, reply: Reply) {
        match reply {
            Reply::Answer(paragraphs) => {
                response.progress.set(Progress::Answered(paragraphs));
                self.busy.set(false);
            }
            Reply::Edits { intent, done, proposal } => {
                response.progress.set(Progress::Prepared(intent));
                self.pending.replace(Some(Pending { response, proposal, done }));
                let turn = self.turn.get() + 1;
                self.turn.set(turn);
                let this = self.clone();
                Timer::after(EDITING, move || {
                    if this.turn.get() == turn && !this.hold.get_untracked() {
                        this.release();
                    }
                });
            }
        }
    }

    pub fn set_hold(self: &Rc<Self>, hold: bool) {
        self.hold.set(hold);
        if !hold {
            self.release();
        }
    }

    /// Apply the prepared edits to the text as it is now, or none of them.
    pub fn release(&self) {
        let Some(Pending { response, proposal, done }) = self.pending.take() else { return };
        let result = self.paper.apply(&proposal, response.changes);
        self.busy.set(false);
        match result {
            Ok(()) => {
                response.progress.set(Progress::Applied(done));
                let ranges = response.changes.with_untracked(|changes| {
                    changes.changes().iter().map(|change| change.range.clone()).collect::<Vec<_>>()
                });
                self.source.point_out(ranges.clone());
                self.viewer.announce(self.paper.revision.get_untracked(), ranges);
            }
            Err(Rejection::TargetChanged(part)) => response.progress.set(Progress::Withheld(part)),
            Err(Rejection::EditsOverlap) => response.progress.set(Progress::Withheld("passage".into())),
        }
    }

    pub fn undo_remaining(&self, response: &Response) {
        self.paper.undo_remaining(response.changes);
    }
}
