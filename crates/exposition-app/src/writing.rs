//! What helps with writing LaTeX or Typst by hand: names that fit what is typed, a
//! word about the one under the pointer, and marks under what does not fit together.
//!
//! [`crate::names`] knows the names. When and where they are offered is decided here, from
//! the text itself, so prose stays quiet. An answer counts only while the text,
//! the caret and the question are those it was asked for, and what is accepted
//! is an ordinary edit of the open file, which one undo takes back.

use std::cell::{Cell, RefCell};
use std::hash::{DefaultHasher, Hasher};
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use exposition_workspace::changes::{ChangeLog, Splice};
use exposition_workspace::language::Program;
use exposition_workspace::language::session::{Problem, Query, Reply, Suggestion};
use exposition_workspace::lean::positions::Lines;
use exposition_workspace::lean::session::Severity;
use exposition_workspace::markup;
use exposition_workspace::project::Kind;
use exposition_workspace::tex::syntax::{self, Context, Naming, Opened};
use floem::context::PaintCx;
use floem::kurbo::{Point, Size, Stroke};
use floem::prelude::*;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use floem::views::editor::Editor;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::{SelRegion, Selection};
use serde_json::Value;

use crate::hover;
use crate::names::{Map, Names};
use crate::popup::{self, wave};
use crate::shell::{self, Shell};
use crate::source::{SourceView, bring_into_view};
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, quiet_scroll};

/// How long the pointer rests before it asks.
const HOVER: Duration = Duration::from_millis(350);
/// How long the pointer may take from a word to what is said about it.
const CROSSING: Duration = Duration::from_millis(180);
/// How long typing pauses before names are asked for.
const TYPING: Duration = Duration::from_millis(25);
/// How long an item is selected before more is asked about it.
const LOOKING: Duration = Duration::from_millis(60);
/// How long typing rests before something is marked as wrong.
const REST: Duration = Duration::from_millis(700);
/// What TexLab found this soon after an edit was about the text before it.
const LATE: Duration = Duration::from_millis(250);
const ROWS: usize = 8;
const ROW: f64 = 26.0;
const WIDTH: f64 = 470.0;
const FOOT: f64 = 52.0;

/// Commands that are of no use without something in braces. The caret goes into
/// the first of them.
const TAKE_ONE: [&str; 34] = [
    "part",
    "chapter",
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "section*",
    "subsection*",
    "emph",
    "textbf",
    "textit",
    "textrm",
    "textsf",
    "texttt",
    "textsc",
    "text",
    "mathbb",
    "mathbf",
    "mathcal",
    "mathfrak",
    "mathrm",
    "mathsf",
    "mathscr",
    "operatorname",
    "overline",
    "underline",
    "widehat",
    "widetilde",
    "hat",
    "tilde",
    "sqrt",
    "footnote",
    "caption",
    "url",
];
const TAKE_TWO: [&str; 4] = ["frac", "dfrac", "tfrac", "binom"];

/// Something that fits.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    label: String,
    detail: String,
    text: String,
    /// Where the caret goes in that, if not after it.
    caret: Option<usize>,
    /// It takes the place of the text from here to the caret, and of as much
    /// after the caret.
    start: usize,
    after: usize,
    more: Option<Value>,
}

/// Names that fit what is typed.
#[derive(Clone, Debug, PartialEq)]
struct Menu {
    /// What is being typed, up to the caret.
    word: Range<usize>,
    /// What is named. A command names itself.
    naming: Option<Naming>,
    items: Vec<Item>,
    selected: usize,
    /// The researcher went to the selected one, so Enter means it.
    is_chosen: bool,
}

/// What is said about a part of the text.
#[derive(Clone, Debug, Default, PartialEq)]
struct Card {
    about: Range<usize>,
    problems: Vec<(Severity, String)>,
    /// Markdown.
    text: String,
    /// The server is not there, and can be started again.
    retry: bool,
}

/// Something wrong in the text.
#[derive(Clone, Debug, PartialEq)]
struct Mark {
    range: Range<usize>,
    severity: Severity,
    text: String,
}

pub struct Writing {
    source: Weak<SourceView>,
    shell: RefCell<Weak<Shell>>,
    /// The corner of the pane in the window.
    origin: RwSignal<Point>,
    caret: Cell<usize>,
    /// The edit made last, until it was looked at.
    edit: RefCell<Option<Vec<Splice>>>,
    /// The document's own count of its states when it was last looked at.
    seen: Cell<u64>,
    edited_at: Cell<Option<Instant>>,
    menu: RwSignal<Option<Menu>>,
    /// More about the selected item, by its label.
    more: RwSignal<Option<(String, String)>>,
    /// What the paper is made of, as it was when the menu opened.
    map: RefCell<Rc<Map>>,
    card: RwSignal<Option<Card>>,
    marks: RwSignal<Vec<Mark>>,
    /// The word under the pointer.
    over: RefCell<Option<Range<usize>>>,
    on_card: Cell<bool>,
    /// Tell timers and answers whether what they were for still matters.
    typing: Cell<u64>,
    pointing: Cell<u64>,
    looking: Cell<u64>,
    marking: Cell<u64>,
    steps: RefCell<Vec<Step>>,
    /// Which numbers the titles in `map` have.
    numbered: Cell<Option<u64>>,
    /// Where brackets are that were put in for their openers.
    closers: RefCell<Vec<usize>>,
    /// The region that Ctrl+D chose as the word at the caret.
    gathered: Cell<Option<(usize, usize)>>,
}

fn at(offset: usize) -> Selection {
    Selection::caret(offset, CursorAffinity::Backward)
}

/// An edit made here, with the carets around it. Floem remembers those of its own
/// commands only, and after an undo would leave the caret where the edit began.
struct Step {
    before: State,
    after: State,
}

struct State {
    hash: u64,
    carets: CursorMode,
    /// Where the edit is in the text.
    place: Range<usize>,
}

/// No more edits than this are remembered.
const STEPS: usize = 200;

fn hash(editor: &Editor) -> u64 {
    let mut hasher = DefaultHasher::new();
    editor.doc().text().iter_chunks(..).for_each(|chunk| hasher.write(chunk.as_bytes()));
    hasher.finish()
}

/// Where a text is not what it was before. That is not always certain: of three
/// spaces, any can be the new one. Then it is all of them.
fn changed(before: &str, after: &str) -> Range<usize> {
    let alike = |pairs: &mut dyn Iterator<Item = (u8, u8)>| pairs.take_while(|(one, other)| one == other).count();
    let start = alike(&mut before.bytes().zip(after.bytes()));
    let end = after.len() - alike(&mut before.bytes().rev().zip(after.bytes().rev()));
    start.min(end)..start.max(end)
}

/// Keep what has every typed word in its name or its title.
fn narrow(items: &mut Vec<Item>, typed: &str) {
    let typed = typed.trim_start_matches(['\\', '@']).to_lowercase();
    items.retain(|item| {
        let (label, detail) = (item.label.to_lowercase(), item.detail.to_lowercase());
        typed.split_whitespace().all(|word| label.contains(word) || detail.contains(word))
    });
}

