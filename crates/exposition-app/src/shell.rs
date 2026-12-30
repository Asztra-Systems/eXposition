//! The window: its regions and status bar, which paper is open, and which panes
//! are shown.

mod closing;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::language::Program;
use exposition_workspace::project::{self, Kind};
use exposition_workspace::research::fetch::Registers;
use exposition_workspace::research::shelf;
use exposition_workspace::state::State;
use exposition_workspace::tex::Effort;
use floem::ViewId;
use floem::context::EventCx;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::Size;
use floem::prelude::*;
use floem::reactive::ReadSignal;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use xvc_core::{held_tab, work_area};

use crate::explorer::Tree;
use crate::file::{OpenFile, SaveState};
use crate::finder::Finder;
use crate::frame::{self, Frame};
use crate::kept::{self, Kept};
use crate::layout::{self, Arrangement, Columns, FILES, Placement};
use crate::lean::{Lean, LeanFile};
use crate::menu::Menu;
use crate::names::Names;
use crate::over::{self, Over, Stops};
use crate::palette::Purpose;
use crate::panes::{OpenDocument, Panes};
use crate::paper::{BuildState, Paper};
use crate::past::Past;
use crate::preferences::{Look, Owner, Preferences};
use crate::projects::{Project, Projects};
use crate::reader::reference::Reference;
use crate::reader::{Desk, Views, is_same};
use crate::session::Session;
use crate::source::SourceView;
use crate::sources::Sources;
use crate::tabs::Tabs;
use crate::theme::{self, StyleExt};
use crate::tracking::Tracking;
use crate::wayfinding::{BeforeProof, Trail, Ways};
use crate::widgets::{
    Axis, has_caret, icon, icon_button, icon_of, key_came_up, key_went_down, notice, pointer_went_down, press_button,
    spacer, splitter, text, with_live_tip,
};
use crate::{demo, explorer, infoview, lemma, manuscript, menu, past_view, settings, start};

/// The parts of the window that can have the keyboard, in reading order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Region {
    Files,
    /// The tabs with what is in front, or Settings.
    Tabs,
    InfoView,
    Lemma,
    Pages,
}

const REGIONS: [Region; 5] = [Region::Files, Region::Tabs, Region::InfoView, Region::Lemma, Region::Pages];

/// The region after `from`, or before it, of those that are `shown`.
fn next_region(from: Option<Region>, forward: bool, shown: impl Fn(Region) -> bool) -> Option<Region> {
    let count = REGIONS.len();
    let at = from.and_then(|from| REGIONS.iter().position(|region| *region == from));
    let step = |by: usize| match (at, forward) {
        (Some(at), true) => (at + by) % count,
        (Some(at), false) => (at + count - by) % count,
        (None, true) => by - 1,
        (None, false) => count - by,
    };
    (1..=count).map(|by| REGIONS[step(by)]).find(|region| shown(*region))
}

pub struct Shell {
    /// The folder of the project. Without one there may still be a PDF.
    pub folder: RwSignal<Option<PathBuf>>,
    /// The files that are open in an editor, except those of Lean.
    pub sources: Rc<Sources>,
    /// The paper that is built, if the project has one.
    pub session: RwSignal<Option<Rc<Session>>>,
    /// The main document that was chosen and is not there any more.
    pub vanished: RwSignal<Option<PathBuf>>,
    /// Those that could be the main document, for the researcher to choose from.
    pub candidates: RwSignal<Vec<PathBuf>>,
    pub lean: Rc<Lean>,
    /// What is known of the names in LaTeX and in Typst.
    pub texlab: Rc<Names>,
    pub tinymist: Rc<Names>,
    pub trail: RefCell<Trail>,
    /// The statement whose proof was looked at last, and how it was left.
    pub followed: RefCell<Option<(String, BeforeProof)>>,
    pub ways: RwSignal<Ways>,
    /// The bibliographies that were read.
    pub works: shelf::Known,
    pub registers: std::cell::OnceCell<Arc<Registers>>,
    /// Whether a public register may be asked about a paper.
    pub lookups: RwSignal<bool>,
    pub finder: Rc<Finder>,
    /// Counts what was asked about names, so that a late answer is known.
    pub asking: Rc<Cell<u64>>,
    /// Counts the PDFs that were chosen for an entry. The last one counts.
    pub choosing: Cell<u64>,
    /// The PDFs that are open for reading.
    pub references: ReadSignal<Vec<Rc<Reference>>>,
    pub desk: Desk,
    pub trouble: RwSignal<Option<String>>,
    /// Something about the files that is worth knowing and no trouble.
    pub note: RwSignal<Option<String>>,
    /// Files that follow another program, until that is said.
    pub following: RefCell<Vec<String>>,
    /// What else has to be said then.
    pub also: RefCell<Vec<String>>,
    pub scope: Scope,
    /// What this application and Lemma share, generated files included.
    pub state: Arc<State>,
    pub projects: Projects,
    /// The projects of the start view and of the menu, the latest first.
    pub recents: RwSignal<Rc<Vec<Project>>>,
    /// Their folders that are not there now.
    pub missing: RwSignal<Vec<PathBuf>>,
    /// The source that was in front last, whatever is there now.
    pub last_source: RefCell<Option<PathBuf>>,
    /// The main document that was chosen, when it could not be read.
    pub unread: RefCell<Option<PathBuf>>,
    pub recording: Cell<u64>,
    pub tracking: Tracking,
    /// The versions of the project, while they are looked at.
    pub past: RwSignal<Option<Rc<Past>>>,

    pub tree: Rc<Tree>,
    pub tree_area: Cell<Option<ViewId>>,
    /// Something is on its way to the Recycle Bin.
    pub is_deleting: Cell<bool>,
    pub over: RwSignal<Option<Over>>,
    pub stops_over: Stops,
    pub quitting: RwSignal<bool>,
    /// What the researcher gave up, until it goes.
    given_up: RefCell<closing::Losses>,

    pub panes: Panes,
    pub frame: Rc<Frame>,
    preferences: Rc<Preferences>,
    /// Whose arrangement is shown, and how it was when it was saved last.
    owner: RefCell<Option<Owner>>,
    kept: Cell<Arrangement>,
    saving: Cell<u64>,
    body: RwSignal<Size>,

    /// The region that has the keyboard, or had it last.
    pub region: RwSignal<Option<Region>>,
    /// The view that has it. While a press is on its way, this is still the one that had it before.
    pub keyboard: Cell<Option<ViewId>>,
    /// It was reached with a key, so it is marked.
    is_marked: RwSignal<bool>,
    /// What gets the keyboard in a region that has no text of its own.
    stops: RefCell<HashMap<Region, ViewId>>,
    first_setting: Cell<Option<ViewId>>,
    /// Where the keyboard was before Settings.
    before_settings: Cell<Option<Region>>,
}

