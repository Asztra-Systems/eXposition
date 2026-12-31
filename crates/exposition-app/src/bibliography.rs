//! Finding a paper to cite, and adding one to the bibliography.
//!
//! What a public register says about a paper is a proposal. The researcher sees the
//! entry as it will be written, changes it, and says where it goes. An entry and its
//! citation are two edits in two files, and each can be undone by itself.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use exposition_workspace::arrange::Project;
use exposition_workspace::project::Kind;
use exposition_workspace::research::bib::{Bib, Trouble};
use exposition_workspace::research::entry::{self, Draft};
use exposition_workspace::research::fetch::{Fault, Registers};
use exposition_workspace::research::identifier::{Arxiv, Identifier};
use exposition_workspace::research::placing::{self, Placing};
use exposition_workspace::research::records::{Provider, Record};
use exposition_workspace::research::shelf::{self, Likeness, Shelf};
use floem::prelude::*;
use floem::ui_events::keyboard::Modifiers;
use floem::views::PlaceholderTextClass;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{Document as _, SimpleStyling, WrapMethod};
use floem::views::editor::text_document::TextDocument;
use floem::{AnyView, ViewId};

use crate::citing::Entry;
use crate::over::{Over, sheet, stop_button};
use crate::shell::Shell;
use crate::source::SourceView;
use crate::sources::PARTING;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, Rows, begin_behind, icon, keep_caret, quiet_scroll, segment, segment_row, spacer, text,
};

const WIDE: f64 = 680.0;
const ROW: f64 = 44.0;
/// So many rows are seen at once.
const SHOWN: f64 = 9.0;
/// No list is read further than this.
const MOST: usize = 500;
const FORM: f64 = 600.0;
/// The room for the entry, which most fit in.
const TEXT: f64 = 236.0;

/// Where a citation is wanted: in a source, at a caret, as the text was then.
#[derive(Clone)]
struct Spot {
    source: Rc<SourceView>,
    revision: u64,
    caret: usize,
}

impl Spot {
    fn is_as_it_was(&self) -> bool {
        self.source.file.revision.get_untracked() == self.revision && self.source.caret() == self.caret
    }
}

#[derive(Clone)]
enum Item {
    Work(Rc<Entry>),
    LookUp(Identifier),
}

impl Item {
    /// What tells it apart in a list.
    fn name(&self) -> (&Path, &str, usize) {
        match self {
            Self::Work(entry) => (&entry.book, &entry.work.key, entry.work.range.start),
            Self::LookUp(Identifier::Doi(doi)) => (Path::new(""), doi, 0),
            Self::LookUp(Identifier::Arxiv(arxiv)) => (Path::new(""), &arxiv.id, arxiv.version.unwrap_or(0) as usize),
        }
    }
}

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        self.name() == other.name()
    }
}

impl Eq for Item {}

impl Hash for Item {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name().hash(state);
    }
}

/// The list to find a paper in.
pub struct Cite {
    query: RwSignal<String>,
    /// `None` while the bibliographies are being read.
    shelf: RwSignal<Option<Rc<Shelf>>>,
    results: Memo<Rc<Vec<Item>>>,
    chosen: RwSignal<usize>,
    /// Nothing if the text in front cites nothing.
    spot: Option<Spot>,
    /// Whose bibliographies these are.
    own: PathBuf,
    scope: Scope,
}