/// The same for Typst. `before` is what comes before the name.
fn completed_typst(item: &Item, naming: Option<Naming>, before: &str, rest: &str) -> (String, usize) {
    let text = &item.text;
    let ended = |mark: char| match rest.starts_with(mark) {
        true => (text.clone(), text.len() + 1),
        false => (format!("{text}{mark}"), text.len() + 1),
    };
    match naming {
        Some(Naming::File) => ended('"'),
        Some(_) if before.ends_with('<') => ended('>'),
        Some(_) => (text.clone(), text.len()),
        // It has its arguments already.
        None if rest.starts_with(['(', '[']) && item.caret.is_some() => {
            let name = text.find(['(', '[']).unwrap_or(text.len());
            (text[..name].to_owned(), name)
        }
        None => (text.clone(), item.caret.unwrap_or(text.len())),
    }
}

/// The names of functions and symbols that begin with what is typed come first.
/// Tinymist also has those in which its letters are somewhere, and says some twice.
fn sort_names(items: &mut Vec<Item>, typed: &str) {
    let typed = typed.trim_start_matches(['#', '.']).to_lowercase();
    items.retain(|item| !item.label.ends_with(".bracket") && !item.label.contains("(package)"));
    items.sort_by_key(|item| !item.label.to_lowercase().starts_with(&typed));
}

/// What takes the place of a name, and where the caret goes in it. `rest` is
/// what follows on the line.
fn completed(text: &str, naming: Option<Naming>, is_folder: bool, rest: &str) -> (String, usize) {
    if is_folder {
        return (format!("{text}/"), text.len() + 1);
    }
    if naming.is_some() {
        // Past the brace that is there, or that was missing.
        return match rest.chars().next() {
            Some('}') => (text.to_owned(), text.len() + 1),
            _ if rest.contains('}') => (text.to_owned(), text.len()),
            _ => (format!("{text}}}"), text.len() + 1),
        };
    }
    let name = text.trim_start_matches('\\');
    let braces = match name {
        _ if rest.trim_start().starts_with(['{', '[']) => "",
        _ if TAKE_TWO.contains(&name) => "{}{}",
        _ if TAKE_ONE.contains(&name) || syntax::naming(name).is_some() => "{}",
        _ => "",
    };
    (format!("{text}{braces}"), text.len() + usize::from(!braces.is_empty()))
}

/// What follows the opening of an environment, and where the caret goes in it.
fn body(opened: &Opened, ending: &str) -> (String, usize) {
    let inner = opened.inner();
    let body = format!("{ending}{inner}{ending}{}\\end{{{}}}", opened.indent, opened.name);
    (body, ending.len() + inner.len())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric()
}

/// The word at a caret, or the command, which is another one without its
/// backslash.
fn word_at(text: &str, caret: usize) -> Option<Range<usize>> {
    let start = caret - text[..caret].chars().rev().take_while(|c| is_word(*c)).map(char::len_utf8).sum::<usize>();
    let end = caret + text[caret..].chars().take_while(|c| is_word(*c)).map(char::len_utf8).sum::<usize>();
    let is_command = text[..start].ends_with('\\') && !syntax::is_escaped(text, start - 1);
    (start < end).then(|| start - usize::from(is_command)..end)
}

/// Where the text of a range comes next, going round at the end.
fn next_like(
    text: &str,
    like: Range<usize>,
    is_word_: bool,
    taken: impl Fn(&Range<usize>) -> bool,
) -> Option<Range<usize>> {
    let name = &text[like.clone()];
    let is_whole = |range: &Range<usize>| {
        let around = [text[..range.start].chars().next_back(), text[range.end..].chars().next()];
        !is_word_
            || (!around[1].is_some_and(is_word)
                && (name.starts_with('\\') || !around[0].is_some_and(|c| is_word(c) || c == '\\')))
    };
    let all = || text.match_indices(name).map(|(at, _)| at..at + name.len());
    let mut found = all().filter(|range| range.start >= like.end).chain(all().filter(|range| range.start < like.end));
    found.find(|range| is_whole(range) && !taken(range))
}

impl Writing {
    pub fn new(source: Weak<SourceView>, scope: Scope) -> Rc<Self> {
        Rc::new(Self {
            source,
            shell: RefCell::default(),
            origin: scope.create_rw_signal(Point::ZERO),
            caret: Cell::default(),
            edit: RefCell::default(),
            seen: Cell::default(),
            edited_at: Cell::default(),
            menu: scope.create_rw_signal(None),
            more: scope.create_rw_signal(None),
            map: RefCell::default(),
            card: scope.create_rw_signal(None),
            marks: scope.create_rw_signal(Vec::new()),
            over: RefCell::default(),
            on_card: Cell::default(),
            typing: Cell::default(),
            pointing: Cell::default(),
            looking: Cell::default(),
            marking: Cell::default(),
            steps: RefCell::default(),
            numbered: Cell::default(),
            closers: RefCell::default(),
            gathered: Cell::default(),
        })
    }

    /// The names in the open list.
    #[cfg(test)]
    pub fn offered(&self) -> Vec<String> {
        let names = |menu: &Menu| menu.items.iter().map(|item| item.label.clone()).collect();
        self.menu.with_untracked(|menu| menu.as_ref().map(names).unwrap_or_default())
    }

    #[cfg(test)]
    pub fn told(&self) -> Option<String> {
        self.card.with_untracked(|card| card.as_ref().map(|card| card.text.clone()))
    }

    /// Whoever has the window answers for the project.
    pub fn work_for(&self, shell: &Rc<Shell>) {
        self.shell.replace(Rc::downgrade(shell));
    }

    fn shell(&self) -> Option<Rc<Shell>> {
        self.shell.borrow().upgrade()
    }

    fn is_known(&self) -> bool {
        let knows = |path: &std::path::Path| Program::TexLab.knows(path) || Program::Tinymist.knows(path);
        self.source.upgrade().is_some_and(|source| knows(&source.file.path()))
    }

    /// Who knows the names in this text.
    fn names(&self) -> Option<Rc<Names>> {
        Some(self.shell()?.names_for(&self.source.upgrade()?.file.path()).clone())
    }

    fn kind(&self) -> Kind {
        self.source.upgrade().map_or(Kind::Other, |source| source.kind.get_untracked())
    }

    // Edits and moves

    /// Hear of an edit, before anything is shown of it.
    pub fn note_edit(&self, splices: &[Splice]) {
        self.edit.replace(Some(splices.to_vec()));
        self.edited_at.set(Some(Instant::now()));
        self.marking.set(self.marking.get() + 1);
        let mut log = ChangeLog::default();
        log.record(splices.to_vec());
        self.closers.borrow_mut().retain_mut(|at| {
            let moved = log.translate(*at..*at + 1, 0).map(|range| *at = range.start);
            moved.is_ok()
        });
        if self.marks.with_untracked(Vec::is_empty) {
            return;
        }
        self.marks.update(|marks| {
            marks.retain_mut(|mark| match log.translate(mark.range.clone(), 0) {
                Ok(range) => {
                    mark.range = range;
                    true
                }
                Err(_) => false,
            });
        });
    }