impl Shell {
    pub fn new(state: Arc<State>, preferences: Preferences) -> Rc<Self> {
        let scope = Scope::current();
        let trouble = scope.create_rw_signal(None);
        let session = scope.create_rw_signal(None::<Rc<Session>>);
        let main = scope.create_memo(move |_| session.with(|session| Some(session.as_ref()?.source.file.number)));
        let panes = Panes::new(scope, main);
        let preferences = Rc::new(preferences);
        let lookups = scope.create_rw_signal(preferences.lookups());
        let desk = Desk { views: Rc::new(Views::in_folder(state.folder())), stage: scope.create_rw_signal(None) };
        let sources = Sources::new(state.clone(), scope, panes);
        let folder = sources.folder;
        let lean = Lean::new(state.clone(), scope, panes, trouble);
        let shell = Rc::new(Self {
            texlab: Names::new(Program::TexLab, state.clone(), scope, sources.clone(), session),
            tinymist: Names::new(Program::Tinymist, state.clone(), scope, sources.clone(), session),
            trail: RefCell::default(),
            followed: RefCell::default(),
            ways: scope.create_rw_signal(Ways::default()),
            works: shelf::Known::default(),
            registers: std::cell::OnceCell::new(),
            lookups,
            finder: Finder::new(scope),
            asking: lean.asking.clone(),
            choosing: Cell::default(),
            lean,
            references: panes.references(),
            frame: Frame::new(scope, preferences.clone(), desk.stage),
            desk,
            tree: Tree::new(scope, folder),
            tree_area: Cell::default(),
            is_deleting: Cell::default(),
            over: scope.create_rw_signal(None),
            stops_over: Stops::default(),
            folder,
            sources,
            session,
            vanished: scope.create_rw_signal(None),
            candidates: scope.create_rw_signal(Vec::new()),
            projects: Projects::in_folder(state.folder()),
            recents: scope.create_rw_signal(Rc::default()),
            missing: scope.create_rw_signal(Vec::new()),
            last_source: RefCell::default(),
            unread: RefCell::default(),
            recording: Cell::default(),
            tracking: Tracking::default(),
            past: scope.create_rw_signal(None),
            note: scope.create_rw_signal(None),
            following: RefCell::default(),
            also: RefCell::default(),
            trouble,
            scope,
            state,
            quitting: scope.create_rw_signal(false),
            given_up: RefCell::default(),
            panes,
            preferences,
            owner: RefCell::default(),
            kept: Cell::default(),
            saving: Cell::default(),
            body: scope.create_rw_signal(Size::new(1440.0, 828.0)),
            region: scope.create_rw_signal(None),
            keyboard: Cell::default(),
            is_marked: scope.create_rw_signal(false),
            stops: RefCell::default(),
            first_setting: Cell::default(),
            before_settings: Cell::default(),
        });
        shell.hear_of_writes();
        shell.follow_finder();
        shell.remember();
        shell.record_changes();
        shell.begin_tracking();
        shell.load_recents();
        shell
    }

    /// Whatever is open by now has taken what it could from the small files of
    /// this user.
    fn say_what_was_damaged(&self) {
        let views = self.desk.views.clone();
        views.find(Path::new(""));
        let all = [Some(&self.preferences.kept), Some(&self.projects.kept), views.kept.as_ref()];
        let aside: Vec<PathBuf> = all.into_iter().flatten().filter_map(Kept::take_aside).collect();
        if let Some(told) = kept::told(&aside) {
            self.trouble.set(Some(told));
        }
    }

    // What is remembered

    /// Follow whose arrangement it is, and save what the researcher changes.
    fn remember(self: &Rc<Self>) {
        let (session, files, folder) = (self.session, self.lean.files, self.folder);
        let owner = self.scope.enter(|| {
            Memo::new(move |_| match session.with(|session| session.as_ref().map(|one| one.paper.path())) {
                Some(paper) => Some(Owner::Paper(paper)),
                None if files.with(|files| !files.is_empty()) => Some(Owner::Lean),
                // Notes have only their folder. A PDF on its own has no arrangement.
                None => folder.get().map(Owner::Paper),
            })
        });
        let shell = Rc::downgrade(self);
        self.scope.create_effect(move |_| {
            let owner = owner.get();
            if let Some(shell) = shell.upgrade() {
                Effect::untrack(|| shell.arrange_for(owner));
            }
        });
        let (shell, layout) = (Rc::downgrade(self), self.panes.layout);
        self.scope.create_effect(move |_| {
            layout.track();
            if let Some(shell) = shell.upgrade() {
                shell.save_soon();
            }
        });
        let (preferences, lookups) = (self.preferences.clone(), self.lookups);
        self.scope.create_effect(move |before: Option<bool>| {
            let are_allowed = lookups.get();
            if before.is_some_and(|before| before != are_allowed) {
                preferences.set_lookups(are_allowed);
            }
            are_allowed
        });
        let preferences = self.preferences.clone();
        self.scope.create_effect(move |before| {
            let look = Look { appearance: theme::appearance(), code_size: theme::code_size() };
            if let Some(before) = before.filter(|before| *before != look) {
                preferences.set_look(before, look);
            }
            look
        });
    }

    fn arrange_for(&self, owner: Option<Owner>) {
        self.save_layout();
        let known = owner.as_ref().and_then(|owner| self.preferences.arrangement(owner));
        let layout = known.unwrap_or_else(|| self.usual_layout(owner.as_ref()));
        self.owner.replace(owner);
        self.kept.set(layout);
        Effect::batch(|| {
            self.panes.revealed.set(false);
            self.panes.layout.set(layout);
        });
    }

    fn usual_layout(&self, owner: Option<&Owner>) -> Arrangement {
        Arrangement {
            // The folder of a PDF is none of our business.
            files: owner.is_some() || self.references.with_untracked(Vec::is_empty),
            // The sample is about working with Lemma.
            dock: matches!(owner, Some(Owner::Paper(path)) if demo::is_working_copy(&self.state, path)),
            ..Arrangement::default()
        }
    }

    /// Save once nothing has moved for a moment.
    fn save_soon(self: &Rc<Self>) {
        let count = self.saving.get() + 1;
        self.saving.set(count);
        let shell = self.clone();
        Timer::after(Duration::from_millis(400), move || {
            if shell.saving.get() == count {
                shell.save_layout();
            }
        });
    }

    fn save_layout(&self) {
        let layout = self.panes.layout.get_untracked();
        if self.kept.replace(layout) != layout
            && let Some(owner) = &*self.owner.borrow()
        {
            self.preferences.set_arrangement(owner, layout);
        }
    }

    // Panes. These are the ways to change the arrangement: they keep every view
    // alive, leave something to see, and say where the keyboard goes.

    pub fn toggle_files(self: &Rc<Self>) {
        if self.folder.with_untracked(Option::is_none) {
            return;
        }
        self.panes.layout.update(|layout| layout.files = !layout.files);
        self.keep_keyboard();
    }

    pub fn toggle_pages(self: &Rc<Self>) {
        if self.session.with_untracked(Option::is_some) {
            self.panes.layout.update(|layout| layout.pages = !layout.pages);
            self.keep_keyboard();
        }
    }

