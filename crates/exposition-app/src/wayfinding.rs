//! Ways through the sources of a paper: from a name to where it is defined, to
//! where it is used, back to where the caret was, and from a line of the source
//! to its place on the page.
//!
//! The way back is one of source places. The reader of the pages keeps its own,
//! and nothing here but `show_in_manuscript` moves the pages.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use exposition_workspace::files;
use exposition_workspace::language::session::{Place, Query, Reply};
use exposition_workspace::lean::positions::{Lines, Position, Span};
use exposition_workspace::markup;
use exposition_workspace::passage;
use exposition_workspace::project::Kind;
use exposition_workspace::research::shelf;
use exposition_workspace::tex::{Build, PageSpan, Source, SourceSpan, formula, statement};
use floem::ViewId;
use floem::kurbo::Point;
use floem::prelude::*;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use floem::views::editor::command::Command;
use floem::views::editor::core::command::EditCommand;

use crate::menu::Menu;
use crate::names::{Entry, Map, PROOF, Part, RESULT, SECTION};
use crate::places::{Hit, Sort};
use crate::reader::reference::Reference;
use crate::reader::{self, Shown, is_same};
use crate::shell::{Region, Shell};
use crate::source::{Left, SourceView};
use crate::sources::CHANGED;
use crate::statements::{is_definition, is_in, tally};

/// No way back is longer than this.
const LONGEST: usize = 100;
/// A tab that was hidden needs its size back before it can scroll.
const UNFOLDING: Duration = Duration::from_millis(40);

/// A place in a source, as it was left.
#[derive(Clone)]
struct Written {
    path: PathBuf,
    /// Tells whether `revision` is still one of the same document.
    document: String,
    revision: u64,
    selected: Range<usize>,
    left: Left,
}

/// A place in a paper by someone else, as it was left.
#[derive(Clone)]
struct Read {
    path: PathBuf,
    /// The version of the file and where one was in it, once it is shown.
    place: Option<(String, reader::Place)>,
}

#[derive(Clone)]
enum Whereabouts {
    Written(Written),
    Read(Read),
}

/// Where one was, and how the window was then.
#[derive(Clone)]
struct Spot {
    place: Whereabouts,
    region: Option<Region>,
    /// Whether the conversation was not in the place of the tabs.
    is_revealed: bool,
    /// It was left for a paper that was seen beside it. Going there and back is no step of the way, so there is only
    /// one such spot, and it leads only from the one to the other.
    is_beside: bool,
}

/// Where a statement was left for its proof, and how the window was then.
#[derive(Clone)]
pub struct BeforeProof {
    spot: Option<Spot>,
    region: Option<Region>,
    front: Option<PathBuf>,
    is_revealed: bool,
}

/// Where one was before each jump, and before each step back.
#[derive(Default)]
pub struct Trail {
    back: Vec<Spot>,
    forward: Vec<Spot>,
}

/// Which ways there are out of what is in front.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Ways {
    pub back: bool,
    pub forward: bool,
    /// To where something was being written.
    pub writing: bool,
}

impl Spot {
    fn is_written(&self) -> bool {
        matches!(self.place, Whereabouts::Written(_))
    }
}

/// Leave out what one only looked at from beside, now that one is back there.
fn pass_over(way: &mut Vec<Spot>, is_writing: bool) {
    way.retain(|spot| !spot.is_beside || spot.is_written() != is_writing);
}

/// Have this spot be the next one on a way.
fn add(way: &mut Vec<Spot>, spot: Spot) {
    if spot.is_beside {
        way.retain(|other| !other.is_beside);
    } else {
        // Whoever goes on from the paper has taken a step to it.
        pass_over(way, spot.is_written());
        way.iter_mut().for_each(|other| other.is_beside = false);
    }
    way.push(spot);
    way.drain(..way.len().saturating_sub(LONGEST));
}

impl Trail {
    fn ways(&self) -> Ways {
        let (back, forward) = (!self.back.is_empty(), !self.forward.is_empty());
        Ways { back, forward, writing: self.back.iter().any(Spot::is_written) }
    }
}

/// What a step leads to.
enum Arrival {
    Source(Rc<SourceView>),
    Paper,
}

/// The name at an offset, or the one that ends there, with its brace or without.
fn name_at(kind: Kind, text: &str, offset: usize) -> Option<Range<usize>> {
    let ends = if kind == Kind::Typst { ['>', '"'] } else { ['}', '}'] };
    let before = text[..offset].strip_suffix(ends).unwrap_or(&text[..offset]);
    let places = [offset, offset.saturating_sub(1), before.len().saturating_sub(1)];
    places.into_iter().filter(|at| text.is_char_boundary(*at)).find_map(|at| markup::thing_at(kind, text, at))
}

/// What to say of a name that no file defines.
fn not_found(kind: Kind, text: &str, word: &Range<usize>) -> String {
    let name = text.get(word.clone()).unwrap_or_default();
    let is_label = text.get(..word.start).is_some_and(|before| before.ends_with(['@', '<']));
    if kind == Kind::Typst && is_label {
        // Only the compiler knows the labels that a function makes.
        return format!("No file has the label `<{name}>`. A function of the paper may make it.");
    }
    format!("Nothing in this project defines `{name}`.")
}

/// The line around an offset, without its ending.
fn line_at(text: &str, offset: usize) -> Range<usize> {
    let start = text[..offset].rfind('\n').map_or(0, |end| end + 1);
    start..start + text[start..].lines().next().unwrap_or_default().len()
}

/// The definition to go to. One document names a thing once, but a folder may
/// hold several documents that share a chapter, and then the paper being built
/// decides. `None` when it cannot.
fn choose<'a>(places: &'a [Place], own: &Path, map: &Map) -> Option<&'a Place> {
    let mut inside = places.iter().filter(|_| map.contains(own)).filter(|place| map.contains(&place.file));
    match (inside.next(), inside.next(), places) {
        (Some(one), None, _) => Some(one),
        (None, _, [one]) => Some(one),
        _ => None,
    }
}