    /// See to what follows from an edit or a move of the caret.
    pub fn settle(self: &Rc<Self>) {
        let Some(source) = self.source.upgrade() else { return };
        let Some(editor) = source.editor() else { return };
        let caret = editor.cursor.with_untracked(Cursor::offset);
        let state = editor.doc().cache_rev().get_untracked();
        let same = self.seen.replace(state) == state;
        let edit = self.edit.take();
        // The caret moves a moment before an edit is told. That is no move.
        if edit.is_none() && !same {
            return;
        }
        let stayed = self.caret.replace(caret) == caret;
        match edit {
            Some(splices) => self.edited(&source.file.text(), &splices, caret),
            None if stayed => {}
            None => {
                self.close_menu();
                self.leave_brackets(&source.file.text(), caret);
            }
        }
    }

    /// A bracket that was put in is stepped over only while what is inside is
    /// being written.
    fn leave_brackets(&self, text: &str, caret: usize) {
        self.closers.borrow_mut().retain(|at| text.get(caret..*at).is_some_and(|inside| !inside.contains('\n')));
    }

    fn edited(self: &Rc<Self>, text: &str, splices: &[Splice], caret: usize) {
        self.dismiss_card();
        let single = if let [splice] = splices { Some(splice) } else { None };
        let inserted = single
            .filter(|splice| splice.range.start + splice.new_len <= text.len())
            .map(|splice| &text[splice.range.start..splice.range.start + splice.new_len]);
        let mut characters = inserted.unwrap_or_default().chars();
        let typing = match (characters.next(), characters.next()) {
            // A title has spaces, and prose has more of them.
            (Some(' '), None) => self
                .menu
                .with_untracked(|menu| menu.as_ref().is_some_and(|menu| menu.naming == Some(Naming::Reference))),
            (Some(c), None) => c.is_alphanumeric() || "\\{:-_./,@*+".contains(c),
            _ => matches!(inserted, Some("{}" | "\"\"")),
        };
        let deleting = single.is_some_and(|splice| splice.new_len == 0) && self.menu.with_untracked(Option::is_some);
        if typing || deleting { self.suggest(text, caret, false) } else { self.close_menu() }
    }

    /// Make one edit, which one undo takes back, and put the carets where they
    /// belong after it.
    fn put(&self, editor: &Editor, edits: &[(Range<usize>, String)], carets: Selection, kind: EditType) {
        let state = |place| State {
            hash: hash(editor),
            carets: editor.cursor.with_untracked(|cursor| cursor.mode.clone()),
            place,
        };
        let start = edits.iter().map(|(range, _)| range.start).min().unwrap_or_default();
        let end = edits.iter().map(|(range, _)| range.end).max().unwrap_or_default();
        let gone: usize = edits.iter().map(|(range, _)| range.len()).sum();
        let new: usize = edits.iter().map(|(_, text)| text.len()).sum();
        let before = state(start..end);
        Effect::batch(|| {
            let mut edits = edits.iter().map(|(range, text)| {
                (Selection::region(range.start, range.end, CursorAffinity::Backward), text.as_str())
            });
            editor.doc().edit(&mut edits, kind);
            editor.cursor.set(Cursor::new(CursorMode::Insert(carets), None, None));
        });
        let mut steps = self.steps.borrow_mut();
        steps.push(Step { before, after: state(start..end - gone + new) });
        let extra = steps.len().saturating_sub(STEPS);
        steps.drain(..extra);
    }

    /// Put the carets back after an undo or a redo of an edit made here. `before`
    /// is the text from before it. The same text can come back in other ways too,
    /// and then the change is somewhere else.
    pub fn undone(&self, editor: &Editor, is_redo: bool, before: &str) {
        let text = String::from(&editor.doc().text());
        if text == before {
            return;
        }
        let (now, place) = (hash(editor), changed(before, &text));
        let steps = self.steps.borrow();
        let mut states = steps.iter().rev().map(|step| if is_redo { &step.after } else { &step.before });
        let is_it =
            |state: &&State| state.hash == now && state.place.start <= place.end && place.start <= state.place.end;
        let carets = states.find(is_it).map(|state| state.carets.clone());
        drop(steps);
        if let Some(carets) = carets {
            editor.cursor.set(Cursor::new(carets, None, None));
        }
    }

    // Suggestions

    /// Offer what fits at the caret, if something is being named there.
    fn suggest(self: &Rc<Self>, text: &str, caret: usize, asked_for: bool) {
        let (Some(source), Some(shell)) = (self.source.upgrade(), self.shell()) else { return };
        let is_single = source.editor().is_some_and(|editor| {
            editor.cursor.with_untracked(|cursor| match &cursor.mode {
                CursorMode::Insert(selection) => selection.len() == 1 && selection.is_caret(),
                _ => false,
            })
        });
        let kind = source.kind.get_untracked();
        let context = if is_single && self.is_known() { markup::context(kind, text, caret) } else { Context::Nothing };
        let (word, naming) = match context {
            Context::Command(word) if word.len() > 1 || asked_for => (word, None),
            Context::Name { naming, word } if naming != Naming::Label => (word, Some(naming)),
            _ => return self.close_menu(),
        };
        let names = shell.names_for(&source.file.path()).clone();
        // What the sources say by themselves is known without a server.
        if names.is_blind().is_some() || (naming.is_none() && names.is_unavailable().is_some()) {
            self.close_menu();
            if asked_for {
                self.say_unavailable(caret..caret);
            }
            return;
        }
        // Until there is an answer, the names that are there already will do.
        let is_open = self.menu.try_update(|menu| {
            *menu = menu.take().filter(|menu| menu.word.start == word.start).and_then(|mut menu| {
                narrow(&mut menu.items, &text[word.clone()]);
                menu.word = word.clone();
                menu.selected = 0;
                menu.is_chosen = false;
                (!menu.items.is_empty()).then_some(menu)
            });
            menu.is_some()
        });
        let turn = self.typing.get() + 1;
        self.typing.set(turn);
        let numbered = Some(names.numbered());
        if naming == Some(Naming::Reference)
            && kind == Kind::Tex
            && (is_open != Some(true) || self.numbered.get() != numbered)
        {
            self.learn_titles(&names);
        }
        let (view, path) = (Rc::downgrade(self), source.file.path());
        let current = move || view.upgrade().filter(|view| view.typing.get() == turn);
        Timer::after(if asked_for { Duration::ZERO } else { TYPING }, move || {
            if current().is_none() {
                return;
            }
            names.ask(Query::Suggestions, &path, caret, move |reply| {
                let Some(view) = current() else { return };
                match reply {
                    Some(Reply::Suggestions(found)) => view.offer(found, word, naming, asked_for),
                    _ => {
                        view.close_menu();
                        if asked_for {
                            view.say_unavailable(caret..caret);
                        }
                    }
                }
            });
        });
    }

    /// Find out what the paper calls things now.
    fn learn_titles(self: &Rc<Self>, names: &Rc<Names>) {
        let numbered = Some(names.numbered());
        self.map.take();
        self.numbered.set(numbered);
        let (view, asked) = (Rc::downgrade(self), Rc::downgrade(names));
        names.map(move |map| {
            let (Some(view), Some(names)) = (view.upgrade(), asked.upgrade()) else { return };
            if view.numbered.get() != numbered {
                return;
            }
            if Some(names.numbered()) == numbered {
                view.map.replace(map);
                view.menu.update(|menu| menu.iter_mut().for_each(|menu| view.look_up(menu)));
            } else if view.menu.with_untracked(Option::is_some) && names.is_unavailable().is_none() {
                // A build ended meanwhile, and the list is still there to be read.
                view.learn_titles(&names);
            }
        });
    }

