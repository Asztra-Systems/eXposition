//! A list of places in the sources, to go to one of them: where a label is
//! used, which of several definitions is meant, what the paper consists of, and
//! where some text is in the project. It goes when a place is chosen, and leaves
//! nothing behind.
//!
//! Where a place is on the pages is shown below the list as it is there. That
//! moves nothing: the pages stay where they are until a place is gone to.

use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use exposition_workspace::language::session::Place;
use exposition_workspace::lean::positions::{Lines, Position, Span};
use exposition_workspace::project;
use exposition_workspace::search::{self, Search, Wanted};
use exposition_workspace::tex::formula::Formula;
use exposition_workspace::tex::latex;
use floem::kurbo::Size;
use floem::prelude::*;
use floem::ui_events::keyboard::Modifiers;
use floem::views::PlaceholderTextClass;
use floem::{AnyView, ViewId};

use crate::finder::choice;
use crate::locating::Located;
use crate::over::{Over, sheet};
use crate::paper::BuildState;
use crate::reader::{Crop, Sight, is_same, piece};
use crate::shell::Shell;
use crate::source::SourceView;
use crate::sources::PARTING;
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, Rows, button, icon, maybe, press_button, quiet_scroll, spacer, text, with_live_tip};

const ROW: f64 = 44.0;
const HEADING: f64 = 28.0;
const SHOWN: f64 = 9.0;
/// The name of a group above its first row.
const GROUP: f64 = 26.0;
/// How much of the pages is shown of what is chosen, and in a low window.
const LOOK: f64 = 196.0;
const LOW_LOOK: f64 = 148.0;
const LOW: f64 = 700.0;
/// What the list leaves free of the window, with all that is not rows.
const AROUND: f64 = 58.0 + 43.0 + 14.0;
const SORTS: f64 = 35.0;
const FOOT: f64 = 38.0;
/// The most that is taken by a statement below or above the list.
const ALL_OF_IT: f64 = 120.0;
const ABOUT: f64 = 116.0;
const STATUS: f64 = 30.0;
/// How much of a long line is read, and how much of that before the name.
const EXCERPT: usize = 180;
const BEFORE: usize = 60;

/// What a line of the outline is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sort {
    Section,
    Statement,
    Definition,
    Equation,
    Proof,
    #[default]
    Other,
}

impl Sort {
    /// What an outline can be narrowed to.
    const ALL: [(Option<Self>, &'static str); 5] = [
        (None, "All"),
        (Some(Self::Statement), "Statements"),
        (Some(Self::Definition), "Definitions"),
        (Some(Self::Equation), "Equations"),
        (Some(Self::Proof), "Proofs"),
    ];
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Hit {
    /// Tells it from the others of its list.
    pub id: usize,
    pub sort: Sort,
    /// Where the key of its label is, if it is something with one.
    pub label: Option<Span>,
    /// It is where a name is defined, not where it is used.
    is_definition: bool,
    /// What it and those below it have in common.
    pub group: Option<Arc<str>>,
    pub place: Place,
    /// What is there, to be sure of it when it is gone to.
    found: String,
    /// The line it is in.
    excerpt: String,
    /// The file and the line, as they are shown.
    file: String,
    pub note: String,
    /// How far in it stands, in an outline.
    depth: usize,
    /// All of it, shown while it is chosen.
    pub whole: String,
}

impl Places {
    /// Everything in the list: what is there, and what is said of it.
    #[cfg(test)]
    pub fn told(&self) -> Vec<(String, String)> {
        self.all.with_untracked(|all| all.iter().map(|hit| (hit.excerpt.clone(), hit.note.clone())).collect())
    }
}

impl Hit {
    pub fn new(place: Place, text: &str, range: Range<usize>, file: String, note: impl Into<String>) -> Self {
        let start = text[..range.start].rfind('\n').map_or(0, |end| end + 1);
        let line = text[start..].lines().next().unwrap_or_default();
        let from = start + (line.len() - line.trim_start().len());
        // A paragraph can be one line.
        let from = from.max(text.ceil_char_boundary(range.start.saturating_sub(BEFORE).max(from)));
        let to = text.floor_char_boundary((from + EXCERPT).min(start + line.len())).max(from);
        let cut = |is_cut: bool| if is_cut { "…" } else { "" };
        let is_cut = from > start + (line.len() - line.trim_start().len());
        let excerpt = format!("{}{}{}", cut(is_cut), text[from..to].trim_end(), cut(to < start + line.len()));
        let file = format!("{file}:{}", place.span.start.line + 1);
        let found = text[range].to_owned();
        Self::plain(place, found, excerpt, file, note.into())
    }

    fn plain(place: Place, found: String, excerpt: String, file: String, note: String) -> Self {
        let (id, depth, sort) = (0, 0, Sort::Other);
        let (label, group, whole) = (None, None, String::new());
        Self { id, sort, label, is_definition: false, group, place, found, excerpt, file, note, depth, whole }
    }

    /// Say this instead of the line it is in.
    pub fn reading(self, excerpt: String) -> Self {
        Self { excerpt, ..self }
    }

    pub fn defining(self, is_definition: bool) -> Self {
        Self { is_definition, ..self }
    }

    /// Something that has a name, with what is to be read below it.
    pub fn named(place: Place, found: String, name: String, file: &str, note: String, whole: String) -> Self {
        let file = format!("{file}:{}", place.span.start.line + 1);
        Self { whole, ..Self::plain(place, found, name, file, note) }
    }

    /// A heading or a named result, with the key of its label.
    pub fn heading(place: Place, found: String, name: String, key: Option<String>, file: &str, depth: usize) -> Self {
        let file = format!("{file}:{}", place.span.start.line + 1);
        Self { depth, ..Self::plain(place, found, name, file, key.unwrap_or_default()) }
    }

    /// Whether it is in this file, and no further down than a line of it.
    pub fn is_above(&self, file: &Path, line: usize) -> bool {
        is_same(&self.place.file, file) && self.place.span.start.line as usize <= line
    }

    fn height(&self, purpose: Purpose) -> f64 {
        let row = if purpose == Purpose::Outline { HEADING } else { ROW };
        if self.group.is_some() { row + GROUP } else { row }
    }

    fn fits(&self, words: &[String]) -> bool {
        let (excerpt, file) = (self.excerpt.to_lowercase(), self.file.to_lowercase());
        let note = self.note.to_lowercase();
        words.iter().all(|word| excerpt.contains(word) || file.contains(word) || note.contains(word))
    }
}

/// What the list is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    /// Lines of the sources, which what is typed narrows down.
    Lines,
    Outline,
    /// What is typed is looked for in the project.
    Search,
    /// So is this, as a formula.
    Formula,
    /// What is typed is a line of the file in front.
    Number,
}

/// What a piece of a page was drawn for.
#[derive(Clone, Copy, PartialEq)]
struct Made {
    hit: usize,
    room: Size,
    device: f64,
}

/// Acts on the hit with this number.
type Choose = Rc<dyn Fn(&Rc<Shell>, usize)>;

pub struct Places {
    purpose: Purpose,
    title: String,
    query: RwSignal<String>,
    is_case_sensitive: RwSignal<bool>,
    all: RwSignal<Rc<Vec<Hit>>>,
    /// What an outline is narrowed to.
    sort: RwSignal<Option<Sort>>,
    results: Memo<Rc<Vec<Hit>>>,
    chosen: RwSignal<usize>,
    /// What there is to say besides.
    said: RwSignal<String>,
    /// Said when nothing fits a number.
    hint: Cell<&'static str>,
    /// Where the hits are on the pages, once that is known.
    located: RwSignal<Option<Rc<Located>>>,
    /// The hit whose place on the pages is shown, with that place.
    look: RwSignal<Option<(Made, Rc<Crop>)>>,
    /// Whether the pages are being looked through for them.
    is_locating: RwSignal<bool>,
    /// Whether the hits are still those of what was typed before.
    is_behind: RwSignal<bool>,
    /// The Enter key was pressed before there was an answer, with whether it is to
    /// lead to the page.
    wanted: RwSignal<Option<bool>>,
    /// Counts what was asked of the pages.
    turn: Cell<u64>,
    /// The Enter key goes to the page, since the list was asked for there.
    prefers_page: bool,
    /// How much of a page there is room for.
    room: RwSignal<Size>,
    /// What choosing does, unless it goes to the place.
    choose: Option<Choose>,
    /// They are in Lean, so nothing of them is on the pages.
    is_lean: bool,
    /// What one of them is chosen for: what that is, and what it says.
    about: Option<(String, String)>,
    scope: Scope,
}

/// The first hit that has all that was typed as it was typed. What only has the
/// words may come before it, such as 13.7 before 3.7.
fn best(hits: &[Hit], typed: &str) -> usize {
    let typed = typed.trim().to_lowercase();
    if typed.is_empty() {
        return 0;
    }
    let is_part = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let has = |text: &str| {
        let text = text.to_lowercase();
        text.match_indices(&typed).any(|(at, _)| {
            let after = &text[at + typed.len()..];
            let is_longer = after.strip_prefix('.').is_some_and(|rest| is_part(rest.chars().next()));
            !is_part(text[..at].chars().next_back()) && !is_part(after.chars().next()) && !is_longer
        })
    };
    hits.iter().position(|hit| has(&hit.excerpt) || has(&hit.note)).unwrap_or(0)
}

impl Places {
    fn new(scope: Scope, purpose: Purpose, title: String, hits: Rc<Vec<Hit>>, prefers_page: bool) -> Self {
        let all = scope.create_rw_signal(hits);
        let query = scope.create_rw_signal(String::new());
        let sort = scope.create_rw_signal(None);
        let results = scope.create_memo(move |_| {
            if matches!(purpose, Purpose::Search | Purpose::Formula) {
                return all.get();
            }
            let words: Vec<String> = query.get().to_lowercase().split_whitespace().map(str::to_owned).collect();
            let sort = sort.get();
            // A proof has no name of its own to be read among those that have.
            let is_of_it = |hit: &Hit| match sort {
                Some(sort) => hit.sort == sort,
                None => hit.sort != Sort::Proof || !words.is_empty(),
            };
            Rc::new(
                all.with(|all| all.iter().filter(|hit| is_of_it(hit) && hit.fits(&words)).cloned().collect::<Vec<_>>()),
            )
        });
        let chosen = scope.create_rw_signal(0);
        let wanted = scope.create_rw_signal(None);
        scope.create_effect(move |before: Option<()>| {
            query.track();
            sort.track();
            if before.is_some() {
                wanted.set(None);
                // What is searched for is not there yet.
                let is_search = matches!(purpose, Purpose::Search | Purpose::Formula);
                let at = |results: &Rc<Vec<Hit>>| if is_search { 0 } else { best(results, &query.get_untracked()) };
                chosen.set(results.with_untracked(at));
            }
        });
        Self {
            purpose,
            title,
            query,
            is_case_sensitive: scope.create_rw_signal(false),
            all,
            sort,
            results,
            chosen,
            said: scope.create_rw_signal(String::new()),
            hint: Cell::new(""),
            located: scope.create_rw_signal(None),
            look: scope.create_rw_signal(None),
            is_locating: scope.create_rw_signal(false),
            is_behind: scope.create_rw_signal(false),
            wanted,
            turn: Cell::new(0),
            prefers_page,
            room: scope.create_rw_signal(Size::new(WIDE - 2.0, LOOK)),
            choose: None,
            is_lean: false,
            about: None,
            scope,
        }
    }