    /// Show Lemma below the tabs, or hide the conversation wherever it is.
    pub fn toggle_dock(self: &Rc<Self>) {
        if self.session.with_untracked(Option::is_none) {
            return;
        }
        let shows = Effect::untrack(|| self.lemma_shows());
        Effect::batch(|| {
            self.panes.revealed.set(false);
            self.panes.layout.update(|layout| {
                layout.expanded = false;
                layout.dock = !shows;
            });
        });
        if shows { self.keep_keyboard() } else { self.focus(Region::Lemma) }
    }

    /// Give Lemma the place of the tabs, or go back to them as they were.
    pub fn toggle_lemma_expanded(self: &Rc<Self>) {
        if self.session.with_untracked(Option::is_none) {
            return;
        }
        let expand = !Effect::untrack(|| self.panes.is_lemma_expanded());
        Effect::batch(|| {
            self.panes.settings.set(false);
            self.panes.revealed.set(false);
            self.panes.layout.update(|layout| layout.expanded = expand);
        });
        self.focus(if expand { Region::Lemma } else { Region::Tabs });
    }

    pub fn toggle_info(self: &Rc<Self>) {
        if Effect::untrack(|| self.is_lean() && self.tabs_show()) {
            self.panes.layout.update(|layout| layout.info = !layout.info);
            self.keep_keyboard();
        }
    }

    /// Go back to the usual panes and sizes, here and nowhere else.
    pub fn reset_layout(self: &Rc<Self>) {
        let layout = self.usual_layout(self.owner.borrow().as_ref());
        Effect::batch(|| {
            self.panes.revealed.set(false);
            self.panes.layout.set(layout);
        });
        self.keep_keyboard();
    }

    pub fn toggle_settings(self: &Rc<Self>) {
        let is_open = self.panes.settings.get_untracked();
        if !is_open {
            self.before_settings.set(self.region.get_untracked());
            self.panes.settings.set(true);
            return self.focus(Region::Tabs);
        }
        self.panes.settings.set(false);
        let before = self.before_settings.take();
        // Who went on in another pane meanwhile stays there.
        if self.region.get_untracked().is_some_and(|region| region != Region::Tabs) {
            return self.keep_keyboard();
        }
        match before.filter(|region| Effect::untrack(|| self.shows(*region))) {
            Some(region) => self.focus(region),
            None => self.focus(self.main_region()),
        }
    }

    /// Open the View menu below its button, or close it.
    pub fn toggle_menu(self: &Rc<Self>) {
        if self.close_menu() {
            return;
        }
        let menu = Effect::untrack(|| {
            let layout = self.panes.layout.get();
            let mut menu = Menu::default();
            if self.folder.with(Option::is_some) {
                menu = menu.choice("Files", "Ctrl+B", layout.files, Self::toggle_files);
            }
            if self.has_paper() {
                menu = menu.choice("Manuscript", "Ctrl+M", layout.pages, Self::toggle_pages);
                menu = menu.choice("Lemma", "Ctrl+J", self.lemma_shows(), Self::toggle_dock);
            }
            if self.is_lean() && self.tabs_show() {
                menu = menu.choice("InfoView", "Ctrl+I", layout.info, Self::toggle_info);
            }
            menu = menu.rule();
            if self.has_paper() {
                let is_expanded = self.panes.is_lemma_expanded();
                menu = menu.choice("Expand Lemma", "Ctrl+E", is_expanded, Self::toggle_lemma_expanded);
            }
            menu = menu.choice("Reset Layout", "", false, Self::reset_layout);
            if self.folder.with(Option::is_some) {
                menu = menu.rule().choice("History", "Ctrl+Shift+H", false, Self::open_history);
            }
            menu
        });
        self.show_menu(menu, Frame::below_view(self.lean.window.get_untracked().width));
    }

    // The keyboard

    /// Whether a region can be seen.
    fn shows(&self, region: Region) -> bool {
        match region {
            Region::Files => self.folder.with(Option::is_some) && self.panes.layout.with(|layout| layout.files),
            Region::Tabs => self.tabs_show() && (self.has_front() || self.panes.settings.get()),
            Region::InfoView => self.info_shows(),
            Region::Lemma => self.lemma_shows(),
            Region::Pages => self.pages_show(),
        }
    }

    /// The place to work in. Where there is no text yet, that is the file list.
    pub fn main_region(&self) -> Region {
        Effect::untrack(|| match () {
            () if !self.tabs_show() => Region::Lemma,
            () if self.has_front() || self.panes.settings.get() || !self.shows(Region::Files) => Region::Tabs,
            () => Region::Files,
        })
    }

    /// Give a region the keyboard. What was hidden has to be laid out first.
    pub fn focus(self: &Rc<Self>, region: Region) {
        if self.past.with_untracked(Option::is_some) {
            // It goes there when the history is closed.
            return self.region.set(Some(region));
        }
        let shell = self.clone();
        Timer::next_frame(move || Effect::untrack(|| shell.focus_now(region)));
    }

    fn focus_now(&self, region: Region) {
        let stop = |view: Option<ViewId>| {
            if let Some(view) = view {
                view.request_focus();
            }
        };
        match region {
            Region::Tabs if self.panes.settings.get() => stop(self.first_setting.get()),
            Region::Tabs => {
                if let Some(document) = self.panes.in_use().and_then(|number| self.panes.document(number)) {
                    document.focus();
                }
            }
            Region::Lemma => {
                if let Some(session) = self.session() {
                    session.conversation.focus_composer();
                }
            }
            Region::Pages => {
                if let Some(session) = self.session() {
                    session.viewer.reader.focus();
                }
            }
            // The goals can be read and looked into with the keys.
            Region::InfoView if !self.lean.info.caret.sheet.is_empty() => self.lean.info.caret.sheet.focus(),
            Region::Files | Region::InfoView => stop(self.stops.borrow().get(&region).copied()),
        }
    }

    /// What lay over the window is gone, and the keyboard returns to where it was.
    pub fn give_keyboard_back(self: &Rc<Self>) {
        if let Some(past) = self.past.get_untracked() {
            return past.focus_list();
        }
        let is_shown = |region: &Region| Effect::untrack(|| self.shows(*region));
        if let Some(region) = self.region.get_untracked() {
            self.focus(Some(region).filter(is_shown).unwrap_or_else(|| self.main_region()));
        }
    }

    pub fn set_stop(&self, region: Region, view: ViewId) {
        self.stops.borrow_mut().insert(region, view);
    }

    /// After a change of the panes the keyboard stays where it was, or goes to
    /// the working area when that is hidden.
    fn keep_keyboard(self: &Rc<Self>) {
        let Some(region) = self.region.get_untracked() else { return };
        if !Effect::untrack(|| self.shows(region)) {
            self.focus(self.main_region());
        } else if !has_caret() {
            // The press on a button took it.
            self.focus(region);
        }
    }

