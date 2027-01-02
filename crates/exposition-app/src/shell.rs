//! What the window works with: which paper is open, which panes are shown, where the keyboard is, and what the keys
//! of the whole window do.

mod closing;
mod keyboard;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use exposition_workspace::language::Program;
use exposition_workspace::project::{self, Kind};
use exposition_workspace::research::fetch::Registers;
use exposition_workspace::research::shelf;
use exposition_workspace::state::State;
use exposition_workspace::tex::Effort;
use floem::ViewId;
use floem::context::EventCx;
use floem::event::EventPropagation;
use floem::prelude::*;
use floem::reactive::ReadSignal;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use xvc_core::Side;

use crate::assistant::Assistant;
use crate::drag::Dragging;
use crate::explorer::Tree;
use crate::file::OpenFile;
use crate::finder::Finder;
use crate::frame::Frame;
use crate::kept::{self, Kept};
use crate::layout::{Arrangement, ShownArrangement};
use crate::lean::{Lean, LeanFile};
use crate::menu::Menu;
use crate::names::Names;
use crate::opening::say_for_a_while;
use crate::over::{Over, Stops};
use crate::palette::Purpose;
use crate::panes::{self, OpenDocument, Panes};
use crate::past::Past;
use crate::preferences::{Look, Owner, Preferences};
use crate::projects::{Project, Projects};
use crate::reader::reference::Reference;
use crate::reader::{Desk, Views, is_same};
use crate::session::Session;
use crate::source::{Left, SourceView};
use crate::sources::Sources;
use crate::theme;
use crate::tracking::Tracking;
use crate::wayfinding::{BeforeProof, Trail, Ways};
use crate::widgets::has_caret;
use crate::{demo, explorer};

pub use keyboard::{Keyboard, Region, spend};

pub struct Shell {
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
    /// Sources that were open last time and are there, but could not be opened with the project. Another window may
    /// have them. They stay in the record as they were left.
    pub busy: RefCell<Vec<(PathBuf, Left)>>,
    pub recording: Cell<u64>,
    pub tracking: Tracking,
    /// The versions of the project, while they are looked at.
    pub past: RwSignal<Option<Rc<Past>>>,

    pub tree: Rc<Tree>,
    pub tree_area: Cell<Option<ViewId>>,
    pub dragging: Dragging,
    /// Something is on its way to the Recycle Bin.
    pub is_deleting: Cell<bool>,
    pub over: RwSignal<Option<Over>>,
    pub stops_over: Stops,
    pub quitting: RwSignal<bool>,
    /// Lemma, with its conversations.
    pub assistant: Rc<Assistant>,
    /// What the researcher gave up, until it goes.
    given_up: RefCell<closing::Losses>,