    /// Put the list away, and whatever may still come for it.
    pub fn close_menu(&self) {
        self.typing.set(self.typing.get() + 1);
        if self.menu.with_untracked(Option::is_some) {
            self.menu.set(None);
        }
    }

    fn offer(self: &Rc<Self>, found: Vec<Suggestion>, word: Range<usize>, naming: Option<Naming>, asked_for: bool) {
        let Some(source) = self.source.upgrade() else { return };
        let (text, caret) = (source.file.text(), word.end);
        let lines = Lines::of(&text);
        let mut items: Vec<Item> = found
            .into_iter()
            .filter_map(|one| {
                let range = lines.range(one.span);
                // What it would replace has to be the name at the caret.
                let is_here = word.start <= range.start && range.start <= caret && caret <= range.end;
                let is_name = !text.get(range.clone())?.contains(['\n', '{', '}']);
                (is_here && is_name).then(|| Item {
                    label: one.label,
                    detail: one.detail,
                    text: one.text,
                    caret: one.caret,
                    start: range.start,
                    after: range.end - caret,
                    more: one.more,
                })
            })
            .collect();
        // Of several words it looks for the last one only.
        if naming == Some(Naming::Citation) && text[word.clone()].contains(' ') {
            narrow(&mut items, &text[word.clone()]);
        }
        let is_typst = source.kind.get_untracked() == Kind::Typst;
        if is_typst && naming.is_none() {
            sort_names(&mut items, &text[word.clone()]);
        }
        // TexLab also finds what only resembles a title.
        if naming == Some(Naming::Reference) {
            let mut exact = items.clone();
            narrow(&mut exact, &text[word.clone()]);
            items = if exact.is_empty() { items } else { exact };
            // Words that are together in a title come before the same ones apart.
            let typed = text[word.clone()].to_lowercase();
            items.sort_by_key(|item| {
                !item.label.to_lowercase().contains(&typed) && !item.detail.to_lowercase().contains(&typed)
            });
        }
        // There is nothing to complete about a name that is all there.
        let is_whole = |item: &Item| text[item.start..caret + item.after] == item.text;
        if items.is_empty() || (items.len() == 1 && is_whole(&items[0]) && !asked_for) {
            return self.close_menu();
        }
        let mut menu = Menu { word, naming, items, selected: 0, is_chosen: false };
        self.look_up(&mut menu);
        self.menu.set(Some(menu));
        let is_late = |names: &Rc<Names>| self.numbered.get() != Some(names.numbered());
        let is_titled = naming == Some(Naming::Reference) && !is_typst;
        if let Some(names) = self.names().filter(|names| is_titled && is_late(names)) {
            self.learn_titles(&names);
        }
        self.look_closer();
    }

    /// Call things what the paper calls them. TexLab knows every document in the
    /// folder and may have taken a title from another one.
    fn look_up(&self, menu: &mut Menu) {
        const OUTSIDE: &str = "Not in this paper";
        let map = self.map.borrow();
        let is_in_paper = self.source.upgrade().is_some_and(|source| map.contains(&source.file.path()));
        if menu.naming != Some(Naming::Reference) || !is_in_paper {
            return;
        }
        for item in &mut menu.items {
            if let Some(title) = map.title(&item.text) {
                item.detail = title.to_owned();
            }
            if !map.has_label(&item.text) && !item.detail.starts_with(OUTSIDE) {
                item.detail =
                    if item.detail.is_empty() { OUTSIDE.into() } else { format!("{OUTSIDE}: {}", item.detail) };
            }
        }
        let selected = menu.items.get(menu.selected).cloned();
        menu.items.sort_by_key(|item| !map.has_label(&item.text));
        let place = menu.items.iter().position(|item| Some(item) == selected.as_ref());
        menu.selected = place.filter(|_| menu.is_chosen).unwrap_or(0);
    }

    fn select(self: &Rc<Self>, selected: usize) {
        self.menu.update(|menu| {
            if let Some(menu) = menu {
                (menu.selected, menu.is_chosen) = (selected, true);
            }
        });
        self.look_closer();
    }

    /// Ask for the whole reference of the selected citation.
    fn look_closer(self: &Rc<Self>) {
        let turn = self.looking.get() + 1;
        self.looking.set(turn);
        let item = self.menu.with_untracked(|menu| {
            let menu = menu.as_ref().filter(|menu| menu.naming == Some(Naming::Citation))?;
            menu.items.get(menu.selected).cloned()
        });
        let Some(Item { label, more: Some(more), .. }) = item else { return self.more.set(None) };
        let view = Rc::downgrade(self);
        let current = move || view.upgrade().filter(|view| view.looking.get() == turn);
        Timer::after(LOOKING, move || {
            let Some(view) = current() else { return };
            let (Some(names), Some(source)) = (view.names(), view.source.upgrade()) else { return };
            names.ask(Query::Details(more), &source.file.path(), 0, move |reply| {
                if let (Some(view), Some(Reply::Details(Some(text)))) = (current(), reply) {
                    view.more.set(Some((label, text)));
                }
            });
        });
    }

    fn accept(self: &Rc<Self>, index: usize) {
        let (Some(menu), Some(source)) = (self.menu.get_untracked(), self.source.upgrade()) else { return };
        self.close_menu();
        let Some(editor) = source.editor() else { return };
        let (Some(item), text) = (menu.items.get(index), source.file.text()) else { return };
        let caret = editor.cursor.with_untracked(Cursor::offset);
        let range = item.start..caret + item.after;
        // The menu goes with every edit it did not see, so this is only to be sure.
        let is_name = text.get(range.clone()).is_some_and(|name| !name.contains(['\n', '{', '}']));
        if caret != menu.word.end || !is_name || source.file.is_read_only() {
            return;
        }
        let rest = text[range.end..].lines().next().unwrap_or_default();
        let kind = source.kind.get_untracked();
        let is_folder = kind == Kind::Tex
            && menu.naming == Some(Naming::File)
            && self.is_folder(&text[menu.word.start..range.start], item);
        // A field of a bibliography is no command, whatever it is called.
        let is_plain = kind != Kind::Tex && menu.naming.is_none();
        let (mut new, mut within) = match is_plain {
            _ if kind == Kind::Typst => completed_typst(item, menu.naming, &text[..range.start], rest),
            true => (item.text.clone(), item.text.len()),
            false => completed(&item.text, menu.naming, is_folder, rest),
        };
        let mut to = range.end;
        let begin = text[..range.start].rfind("\\begin").filter(|_| menu.naming == Some(Naming::Environment));
        if begin.is_some_and(|begin| !syntax::has_end(&text, begin)) {
            // The rest of an environment that was just begun comes with its name.
            let after = format!("{}{new}{}", &text[..range.start], &text[range.end..]);
            if let Some(opened) = syntax::opened(&after, range.start + within, true) {
                if new.len() < within {
                    new.push('}');
                    to += 1;
                }
                let (body, inside) = body(&opened, source.file.line_ending);
                within = new.len() + inside;
                new.push_str(&body);
            }
        }
        let caret = range.start + within;
        // What is written next steps over the braces that came along.
        let line = new[within.min(new.len())..].lines().next().unwrap_or_default();
        let closing: &[char] = if kind == Kind::Typst { &[')', ']', '}'] } else { &['}'] };
        let braces: Vec<usize> = line.match_indices(closing).map(|(at, _)| caret + at).collect();
        self.put(&editor, &[(range.start..to, new)], at(caret), EditType::Completion);
        self.closers.borrow_mut().extend(braces);
        source.focus();
        let names_more = kind != Kind::Typst && menu.naming.is_none() && syntax::naming(&item.text).is_some();
        if is_folder || names_more {
            self.suggest_soon(caret);
        }
    }

