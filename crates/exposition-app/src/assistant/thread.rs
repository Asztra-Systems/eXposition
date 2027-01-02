//! One conversation with Lemma: what was asked and answered, and the question that is
//! being written.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use exposition_workspace::changes::ChangeSet;
use exposition_workspace::files::ContentHash;
use exposition_workspace::lemma::receipts::{Quote, Receipt, Turn, fresh};
use exposition_workspace::lemma::said::{Exchange, Part, Took};
use exposition_workspace::lemma::{Lane, Provider};
use floem::ViewId;
use floem::prelude::*;
use floem::views::editor::Editor;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document;
use floem::views::editor::text_document::TextDocument;
use serde_json::Value;

use super::choices::{Choices, Leave, Web};
use super::materials::Material;

/// Where a passage was read, which says how it is followed to where it is now.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// In an open file, at this revision of it.
    Source { document: String, revision: u64 },
    /// On the pages, which were made of this text of the file.
    Page { hash: ContentHash },
    /// In a PDF that nobody typesets here, with these bytes. Pages count from 0, and the label
    /// is what is printed on the first one.
    Paper { hash: ContentHash, pages: (usize, usize), label: Option<String> },
}

/// What a question is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Passage {
    pub path: PathBuf,
    /// As the file is shown, such as `chapters/main.tex`.
    pub file: String,
    /// What the researcher sees of it.
    pub text: String,
    /// Where it is in the text that it was read from. `None` for what LaTeX made up.
    pub range: Option<Range<usize>>,
    pub origin: Origin,
}

impl Passage {
    pub fn is_in_paper(&self) -> bool {
        matches!(self.origin, Origin::Paper { .. })
    }
}

/// Why what is selected is not handed over, and what of it could be.
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    pub reason: String,
    pub parts: Vec<Passage>,
}

/// The project that a conversation is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scoped {
    /// Its name for Lemma, which says nothing about where it is.
    pub name: String,
    pub root: PathBuf,
}

impl Scoped {
    pub fn shown(&self) -> String {
        self.root
            .file_name()
            .map_or_else(|| self.root.display().to_string(), |name| name.to_string_lossy().into_owned())
    }
}

/// What a question was given when it was sent. Nothing of it is kept beyond this
/// session: whoever goes on later says it again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grants {
    /// The project, how far it goes there, and whether the researcher trusts it.
    pub workspace: Option<(String, Leave, bool)>,
    pub computation: Option<Value>,
    pub helpers: Leave,
    pub web: Web,
    /// Whether the last three were said here. What was taken back here stays that way. If
    /// they were not, Lemma's record tells what the question had.
    pub is_said: bool,
}

/// Something that Lemma has changed, and whether it still stands.
pub struct Change {
    pub receipt: RwSignal<Receipt>,
    /// The changes in a text. They are followed through every edit while that is open.
    pub set: RwSignal<Option<RwSignal<ChangeSet>>>,
    pub is_followed: Cell<bool>,
    /// For a whole file: whether the researcher has taken it back.
    pub is_undone: RwSignal<bool>,
}