/// The line of a typeset text that is now the line `now`, if it is unchanged.
fn typeset_line(
    typeset: &str,
    now: &Range<usize>,
    follow: impl Fn(Range<usize>) -> Option<Range<usize>>,
) -> Option<Range<usize>> {
    let starts: Vec<usize> = std::iter::once(0).chain(typeset.match_indices('\n').map(|(at, _)| at + 1)).collect();
    let mut lines = starts.into_iter().map(|start| line_at(typeset, start));
    lines.find(|line| follow(line.clone()).as_ref() == Some(now))
}

/// The files that places are in, each once. Those that are not open are read from
/// disk, which is not for the interface thread.
struct Texts(HashMap<PathBuf, Option<String>>);

impl Texts {
    fn read(self) -> HashMap<PathBuf, String> {
        let read = |(path, open): (PathBuf, Option<String>)| {
            let text = open.or_else(|| Some(files::load(&path).ok()?.text))?;
            Some((path, text))
        };
        self.0.into_iter().filter_map(read).collect()
    }
}

/// Where the lines of each text are.
fn lines_of(texts: &HashMap<PathBuf, String>) -> HashMap<&Path, Lines<'_>> {
    texts.iter().map(|(path, text)| (path.as_path(), Lines::of(text))).collect()
}

impl Shell {
    /// Who goes on with something else does not wait for an answer any more. It
    /// would take the keyboard away from what is being written.
    pub fn withdraw(&self, pressed: &KeyboardEvent) {
        use NamedKey::{Alt, AltGraph, CapsLock, Control, Meta, Shift};
        if !matches!(pressed.key, Key::Named(Alt | AltGraph | CapsLock | Control | Meta | Shift)) {
            self.next_turn();
        }
    }