    /// Whether its places are looked at on the pages.
    fn has_look(&self) -> bool {
        !self.is_lean && matches!(self.purpose, Purpose::Lines | Purpose::Outline | Purpose::Formula)
    }

    fn chosen_hit(&self) -> Option<Hit> {
        self.results.with(|results| results.get(self.chosen.get()).cloned())
    }

    /// Let go of all that is only for this list, once its views are gone.
    pub fn end(&self) {
        self.turn.set(self.turn.get() + 1);
        let scope = self.scope;
        Timer::after(PARTING, move || scope.dispose());
    }

    /// Find the hits on the pages, again when those are others, and have the one
    /// that is chosen drawn.
    fn look_at_pages(self: &Rc<Self>, shell: &Rc<Shell>) {
        let Some(reader) = shell.session.get_untracked().map(|session| session.viewer.reader.clone()) else { return };
        let (places, shell, shown) = (Rc::downgrade(self), Rc::downgrade(shell), reader.shown);
        let (all, located, look, is_locating) = (self.all, self.located, self.look, self.is_locating);
        self.scope.create_effect(move |_| {
            let hits = all.get();
            shown.track();
            located.set(None);
            look.set(None);
            if let Some(shell) = shell.upgrade() {
                let places = places.clone();
                let is_asked = shell.find_on_pages(&hits.clone(), move |found| {
                    let is_now =
                        |places: &Rc<Self>| places.all.try_get_untracked().is_some_and(|all| Rc::ptr_eq(&all, &hits));
                    if places.upgrade().is_some_and(|places| is_now(&places)) {
                        located.set(Some(found));
                        is_locating.set(false);
                    }
                });
                is_locating.set(is_asked);
            }
        });
        let places = Rc::downgrade(self);
        self.scope.create_effect(move |_| {
            let Some(places) = places.upgrade() else { return };
            let (hit, located, room) = (places.chosen_hit(), places.located.get(), places.room.get());
            let turn = places.turn.get() + 1;
            places.turn.set(turn);
            let span = hit.as_ref().zip(located.as_ref()).and_then(|(hit, located)| located.of(hit));
            let (Some(hit), Some(located), Some(span)) = (hit, located, span) else { return };
            let wanted = Made { hit: hit.id, room, device: reader.scale_of_screen() };
            if places.look.with_untracked(|look| look.as_ref().is_some_and(|(made, _)| *made == wanted)) {
                return;
            }
            let asked = Rc::downgrade(&places);
            reader.draw_piece(&located.shown, Sight::Passage(span), room, move |_, crop| {
                if let Some(places) = asked.upgrade().filter(|places| places.turn.get() == turn) {
                    places.look.set(Some((wanted, crop.clone())));
                }
            });
        });
    }
}

/// No more places than this are listed. Whoever finds as many looks for
/// something more particular.
const MOST: usize = 500;
/// How long typing rests before a project is read.
const TYPING: Duration = Duration::from_millis(120);

impl Shell {
    fn new_list(&self, purpose: Purpose, title: String, hits: Rc<Vec<Hit>>) -> Places {
        let is_in_source = self.source_with_keyboard().is_some();
        Places::new(self.scope.create_child(), purpose, title, hits, !is_in_source)
    }