/// A question with what has come of it.
pub struct Asked {
    pub number: u64,
    /// The name of the command that asked it. Empty for one that was read later.
    pub command: RefCell<String>,
    pub provider: Provider,
    /// Which Lemma of the provider works on it.
    pub seat: Cell<u8>,
    /// As it was written.
    pub question: String,
    pub quote: Option<Quote>,
    pub turn: RefCell<Option<Turn>>,
    /// How far Lemma is, as it is shown. It follows `now` a moment later.
    pub said: RwSignal<Exchange>,
    pub now: RefCell<Exchange>,
    pub changes: RwSignal<Vec<Rc<Change>>>,
    pub grants: RefCell<Grants>,
    /// The approvals that the researcher gave in this session.
    pub approved: RefCell<HashSet<String>>,
    /// What the researcher has just added, until the model gets to read it.
    pub adding: RwSignal<Option<String>>,
    /// A command about it is on its way, and this is what it will be.
    pub acting: RwSignal<Option<&'static str>>,
    /// The work of an attempt that is no answer.
    pub provisional: RwSignal<Option<String>>,
    pub usage: RwSignal<Option<Value>>,
    pub sources: RwSignal<Option<Value>>,
    pub helpers: RwSignal<Option<Value>>,
    /// The files that programs have left for good.
    pub left: RwSignal<Vec<super::records::Kept>>,
    /// What could not be done about it, in a sentence.
    pub trouble: RwSignal<Option<String>>,
    /// Whether the details are open.
    pub is_open: RwSignal<bool>,
    /// Missing events were asked for.
    pub is_catching_up: Cell<bool>,
    /// What asks it, to be said again if nobody has confirmed it. There is no secret in it.
    pub line: RefCell<Option<(&'static str, String)>>,
    /// Nobody knows whether it has begun.
    pub is_unsure: RwSignal<bool>,
}

impl Asked {
    pub fn new(scope: Scope, provider: Provider, question: String, quote: Option<Quote>, now: Exchange) -> Rc<Self> {
        Rc::new(Self {
            number: xvc_core::next_id(),
            command: RefCell::default(),
            provider,
            seat: Cell::new(0),
            question,
            quote,
            turn: RefCell::default(),
            said: scope.create_rw_signal(now.clone()),
            now: RefCell::new(now),
            changes: scope.create_rw_signal(Vec::new()),
            grants: RefCell::default(),
            approved: RefCell::default(),
            adding: scope.create_rw_signal(None),
            acting: scope.create_rw_signal(None),
            provisional: scope.create_rw_signal(None),
            usage: scope.create_rw_signal(None),
            sources: scope.create_rw_signal(None),
            helpers: scope.create_rw_signal(None),
            left: scope.create_rw_signal(Vec::new()),
            trouble: scope.create_rw_signal(None),
            is_open: scope.create_rw_signal(false),
            is_catching_up: Cell::new(false),
            line: RefCell::default(),
            is_unsure: scope.create_rw_signal(false),
        })
    }

    pub fn lane(&self) -> Lane {
        Lane { provider: self.provider, seat: self.seat.get() }
    }

    pub fn run(&self) -> String {
        self.now.borrow().run.clone()
    }

    pub fn take(&self, event: &Value) -> Took {
        self.now.borrow_mut().take(event)
    }

    /// Show what is known.
    pub fn show(&self) {
        let has_come = |text: &String| {
            let now = self.now.borrow();
            now.is_over() || now.parts.iter().any(|part| matches!(part, Part::Added(added) if added == text))
        };
        if self.adding.with_untracked(|adding| adding.as_ref().is_some_and(has_come)) {
            self.adding.set(None);
        }
        let is_new = self.said.with_untracked(|said| *said != *self.now.borrow());
        if is_new {
            self.said.set(self.now.borrow().clone());
        }
    }

    /// Whether Lemma still works on it, or will by itself.
    pub fn is_open_question(&self) -> bool {
        !self.now.borrow().is_over()
    }
}

/// Something to be said above the composer, with what can be done.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// There is nobody who pays, or Lemma is not there.
    Connect(String),
    /// Another account than the one that has paid so far.
    Payer,
    /// A public search has no limit in dollars, and there is one.
    Uncapped,
    /// Only saved pages were to be searched, and this provider has live ones only.
    OnlyLive,
    /// Lemma is at the question of another conversation. This one goes out after it.
    Waiting(Box<Waiting>),
    Trouble(String),
}

/// A question that is sent once Lemma is free, if it still is the same then.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub question: String,
    pub attached: Option<Passage>,
    pub subject: Option<Passage>,
    /// The numbers of what was attached to it.
    pub materials: Vec<u64>,
}