    fn texts_of<'a>(&self, files: impl Iterator<Item = &'a PathBuf>) -> Texts {
        let mut texts = HashMap::new();
        for file in files {
            if !texts.contains_key(file) {
                texts.insert(file.clone(), self.sources.text_of(file));
            }
        }
        Texts(texts)
    }

    /// Keys for the source that has the keyboard. Returns whether it was one.
    pub fn source_key(self: &Rc<Self>, focused: Option<ViewId>, pressed: &KeyboardEvent) -> bool {
        const BOTH: Modifiers = Modifiers::CONTROL.union(Modifiers::SHIFT);
        let modifiers = pressed.modifiers;
        if let Key::Character(c) = &pressed.key
            && modifiers == BOTH
            && self.sources.folder.with_untracked(Option::is_some)
        {
            match c.to_lowercase().as_str() {
                "f" => {
                    self.search_project(String::new());
                    return true;
                }
                "m" => {
                    self.find_formula();
                    return true;
                }
                "c" if self.source_with_keyboard().is_some() => {
                    self.find_citation();
                    return true;
                }
                _ => {}
            }
        }
        if self.lean_key(pressed) {
            return true;
        }
        let Some(source) = self.source_with_keyboard() else {
            // A hit in Lean was gone to from a source.
            let is_back = pressed.key == Key::Named(NamedKey::ArrowLeft) && modifiers == Modifiers::ALT;
            let is_lean = Effect::untrack(|| self.lean.front_file()).is_some();
            let is_lean = is_lean && self.lean.trail.with_untracked(Vec::is_empty);
            if is_back && is_lean && self.is_in_tabs() {
                self.step_trail(false);
            }
            return is_back && is_lean && self.is_in_tabs();
        };
        let key = match &pressed.key {
            Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        match (key.as_str(), &pressed.key) {
            ("f", _) if modifiers == Modifiers::CONTROL => self.open_finder(&source, false),
            ("h", _) if modifiers == Modifiers::CONTROL => self.open_finder(&source, true),
            ("g", _) if modifiers == Modifiers::CONTROL => self.ask_for_line(&source),
            ("l", _) if modifiers == BOTH && source.kind.get_untracked().is_manuscript() => {
                self.proof_at_caret(&source)
            }
            ("o", _) if modifiers == BOTH && source.kind.get_untracked().is_manuscript() => self.outline(&source),
            (_, Key::Named(NamedKey::F3)) if modifiers.is_empty() => self.find_next(&source, true),
            (_, Key::Named(NamedKey::F3)) if modifiers == Modifiers::SHIFT => self.find_next(&source, false),
            _ if source.has_keyboard(focused) => return self.caret_key(&source, pressed),
            _ => return false,
        }
        true
    }

    fn caret_key(self: &Rc<Self>, source: &Rc<SourceView>, pressed: &KeyboardEvent) -> bool {
        let (caret, modifiers) = (source.caret(), pressed.modifiers);
        match &pressed.key {
            Key::Named(NamedKey::F12) if modifiers.is_empty() => self.follow_name(source, caret),
            Key::Named(NamedKey::F12) if modifiers == Modifiers::CONTROL => self.open_cited(source, caret),
            Key::Named(NamedKey::F12) if modifiers == Modifiers::SHIFT => self.find_references(source, caret),
            Key::Named(NamedKey::ArrowLeft) if modifiers == Modifiers::ALT => self.step_trail(false),
            Key::Named(NamedKey::ArrowRight) if modifiers == Modifiers::ALT => self.step_trail(true),
            Key::Named(NamedKey::Enter) if modifiers == Modifiers::CONTROL => self.show_in_manuscript(source),
            _ => return false,
        }
        true
    }

    /// What can be done with the text under the pointer.
    pub fn source_menu(self: &Rc<Self>, source: &Rc<SourceView>, at: Point) {
        let edit = |command: EditCommand| {
            let source = source.clone();
            move |_: &Rc<Self>| {
                if let Some(editor) = source.editor() {
                    editor.doc().run_command(&editor, &Command::Edit(command.clone()), None, Modifiers::empty());
                    source.focus();
                }
            }
        };
        let on = |act: fn(&Rc<Self>, &Rc<SourceView>)| {
            let source = source.clone();
            move |shell: &Rc<Self>| act(shell, &source)
        };
        let mut menu = Menu::default();
        let kind = source.kind.get_untracked();
        let is_bib = shelf::is_bib(&source.file.path());
        if self.sources.folder.with_untracked(Option::is_some) && (kind.is_manuscript() || is_bib) {
            let label = if is_bib { "Add a paper…" } else { "Cite a paper…" };
            menu = menu.row(label, "Ctrl+Shift+C", Self::find_citation);
        }
        if self.cites(source, source.caret()) {
            menu = menu.row("Open the paper", "Ctrl+F12", on(|shell, source| shell.open_cited(source, source.caret())));
            menu = menu
                .row("Link another PDF…", "", on(|shell, source| shell.relink_cited(source, source.caret())))
                .rule();
        }
        if kind.is_manuscript() {
            if name_at(kind, &source.file.text(), source.caret()).is_some() {
                menu =
                    menu.row("Go to definition", "F12", on(|shell, source| shell.follow_name(source, source.caret())));
                menu = menu.row(
                    "Find references",
                    "Shift+F12",
                    on(|shell, source| shell.find_references(source, source.caret())),
                );
            }
            if kind == Kind::Tex && formula::around(&source.file.text(), &source.selected()).is_some() {
                menu = menu.row("Find this formula", "Ctrl+Shift+M", Self::find_formula);
            }
            menu = self.proof_rows(menu, source);
            menu = menu.row("Show in manuscript", "Ctrl+Enter", on(Self::show_in_manuscript));
            menu = menu.row("Outline", "Ctrl+Shift+O", on(Self::outline));
        }
        menu = menu.row("Find and replace", "Ctrl+H", on(|shell, source| shell.open_finder(source, true))).rule();
        menu = menu.row("Cut", "Ctrl+X", edit(EditCommand::ClipboardCut));
        menu = menu.row("Copy", "Ctrl+C", edit(EditCommand::ClipboardCopy));
        menu = menu.row("Paste", "Ctrl+V", edit(EditCommand::ClipboardPaste));
        self.show_menu(menu, at);
    }

    // The way back

    fn spot(&self) -> Option<Spot> {
        let written = |source: Rc<SourceView>| {
            Whereabouts::Written(Written {
                path: source.file.path(),
                document: source.file.document_id.clone(),
                revision: source.file.log().revision(),
                selected: source.selected(),
                left: source.left(),
            })
        };
        let read = |paper: Rc<Reference>| {
            Whereabouts::Read(Read { path: paper.path.clone(), place: paper.reader.whereabouts() })
        };
        let place = Effect::untrack(|| self.reference().map(read).or_else(|| self.front_source().map(written)))?;
        let is_revealed = self.panes.revealed.get_untracked();
        Some(Spot { place, region: self.region(), is_revealed, is_beside: false })
    }

    /// Remember where the caret is before it goes elsewhere.
    pub fn leave_spot(&self) {
        if let Some(spot) = self.spot() {
            let mut trail = self.trail.borrow_mut();
            trail.forward.clear();
            add(&mut trail.back, spot);
            self.ways.set(trail.ways());
        }
    }

    /// Remember where the caret is before one turns to a paper beside it, to return to writing from there.
    pub fn look_beside(&self) {
        if let Some(spot) = self.spot().filter(Spot::is_written) {
            let mut trail = self.trail.borrow_mut();
            add(&mut trail.back, Spot { is_beside: true, ..spot });
            self.ways.set(trail.ways());
        }
    }

    /// Nothing leads to another project.
    pub fn forget_trail(&self) {
        self.trail.take();
        self.followed.take();
        self.ways.set(Ways::default());
    }

    /// Go back to where one was, or forward again.
    pub fn step_trail(self: &Rc<Self>, forward: bool) {
        self.walk(forward, |_| true);
    }

    /// Return to where something was being written, in one step. What was read since is
    /// ahead then.
    pub fn return_to_writing(self: &Rc<Self>) {
        self.walk(false, Spot::is_written);
    }

    /// Go to the next spot that is wanted and still there.
    fn walk(self: &Rc<Self>, forward: bool, is_wanted: impl Fn(&Spot) -> bool) {
        let mut here = self.spot();
        let was_reading = here.as_ref().is_some_and(|here| !here.is_written());
        loop {
            let mut trail = self.trail.borrow_mut();
            let Trail { back, forward: ahead } = &mut *trail;
            let (from, to) = if forward { (ahead, back) } else { (back, ahead) };
            if let Some(here) = &here {
                pass_over(from, here.is_written());
            }
            if !from.iter().any(&is_wanted) {
                self.ways.set(trail.ways());
                return;
            }
            let Some(spot) = from.pop() else { return };
            if !is_wanted(&spot) {
                here.replace(spot).into_iter().for_each(|here| add(to, here));
                continue;
            }
            // A file that is not there any more is passed over.
            let arrived = match &spot.place {
                Whereabouts::Written(written) => {
                    drop(trail);
                    let source = self.sources.open_own(&written.path).ok();
                    trail = self.trail.borrow_mut();
                    source.map(Arrival::Source)
                }
                Whereabouts::Read(read) => (self.is_open(&read.path) || read.path.is_file()).then_some(Arrival::Paper),
            };
            let Some(arrived) = arrived else { continue };
            let Spot { place, region, is_revealed, is_beside } = spot;
            if let Some(here) = here {
                add(if forward { &mut trail.back } else { &mut trail.forward }, Spot { is_beside, ..here });
            }
            self.ways.set(trail.ways());
            drop(trail);
            match (arrived, place) {
                (Arrival::Source(source), Whereabouts::Written(written)) => {
                    // From a paper one returns to the window as it was.
                    let as_it_was = was_reading.then_some((region, is_revealed));
                    self.return_to(&source, written, as_it_was);
                }
                (_, Whereabouts::Read(read)) => self.return_to_paper(&read),
                _ => {}
            }
            return;
        }
    }

    fn return_to_paper(self: &Rc<Self>, read: &Read) {
        self.bring_reference(&read.path);
        if let (Some(paper), Some((version, place))) = (Effect::untrack(|| self.reference()), &read.place) {
            paper.reader.resume(version, *place);
        }
    }

    fn return_to(self: &Rc<Self>, source: &Rc<SourceView>, spot: Written, as_it_was: Option<(Option<Region>, bool)>) {
        let Written { mut selected, mut left, revision, document, .. } = spot;
        if document == source.file.document_id {
            let log = source.file.log();
            let now = |offset| log.translate_offset(offset, revision, log.revision());
            selected = now(selected.start)..now(selected.end);
            left.top = now(left.top);
        }
        let (returning, shell) = (source.clone(), self.clone());
        self.bring_up(source, move || {
            returning.return_to(selected.clone(), left);
            let Some((region, is_revealed)) = as_it_was else { return };
            shell.panes.revealed.set(is_revealed);
            if let Some(region) = region.filter(|region| *region != Region::Tabs) {
                shell.focus(region);
            }
        });
    }

    /// Bring the tab of a source to the front, and act once it has its size.
    fn bring_up(self: &Rc<Self>, source: &Rc<SourceView>, act: impl Fn() + 'static) {
        let number = source.file.number;
        let was_open =
            Effect::untrack(|| self.tabs_show() && !self.panes.settings.get() && self.panes.is_in_front(number));
        self.panes.show(Some(number));
        if was_open {
            act();
        } else {
            Timer::after(UNFOLDING, act);
        }
    }

    /// Go to a place in a file, and point it out.
    pub fn go_to(self: &Rc<Self>, place: &Place) {
        if Kind::of(&place.file) == Kind::Lean {
            return self.go_to_lean(&place.file, |text| Lines::of(text).offset(place.span.start));
        }
        let source = match self.sources.open_own(&place.file) {
            Ok(source) => source,
            Err(reason) => return self.say(reason),
        };
        self.leave_spot();
        let range = Lines::of(&source.file.text()).range(place.span);
        let revision = source.file.log().revision();
        let arriving = source.clone();
        self.bring_up(&source, move || {
            // Something may have been written to it in between.
            let range = arriving.file.log().translate(range.clone(), revision);
            if let Ok(range) = range {
                arriving.reveal_name(range);
            }
        });
    }

    /// Go to a part of the text of a file as it is now, and point it out.
    pub fn reveal_in(self: &Rc<Self>, path: &Path, range: Range<usize>) {
        if Kind::of(path) == Kind::Lean {
            return self.go_to_lean(path, move |text| range.start.min(text.len()));
        }
        let source = match self.sources.open_own(path) {
            Ok(source) => source,
            Err(reason) => return self.say(reason),
        };
        self.leave_spot();
        let revision = source.file.log().revision();
        let arriving = source.clone();
        self.bring_up(&source, move || {
            if let Ok(range) = arriving.file.log().translate(range.clone(), revision) {
                arriving.reveal_name(range);
            }
        });
    }

    /// Go to a place in a Lean file, given its text. Lean has a way back of its own,
    /// which begins anew when one comes from elsewhere.
    pub fn go_to_lean(self: &Rc<Self>, path: &Path, place: impl Fn(&str) -> usize) {
        let from = Effect::untrack(|| self.lean.front_file());
        let here = from.as_ref().map(|file| self.lean.spot(file));
        if here.is_none() {
            self.leave_spot();
        }
        // What is outside of the folder that is open belongs to where one comes from.
        let is_ours =
            self.sources.folder.with_untracked(|folder| folder.as_ref().is_none_or(|folder| path.starts_with(folder)))
                && !path.iter().any(|part| part == ".lake");
        let opened = match &from {
            Some(from) if !is_ours => self.lean.open_in(path, &from.workspace),
            _ => self.lean.open(path),
        };
        if let Some(file) = opened {
            self.lean.trail.update(|trail| match here {
                Some(here) => trail.push(here),
                None => trail.clear(),
            });
            file.view.reveal(place(&file.file.text()));
        }
    }

    /// Where one is now, to come back to once a proof was looked at.
    pub fn before_proof(&self) -> BeforeProof {
        BeforeProof {
            spot: self.spot(),
            region: self.region(),
            front: Effect::untrack(|| self.front_path()),
            is_revealed: self.panes.revealed.get_untracked(),
        }
    }

    /// Come back to a statement as it was left, if one was at it. `range` is where it is
    /// now. Returns whether that was so.
    pub fn back_from_proof(self: &Rc<Self>, left: &BeforeProof, file: &Path, range: &Range<usize>) -> bool {
        let written = left.spot.as_ref().and_then(|spot| match &spot.place {
            Whereabouts::Written(written) => Some(written),
            Whereabouts::Read(_) => None,
        });
        if left.region == Some(Region::Pages) {
            // The pages stay where they are while a proof is read.
            let front = left.front.as_deref().and_then(|front| self.document_at(front));
            self.panes.show(front.map(|front| front.number()));
            self.panes.revealed.set(left.is_revealed);
            self.focus(Region::Pages);
            return true;
        }
        let Some(written) = written.filter(|written| is_same(&written.path, file)) else { return false };
        let Some(source) = self.sources.find(file).filter(|one| one.file.document_id == written.document) else {
            return false;
        };
        let log = source.file.log();
        let now = log.translate_offset(written.selected.start, written.revision, log.revision());
        if !(range.start..=range.end).contains(&now) {
            return false;
        }
        self.return_to(&source, written.clone(), Some((left.region, left.is_revealed)));
        true
    }

    // Definitions and uses

    /// Ask about the name at an offset. `then` hears the answer only while the
    /// source is in front as it is now, and nothing else was asked for since.
    fn ask_about(
        self: &Rc<Self>,
        source: &Rc<SourceView>,
        offset: usize,
        query: Query,
        then: impl FnOnce(&Rc<Self>, &Rc<SourceView>, Range<usize>, Vec<Place>) + 'static,
    ) {
        let text = source.file.text();
        let kind = source.kind.get_untracked();
        let Some(word) = name_at(kind, &text, offset) else {
            let command = if kind == Kind::Typst { "function" } else { "command" };
            let nothing = format!("There is no {command}, label, citation or file name here.");
            return source.writing.say(offset..offset, nothing);
        };
        // The end of a name is not in it any more.
        let last = text[word.clone()].char_indices().next_back().map_or(0, |(at, _)| at);
        let offset = offset.clamp(word.start, word.start + last);
        let turn = self.next_turn();
        source.writing.dismiss_card();
        let (shell, asked, revision) = (self.clone(), source.clone(), source.file.log().revision());
        self.names_for(&source.file.path()).ask(query, &source.file.path(), offset, move |reply| {
            let front = Effect::untrack(|| shell.front_source()).filter(|front| Rc::ptr_eq(front, &asked));
            let is_current = shell.lean.asking.get() == turn && asked.file.log().revision() == revision;
            if front.is_none() || !is_current {
                return;
            }
            match reply {
                Some(Reply::Places(places)) => then(&shell, &asked, word, places),
                _ => asked.writing.say_unavailable(word),
            }
        });
    }

    /// Go to where the name at an offset is defined.
    pub fn follow_name(self: &Rc<Self>, source: &Rc<SourceView>, offset: usize) {
        self.ask_about(source, offset, Query::Definition, |shell, source, word, mut places| {
            places.dedup();
            if places.is_empty() {
                return shell.follow_file(source, word);
            }
            if let [place] = places.as_slice() {
                return shell.go_to(place);
            }
            let (asking, source, turn) = (shell.clone(), source.clone(), shell.lean.asking.get());
            shell.names_for(&source.file.path()).clone().map(move |map| {
                if asking.lean.asking.get() != turn {
                    return;
                }
                match choose(&places, &source.file.path(), &map) {
                    Some(place) => asking.go_to(place),
                    None => {
                        let name = source.file.text().get(word).unwrap_or_default().to_owned();
                        let title = format!("Where is {name} meant?");
                        asking.list_places([title.clone(), title], places, &map, &source.file.path(), false);
                    }
                }
            });
        });
    }

    /// Open the file that is named at `word`, if one is.
    fn follow_file(self: &Rc<Self>, source: &Rc<SourceView>, word: Range<usize>) {
        let (shell, asked, turn) = (self.clone(), source.clone(), self.lean.asking.get());
        self.names_for(&source.file.path()).ask(Query::Links, &source.file.path(), 0, move |reply| {
            if shell.lean.asking.get() != turn {
                return;
            }
            let text = asked.file.text();
            let lines = Lines::of(&text);
            let Some(Reply::Links(links)) = reply else { return };
            let is_here = |place| (word.start..=word.end).contains(&lines.offset(place));
            match links.into_iter().find(|(place, _)| is_here(*place)) {
                Some((_, file)) => {
                    shell.leave_spot();
                    shell.open_entry(&file, Kind::of(&file));
                }
                None => {
                    let said = not_found(Kind::of(&asked.file.path()), &text, &word);
                    asked.writing.say(word, said);
                }
            }
        });
    }

    /// List where the name at an offset is defined and used.
    pub fn find_references(self: &Rc<Self>, source: &Rc<SourceView>, offset: usize) {
        self.ask_about(source, offset, Query::References, |shell, source, word, places| {
            let name = source.file.text().get(word.clone()).unwrap_or_default().to_owned();
            if places.is_empty() {
                return source.writing.say(word, format!("Nothing in this project refers to `{name}`."));
            }
            let (listing, path, turn) = (shell.clone(), source.file.path(), shell.lean.asking.get());
            shell.names_for(&path.clone()).map(move |map| {
                if listing.lean.asking.get() == turn {
                    listing.list_uses(&name, places, &map, &path);
                }
            });
        });
    }

    /// List where a name is used and defined. What the paper calls it says more
    /// than its key, unless several things have that.
    pub fn list_uses(self: &Rc<Self>, name: &str, places: Vec<Place>, map: &Rc<Map>, own: &Path) {
        let called = map.title(name).unwrap_or(name);
        let titles = [called, name].map(|called| format!("References to {called}"));
        self.list_places(titles, places, map, own, true);
    }

    /// Show places with the lines they are in: definitions first, then in the
    /// order of the paper, then what other documents have. The second title is for
    /// when the name has several definitions.
    fn list_places(
        self: &Rc<Self>,
        [title, uncertain]: [String; 2],
        mut places: Vec<Place>,
        map: &Rc<Map>,
        own: &Path,
        is_counted: bool,
    ) {
        let build = self.session.get_untracked().and_then(|session| session.paper.build.get_untracked());
        let is_in_paper = is_in(map, build.as_deref(), own);
        let order = |file: &Path| match map.files.iter().position(|known| is_same(known, file)) {
            Some(at) => at,
            None if is_in_paper && !is_in(map, build.as_deref(), file) => usize::MAX,
            None => map.files.len(),
        };
        let mut seen = HashSet::new();
        places.retain(|place| seen.insert(place.clone()));
        let mut known = HashMap::new();
        for Place { file, .. } in &places {
            if !known.contains_key(file) {
                known.insert(file.clone(), (order(file), self.sources.name(file)));
            }
        }
        let texts = self.texts_of(known.keys());
        let (shell, turn, kind) = (self.clone(), self.lean.asking.get(), Kind::of(own));
        let read = self.scope.create_sender(move |(hits, said, is_certain): (Vec<Hit>, String, bool)| {
            if shell.lean.asking.get() == turn {
                let title = if is_certain { &title } else { &uncertain };
                shell.show_places(title.clone(), Rc::new(hits), said);
            }
        });
        std::thread::spawn(move || {
            let texts = texts.read();
            let lines = lines_of(&texts);
            // In Typst only what comes before it tells a label from its use.
            let given: HashMap<&Path, Vec<Range<usize>>> = texts
                .iter()
                .filter(|(path, _)| Kind::of(path) == Kind::Typst)
                .map(|(path, text)| (path.as_path(), markup::labels(Kind::Typst, text)))
                .collect();
            let mut hits: Vec<_> = places
                .into_iter()
                .filter_map(|place| {
                    let ((order, name), text) = (known.get(&place.file)?.clone(), texts.get(&place.file)?);
                    let range = lines[place.file.as_path()].range(place.span);
                    let is_definition = match given.get(place.file.as_path()) {
                        Some(labels) => labels.contains(&range),
                        None => is_definition(text, range.start),
                    };
                    let note = match order {
                        usize::MAX => "Not in this paper",
                        _ if is_definition => "Defined here",
                        _ => "",
                    };
                    let key = (order == usize::MAX, !is_definition, order, place.span.start);
                    Some((key, Hit::new(place, text, range, name, note).defining(is_definition)))
                })
                .collect();
            hits.sort_by_key(|(key, _)| *key);
            // Those outside of the paper are listed, but not counted as its own.
            let is_own = |(is_outside, is_use, ..): &(bool, bool, usize, Position)| !is_outside && *is_use;
            let uses: Vec<usize> = hits.iter().filter(|(key, _)| is_own(key)).map(|(key, _)| key.2).collect();
            let files = uses.iter().collect::<HashSet<_>>().len();
            let outside = hits.iter().filter(|(key, _)| key.0).count();
            let definitions = hits.iter().filter(|(key, _)| !key.0 && !key.1).count();
            let said = if is_counted { tally(kind, uses.len(), files, definitions, outside) } else { String::new() };
            read((hits.into_iter().map(|(_, hit)| hit).collect(), said, definitions < 2));
        });
    }

    // What the paper consists of

    /// List the sections, results and labelled equations of the paper in the
    /// order they are read, or those of a file that is not part of it.
    pub fn outline(self: &Rc<Self>, source: &Rc<SourceView>) {
        let turn = self.next_turn();
        let (shell, source) = (self.clone(), source.clone());
        let names = self.names_for(&source.file.path()).clone();
        names.clone().map(move |map| {
            let is_current =
                move |shell: &Rc<Self>| shell.lean.asking.get() == turn && shell.over.with_untracked(Option::is_none);
            if !is_current(&shell) {
                return;
            }
            let own = source.file.path();
            if map.files.iter().any(|file| is_same(file, &own)) {
                return shell.list_outline(Some(&source), (*map).clone());
            }
            let (listing, asked) = (shell.clone(), source.clone());
            names.ask(Query::Symbols, &own, 0, move |reply| match reply {
                Some(Reply::Symbols(symbols)) if is_current(&listing) => {
                    let mut map = Map::default();
                    let own = asked.file.path();
                    map.parts.insert(own.clone(), Part { links: Vec::new(), symbols });
                    map.files.push(own);
                    listing.list_outline(Some(&asked), map);
                }
                Some(_) => {}
                None => asked.writing.say_unavailable(asked.caret()..asked.caret()),
            });
        });
    }

    /// Look for a statement of the paper from wherever the keyboard is.
    pub fn find_statement(self: &Rc<Self>) {
        let source = self.source_with_keyboard();
        if let Some(source) = source.filter(|source| source.kind.get_untracked().is_manuscript()) {
            return self.outline(&source);
        }
        let Some(session) = self.session.get_untracked() else { return };
        session.viewer.reader.leave_full();
        let turn = self.next_turn();
        let shell = self.clone();
        let names = self.names_for(&session.paper.path()).clone();
        names.clone().map(move |map| {
            if shell.lean.asking.get() != turn || shell.over.with_untracked(Option::is_some) {
                return;
            }
            match names.is_blind() {
                Some(reason) => session.tell(format!("{reason} Ctrl+Shift+O lists the contents of the pages.")),
                None => shell.list_outline(None, (*map).clone()),
            }
        });
    }

    /// The place in the sources that the pages begin with.
    fn place_on_pages(&self) -> Option<(PathBuf, usize)> {
        let session = self.session.get_untracked()?;
        let reader = &session.viewer.reader;
        let shown = reader.shown.get_untracked()?;
        let build = shown.document.build()?;
        let spot = reader.place().spot;
        let anchors = build.anchors_below(spot.page, spot.y);
        let first = anchors.into_iter().min_by(|a, b| (a.page, a.y).partial_cmp(&(b.page, b.y)).expect("no NaN"))?;
        let typeset = &build.sources[first.file];
        let line = |text: &str, offset: usize| text[..text.floor_char_boundary(offset)].matches('\n').count();
        let Some(source) = self.sources.find(&typeset.path) else {
            return Some((typeset.path.clone(), line(&typeset.text, first.offset)));
        };
        let log = source.file.log();
        let offset = log.translate_offset(first.offset, source.file.revision_of(typeset.hash)?, log.revision());
        Some((source.file.path(), line(&source.file.text(), offset)))
    }

    fn list_outline(self: &Rc<Self>, source: Option<&Rc<SourceView>>, map: Map) {
        let texts = self.texts_of(map.files.iter());
        let names: HashMap<PathBuf, String> =
            map.files.iter().map(|file| (file.clone(), self.sources.name(file))).collect();
        let here = match source {
            Some(source) => {
                let line = source.file.text()[..source.caret()].matches('\n').count();
                Some((source.file.path(), line))
            }
            None => self.place_on_pages(),
        };
        let title = match (self.session.get_untracked(), source) {
            (Some(session), _) => format!("Outline of {}", session.paper.name()),
            (None, Some(source)) => format!("Outline of {}", source.file.name()),
            (None, None) => return,
        };
        let (shell, turn, source) = (self.clone(), self.lean.asking.get(), source.cloned());
        let read = self.scope.create_sender(move |hits: Vec<Hit>| {
            if shell.lean.asking.get() != turn || shell.over.with_untracked(Option::is_some) {
                return;
            }
            if hits.iter().all(|hit| hit.sort == Sort::Proof) {
                const NOTHING: &str = "There are no sections or labelled results to list yet.";
                return match (&source, shell.session.get_untracked()) {
                    (Some(source), _) => source.writing.say(source.caret()..source.caret(), NOTHING),
                    (None, Some(session)) => session.tell(NOTHING),
                    (None, None) => {}
                };
            }
            let is_above = |hit: &Hit| {
                hit.sort != Sort::Proof && here.as_ref().is_some_and(|(own, line)| hit.is_above(own, *line))
            };
            let at = hits.iter().rposition(is_above).map(|at| hits[at].id);
            shell.show_outline(title.clone(), hits, at);
        });
        std::thread::spawn(move || {
            let texts = texts.read();
            let entries = map.outline(&|file| texts.get(file).map(|text| proofs(file, text)).unwrap_or_default());
            let entries = entries.into_iter().filter_map(|entry| Some((names.get(&entry.file)?.clone(), entry)));
            read(headings(entries.collect(), &texts));
        });
    }

    // From the source to the page

    /// Show the line of the caret on the pages, which keep their size. The
    /// keyboard stays in the source.
    pub fn show_in_manuscript(self: &Rc<Self>, source: &Rc<SourceView>) {
        let Some(session) = self.session.get_untracked() else {
            return self.say("No paper is built here. Choose a main document first.".into());
        };
        let reader = &session.viewer.reader;
        let shown = reader.shown.get_untracked();
        let Some(build) = shown.as_ref().and_then(|shown| shown.document.build()) else {
            return session.tell("There are no pages yet.");
        };
        let span = match self.span_of_caret(build, source) {
            Ok(span) => span,
            Err(reason) => return session.tell(reason),
        };
        self.show_on_pages(span);
    }

    /// Whether these are the pages of the paper that is open.
    pub fn shows_pages(&self, pages: &Rc<Shown>) -> bool {
        let shown = self.session.get_untracked().and_then(|session| session.viewer.reader.shown.get_untracked());
        shown.is_some_and(|shown| Rc::ptr_eq(&shown, pages))
    }

    /// Bring a passage of the pages into view, and the pages if they are hidden.
    pub fn show_on_pages(self: &Rc<Self>, span: PageSpan) {
        let Some(session) = self.session.get_untracked() else { return };
        let (reader, was_shown) = (session.viewer.reader.clone(), Effect::untrack(|| self.pages_show()));
        if was_shown {
            return reader.reveal_passage(span);
        }
        self.toggle_pages();
        Timer::after(2 * UNFOLDING, move || reader.reveal_passage(span));
    }

    /// What the pages show of the line that the caret is in, or why nothing.
    fn span_of_caret(&self, build: &Build, source: &Rc<SourceView>) -> Result<PageSpan, String> {
        if build.detached {
            return Err("These pages are older than the source. Try again once the paper compiles.".into());
        }
        let path = source.file.path();
        let Some(file) = build.sources.iter().position(|typeset| is_same(&typeset.path, &path)) else {
            return Err(format!("{} is not part of these pages.", self.sources.name(&path)));
        };
        let typeset: &Source = &build.sources[file];
        let revision = source.file.revision_of(typeset.hash).ok_or(CHANGED)?;
        let now = line_at(&source.file.text(), source.caret());
        let log = source.file.log();
        let follow = |range| log.translate(range, revision).ok();
        let line = typeset_line(&typeset.text, &now, follow).ok_or(CHANGED)?;
        let paragraph = passage::paragraph_at(&typeset.text, line.start);
        // A label or the start of an environment has no text of its own.
        let found = [line, paragraph].into_iter().find_map(|range| build.span_of_source(&SourceSpan { file, range }));
        found.ok_or_else(|| "This line puts no text on the pages.".into())
    }
}