    /// Offer what fits once an edit that was made here is over: the caret gets
    /// to its place only then.
    fn suggest_soon(self: &Rc<Self>, caret: usize) {
        let view = Rc::downgrade(self);
        Timer::next_frame(move || {
            let Some(view) = view.upgrade().filter(|view| view.caret.get() == caret) else { return };
            let Some(source) = view.source.upgrade() else { return };
            view.suggest(&source.file.text(), caret, false);
        });
    }

    /// Whether an item is a folder, which has more in it to choose from.
    fn is_folder(&self, before: &str, item: &Item) -> bool {
        let (Some(source), Some(shell)) = (self.source.upgrade(), self.shell()) else { return false };
        let main = shell.session.get_untracked().map(|session| session.paper.path());
        let places = [Some(source.file.path()), main];
        let mut folders = places.iter().flatten().filter_map(|path| path.parent());
        folders.any(|folder| folder.join(before).join(&item.text).is_dir())
    }

    // Typing

    /// The text with its editor, if something may be written in it, and what is
    /// selected.
    fn at_work(&self) -> Option<(Rc<SourceView>, Editor, Selection)> {
        let source = self.source.upgrade().filter(|source| !source.file.is_read_only())?;
        let editor = source.editor()?;
        let selection = editor.cursor.with_untracked(|cursor| match &cursor.mode {
            CursorMode::Insert(selection) => Some(selection.clone()),
            _ => None,
        })?;
        Some((source, editor, selection))
    }

    /// Give a bracket its other half, or step over one that has it. With several
    /// carets a character is only itself.
    fn typed(self: &Rc<Self>, typed: &str) -> bool {
        let mut characters = typed.chars();
        let (Some(c), None) = (characters.next(), characters.next()) else { return false };
        let kind = self.kind();
        let closing = markup::closer(kind, c);
        // A formula that is to stand alone has a space on both sides.
        let is_display = kind == Kind::Typst && c == ' ';
        if (closing.is_none() && !")]}".contains(c) && !is_display) || !self.is_known() {
            return false;
        }
        let Some((source, editor, selection)) = self.at_work() else { return false };
        let text = source.file.text();
        if let Some(closing) = closing
            && selection.regions().iter().all(|region| !region.is_caret())
        {
            let mut inside = Selection::new();
            let mut edits = Vec::new();
            for (index, region) in selection.regions().iter().enumerate() {
                let by = 2 * index + 1;
                edits.push((region.min()..region.min(), c.to_string()));
                edits.push((region.max()..region.max(), closing.to_string()));
                inside.add_region(SelRegion::new(region.start + by, region.end + by, region.affinity, None));
            }
            self.put(&editor, &edits, inside, EditType::Other);
            return true;
        }
        if selection.len() != 1 || !selection.is_caret() {
            return false;
        }
        let caret = selection.min_offset();
        let is_closer = self.closers.borrow().contains(&caret);
        if is_display {
            let is_empty = is_closer && text[..caret].ends_with('$') && text[caret..].starts_with('$');
            if is_empty {
                self.put(&editor, &[(caret..caret, "  ".into())], at(caret + 1), EditType::InsertChars);
                self.closers.borrow_mut().push(caret + 2);
            }
            return is_empty;
        }
        if closing == Some(c) && is_closer && text[caret..].starts_with(c) {
            self.closers.borrow_mut().retain(|at| *at != caret);
            editor.cursor.set(Cursor::new(CursorMode::Insert(at(caret + 1)), None, None));
            return true;
        }
        if let Some(closing) = closing {
            let is_empty_pair = text[caret..].starts_with(&format!("{c}{closing}"));
            if is_empty_pair && self.closers.borrow().contains(&(caret + 1)) {
                editor.cursor.set(Cursor::new(CursorMode::Insert(at(caret + 1)), None, None));
                return true;
            }
            if !markup::wants_closing(kind, &text, caret, c) {
                return false;
            }
            let pair = format!("{c}{closing}");
            self.put(&editor, &[(caret..caret, pair)], at(caret + 1), EditType::InsertChars);
            self.closers.borrow_mut().push(caret + 1);
            self.suggest_soon(caret + 1);
            return true;
        }
        if !self.closers.borrow().contains(&caret) {
            return false;
        }
        match text[caret..].chars().next() {
            Some(next) if next == c => {
                self.closers.borrow_mut().retain(|at| *at != caret);
                editor.cursor.set(Cursor::new(CursorMode::Insert(at(caret + 1)), None, None));
            }
            // An interval may be closed on one side only.
            Some(')' | ']') if c != '}' => {
                self.put(&editor, &[(caret..caret + 1, c.to_string())], at(caret + 1), EditType::InsertChars);
            }
            _ => return false,
        }
        true
    }

    /// Delete both halves of a pair that has nothing in it.
    fn delete_pair(&self) -> bool {
        let Some((source, editor, selection)) = self.at_work().filter(|_| self.is_known()) else { return false };
        if selection.len() != 1 || !selection.is_caret() {
            return false;
        }
        let (text, caret) = (source.file.text(), selection.min_offset());
        let before = text[..caret].chars().next_back();
        let closer = before.and_then(|before| markup::closer(self.kind(), before));
        let is_pair = closer.is_some_and(|closing| text[caret..].starts_with(closing));
        if !is_pair || syntax::is_escaped(&text, caret - 1) {
            return false;
        }
        self.put(&editor, &[(caret - 1..caret + 1, String::new())], at(caret - 1), EditType::Delete);
        true
    }

    /// Open the environment that was begun on this line, with its end below.
    fn open_environment(&self) -> bool {
        let Some((source, editor, selection)) = self.at_work() else { return false };
        if source.kind.get_untracked() != Kind::Tex || selection.len() != 1 || !selection.is_caret() {
            return false;
        }
        let caret = selection.min_offset();
        let Some(opened) = syntax::opened(&source.file.text(), caret, false) else { return false };
        let (body, within) = body(&opened, source.file.line_ending);
        self.put(&editor, &[(caret..caret, body)], at(caret + within), EditType::Other);
        true
    }

    /// Select the word at the caret, or what is selected once more where it comes
    /// next. A word that was found this way is looked for as a word.
    fn select_next(&self) {
        let Some(source) = self.source.upgrade() else { return };
        let Some(editor) = source.editor() else { return };
        let text = source.file.text();
        let CursorMode::Insert(mut selection) = editor.cursor.with_untracked(|cursor| cursor.mode.clone()) else {
            return;
        };
        let Some(last) = selection.last_inserted().copied() else { return };
        let next = if last.is_caret() {
            let Some(word) = word_at(&text, last.start) else { return };
            self.gathered.set(Some((word.start, word.end)));
            selection = Selection::new();
            word
        } else {
            let is_word = self.gathered.get() == Some((last.min(), last.max()));
            let taken = |range: &Range<usize>| {
                selection.regions().iter().any(|region| region.min() < range.end && range.start < region.max())
            };
            let found = next_like(&text, last.min()..last.max(), is_word, taken);
            let Some(found) = found else { return };
            self.gathered.set(is_word.then_some((found.start, found.end)));
            found
        };
        selection.add_region(SelRegion::new(next.start, next.end, CursorAffinity::Backward, None));
        self.close_menu();
        editor.cursor.set(Cursor::new(CursorMode::Insert(selection), None, None));
        bring_into_view(editor, next, 4);
    }