    fn step_region(self: &Rc<Self>, forward: bool) {
        let next = next_region(self.region.get_untracked(), forward, |region| Effect::untrack(|| self.shows(region)));
        if let Some(region) = next {
            self.is_marked.set(true);
            self.region.set(Some(region));
            self.focus(region);
        }
    }

    /// Whether something lies over the window that the keyboard belongs to.
    pub fn is_covered(&self) -> bool {
        self.over.with_untracked(Option::is_some) || self.frame.popup.with_untracked(Option::is_some)
    }

    /// Follow whether the keyboard is in this region.
    fn region<V: IntoView + 'static>(&self, region: Region, view: V) -> Stack {
        let now = self.region;
        // It has no text of its own that could have the keyboard.
        let view = if region == Region::InfoView {
            let view = view.accessible_label("InfoView").style(|s| s.keyboard_navigable()).into_view();
            self.set_stop(region, view.id());
            view.into_any()
        } else {
            view.into_any()
        };
        Stack::new()
            .children(view)
            .on_event_cont(listener::FocusGained, move |_, _| now.set(Some(region)))
            .on_event_cont(listener::PointerDown, move |_, _| now.set(Some(region)))
    }

    /// Whether a key led to this region.
    pub fn is_marked_at(&self, region: Region) -> bool {
        self.is_marked.get() && self.region.get() == Some(region)
    }

    /// The edge of a region, which shows where a key led to.
    fn edge(&self, region: Region) -> impl Fn() -> Color + use<> {
        let (now, is_marked) = (self.region, self.is_marked);
        let is_here = Memo::new(move |_| is_marked.get() && now.get() == Some(region));
        move || if is_here.get() { theme::focus() } else { theme::ring() }
    }

    /// Open a PDF for reading, or bring it to the front.
    pub fn open_reference(self: &Rc<Self>, path: &Path) {
        self.leave_for(path);
        self.bring_reference(path);
    }

    /// Remember where one was before a paper comes to the front.
    pub fn leave_for(self: &Rc<Self>, path: &Path) {
        if !Effect::untrack(|| self.front_path()).is_some_and(|front| is_same(&front, path)) {
            self.leave_spot();
        }
    }

    /// Open a PDF or bring its tab to the front.
    pub fn bring_reference(self: &Rc<Self>, path: &Path) {
        self.trouble.set(None);
        let is_it = |one: &&Rc<Reference>| is_same(&one.path, path);
        let known = self.references.with_untracked(|all| all.iter().find(is_it).cloned());
        if let Some(known) = &known {
            // It may have changed since.
            known.load();
        }
        let reference = known.unwrap_or_else(|| {
            let reference = Reference::open(self.scope, self.desk.clone(), path, self.keep());
            self.host_reference(&reference);
            self.panes.open(OpenDocument::Reference(reference.clone()));
            reference
        });
        self.panes.show(Some(reference.number));
        // Its pages may have to be laid out first.
        Timer::next_frame(move || reference.reader.focus());
    }

    /// A PDF on its own needs none of the other panes.
    pub fn show_alone(&self) {
        let layout = self.usual_layout(None);
        self.kept.set(layout);
        self.panes.layout.set(layout);
    }

    /// Close the tab of a document. What cannot be saved stays open, and it is said why.
    pub fn close_document(self: &Rc<Self>, document: &OpenDocument) {
        self.trouble.set(None);
        if let Err(reason) = self.panes.close(document) {
            self.trouble.set(Some(reason));
            if let OpenDocument::Reference(paper) = document {
                // Its note is there to be seen to.
                self.panes.show(Some(paper.number));
                return paper.reader.write_note();
            }
        }
        self.focus(self.main_region());
    }

    /// The reference in front.
    pub fn reference(&self) -> Option<Rc<Reference>> {
        let front = self.panes.in_use()?;
        self.references.with(|all| all.iter().find(|one| one.number == front).cloned())
    }

    /// Who knows the names in a file of this language.
    pub fn names_for(&self, path: &Path) -> &Rc<Names> {
        if Kind::of(path) == Kind::Typst { &self.tinymist } else { &self.texlab }
    }

    /// Have no language server watch the project while its files are moved, or when
    /// the window closes. The next question starts one.
    pub fn retire_servers(&self) {
        self.texlab.retire();
        self.tinymist.retire();
    }

    /// The source in front.
    pub fn front_source(&self) -> Option<Rc<SourceView>> {
        let front = self.panes.in_use()?;
        self.sources.list.with(|all| all.iter().find(|one| one.file.number == front).cloned())
    }

    /// The source that has the keyboard.
    pub fn source_with_keyboard(&self) -> Option<Rc<SourceView>> {
        Effect::untrack(|| self.front_source().filter(|_| self.is_in_tabs()))
    }

    /// Whether the keyboard is in the file in front, or in what belongs to it.
    pub fn is_in_tabs(&self) -> bool {
        self.region.get_untracked() == Some(Region::Tabs)
            && self.frame.popup.with_untracked(Option::is_none)
            && !self.panes.settings.get_untracked()
            && Effect::untrack(|| self.tabs_show())
    }

    pub fn session(&self) -> Option<Rc<Session>> {
        self.session.get()
    }

    /// The file in front.
    fn file(&self) -> Option<Rc<OpenFile>> {
        match self.lean.front_file() {
            Some(lean) => Some(lean.file.clone()),
            None => Some(self.front_source()?.file.clone()),
        }
    }

    /// Where that is, or the paper that is read, for whoever follows it.
    pub fn front_path(&self) -> Option<PathBuf> {
        let file = self.file().map(|file| file.follow_path());
        file.or_else(|| Some(self.reference()?.path.clone()))
    }

    /// What is open at a path.
    pub fn document_at(&self, path: &Path) -> Option<OpenDocument> {
        let lean = |all: &Vec<Rc<LeanFile>>| all.iter().find(|one| one.file.path() == path).cloned();
        let reference = |all: &Vec<Rc<Reference>>| all.iter().find(|one| one.path == path).cloned();
        let source = self.sources.find(path).map(OpenDocument::Source);
        source
            .or_else(|| self.lean.files.with_untracked(lean).map(OpenDocument::Lean))
            .or_else(|| self.references.with_untracked(reference).map(OpenDocument::Reference))
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.document_at(path).is_some()
    }

    /// Whether the paper is built from this file.
    pub fn is_main(&self, path: &Path) -> bool {
        self.session.with(|session| session.as_ref().is_some_and(|session| is_same(&session.paper.path(), path)))
    }

    pub fn can_be_main(&self, path: &Path) -> bool {
        project::can_be_main(path) && !Effect::untrack(|| self.is_main(path))
    }

    /// Act on a key that nothing wanted. What fills the screen gets every one,
    /// so that Escape always leaves it. Otherwise the paper in front is searched
    /// or enlarged, whatever was clicked last.
    fn unclaimed(self: &Rc<Self>, cx: &mut EventCx, pressed: &KeyboardEvent) -> EventPropagation {
        if let Some(reader) = self.desk.stage.get_untracked() {
            return reader.take_key(cx, pressed);
        }
        if let Some(past) = self.past.get_untracked() {
            let is_paged = past.in_pages.get_untracked();
            return if is_paged { past.reader.take_key(cx, pressed) } else { EventPropagation::Continue };
        }
        if pressed.key == Key::Named(NamedKey::Escape) && self.panes.settings.get_untracked() {
            self.toggle_settings();
            return EventPropagation::Stop;
        }
        let is_ours = match &pressed.key {
            Key::Named(NamedKey::F3 | NamedKey::F11) => true,
            Key::Character(key) => pressed.modifiers == Modifiers::CONTROL && key.eq_ignore_ascii_case("f"),
            _ => false,
        };
        let front = || match self.reference().filter(|_| self.tabs_show() && !self.panes.settings.get()) {
            Some(reference) => Some(reference.reader.clone()),
            None => Some(self.session().filter(|_| self.pages_show())?.viewer.reader.clone()),
        };
        match Effect::untrack(front).filter(|_| is_ours) {
            Some(reader) => reader.take_key(cx, pressed),
            None => EventPropagation::Continue,
        }
    }

    /// Act on a key of the whole window. Returns whether it was one.
    fn shortcut(self: &Rc<Self>, focused: Option<ViewId>, pressed: &KeyboardEvent) -> bool {
        // No other key means anything while a tab is held.
        if Effect::untrack(|| self.panes.dock.held()).is_some() {
            if pressed.key == Key::Named(NamedKey::Escape) {
                self.panes.dock.cancel();
            }
            return true;
        }
        if let Some(over) = self.over.get_untracked() {
            return self.over_key(&over, focused, pressed);
        }
        if let Some(past) = self.past.get_untracked() {
            return past.key(self, focused, pressed);
        }
        let is_covered = self.desk.stage.with_untracked(Option::is_some);
        let is_history = matches!(&pressed.key, Key::Character(key) if key.eq_ignore_ascii_case("h"))
            && pressed.modifiers == Modifiers::CONTROL.union(Modifiers::SHIFT);
        if is_history && !is_covered && self.folder.with_untracked(Option::is_some) {
            self.open_history();
            return true;
        }
        if pressed.key == Key::Named(NamedKey::F12) && pressed.modifiers == Modifiers::CONTROL && self.leave_paper() {
            return true;
        }
        if !is_covered && self.source_key(focused, pressed) {
            return true;
        }
        let key = match &pressed.key {
            Key::Named(key) => return !is_covered && self.named_key(focused, *key, pressed.modifiers),
            Key::Character(key) if pressed.modifiers == Modifiers::CONTROL => key.to_lowercase(),
            _ => return false,
        };
        // What fills the screen covers the panes.
        if is_covered && !matches!(key.as_str(), "q" | "s") {
            return matches!(key.as_str(), "b" | "e" | "i" | "j" | "m" | "o" | "p" | "t" | ",");
        }
        self.close_menu();
        match key.as_str() {
            "o" => explorer::choose_pdf(self),
            "b" => self.toggle_files(),
            "e" => self.toggle_lemma_expanded(),
            "i" => self.toggle_info(),
            "j" => self.toggle_dock(),
            "m" => self.toggle_pages(),
            "p" => self.find_file(Purpose::Open),
            "t" => self.find_statement(),
            "," => self.toggle_settings(),
            "q" => self.quit(),
            "s" => {
                if let Some(file) = Effect::untrack(|| self.file()) {
                    file.save();
                }
            }
            _ => return false,
        }
        true
    }

    /// Keys that lead through the window, and Escape for what lies over it.
    fn named_key(self: &Rc<Self>, focused: Option<ViewId>, key: NamedKey, modifiers: Modifiers) -> bool {
        let is_menu_open = self.frame.popup.with_untracked(Option::is_some);
        match key {
            NamedKey::F6 if modifiers.is_empty() || modifiers == Modifiers::SHIFT => {
                self.frame.popup.set(None);
                self.step_region(modifiers.is_empty());
            }
            NamedKey::F5 if modifiers.is_empty() => {
                self.close_menu();
                if let Some(session) = self.session.get_untracked() {
                    session.compile(Effort::Again);
                }
            }
            NamedKey::Escape if is_menu_open => _ = self.close_menu(),
            NamedKey::ArrowDown | NamedKey::ArrowUp if is_menu_open => {
                self.frame.step_in_menu(focused, key == NamedKey::ArrowDown);
            }
            // What lies over the pages goes first while they have the keyboard.
            NamedKey::Escape
                if self.panes.settings.get_untracked() && self.region.get_untracked() != Some(Region::Pages) =>
            {
                self.toggle_settings();
            }
            _ => return false,
        }
        true
    }

    /// Keep the arrangement and where every paper is read.
    pub fn save_places(&self) {
        self.save_layout();
        if let Some(session) = self.session.get_untracked() {
            session.viewer.reader.save_place();
        }
        self.references.with_untracked(|all| all.iter().for_each(|reference| reference.reader.save_place()));
    }

    /// The papers with a note that cannot be saved.
    fn unsaved_papers(&self) -> Vec<Rc<Reference>> {
        self.references.get_untracked().into_iter().filter(|paper| !paper.reader.settle_notes()).collect()
    }

    /// Save everything, and return what cannot be saved.
    pub fn unsaved(&self) -> Vec<Rc<OpenFile>> {
        let sources = self.sources.list.get_untracked().into_iter().map(|source| source.file.clone());
        let lean = self.lean.files.get_untracked().into_iter().map(|lean| lean.file.clone());
        sources.chain(lean).filter(|file| !file.settle()).collect()
    }

    /// Save everything, and return what is nowhere on disk. A file that is only gone
    /// has nothing to lose, and may be why somebody restores a version.
    pub fn at_risk(&self) -> Vec<Rc<OpenFile>> {
        self.unsaved().into_iter().filter(|file| !file.is_only_gone()).collect()
    }

    // Sizes

    fn columns(&self) -> Columns {
        let layout = self.panes.layout.get();
        let width = self.body.get().width - 2.0 * theme::GAP;
        Columns::of(width, layout.files.then_some(layout.files_width), self.pages_show().then_some(layout.pages_share))
    }

    fn dock_height(&self) -> f64 {
        let stacked = self.info_shows() && self.placement() == Placement::Below;
        layout::dock_height(self.body.get().height, self.panes.layout.with(|layout| layout.dock_share), stacked)
    }

    /// The height that a file and InfoView share when one is below the other.
    fn rows_above_dock(&self) -> f64 {
        let dock = if self.lemma_shows() { self.dock_height() + theme::GAP } else { 0.0 };
        self.body.get().height - dock - theme::GAP
    }

    fn info_height(&self) -> f64 {
        layout::info_height(self.rows_above_dock(), self.panes.layout.with(|layout| layout.info_rows))
    }

    fn info_width(&self) -> f64 {
        layout::info_width(self.columns().work - theme::GAP, self.panes.layout.with(|layout| layout.info_columns))
    }

    /// Change a size by its divider. Where there is no room for the change, the
    /// size that is remembered stays as it was.
    fn resize(&self, shown: fn(&Self) -> f64, change: impl Fn(&mut Arrangement)) {
        let layout = self.panes.layout;
        Effect::batch(|| {
            Effect::untrack(|| {
                let (before, size) = (layout.get(), shown(self));
                layout.update(change);
                if shown(self) == size {
                    layout.set(before);
                }
            });
        });
    }

    // What is shown

    pub fn has_paper(&self) -> bool {
        self.session.with(Option::is_some)
    }

    pub fn is_lean(&self) -> bool {
        self.lean.front_file().is_some()
    }

    /// Whether there is anything in the tabs.
    pub fn has_front(&self) -> bool {
        self.has_paper() || self.panes.in_use().is_some()
    }

    /// Nothing at all is open, so there is something to begin with.
    pub fn is_start(&self) -> bool {
        self.folder.with(Option::is_none) && !self.has_front() && !self.panes.settings.get()
    }

    pub fn tabs_show(&self) -> bool {
        self.panes.tabs_show()
    }

    pub fn lemma_shows(&self) -> bool {
        self.has_paper() && (self.panes.is_lemma_expanded() || self.panes.layout.with(|layout| layout.dock))
    }

    pub fn pages_show(&self) -> bool {
        self.has_paper() && self.panes.layout.with(|layout| layout.pages)
    }

    fn info_shows(&self) -> bool {
        self.is_lean() && self.tabs_show() && self.panes.layout.with(|layout| layout.info)
    }

    /// Where InfoView is: below the code while a paper takes the right side, and
    /// wherever there is no room beside it.
    fn placement(&self) -> Placement {
        let default = if self.has_paper() { Placement::Below } else { Placement::Right };
        let wanted = self.panes.layout.with(|layout| layout.info_placement).unwrap_or(default);
        if self.has_room_beside() { wanted } else { Placement::Below }
    }

    fn has_room_beside(&self) -> bool {
        layout::has_room_beside(self.columns().work)
    }
}