/// The rank of a heading, from the command it is made with or the marks before it.
/// `None` for anything that is in a section and makes none.
fn rank(source: &str) -> Option<usize> {
    if source.starts_with('=') {
        return Some(source.bytes().take_while(|byte| *byte == b'=').count());
    }
    const RANKS: [&str; 7] = ["part", "chapter", "section", "subsection", "subsubsection", "paragraph", "subparagraph"];
    let command = source.trim_start().strip_prefix('\\')?;
    let end = command.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(command.len());
    RANKS.iter().position(|rank| *rank == &command[..end])
}

/// The proofs of a file. TexLab does not list them, and Typst has none that could be
/// told from anything else.
fn proofs(file: &Path, text: &str) -> Vec<Entry> {
    if Kind::of(file) != Kind::Tex {
        return Vec::new();
    }
    let lines = Lines::of(text);
    let found = statement::proofs(text).into_iter().map(|proof| {
        let start = lines.position(proof.range.start);
        let span = Span { start, end: lines.position(proof.range.end) };
        let key = Some(proof.beginning).filter(|beginning| !beginning.is_empty());
        Entry { kind: PROOF, file: file.to_path_buf(), name: proof.name, key, span, place: start }
    });
    found.collect()
}

/// What an entry is, from how it is written.
fn sort_of(entry: &Entry, source: &str) -> Sort {
    const DISPLAYS: [&str; 6] = ["equation", "align", "gather", "multline", "alignat", "flalign"];
    let begun =
        source.trim_start().strip_prefix("\\begin{").and_then(|rest| rest.split('}').next()).unwrap_or_default();
    match entry.kind {
        PROOF => Sort::Proof,
        SECTION => Sort::Section,
        _ if DISPLAYS.contains(&begun.trim_end_matches('*')) || entry.name.starts_with("Equation") => Sort::Equation,
        RESULT if begun.starts_with("def") || entry.name.starts_with("Definition") => Sort::Definition,
        RESULT => Sort::Statement,
        _ => Sort::Other,
    }
}