    /// Go back to one caret. Returns whether there were several.
    fn one_caret(&self) -> bool {
        let Some(editor) = self.source.upgrade().and_then(|source| source.editor()) else { return false };
        let last = editor.cursor.with_untracked(|cursor| match &cursor.mode {
            CursorMode::Insert(selection) if selection.len() > 1 => selection.last_inserted().map(|last| last.end),
            _ => None,
        });
        let Some(last) = last else { return false };
        editor.cursor.set(Cursor::new(CursorMode::Insert(at(last)), None, None));
        true
    }

    /// Replace stretches of the text at once. The caret stays with its text
    /// unless it is told where to go.
    pub fn replace(&self, edits: &[(Range<usize>, String)], caret: Option<usize>) {
        let Some((_, editor, selection)) = self.at_work().filter(|_| !edits.is_empty()) else { return };
        let moved = |offset: usize| {
            let mut log = ChangeLog::default();
            log.record(edits.iter().map(|(range, new)| Splice { range: range.clone(), new_len: new.len() }).collect());
            log.translate_offset(offset, 0, 1)
        };
        let caret = caret.unwrap_or_else(|| moved(selection.min_offset()));
        self.put(&editor, edits, at(caret), EditType::Other);
    }

    // Keys

    /// Use a key before the editor gets it. Returns whether it was used.
    pub fn key(self: &Rc<Self>, pressed: &KeyboardEvent) -> bool {
        if pressed.is_composing {
            return false;
        }
        let modifiers = pressed.modifiers;
        if modifiers.is_empty() && self.menu_key(&pressed.key) {
            shell::spend(&pressed.key);
            return true;
        }
        match &pressed.key {
            Key::Named(NamedKey::Escape) if self.card.with_untracked(Option::is_some) => self.dismiss_card(),
            Key::Named(NamedKey::Escape) => {
                return self.one_caret() || self.shell().is_some_and(|shell| shell.close_finder());
            }
            Key::Named(NamedKey::Enter) if modifiers.is_empty() => return self.open_environment(),
            Key::Named(NamedKey::Backspace) if modifiers.is_empty() => return self.delete_pair(),
            Key::Character(c) if (modifiers - Modifiers::SHIFT).is_empty() => return self.typed(c),
            Key::Character(c) if modifiers == Modifiers::CONTROL && c.eq_ignore_ascii_case("d") => self.select_next(),
            Key::Character(c) if modifiers == Modifiers::CONTROL && c == " " => {
                if let Some(source) = self.source.upgrade() {
                    self.suggest(&source.file.text(), self.caret.get(), true);
                }
            }
            _ => return false,
        }
        true
    }

    /// Use a key for the open list. Enter is a new line unless an item was gone
    /// to.
    fn menu_key(self: &Rc<Self>, key: &Key) -> bool {
        let open = self
            .menu
            .with_untracked(|menu| menu.as_ref().map(|menu| (menu.selected, menu.items.len(), menu.is_chosen)));
        let Some((selected, count, is_chosen)) = open else { return false };
        match key {
            Key::Named(NamedKey::ArrowDown) if !is_chosen && count == 1 => self.select(0),
            Key::Named(NamedKey::ArrowDown) => self.select((selected + 1) % count),
            Key::Named(NamedKey::ArrowUp) => self.select((selected + count - 1) % count),
            Key::Named(NamedKey::PageDown) => self.select((selected + ROWS).min(count - 1)),
            Key::Named(NamedKey::PageUp) => self.select(selected.saturating_sub(ROWS)),
            Key::Named(NamedKey::Tab) => self.accept(selected),
            Key::Named(NamedKey::Enter) if is_chosen => self.accept(selected),
            Key::Named(NamedKey::Enter) => {
                self.close_menu();
                return false;
            }
            Key::Named(NamedKey::Escape) => self.close_menu(),
            _ => return false,
        }
        true
    }

    // What is said about a word

    pub fn dismiss_card(&self) {
        self.pointing.set(self.pointing.get() + 1);
        self.on_card.set(false);
        if self.card.with_untracked(Option::is_some) {
            self.card.set(None);
        }
    }

    /// Say something about a part of the text, until the next edit or key.
    pub fn say(&self, about: Range<usize>, text: impl Into<String>) {
        self.dismiss_card();
        self.card.set(Some(Card { about, text: text.into(), ..Card::default() }));
    }

    /// If the server is why there is no answer, say so and offer to start it.
    pub fn say_unavailable(&self, about: Range<usize>) {
        let Some(reason) = self.names().and_then(|names| names.is_unavailable()) else { return };
        self.dismiss_card();
        self.card.set(Some(Card { about, text: reason, retry: true, ..Card::default() }));
    }

    fn retry(self: &Rc<Self>) {
        let (Some(names), Some(source)) = (self.names(), self.source.upgrade()) else { return };
        self.dismiss_card();
        names.retry();
        source.focus();
        self.suggest(&source.file.text(), self.caret.get(), true);
    }

    /// Put away what a server said that is gone.
    pub fn forget_server(self: &Rc<Self>) {
        self.close_menu();
        self.report(Vec::new());
    }

    /// The offset at a point of the pane, if there is text.
    pub fn offset_at(&self, point: Point) -> Option<usize> {
        popup::offset_at(&self.source.upgrade()?.editor()?, self.origin.get_untracked(), point)
    }

    pub fn pointer_moved(self: &Rc<Self>, point: Point, pressed: bool) {
        let Some(source) = self.source.upgrade().filter(|_| self.is_known()) else { return };
        let over = if pressed { None } else { self.offset_at(point) };
        let text = source.file.text();
        let over = over.and_then(|offset| {
            let kind = source.kind.get_untracked();
            let thing = if kind.is_manuscript() { markup::thing_at(kind, &text, offset) } else { None };
            // Something wrong can be where there is no name.
            let marked = || {
                self.marks.with_untracked(|marks| {
                    let there = marks.iter().find(|mark| mark.range.start <= offset && offset < mark.range.end);
                    there.map(|mark| mark.range.clone())
                })
            };
            Some((offset, thing.or_else(marked)?))
        });
        let word = over.as_ref().map(|(_, word)| word.clone());
        if *self.over.borrow() == word {
            return;
        }
        self.over.replace(word);
        let turn = self.pointing.get() + 1;
        self.pointing.set(turn);
        let still = {
            let view = Rc::downgrade(self);
            move || view.upgrade().filter(|view| view.pointing.get() == turn)
        };
        let gone = still.clone();
        Timer::after(CROSSING, move || {
            if let Some(view) = gone().filter(|view| !view.on_card.get()) {
                view.card.set(None);
            }
        });
        if let Some((offset, word)) = over {
            Timer::after(HOVER, move || {
                if let Some(view) = still().filter(|view| view.menu.with_untracked(Option::is_none)) {
                    view.explain(&source, offset, word, still.clone());
                }
            });
        }
    }

