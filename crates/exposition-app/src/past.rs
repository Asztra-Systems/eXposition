//! History: the versions of the project, to look at and to compare with now.
//!
//! It lies over the workspace, which stays as it is underneath: nothing here moves
//! its caret, its pages or its panes. What is chosen is read from the version and
//! never from the project, and pages are made apart from those of the paper.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::files;
use exposition_workspace::history::preview::Preview;
use exposition_workspace::history::{Author, Change, Happened, Kept, Reason, Timeline, Tree, Version, compare, fold};
use exposition_workspace::os::{LocalTime, local_time};
use exposition_workspace::tex::CancelFlag;
use floem::ViewId;
use floem::prelude::*;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use floem::views::editor::Editor;

use crate::reader::{Desk, Document, Reader, Views};
use crate::session::Session;
use crate::shell::Shell;
use crate::source::bring_into_view;
use crate::sources::PARTING;

/// How long a version has to stay chosen before it is typeset.
const REST: Duration = Duration::from_millis(300);
/// How long something that was done is told of.
const TOLD: Duration = Duration::from_secs(9);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    You,
    Lemma,
    Named,
}

impl Filter {
    pub const ALL: [Self; 4] = [Self::All, Self::You, Self::Lemma, Self::Named];

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::You => "You",
            Self::Lemma => "Lemma",
            Self::Named => "Named",
        }
    }

    fn takes(self, version: &Version) -> bool {
        match self {
            Self::All => true,
            Self::You => version.authors().contains(&Author::You),
            Self::Lemma => version.authors().contains(&Author::Lemma),
            Self::Named => version.name.is_some(),
        }
    }
}

/// A row of the timeline.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Day(String),
    Version { version: Rc<Version>, is_open: bool },
    Change { version: i64, change: Change },
}

impl Row {
    pub fn height(&self) -> f64 {
        match self {
            Self::Day(_) => 34.0,
            Self::Version { .. } => 48.0,
            Self::Change { .. } => 25.0,
        }
    }

    /// Tells it from the others, and from itself with another name.
    pub fn key(&self) -> String {
        match self {
            Self::Day(day) => format!("day {day}"),
            Self::Version { version, is_open } => {
                format!("{} {is_open} {} {:?}", version.number, version.is_before_restore, version.name)
            }
            Self::Change { version, change } => format!("{version} {}", change.path),
        }
    }
}

/// How a file of a version compares with the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    Same,
    Changed,
    /// It is not in the project any more.
    Gone,
    /// It is elsewhere now.
    Moved(String),
    /// It came later, so the version has none.
    New,
}

/// A file of the version that is chosen, or of today.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: String,
    pub then: Option<Kept>,
    pub now: Option<Kept>,
    pub standing: Standing,
}

fn items(then: &Tree, now: &Tree) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for (key, kept) in then {
        let same = now.values().find(|one| one.is_same_file(kept));
        let there = same.or_else(|| now.get(key));
        let standing = match there {
            None => Standing::Gone,
            Some(there) if fold(&there.path) != *key => Standing::Moved(there.path.clone()),
            Some(there) if there.hash == kept.hash => Standing::Same,
            Some(_) => Standing::Changed,
        };
        items.push(Item { path: kept.path.clone(), then: Some(kept.clone()), now: there.cloned(), standing });
    }
    let is_known = |one: &Kept| items.iter().any(|item| item.now.as_ref().is_some_and(|now| now.path == one.path));
    let new: Vec<Item> = now
        .values()
        .filter(|one| !is_known(one))
        .map(|one| Item { path: one.path.clone(), then: None, now: Some(one.clone()), standing: Standing::New })
        .collect();
    items.extend(new);
    items.sort_by_key(|item| fold(&item.path));
    items
}

/// What there is of the pages of a version.
#[derive(Clone, Debug, PartialEq)]
pub enum Sight {
    /// The project had no paper then.
    NoPaper,
    /// The paper itself is being typeset, which goes first.
    Waiting,
    Making,
    Ready {
        is_exact: bool,
        notes: Rc<Vec<String>>,
    },
    None(String),
}

/// A line that is not in both texts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Removed,
    Added,
}

/// The text of a file, alone or together with that of today.
#[derive(Debug, Default, PartialEq)]
pub struct Shown {
    pub path: String,
    pub text: String,
    /// Which lines are in one of the two only.
    pub sides: HashMap<usize, Side>,
    /// Where each stretch of them is in the text.
    pub changes: Vec<Range<usize>>,
    pub is_compared: bool,
    /// Something to know about it.
    pub note: Option<String>,
}