/// What an identifier is looked up with.
fn registers_of(what: &Identifier) -> &'static str {
    match what {
        Identifier::Arxiv(_) => "arXiv",
        Identifier::Doi(doi) if doi.starts_with("10.48550/") => "DataCite",
        Identifier::Doi(_) => "Crossref and DataCite",
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

impl Shell {
    /// Show the list of all works that can be cited here.
    pub fn find_citation(self: &Rc<Self>) {
        let Some(source) = Effect::untrack(|| self.front_source()) else { return };
        let is_manuscript = source.kind.get_untracked().is_manuscript();
        let spot = is_manuscript.then(|| Spot {
            source: source.clone(),
            revision: source.file.revision.get_untracked(),
            caret: source.caret(),
        });
        let scope = self.scope.create_child();
        // What was begun is what is looked for.
        let begun = placing::begun(source.kind.get_untracked(), &source.file.text(), source.caret());
        let query = scope.create_rw_signal(begun.clone().unwrap_or_default());
        let shelf = scope.create_rw_signal(None::<Rc<Shelf>>);
        let results = scope.create_memo(move |_| {
            let typed = query.get();
            let mut items: Vec<Item> = shelf.with(|shelf| {
                let Some(shelf) = shelf else { return Vec::new() };
                let found = shelf.search(&typed).into_iter().take(MOST);
                found
                    .map(|(book, work)| Item::Work(Rc::new(Entry { book: book.path.clone(), work: work.clone() })))
                    .collect()
            });
            // Its own work comes first, if it is there.
            items.extend(Identifier::parse(&typed).map(Item::LookUp));
            Rc::new(items)
        });
        let chosen = scope.create_rw_signal(0);
        scope.create_effect(move |_| {
            query.track();
            chosen.set(0);
        });
        let own = source.file.path();
        let list = Rc::new(Cite { query, shelf, results, chosen, spot, own: own.clone(), scope });
        self.show_over(Over::Cite(list.clone()));
        let shown = list.shelf;
        self.read_shelf_while(
            &own,
            move || shown.try_get_untracked().is_some(),
            move |_, read| {
                // A whole key is not looked for again. Another one is wanted beside it.
                if let Some(begun) = begun.filter(|begun| !read.find(begun).is_empty())
                    && list.query.with_untracked(|query| *query == begun)
                {
                    list.query.set(String::new());
                }
                list.shelf.set(Some(Rc::new(read)));
            },
        );
    }

    /// Cite a work where the caret was, if it is still there and so is the work.
    fn cite(self: &Rc<Self>, spot: &Spot, entry: &Entry) {
        let (spot, entry) = (spot.clone(), entry.clone());
        // If the text is changed before it is written, that is said.
        self.read_shelf_while(
            &spot.source.file.path().clone(),
            || true,
            move |shell, shelf| {
                let is_it = |book: &shelf::Book, work: &shelf::Work| {
                    book.path == entry.book && work.about() == entry.work.about()
                };
                if !shelf.find(&entry.work.key).into_iter().any(|(book, work)| is_it(book, work)) {
                    let name = name_of(&entry.book);
                    return shell.say(format!("{name} has changed since, so nothing was cited. Look again."));
                }
                shell.place_citation(&spot, &entry.work.key, &shelf);
            },
        );
    }

    /// Write a citation. It is one edit.
    fn place_citation(self: &Rc<Self>, spot: &Spot, key: &str, shelf: &Shelf) {
        let Spot { source, caret, .. } = spot;
        if !spot.is_as_it_was() {
            return self.say(format!("The text has changed since, so {key} was not cited."));
        }
        if source.file.is_read_only() {
            return self.say(format!("{} cannot be changed.", source.file.name()));
        }
        // One that is not known may be in a bibliography that is not found here. Only a part
        // of the new key is surely what was begun.
        let is_begun = |there: &str| key.to_lowercase().starts_with(&there.to_lowercase());
        let known = |there: &str| !shelf.find(there).is_empty() || !shelf.is_whole() && !is_begun(there);
        match placing::placing(source.kind.get_untracked(), &source.file.text(), *caret, key, &known) {
            Ok(Placing { range, text }) => {
                let after = range.start + text.trim_end().len();
                source.writing.replace(&[(range, text)], Some(after));
                source.focus();
                let count = shelf.find(key).len();
                if count > 1 {
                    self.say(format!("{key} is there {count} times. Which one is printed is not certain."));
                }
            }
            Err(obstacle) => source.writing.say(*caret..*caret, obstacle.to_string()),
        }
    }

    /// The public registers, once someone asks for them.
    fn registers(&self) -> Arc<Registers> {
        self.registers.get_or_init(|| Arc::new(Registers::new(self.state.folder()))).clone()
    }
}

impl Cite {
    pub fn key(self: &Rc<Self>, shell: &Rc<Shell>, key: NamedKey, modifiers: Modifiers, is_on_button: bool) -> bool {
        let last = self.results.with_untracked(|results| results.len().saturating_sub(1));
        let at = self.chosen.get_untracked();
        match key {
            NamedKey::ArrowDown => self.chosen.set(if at >= last { 0 } else { at + 1 }),
            NamedKey::ArrowUp => self.chosen.set(if at == 0 { last } else { at - 1 }),
            NamedKey::PageDown => self.chosen.set((at + SHOWN as usize).min(last)),
            NamedKey::PageUp => self.chosen.set(at.saturating_sub(SHOWN as usize)),
            NamedKey::Enter if is_on_button => return false,
            NamedKey::Enter if modifiers == Modifiers::CONTROL => self.open(shell),
            NamedKey::Enter => self.choose(shell, at),
            _ => return false,
        }
        true
    }

    #[cfg(test)]
    pub fn is_read(&self) -> bool {
        self.shelf.with_untracked(Option::is_some)
    }

    fn item(&self, at: usize) -> Option<Item> {
        self.results.with_untracked(|results| results.get(at).cloned())
    }

    /// Cite it, or go to its entry where nothing is cited.
    fn choose(self: &Rc<Self>, shell: &Rc<Shell>, at: usize) {
        match (self.item(at), &self.spot) {
            (Some(Item::Work(entry)), Some(spot)) => {
                shell.close_over();
                shell.cite(spot, &entry);
            }
            (Some(Item::Work(entry)), None) => {
                shell.close_over();
                shell.go_to_entry(&entry);
            }
            (Some(Item::LookUp(what)), _) => self.look_up(shell, Some(what)),
            (None, _) => {}
        }
    }

    fn open(&self, shell: &Rc<Shell>) {
        if let Some(Item::Work(entry)) = self.item(self.chosen.get_untracked()) {
            shell.close_over();
            shell.open_entry_of((*entry).clone());
        }
    }

    /// Ask for a record, or begin with an empty one.
    fn look_up(self: &Rc<Self>, shell: &Rc<Shell>, what: Option<Identifier>) {
        let Some(shelf) = self.shelf.get_untracked() else { return };
        let (own, spot) = (self.own.clone(), self.spot.clone());
        shell.add_paper(what, own, spot, &shelf);
    }

    /// Let go of all that is only for this list, once its views are gone.
    pub fn end(&self) {
        let scope = self.scope;
        Timer::after(PARTING, move || scope.dispose());
    }
}

fn trouble_of(trouble: Trouble) -> &'static str {
    match trouble {
        Trouble::Unfinished => "Not finished",
        Trouble::Again => "This key is there more than once",
        Trouble::OnlyCapitals => "Another key differs only in capitals",
    }
}