pub fn view(shell: Rc<Shell>) -> impl IntoView {
    shell.say_what_was_damaged();
    let (closing, keys, focused, unclaimed) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
    let (pressed, gained, lost) = (shell.clone(), shell.clone(), shell.clone());
    let (size, is_marked, dock) = (shell.lean.window, shell.is_marked, shell.panes.dock);
    let tabs = Tabs::new(&shell);
    let window = Stack::vertical()
        .children((frame::title_bar(&shell), body(&shell, tabs), status_bar(&shell)))
        // Laid out against the window itself, which a wrapper of no size would prevent.
        .children(xvc_core::resize_edges(shell.frame.is_maximized))
        .children((held_tab(tabs), menu::view(&shell), frame::stage(&shell.frame), over::view(&shell)))
        .on_event_cont(listener::WindowCloseRequested, move |cx, _| {
            if closing.may_close() {
                closing.wind_up();
            } else {
                cx.prevent_default();
            }
        })
        .on_event_cont(listener::LayoutChanged, move |_, e| size.set(e.new_box.size()))
        .on_event_cont(listener::FocusGained, move |cx, _| gained.keyboard.set(cx.window_state.focused_view()))
        .on_event_cont(listener::FocusLost, move |cx, _| lost.keyboard.set(cx.window_state.focused_view()))
        .on_event_cont(listener::WindowGainedFocus, move |_, _| {
            focused.look_again();
            crate::motion::follow_system();
        })
        // On the way down, since Floem's editor keeps every key it is given.
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |cx, e| {
                keys.withdraw(&e.event);
                if e.event.key == Key::Named(NamedKey::Tab) {
                    theme::set_by_key(true);
                }
                let focused = cx.window_state.focused_view();
                let is_ours = keys.shortcut(focused, &e.event);
                if matches!(e.event.code, Code::Enter | Code::NumpadEnter | Code::Space) && !e.event.repeat {
                    key_went_down(focused.filter(|_| !is_ours));
                }
                if !is_ours {
                    return EventPropagation::Continue;
                }
                // What was offered for the text is not what is wanted now.
                if let Some(source) = Effect::untrack(|| keys.front_source()) {
                    source.writing.close_menu();
                }
                // Floem moves the focus with some of them, even if they go no further.
                cx.prevent_default();
                EventPropagation::Stop
            },
        )
        // Composed text comes without a key, and is for nothing either while a tab is held.
        .on_event_with_config(
            listener::ImeCommit,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, _| {
                let is_held = Effect::untrack(|| dock.held()).is_some();
                if is_held { EventPropagation::Stop } else { EventPropagation::Continue }
            },
        )
        .on_event_with_config(
            listener::PointerDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, _| {
                theme::set_by_key(false);
                pointer_went_down();
                pressed.asking.set(pressed.asking.get() + 1);
                is_marked.set(false);
                EventPropagation::Continue
            },
        )
        .on_event_with_config(listener::KeyUp, EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET }, |_, _| {
            key_came_up();
            EventPropagation::Continue
        })
        .on_event(listener::KeyDown, move |cx, e| unclaimed.unclaimed(cx, &e.event))
        .style(|s| {
            s.size_full()
                .background(theme::base())
                .color(theme::text())
                .font_family(theme::SANS.to_owned())
                .font_size(13.0)
                .set(floem::style::Selectable, false)
        });
    frame::follow(window, shell.frame.clone())
}