    pub panes: Panes,
    pub frame: Rc<Frame>,
    preferences: Rc<Preferences>,
    pub arrangement: Rc<ShownArrangement>,
    pub keyboard: Keyboard,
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
        let assistant = Assistant::new(state.clone(), scope, preferences.clone());
        let sources = Sources::new(state.clone(), scope, panes);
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
            choosing: Cell::default(),
            lean,
            references: panes.references(),
            frame: Frame::new(scope, preferences.clone(), desk.stage),
            desk,
            tree: Tree::new(scope, sources.folder),
            tree_area: Cell::default(),
            dragging: Dragging::new(scope),
            is_deleting: Cell::default(),
            over: scope.create_rw_signal(None),
            stops_over: Stops::default(),
            sources,
            session,
            vanished: scope.create_rw_signal(None),
            candidates: scope.create_rw_signal(Vec::new()),
            projects: Projects::in_folder(state.folder()),
            recents: scope.create_rw_signal(Rc::default()),
            missing: scope.create_rw_signal(Vec::new()),
            last_source: RefCell::default(),
            unread: RefCell::default(),
            busy: RefCell::default(),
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
            assistant,
            given_up: RefCell::default(),
            panes,
            arrangement: ShownArrangement::new(scope, preferences.clone(), panes.layout),
            preferences,
            keyboard: Keyboard::new(scope),
        });
        shell.hear_of_writes();
        shell.follow_finder();
        shell.follow_tabs();
        shell.remember();
        shell.record_changes();
        shell.begin_tracking();
        shell.load_recents();
        shell.join_lemma();
        shell
    }

    /// Have Lemma know this window: which project is open, and what is selected.
    fn join_lemma(self: &Rc<Self>) {
        self.assistant.join(self);
        self.assistant.follow_selection(self);
        self.assistant.follow_paper(self);
        let (shell, folder) = (Rc::downgrade(self), self.sources.folder);
        self.scope.create_effect(move |_| {
            let folder = folder.get();
            if let Some(shell) = shell.upgrade() {
                Effect::untrack(|| shell.assistant.show_project(folder.as_deref()));
            }
        });
        let (shell, session) = (Rc::downgrade(self), self.session);
        self.scope.create_effect(move |_| {
            // The tray names it.
            let paper = session.get().map(|session| session.paper.path());
            if let Some(shell) = shell.upgrade() {
                shell.assistant.engines.link.show(paper);
            }
        });
        // What Lemma has changed is followed in every file that is open.
        let (shell, sources) = (Rc::downgrade(self), self.sources.list);
        self.scope.create_effect(move |known: Option<Vec<u64>>| {
            let all = sources.get();
            let known = known.unwrap_or_default();
            if let Some(shell) = shell.upgrade() {
                for source in all.iter().filter(|source| !known.contains(&source.file.number)) {
                    Effect::untrack(|| shell.assistant.follow_in(&source.file));
                }
            }
            all.iter().map(|source| source.file.number).collect()
        });
        let (shell, asked) = (Rc::downgrade(self), self.assistant.quit_asked);
        self.scope.create_effect(move |before: Option<()>| {
            asked.track();
            if let (Some(()), Some(shell)) = (before, shell.upgrade()) {
                Effect::untrack(|| shell.quit());
            }
        });
    }

    /// Whatever is open by now has taken what it could from the small files of
    /// this user.
    pub fn say_what_was_damaged(&self) {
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
        let (session, files, folder) = (self.session, self.lean.files, self.sources.folder);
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
        self.arrangement.follow(self.scope);
        let shell = Rc::downgrade(self);
        self.scope.create_effect(move |before: Option<bool>| {
            let Some(shell) = shell.upgrade() else { return false };
            let has_list = shell.shows(Region::Files);
            // The window got narrower. What is typed now must not go to a list that nobody sees.
            if before == Some(true) && !has_list && shell.region() == Some(Region::Files) {
                if shell.is_covered() {
                    // What lies over the window keeps the keyboard, and then gives it to what can be seen.
                    shell.keyboard.before_menu.take();
                } else {
                    shell.keep_keyboard();
                }
            }
            has_list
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
        Effect::batch(|| {
            self.panes.revealed.set(false);
            self.arrangement.show_that_of(owner, |owner| self.usual_layout(owner));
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

    // Panes. These are the ways to change the arrangement: they keep every view
    // alive, leave something to see, and say where the keyboard goes.

    pub fn toggle_files(self: &Rc<Self>) {
        if self.sources.folder.with_untracked(Option::is_none) {
            return;
        }
        let shows = || Effect::untrack(|| self.shows(Region::Files));
        let is_wanted = !shows();
        // Where it has no room, it stays as it was chosen, or it would come up some time later.
        self.arrangement.resize(|| self.columns().files, |layout| layout.files = is_wanted);
        if is_wanted && !shows() {
            let reason =
                "There is no room for the list of files. It needs a wider window, or less that stands beside it.";
            // As trouble it is seen also while the list is hidden.
            say_for_a_while(self.trouble, reason.into());
        }
        self.keep_keyboard();
    }

    pub fn toggle_pages(self: &Rc<Self>) {
        if self.session.with_untracked(Option::is_some) {
            self.panes.layout.update(|layout| layout.pages = !layout.pages);
            self.keep_keyboard();
        }
    }

    /// Have the pages of the paper in sight.
    pub fn show_pages(self: &Rc<Self>) {
        if !Effect::untrack(|| self.pages_show()) {
            self.toggle_pages();
        }
    }

    /// Show Lemma below the tabs, or hide the conversation wherever it is. It needs no
    /// paper.
    pub fn toggle_dock(self: &Rc<Self>) {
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
        let expand = !Effect::untrack(|| self.panes.is_lemma_expanded());
        Effect::batch(|| {
            self.panes.settings.set(false);
            self.panes.revealed.set(false);
            self.panes.layout.update(|layout| layout.expanded = expand);
        });
        self.focus(if expand { Region::Lemma } else { Region::Tabs });
    }

    /// Have the conversation in view, with the keyboard.
    pub fn show_lemma(self: &Rc<Self>) {
        if Effect::untrack(|| self.lemma_shows()) {
            self.focus(Region::Lemma);
        } else {
            self.toggle_dock();
        }
    }

    pub fn toggle_info(self: &Rc<Self>) {
        if Effect::untrack(|| self.sees_lean() && self.tabs_show()) {
            self.panes.layout.update(|layout| layout.info = !layout.info);
            self.keep_keyboard();
        }
    }

    /// Go back to the usual panes and sizes, here and nowhere else. All tabs are in one row again.
    pub fn reset_layout(self: &Rc<Self>) {
        let layout = self.usual_layout(self.arrangement.owner().as_ref());
        Effect::batch(|| {
            self.panes.revealed.set(false);
            self.panes.layout.set(layout);
            self.panes.dock.reset(|_| false);
            self.reset_talks();
        });
        self.keep_keyboard();
    }

    pub fn toggle_settings(self: &Rc<Self>) {
        let is_open = self.panes.settings.get_untracked();
        if !is_open {
            self.keyboard.before_settings.set(self.region());
            self.panes.settings.set(true);
            return self.focus(Region::Tabs);
        }
        self.panes.settings.set(false);
        let before = self.keyboard.before_settings.take();
        // Who went on in another pane meanwhile stays there.
        if self.region().is_some_and(|region| region != Region::Tabs) {
            return self.keep_keyboard();
        }
        match before.filter(|region| Effect::untrack(|| self.shows(*region))) {
            Some(region) => self.focus(region),
            None => self.focus(self.main_region()),
        }
    }

    /// Show what Settings say about Lemma. What is written to it stays as it is.
    pub fn show_lemma_settings(self: &Rc<Self>) {
        if !self.panes.settings.get_untracked() {
            self.toggle_settings();
        }
        self.panes.to_lemma_settings.notify();
    }

    /// Open the View menu below its button, or close it.
    pub fn toggle_menu(self: &Rc<Self>) {
        if self.close_menu() {
            return;
        }
        let menu = Effect::untrack(|| {
            let layout = self.panes.layout.get();
            let mut menu = Menu::default();
            if self.sources.folder.with(Option::is_some) {
                menu = menu.choice("Files", "Ctrl+B", self.shows(Region::Files), Self::toggle_files);
            }
            if self.has_paper() {
                menu = menu.choice("Manuscript", "Ctrl+M", layout.pages, Self::toggle_pages);
            }
            menu = menu.choice("Lemma", "Ctrl+J", self.lemma_shows(), Self::toggle_dock);
            if self.sees_lean() && self.tabs_show() {
                menu = menu.choice("InfoView", "Ctrl+I", layout.info, Self::toggle_info);
            }
            menu = menu.rule();
            let is_expanded = self.panes.is_lemma_expanded();
            menu = menu.choice("Expand Lemma", "Ctrl+E", is_expanded, Self::toggle_lemma_expanded);
            menu = menu.choice("Reset Layout", "", false, Self::reset_layout);
            if self.sources.folder.with(Option::is_some) {
                menu = menu.rule().choice("History", "Ctrl+Shift+H", false, Self::open_history);
            }
            menu
        });
        self.show_menu(menu, Frame::below_view(self.lean.window.get_untracked().width));
    }

    // The keyboard

    /// Whether a region can be seen.
    pub fn shows(&self, region: Region) -> bool {
        match region {
            // It also goes where there is no room for it.
            Region::Files => self.sources.folder.with(Option::is_some) && self.columns().files > 0.0,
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

    /// The region that has the keyboard, or had it last.
    pub fn region(&self) -> Option<Region> {
        self.keyboard.region.get_untracked()
    }

    /// Give a region the keyboard. What was hidden has to be laid out first.
    pub fn focus(self: &Rc<Self>, region: Region) {
        if self.past.with_untracked(Option::is_some) {
            // It goes there when the history is closed.
            return self.keyboard.region.set(Some(region));
        }
        let shell = self.clone();
        Timer::next_frame(move || Effect::untrack(|| shell.focus_now(region)));
    }

    fn focus_now(&self, region: Region) {
        let region = match region {
            // It may have gone while something was asked about it.
            Region::Files if !self.shows(region) => self.main_region(),
            region => region,
        };
        let stop = |view: Option<ViewId>| {
            if let Some(view) = view {
                view.request_focus();
            }
        };
        match region {
            Region::Tabs if self.panes.settings.get() => stop(self.keyboard.first_setting.get()),
            Region::Tabs => {
                if let Some(document) = self.panes.in_use().and_then(|number| self.panes.document(number)) {
                    document.focus();
                }
            }
            Region::Lemma => self.assistant.thread().focus_composer(),
            Region::Pages => {
                if let Some(session) = self.session() {
                    session.viewer.reader.focus();
                }
            }
            // The goals can be read and looked into with the keys.
            Region::InfoView if !self.lean.info.caret.sheet.is_empty() => self.lean.info.caret.sheet.focus(),
            Region::Files | Region::InfoView => stop(self.keyboard.stop(region)),
        }
    }

    /// What lay over the window is gone, and the keyboard returns to where it was.
    pub fn give_keyboard_back(self: &Rc<Self>) {
        if let Some(past) = self.past.get_untracked() {
            return past.focus_list();
        }
        let is_shown = |region: &Region| Effect::untrack(|| self.shows(*region));
        if let Some(region) = self.region() {
            self.focus(Some(region).filter(is_shown).unwrap_or_else(|| self.main_region()));
        }
    }

    /// Give the keyboard back to what had it before a press that was not about it, such as one on a divider.
    pub fn return_keyboard(self: &Rc<Self>) {
        let (view, region) = self.keyboard.before_press.take().unwrap_or_default();
        if region.is_some() {
            self.keyboard.region.set(region);
        }
        // What came up meanwhile keeps it, and gives it back to the region.
        match view.filter(|view| view.is_valid()) {
            _ if self.is_covered() => {}
            Some(view) => view.request_focus(),
            None => self.give_keyboard_back(),
        }
    }

    pub fn set_stop(&self, region: Region, view: ViewId) {
        self.keyboard.set_stop(region, view);
    }

    /// After a change of the panes the keyboard stays where it was, or goes to
    /// the working area when that is hidden.
    pub fn keep_keyboard(self: &Rc<Self>) {
        let Some(region) = self.region() else { return };
        if !Effect::untrack(|| self.shows(region)) {
            self.focus(self.main_region());
        } else if !has_caret() {
            // The press on a button took it.
            self.focus(region);
        }
    }

    /// Something was closed, and what had the keyboard may have gone with it. Then it goes on to what is there now.
    /// Otherwise it stays where it is.
    pub fn catch_keyboard(self: &Rc<Self>) {
        let shell = self.clone();
        Timer::next_frame(move || {
            let is_there = shell.keyboard.view.get().is_some_and(|view| view.is_valid());
            match shell.region().filter(|region| Effect::untrack(|| shell.shows(*region))) {
                Some(_) if is_there => {}
                Some(Region::Tabs) | None => shell.focus(shell.main_region()),
                Some(region) => shell.focus(region),
            }
        });
    }

    fn step_region(self: &Rc<Self>, forward: bool) {
        if let Some(region) = self.keyboard.step(forward, |region| Effect::untrack(|| self.shows(region))) {
            self.focus(region);
        }
    }

    /// Whether something lies over the window that the keyboard belongs to.
    pub fn is_covered(&self) -> bool {
        self.over.with_untracked(Option::is_some) || self.frame.popup.with_untracked(Option::is_some)
    }

    /// Bring a document to the front and give it the keyboard. A paper is left for the place in the text that it was
    /// opened from.
    pub fn choose(self: &Rc<Self>, number: u64) {
        let Some(document) = self.panes.document(number) else { return };
        if let OpenDocument::Reference(paper) = &document {
            self.turn_to(paper);
        }
        self.panes.show(Some(number));
        self.focus(Region::Tabs);
    }

    /// Remember where one was before one turns to a paper, which may be seen beside that already.
    pub fn turn_to(self: &Rc<Self>, paper: &Reference) {
        if Effect::untrack(|| self.panes.is_in_front(paper.number)) {
            self.look_beside();
        } else {
            self.leave_for(&paper.path);
        }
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
            let reference = self.read_reference(path);
            self.panes.open(OpenDocument::Reference(reference.clone()));
            reference
        });
        // Who asks for a paper wants to read it.
        self.panes.show_drawn(reference.number);
        // Its pages may have to be laid out first.
        Timer::next_frame(move || reference.focus());
    }

    /// Read a PDF that has no tab yet.
    pub fn read_reference(self: &Rc<Self>, path: &Path) -> Rc<Reference> {
        let reference = Reference::open(self.scope, self.desk.clone(), path, self.keep());
        self.host_reference(&reference);
        reference
    }

    /// A PDF on its own needs none of the other panes.
    pub fn show_alone(&self) {
        self.arrangement.show(self.usual_layout(None));
    }

    /// Close the tab of a document. What cannot be saved stays open, and it is said why.
    pub fn close_document(self: &Rc<Self>, document: &OpenDocument) {
        self.trouble.set(None);
        if let Err(reason) = self.panes.close(document) {
            self.trouble.set(Some(reason));
            if let OpenDocument::Reference(paper) = document {
                // Its note is there to be seen to.
                self.panes.show_drawn(paper.number);
                return paper.reader.write_note();
            }
        }
        self.catch_keyboard();
    }

    /// The PDF that is worked with.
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

    /// The source that is worked with.
    pub fn front_source(&self) -> Option<Rc<SourceView>> {
        self.source_of(self.panes.in_use()?)
    }

    /// The source that was used last of those that can be seen, also while something else is worked with. The find bar
    /// is about it.
    pub fn seen_source(&self) -> Option<Rc<SourceView>> {
        self.source_of(self.panes.seen(panes::Kind::Source)?)
    }

    fn source_of(&self, number: u64) -> Option<Rc<SourceView>> {
        self.sources.list.with(|all| all.iter().find(|one| one.file.number == number).cloned())
    }

    /// The source that has the keyboard.
    pub fn source_with_keyboard(&self) -> Option<Rc<SourceView>> {
        Effect::untrack(|| self.front_source().filter(|_| self.is_in_tabs()))
    }

    /// Whether the keyboard is in the file in front, or in what belongs to it.
    pub fn is_in_tabs(&self) -> bool {
        self.region() == Some(Region::Tabs)
            && self.frame.popup.with_untracked(Option::is_none)
            && !self.panes.settings.get_untracked()
            && Effect::untrack(|| self.tabs_show())
    }

    pub fn session(&self) -> Option<Rc<Session>> {
        self.session.get()
    }

    /// The file that is worked with.
    pub fn file(&self) -> Option<Rc<OpenFile>> {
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
    /// so that Escape always leaves it. Otherwise the paper that is worked with is
    /// searched or enlarged, whatever was clicked last.
    pub fn unclaimed(self: &Rc<Self>, cx: &mut EventCx, pressed: &KeyboardEvent) -> EventPropagation {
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
            // One that waits has no pages to look for something in.
            Some(reference) => Some(reference.reader.clone()).filter(|_| !reference.waits.get()),
            None => Some(self.session().filter(|_| self.pages_show())?.viewer.reader.clone()),
        };
        match Effect::untrack(front).filter(|_| is_ours) {
            Some(reader) => reader.take_key(cx, pressed),
            None => EventPropagation::Continue,
        }
    }

    /// Act on a key of the whole window. Returns whether it was one.
    pub fn shortcut(self: &Rc<Self>, focused: Option<ViewId>, pressed: &KeyboardEvent) -> bool {
        // No other key means anything while files or a tab are held.
        if self.drag_with(pressed, true) {
            return true;
        }
        for dock in [self.panes.dock, self.assistant.dock] {
            if Effect::untrack(|| dock.held()).is_some() {
                if pressed.key == Key::Named(NamedKey::Escape) {
                    dock.cancel();
                }
                return true;
            }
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
        if is_history && !is_covered && self.sources.folder.with_untracked(Option::is_some) {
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
            Key::Named(key) => return !is_covered && self.named_key(*key, pressed.modifiers),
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
    fn named_key(self: &Rc<Self>, key: NamedKey, modifiers: Modifiers) -> bool {
        let is_menu_open = self.frame.popup.with_untracked(Option::is_some);
        match key {
            NamedKey::F6 if modifiers.is_empty() || modifiers == Modifiers::SHIFT => {
                self.frame.popup.set(None);
                self.step_region(modifiers.is_empty());
            }
            NamedKey::Tab
                if modifiers == Modifiers::CONTROL || modifiers == Modifiers::CONTROL.union(Modifiers::SHIFT) =>
            {
                if !self.step_talks(|dock| dock.next(!modifiers.shift())) {
                    self.go_to_tab(self.panes.dock.next(!modifiers.shift()));
                }
            }
            NamedKey::ArrowLeft | NamedKey::ArrowRight | NamedKey::ArrowUp | NamedKey::ArrowDown
                if modifiers == Modifiers::CONTROL.union(Modifiers::ALT) =>
            {
                let side = match key {
                    NamedKey::ArrowLeft => Side::Left,
                    NamedKey::ArrowRight => Side::Right,
                    NamedKey::ArrowUp => Side::Above,
                    _ => Side::Below,
                };
                if !self.step_talks(|dock| dock.beside(side)) {
                    self.go_to_tab(self.panes.dock.beside(side));
                }
            }
            NamedKey::F5 if modifiers.is_empty() => {
                self.close_menu();
                if let Some(session) = self.session.get_untracked() {
                    session.compile(Effort::Again);
                }
            }
            NamedKey::Escape if is_menu_open => _ = self.close_menu(),
            // What lies over the pages goes first while they have the keyboard.
            NamedKey::Escape if self.panes.settings.get_untracked() && self.region() != Some(Region::Pages) => {
                self.toggle_settings();
            }
            _ => return false,
        }
        true
    }

    /// What a key leads to, if there is anything.
    fn go_to_tab(self: &Rc<Self>, number: Option<u64>) {
        self.close_menu();
        if let Some(number) = number {
            self.choose(number);
        }
    }

    /// Keep the arrangement and where every paper is read.
    pub fn save_places(&self) {
        self.arrangement.save();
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

    // What is shown

    pub fn has_paper(&self) -> bool {
        self.session.with(Option::is_some)
    }

    /// Whether a file of Lean can be seen, which InfoView is about.
    fn sees_lean(&self) -> bool {
        self.lean.seen_file().is_some()
    }

    /// Whether there is anything in the tabs.
    pub fn has_front(&self) -> bool {
        self.has_paper() || self.panes.in_use().is_some()
    }

    /// Whether the main document is gone while something else is open. That is said above the tabs.
    pub fn misses_main(&self) -> bool {
        self.vanished.with(Option::is_some) && self.has_front()
    }

    /// Nothing at all is open.
    pub fn is_empty(&self) -> bool {
        self.sources.folder.with(Option::is_none) && !self.has_front() && !self.panes.settings.get()
    }

    /// There is something to begin with, and nothing else to see.
    pub fn is_start(&self) -> bool {
        self.is_empty() && !self.lemma_shows()
    }

    pub fn tabs_show(&self) -> bool {
        // A conversation about nothing that is open has all the room.
        self.panes.tabs_show() && !(self.is_empty() && self.lemma_shows())
    }

    pub fn lemma_shows(&self) -> bool {
        self.panes.is_lemma_expanded() || self.panes.layout.with(|layout| layout.dock)
    }

    pub fn pages_show(&self) -> bool {
        self.has_paper() && self.panes.layout.with(|layout| layout.pages)
    }

    pub fn info_shows(&self) -> bool {
        self.sees_lean() && self.tabs_show() && self.panes.layout.with(|layout| layout.info)
    }
}

#[cfg(test)]
mod tests;