pub fn view(shell: &Rc<Shell>, list: &Rc<Cite>) -> impl IntoView + use<> {
    let hint = if list.spot.is_some() {
        "Find a paper to cite, or enter a DOI or an arXiv number"
    } else {
        "Find a paper, or enter a DOI or an arXiv number"
    };
    let input = TextInput::new_rw(list.query);
    let id: ViewId = input.id();
    begin_behind(id);
    let input = input.placeholder(hint).accessible_label(hint).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .height(30.0)
            .items_center()
            .font_size(14.0)
            .color(theme::text())
            .keyboard_navigable()
            .class(PlaceholderTextClass, |s| s.color(theme::muted()))
    });
    let (results, chosen, shelf, query) = (list.results, list.chosen, list.shelf, list.query);
    let is_work = |item: &&Item| matches!(item, Item::Work(_));
    let count = text(move || {
        let count = results.with(|results| results.iter().filter(is_work).count());
        match count {
            _ if shelf.with(Option::is_none) => String::new(),
            // A number that is new has only the row that looks it up.
            0 if results.with(|results| !results.is_empty()) => String::new(),
            MOST => format!("The first {MOST}"),
            1 => "1 paper".into(),
            count => format!("{count} papers"),
        }
    })
    .style(|s| s.color(theme::muted()).font_size(12.0).flex_shrink(0.0));
    let field = Stack::horizontal()
        .children((icon(icon::SEARCH, 15.0, theme::subtle), input, count))
        .style(|s| s.width_full().gap(9.0).padding_horiz(13.0).padding_vert(6.0).items_center());
    let rows = {
        let (list, shell) = (list.clone(), shell.clone());
        VirtualStack::with_view(
            move || Rows(results.get()).enumerate(),
            move |(index, item)| row(&shell, &list, index, &item),
        )
        .item_size_fixed(|| ROW)
        .scroll_to_item(move || Some(chosen.get()))
        .style(|s| s.width_full())
    };
    let window = shell.lean.window;
    let rows = quiet_scroll(Scroll::new(rows)).style(move |s| {
        let most = (SHOWN * ROW).min(window.get().height - 220.0).max(3.0 * ROW);
        s.width_full().height(results.with(|results| results.len() as f64 * ROW).min(most))
    });
    let shown = shell.clone();
    let nothing = text(move || {
        shelf.with(|shelf| match shelf {
            None => "Looking…".into(),
            Some(shelf) if results.with(|results| !results.is_empty()) => missing(shelf),
            Some(shelf) if shelf.books.is_empty() => {
                let missing = missing(shelf);
                let none = "This paper has no bibliography yet. A DOI or an arXiv number begins one.";
                if missing.is_empty() { none.into() } else { missing }
            }
            Some(_) if query.with(|query| query.trim().is_empty()) => "The bibliography is empty.".into(),
            Some(_) => "No paper in the bibliography has that in it.".into(),
        })
    })
    .style(move |s| {
        let is_said = shelf.with(|shelf| shelf.as_ref().is_none_or(|shelf| !shelf.missing.is_empty()));
        let is_empty = results.with(|results| results.is_empty());
        s.color(theme::muted())
            .padding_horiz(9.0)
            .padding_vert(7.0)
            .text_wrap()
            .max_width_full()
            .apply_if(!is_empty && !is_said, |s| s.hide())
    });
    let rule = Empty::new().style(|s| s.width_full().height(1.0).background(theme::border_subtle()));
    let body = Stack::vertical().children((rows, nothing)).style(|s| s.width_full().padding(5.0));
    let mut stops = vec![id];
    let foot = foot(&shown, list, &mut stops);
    shell.stops_over.replace(stops);
    sheet(vec![field.into_any(), rule.into_any(), body.into_any(), foot.into_any()], WIDE)
        .accessible_role(floem::accesskit::Role::Dialog)
        .accessible_label(hint)
}

fn missing(shelf: &Shelf) -> String {
    let names: Vec<String> = shelf.missing.iter().map(|path| name_of(path)).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => format!("{one} is named in this paper and is not there."),
        names => format!("{} are named in this paper and are not there.", names.join(", ")),
    }
}

fn row(shell: &Rc<Shell>, list: &Rc<Cite>, index: usize, item: &Item) -> impl IntoView + use<> {
    let chosen = list.chosen;
    let one_line = |label: Label| label.style(|s| s.min_width(0.0).text_ellipsis());
    let (label, title, below): (String, AnyView, Vec<AnyView>) = match item {
        Item::Work(entry) => {
            let work = &entry.work;
            let title = if work.title.is_empty() { "No title".to_owned() } else { work.title.clone() };
            let by = [work.people.as_str(), &work.year].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>();
            let by = by.join(", ");
            let key = Label::new(work.key.clone()).style(|s| {
                s.font_family(theme::MONO.to_owned()).font_size(11.5).flex_shrink(0.0).max_width(190.0).text_ellipsis()
            });
            let file = Label::new(shell.sources.name(&entry.book))
                .style(|s| s.color(theme::subtle()).flex_shrink(0.0).max_width(170.0).text_ellipsis());
            let trouble = work.trouble.map(|trouble| {
                Label::new(trouble_of(trouble)).style(|s| s.color(theme::warning().text).flex_shrink(0.0)).into_any()
            });
            let mut below = vec![one_line(Label::new(by.clone())).into_any()];
            below.extend(trouble);
            below.extend([spacer().into_any(), key.into_any(), file.into_any()]);
            (format!("{title} {by} {}", work.key), one_line(Label::new(title)).into_any(), below)
        }
        Item::LookUp(what) => {
            let title = format!("Look up {what}");
            let about = match shell.lookups.get_untracked() {
                true => format!("Asks {}. Only this number is sent.", registers_of(what)),
                false => "Looking up papers is switched off in Settings.".to_owned(),
            };
            (title.clone(), one_line(Label::new(title)).into_any(), vec![one_line(Label::new(about)).into_any()])
        }
    };
    let (shell, list) = (shell.clone(), list.clone());
    Stack::vertical()
        .children((
            Stack::horizontal().children((title,)).style(|s| s.width_full().font_size(13.0)),
            Stack::horizontal()
                .children(below)
                .style(|s| s.width_full().gap(10.0).items_center().color(theme::muted()).font_size(11.5)),
        ))
        .on_event_stop(listener::Click, move |_, _| list.choose(&shell, index))
        .accessible_label(label)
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
}