pub struct Thread {
    pub number: u64,
    /// The same from one time to the next.
    pub key: RefCell<String>,
    /// The name of the project that it is shown with.
    pub home: RefCell<Option<String>>,
    /// There are earlier questions that nobody has seen here.
    pub is_unread: Cell<bool>,
    pub provider: Provider,
    pub project: Option<Scoped>,
    /// Everything in it may be looked up in public. It has no project.
    pub is_public: bool,
    pub conversation: RwSignal<Option<String>>,
    pub title: RwSignal<String>,
    pub asked: RwSignal<Vec<Rc<Asked>>>,
    /// The first event that is here, if there are older ones.
    pub earlier: RwSignal<Option<(String, u64)>>,
    pub is_loading: RwSignal<bool>,
    /// The question is being put together.
    pub is_sending: RwSignal<bool>,

    pub draft: Rc<TextDocument>,
    pub composer: RefCell<Option<Editor>>,
    pub attached: RwSignal<Option<Passage>>,
    pub refused: RwSignal<Option<Refused>>,
    /// Where the conversation is in the window while it is shown, and its message in that.
    pub area: Cell<Option<ViewId>>,
    pub sheet: Cell<Option<ViewId>>,
    /// The files that go along, those that went with an earlier question among them.
    pub materials: RwSignal<Vec<Rc<Material>>>,
    /// The PDF that is read by itself was put there without a word from anybody.
    pub offered: RefCell<Option<PathBuf>>,
    /// The one that was taken away last, and where it was.
    pub removed: RwSignal<Option<(usize, Rc<Material>)>>,
    /// What the last question was about, unless something else was pointed at since.
    pub subject: RwSignal<Option<Passage>>,
    /// Whether the next question is about the project at all.
    pub with_project: RwSignal<bool>,
    /// How far the next question may go, if the researcher has said so for it alone.
    pub leave: RwSignal<Option<Leave>>,
    /// What holds for the questions of this conversation.
    pub choices: RwSignal<Choices>,
    pub notice: RwSignal<Option<Notice>>,
    /// The account that the researcher agreed to, for the next question.
    pub agreed: RefCell<Option<String>>,
    pub enlarged: RwSignal<Option<super::Enlarged>>,
    /// What `--conversation-demo` shows. It is never sent or kept.
    #[cfg(debug_assertions)]
    pub staged: RwSignal<Vec<(Rc<Asked>, Rc<crate::staged::Reply>)>>,
}

impl Thread {
    pub fn new(
        scope: Scope,
        project: Option<Scoped>,
        is_public: bool,
        conversation: Option<String>,
        choices: Choices,
    ) -> Rc<Self> {
        Rc::new(Self {
            number: xvc_core::next_id(),
            key: RefCell::new(fresh("c")),
            home: RefCell::default(),
            is_unread: Cell::default(),
            offered: RefCell::default(),
            provider: choices.provider,
            with_project: scope.create_rw_signal(project.is_some()),
            project,
            is_public,
            conversation: scope.create_rw_signal(conversation),
            title: scope.create_rw_signal(String::new()),
            asked: scope.create_rw_signal(Vec::new()),
            earlier: scope.create_rw_signal(None),
            is_loading: scope.create_rw_signal(false),
            is_sending: scope.create_rw_signal(false),
            draft: scope.enter(|| Rc::new(TextDocument::new(scope, ""))),
            composer: RefCell::default(),
            attached: scope.create_rw_signal(None),
            refused: scope.create_rw_signal(None),
            area: Cell::default(),
            sheet: Cell::default(),
            materials: scope.create_rw_signal(Vec::new()),
            removed: scope.create_rw_signal(None),
            subject: scope.create_rw_signal(None),
            leave: scope.create_rw_signal(None),
            choices: scope.create_rw_signal(choices),
            notice: scope.create_rw_signal(None),
            agreed: RefCell::default(),
            enlarged: scope.create_rw_signal(None),
            #[cfg(debug_assertions)]
            staged: scope.create_rw_signal(Vec::new()),
        })
    }

    /// Whether nothing was asked in it so far.
    pub fn is_new(&self) -> bool {
        self.conversation.with(Option::is_none) && self.asked.with(Vec::is_empty)
    }