    /// Say what is known about a word: first what is wrong with it, then what
    /// is known of its name. Where there is nothing, nothing appears.
    fn explain(
        &self,
        source: &Rc<SourceView>,
        offset: usize,
        word: Range<usize>,
        still: impl Fn() -> Option<Rc<Self>> + 'static,
    ) {
        let problems: Vec<_> = self.marks.with_untracked(|marks| {
            let there = marks.iter().filter(|mark| mark.range.start <= offset && offset < mark.range.end);
            there.map(|mark| (mark.severity, mark.text.clone())).collect()
        });
        if !problems.is_empty() {
            let about = word.clone();
            self.card.set(Some(Card { about, problems: problems.clone(), ..Card::default() }));
        }
        let Some(names) = self.names().filter(|_| source.kind.get_untracked().is_manuscript()) else { return };
        names.ask(Query::Hover, &source.file.path(), offset, move |reply| {
            if let (Some(view), Some(Reply::Hover(Some(text)))) = (still(), reply)
                && !text.trim().is_empty()
            {
                view.card.set(Some(Card { about: word, problems, text, retry: false }));
            }
        });
    }

    // What is wrong

    /// Take what TexLab found, once typing rests.
    pub fn report(self: &Rc<Self>, problems: Vec<Problem>) {
        let Some(source) = self.source.upgrade() else { return };
        let since = self.edited_at.get().map_or(REST, |at| at.elapsed());
        if problems.is_empty() {
            return self.mark(Vec::new());
        }
        // It has no version. What is about the text before the last edit is
        // followed by what is about the text after it.
        if since < LATE {
            return;
        }
        let text = source.file.text();
        let lines = Lines::of(&text);
        self.mark(problems.into_iter().map(|one| (lines.range(one.span), one.is_error, one.text)).collect());
    }

    /// Mark what is wrong in the text as it is now, once typing rests: where, whether
    /// it is an error, and what to say of it.
    pub fn mark(self: &Rc<Self>, wrong: Vec<(Range<usize>, bool, String)>) {
        let since = self.edited_at.get().map_or(REST, |at| at.elapsed());
        let severity = |is_error| if is_error { Severity::Error } else { Severity::Warning };
        let mark = |(range, is_error, text)| Mark { range, severity: severity(is_error), text };
        let marks: Vec<Mark> = wrong.into_iter().map(mark).filter(|mark| !mark.range.is_empty()).collect();
        let turn = self.marking.get() + 1;
        self.marking.set(turn);
        if marks.is_empty() || since >= REST {
            if !(marks.is_empty() && self.marks.with_untracked(Vec::is_empty)) {
                self.marks.set(marks);
            }
            return;
        }
        let view = Rc::downgrade(self);
        Timer::after(REST.saturating_sub(since), move || {
            if let Some(view) = view.upgrade().filter(|view| view.marking.get() == turn) {
                view.marks.set(marks);
            }
        });
    }

    /// Mark what was looked for in this file.
    pub fn paint_matches(&self, cx: &mut PaintCx, editor: &Editor) {
        let (Some(shell), Some(source)) = (self.shell(), self.source.upgrade()) else { return };
        let found = shell.finder.found.get();
        if found.ranges.is_empty() || !found.is_of(&source) {
            return;
        }
        popup::each_row(editor, self.origin.get(), |row| {
            let first = found.ranges.partition_point(|range| range.end < row.interval.start);
            for range in found.ranges[first..].iter().take_while(|range| range.start <= row.interval.end) {
                if let Some((from, to)) = row.span(range) {
                    let band = row.rect(from - 1.0, to + 1.0).inset(-1.0).to_rounded_rect(3.0);
                    cx.fill(&band, theme::warning().border.with_alpha(0.55), 0.0);
                }
            }
        });
    }

    /// Draw a line under what is wrong.
    pub fn paint(&self, cx: &mut PaintCx, editor: &Editor) {
        // A name that is being chosen is not wrong yet.
        let word = self.menu.with(|menu| menu.as_ref().map(|menu| menu.word.clone()));
        let is_being_typed = |mark: &Mark| {
            word.as_ref().is_some_and(|word| mark.range.start <= word.end && word.start <= mark.range.end)
        };
        let mut marks = self.marks.get();
        marks.retain(|mark| !is_being_typed(mark));
        if marks.is_empty() {
            return;
        }
        popup::each_row(editor, self.origin.get(), |row| {
            for mark in marks.iter().rev() {
                let Some((from, to)) = row.span(&mark.range) else { continue };
                let tone = if mark.severity == Severity::Error { theme::danger() } else { theme::warning() };
                cx.stroke(&wave(from, to, row.y + row.height - 2.5), tone.text, &Stroke::new(1.0));
            }
        });
    }

    /// The corner of the pane from which what lies over it is placed.
    pub fn moved_to(&self, origin: Point) {
        self.origin.set(origin);
    }

    pub fn origin(&self) -> Point {
        self.origin.get()
    }

    pub fn origin_now(&self) -> Point {
        self.origin.get_untracked()
    }

    fn beside(&self, about: usize, width: f64, height: f64) -> Point {
        let (Some(source), Some(shell)) = (self.source.upgrade(), self.shell()) else { return Point::ZERO };
        let Some(editor) = source.editor() else { return Point::ZERO };
        popup::beside(&editor, about, self.origin.get(), shell.lean.window.get(), Size::new(width, height))
    }

    /// Put away what is beside a text that moves or gives the keyboard away.
    pub fn put_away(&self) {
        self.dismiss_card();
        self.close_menu();
    }
}

pub fn menu(view: &Rc<Writing>) -> impl IntoView + use<> {
    let (menu, more) = (view.menu, view.more);
    // Only as much of the list as fits, around what is selected.
    let shown = Memo::new(move |_| {
        menu.with(|menu| {
            let Some(menu) = menu else { return Vec::new() };
            let first = (menu.selected + 1).saturating_sub(ROWS.div_ceil(2) + 1);
            let first = first.min(menu.items.len().saturating_sub(ROWS));
            let rows = menu.items.iter().enumerate().skip(first).take(ROWS);
            let looks = |index| (index == menu.selected, menu.is_chosen);
            rows.map(|(index, item)| (index, item.clone(), looks(index))).collect::<Vec<_>>()
        })
    });
    let has_foot =
        Memo::new(move |_| menu.with(|menu| menu.as_ref().is_some_and(|menu| menu.naming == Some(Naming::Citation))));
    let accepting = view.clone();
    let rows = Stack::vertical()
        .children(move || {
            let row = |(index, item, looks): (usize, Item, (bool, bool))| row(&accepting, index, &item, looks);
            shown.get().into_iter().map(row).collect::<Vec<_>>()
        })
        .style(|s| s.width_full());
    // The place for it is there from the start, so nothing jumps.
    let foot = crate::widgets::text(move || {
        let selected =
            menu.with(|menu| menu.as_ref().and_then(|menu| Some(menu.items.get(menu.selected)?.label.clone())));
        more.with(|more| {
            more.as_ref().filter(|(label, _)| Some(label) == selected.as_ref()).map(|(_, text)| text.clone())
        })
        .unwrap_or_default()
    })
    .style(move |s| {
        s.width_full()
            .height(FOOT)
            .items_start()
            .padding_horiz(8.0)
            .padding_top(7.0)
            .margin_top(4.0)
            .border_top(1.0)
            .border_color(theme::border_subtle())
            .color(theme::muted())
            .font_size(12.0)
            .line_height(1.4)
            .text_wrap()
            .apply_if(!has_foot.get(), |s| s.hide())
    });
    let place = view.clone();
    let list = Stack::vertical().children((rows, foot)).accessible_label("Suggestions");
    Overlay::new().children(list.style(move |s| {
        let s = s.absolute().width(WIDTH).padding(4.0).border_radius(9.0).background(theme::raised());
        let s = s.ring(theme::border_strong().with_alpha(0.45)).floating().font_family(theme::SANS.to_owned());
        let Some(start) = menu.with(|menu| menu.as_ref().map(|menu| menu.word.start)) else { return s.hide() };
        let foot = if has_foot.get() { FOOT + 4.0 } else { 0.0 };
        let at = place.beside(start, WIDTH, shown.with(Vec::len) as f64 * ROW + 10.0 + foot);
        s.inset_left(at.x - 12.0).inset_top(at.y)
    }))
}