/// What can be done with the paper that is chosen.
fn foot(shell: &Rc<Shell>, list: &Rc<Cite>, stops: &mut Vec<ViewId>) -> impl IntoView + use<> {
    let (results, chosen) = (list.results, list.chosen);
    let is_work = Memo::new(move |_| results.with(|results| matches!(results.get(chosen.get()), Some(Item::Work(_)))));
    let mut way = |label: &'static str, keys: &'static str, is_shown: Rc<dyn Fn() -> bool>, act: Rc<dyn Fn()>| {
        let button =
            crate::widgets::button(None, move || label.into(), Emphasis::Quiet, || true, move || act()).into_view();
        stops.push(button.id());
        let tip = if keys.is_empty() { label.to_owned() } else { format!("{label} ({keys})") };
        crate::widgets::with_live_tip(button, move || tip.clone()).style(move |s| s.apply_if(!is_shown(), |s| s.hide()))
    };
    let act = |act: fn(&Rc<Cite>, &Rc<Shell>)| -> Rc<dyn Fn()> {
        let (shell, list) = (shell.clone(), list.clone());
        Rc::new(move || act(&list, &shell))
    };
    let main = if list.spot.is_some() { "Cite" } else { "Go to entry" };
    let ways = (
        way("Write an entry…", "", Rc::new(|| true), act(|list, shell| list.look_up(shell, None))),
        spacer(),
        way("Open the paper", "Ctrl+Enter", Rc::new(move || is_work.get()), act(|list, shell| list.open(shell))),
        way(
            main,
            "Enter",
            Rc::new(move || is_work.get()),
            act(|list, shell| list.choose(shell, list.chosen.get_untracked())),
        ),
    );
    Stack::horizontal().children(ways).style(|s| {
        s.width_full()
            .height(38.0)
            .gap(4.0)
            .padding_horiz(8.0)
            .items_center()
            .border_top(1.0)
            .border_color(theme::border_subtle())
    })
}

// Adding a paper

/// Where an entry can go.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Goal {
    /// A file, which may be named in the paper and not be there yet.
    Book(PathBuf),
    /// A first bibliography, with what tells the paper of it.
    First { book: PathBuf, main: PathBuf, lines: Vec<Placing> },
}

impl Goal {
    /// Where a caret is once a first bibliography was written into its source. What is
    /// written at the caret itself comes behind the citation.
    fn caret_after(&self, path: &Path, caret: usize) -> usize {
        match self {
            Self::First { main, lines, .. } if main == path => {
                let before = lines.iter().filter(|line| line.range.start < caret);
                caret + before.map(|line| line.text.len() - line.range.len()).sum::<usize>()
            }
            _ => caret,
        }
    }

    fn book(&self) -> &Path {
        match self {
            Self::Book(book) | Self::First { book, .. } => book,
        }
    }
}

enum Step {
    Asking,
    Failed(Fault),
    /// The entry is there to be looked at. Without a record it is written by hand.
    Ready(Option<Arc<Record>>),
}

pub struct Adding {
    what: Option<Identifier>,
    own: PathBuf,
    spot: Option<Spot>,
    step: RwSignal<Rc<Step>>,
    /// The entry as it will be written.
    entry: RefCell<Rc<TextDocument>>,
    goals: Vec<Goal>,
    /// Why there is nowhere to put it.
    nowhere: Option<String>,
    goal: RwSignal<usize>,
    /// What is there already and may be the same.
    like: RwSignal<Vec<(Rc<Entry>, Likeness)>>,
    trouble: RwSignal<Option<String>>,
    /// Nobody waits for the answer any more.
    stopped: RefCell<Arc<AtomicBool>>,
    is_adding: RwSignal<bool>,
    scope: Scope,
}

fn likes(shelf: &Shelf, record: &Record) -> Vec<(Rc<Entry>, Likeness)> {
    let entry = |(book, work, like): (&shelf::Book, &shelf::Work, Likeness)| {
        (Rc::new(Entry { book: book.path.clone(), work: work.clone() }), like)
    };
    shelf.like(record).into_iter().take(3).map(entry).collect()
}

impl Shell {
    fn add_paper(self: &Rc<Self>, what: Option<Identifier>, own: PathBuf, spot: Option<Spot>, shelf: &Shelf) {
        let scope = self.scope.create_child();
        let (goals, nowhere) = self.goals(shelf);
        let step = match what {
            Some(_) => Step::Asking,
            None => Step::Ready(None),
        };
        let blank = Draft {
            kind: "article".into(),
            key: "key".into(),
            fields: ["author", "title", "journal", "year"].map(|name| (name.to_owned(), String::new())).to_vec(),
        };
        let entry = scope.enter(|| Rc::new(TextDocument::new(scope, blank.written())));
        let form = Rc::new(Adding {
            what,
            own,
            spot,
            step: scope.create_rw_signal(Rc::new(step)),
            entry: RefCell::new(entry),
            goals,
            nowhere,
            goal: scope.create_rw_signal(0),
            like: scope.create_rw_signal(Vec::new()),
            trouble: scope.create_rw_signal(None),
            stopped: RefCell::default(),
            is_adding: scope.create_rw_signal(false),
            scope,
        });
        self.show_over(Over::Adding(form.clone()));
        self.ask_registers(&form);
    }