/// Both texts in one, line by line.
fn merged(before: &str, after: &str) -> Shown {
    let (left, right): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let mut shown = Shown { is_compared: true, ..Shown::default() };
    let mut is_in_change = false;
    for (line, row) in compare::lines(&left, &right).into_iter().enumerate() {
        let (content, side) = match row {
            compare::Row::Same(at, _) => (left[at], None),
            compare::Row::Removed(at) => (left[at], Some(Side::Removed)),
            compare::Row::Added(at) => (right[at], Some(Side::Added)),
        };
        let start = shown.text.len();
        shown.text.push_str(content);
        if let Some(side) = side {
            shown.sides.insert(line, side);
            match shown.changes.last_mut().filter(|_| is_in_change) {
                Some(change) => change.end = shown.text.len(),
                None => shown.changes.push(start..shown.text.len()),
            }
        }
        is_in_change = side.is_some();
        shown.text.push('\n');
    }
    shown
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{} kB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// Read a file of a version, and what it is today if both are compared.
fn read(timeline: &Timeline, item: &Item, is_compared: bool) -> Shown {
    let path = item.path.clone();
    let failed = |reason: String| Shown { path: path.clone(), note: Some(reason), ..Shown::default() };
    let then = match item.then.as_ref().map(|kept| timeline.history.bytes(kept)).transpose() {
        Ok(then) => then,
        Err(error) => return failed(error.to_string()),
    };
    let text = |bytes: Vec<u8>| files::decode(bytes).map(|file| file.text);
    let bytes = then.as_ref().map_or(0, Vec::len) as u64;
    let then = match then.map(text) {
        Some(None) => {
            let same = if item.standing == Standing::Same { " It is the same now." } else { "" };
            return failed(format!("This is a figure or another file that is no text, of {}.{same}", size(bytes)));
        }
        then => then.flatten(),
    };
    if !is_compared {
        let note = match &item.standing {
            Standing::Gone => Some("This file is not in the project now.".to_owned()),
            Standing::Moved(to) => Some(format!("This file is {to} now.")),
            _ => None,
        };
        return Shown { path, text: then.unwrap_or_default(), note, ..Shown::default() };
    }
    let now = match &item.now {
        Some(now) => match std::fs::read(timeline.path(&now.path)) {
            Ok(bytes) => match text(bytes) {
                Some(text) => Some(text),
                None => return failed("What it is now is no text, so the two cannot be compared.".into()),
            },
            Err(error) => return failed(format!("What it is now cannot be read: {error}.")),
        },
        None => None,
    };
    let (then, now) = match (then, now) {
        (Some(then), Some(now)) => (then, now),
        (Some(then), None) => {
            let note = Some("This file is not in the project now.".into());
            return Shown { path, text: then, note, is_compared: true, ..Shown::default() };
        }
        (None, now) => {
            let note = Some("This file came later. The version does not have it.".into());
            return Shown { path, text: now.unwrap_or_default(), note, is_compared: true, ..Shown::default() };
        }
    };
    let mut shown = merged(&then, &now);
    shown.path = path;
    shown.note = match (&item.standing, shown.changes.is_empty()) {
        (Standing::Moved(to), true) => Some(format!("The text is the same now. The file is {to}.")),
        (Standing::Moved(to), false) => Some(format!("This file is {to} now.")),
        (_, true) if then != now => Some("Only the ends of the lines differ.".into()),
        (_, true) => Some("The same now.".into()),
        _ => None,
    };
    shown
}

/// A control, and whether it is in sight.
type Stop = (ViewId, Rc<dyn Fn() -> bool>);

pub struct Past {
    pub timeline: Arc<Timeline>,
    shell: std::rc::Weak<Shell>,
    pub scope: Scope,
    /// The newest first.
    pub versions: RwSignal<Rc<Vec<Rc<Version>>>>,
    /// What was saved since the newest one.
    pub waiting: RwSignal<Rc<Vec<Change>>>,
    /// What was saved last could not be kept.
    pub has_gap: RwSignal<bool>,
    pub filter: RwSignal<Filter>,
    /// The versions whose files are listed.
    pub open: RwSignal<BTreeSet<i64>>,
    pub rows: Memo<Rc<Vec<Row>>>,
    pub chosen: RwSignal<Option<i64>>,
    pub version: Memo<Option<Rc<Version>>>,
    /// Its source is looked at, and not its pages.
    pub in_files: RwSignal<bool>,
    pub is_comparing: RwSignal<bool>,
    pub items: RwSignal<Rc<Vec<Item>>>,
    pub path: RwSignal<Option<String>>,
    pub shown: RwSignal<Option<Rc<Shown>>>,
    pub sight: RwSignal<Sight>,
    /// The pages of the version, and beside them those of today.
    pub reader: Rc<Reader>,
    pub today: Rc<Reader>,
    /// The pages can be seen.
    pub in_pages: Memo<bool>,
    /// Something that was done, or why it was not.
    pub told: RwSignal<Option<String>>,
    pub editor: RefCell<Option<Editor>>,
    /// The change that was gone to last.
    at: Cell<Option<usize>>,
    /// The controls in the order of the Tab key. Those out of sight are passed over.
    pub stops: RefCell<Vec<Stop>>,
    pub list: Cell<Option<ViewId>>,
    text_stop: Cell<Option<ViewId>>,
    /// Counts what was chosen, so that a late answer is known.
    turn: Cell<u64>,
    reading: Cell<u64>,
    cancel: RefCell<CancelFlag>,
    held: Cell<Option<i64>>,
    /// The researcher chose what is shown. Until then it is the newest.
    is_picked: Cell<bool>,
}

impl Shell {
    pub fn toggle_history(self: &Rc<Self>) {
        if self.past.with_untracked(Option::is_some) { self.close_history() } else { self.open_history() }
    }

    /// Look at the versions of the project, over the workspace.
    pub fn open_history(self: &Rc<Self>) {
        self.close_menu();
        if self.past.with_untracked(Option::is_some) || self.folder.with_untracked(Option::is_none) {
            return;
        }
        let Some(timeline) = self.state.tracked() else { return };
        if let Some(source) = Effect::untrack(|| self.front_source()) {
            source.writing.put_away();
        }
        // What cannot be saved is said where it is written.
        self.unsaved();
        let past = Past::new(self, timeline);
        self.past.set(Some(past.clone()));
        past.refresh();
        self.look_through();
        let list = past;
        Timer::next_frame(move || list.focus_list());
    }

    /// Go back to the workspace, which is as it was left.
    pub fn close_history(self: &Rc<Self>) {
        let Some(past) = self.past.get_untracked() else { return };
        self.past.set(None);
        past.close();
        self.give_keyboard_back();
    }
}

impl Past {
    fn new(shell: &Rc<Shell>, timeline: Arc<Timeline>) -> Rc<Self> {
        let scope = shell.scope.create_child();
        let versions = scope.create_rw_signal(Rc::new(Vec::<Rc<Version>>::new()));
        let (filter, open) = (scope.create_rw_signal(Filter::All), scope.create_rw_signal(BTreeSet::new()));
        let rows = scope.create_memo(move |_: Option<&Rc<Vec<Row>>>| {
            let now = local_time(now());
            Rc::new(versions.with(|versions| open.with(|open| rows(versions, filter.get(), open, now))))
        });
        let chosen = scope.create_rw_signal(None);
        let version = scope.create_memo(move |_| {
            let chosen = chosen.get()?;
            versions.with(|versions| versions.iter().find(|one| one.number == chosen).cloned())
        });
        let (in_files, sight) = (scope.create_rw_signal(false), scope.create_rw_signal(Sight::NoPaper));
        let in_pages =
            scope.create_memo(move |_| !in_files.get() && sight.with(|sight| matches!(sight, Sight::Ready { .. })));
        let desk = Desk { views: Rc::new(Views::nowhere()), stage: scope.create_rw_signal(None) };
        let reader = |name: &str| Reader::new(scope, desk.clone(), timeline.root.join(name));
        let (reader, today) = (reader("then"), reader("now"));
        if let Some(session) = shell.session.get_untracked() {
            reader.start_like(&session.viewer.reader);
            today.start_like(&session.viewer.reader);
        }
        let is_comparing = scope.create_rw_signal(false);
        let past = Rc::new(Self {
            timeline,
            shell: Rc::downgrade(shell),
            scope,
            versions,
            waiting: scope.create_rw_signal(Rc::default()),
            has_gap: scope.create_rw_signal(false),
            filter,
            open,
            rows,
            chosen,
            version,
            in_files,
            is_comparing,
            items: scope.create_rw_signal(Rc::default()),
            path: scope.create_rw_signal(None),
            shown: scope.create_rw_signal(None),
            sight,
            reader,
            today,
            in_pages,
            told: scope.create_rw_signal(None),
            editor: RefCell::default(),
            at: Cell::default(),
            stops: RefCell::default(),
            list: Cell::default(),
            text_stop: Cell::default(),
            turn: Cell::default(),
            reading: Cell::default(),
            cancel: RefCell::default(),
            held: Cell::default(),
            is_picked: Cell::default(),
        });
        past.follow(shell);
        past
    }

    fn follow(self: &Rc<Self>, shell: &Rc<Shell>) {
        let (reader, today, in_pages, is_comparing) =
            (self.reader.visible, self.today.visible, self.in_pages, self.is_comparing);
        self.scope.create_effect(move |_| {
            reader.set(in_pages.get());
            today.set(in_pages.get() && is_comparing.get());
        });
        // The text goes with what is chosen.
        let (past, path, items) = (Rc::downgrade(self), self.path, self.items);
        self.scope.create_effect(move |_| {
            path.track();
            items.track();
            is_comparing.track();
            if let Some(past) = past.upgrade() {
                Effect::untrack(|| past.read());
            }
        });
        // The paper goes first, and the pages of a version after it.
        let (past, session) = (Rc::downgrade(self), shell.session);
        self.scope.create_effect(move |_| {
            let is_building = session.get().is_some_and(|session| session.paper.building.get());
            let Some(past) = past.upgrade() else { return };
            Effect::untrack(|| match past.sight.get() {
                Sight::Making if is_building => past.cancel.borrow().cancel(),
                Sight::Waiting if !is_building => past.typeset(),
                _ => {}
            });
        });
        let (past, turns) = (Rc::downgrade(self), Rc::new(Cell::new(0_u64)));
        self.scope.create_effect(move |_| {
            let build = session.get().and_then(|session| session.paper.build.get());
            let (Some(past), true) = (past.upgrade(), is_comparing.get()) else { return };
            let Some(build) = build else { return };
            turns.set(turns.get() + 1);
            let (turn, turns) = (turns.get(), turns.clone());
            let today = past.today.clone();
            if today.shown.with_untracked(Option::is_none) && past.reader.shown.with_untracked(Option::is_some) {
                today.start_like(&past.reader);
            }
            let ready = past.scope.create_sender(move |document| {
                if turns.get() == turn {
                    today.bring(document);
                }
            });
            std::thread::spawn(move || ready(Arc::new(Document::of_build(build))));
        });
    }

    fn close(&self) {
        self.turn.set(self.turn.get() + 1);
        self.reading.set(self.reading.get() + 1);
        self.cancel.borrow().cancel();
        self.hold(None);
        self.reader.close();
        self.today.close();
        let scope = self.scope;
        Timer::after(PARTING, move || scope.dispose());
    }

    /// Keep a version from being thinned out while it is looked at.
    fn hold(&self, version: Option<i64>) {
        if let Some(before) = self.held.replace(version) {
            self.timeline.history.let_go(before);
        }
        if let Some(version) = version {
            self.timeline.history.hold(version);
        }
    }

    /// Say something for a while.
    pub fn say(&self, text: impl Into<String>) {
        let (told, text) = (self.told, text.into());
        told.set(Some(text.clone()));
        Timer::after(TOLD, move || {
            if told.try_get_untracked().flatten().as_ref() == Some(&text) {
                told.set(None);
            }
        });
    }

    /// Read the versions again. What is chosen stays chosen.
    pub fn refresh(self: &Rc<Self>) {
        let versions = match self.timeline.versions() {
            Ok(versions) => versions,
            Err(error) => return self.say(error.to_string()),
        };
        let versions: Vec<Rc<Version>> = versions.into_iter().map(Rc::new).collect();
        let waiting = self.timeline.today().map(|(_, changes)| changes).unwrap_or_default();
        let is_there = |number: i64| versions.iter().any(|one| one.number == number);
        let chosen = self.chosen.get_untracked().filter(|chosen| self.is_picked.get() && is_there(*chosen));
        let next = chosen.or_else(|| versions.first().map(|newest| newest.number));
        Effect::batch(|| {
            self.versions.set(Rc::new(versions));
            self.waiting.set(Rc::new(waiting));
            self.has_gap.set(self.shell.upgrade().is_some_and(|shell| shell.state.has_gap()));
        });
        match next {
            Some(next) if chosen.is_none() && self.chosen.get_untracked() != Some(next) => self.show(next),
            // The project may be another by now.
            _ => self.list_files(),
        }
    }

    fn list_files(&self) {
        let Some(chosen) = self.chosen.get_untracked() else { return self.items.set(Rc::default()) };
        let found = self.timeline.tree(chosen).and_then(|then| Ok(items(&then, &self.timeline.today()?.0)));
        match found {
            Ok(found) => self.items.set(Rc::new(found)),
            Err(error) => {
                self.items.set(Rc::default());
                self.say(error.to_string());
            }
        }
    }

    /// Look at a version.
    pub fn choose(self: &Rc<Self>, number: i64) {
        self.is_picked.set(true);
        self.show(number);
    }

    fn show(self: &Rc<Self>, number: i64) {
        if self.chosen.get_untracked() == Some(number) {
            return;
        }
        self.turn.set(self.turn.get() + 1);
        self.cancel.borrow().cancel();
        self.hold(Some(number));
        let versions = self.versions.get_untracked();
        let Some(version) = versions.iter().find(|one| one.number == number) else { return };
        Effect::batch(|| {
            self.shown.set(None);
            self.chosen.set(Some(number));
            self.sight.set(if version.main.is_some() { Sight::Making } else { Sight::NoPaper });
            self.list_files();
            self.choose_file(version);
        });
        if version.main.is_some() {
            let (past, turn) = (Rc::downgrade(self), self.turn.get());
            Timer::after(REST, move || {
                if let Some(past) = past.upgrade().filter(|past| past.turn.get() == turn) {
                    past.typeset();
                }
            });
        }
    }

    /// Stay at the file that is looked at, or begin with the main document, or with
    /// one that is not the same everywhere.
    fn choose_file(&self, version: &Version) {
        let items = self.items.get_untracked();
        let has = |path: &String| items.iter().any(|item| fold(&item.path) == fold(path) && item.then.is_some());
        let now = self.path.get_untracked().filter(has);
        let changed = version.changes.iter().map(|change| change.path.clone()).find(|path| has(path));
        let first = |is_wanted: fn(&Item) -> bool| {
            items.iter().find(|item| item.then.is_some() && is_wanted(item)).map(|item| item.path.clone())
        };
        let path = now.or_else(|| version.main.clone().filter(has)).or(changed);
        let path = path.or_else(|| first(|item| item.standing != Standing::Same)).or_else(|| first(|_| true));
        self.path.set(path);
    }

    /// Look at a file as it was in a version. One that was deleted is in the
    /// version before.
    pub fn choose_change(self: &Rc<Self>, number: i64, change: &Change) {
        let is_gone = matches!(change.happened, Happened::Deleted | Happened::LeftOut);
        let before = || {
            let versions = self.versions.get_untracked();
            versions.iter().find(|one| one.number < number).map(|one| one.number)
        };
        self.choose(if is_gone { before().unwrap_or(number) } else { number });
        self.look_at(change.path.clone());
    }

    pub fn look_at(&self, path: String) {
        Effect::batch(|| {
            self.in_files.set(true);
            self.path.set(Some(path));
        });
    }

    pub fn item(&self) -> Option<Item> {
        let path = self.path.get()?;
        self.items.with(|items| items.iter().find(|item| fold(&item.path) == fold(&path)).cloned())
    }

    fn read(self: &Rc<Self>) {
        let turn = self.reading.get() + 1;
        self.reading.set(turn);
        let Some(item) = self.item() else { return self.shown.set(None) };
        let past = Rc::downgrade(self);
        let done = self.scope.create_sender(move |shown: Shown| {
            if let Some(past) = past.upgrade().filter(|past| past.reading.get() == turn) {
                past.at.set(None);
                // Its editor keeps its place if nothing is another.
                if past.shown.with_untracked(|now| now.as_deref() != Some(&shown)) {
                    past.shown.set(Some(Rc::new(shown)));
                }
            }
        });
        let (timeline, is_compared) = (self.timeline.clone(), self.is_comparing.get_untracked());
        std::thread::spawn(move || done(read(&timeline, &item, is_compared)));
    }

    fn typeset(self: &Rc<Self>) {
        let Some(shell) = self.shell.upgrade() else { return };
        let Some(version) = self.version.get_untracked() else { return };
        let is_building = |session: Rc<Session>| session.paper.building.get_untracked() && !version.has_pdf;
        if shell.session.get_untracked().is_some_and(is_building) {
            return self.sight.set(Sight::Waiting);
        }
        self.sight.set(Sight::Making);
        let cancel = CancelFlag::default();
        self.cancel.replace(cancel.clone()).cancel();
        let (past, turn) = (Rc::downgrade(self), self.turn.get());
        let done = self.scope.create_sender(move |(preview, document): (Preview, _)| {
            let Some(past) = past.upgrade().filter(|past| past.turn.get() == turn) else { return };
            let document: Option<Result<Arc<Document>, String>> = document;
            match (preview, document) {
                (Preview::Pages(pages), Some(Ok(document))) => {
                    past.reader.bring(document);
                    past.sight.set(Sight::Ready { is_exact: pages.is_exact, notes: Rc::new(pages.notes) });
                }
                (Preview::Pages(_), Some(Err(reason))) => past.sight.set(Sight::None(reason)),
                (Preview::None(reason), _) => past.sight.set(Sight::None(reason)),
                // The paper went first.
                _ => {
                    past.sight.set(Sight::Waiting);
                    let is_building = past.shell.upgrade().and_then(|shell| shell.session.get_untracked());
                    if !is_building.is_some_and(|session| session.paper.building.get_untracked()) {
                        past.typeset();
                    }
                }
            }
        });
        let (timeline, recent) = (self.timeline.clone(), shell.tracking.recent.clone());
        let alone = shell.tracking.typesetting.clone();
        let version = (*version).clone();
        std::thread::spawn(move || {
            let _alone = alone.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let preview = timeline.preview(&version, &recent, &cancel);
            let document = match &preview {
                Preview::Pages(pages) => Some(Document::open(pages.pdf.to_vec()).map(Arc::new)),
                _ => None,
            };
            done((preview, document));
        });
    }

    /// Go to the next stretch of lines that differ, or to the one before.
    pub fn go_to_change(&self, forward: bool) {
        let Some(shown) = self.shown.get_untracked().filter(|shown| !shown.changes.is_empty()) else { return };
        let count = shown.changes.len();
        let next = match (self.at.get(), forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
        };
        self.at.set(Some(next));
        if let Some(editor) = self.editor.borrow().clone() {
            bring_into_view(editor, shown.changes[next].clone(), 4);
        }
    }

    /// The editor of the text that is shown is there.
    pub fn begin(&self, editor: Editor) {
        self.editor.replace(Some(editor));
        if self.at.get().is_none() && self.is_comparing.get_untracked() {
            self.go_to_change(true);
        }
    }

    // The keyboard

    pub fn focus_list(&self) {
        if let Some(list) = self.list.get() {
            list.request_focus();
        }
    }

    /// The text that is shown is one stop, whichever it is.
    pub fn set_text_stop(&self, view: ViewId, is_shown: impl Fn() -> bool + 'static) {
        if let Some(before) = self.text_stop.replace(Some(view)) {
            self.stops.borrow_mut().retain(|(stop, _)| *stop != before);
        }
        self.add_stop(view, is_shown);
    }

    pub fn add_stop(&self, view: ViewId, is_shown: impl Fn() -> bool + 'static) {
        self.stops.borrow_mut().push((view, Rc::new(is_shown)));
    }

    fn step(&self, focused: Option<ViewId>, back: bool) {
        let stops = self.stops.borrow();
        let shown: Vec<ViewId> =
            stops.iter().filter(|(_, is_shown)| Effect::untrack(|| is_shown())).map(|(view, _)| *view).collect();
        let count = shown.len().max(1);
        let at = shown.iter().position(|stop| Some(*stop) == focused);
        let next = at.map_or(0, |at| if back { at + count - 1 } else { at + 1 } % count);
        if let Some(stop) = shown.get(next) {
            stop.request_focus();
        }
    }

    /// Go to the version above or below, and list its files or not.
    fn list_key(self: &Rc<Self>, key: NamedKey) -> bool {
        let rows = self.rows.get_untracked();
        let numbers: Vec<i64> = rows
            .iter()
            .filter_map(|row| match row {
                Row::Version { version, .. } => Some(version.number),
                _ => None,
            })
            .collect();
        let chosen = self.chosen.get_untracked();
        let at = numbers.iter().position(|number| Some(*number) == chosen);
        let last = numbers.len().saturating_sub(1);
        let next = match key {
            NamedKey::ArrowDown => at.map_or(0, |at| (at + 1).min(last)),
            NamedKey::ArrowUp => at.map_or(0, |at| at.saturating_sub(1)),
            NamedKey::Home => 0,
            NamedKey::End => last,
            NamedKey::ArrowRight | NamedKey::ArrowLeft => {
                if let Some(chosen) = chosen {
                    self.set_open(chosen, key == NamedKey::ArrowRight);
                }
                return true;
            }
            _ => return false,
        };
        if let Some(next) = numbers.get(next) {
            self.choose(*next);
        }
        true
    }

    pub fn set_open(&self, version: i64, is_open: bool) {
        self.open.update(|open| {
            if is_open {
                open.insert(version)
            } else {
                open.remove(&version)
            };
        });
    }

    /// Put away what is topmost here. The caller sees to menus and dialogs.
    fn escape(self: &Rc<Self>, shell: &Rc<Shell>) {
        let is_in_reader = self.in_pages.get_untracked()
            && (self.reader.escape() || self.is_comparing.get_untracked() && self.today.escape());
        if is_in_reader {
            return;
        }
        if self.is_comparing.get_untracked() {
            return self.is_comparing.set(false);
        }
        shell.close_history();
    }

    /// Keys while the history is open. Nothing of the workspace below hears of any.
    pub fn key(self: &Rc<Self>, shell: &Rc<Shell>, focused: Option<ViewId>, pressed: &KeyboardEvent) -> bool {
        let is_menu_open = shell.frame.popup.with_untracked(Option::is_some);
        match &pressed.key {
            Key::Named(NamedKey::Escape) if is_menu_open => _ = shell.close_menu(),
            Key::Named(key @ (NamedKey::ArrowDown | NamedKey::ArrowUp)) if is_menu_open => {
                shell.frame.step_in_menu(focused, *key == NamedKey::ArrowDown);
            }
            Key::Named(NamedKey::Escape) => self.escape(shell),
            Key::Named(NamedKey::Tab | NamedKey::F6) => {
                shell.close_menu();
                self.step(focused, pressed.modifiers == Modifiers::SHIFT);
            }
            Key::Named(NamedKey::F5 | NamedKey::F2 | NamedKey::F12) => {}
            Key::Named(key) if focused.is_some() && focused == self.list.get() => return self.list_key(*key),
            Key::Named(NamedKey::F3) if !self.in_pages.get_untracked() => {
                self.go_to_change(pressed.modifiers != Modifiers::SHIFT);
            }
            Key::Character(key) if pressed.modifiers == Modifiers::CONTROL => {
                return match key.to_lowercase().as_str() {
                    "q" => {
                        shell.quit();
                        true
                    }
                    "b" | "e" | "h" | "i" | "j" | "m" | "o" | "p" | "s" | "," => true,
                    _ => false,
                };
            }
            Key::Character(key)
                if pressed.modifiers == Modifiers::CONTROL.union(Modifiers::SHIFT) && key.eq_ignore_ascii_case("h") =>
            {
                shell.close_history();
            }
            _ => return false,
        }
        true
    }
}

/// In milliseconds since 1970.
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

// In words

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Days since the first of March of the year 0.
fn day_number(time: LocalTime) -> i64 {
    let (year, month) = (i64::from(time.year), i64::from(time.month));
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + i64::from(time.day) - 1
}

fn date(time: LocalTime) -> String {
    let month = MONTHS.get(usize::from(time.month).wrapping_sub(1)).copied().unwrap_or_default();
    format!("{} {month}", time.day)
}

/// What a day is called today.
fn day(then: LocalTime, now: LocalTime) -> String {
    let number = day_number(then);
    // The first of March of the year 0 was a Wednesday.
    let weekday = DAYS[(number + 2).rem_euclid(7) as usize];
    match day_number(now) - number {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => format!("{weekday}, {}", date(then)),
        _ if then.year == now.year => date(then),
        _ => format!("{} {}", date(then), then.year),
    }
}

pub fn clock(time: LocalTime) -> String {
    format!("{}:{:02}", time.hour, time.minute)
}

/// Such as "27 December 2026, 14:02".
pub fn moment(made: u64) -> String {
    let time = local_time(made);
    format!("{} {}, {}", date(time), time.year, clock(time))
}

/// What a version is called where only its name or its time can stand.
pub fn called(name: Option<&str>, made: u64) -> String {
    name.map_or_else(|| format!("the version of {}", moment(made)), |name| format!("“{name}”"))
}

fn joined(parts: &[&str]) -> String {
    match parts {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

pub fn people(authors: &[Author]) -> String {
    joined(&authors.iter().map(|author| author.name()).collect::<Vec<_>>())
}

/// The folder that a file is in tells two of one name apart.
fn short(path: &str) -> &str {
    let folder = path.rfind('/').and_then(|end| path[..end].rfind('/'));
    folder.map_or(path, |at| &path[at + 1..])
}

fn files_of(changes: &[Change]) -> String {
    let name = |change: &Change| change.path.rsplit('/').next().unwrap_or_default().to_owned();
    match changes {
        [] => String::new(),
        [one] => short(&one.path).to_owned(),
        [one, other] if name(one) != name(other) => format!("{} and {}", name(one), name(other)),
        _ => format!("{} files", changes.len()),
    }
}

/// What a version is called in the list, and what stands below that.
pub fn titles(version: &Version) -> (String, String) {
    let restored: Vec<&Change> =
        version.changes.iter().filter(|change| change.by.contains(&Author::Restored)).collect();
    let summary = match (version.reason, &version.origin) {
        (Reason::Original, _) => "The project as it was found".to_owned(),
        (Reason::Named, _) => "The same as the version before".to_owned(),
        (_, Some(_)) => match restored.as_slice() {
            [one] => format!("Restored {}", short(&one.path)),
            [] => "Restored".to_owned(),
            many => format!("Restored {} files", many.len()),
        },
        _ if version.changes.is_empty() => "Another main document or compiler".to_owned(),
        _ => files_of(&version.changes),
    };
    let by = match version.origin {
        // Changes of a version that was thinned out are among those of the next.
        Some(_) => {
            let others: Vec<Author> = version.authors().into_iter().filter(|by| *by != Author::Restored).collect();
            if others.is_empty() { String::new() } else { format!("also {}", people(&others)) }
        }
        None => people(&version.authors()),
    };
    let special = version.name.clone().or_else(|| version.is_before_restore.then(|| "Before restore".to_owned()));
    let is_named = version.name.is_some();
    match special {
        Some(title) => {
            let before = if is_named && version.is_before_restore { "Before restore" } else { "" };
            let parts: Vec<&str> = [before, &*by, &*summary].into_iter().filter(|part| !part.is_empty()).collect();
            (title, parts.join(", "))
        }
        None => match &version.origin {
            Some(origin) => {
                let from = origin.name.as_ref().map_or_else(|| moment(origin.made), |name| format!("“{name}”"));
                let more = if by.is_empty() { by } else { format!(", {by}") };
                (summary, format!("From {from}{more}"))
            }
            None => (summary, by),
        },
    }
}

/// How a change reads, before the path.
pub fn happened(change: &Change) -> (&'static str, Option<String>) {
    match &change.happened {
        Happened::Added => ("Added", None),
        Happened::Modified => ("Changed", None),
        Happened::Moved { from, modified: false } => ("Moved", Some(from.clone())),
        Happened::Moved { from, modified: true } => ("Moved and changed", Some(from.clone())),
        Happened::Deleted => ("Deleted", None),
        Happened::LeftOut => ("No longer kept", None),
    }
}

fn rows(versions: &[Rc<Version>], filter: Filter, open: &BTreeSet<i64>, now: LocalTime) -> Vec<Row> {
    let (mut rows, mut last) = (Vec::new(), None);
    for version in versions.iter().filter(|version| filter.takes(version)) {
        let day = day(local_time(version.made), now);
        if last.as_ref() != Some(&day) {
            rows.push(Row::Day(day.clone()));
            last = Some(day);
        }
        let is_open = open.contains(&version.number);
        rows.push(Row::Version { version: version.clone(), is_open });
        if is_open {
            rows.extend(
                version.changes.iter().map(|change| Row::Change { version: version.number, change: change.clone() }),
            );
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: u16, month: u16, day: u16) -> LocalTime {
        LocalTime { year, month, day, hour: 9, minute: 5 }
    }

    #[test]
    fn days_are_called_as_they_are_from_today() {
        let now = at(2026, 3, 2);
        let name = |then| day(then, now);
        assert_eq!([name(now), name(at(2026, 3, 1))], ["Today", "Yesterday"]);
        assert_eq!(name(at(2026, 2, 28)), "Saturday, 28 February");
        assert_eq!([name(at(2026, 1, 9)), name(at(2025, 12, 31))], ["9 January", "31 December 2025"]);
        assert_eq!(clock(now), "9:05");
        assert_eq!(day(at(2026, 12, 25), at(2026, 12, 27)), "Friday, 25 December");
    }

    #[test]
    fn two_texts_become_one_with_the_lines_that_differ() {
        let shown = merged("a\nold\nb\nc\n", "a\nnew\nmore\nb\nc\nd");
        assert_eq!(shown.text, "a\nold\nnew\nmore\nb\nc\nd\n");
        let sides = [1, 2, 3, 6].map(|line| shown.sides.get(&line).copied());
        assert_eq!(sides, [Some(Side::Removed), Some(Side::Added), Some(Side::Added), Some(Side::Added)]);
        assert_eq!(shown.sides.len(), 4);
        let changes: Vec<&str> = shown.changes.iter().map(|range| &shown.text[range.clone()]).collect();
        assert_eq!(changes, ["old\nnew\nmore", "d"]);
        assert!(merged("a\r\nb", "a\nb\n").changes.is_empty());
    }

    #[test]
    fn a_version_says_what_it_is() {
        let change =
            |path: &str, by: &[Author]| Change { path: path.into(), happened: Happened::Modified, by: by.to_vec() };
        let mut version = Version {
            number: 3,
            made: 0,
            name: None,
            is_before_restore: false,
            has_pdf: false,
            reason: Reason::Changed,
            main: None,
            typesetting: Default::default(),
            changes: vec![change("a/proof.tex", &[Author::You, Author::Lemma]), change("b/proof.tex", &[Author::You])],
            runs: Vec::new(),
            omitted: Vec::new(),
            origin: None,
        };
        let says = |version: &Version| titles(version);
        assert_eq!(says(&version), ("2 files".into(), "You and Lemma".into()));
        version.is_before_restore = true;
        assert_eq!(says(&version), ("Before restore".into(), "You and Lemma, 2 files".into()));
        version.name = Some("Draft".into());
        assert_eq!(says(&version), ("Draft".into(), "Before restore, You and Lemma, 2 files".into()));
        (version.name, version.is_before_restore, version.reason) = (None, false, Reason::Original);
        version.changes.clear();
        assert_eq!(says(&version), ("The project as it was found".into(), String::new()));
        version.reason = Reason::Restored;
        version.origin =
            Some(exposition_workspace::history::Origin { version: 1, made: 0, name: Some("Draft".into()) });
        version.changes = vec![change("main.tex", &[Author::Restored])];
        assert_eq!(says(&version), ("Restored main.tex".into(), "From “Draft”".into()));
        // The version before it was thinned out.
        version.changes.push(change("notes.md", &[Author::You]));
        assert_eq!(says(&version), ("Restored main.tex".into(), "From “Draft”, also You".into()));
        (version.reason, version.origin) = (Reason::Original, None);
        version.changes.clear();
        assert!(!Filter::You.takes(&version) && Filter::All.takes(&version) && !Filter::Named.takes(&version));
    }
}