/// A name and what it stands for. The one that was gone to is marked more than
/// the one that Tab would take.
fn row(view: &Rc<Writing>, index: usize, item: &Item, (selected, chosen): (bool, bool)) -> impl IntoView + use<> {
    let view = view.clone();
    Stack::horizontal()
        .children((
            Label::new(item.label.clone()).style(|s| {
                s.font_family(theme::MONO.to_owned())
                    .font_size(12.5)
                    .color(theme::text())
                    .max_width(60.pct())
                    .min_width(0.0)
                    .text_ellipsis()
            }),
            Label::new(item.detail.clone()).style(|s| {
                s.color(theme::muted())
                    .font_size(12.0)
                    .flex_grow(1.0)
                    .flex_basis(0.0)
                    .min_width(0.0)
                    .justify_end()
                    .text_ellipsis()
            }),
        ))
        .on_event_stop(listener::PointerDown, move |_, _| view.accept(index))
        .style(move |s| {
            s.width_full()
                .height(ROW)
                .gap(14.0)
                .padding_horiz(8.0)
                .items_center()
                .border_radius(5.0)
                .apply_if(selected && chosen, |s| s.background(theme::accent_strong()))
                .apply_if(selected && !chosen, |s| s.background(theme::active()))
                .apply_if(!selected, |s| s.hover(|s| s.background(theme::hover())))
        })
}

pub fn card(view: &Rc<Writing>) -> impl IntoView + use<> {
    let card = view.card;
    let height = RwSignal::new(60.0);
    let again = view.clone();
    let content = Stack::vertical()
        .children(move || {
            let Some(card) = card.get() else { return Vec::new() };
            let ruled = !card.problems.is_empty() && !card.text.is_empty();
            let mut views: Vec<_> =
                card.problems.iter().map(|(severity, text)| hover::message(*severity, text)).collect();
            views.extend(ruled.then(hover::rule));
            views.extend(hover::view(&card.text));
            if card.retry {
                let again = again.clone();
                let act = move || again.retry();
                let retry = button(None, || "Retry".into(), Emphasis::Plain, || true, act);
                views.push(Stack::horizontal().children(retry).into_any());
            }
            views
        })
        .on_event_cont(listener::LayoutChanged, move |_, e| height.set(e.new_box.height()))
        .style(|s| s.width_full().gap(8.0).padding(12.0));
    let (entered, left, place) = (view.clone(), view.clone(), view.clone());
    let framed = quiet_scroll(Scroll::new(content))
        .on_event_cont(listener::PointerEnter, move |_, _| entered.on_card.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| {
            left.on_card.set(false);
            left.dismiss_card();
        })
        .style(move |s| {
            let s = s.absolute().max_height(hover::HEIGHT).border_radius(9.0);
            let s = s.background(theme::raised()).ring(theme::border_strong().with_alpha(0.45)).floating();
            let about = card.with(|card| card.as_ref().map(|card| (card.about.start, card.width())));
            let Some((about, width)) = about else { return s.hide() };
            let s = s.width(width);
            let at = place.beside(about, width, height.get().min(hover::HEIGHT));
            s.inset_left(at.x).inset_top(at.y)
        });
    Overlay::new().children(framed)
}

const CARD: f64 = 430.0;

impl Card {
    /// Room for the longest line, so that a few words have no more than they need.
    fn width(&self) -> f64 {
        const LETTER: f64 = 7.6;
        let texts = self.problems.iter().map(|(_, text)| text.as_str()).chain([self.text.as_str()]);
        let longest = texts.flat_map(str::lines).map(|line| line.chars().count()).max().unwrap_or(0);
        (longest as f64 * LETTER + 52.0).clamp(130.0, CARD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_gets_the_brace_it_needs_and_no_second_one() {
        let reference = |rest| completed("prop:closed", Some(Naming::Reference), false, rest);
        assert_eq!(reference("} on the closed interval"), ("prop:closed".into(), 12));
        assert_eq!(reference(" on the closed interval"), ("prop:closed}".into(), 12));
        // One of several.
        assert_eq!(reference(", prop:open}"), ("prop:closed".into(), 11));
        assert_eq!(completed("chapters", Some(Naming::File), true, "}"), ("chapters/".into(), 9));
    }

    #[test]
    fn the_same_word_is_found_as_a_word_and_the_same_text_anywhere() {
        let text = "x in \\max x, \\in xx x";
        let word = word_at(text, 1).unwrap();
        assert_eq!(word, 0..1);
        assert_eq!(next_like(text, 0..1, true, |_| false), Some(10..11));
        assert_eq!(next_like(text, 0..1, false, |_| false), Some(8..9));
        // It goes round, and ends when all are taken.
        assert_eq!(next_like(text, 20..21, true, |range| range.start == 20), Some(0..1));
        assert_eq!(next_like(text, 0..1, true, |_| true), None);
        assert_eq!(&text[word_at(text, 15).unwrap()], "\\in");
        assert_eq!(word_at("a  b", 2), None);
    }

    #[test]
    fn an_undo_is_known_by_the_place_it_changes() {
        assert_eq!(changed("one two", "one two three"), 7..13);
        assert_eq!(changed("one(x)two", "onetwo"), 3..3);
        // Which of them is gone cannot be told.
        assert_eq!(changed("one x two", "one two"), 3..4);
        assert_eq!(changed("a((((b", "a(((b"), 1..4);
        assert_eq!(changed("é", "è"), 1..2);
    }

    #[test]
    fn an_environment_keeps_its_indent_and_the_line_endings_of_the_file() {
        let opened = Opened { name: "proof".into(), indent: "  ".into() };
        assert_eq!(body(&opened, "\r\n"), ("\r\n    \r\n  \\end{proof}".into(), 6));
    }

    #[test]
    fn a_command_gets_braces_only_if_it_takes_something() {
        let command = |name, rest| completed(name, None, false, rest);
        assert_eq!(command("alpha", " + 1"), ("alpha".into(), 5));
        assert_eq!(command("ref", ""), ("ref{}".into(), 4));
        assert_eq!(command("frac", ""), ("frac{}{}".into(), 5));
        assert_eq!(command("emph", "{word}"), ("emph".into(), 4));
    }
}