    /// Where an entry can go, the likeliest first, or why nowhere.
    fn goals(&self, shelf: &Shelf) -> (Vec<Goal>, Option<String>) {
        let books = shelf.books.iter().map(|book| &book.path).chain(&shelf.missing);
        let books: Vec<Goal> = books.filter(|path| shelf::is_bib(path)).cloned().map(Goal::Book).collect();
        if !books.is_empty() {
            return (books, None);
        }
        if let Some(book) = shelf.books.first() {
            let name = name_of(&book.path);
            let reason = format!(
                "{name} is in Typst's own format, which is read here and not written. Name a .bib file in #bibliography to add papers to it."
            );
            return (Vec::new(), Some(reason));
        }
        if shelf.has_unknown {
            return (Vec::new(), Some(entry::UNKNOWN.into()));
        }
        let (Some(root), Some(session)) = (self.sources.folder.get_untracked(), self.session.get_untracked()) else {
            return (Vec::new(), Some("Open the main document of the paper first.".into()));
        };
        let main = session.paper.path();
        let folder = main.parent().unwrap_or(&root);
        let names = std::iter::once("references.bib".to_owned()).chain((2..).map(|n| format!("references-{n}.bib")));
        let name = names.into_iter().find(|name| !folder.join(name).exists()).unwrap_or_default();
        let text = self.sources.text_of(&main).unwrap_or_default();
        match entry::declaration(Kind::of(&main), &text, &name, shelf.has_biblatex) {
            Ok(lines) => (vec![Goal::First { book: folder.join(name), main, lines }], None),
            Err(reason) => (Vec::new(), Some(reason.into())),
        }
    }

    /// Ask for the record. Nothing is changed by it.
    fn ask_registers(self: &Rc<Self>, form: &Rc<Adding>) {
        let Some(what) = form.what.clone() else { return };
        if !self.lookups.get_untracked() {
            return;
        }
        let stopped: Arc<AtomicBool> = Arc::default();
        form.stopped.replace(stopped.clone());
        form.step.set(Rc::new(Step::Asking));
        let (shell, asked, own) = (self.clone(), form.clone(), form.own.clone());
        let mine = stopped.clone();
        let answer = self.scope.create_sender(move |answer: Result<Arc<Record>, Fault>| {
            if mine.load(Ordering::Relaxed) {
                return;
            }
            match answer {
                Ok(record) => {
                    let (asked, mine) = (asked.clone(), mine.clone());
                    shell.read_shelf_while(
                        &own,
                        move || !mine.load(Ordering::Relaxed),
                        move |shell, shelf| {
                            asked.propose(record, &shelf, shell.leaves_out_preprints(&asked.goals));
                        },
                    );
                }
                Err(fault) => asked.step.set(Rc::new(Step::Failed(fault))),
            }
        });
        let registers = self.registers();
        std::thread::spawn(move || answer(registers.look_up(&what, &stopped)));
    }

    /// Whether the number of a preprint would not be printed, by the style the paper has or
    /// the one it is given with its first bibliography.
    fn leaves_out_preprints(&self, goals: &[Goal]) -> bool {
        if let [Goal::First { lines, .. }] = goals {
            return lines.iter().any(|line| entry::leaves_out_preprints(&line.text));
        }
        let main = self.session.get_untracked().map(|session| session.paper.path());
        let text = main.filter(|main| Kind::of(main) == Kind::Tex).and_then(|main| self.sources.text_of(&main));
        text.is_some_and(|text| entry::leaves_out_preprints(&text))
    }

    /// Put the entry into the bibliography, if all is still as it was shown.
    fn add_entry(self: &Rc<Self>, form: &Rc<Adding>, and_cite: bool) {
        if form.is_adding.get_untracked() || !matches!(&*form.step.get_untracked(), Step::Ready(_)) {
            return;
        }
        let text = form.text();
        let key = match entry::check(&text) {
            Ok(key) => key,
            Err(flaw) => return form.trouble.set(Some(flaw.to_string())),
        };
        let Some(goal) = form.goals.get(form.goal.get_untracked()).cloned() else {
            return form.trouble.set(form.nowhere.clone());
        };
        form.is_adding.set(true);
        let (form, stopped) = (form.clone(), form.stopped.borrow().clone());
        self.read_shelf_while(
            &form.own.clone(),
            move || !stopped.load(Ordering::Relaxed),
            move |shell, shelf| {
                form.is_adding.set(false);
                // Where the caret is before anything is written. The first bibliography may go
                // into the same source, and right there.
                let caret = form.spot.as_ref().map(|spot| spot.source.caret());
                if let Err(reason) = shell.write_entry(&form, &goal, &text, &key, &shelf) {
                    return form.trouble.set(Some(reason));
                }
                shell.close_over();
                shell.say(format!("Added {key} to {}.", name_of(goal.book())));
                if let Some((spot, caret)) = form.spot.as_ref().zip(caret).filter(|_| and_cite) {
                    let caret = goal.caret_after(&spot.source.file.path(), caret);
                    if spot.source.caret() != caret {
                        spot.source.select(caret..caret);
                    }
                    let revision = spot.source.file.revision.get_untracked();
                    let spot = Spot { revision, caret, source: spot.source.clone() };
                    shell.place_citation(&spot, &key, &shelf);
                }
            },
        );
    }