    fn show_list(self: &Rc<Self>, places: Places) -> Rc<Places> {
        let places = Rc::new(places);
        if places.has_look() {
            places.look_at_pages(self);
        }
        let (waiting, shell) = (Rc::downgrade(&places), Rc::downgrade(self));
        places.scope.create_effect(move |_| {
            let (Some(places), Some(shell)) = (waiting.upgrade(), shell.upgrade()) else { return };
            if let Some(to_page) = places.wanted.get().filter(|to_page| places.is_ready(*to_page)) {
                places.wanted.set(None);
                Effect::untrack(|| places.choose(&shell, places.chosen.get(), to_page));
            }
        });
        self.show_over(Over::Places(places.clone()));
        places
    }

    /// Show places in the sources, with something to say of all of them.
    pub fn show_places(self: &Rc<Self>, title: String, hits: Rc<Vec<Hit>>, said: String) {
        let numbered = hits.iter().enumerate().map(|(id, hit)| Hit { id, ..hit.clone() });
        let places = self.show_list(self.new_list(Purpose::Lines, title, Rc::new(numbered.collect())));
        places.said.set(said);
    }

    /// Show places of which one is asked for.
    pub fn show_choices(
        self: &Rc<Self>,
        title: String,
        hits: Rc<Vec<Hit>>,
        choose: impl Fn(&Rc<Self>, usize) + 'static,
    ) {
        let numbered = hits.iter().enumerate().map(|(id, hit)| Hit { id, ..hit.clone() });
        let list = self.new_list(Purpose::Lines, title, Rc::new(numbered.collect()));
        self.show_list(Places { choose: Some(Rc::new(choose)), ..list });
    }

    /// Show what the paper consists of, with the place of the caret chosen.
    pub fn show_outline(self: &Rc<Self>, title: String, hits: Vec<Hit>, at: Option<usize>) {
        let list = self.new_list(Purpose::Outline, title, Rc::new(hits));
        let paper = self.session.get_untracked().map(|session| session.paper.path());
        if !paper.is_some_and(|paper| self.names_for(&paper).are_numbers_current()) {
            list.hint.set(" Numbers come back once the paper is typeset again.");
        }
        let at = list.results.with_untracked(|results| results.iter().position(|hit| Some(hit.id) == at));
        list.chosen.set(at.unwrap_or(0));
        self.show_list(list);
    }

    /// Show what a Lean file consists of, with the place of the caret chosen.
    pub fn show_lean_outline(self: &Rc<Self>, title: String, hits: Vec<Hit>, at: usize, said: &str) {
        let list = Places { is_lean: true, ..self.new_list(Purpose::Outline, title, Rc::new(hits)) };
        list.chosen.set(at);
        self.show_list(list).said.set(said.to_owned());
    }

    /// Show places in Lean files. `more` hears what is typed, and what it finds comes
    /// below what is there. `about` is what one of them is chosen for by `choose`.
    pub fn show_in_lean(
        self: &Rc<Self>,
        title: String,
        hits: Vec<Hit>,
        said: String,
        about: Option<(String, String)>,
        choose: Option<Choose>,
    ) -> LeanList {
        let numbered = hits.into_iter().enumerate().map(|(id, hit)| Hit { id, ..hit });
        let list = self.new_list(Purpose::Lines, title, Rc::new(numbered.collect()));
        let places = self.show_list(Places { is_lean: true, about, choose, ..list });
        places.said.set(said);
        LeanList { places: Rc::downgrade(&places), scope: places.scope, query: places.query }
    }

    /// Ask for a line of the source in front.
    pub fn ask_for_line(self: &Rc<Self>, source: &Rc<SourceView>) {
        let count = source.file.text().matches('\n').count() + 1;
        let title = format!("Go to line, 1 to {count}");
        let places = self.show_list(self.new_list(Purpose::Number, title, Rc::default()));
        let query = places.query;
        let said = places.said;
        places.scope.create_effect(move |_| {
            let typed = query.get();
            let is_line = typed.trim().is_empty() || line_number(&typed, count).is_some();
            said.set(if is_line { String::new() } else { format!("There are lines 1 to {count}.") });
        });
    }

    /// Look for text in every source and note of the project. Nothing is changed
    /// by it.
    pub fn search_project(self: &Rc<Self>, text: String) {
        let places = self.new_list(Purpose::Search, "Find in the project".into(), Rc::default());
        let paper = places.scope.create_rw_signal(Rc::default());
        self.search_with(places, text, paper);
    }

    /// Look for a formula in every source of the project, as it is written.
    pub fn search_formula(self: &Rc<Self>, formula: String) {
        let places = self.new_list(Purpose::Formula, "Find a formula, written in LaTeX".into(), Rc::default());
        let build = self.session.get_untracked().and_then(|session| session.paper.build.get_untracked());
        let typeset: Vec<PathBuf> =
            build.map(|build| build.sources.iter().map(|source| source.path.clone()).collect()).unwrap_or_default();
        // TexLab knows what was added since. Nobody waits for it to say so.
        let paper = places.scope.create_rw_signal(Rc::new(typeset.clone()));
        self.texlab.map(move |map| {
            let mut now = map.files.clone();
            now.extend(typeset.into_iter().filter(|path| !map.contains(path)));
            if paper.try_get_untracked().is_some_and(|known| *known != now) {
                paper.set(Rc::new(now));
            }
        });
        self.search_with(places, formula, paper);
    }

