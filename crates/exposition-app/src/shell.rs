//! The window: its regions and status bar, which paper is open, and which panes
//! are shown.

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
use floem::context::EventCx;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::Size;
use floem::prelude::*;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use floem::{AnyView, Application, ViewId};

use crate::explorer::Tree;
use crate::file::{OpenFile, SaveState};
use crate::finder::{self, Finder};
use crate::frame::{self, Frame};
use crate::layout::{self, Arrangement, Columns, FILES, Placement};
use crate::lean::{Lean, LeanFile};
use crate::link;
use crate::menu::Menu;
use crate::names::Names;
use crate::over::{self, Over, Stops};
use crate::palette::Purpose;
use crate::paper::{BuildState, Paper};
use crate::past::Past;
use crate::preferences::{Look, Owner, Preferences};
use crate::projects::{Project, Projects};
use crate::reader::reference::{Reference, reference_view};
use crate::reader::{self, Desk, Views, is_same};
use crate::session::{Panes, Session};
use crate::source::SourceView;
use crate::sources::Sources;
use crate::theme::{self, StyleExt};
use crate::tracking::Tracking;
use crate::wayfinding::{BeforeProof, Trail, Ways};
use crate::widgets::{
    Axis, file_icon, has_caret, icon, icon_button, icon_of, key_came_up, key_went_down, maybe, notice,
    pointer_went_down, press_button, spacer, splitter, text, with_live_tip,
};
use crate::{demo, explorer, infoview, lean_editor, lemma, manuscript, menu, past_view, settings, source, start};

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
    pub references: RwSignal<Vec<Rc<Reference>>>,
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
    /// Whether the researcher was just told that closing loses changes.
    warned: Cell<bool>,
    pub quitting: RwSignal<bool>,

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
        let panes = Panes::new(scope);
        let preferences = Rc::new(preferences);
        let lookups = scope.create_rw_signal(preferences.lookups());
        let desk = Desk { views: Rc::new(Views::in_folder(state.folder())), stage: scope.create_rw_signal(None) };
        let sources = Sources::new(state.clone(), scope);
        let folder = sources.folder;
        let session = scope.create_rw_signal(None);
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
            references: scope.create_rw_signal(Vec::new()),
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
            warned: Cell::new(false),
            quitting: scope.create_rw_signal(false),
            panes,
            preferences,
            owner: RefCell::default(),
            kept: Cell::default(),
            saving: Cell::default(),
            body: scope.create_rw_signal(Size::new(1440.0, 828.0)),
            region: scope.create_rw_signal(None),
            is_marked: scope.create_rw_signal(false),
            stops: RefCell::default(),
            first_setting: Cell::default(),
            before_settings: Cell::default(),
        });
        shell.hear_of_writes();
        shell.follow_finder();
        shell.keep_something_in_front();
        shell.remember();
        shell.record_changes();
        shell.begin_tracking();
        shell.load_recents();
        shell
    }

    /// Without a main document to fall back on, closing a file brings up another.
    fn keep_something_in_front(self: &Rc<Self>) {
        let (front, session, files) = (self.panes.front, self.session, self.lean.files);
        let (references, sources) = (self.references, self.sources.list);
        self.scope.create_effect(move |_| {
            if front.with(Option::is_some) || session.with(Option::is_some) {
                return;
            }
            let source = sources.with(|all| all.last().map(|source| source.file.path()));
            let reference = references.with(|all| all.last().map(|reference| reference.path.clone()));
            let lean = files.with(|files| files.last().map(|lean| lean.file.path()));
            if let Some(next) = source.or(reference).or(lean) {
                front.set(Some(next));
            }
        });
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
            Region::Tabs => self.tabs_show(),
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
            Region::Tabs => match (self.lean.front_file(), self.reference(), self.front_source()) {
                (Some(lean), ..) => lean.view.focus(),
                (_, Some(reference), _) => reference.reader.focus(),
                (.., Some(source)) => source.focus(),
                _ => {}
            },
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
    fn leave_for(self: &Rc<Self>, path: &Path) {
        if !self.panes.front.with_untracked(|front| front.as_deref().is_some_and(|front| is_same(front, path))) {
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
            self.references.update(|all| all.push(reference.clone()));
            reference
        });
        self.panes.show(Some(reference.path.clone()));
        // Its pages may have to be laid out first.
        Timer::next_frame(move || reference.reader.focus());
    }

    /// A PDF on its own needs none of the other panes.
    pub fn show_alone(&self) {
        let layout = self.usual_layout(None);
        self.kept.set(layout);
        self.panes.layout.set(layout);
    }

    /// Close the tab of a Lean file.
    fn close_lean(self: &Rc<Self>, path: &Path) {
        self.lean.close(path);
        self.focus(self.main_region());
    }

    /// Close the tab of a source. What cannot be saved stays open.
    fn close_source(self: &Rc<Self>, source: &Rc<SourceView>) {
        self.trouble.set(None);
        if !source.file.settle() && !source.file.is_only_gone() {
            source.file.save();
            return self.trouble.set(Some(format!("{} could not be saved, so it stays open.", source.file.name())));
        }
        let list = self.sources.list.get_untracked();
        let others: Vec<_> = list.iter().filter(|one| !Effect::untrack(|| self.is_main(&one.file.path()))).collect();
        let at = others.iter().position(|one| Rc::ptr_eq(one, source)).unwrap_or(0);
        let next = others.get(at + 1).or_else(|| others.get(at.checked_sub(1)?)).map(|one| one.file.path());
        Effect::batch(|| {
            if self.panes.front.with_untracked(|front| front.as_ref() == Some(&source.file.path())) {
                self.panes.front.set(next);
            }
            self.sources.close(source);
        });
        self.focus(self.main_region());
    }

    pub fn close_reference(self: &Rc<Self>, path: &Path) {
        let all = self.references.get_untracked();
        let Some(at) = all.iter().position(|one| one.path == path) else { return };
        if !all[at].reader.settle_notes() {
            self.panes.show(Some(path.to_path_buf()));
            return self.trouble.set(Some(format!("A note on {} is not saved, so it stays open.", all[at].name)));
        }
        all[at].close();
        let next = all.get(at + 1).or_else(|| all.get(at.checked_sub(1)?)).map(|one| one.path.clone());
        Effect::batch(|| {
            if self.panes.front.with_untracked(|front| front.as_deref() == Some(path)) {
                self.panes.front.set(next);
            }
            self.references.update(|all| {
                all.remove(at);
            });
        });
        self.focus(self.main_region());
    }

    /// The reference in front.
    pub fn reference(&self) -> Option<Rc<Reference>> {
        let front = self.panes.front.get()?;
        self.references.with(|all| all.iter().find(|one| one.path == front).cloned())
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
        match self.panes.front.get() {
            None => Some(self.session()?.source.clone()),
            Some(path) => self.sources.list.with(|all| all.iter().find(|one| one.file.path() == path).cloned()),
        }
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

    pub fn front_path(&self) -> Option<PathBuf> {
        self.panes.front.get().or_else(|| Some(self.session()?.paper.path()))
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

    /// A paper with a note that cannot be saved.
    pub fn unsaved_notes(&self) -> Option<Rc<Reference>> {
        self.references.with_untracked(|all| all.iter().find(|one| !one.reader.settle_notes()).cloned())
    }

    /// Save everything, and return what cannot be saved.
    pub fn unsaved(&self) -> Vec<Rc<OpenFile>> {
        let sources = self.sources.list.get_untracked().into_iter().map(|source| source.file.clone());
        let lean = self.lean.files.get_untracked().into_iter().map(|lean| lean.file.clone());
        sources.chain(lean).filter(|file| !file.settle()).collect()
    }

    /// Save everything. If something cannot be saved, show it and keep the
    /// window open, unless this was said a moment ago.
    fn may_close(self: &Rc<Self>) -> bool {
        const PATIENCE: Duration = Duration::from_secs(6);
        const WARNING: &str = "Your last changes are not saved. Close the window again to discard them.";
        self.save_places();
        self.frame.note();
        self.record();
        let unsaved = self.unsaved();
        let noted = self.unsaved_notes();
        if unsaved.is_empty() && noted.is_none() || self.warned.replace(true) {
            return true;
        }
        let patient = self.clone();
        Timer::after(PATIENCE, move || patient.warned.set(false));
        if unsaved.is_empty()
            && let Some(paper) = noted
        {
            self.panes.show(Some(paper.path.clone()));
            const WARNING: &str = "A note is not saved. Close the window again to discard what you typed.";
            self.trouble.set(Some(WARNING.into()));
            return false;
        }
        // Bring up what stands in the way.
        let is_main = Effect::untrack(|| self.is_main(&unsaved[0].path()));
        self.panes.show((!is_main).then(|| unsaved[0].path()));
        unsaved[0].save();
        match self.session.get_untracked() {
            Some(session) => session.tell(WARNING),
            None => self.trouble.set(Some(WARNING.into())),
        }
        false
    }

    /// End this application and Lemma with it. Closing the window leaves Lemma
    /// to finish what it is doing; this does not.
    pub fn quit(self: &Rc<Self>) {
        if self.quitting.get_untracked() || !self.may_close() {
            return;
        }
        let set = |shell: &Self, quitting: bool| {
            shell.quitting.set(quitting);
            if let Some(session) = shell.session.get_untracked() {
                session.conversation.set_quitting(quitting);
                session.paper.set_quitting(quitting);
            }
        };
        set(self, true);
        let shell = self.clone();
        let ended = self.scope.create_sender(move |()| {
            // Something may have been typed while Lemma ended.
            if shell.may_close() {
                shell.end_stretch();
                shell.lean.stop();
                shell.retire_servers();
                Application::quit();
            } else {
                set(&shell, false);
            }
        });
        link::quit_lemma(self.state.clone(), ended);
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
        self.has_paper() || self.panes.front.with(Option::is_some)
    }

    /// Nothing at all is open, so there is something to begin with.
    pub fn is_start(&self) -> bool {
        self.folder.with(Option::is_none) && !self.has_front() && !self.panes.settings.get()
    }

    pub fn tabs_show(&self) -> bool {
        // Without a paper there would be nothing else.
        !self.has_paper() || !self.panes.is_lemma_expanded()
    }

    pub fn lemma_shows(&self) -> bool {
        self.has_paper() && (self.panes.is_lemma_expanded() || self.panes.layout.with(|layout| layout.dock))
    }

    pub fn pages_show(&self) -> bool {
        self.has_paper() && self.panes.layout.with(|layout| layout.pages)
    }

    /// Neither a tab nor Settings.
    fn is_empty(&self) -> bool {
        !self.has_front() && !self.panes.settings.get()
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
    let (closing, keys, focused, unclaimed) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
    let pressed = shell.clone();
    let (size, is_marked) = (shell.lean.window, shell.is_marked);
    let window = Stack::vertical()
        .children((frame::title_bar(&shell), body(&shell), status_bar(&shell)))
        // Laid out against the window itself, which a wrapper of no size would prevent.
        .children(frame::resize_edges(shell.frame.is_maximized))
        .children((menu::view(&shell), frame::stage(&shell.frame), over::view(&shell)))
        .on_event_cont(listener::WindowCloseRequested, move |cx, _| {
            if closing.may_close() {
                closing.end_stretch();
                closing.lean.stop();
                closing.retire_servers();
            } else {
                cx.prevent_default();
            }
        })
        .on_event_cont(listener::LayoutChanged, move |_, e| size.set(e.new_box.size()))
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

fn body(shell: &Rc<Shell>) -> impl IntoView + use<> {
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
        .children((explorer, work(shell), columns, pages))
        .style(move |s| s.size_full().padding_horiz(theme::GAP).apply_if(begins.is_start(), |s| s.hide()));
    let start = Stack::new()
        .children(start::view(shell))
        .style(move |s| s.size_full().padding_horiz(theme::GAP).apply_if(!begun.is_start(), |s| s.hide()));
    Stack::vertical()
        .children((project, start, past_view::view(shell)))
        .on_event_cont(listener::LayoutChanged, move |_, e| size.set(e.new_box.size()))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0))
}

/// Source, InfoView and Lemma. Each file and each paper keeps its own views,
/// so that going from one to another changes nothing in them.
fn work(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let session = shell.session;
    let (front, in_settings) = (shell.panes.front, shell.panes.settings);
    // Whether what is in front can be seen.
    let open = {
        let shell = shell.clone();
        Memo::new(move |_| shell.tabs_show() && !in_settings.get())
    };
    let list = shell.sources.list;
    let is_source = {
        let shell = shell.clone();
        Memo::new(move |_| open.get() && shell.front_source().is_some())
    };
    let sources = Stack::new()
        .keyed_children(move || list.get(), |source| source.file.document_id.clone(), {
            let shell = shell.clone();
            move |source: Rc<SourceView>| {
                let (shell, id) = (shell.clone(), source.file.document_id.clone());
                let front = shell.clone();
                let shown = Memo::new(move |_| {
                    open.get() && front.front_source().is_some_and(|front| front.file.document_id == id)
                });
                Stack::new()
                    .children(source::view(&shell, source, shown))
                    .style(move |s| s.size_full().apply_if(!shown.get(), |s| s.hide()))
            }
        })
        .style(move |s| s.size_full().apply_if(!is_source.get(), |s| s.hide()));
    let files = shell.lean.files;
    let open_menu: lean_editor::OpenMenu = {
        let shell = Rc::downgrade(shell);
        Rc::new(move |file, at| {
            if let Some(shell) = shell.upgrade() {
                shell.lean_menu(file, at);
            }
        })
    };
    let files = Stack::new()
        .keyed_children(
            move || files.get(),
            // One that is read again has the same path.
            |lean| (lean.file.document_id.clone(), lean.file.path()),
            move |lean| {
                let path = lean.file.path();
                let shown = Memo::new(move |_| open.get() && front.with(|front| front.as_ref() == Some(&path)));
                Stack::new()
                    .children(lean_editor::view(lean, shown, open_menu.clone()))
                    .style(move |s| s.size_full().apply_if(!shown.get(), |s| s.hide()))
            },
        )
        .style({
            let shell = shell.clone();
            move |s| s.size_full().apply_if(!open.get() || !shell.is_lean(), |s| s.hide())
        });
    let all = shell.references;
    let references = Stack::new()
        .keyed_children(
            move || all.get(),
            Rc::as_ptr,
            move |reference| {
                let path = reference.path.clone();
                let shown = Memo::new(move |_| open.get() && front.with(|front| front.as_ref() == Some(&path)));
                let visible = reference.reader.visible;
                Effect::new(move |_| visible.set(shown.get()));
                Stack::new()
                    .children(reference_view(&reference))
                    .style(move |s| s.size_full().apply_if(!shown.get(), |s| s.hide()))
            },
        )
        .style({
            let shell = shell.clone();
            move |s| s.size_full().apply_if(!open.get() || shell.reference().is_none(), |s| s.hide())
        });
    let source = {
        let shell = shell.clone();
        let (settings, first) = settings::view(&shell);
        shell.first_setting.set(Some(first));
        let message = {
            // Over the pages, if they are there.
            let shell = shell.clone();
            notice(move || {
                let session = shell.session().filter(|_| !shell.pages_show())?;
                session.notice.get()
            })
        };
        let views = Stack::new()
            .children((sources, files, references, settings, message))
            .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
        let edge = shell.edge(Region::Tabs);
        let column = Stack::vertical()
            .children((start::no_main_strip(&shell), tabs(&shell), finder::view(&shell), views))
            .style(|s| s.size_full().min_width(0.0));
        shell.region(Region::Tabs, column).style(move |s| {
            let s = s.sheet(theme::surface()).border_color(edge()).flex_grow(1.0).flex_basis(0.0);
            s.apply_if(!shell.tabs_show() || shell.is_empty(), |s| s.hide())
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
            s.apply_if(!shell.tabs_show() || shell.is_empty(), |s| s.hide())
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
        .children((source, rows, lemma, no_main(shell)))
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full())
}

/// A project in which nothing is open.
fn no_main(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let shown = shell.clone();
    Stack::new().children(start::no_main(shell)).style(move |s| {
        s.sheet(theme::surface()).width_full().flex_grow(1.0).flex_basis(0.0).apply_if(!shown.is_empty(), |s| s.hide())
    })
}

/// The open files: the main document, and the others beside it.
fn tabs(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (session, list, front, panes) = (shell.session, shell.sources.list, shell.panes.front, shell.panes);
    let in_settings = panes.settings;
    // Files of one name say which folder they are in.
    let apart = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let mut paths: Vec<PathBuf> = list.with(|all| all.iter().map(|one| one.file.path()).collect());
            paths.extend(shell.lean.files.with(|all| all.iter().map(|one| one.file.path()).collect::<Vec<_>>()));
            paths.extend(shell.references.with(|all| all.iter().map(|one| one.path.clone()).collect::<Vec<_>>()));
            let apart = project::tell_apart(&paths);
            paths.into_iter().zip(apart).filter_map(|(path, place)| Some((path, place?))).collect::<HashMap<_, _>>()
        })
    };
    let is_in_front = move |path: &PathBuf| !in_settings.get() && front.with(|front| front.as_ref() == Some(path));
    // How wide the row is, the names in it, and the part of them that is seen.
    let (width, room) = (RwSignal::new(600.0), RwSignal::new(0.0));
    let names = [RwSignal::new(0.0), RwSignal::new(0.0)];
    // The paper and what is in front keep their place and their buttons in a
    // narrow pane, with shorter names. Controls that would push them out get a
    // row of their own.
    let is_reference = {
        let shell = shell.clone();
        Memo::new(move |_| shell.reference().is_some() && !in_settings.get())
    };
    let is_split = Memo::new(move |_| is_reference.get() && width.get() - names[0].get() < CONTROLS + 200.0);
    let paper_name = Memo::new(move |_| (width.get() / 2.0 - 60.0).clamp(48.0, NAME));
    let file_name = Memo::new(move |_| {
        let beside = if is_reference.get() && !is_split.get() { CONTROLS } else { 60.0 };
        (width.get() - names[0].get() - beside - 90.0).clamp(48.0, NAME).round()
    });
    let is_main = move |source: &Rc<SourceView>| {
        session.with(|session| session.as_ref().is_some_and(|session| Rc::ptr_eq(&session.source, source)))
    };
    let choose_source = move |source: &Rc<SourceView>, front: Option<PathBuf>| {
        let source = source.clone();
        move || {
            panes.show(front.clone());
            let source = source.clone();
            Timer::next_frame(move || source.focus());
        }
    };
    let papers = Stack::horizontal()
        .keyed_children(
            move || list.get().into_iter().filter(is_main).collect::<Vec<_>>(),
            |source| source.file.document_id.clone(),
            move |source| {
                let is_front = move || !in_settings.get() && front.with(Option::is_none);
                let dot = Some(saved_dot(&source.file));
                let choose = choose_source(&source, None);
                tab(&source.file.path(), dot, is_front, (paper_name, room), apart, choose, None::<fn()>)
            },
        )
        .on_event_cont(listener::LayoutChanged, move |_, e| names[0].set(e.new_box.width()))
        .style(|s| s.height_full().flex_shrink(0.0));
    let closing_source = shell.clone();
    let sources = Stack::horizontal()
        .keyed_children(
            move || list.get().into_iter().filter(|source| !is_main(source)).collect::<Vec<_>>(),
            // A file that moves gets a new tab and keeps its editor.
            |source| (source.file.document_id.clone(), source.file.path()),
            move |source| {
                let (path, shell) = (source.file.path(), closing_source.clone());
                let (shown, closed) = (path.clone(), source.clone());
                let is_front = move || is_in_front(&shown);
                let dot = Some(saved_dot(&source.file));
                let choose = choose_source(&source, Some(path.clone()));
                tab(&path, dot, is_front, (file_name, room), apart, choose, Some(move || shell.close_source(&closed)))
            },
        )
        .style(|s| s.height_full().flex_shrink(0.0));
    let closing_lean = shell.clone();
    let files = shell.lean.files;
    let files = Stack::horizontal()
        .keyed_children(
            move || files.get(),
            |lean| (lean.file.document_id.clone(), lean.file.path()),
            move |file: Rc<LeanFile>| {
                let path = file.file.path();
                let (shown, chosen, closed) = (path.clone(), path.clone(), path);
                let shell = closing_lean.clone();
                let view = file.view.clone();
                let choose = move || {
                    panes.show(Some(chosen.clone()));
                    view.focus();
                };
                let is_front = move || is_in_front(&shown);
                let dot = Some(saved_dot(&file.file));
                let close = Some(move || shell.close_lean(&closed));
                tab(&file.file.path(), dot, is_front, (file_name, room), apart, choose, close)
            },
        )
        .style(|s| s.height_full().flex_shrink(0.0));
    let all = shell.references;
    let closing = shell.clone();
    let references = Stack::horizontal()
        .keyed_children(
            move || all.get(),
            Rc::as_ptr,
            move |reference: Rc<Reference>| {
                let (path, shell) = (reference.path.clone(), closing.clone());
                let (shown, chosen) = (path.clone(), path.clone());
                let reader = reference.reader.clone();
                let turning = shell.clone();
                let choose = move || {
                    turning.leave_for(&chosen);
                    panes.show(Some(chosen.clone()));
                    let reader = reader.clone();
                    Timer::next_frame(move || reader.focus());
                };
                let is_front = move || is_in_front(&shown);
                tab(
                    &reference.path,
                    None,
                    is_front,
                    (file_name, room),
                    apart,
                    choose,
                    Some(move || shell.close_reference(&path)),
                )
            },
        )
        .style(|s| s.height_full().flex_shrink(0.0));
    let settings = {
        let shell = shell.clone();
        let close = Some(move || shell.toggle_settings());
        Stack::new()
            .children(tab(
                Path::new("Settings"),
                None,
                move || in_settings.get(),
                (file_name, room),
                apart,
                || {},
                close,
            ))
            .style(move |s| s.height_full().apply_if(!in_settings.get(), |s| s.hide()))
    };
    let files = Stack::horizontal()
        .children((sources, files, references, settings))
        .on_event_cont(listener::LayoutChanged, move |_, e| names[1].set(e.new_box.width()))
        .style(|s| s.height_full().flex_shrink(0.0));
    // More names than fit are scrolled, and the one in front comes into view.
    let files = Scroll::new(files)
        .scroll_style(|s| s.hide_bars(true).vertical_scroll_as_horizontal(true))
        .on_event_cont(listener::LayoutChanged, move |_, e| room.set(e.new_box.width()))
        .style(|s| s.height_full().min_width(0.0).flex_shrink(1.0));
    let (layout, trail, lean) = (panes.layout, shell.lean.trail, shell.lean.clone());
    let info = shell.clone();
    let (with_trail, with_info) = (shell.clone(), shell.clone());
    // The controls of the reference in front. A paper by someone else needs no
    // header of its own. What is in its menu too makes way for the names.
    let left = move || if is_split.get() { 1000.0 } else { width.get() - names[0].get() - names[1].get() + 130.0 };
    let controls = Stack::horizontal()
        .keyed_children(
            move || all.get(),
            Rc::as_ptr,
            move |reference: Rc<Reference>| {
                let path = reference.path.clone();
                let keys = reference.reader.clone();
                Stack::new()
                    .children(reader::controls(&reference.reader, left))
                    .on_event(listener::KeyDown, move |cx, e| keys.on_key(cx, &e.event))
                    .style(move |s| s.apply_if(!is_in_front(&path), |s| s.hide()))
            },
        )
        .style(move |s| {
            let s = s.flex_shrink(0.0);
            s.apply_if(is_split.get(), |s| {
                let s = s.width_full().height(theme::PANE_HEADER - 4.0).items_center().justify_end();
                s.border_top(1.0).border_color(theme::border_subtle())
            })
        });
    let (leaving, reading) = (shell.clone(), shell.clone());
    let writing = icon_button(icon::UNDO, "Return to writing (Ctrl+F12)", move || {
        if let Some(paper) = Effect::untrack(|| leaving.reference()) {
            leaving.return_from(&paper);
        }
    });
    let writing = Stack::new().children(writing).style(move |s| {
        let is_reading = reading.reference().is_some() && !in_settings.get();
        s.flex_shrink(0.0).apply_if(!is_reading || !reading.ways.get().writing, |s| s.hide())
    });
    let back = icon_button(icon::ARROW_LEFT, "Back to where you came from (Alt+Left)", move || lean.go_back());
    let back = Stack::new().children(back).style(move |s| {
        s.apply_if(!with_trail.is_lean() || in_settings.get() || trail.with(Vec::is_empty), |s| s.hide())
    });
    let show_info = icon_button(icon::INFO, "Show InfoView (Ctrl+I)", move || info.toggle_info());
    let show_info = Stack::new().children(show_info).style(move |s| {
        let is_there = layout.with(|layout| layout.info);
        s.apply_if(!with_info.is_lean() || in_settings.get() || is_there, |s| s.hide())
    });
    let row = Stack::horizontal().children((papers, files, spacer(), writing, back, show_info)).style(move |s| {
        let s = s.height(theme::PANE_HEADER - 1.0).min_width(0.0).items_center();
        if is_split.get() { s.width_full() } else { s.flex_grow(1.0).flex_basis(0.0) }
    });
    let header = Stack::new().children((row, controls));
    header.on_event_cont(listener::LayoutChanged, move |_, e| width.set(e.new_box.width())).style(move |s| {
        let s = s.width_full().flex_shrink(0.0).padding_horiz(6.0).items_center();
        let s = if is_split.get() { s.flex_col() } else { s.flex_row() };
        s.border_bottom(1.0).border_color(theme::border_subtle())
    })
}