/// The lines of an outline. How far in a heading stands comes from its command,
/// since a chapter in a file of its own does not know what it is read into.
fn headings(entries: Vec<(String, Entry)>, texts: &HashMap<PathBuf, String>) -> Vec<Hit> {
    let known = lines_of(texts);
    let mut labels: HashMap<PathBuf, Vec<Range<usize>>> = HashMap::new();
    let mut found = Vec::new();
    for (name, entry) in entries {
        let (Some(text), Some(lines)) = (texts.get(&entry.file), known.get(entry.file.as_path())) else { continue };
        let begins = &text[lines.offset(entry.span.start)..];
        let (rank, sort) = (rank(begins), sort_of(&entry, begins));
        let labels = labels.entry(entry.file.clone()).or_insert_with(|| markup::labels(Kind::of(&entry.file), text));
        let own = lines.range(entry.span);
        let is_its = |label: &&Range<usize>| {
            own.contains(&label.start) && entry.key.as_deref() == Some(text[(*label).clone()].trim())
        };
        let label = labels.iter().find(is_its).filter(|_| sort != Sort::Proof);
        let label = label.map(|label| Span { start: lines.position(label.start), end: lines.position(label.end) });
        let at = line_at(text, lines.offset(entry.place));
        let at = at.start + (text[at.clone()].len() - text[at.clone()].trim_start().len())..at.end;
        let span = Span { start: lines.position(at.start), end: lines.position(at.end) };
        let place = Place { file: entry.file.clone(), span };
        found.push((rank, sort, label, place, text[at].to_owned(), entry, name));
    }
    let top = found.iter().filter_map(|(rank, ..)| *rank).min();
    let mut section = None;
    let depth = |rank: Option<usize>, section: &mut Option<usize>| match (rank, top) {
        (Some(rank), Some(top)) => {
            *section = Some(rank - top);
            rank - top
        }
        _ => section.map_or(0, |section| section + 1),
    };
    found
        .into_iter()
        .enumerate()
        .map(|(id, (rank, sort, label, place, line, entry, file))| {
            let depth = depth(rank, &mut section);
            let mut hit = Hit::heading(place, line, entry.name, entry.key, &file, depth);
            (hit.id, hit.sort, hit.label) = (id, sort, label);
            hit
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use exposition_workspace::language::session::Symbol;
    use exposition_workspace::lean::positions::Position;

    use super::*;

    fn place(file: &str) -> Place {
        let start = Position { line: 5, character: 8 };
        Place { file: file.into(), span: Span { start, end: Position { character: 19, ..start } } }
    }

    fn paper(files: &[&str]) -> Map {
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        let parts = files.iter().map(|file| (file.clone(), Part::default())).collect::<HashMap<_, _>>();
        let mut map = Map::default();
        map.files = files;
        map.parts = parts;
        map
    }

    #[test]
    fn the_paper_being_built_decides_which_of_two_definitions_is_meant() {
        let places = [place("supplement.tex"), place("main.tex")];
        let map = paper(&["main.tex", "common.tex"]);
        assert_eq!(choose(&places, Path::new("common.tex"), &map), Some(&places[1]));
        // From a file of another paper, both are possible.
        assert_eq!(choose(&places, Path::new("elsewhere.tex"), &map), None);
        // Named twice in one paper.
        assert_eq!(choose(&[place("main.tex"), place("common.tex")], Path::new("main.tex"), &map), None);
        assert_eq!(choose(&places[..1], Path::new("common.tex"), &map), Some(&places[0]));
    }

    #[test]
    fn a_label_that_a_function_may_make_is_not_said_to_be_missing() {
        let said =
            |kind, text: &str| not_found(kind, text, &(text.find("one").unwrap()..text.find("one").unwrap() + 3));
        assert_eq!(
            said(Kind::Typst, "See @one."),
            "No file has the label `<one>`. A function of the paper may make it."
        );
        assert_eq!(said(Kind::Typst, "#one()"), "Nothing in this project defines `one`.");
        assert_eq!(said(Kind::Tex, "\\ref{one}"), "Nothing in this project defines `one`.");
    }

    #[test]
    fn an_outline_puts_what_a_file_holds_where_the_file_is_read() {
        let place = |line| Position { line, character: 0 };
        let symbol = |name: &str, line, key: Option<&str>| Symbol {
            name: name.into(),
            key: key.map(str::to_owned),
            kind: if key.is_some() { 13 } else { 2 },
            span: Span { start: place(line), end: place(line + 1) },
            place: place(line),
            parts: Vec::new(),
        };
        let mut map = paper(&["main.tex", "one.tex"]);
        let main = map.parts.get_mut(Path::new("main.tex")).unwrap();
        main.symbols = vec![symbol("Before", 0, None), symbol("After", 2, None)];
        main.links = vec![(place(1), "one.tex".into())];
        let one = map.parts.get_mut(Path::new("one.tex")).unwrap();
        one.symbols = vec![symbol("Inside", 0, None), symbol("Result", 1, Some("prop:a"))];
        let entries = map.outline(&|_| Vec::new());
        let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["Before", "Inside", "Result", "After"]);
        assert_eq!((rank("\\section{A}"), rank(" \\subsection*{A}"), rank("\\begin{a}")), (Some(2), Some(3), None));
    }

    #[test]
    fn what_an_entry_is_shows_in_how_it_is_written() {
        let sort = |kind: u8, name: &str, source: &str| {
            let start = Position { line: 0, character: 0 };
            let span = Span { start, end: start };
            sort_of(&Entry { kind, file: "a.tex".into(), name: name.into(), key: None, span, place: start }, source)
        };
        assert_eq!(sort(SECTION, "1 One", "\\section{One}"), Sort::Section);
        assert_eq!(sort(RESULT, "Lemma 2", "\\begin{lem}"), Sort::Statement);
        assert_eq!(sort(RESULT, "Definition 2", "\\begin{dfn}"), Sort::Definition);
        assert_eq!(sort(RESULT, "Begriff 2", "\\begin{definition}[x]"), Sort::Definition);
        assert_eq!(sort(14, "(3)", "\\begin{align*}"), Sort::Equation);
        assert_eq!(sort(PROOF, "Proof", "\\begin{proof}"), Sort::Proof);
        assert_eq!(sort(14, "Figure 1", "\\begin{figure}"), Sort::Other);
    }

    #[test]
    fn a_line_is_found_in_the_text_that_was_typeset_unless_it_changed() {
        let typeset = "One.\nTwo.\n\nThree.\n";
        let whole = |range: Range<usize>| Some(range);
        assert_eq!(typeset_line(typeset, &(5..9), whole), Some(5..9));
        assert_eq!(typeset_line(typeset, &(5..12), whole), None);
        assert_eq!(line_at(typeset, 12), 11..17);
    }
}