    /// The question that is not over, if there is one.
    pub fn open_question(&self) -> Option<Rc<Asked>> {
        self.asked.with(|all| all.iter().find(|one| one.said.with(|said| !said.is_over())).cloned())
    }

    /// Whether Lemma works on something here.
    pub fn is_busy(&self) -> bool {
        self.asked.with(|all| all.iter().any(|one| one.said.with(Exchange::is_active)))
    }

    pub fn find(&self, run: &str) -> Option<Rc<Asked>> {
        self.asked.with_untracked(|all| all.iter().find(|one| one.now.borrow().run == run).cloned())
    }

    pub fn add(&self, asked: Rc<Asked>) {
        self.enlarged.set(None);
        self.asked.update(|all| all.push(asked));
    }

    pub fn remove(&self, number: u64) {
        self.asked.update(|all| all.retain(|one| one.number != number));
    }

    /// Whether this is the last one, from which the conversation goes on.
    pub fn is_last(&self, number: u64) -> bool {
        self.asked.with(|all| all.last().is_some_and(|last| last.number == number))
    }

    // The question that is being written

    pub fn draft_text(&self) -> String {
        String::from(&self.draft.text()).trim().to_owned()
    }

    /// Whether something was written or attached that would be missed.
    pub fn has_words(&self) -> bool {
        !self.draft_text().is_empty()
            || self
                .materials
                .with_untracked(|all| all.iter().any(|one| !one.is_sent.get_untracked() && !self.is_offered(one)))
    }

    pub fn has_draft(&self) -> bool {
        self.has_words() || self.attached.with_untracked(Option::is_some)
    }

    /// Write something where the caret is, in the place of what is selected.
    pub fn write(&self, text: &str) {
        let Some(composer) = self.composer.borrow().clone() else {
            return self.set_draft(&format!("{}{text}", String::from(&self.draft.text())));
        };
        let place = composer.cursor.with_untracked(|cursor| cursor.edit_selection(&composer.rope_text()));
        let start = place.min_offset();
        self.draft.edit_single(place, text, EditType::InsertChars);
        let end = Selection::caret(start + text.len(), CursorAffinity::Backward);
        composer.cursor.set(Cursor::new(CursorMode::Insert(end), None, None));
    }

    pub fn set_draft(&self, text: &str) {
        let all = Selection::region(0, self.draft.text().len(), CursorAffinity::Backward);
        self.draft.edit_single(all, text, EditType::Other);
        if let Some(composer) = &*self.composer.borrow() {
            let end = Selection::caret(text.len(), CursorAffinity::Backward);
            composer.cursor.set(Cursor::new(CursorMode::Insert(end), None, None));
        }
    }

    /// Put a question into the composer, ready to be sent.
    pub fn suggest(&self, question: &str) {
        self.set_draft(question);
        self.focus_composer();
        // A menu that this was chosen from gives the focus back when it closes. Whoever
        // then types is not to write into the paper.
        let view = self.composer_view();
        Timer::next_frame(move || {
            if let Some(view) = view {
                view.request_focus();
            }
        });
    }

    fn composer_view(&self) -> Option<floem::ViewId> {
        self.composer.borrow().as_ref().and_then(|editor| editor.editor_view_id.try_get_untracked()?)
    }

    pub fn focus_composer(&self) {
        if let Some(view) = self.composer_view() {
            view.request_focus();
        }
    }

    /// Whether this is the PDF that came along by itself.
    pub fn is_offered(&self, material: &Material) -> bool {
        self.offered.borrow().as_ref().is_some_and(|path| material.path.with_untracked(|one| one == path))
    }

    pub fn attach(&self, passage: Passage) {
        self.refused.set(None);
        self.attached.set(Some(passage));
    }

    /// Say why what was selected is not handed over. What was there before is not
    /// meant any more either.
    pub fn refuse(&self, refused: Refused) {
        self.attached.set(None);
        self.subject.set(None);
        self.refused.set(Some(refused));
    }

    /// The next question is not about that.
    pub fn detach(&self) {
        self.attached.set(None);
        self.subject.set(None);
        self.refused.set(None);
    }
}