/// The least room for the controls of a reference, and the most for a name.
const CONTROLS: f64 = 222.0;
const NAME: f64 = 220.0;

/// The dot that tells what is not on disk yet.
fn saved_dot(file: &Rc<OpenFile>) -> AnyView {
    let state = file.save_state;
    let dot = Empty::new().style(move |s| {
        let color = match state.get() {
            SaveState::Saved => Color::TRANSPARENT,
            SaveState::Unsaved => theme::subtle(),
            _ => theme::danger().text,
        };
        s.size(8.0, 8.0).border_radius(4.0).flex_shrink(0.0).background(color)
    });
    dot.into_any()
}

/// One open file.
fn tab<F: Fn() -> bool + 'static, G: Fn() + 'static, H: Fn() + 'static>(
    path: &Path,
    dot: Option<AnyView>,
    is_front: F,
    (most, room): (Memo<f64>, RwSignal<f64>),
    apart: Memo<HashMap<PathBuf, String>>,
    choose: G,
    close: Option<H>,
) -> impl IntoView + use<F, G, H> {
    let is_front = Memo::new(move |_| is_front());
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // A name can be long, and two files can have the same.
    let whole = if path.is_absolute() { path.display().to_string() } else { String::new() };
    let sign = if path.is_absolute() {
        file_icon(&name).into_any()
    } else {
        icon(icon::SETTINGS, 15.0, theme::muted).into_any()
    };
    let own = path.to_path_buf();
    let place = Memo::new(move |_| apart.with(|apart| apart.get(&own).cloned()));
    let label = press_button()
        .children((
            sign,
            Label::new(name.clone())
                .style(move |s| s.semibold().font_size(13.0).min_width(0.0).max_width(most.get()).text_ellipsis()),
            text(move || place.get().unwrap_or_default()).style(move |s| {
                s.color(theme::subtle())
                    .font_size(12.0)
                    .min_width(0.0)
                    .max_width(most.get() * 0.7)
                    .text_ellipsis()
                    .apply_if(place.with(Option::is_none), |s| s.hide())
            }),
        ))
        .children(maybe(dot))
        .on_click(move |_| choose())
        .semantics({
            let name = name.clone();
            move |node| {
                node.set_label(place.get().map_or_else(|| name.clone(), |place| format!("{name}, {place}")));
            }
        })
        .style(move |s| {
            s.height_full()
                .min_width(0.0)
                .gap(8.0)
                .items_center()
                .color(if is_front.get() { theme::text() } else { theme::muted() })
                .hover(|s| s.color(theme::text()))
                .focus_ring()
        });
    let label = with_live_tip(label, move || whole.clone()).style(|s| s.height_full().min_width(0.0));
    // Of a tab that is scrolled away only this may be left, next to another name.
    let is_near = RwSignal::new(false);
    let sign = move || if is_front.get() || is_near.get() { theme::subtle() } else { Color::TRANSPARENT };
    let close = close.map(|close| {
        let label = format!("Close {name}");
        let close = press_button()
            .children(icon(icon::X, 13.0, sign))
            .on_click(move |_| close())
            .on_event_cont(listener::FocusGained, move |_, _| is_near.set(true))
            .on_event_cont(listener::FocusLost, move |_, _| is_near.set(false))
            .accessible_label(label.clone())
            .style(|s| {
                s.size(20.0, 20.0)
                    .flex_shrink(0.0)
                    .items_center()
                    .justify_center()
                    .border_radius(5.0)
                    .hover(|s| s.background(theme::hover()))
                    .focus_ring()
            });
        with_live_tip(close, move || label.clone())
    });
    let closes = close.is_some();
    let tab = Stack::horizontal()
        .children(label)
        .children(maybe(close))
        .on_event_cont(listener::PointerEnter, move |_, _| is_near.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| is_near.set(false));
    let id = tab.id();
    Effect::new(move |_| {
        room.track();
        if is_front.get() {
            Timer::next_frame(move || id.scroll_to(None));
        }
    });
    tab.style(move |s| {
        let line = if is_front.get() { theme::accent_line().with_alpha(0.75) } else { Color::TRANSPARENT };
        s.height_full()
            .flex_shrink(0.0)
            .gap(2.0)
            .padding_left(12.0)
            .padding_right(if closes { 4.0 } else { 12.0 })
            .items_center()
            .border_bottom(2.0)
            .border_color(line)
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
                match file.path().extension().map(|end| end.to_ascii_lowercase()).as_deref().and_then(|e| e.to_str()) {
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