    fn write_entry(
        self: &Rc<Self>,
        form: &Adding,
        goal: &Goal,
        text: &str,
        key: &str,
        shelf: &Shelf,
    ) -> Result<(), String> {
        if let Some(book) = shelf.books.iter().find(|book| Bib::of(&book.text).is_taken(key)) {
            return Err(format!(
                "{} has the key {key} already, or one that differs only in capitals. Give this one another.",
                name_of(&book.path)
            ));
        }
        if let Step::Ready(Some(record)) = &*form.step.get_untracked() {
            let like = likes(shelf, record);
            let is_news = like.len() > form.like.with_untracked(Vec::len);
            form.like.set(like);
            if is_news {
                // The form is made again with it. What was written in it stays.
                form.step.update(|_| {});
                return Err("This paper was added to the bibliography meanwhile.".into());
            }
        }
        let book = goal.book();
        // One that is still to be made is checked when it is.
        if book.exists() {
            self.sources.check_place(book)?;
        }
        let main = match goal {
            Goal::Book(_) => None,
            Goal::First { main, lines, .. } => {
                let main = self.sources.open_own(main)?;
                let now = entry::declaration(
                    main.kind.get_untracked(),
                    &main.file.text(),
                    &name_of(book),
                    shelf.has_biblatex,
                );
                if now.as_ref() != Ok(lines) || main.file.is_read_only() {
                    return Err(format!("{} has changed since. Close this and look again.", main.file.name()));
                }
                Some((main, lines))
            }
        };
        if !book.exists() {
            let root = self.sources.folder.get_untracked().ok_or("No project is open.")?;
            let folder = book.parent().unwrap_or(&root);
            Project { root: &root }.new_file(folder, &name_of(book)).map_err(|error| error.to_string())?;
            self.tree.changed(&[folder]);
        }
        let source = self.sources.open_own(book)?;
        if source.file.is_read_only() {
            return Err(format!("{} cannot be changed.", source.file.name()));
        }
        let addition = entry::addition(&source.file.text(), text).map_err(|flaw| flaw.to_string())?;
        source.file.write_in(&[(addition.at..addition.at, addition.text)]);
        if let Some((main, lines)) = main {
            let lines: Vec<_> = lines.iter().map(|line| (line.range.clone(), line.text.clone())).collect();
            main.file.write_in(&lines);
        }
        Ok(())
    }
}

impl Adding {
    fn text(&self) -> String {
        String::from(&self.entry.borrow().text())
    }

    #[cfg(test)]
    pub fn shown(&self) -> String {
        self.text()
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        matches!(&*self.step.get_untracked(), Step::Ready(_))
    }