    /// Look for what is typed in a list, from now on. `paper` are the files of the
    /// paper in their order, as far as that is known.
    fn search_with(self: &Rc<Self>, places: Places, typed: String, paper: RwSignal<Rc<Vec<PathBuf>>>) {
        let Some(root) = self.sources.folder.get_untracked() else { return };
        let (scope, all, purpose) = (places.scope, places.all, places.purpose);
        let (chosen, is_behind) = (places.chosen, places.is_behind);
        let turn = Arc::new(AtomicU64::new(0));
        let (query, is_case_sensitive, said) = (places.query, places.is_case_sensitive, places.said);
        query.set(typed);
        let shell = Rc::downgrade(self);
        let over = self.over;
        scope.create_effect(move |_| {
            let (typed, paper) = (query.get(), paper.get());
            let sought = match purpose {
                Purpose::Formula => Formula::of(&typed).map(|formula| formula.map(Sought::Formula)),
                _ => {
                    let is_case_sensitive = is_case_sensitive.get();
                    let search = Search::of(&Wanted { text: typed, is_case_sensitive, ..Wanted::default() });
                    Ok(search.ok().flatten().map(Sought::Text))
                }
            };
            // Without the list, nobody waits for what is still being read.
            over.track();
            let mine = turn.fetch_add(1, Ordering::Relaxed) + 1;
            let is_open = over.with_untracked(|over| matches!(over, Some(Over::Places(open)) if open.query == query));
            let status = if sought.is_err() { "This formula is not complete yet." } else { "" };
            let sought = sought.ok().flatten().filter(|_| is_open);
            let (Some(sought), Some(shell)) = (sought, shell.upgrade()) else {
                said.set(status.into());
                is_behind.set(false);
                return all.set(Rc::default());
            };
            is_behind.set(true);
            let (root, turn) = (root.clone(), turn.clone());
            Timer::after(TYPING, move || {
                if turn.load(Ordering::Relaxed) != mine {
                    return;
                }
                let texts = Effect::untrack(|| shell.open_texts());
                let still = turn.clone();
                let found = shell.scope.create_sender(move |(hits, status): (Vec<Hit>, String)| {
                    if still.load(Ordering::Relaxed) == mine {
                        said.set(status);
                        // Who has gone down the list already stays where they are.
                        let at = chosen.get_untracked();
                        let before = all.with_untracked(|all| (at > 0).then(|| all.get(at).cloned()).flatten());
                        let again = before.and_then(|before| hits.iter().position(|hit| hit.place == before.place));
                        all.set(Rc::new(hits));
                        chosen.set(again.unwrap_or(0));
                        is_behind.set(false);
                    }
                });
                let paper = paper.to_vec();
                std::thread::spawn(move || {
                    // Also when it was given up, or what waits for it stays for good.
                    found(search_in(&root, &sought, &texts, &paper, || turn.load(Ordering::Relaxed) != mine));
                });
            });
        });
        self.show_list(places);
    }

    /// Every open file as it is on the screen.
    pub fn open_texts(&self) -> Vec<(PathBuf, String)> {
        let sources = self.sources.list.with(|all| all.iter().map(|one| one.file.clone()).collect::<Vec<_>>());
        let lean = self.lean.files.with(|all| all.iter().map(|one| one.file.clone()).collect::<Vec<_>>());
        sources.into_iter().chain(lean).map(|file| (file.path(), file.text())).collect()
    }
}

/// A list of places in Lean, for whoever adds to it.
#[derive(Clone)]
pub struct LeanList {
    places: Weak<Places>,
    pub scope: Scope,
    pub query: RwSignal<String>,
}

impl LeanList {
    /// Whether it is still there.
    pub fn is_open(&self) -> bool {
        self.places.upgrade().is_some_and(|places| places.all.try_get_untracked().is_some())
    }

    /// Add places below those that are there, without the ones that are there already.
    pub fn add(&self, found: Vec<Hit>, said: String) {
        let Some(places) = self.places.upgrade().filter(|_| self.is_open()) else { return };
        places.said.set(said);
        places.all.update(|all| {
            let known: HashSet<Place> = all.iter().map(|hit| hit.place.clone()).collect();
            let first = all.len();
            let new = found.into_iter().filter(|hit| !known.contains(&hit.place)).enumerate();
            let new: Vec<Hit> = new.map(|(at, hit)| Hit { id: first + at, ..hit }).collect();
            if !new.is_empty() {
                *all = Rc::new(all.iter().cloned().chain(new).collect());
            }
        });
    }
}

/// What is looked for in the project.
enum Sought {
    Text(Search),
    Formula(Formula),
}

impl Sought {
    /// Where it is in a text, and whether that is all of a formula. No more than
    /// one place too many.
    fn find_in(&self, text: &str) -> Vec<(Range<usize>, bool)> {
        match self {
            Self::Text(search) => search.matches(text).take(MOST + 1).map(|range| (range, true)).collect(),
            Self::Formula(formula) => formula.find_in(text).into_iter().map(|one| (one.range, one.is_whole)).collect(),
        }
    }
}

const WHOLE: &str = "The whole formula";
const INSIDE: &str = "Inside a larger formula";
const OUTSIDE: &str = "Outside of this paper";

fn search_in(
    root: &Path,
    sought: &Sought,
    texts: &[(PathBuf, String)],
    paper: &[PathBuf],
    give_up: impl Fn() -> bool,
) -> (Vec<Hit>, String) {
    let is_formula = matches!(sought, Sought::Formula(_));
    let (mut hits, mut files, mut is_cut) = (Vec::new(), 0, false);
    let open = |path: &Path| texts.iter().find(|(open, _)| is_same(open, path)).map(|(_, text)| text.clone());
    let extent = search::each_text(root, open, give_up, |path, text| {
        if is_formula && !latex::is_document(path) {
            return true;
        }
        let matches = sought.find_in(text);
        if matches.is_empty() {
            return true;
        }
        files += 1;
        let (name, lines) = (project::relative(root, path), Lines::of(text));
        let order = paper.iter().position(|known| is_same(known, path));
        let is_outside = is_formula && !paper.is_empty() && order.is_none();
        for (range, is_whole) in matches {
            // Those that are the whole formula come first, wherever they are.
            if hits.iter().filter(|((_, is_part, _), _): &&((bool, bool, _), Hit)| *is_part != is_whole).count() == MOST
            {
                is_cut = true;
                if !is_formula {
                    return false;
                }
                continue;
            }
            let span = Span { start: lines.position(range.start), end: lines.position(range.end) };
            let hit = Hit::new(Place { file: path.to_path_buf(), span }, text, range, name.clone(), "");
            hits.push(((is_outside, !is_whole, order), hit));
        }
        true
    });
    if is_formula {
        hits.sort_by_key(|(key, _)| *key);
        is_cut |= hits.len() > MOST;
        hits.truncate(MOST);
    }
    let mut last = "";
    let numbered = hits.into_iter().enumerate().map(|(id, ((is_outside, is_part, _), hit))| {
        let name = if is_outside {
            OUTSIDE
        } else if is_part {
            INSIDE
        } else {
            WHOLE
        };
        let is_first = is_formula && std::mem::replace(&mut last, name) != name;
        Hit { id, group: is_first.then(|| name.into()), ..hit }
    });
    let hits: Vec<Hit> = numbered.collect();
    let mut status = match (hits.len(), files) {
        (0, _) if is_formula => "No formula is written like this.".to_owned(),
        (0, _) => "Nothing found.".to_owned(),
        (_, _) if is_cut => format!("The first {MOST} places. There are more."),
        (_, 1) => "In 1 file.".to_owned(),
        (_, files) => format!("In {files} files."),
    };
    if extent.skipped > 0 {
        status.push_str(&format!(
            " {} could not be read.",
            if extent.skipped == 1 { "1 file".into() } else { format!("{} files", extent.skipped) }
        ));
    }
    (hits, status)
}

fn line_number(typed: &str, count: usize) -> Option<usize> {
    typed.trim().parse().ok().filter(|line| (1..=count).contains(line))
}

impl Places {
    /// Act on a key. `is_on_button` when a button below the list has the keyboard.
    pub fn key(self: &Rc<Self>, shell: &Rc<Shell>, key: NamedKey, modifiers: Modifiers, is_on_button: bool) -> bool {
        let last = self.results.with_untracked(|results| results.len().saturating_sub(1));
        let at = self.chosen.get_untracked();
        if key != NamedKey::Enter {
            self.wanted.set(None);
        }
        match key {
            NamedKey::Enter if is_on_button => return false,
            NamedKey::Enter if self.purpose == Purpose::Number => self.go_to_number(shell),
            NamedKey::Enter if modifiers == Modifiers::CONTROL => self.want(shell, !self.prefers_page),
            NamedKey::F12 if modifiers == Modifiers::SHIFT => self.find_references(shell),
            NamedKey::ArrowDown => self.chosen.set(if at >= last { 0 } else { at + 1 }),
            NamedKey::ArrowUp => self.chosen.set(if at == 0 { last } else { at - 1 }),
            NamedKey::PageDown => self.chosen.set((at + 8).min(last)),
            NamedKey::PageUp => self.chosen.set(at.saturating_sub(8)),
            NamedKey::Enter => self.want(shell, self.prefers_page),
            _ => return false,
        }
        true
    }