fn body(shell: &Rc<Shell>, tabs: Tabs) -> impl IntoView + use<> {
    let explorer = {
        let (shown, sized, dragged) = (shell.clone(), shell.clone(), shell.clone());
        let edge = shell.edge(Region::Files);
        Stack::horizontal()
            .children((
                shell.region(Region::Files, explorer::view(shell.clone())).style(move |s| {
                    let s = s.sheet(theme::plane()).border_color(edge());
                    s.height_full().width(sized.columns().files).flex_shrink(0.0)
                }),
                splitter(Axis::Horizontal, "Resize the file list", move |by| {
                    let width = (dragged.columns().files + by).clamp(FILES.0, FILES.1);
                    dragged.resize(|shell| shell.columns().files, |layout| layout.files_width = width);
                }),
            ))
            .style(move |s| s.height_full().flex_shrink(0.0).apply_if(!shown.shows(Region::Files), |s| s.hide()))
    };
    let session = shell.session;
    let shows = {
        let shell = shell.clone();
        move || shell.pages_show()
    };
    let columns = {
        let (shell, shows) = (shell.clone(), shows.clone());
        let columns = splitter(Axis::Horizontal, "Resize the pages", move |by| {
            let columns = shell.columns();
            let share = layout::share((columns.pages - by) / (columns.pages + columns.work));
            shell.resize(|shell| shell.columns().pages, |layout| layout.pages_share = share);
        });
        Stack::new().children(columns).style(move |s| s.height_full().flex_shrink(0.0).apply_if(!shows(), |s| s.hide()))
    };
    let pages = {
        let sized = shell.clone();
        let edge = shell.edge(Region::Pages);
        let shown = Memo::new({
            let shell = shell.clone();
            move |_| shell.pages_show()
        });
        let made = shell.clone();
        let pages = Stack::new()
            .keyed_children(
                move || session.get(),
                |session| session.number,
                move |session| {
                    let visible = session.viewer.reader.visible;
                    Effect::new(move |_| visible.set(shown.get()));
                    manuscript::view(&made, session)
                },
            )
            .style(|s| s.size_full().min_width(0.0).min_height(0.0));
        shell.region(Region::Pages, pages).style(move |s| {
            let s = s.sheet(theme::sunken()).border_color(edge());
            s.height_full().width(sized.columns().pages).flex_shrink(0.0).apply_if(!shows(), |s| s.hide())
        })
    };
    let (size, begins, begun) = (shell.body, shell.clone(), shell.clone());
    let project = Stack::horizontal()
        .children((explorer, work(shell, tabs), columns, pages))
        .style(move |s| s.size_full().padding_horiz(theme::GAP).apply_if(begins.is_start(), |s| s.hide()));
    let start = Stack::new()
        .children(start::view(shell))
        .style(move |s| s.size_full().padding_horiz(theme::GAP).apply_if(!begun.is_start(), |s| s.hide()));
    Stack::vertical()
        .children((project, start, past_view::view(shell)))
        .on_event_cont(listener::LayoutChanged, move |_, e| size.set(e.new_box.size()))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0))
}