    #[cfg(test)]
    pub fn fault(&self) -> Option<String> {
        match &*self.step.get_untracked() {
            Step::Failed(fault) => Some(fault.to_string()),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn told(&self) -> Option<String> {
        self.trouble.get_untracked()
    }

    /// Show what a register said, with a key that nothing has yet.
    fn propose(&self, record: Arc<Record>, shelf: &Shelf, needs_note: bool) {
        let mut draft = record.draft.clone();
        let number =
            draft.fields.iter().find(|(name, _)| name == "eprint").map(|(_, number)| format!("arXiv:{number}"));
        draft.fields.extend(number.filter(|_| needs_note).map(|number| ("note".to_owned(), number)));
        draft.key = shelf.free_key(&draft.key);
        let scope = self.scope;
        self.entry.replace(scope.enter(|| Rc::new(TextDocument::new(scope, draft.written()))));
        self.like.set(likes(shelf, &record));
        self.trouble.set(None);
        self.step.set(Rc::new(Step::Ready(Some(record))));
    }

    /// Whoever cannot get a record writes the entry with what is known.
    pub fn write_by_hand(&self) {
        let mut fields = vec![("author", String::new()), ("title", String::new()), ("year", String::new())];
        let kind = match &self.what {
            Some(Identifier::Doi(doi)) => {
                fields.extend([("journal", String::new()), ("doi", doi.clone())]);
                "article"
            }
            Some(Identifier::Arxiv(arxiv)) => {
                fields.extend([("eprint", arxiv.to_string()), ("archivePrefix", "arXiv".into())]);
                "misc"
            }
            None => "article",
        };
        let fields = fields.into_iter().map(|(name, value)| (name.to_owned(), value)).collect();
        let draft = Draft { kind: kind.into(), key: "key".into(), fields };
        let scope = self.scope;
        self.entry.replace(scope.enter(|| Rc::new(TextDocument::new(scope, draft.written()))));
        self.step.set(Rc::new(Step::Ready(None)));
    }

    pub fn key(self: &Rc<Self>, shell: &Rc<Shell>, key: NamedKey, modifiers: Modifiers) -> bool {
        let is_it = key == NamedKey::Enter && modifiers == Modifiers::CONTROL;
        if is_it {
            shell.add_entry(self, self.spot.is_some());
        }
        is_it
    }

    pub fn end(&self) {
        self.stopped.borrow().store(true, Ordering::Relaxed);
        let scope = self.scope;
        Timer::after(PARTING, move || scope.dispose());
    }
}

pub fn adding_view(shell: &Rc<Shell>, form: &Rc<Adding>) -> impl IntoView + use<> {
    let (step, made, made_in) = (form.step, form.clone(), shell.clone());
    let body = Stack::vertical()
        .children(move || {
            let step = step.get();
            let (shell, form) = (made_in.clone(), made.clone());
            Effect::untrack(move || match &*step {
                Step::Asking if !shell.lookups.get_untracked() => switched_off(&shell, &form),
                Step::Asking => asking(&shell, &form),
                Step::Failed(fault) => failed(&shell, &form, fault),
                Step::Ready(record) => ready(&shell, &form, record.as_deref()),
            })
        })
        .style(|s| s.width_full().gap(12.0));
    sheet(vec![body.into_any()], FORM)
        .accessible_role(floem::accesskit::Role::Dialog)
        .accessible_label("Add a paper to the bibliography")
        .style(|s| s.padding(20.0))
}

fn title(said: impl Into<String>) -> AnyView {
    Label::new(said.into())
        .style(|s| s.semibold().font_size(15.0).line_height(1.35).max_width_full().text_wrap())
        .into_any()
}

fn paragraph(said: impl Into<String>) -> AnyView {
    Label::new(said.into())
        .style(|s| s.color(theme::muted()).font_size(13.0).line_height(1.5).text_wrap().max_width_full())
        .into_any()
}

/// Buttons at the lower right, which the Tab key goes through after `before`. The one at
/// `first` gets the keyboard.
fn buttons(shell: &Rc<Shell>, mut before: Vec<ViewId>, buttons: Vec<(AnyView, ViewId)>, first: usize) -> AnyView {
    let (views, ids): (Vec<_>, Vec<_>) = buttons.into_iter().unzip();
    before.extend(ids);
    if let Some(first) = before.get(first).copied() {
        Timer::next_frame(move || first.request_focus());
    }
    shell.stops_over.replace(before);
    Stack::horizontal().children(views).style(|s| s.width_full().justify_end().gap(8.0).padding_top(4.0)).into_any()
}

fn cancel(shell: &Rc<Shell>) -> (AnyView, ViewId) {
    let shell = shell.clone();
    stop_button("Cancel".into(), Emphasis::Plain, move || shell.close_over())
}

fn by_hand(form: &Rc<Adding>) -> (AnyView, ViewId) {
    let form = form.clone();
    stop_button("Write it yourself".into(), Emphasis::Plain, move || form.write_by_hand())
}

fn asking(shell: &Rc<Shell>, form: &Rc<Adding>) -> Vec<AnyView> {
    let Some(what) = &form.what else { return Vec::new() };
    vec![
        title(format!("Looking up {what}")),
        paragraph(format!("Waiting for {}. Only this number is sent.", registers_of(what))),
        buttons(shell, Vec::new(), vec![cancel(shell)], 0),
    ]
}

fn switched_off(shell: &Rc<Shell>, form: &Rc<Adding>) -> Vec<AnyView> {
    vec![
        title("Looking up papers is switched off"),
        paragraph("Nothing was sent. You can switch it on in Settings, or write the entry yourself."),
        buttons(shell, Vec::new(), vec![cancel(shell), by_hand(form)], 1),
    ]
}

fn failed(shell: &Rc<Shell>, form: &Rc<Adding>, fault: &Fault) -> Vec<AnyView> {
    let heading = match &form.what {
        Some(what) => format!("No record of {what}"),
        None => "No record".into(),
    };
    let (again, again_in) = (form.clone(), shell.clone());
    let again = stop_button("Try again".into(), Emphasis::Primary, move || again_in.ask_registers(&again));
    vec![
        title(heading),
        paragraph(format!("{fault} The paper was not changed.")),
        buttons(shell, Vec::new(), vec![cancel(shell), by_hand(form), again], 2),
    ]
}

/// What a record says of itself.
fn source_of(record: &Record) -> String {
    let mut said = format!("From {}.", record.provider);
    if let (Provider::Arxiv, Some(Arxiv { version: Some(newest), .. })) = (record.provider, &record.arxiv) {
        said.push_str(&match &record.asked {
            Identifier::Arxiv(Arxiv { version: Some(_), .. }) => format!(" The entry is for version {newest} alone."),
            _ => format!(" The entry is for the preprint in all its versions. The newest is version {newest}."),
        });
    }
    if let Some(doi) = &record.published {
        said.push_str(&format!(" It was published as DOI {doi}, which is another work to cite."));
    }
    for doubt in &record.doubts {
        said.push(' ');
        said.push_str(doubt);
    }
    said
}

fn ready(shell: &Rc<Shell>, form: &Rc<Adding>, record: Option<&Record>) -> Vec<AnyView> {
    let trouble = form.trouble;
    let mut views = vec![title("Add a paper to the bibliography")];
    views.push(match record {
        Some(record) => paragraph(source_of(record)),
        None => paragraph("Write the entry as BibTeX has it. The key is what you cite."),
    });
    let mut stops = Vec::new();
    let (field, id) = entry_field(form);
    stops.push(id);
    for (entry, like) in form.like.get_untracked() {
        let (view, id) = already(shell, form, entry, like);
        views.push(view);
        stops.push(id);
    }
    views.push(field);
    views.push(destination(shell, form, &mut stops));
    let said = text(move || trouble.get().unwrap_or_default()).style(move |s| {
        s.color(theme::danger().text)
            .font_size(12.5)
            .line_height(1.45)
            .max_width_full()
            .text_wrap()
            .apply_if(trouble.with(Option::is_none), |s| s.hide())
    });
    views.push(said.into_any());
    let add = |label: &str, emphasis, and_cite: bool| {
        let (shell, form) = (shell.clone(), form.clone());
        stop_button(label.into(), emphasis, move || shell.add_entry(&form, and_cite))
    };
    let mut row = vec![cancel(shell)];
    if form.goals.is_empty() {
        views.push(paragraph(form.nowhere.clone().unwrap_or_default()));
    } else if form.spot.is_some() {
        row.push(add("Add to bibliography", Emphasis::Plain, false));
        row.push(add("Add and cite", Emphasis::Primary, true));
    } else {
        row.push(add("Add to bibliography", Emphasis::Primary, false));
    }
    views.push(buttons(shell, stops, row, 0));
    views
}

/// Something that is there already, and the way to use it instead.
fn already(shell: &Rc<Shell>, form: &Rc<Adding>, entry: Rc<Entry>, like: Likeness) -> (AnyView, ViewId) {
    let (key, file) = (&entry.work.key, name_of(&entry.book));
    let said = match like {
        Likeness::Same => format!("{file} has this paper already, as {key}."),
        Likeness::OtherVersion => match Arxiv::of(&entry.work.eprint).and_then(|arxiv| arxiv.version) {
            Some(version) => format!("{file} has version {version} of this preprint, as {key}."),
            None => format!("{file} has this preprint without a version, as {key}."),
        },
        Likeness::Title => format!("{file} has a paper with this title, as {key}. It may be another edition."),
    };
    let label = if form.spot.is_some() { format!("Cite {key}") } else { "Go to entry".to_owned() };
    let (shell, form) = (shell.clone(), form.clone());
    let (use_it, id) = stop_button(label, Emphasis::Plain, move || {
        shell.close_over();
        match &form.spot {
            Some(spot) => shell.cite(spot, &entry),
            None => shell.go_to_entry(&entry),
        }
    });
    let said = Label::new(said).style(|s| {
        s.font_size(12.5)
            .line_height(1.45)
            .min_width(0.0)
            .flex_grow(1.0)
            .flex_basis(0.0)
            .text_wrap()
            .color(theme::warning().text)
    });
    let row = Stack::horizontal().children((said, use_it)).style(|s| s.width_full().gap(12.0).items_center());
    (row.into_any(), id)
}

fn entry_field(form: &Rc<Adding>) -> (AnyView, ViewId) {
    let keys = KeypressMap::default();
    let mut styling = SimpleStyling::builder();
    styling.font_family(theme::families(theme::MONO)).font_size(13).line_height(1.5);
    let editor =
        TextEditor::with_key_handler("", move |editor, pressed: &KeypressKey| keys.handle_keypress(editor, pressed))
            .use_doc(form.entry.borrow().clone())
            .styling(styling.build())
            .editor_style(|s| {
                s.hide_gutter(true)
                    .wrap_method(WrapMethod::EditorWidth)
                    .cursor_color(theme::text())
                    .selection_color(theme::selection())
                    .current_line_color(Color::TRANSPARENT)
                    .scroll_beyond_last_line(false)
            });
    let (revision, trouble) = (editor.editor().doc().cache_rev(), form.trouble);
    Effect::new(move |before: Option<()>| {
        revision.track();
        if before.is_some() {
            trouble.set(None);
        }
    });
    let view = editor.editor().editor_view_id;
    let field = keep_caret(editor).accessible_label("The entry, in BibTeX").style(|s| {
        s.width_full()
            .height(TEXT)
            .padding(10.0)
            .border_radius(7.0)
            .background(theme::base())
            .ring(theme::border())
            .color(theme::text())
    });
    let field = field.into_view();
    let id = view.get_untracked().unwrap_or(field.id());
    (field.into_any(), id)
}

/// Where the entry goes, and what else is written for it.
fn destination(shell: &Rc<Shell>, form: &Rc<Adding>, stops: &mut Vec<ViewId>) -> AnyView {
    let label = |said: String| {
        Label::new(said)
            .style(|s| s.color(theme::muted()).font_size(12.5).line_height(1.45).max_width_full().text_wrap())
    };
    match form.goals.as_slice() {
        [] => Empty::new().style(|s| s.hide()).into_any(),
        [Goal::First { book, main, lines }] => {
            let lines: String = lines.iter().map(|line| line.text.trim()).collect::<Vec<_>>().join("\n");
            let said = format!(
                "The paper has no bibliography yet. This creates {} and writes into {}:",
                name_of(book),
                name_of(main)
            );
            let lines =
                Label::new(lines).style(|s| s.font_family(theme::MONO.to_owned()).font_size(12.0).line_height(1.5));
            Stack::vertical().children((label(said), lines)).style(|s| s.width_full().gap(6.0)).into_any()
        }
        [Goal::Book(book)] if !book.exists() => {
            let said = format!(
                "{} is named in the paper and is not there. It is created. If TeX found one of this name somewhere \
                 else until now, it takes this one from now on.",
                shell.sources.name(book)
            );
            label(said).into_any()
        }
        [goal] => label(format!("It goes to the end of {}.", shell.sources.name(goal.book()))).into_any(),
        goals => {
            let (goal, trouble) = (form.goal, form.trouble);
            let choices = goals.iter().enumerate().map(|(at, one)| {
                let name = shell.sources.name(one.book());
                let name = if one.book().exists() { name } else { format!("{name} (new)") };
                let choose = move || {
                    goal.set(at);
                    trouble.set(None);
                };
                let choice = segment(name, move || goal.get() == at, choose).into_view();
                stops.push(choice.id());
                choice.into_any()
            });
            let row =
                segment_row(choices.collect()).style(|s| s.flex_wrap(floem::taffy::FlexWrap::Wrap).max_width_full());
            Stack::horizontal()
                .children((label("It goes to the end of".into()), row))
                .style(|s| s.width_full().gap(10.0).items_center())
                .into_any()
        }
    }
}