    fn go_to_number(&self, shell: &Rc<Shell>) {
        let Some(source) = Effect::untrack(|| shell.front_source()) else { return };
        let text = source.file.text();
        let count = text.matches('\n').count() + 1;
        let Some(line) = line_number(&self.query.get_untracked(), count) else { return };
        shell.close_over();
        let start = Position { line: line as u32 - 1, character: 0 };
        let lines = Lines::of(&text);
        let from = lines.offset(start);
        let end = lines.position(from + text[from..].lines().next().unwrap_or_default().len());
        shell.go_to(&Place { file: source.file.path(), span: Span { start, end } });
    }

    /// Whether it is known what the Enter key leads to.
    fn is_ready(&self, to_page: bool) -> bool {
        let is_located = !self.is_locating.get();
        !self.is_behind.get() && (is_located || !to_page || self.choose.is_some())
    }

    /// Go to the hit that is chosen, once it is one of what was typed and its place
    /// is known.
    fn want(&self, shell: &Rc<Shell>, to_page: bool) {
        if Effect::untrack(|| self.is_ready(to_page)) {
            self.choose(shell, self.chosen.get_untracked(), to_page);
        } else {
            self.wanted.set(Some(to_page));
        }
    }

    /// Go to a hit: to its page if that is asked for and known, or to its source.
    fn choose(&self, shell: &Rc<Shell>, at: usize, to_page: bool) {
        let Some(hit) = self.results.with_untracked(|results| results.get(at).cloned()) else { return };
        let located = self.located.get_untracked();
        shell.close_over();
        if let Some(choose) = &self.choose {
            return choose(shell, hit.id);
        }
        // The file may have been written since the list was made.
        let open = Effect::untrack(|| shell.open_texts());
        let open = open.into_iter().find(|(path, _)| is_same(path, &hit.place.file)).map(|(_, text)| text);
        let text = open.or_else(|| Some(exposition_workspace::files::load(&hit.place.file).ok()?.text));
        let is_there = |text: &&String| text.get(Lines::of(text).range(hit.place.span)) == Some(&hit.found);
        let Some(text) = text.as_ref().filter(is_there) else {
            return shell.say(format!("{} has changed since. Look again to find it.", hit.file));
        };
        let located = located.filter(|located| to_page && located.is_true_of(&hit, text));
        let is_shown = located.as_ref().is_some_and(|located| shell.shows_pages(&located.shown));
        match located.and_then(|located| located.of(&hit)).filter(|_| is_shown) {
            Some(span) => shell.show_on_pages(span),
            None => shell.go_to(&hit.place),
        }
    }

    /// Look for what was typed as text instead of as a formula, or the other way.
    pub fn look_for(&self, shell: &Rc<Shell>, as_formula: bool) {
        let typed = self.query.get_untracked();
        match self.purpose {
            Purpose::Search if as_formula => shell.search_formula(typed),
            Purpose::Formula if !as_formula => shell.search_project(typed),
            _ => {}
        }
    }