/// The tabs, InfoView and Lemma.
fn work(shell: &Rc<Shell>, tabs: Tabs) -> impl IntoView + use<> {
    let session = shell.session;
    let source = {
        let (shown, in_settings) = (shell.clone(), shell.panes.settings);
        let message = {
            // Over the pages, if they are there.
            let shell = shell.clone();
            notice(move || {
                let session = shell.session().filter(|_| !shell.pages_show())?;
                session.notice.get()
            })
        };
        // What lies under Settings is not there for the keyboard either.
        let open = Stack::new()
            .children(work_area(tabs))
            // Before the tab hears of it, which may close then.
            .on_event_with_config(
                listener::PointerDown,
                EventCallbackConfig { phases: Phases::CAPTURE },
                move |cx, _| {
                    tabs.hand_back(cx.window_state.focused_view());
                    EventPropagation::Continue
                },
            )
            .style(move |s| s.size_full().apply_if(in_settings.get(), |s| s.hide()));
        let views = Stack::new()
            .children((open, settings_pane(shell), message))
            .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
        let column = Stack::vertical()
            .children((start::no_main_strip(shell), views))
            .style(|s| s.size_full().min_width(0.0).gap(theme::GAP));
        shell.region(Region::Tabs, column).style(move |s| {
            let s = s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).min_height(0.0);
            s.apply_if(!shown.tabs_show(), |s| s.hide())
        })
    };
    let between = |axis: Axis| {
        let (shell, shown) = (shell.clone(), shell.clone());
        let moved = move |by: f64| {
            let rows = (shell.info_height() - by) / shell.rows_above_dock().max(1.0);
            let columns = (shell.info_width() - by) / (shell.columns().work - theme::GAP).max(1.0);
            match axis {
                Axis::Vertical => shell.resize(Shell::info_height, |layout| layout.info_rows = layout::share(rows)),
                Axis::Horizontal => {
                    shell.resize(Shell::info_width, |layout| layout.info_columns = layout::share(columns));
                }
            }
        };
        let place = if axis == Axis::Vertical { Placement::Below } else { Placement::Right };
        Stack::new().children(splitter(axis, "Resize InfoView", moved)).style(move |s| {
            let s = if axis == Axis::Vertical { s.width_full() } else { s.height_full() };
            s.flex_shrink(0.0).apply_if(!shown.info_shows() || shown.placement() != place, |s| s.hide())
        })
    };
    let info = {
        let (shell, placed, roomy, hidden) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
        let placement = Memo::new(move |_| placed.placement());
        let has_choice = Memo::new(move |_| roomy.has_room_beside());
        let menus = Rc::downgrade(&shell);
        let open_menu: infoview::OpenMenu = Rc::new(move |menu, at| {
            // The press that opened it would close it again.
            let menus = menus.clone();
            Timer::next_frame(move || {
                if let Some(shell) = menus.upgrade() {
                    shell.show_menu(menu, at);
                }
            });
        });
        let hide = move || hidden.toggle_info();
        let info = infoview::view(shell.lean.clone(), placement, has_choice, open_menu, hide);
        let edge = shell.edge(Region::InfoView);
        shell.region(Region::InfoView, info).style(move |s| {
            let s = s.sheet(theme::plane()).border_color(edge()).flex_shrink(0.0);
            let s = match shell.placement() {
                Placement::Below => s.width_full().height(shell.info_height()),
                Placement::Right => s.height_full().width(shell.info_width()),
            };
            s.apply_if(!shell.info_shows(), |s| s.hide())
        })
    };
    let source = {
        let shell = shell.clone();
        Stack::new().children((source, between(Axis::Vertical), between(Axis::Horizontal), info)).style(move |s| {
            let s = s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0);
            let s = if shell.placement() == Placement::Right { s.flex_row() } else { s.flex_col() };
            s.apply_if(!shell.tabs_show(), |s| s.hide())
        })
    };
    let rows = {
        let (shell, shown) = (shell.clone(), shell.clone());
        let rows = splitter(Axis::Vertical, "Resize Lemma", move |by| {
            let height = (shell.body.get_untracked().height - theme::GAP).max(1.0);
            let share = layout::share((shell.dock_height() - by) / height);
            shell.resize(Shell::dock_height, |layout| layout.dock_share = share);
        });
        Stack::new().children(rows).style(move |s| {
            s.width_full().flex_shrink(0.0).apply_if(!shown.lemma_shows() || !shown.tabs_show(), |s| s.hide())
        })
    };
    let lemma = {
        let (shell, own) = (shell.clone(), shell.clone());
        let edge = shell.edge(Region::Lemma);
        let conversations = Stack::new()
            .keyed_children(move || session.get(), |session| session.number, move |session| lemma::view(&own, session))
            .style(|s| s.size_full().min_width(0.0).min_height(0.0));
        shell.region(Region::Lemma, conversations).style(move |s| {
            let s = s.sheet(theme::conversation()).border_color(edge()).width_full();
            let s = s.apply_if(!shell.lemma_shows(), |s| s.hide());
            if shell.tabs_show() {
                s.height(shell.dock_height()).flex_shrink(0.0)
            } else {
                s.flex_grow(1.0).flex_basis(0.0)
            }
        })
    };
    Stack::vertical()
        .children((source, rows, lemma))
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full())
}