    /// Look for what refers to the thing that is chosen.
    fn find_references(&self, shell: &Rc<Shell>) {
        let hit = Effect::untrack(|| self.chosen_hit()).filter(|hit| hit.label.is_some());
        let (Some(hit), Some(session)) = (hit, shell.session.get_untracked()) else { return };
        shell.close_over();
        match shell.label_of(&hit) {
            Some(label) => shell.look_up(&session, label),
            None => shell.say(format!("{} has changed since. Look again to find it.", hit.file)),
        }
    }
}

const WIDE: f64 = 680.0;

pub fn view(shell: &Rc<Shell>, places: &Rc<Places>) -> impl IntoView + use<> {
    let purpose = places.purpose;
    let input = TextInput::new_rw(places.query);
    let id: ViewId = input.id();
    Timer::next_frame(move || id.request_focus());
    let input = input.placeholder(places.title.clone()).accessible_label(places.title.clone()).style(move |s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .height(30.0)
            .items_center()
            .font_size(if purpose == Purpose::Formula { 13.0 } else { 14.0 })
            .apply_if(purpose == Purpose::Formula, |s| s.font_family(theme::MONO.to_owned()))
            .color(theme::text())
            .keyboard_navigable()
            .class(PlaceholderTextClass, |s| s.color(theme::muted()))
    });
    let (results, chosen, said) = (places.results, places.chosen, places.said);
    let has_pages = places.has_look()
        && shell.session.with_untracked(|session| {
            session.as_ref().is_some_and(|session| session.viewer.reader.shown.with_untracked(Option::is_some))
        });
    let has_foot = places.has_look() && places.choose.is_none();
    let has_sorts = purpose == Purpose::Outline && !places.is_lean;
    let window = shell.lean.window;
    let look = move || if window.get().height < LOW { LOW_LOOK } else { LOOK };
    let (is_lean, has_about) = (places.is_lean && purpose == Purpose::Lines, places.about.is_some());
    // The list gives way to what is shown of the pages, down to a few rows.
    let most = move || {
        let whole = if purpose == Purpose::Outline { (SHOWN * ROW / HEADING).floor() * HEADING } else { SHOWN * ROW };
        if !has_foot && !has_pages && !is_lean {
            return whole;
        }
        let taken = AROUND
            + if has_foot { FOOT } else { 0.0 }
            + if is_lean { ALL_OF_IT } else { 0.0 }
            + if has_about { ABOUT } else { 0.0 }
            + if has_pages { look() } else { 0.0 }
            + if has_sorts { SORTS } else { 0.0 }
            + if said.with(String::is_empty) { 0.0 } else { STATUS };
        whole.min(window.get().height - taken - 24.0).max(3.0 * ROW)
    };
    let count = text(move || match results.with(|results| results.iter().filter(|hit| !hit.is_definition).count()) {
        0 => String::new(),
        count => count.to_string(),
    })
    .style(|s| s.color(theme::subtle()).font_size(12.0).flex_shrink(0.0));
    let case = (purpose == Purpose::Search).then(|| choice("Aa", "Match case", places.is_case_sensitive));
    let kind = matches!(purpose, Purpose::Search | Purpose::Formula).then(|| {
        let (is_formula, shell, places) = (RwSignal::new(purpose == Purpose::Formula), shell.clone(), places.clone());
        Effect::new(move |before: Option<()>| {
            let is_formula = is_formula.get();
            if before.is_some() {
                Effect::untrack(|| places.look_for(&shell, is_formula));
            }
        });
        choice("$x$", "Find a formula (Ctrl+Shift+M)", is_formula)
    });
    let field = Stack::horizontal()
        .children((icon(icon::SEARCH, 15.0, theme::subtle), input, count))
        .children(maybe(case).into_iter().chain(maybe(kind)).collect::<Vec<_>>())
        .style(|s| s.width_full().gap(9.0).padding_horiz(13.0).padding_vert(6.0).items_center());
    let rows = {
        let (places, shell) = (places.clone(), shell.clone());
        VirtualStack::with_view(
            move || Rows(results.get()).enumerate(),
            move |(index, hit)| row(&shell, &places, index, &hit),
        )
        .item_size_fn(move |(_, hit)| hit.height(purpose))
        .scroll_to_item(move || Some(chosen.get()))
        .style(|s| s.width_full())
    };
    let list = quiet_scroll(Scroll::new(rows)).style(move |s| {
        let all: f64 = results.with(|results| results.iter().map(|hit| hit.height(purpose)).sum());
        s.width_full().height(all.min(most()))
    });
    let (hint, typed) = (places.hint.get(), places.query);
    let nothing = text(move || {
        let is_empty = results.with(|results| results.is_empty());
        match (said.get(), purpose) {
            (_, Purpose::Lines | Purpose::Outline) if is_empty => {
                let has_number = typed.with(|typed| typed.contains(|c: char| c.is_ascii_digit()));
                format!("Nothing here fits that.{}", if has_number { hint } else { "" })
            }
            (said, _) if !said.is_empty() => said,
            _ => String::new(),
        }
    });
    let nothing = nothing.style(move |s| {
        let s =
            s.color(theme::muted()).font_size(12.5).padding_horiz(9.0).padding_vert(6.0).text_wrap().max_width_full();
        let is_quiet = said.with(String::is_empty)
            && (matches!(purpose, Purpose::Search | Purpose::Formula | Purpose::Number)
                || !results.with(|results| results.is_empty()));
        s.apply_if(is_quiet, |s| s.hide())
    });
    let rule = Empty::new().style(|s| s.width_full().height(1.0).background(theme::border_subtle()));
    let is_bare = move || said.with(String::is_empty) && results.with(|results| results.is_empty());
    let hides = move || matches!(purpose, Purpose::Search | Purpose::Formula | Purpose::Number) && is_bare();
    let body = Stack::vertical()
        .children((list, nothing))
        .style(move |s| s.width_full().padding(5.0).apply_if(hides(), |s| s.hide()));
    let width = match purpose {
        Purpose::Number => 300.0,
        Purpose::Outline => 600.0,
        _ => WIDE,
    };
    let mut stops = vec![id];
    let is_typst = shell.session().is_some_and(|session| session.paper.is_typst);
    let sorts = has_sorts.then(|| sorts(places, is_typst, &mut stops));
    let pages = has_pages.then(|| {
        let room = places.room;
        Effect::new(move |_| room.set(Size::new(width - 2.0, look() - 1.0)));
        on_pages(places, look)
    });
    // Of nothing there is nothing to show.
    let is_empty = Memo::new(move |_| results.with(|results| results.is_empty()));
    let pages = pages.map(|pages| pages.style(move |s| s.apply_if(is_empty.get(), |s| s.hide())));
    let foot = has_foot.then(|| foot(shell, places, &mut stops));
    let foot = foot.map(|foot| foot.style(move |s| s.apply_if(is_empty.get(), |s| s.hide())));
    shell.stops_over.replace(stops);
    let mut parts = vec![field.into_any()];
    parts.extend(maybe(sorts));
    parts.extend(places.about.as_ref().map(|(name, text)| about(name, text).into_any()));
    parts.push(rule.style(move |s| s.apply_if(hides(), |s| s.hide())).into_any());
    parts.push(body.into_any());
    parts.extend(is_lean.then(|| whole(places).into_any()));
    parts.extend(maybe(pages));
    parts.extend(maybe(foot));
    sheet(parts, width)
}

/// What one of the places is chosen for.
fn about(name: &str, said: &str) -> impl IntoView + use<> {
    let name = Label::new(name.to_owned()).style(|s| s.width_full().text_ellipsis().semibold().font_size(12.5));
    let said = Label::new(said.to_owned())
        .style(|s| s.width_full().text_wrap().font_family(theme::MONO.to_owned()).font_size(12.0).line_height(1.5));
    let said = quiet_scroll(Scroll::new(said)).style(|s| s.width_full().max_height(ABOUT - 40.0));
    Stack::vertical().children((name, said)).style(|s| {
        s.width_full()
            .gap(4.0)
            .padding_horiz(14.0)
            .padding_vert(8.0)
            .border_top(1.0)
            .border_color(theme::border_subtle())
            .background(theme::sunken())
    })
}

/// All of what is chosen, which a row has no room for.
fn whole(places: &Rc<Places>) -> impl IntoView + use<> {
    let places = places.clone();
    let shown = Memo::new(move |_| places.chosen_hit().map(|hit| hit.whole).unwrap_or_default());
    let label = text(move || shown.get())
        .style(|s| s.width_full().text_wrap().font_family(theme::MONO.to_owned()).font_size(12.5).line_height(1.5));
    quiet_scroll(Scroll::new(label.style(|s| s.padding_horiz(14.0).padding_vert(9.0)))).style(move |s| {
        s.width_full()
            .max_height(ALL_OF_IT)
            .border_top(1.0)
            .border_color(theme::border_subtle())
            .apply_if(shown.with(String::is_empty), |s| s.hide())
    })
}

/// What an outline can be narrowed to. In Typst nothing tells a proof from the rest.
fn sorts(places: &Rc<Places>, is_typst: bool, stops: &mut Vec<ViewId>) -> impl IntoView + use<> {
    let sort = places.sort;
    let mut choices = Vec::new();
    for (wanted, name) in Sort::ALL.into_iter().filter(|(sort, _)| !is_typst || *sort != Some(Sort::Proof)) {
        let is_on = move || sort.get() == wanted;
        let choice = press_button()
            .children(Label::new(name))
            .on_click(move |_| sort.set(wanted))
            .semantics(move |node| node.set_label(format!("{name}{}", if is_on() { ", chosen" } else { "" })))
            .style(move |s| {
                let s =
                    s.height(24.0).padding_horiz(8.0).items_center().border_radius(6.0).font_size(12.0).focus_ring();
                match is_on() {
                    true => s.background(theme::accent_subtle()).color(theme::accent_text()),
                    false => s.color(theme::muted()).hover(|s| s.background(theme::hover())),
                }
            });
        stops.push(choice.id());
        choices.push(choice.into_any());
    }
    Stack::horizontal()
        .children(choices)
        .style(|s| s.width_full().height(SORTS).gap(3.0).padding_horiz(9.0).padding_bottom(5.0).items_center())
}

/// The place of what is chosen as it is on the pages.
fn on_pages<F: Fn() -> f64 + Copy + 'static>(places: &Rc<Places>, height: F) -> impl IntoView + use<F> {
    let (look, located) = (places.look, places.located);
    let of_drawn = places.clone();
    let drawn = Memo::new(move |_| {
        let id = of_drawn.chosen_hit().map(|hit| hit.id);
        // The one for another size stays until its successor is there.
        look.with(|look| look.as_ref().filter(|(made, _)| Some(made.hit) == id).map(|(made, _)| *made))
    });
    let is_nowhere = {
        let places = places.clone();
        Memo::new(move |_| {
            let hit = places.chosen_hit();
            hit.is_none_or(|hit| {
                located.with(|located| located.as_ref().is_some_and(|located| located.of(&hit).is_none()))
            })
        })
    };
    Stack::new()
        .children(move || {
            if is_nowhere.get() {
                let note = Label::new("This is not on the pages as they are now.");
                return vec![note.style(|s| s.color(theme::muted()).font_size(12.5)).into_any()];
            }
            let crop = drawn.get().and_then(|_| look.get_untracked());
            maybe(crop.map(|(made, crop)| {
                let page = crop.frame.page + 1;
                // It may be higher than there is room for now.
                let piece = piece(crop, made.device, 0.0).into_view().style(|s| s.max_height_full());
                piece.accessible_label(format!("Page {page}, where this is"))
            }))
        })
        .style(move |s| {
            let s =
                s.width_full().height(height()).justify_center().border_top(1.0).border_color(theme::border_subtle());
            let s = s.flex_shrink(0.0);
            if is_nowhere.get() { s.items_center() } else { s.items_start().background(Color::WHITE) }
        })
}

/// Where what is chosen is, and the ways there.
fn foot(shell: &Rc<Shell>, places: &Rc<Places>, stops: &mut Vec<ViewId>) -> impl IntoView + use<> {
    let located = places.located;
    let page_of = move |places: &Places| {
        let hit = places.chosen_hit()?;
        located.with(|located| located.as_ref()?.of(&hit)).map(|span| span.start.page + 1)
    };
    let (told, on_page, with_label) = (places.clone(), places.clone(), places.clone());
    let page = Memo::new(move |_| page_of(&on_page));
    let has_label = Memo::new(move |_| with_label.chosen_hit().is_some_and(|hit| hit.label.is_some()));
    let is_any = Memo::new(move |_| told.chosen_hit().is_some());
    let paper = shell.session.with_untracked(|session| session.as_ref().map(|session| session.paper.clone()));
    let of_older = places.clone();
    let is_older = Memo::new(move |_| {
        let is_behind = paper
            .as_ref()
            .is_some_and(|paper| paper.outdated.get() || matches!(paper.build_state.get(), BuildState::Failed(_)));
        let hit = of_older.chosen_hit();
        is_behind || hit.is_some_and(|hit| located.with(|all| all.as_ref().is_some_and(|all| all.is_older_than(&hit))))
    });
    let place = text(move || match (page.get(), is_any.get()) {
        (Some(page), _) if is_older.get() => format!("Page {page}, typeset before the last changes"),
        (Some(page), _) => format!("Page {page}"),
        (None, true) if located.with(Option::is_some) => "In the source only".into(),
        _ => String::new(),
    })
    .style(|s| s.color(theme::muted()).font_size(12.0).padding_left(4.0));
    let mut way = |label: &'static str, keys: &str, is_shown: Memo<bool>, act: Rc<dyn Fn()>| {
        let tip = format!("{label} ({keys})");
        let button = button(None, move || label.into(), Emphasis::Quiet, || true, move || act()).into_view();
        stops.push(button.id());
        with_live_tip(button, move || tip.clone()).style(move |s| s.apply_if(!is_shown.get(), |s| s.hide()))
    };
    let go = |to_page: bool| -> Rc<dyn Fn()> {
        let (shell, places) = (shell.clone(), places.clone());
        Rc::new(move || places.choose(&shell, places.chosen.get_untracked(), to_page))
    };
    let refer: Rc<dyn Fn()> = {
        let (shell, places) = (shell.clone(), places.clone());
        Rc::new(move || places.find_references(&shell))
    };
    let first = |is_first: bool| if is_first { "Enter" } else { "Ctrl+Enter" };
    let is_on_page = Memo::new(move |_| page.get().is_some());
    let ways = (
        way("Find references", "Shift+F12", has_label, refer),
        way("Open source", first(!places.prefers_page), is_any, go(false)),
        way("Go to page", first(places.prefers_page), is_on_page, go(true)),
    );
    Stack::horizontal().children((place, spacer())).children(ways).style(|s| {
        s.width_full()
            .height(FOOT)
            .flex_shrink(0.0)
            .gap(4.0)
            .padding_horiz(8.0)
            .items_center()
            .border_top(1.0)
            .border_color(theme::border_subtle())
    })
}

/// The number of the page a hit is on, once that is known.
fn page_of(places: &Rc<Places>, hit: &Hit) -> impl IntoView + use<> {
    let (located, hit) = (places.located, hit.clone());
    text(move || {
        let page = located.with(|located| located.as_ref()?.of(&hit)).map(|span| span.start.page + 1);
        page.map_or_else(String::new, |page| format!("Page {page}"))
    })
    .style(|s| s.color(theme::subtle()).font_size(11.5).flex_shrink(0.0))
}

/// A row with the name of its group above it.
fn grouped(name: &str, row: AnyView) -> AnyView {
    let name = Label::new(name.to_owned()).style(|s| {
        s.height(GROUP)
            .items_center()
            .padding_horiz(9.0)
            .padding_top(4.0)
            .color(theme::muted())
            .font_size(12.0)
            .semibold()
    });
    Stack::vertical().children((name, row)).style(|s| s.width_full()).into_any()
}

fn row(shell: &Rc<Shell>, places: &Rc<Places>, index: usize, hit: &Hit) -> AnyView {
    let chosen = places.chosen;
    let (shell, places) = (shell.clone(), places.clone());
    if places.purpose == Purpose::Outline {
        return heading(&shell, &places, index, hit).into_any();
    }
    let page = page_of(&places, hit);
    let excerpt = Label::new(hit.excerpt.clone())
        .style(|s| s.width_full().min_width(0.0).text_ellipsis().font_family(theme::MONO.to_owned()).font_size(12.5));
    let below = Stack::horizontal()
        .children((
            Label::new(hit.file.clone()).style(|s| s.color(theme::subtle()).min_width(0.0).text_ellipsis()),
            Label::new(hit.note.clone()).style(|s| s.color(theme::accent_text()).flex_shrink(0.0)),
            spacer(),
            page,
        ))
        .style(|s| s.width_full().gap(12.0).font_size(11.5));
    let row = Stack::vertical()
        .children((excerpt, below))
        .on_event_stop(listener::Click, move |_, _| places.choose(&shell, index, places.prefers_page))
        .accessible_label(format!("{} {} {}", hit.excerpt, hit.file, hit.note))
        .style(move |s| {
            s.width_full()
                .height(ROW)
                .gap(3.0)
                .padding_horiz(9.0)
                .justify_center()
                .border_radius(7.0)
                .apply_if(chosen.get() == index, |s| s.background(theme::active()))
                .hover(|s| s.background(theme::hover()))
        })
        .into_any();
    match &hit.group {
        Some(name) => grouped(name, row),
        None => row,
    }
}