/// Settings, over the whole of the work area.
fn settings_pane(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (choices, first) = settings::view(shell);
    shell.first_setting.set(Some(first));
    let (is_open, closing, edge) = (shell.panes.settings, shell.clone(), shell.edge(Region::Tabs));
    let header = Stack::horizontal()
        .children((
            icon(icon::SETTINGS, 15.0, theme::muted),
            Label::new("Settings").style(|s| s.semibold()),
            spacer(),
            icon_button(icon::X, "Close Settings", move || closing.toggle_settings()),
        ))
        .style(|s| {
            s.width_full()
                .height(theme::PANE_HEADER)
                .flex_shrink(0.0)
                .gap(8.0)
                .padding_left(14.0)
                .padding_right(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(theme::border_subtle())
        });
    let choices =
        Stack::new().children(choices).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
    Stack::vertical().children((header, choices)).style(move |s| {
        let s = s.absolute().inset(0.0).sheet(theme::surface()).border_color(edge());
        s.apply_if(!is_open.get(), |s| s.hide())
    })
}

fn status_bar(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let [state, saved, format, open, lean, pages, missing, working, dock, silent] =
        std::array::from_fn(|_| shell.clone());
    let slow = {
        let shell = shell.clone();
        manuscript::runs_long(move || Some(shell.session()?.paper.building))
    };
    let is_older = |paper: &Paper| paper.outdated.get() || paper.is_behind();
    let tone = {
        let shell = shell.clone();
        move || match shell.session().map(|s| (s.paper.build_state.get(), is_older(&s.paper))) {
            _ if slow.get() => theme::muted(),
            Some((BuildState::Failed(_), _)) => theme::warning().text,
            Some((BuildState::Built, false)) => theme::success().text,
            _ => theme::muted(),
        }
    };
    let build = text(move || {
        let Some(session) = state.session() else { return String::new() };
        let paper = &session.paper;
        match paper.build_state.get() {
            _ if slow.get() => format!("Compiling {}", paper.name()),
            BuildState::NotBuilt | BuildState::Built if paper.outdated.get() => {
                format!("{}: pages out of date", paper.name())
            }
            BuildState::Built => format!("Built {}", paper.name()),
            BuildState::Failed(errors) => {
                let count = errors.len();
                let pages = if paper.build.with(Option::is_some) { "pages stale" } else { "no pages" };
                format!("{}: {pages} · {count} {}", paper.name(), if count == 1 { "error" } else { "errors" })
            }
            BuildState::NotBuilt => format!("Compiling {}", paper.name()),
            BuildState::NoToolchain => match paper.is_typst {
                true => "No Typst compiler".into(),
                false => "No LaTeX toolchain".into(),
            },
        }
    });
    let took = {
        let shell = shell.clone();
        text(move || {
            let paper = shell.session().map(|s| s.paper.clone());
            let is_built = |paper: &Rc<Paper>| paper.build_state.get() == BuildState::Built && !paper.outdated.get();
            let built = paper.filter(is_built).filter(|_| !slow.get());
            built
                .and_then(|paper| paper.build.get())
                .map_or_else(String::new, |build| format!("· {} ms", build.elapsed.as_millis()))
        })
    };
    let sign = {
        let shell = shell.clone();
        icon_of(
            move || match shell.session().map(|s| (s.paper.build_state.get(), is_older(&s.paper))) {
                _ if slow.get() => icon::LOADER,
                Some((BuildState::NotBuilt | BuildState::Built, true)) => icon::HISTORY,
                Some((BuildState::Built, _)) => icon::CIRCLE_CHECK,
                Some((BuildState::NotBuilt, _)) | None => icon::LOADER,
                Some((BuildState::Failed(_) | BuildState::NoToolchain, _)) => icon::CIRCLE_X,
            },
            14.0,
            tone.clone(),
        )
    };
    let saved = text(move || {
        match saved
            .file()
            .filter(|_| saved.reference().is_none())
            .filter(|file| !file.is_read_only())
            .map(|file| file.save_state.get())
        {
            None => "",
            Some(SaveState::Saved) => "Saved",
            Some(SaveState::Unsaved) => "Saving…",
            Some(_) => "Not saved",
        }
        .into()
    });
    let format = text(move || {
        if format.reference().is_some() {
            return "PDF · read-only".into();
        }
        let Some(file) = format.file() else { return String::new() };
        let ending = if file.line_ending == "\r\n" { "CRLF" } else { "LF" };
        let language = match format.lean.front_file() {
            Some(lean) => format!("Lean {}", lean.workspace.version.get()),
            None => {
                let path = file.follow_path();
                match path.extension().map(|end| end.to_ascii_lowercase()).as_deref().and_then(|e| e.to_str()) {
                    Some("bib") => "BibTeX".into(),
                    Some("typ") => "Typst".into(),
                    Some("md") => "Markdown".into(),
                    Some("txt") => "Text".into(),
                    _ => "LaTeX".into(),
                }
            }
        };
        format!("UTF-8 · {ending} · {}", language.trim_end())
    });
    // What is hidden says so here when there is something to see, and comes back
    // from here too.
    let build = press_button()
        .children((sign, build.style(move |s| s.color(tone()).medium()), took))
        .on_click(move |_| {
            if !Effect::untrack(|| pages.pages_show()) {
                pages.toggle_pages();
            }
        })
        .style(move |s| s.gap(4.0).items_center().border_radius(4.0).focus_ring());
    let build =
        with_live_tip(
            build,
            move || {
                if missing.pages_show() { String::new() } else { "Show the manuscript (Ctrl+M)".into() }
            },
        );
    let is_working = move || {
        let session = working.session().filter(|_| !working.lemma_shows());
        session.is_some_and(|session| session.conversation.busy.get())
    };
    let lemma = press_button()
        .children((icon(icon::BOT, 14.0, theme::accent_text), Label::new("Lemma is working")))
        .on_click(move |_| dock.toggle_dock())
        .style(move |s| {
            let s = s.gap(4.0).items_center().border_radius(4.0).medium().color(theme::accent_text()).focus_ring();
            s.apply_if(!is_working(), |s| s.hide())
        });
    let (trouble, starts) = (shell.trouble, shell.clone());
    let trouble = text(move || trouble.get().unwrap_or_default()).style(move |s| {
        let is_said = trouble.with(Option::is_none) || silent.shows(Region::Files) || starts.is_start();
        s.color(theme::danger().text).min_width(0.0).text_ellipsis().apply_if(is_said, |s| s.hide())
    });
    Stack::horizontal()
        .children((
            Stack::new().children(build).style(move |s| s.apply_if(open.session().is_none(), |s| s.hide())),
            Stack::new()
                .children(infoview::summary(&shell.lean))
                .style(move |s| s.apply_if(!lean.is_lean(), |s| s.hide())),
            saved.style(|s| s.color(theme::subtle())),
            lemma,
            trouble,
            spacer(),
            format,
            Label::new(concat!("eXposition Native ", env!("CARGO_PKG_VERSION"))),
        ))
        .style(|s| {
            s.width_full()
                .height(theme::STATUS_BAR)
                .flex_shrink(0.0)
                .gap(12.0)
                .padding_horiz(14.0)
                .items_center()
                .font_size(12.0)
                .color(theme::muted())
        })
}

#[cfg(test)]
mod tests;