/// A line of the outline.
fn heading(shell: &Rc<Shell>, places: &Rc<Places>, index: usize, hit: &Hit) -> impl IntoView + use<> {
    let (shell, places, chosen, depth) = (shell.clone(), places.clone(), places.chosen, hit.depth);
    let (page, is_words) = (page_of(&places, hit), hit.sort == Sort::Proof);
    Stack::horizontal()
        .children((
            Label::new(hit.excerpt.clone()).style(move |s| {
                let s = s.min_width(0.0).text_ellipsis().font_size(13.0);
                if depth == 0 { s.semibold() } else { s }
            }),
            Label::new(hit.note.clone()).style(move |s| {
                let s = s.color(theme::muted()).font_size(11.5).min_width(0.0).text_ellipsis();
                if is_words { s } else { s.font_family(theme::MONO.to_owned()) }
            }),
            spacer(),
            Label::new(hit.file.clone())
                .style(|s| s.color(theme::subtle()).font_size(11.5).flex_shrink(0.0).max_width(230.0).text_ellipsis()),
            page.style(|s| s.min_width(52.0).justify_end()),
        ))
        .on_event_stop(listener::Click, move |_, _| places.choose(&shell, index, places.prefers_page))
        .accessible_label(format!("{} {} {}", hit.excerpt, hit.note, hit.file))
        .style(move |s| {
            s.width_full()
                .height(HEADING)
                .gap(10.0)
                .padding_right(9.0)
                .padding_left(9.0 + 16.0 * depth as f64)
                .items_center()
                .border_radius(7.0)
                .apply_if(chosen.get() == index, |s| s.background(theme::active()))
                .hover(|s| s.background(theme::hover()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_is_the_line_and_of_a_long_one_the_part_around_the_name() {
        let text = format!("First.\n  See \\ref{{a}} here.\n{} \\ref{{b}} {}\n", "é".repeat(300), "x".repeat(300));
        let hit = |name: &str| {
            let start = text.find(name).unwrap() + "\\ref{".len();
            let line = text[..start].matches('\n').count() as u32;
            let span = Span { start: Position { line, character: 0 }, end: Position { line, character: 1 } };
            Hit::new(Place { file: "a.tex".into(), span }, &text, start..start + 1, "a.tex".into(), "")
        };
        let short = hit("\\ref{a}");
        assert_eq!(
            (short.excerpt.as_str(), short.file.as_str(), short.found.as_str()),
            ("See \\ref{a} here.", "a.tex:2", "a")
        );
        let long = hit("\\ref{b}").excerpt;
        assert!(long.starts_with('…') && long.ends_with('…') && long.contains("\\ref{b}"), "{long}");
        assert!(long.len() < EXCERPT + 10);
    }

    #[test]
    fn a_project_is_searched_as_it_is_on_the_screen_and_only_so_far() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.tex"), "old\n").unwrap();
        std::fs::write(folder.path().join("b.tex"), "new\n".repeat(600)).unwrap();
        let wanted = |text: &str| Search::of(&Wanted { text: text.into(), ..Wanted::default() }).unwrap().unwrap();
        let wanted = |text: &str| Sought::Text(wanted(text));
        let texts = [(folder.path().join("A.tex"), "one\r\n𝔽 new\r\n".to_owned())];
        let (hits, status) = search_in(folder.path(), &wanted("NEW"), &texts, &[], || false);
        assert_eq!((hits.len(), status.as_str()), (MOST, "The first 500 places. There are more."));
        assert_eq!((hits[0].file.as_str(), hits[0].excerpt.as_str()), ("a.tex:2", "𝔽 new"));
        assert_eq!(hits[0].place.span.start, Position { line: 1, character: 3 });
        let (hits, status) = search_in(folder.path(), &wanted("old"), &texts, &[], || false);
        assert_eq!((hits.len(), status.as_str()), (0, "Nothing found."));
    }

    #[test]
    fn a_number_is_found_as_it_was_typed() {
        let hit = |name: &str, key: &str| {
            let start = Position { line: 0, character: 0 };
            let place = Place { file: "a.tex".into(), span: Span { start, end: start } };
            Hit::heading(place, String::new(), name.into(), Some(key.into()), "a.tex", 0)
        };
        let hits = [
            hit("Theorem 13.7", "thm:a"),
            hit("Theorem 3.7.1", "thm:b"),
            hit("Theorem 3.7 (Gaussian integral)", "thm:gauss"),
            hit("Equation (124)", "eq:a"),
            hit("Equation (24)", "eq:half"),
        ];
        assert_eq!((best(&hits, "theorem 3.7"), best(&hits, " 3.7 "), best(&hits, "(24)")), (2, 2, 4));
        assert_eq!((best(&hits, "thm:gauss"), best(&hits, "gaussian integral")), (2, 2));
        assert_eq!((best(&hits, ""), best(&hits, "nothing")), (0, 0));
    }

    #[test]
    fn formulas_are_grouped_and_in_the_order_of_the_paper() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| std::fs::write(folder.path().join(name), text).unwrap();
        write("a.tex", "$x+1$ $x$\n");
        write("b.tex", "$x$ $x$\n");
        write("c.tex", "$x$\n");
        write("notes.txt", "$x$\n");
        let sought = Sought::Formula(Formula::of("x").unwrap().unwrap());
        let find = |paper: &[&str]| {
            let paper: Vec<PathBuf> = paper.iter().map(|name| folder.path().join(name)).collect();
            let (hits, _) = search_in(folder.path(), &sought, &[], &paper, || false);
            hits.into_iter()
                .map(|hit| (hit.group.as_deref().unwrap_or_default().to_owned(), hit.file))
                .collect::<Vec<_>>()
        };
        let of =
            |all: &[(&str, &str)]| all.iter().map(|(a, b)| ((*a).to_owned(), format!("{b}.tex:1"))).collect::<Vec<_>>();
        assert_eq!(find(&["b.tex", "a.tex"]), of(&[(WHOLE, "b"), ("", "b"), ("", "a"), (INSIDE, "a"), (OUTSIDE, "c")]));
        assert_eq!(find(&[]), of(&[(WHOLE, "a"), ("", "b"), ("", "b"), ("", "c"), (INSIDE, "a")]));
    }

    #[test]
    fn a_line_is_one_of_the_file() {
        assert_eq!((line_number(" 3 ", 3), line_number("4", 3), line_number("0", 3)), (Some(3), None, None));
        assert_eq!((line_number("-1", 3), line_number("x", 3)), (None, None));
    }
}
