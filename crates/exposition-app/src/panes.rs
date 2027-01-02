//! The panes of the window, the documents that are open in them, and where the tabs of these are.
//!
//! A document has a number for as long as it is open, whatever becomes of its path. Opened again it is another
//! document with another number. Its tab in the dock has the same number. There is one way in and one way out for all
//! of them, so that what is open and what has a tab is always the same, and nothing is forgotten that has to be told
//! of it.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use floem::kurbo::Size;
use floem::prelude::*;
use floem::reactive::{ReadSignal, Trigger};
use xvc_core::{Dock, Group, GroupKey, Layout, Rules, Target};

use crate::file::OpenFile;
use crate::layout::Arrangement;
use crate::lean::LeanFile;
use crate::projects::WorkArea;
use crate::reader::reference::Reference;
use crate::source::SourceView;

/// A group that is narrower is of no use for a text or a paper.
const RULES: Rules = Rules { least: Size::new(240.0, 120.0), has_bottom: false };
/// So many PDFs draw their pages at once. Each keeps pictures of the pages around the place that is read, and draws new
/// ones while it is scrolled. Another one that would be seen says its name, and draws once somebody asks for it.
const DRAWN: usize = 2;

/// An open document.
#[derive(Clone)]
pub enum OpenDocument {
    Source(Rc<SourceView>),
    Lean(Rc<LeanFile>),
    Reference(Rc<Reference>),
}

/// What a document is, in the order in which new tabs stand.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Source,
    Lean,
    Reference,
}

impl OpenDocument {
    pub fn number(&self) -> u64 {
        match self {
            Self::Source(source) => source.file.number,
            Self::Lean(lean) => lean.file.number,
            Self::Reference(reference) => reference.number,
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Self::Source(_) => Kind::Source,
            Self::Lean(_) => Kind::Lean,
            Self::Reference(_) => Kind::Reference,
        }
    }

    /// The file, if it is one that is written in.
    pub fn file(&self) -> Option<&Rc<OpenFile>> {
        match self {
            Self::Source(source) => Some(&source.file),
            Self::Lean(lean) => Some(&lean.file),
            Self::Reference(_) => None,
        }
    }

    /// The path for what shows it, and has to show another one once the file moves.
    pub fn follow_path(&self) -> PathBuf {
        match self {
            Self::Source(source) => source.file.follow_path(),
            Self::Lean(lean) => lean.file.follow_path(),
            Self::Reference(reference) => reference.path.clone(),
        }
    }

    /// Give it the keyboard.
    pub fn focus(&self) {
        match self {
            Self::Source(source) => source.focus(),
            Self::Lean(lean) => lean.view.focus(),
            Self::Reference(reference) => reference.focus(),
        }
    }

    /// Save it. The reason if that cannot be done.
    fn settle(&self) -> Result<(), String> {
        let file = match self {
            Self::Source(source) => &source.file,
            Self::Lean(lean) => &lean.file,
            Self::Reference(paper) if paper.reader.settle_notes() => return Ok(()),
            Self::Reference(paper) => return Err(format!("A note on {} is not saved, so it stays open.", paper.name)),
        };
        // One that is only gone has nothing to lose.
        if file.settle() || file.is_only_gone() {
            return Ok(());
        }
        file.save();
        Err(format!("{} could not be saved, so it stays open.", file.name()))
    }

    /// End what goes with its tab.
    fn let_go(&self) {
        match self {
            Self::Source(source) => source.file.let_go(),
            Self::Lean(lean) => lean.let_go(),
            Self::Reference(reference) => reference.close(),
        }
    }
}

/// Which panes are shown, what is open, and where its tabs are.
#[derive(Clone, Copy)]
pub struct Panes {
    /// What the researcher arranged, and what is remembered.
    pub layout: RwSignal<Arrangement>,
    /// Something behind the expanded conversation was asked for. It shows until
    /// the researcher goes back, and the arrangement stays as it is.
    pub revealed: RwSignal<bool>,
    /// Settings lie over the tabs.
    pub settings: RwSignal<bool>,
    /// What Settings say about Lemma is to be in view.
    pub to_lemma_settings: Trigger,
    /// The tabs, and which of them are in front. Tabs come and go only here. The pointer can move them.
    pub dock: Dock,
    /// The number of the main document. It can become another one of those that are open.
    pub main: Memo<Option<u64>>,
    /// Counts how often a document was asked for, unlike what comes to the front by itself or gets the keyboard.
    pub asked: RwSignal<u64>,
    /// For each kind, the one that was used last of those that can be seen.
    seen: [Memo<Option<u64>>; 3],
    /// The room that all documents beside and above each other need.
    pub least: Memo<Size>,
    /// The PDFs that can be seen and draw their pages.
    drawn: RwSignal<Vec<u64>>,
    sources: RwSignal<Vec<Rc<SourceView>>>,
    lean: RwSignal<Vec<Rc<LeanFile>>>,
    references: RwSignal<Vec<Rc<Reference>>>,
}

impl Panes {
    pub fn new(scope: Scope, main: Memo<Option<u64>>) -> Self {
        let dock = Dock::new(scope, RULES);
        let sources: RwSignal<Vec<Rc<SourceView>>> = scope.create_rw_signal(Vec::new());
        let lean: RwSignal<Vec<Rc<LeanFile>>> = scope.create_rw_signal(Vec::new());
        let references: RwSignal<Vec<Rc<Reference>>> = scope.create_rw_signal(Vec::new());
        // What is open changes only together with the tabs, which are followed.
        let is_of = move |kind, tab: u64| match kind {
            Kind::Source => sources.with_untracked(|all| all.iter().any(|one| one.file.number == tab)),
            Kind::Lean => lean.with_untracked(|all| all.iter().any(|one| one.file.number == tab)),
            Kind::Reference => references.with_untracked(|all| all.iter().any(|one| one.number == tab)),
        };
        let seen = [Kind::Source, Kind::Lean, Kind::Reference]
            .map(|kind| scope.create_memo(move |_| dock.last_seen(|tab| is_of(kind, tab))));
        let drawn = scope.create_rw_signal(Vec::new());
        scope.create_effect(move |_| {
            let mut seen = dock.layout.with(Layout::in_front);
            seen.retain(|tab| is_of(Kind::Reference, *tab));
            let mut now: Vec<u64> = drawn.get_untracked();
            now.retain(|tab| seen.contains(tab));
            seen.retain(|tab| !now.contains(tab));
            now.extend(seen.into_iter().take(DRAWN - now.len()));
            if drawn.with_untracked(|drawn| *drawn != now) {
                drawn.set(now);
            }
        });
        Self {
            layout: scope.create_rw_signal(Arrangement::default()),
            revealed: scope.create_rw_signal(false),
            settings: scope.create_rw_signal(false),
            to_lemma_settings: scope.create_trigger(),
            dock,
            main,
            asked: scope.create_rw_signal(0),
            seen,
            least: scope.create_memo(move |_| dock.layout.with(Layout::least)),
            drawn,
            sources,
            lean,
            references,
        }
    }

    // What is in front

    /// The number of the document that is worked on, which is the one in front of the group that was used last. There
    /// is one as long as anything is open.
    pub fn in_use(&self) -> Option<u64> {
        self.dock.current.get()
    }

    /// The same if it is a PDF.
    pub fn paper_in_use(&self) -> Option<u64> {
        // Not from what follows the tabs, which may not have done so yet.
        let number = self.dock.layout.with_untracked(|layout| layout.in_use().front)?;
        self.references.with_untracked(|all| all.iter().any(|one| one.number == number)).then_some(number)
    }

    /// Whether this document is in front of its group, also while something lies over all of them.
    pub fn is_in_front(&self, number: u64) -> bool {
        self.dock.layout.with(|layout| layout.in_front().contains(&number))
    }

    /// The document in front of a group.
    pub fn front_of(&self, group: GroupKey) -> Option<OpenDocument> {
        self.document(self.dock.layout.with(|layout| layout.group(group)?.front)?)
    }

    /// The one of this kind that was used last of those that can be seen, also while something lies over all of them.
    pub fn seen(&self, kind: Kind) -> Option<u64> {
        self.seen[kind as usize].get()
    }

    /// Whether a PDF that can be seen may draw its pages.
    pub fn is_drawn(&self, number: u64) -> bool {
        self.drawn.with(|drawn| drawn.contains(&number))
    }

    /// Have a PDF draw its pages, in place of the one that was used least if there are too many.
    pub fn draw(&self, number: u64) {
        let (mut now, before) = (vec![number], self.drawn.get_untracked());
        while now.len() < DRAWN
            && let Some(next) =
                Effect::untrack(|| self.dock.last_seen(|tab| before.contains(&tab) && !now.contains(&tab)))
        {
            now.push(next);
        }
        self.drawn.set(now);
    }

    /// Bring the tab of a document into sight, or that of the main document.
    pub fn show(&self, number: Option<u64>) {
        Effect::batch(|| {
            self.settings.set(false);
            self.revealed.set(true);
            self.bring_forward(number);
        });
    }

    /// Bring a PDF into sight, with its pages.
    pub fn show_drawn(&self, number: u64) {
        Effect::batch(|| {
            self.show(Some(number));
            self.draw(number);
        });
    }

    /// Put a document in front of the others, whatever lies over them. Without one, or if it was closed meanwhile, it
    /// is the main document, and where there is none, another file.
    pub fn bring_forward(&self, number: Option<u64>) {
        let is_open = |number: &u64| self.document(*number).is_some();
        if let Some(number) = number.filter(is_open).or_else(|| self.usual(|_| true)) {
            Effect::batch(|| {
                self.dock.show(number);
                self.asked.update(|count| *count += 1);
            });
        }
    }

    /// What is in front where nobody chose: the main document, or else what was opened last.
    fn usual(&self, may_be: impl Fn(u64) -> bool) -> Option<u64> {
        let last = |kind| self.numbers(kind).into_iter().rfind(|number| may_be(*number));
        let main = self.main.get_untracked().filter(|main| self.document(*main).is_some() && may_be(*main));
        main.or_else(|| last(Kind::Source)).or_else(|| last(Kind::Reference)).or_else(|| last(Kind::Lean))
    }

    /// What comes to the front of a group once this one goes from there: the next of its kind, or the one before.
    fn beside(&self, document: &OpenDocument) -> Option<u64> {
        let number = document.number();
        let group = self.dock.layout.with_untracked(|layout| layout.group_of(number).cloned())?;
        let at = group.tabs.iter().position(|tab| *tab == number).filter(|_| group.front == Some(number))?;
        let alike = self.numbers(document.kind());
        let next = group.tabs[at + 1..].iter().find(|tab| alike.contains(tab));
        let next = next.or_else(|| group.tabs[..at].iter().rfind(|tab| alike.contains(tab))).copied();
        next.or_else(|| self.usual(|other| other != number && group.tabs.contains(&other)))
    }

    // What is open

    /// The sources in the order in which they were opened, the main document first.
    pub fn sources(&self) -> ReadSignal<Vec<Rc<SourceView>>> {
        self.sources.read_only()
    }

    pub fn lean_files(&self) -> ReadSignal<Vec<Rc<LeanFile>>> {
        self.lean.read_only()
    }

    pub fn references(&self) -> ReadSignal<Vec<Rc<Reference>>> {
        self.references.read_only()
    }

    /// The sources in the order of their tabs, some of which may have been moved.
    pub fn sources_by_tab(&self) -> Vec<Rc<SourceView>> {
        let source =
            |tab| if let Some(OpenDocument::Source(source)) = self.document(tab) { Some(source) } else { None };
        self.dock.layout.with_untracked(Layout::tabs).into_iter().filter_map(source).collect()
    }

    /// What is open with this number.
    pub fn document(&self, number: u64) -> Option<OpenDocument> {
        let source = |all: &Vec<Rc<SourceView>>| all.iter().find(|one| one.file.number == number).cloned();
        let lean = |all: &Vec<Rc<LeanFile>>| all.iter().find(|one| one.file.number == number).cloned();
        let reference = |all: &Vec<Rc<Reference>>| all.iter().find(|one| one.number == number).cloned();
        let source = self.sources.with_untracked(source).map(OpenDocument::Source);
        source
            .or_else(|| self.lean.with_untracked(lean).map(OpenDocument::Lean))
            .or_else(|| self.references.with_untracked(reference).map(OpenDocument::Reference))
    }

    fn numbers(&self, kind: Kind) -> Vec<u64> {
        match kind {
            Kind::Source => self.sources.with_untracked(|all| all.iter().map(|one| one.file.number).collect()),
            Kind::Lean => self.lean.with_untracked(|all| all.iter().map(|one| one.file.number).collect()),
            Kind::Reference => self.references.with_untracked(|all| all.iter().map(|one| one.number).collect()),
        }
    }

    /// Take in a document that was read. Its tab comes behind the others of its kind, and what is in front stays.
    pub fn open(&self, document: OpenDocument) {
        let (number, place) = (document.number(), self.place_for(document.kind()));
        Effect::batch(|| {
            self.take_in(usize::MAX, document);
            self.dock.add(number, place, false);
        });
    }

    /// Where a new document goes: to the one of its kind that was used last, so that it never covers what is read or
    /// written beside that. What is written counts as one kind where there is no closer one.
    fn place_for(&self, kind: Kind) -> Target {
        let of = |tab: u64| self.document(tab).map(|other| other.kind());
        let is_same = |tab: u64| of(tab) == Some(kind);
        let is_alike = |tab: u64| of(tab).is_some_and(|of| (of == Kind::Reference) == (kind == Kind::Reference));
        self.dock.layout.with_untracked(|layout| {
            let in_front = |is_meant: &dyn Fn(u64) -> bool| layout.used_last(|group| group.front.is_some_and(is_meant));
            let group = in_front(&is_same)
                .or_else(|| in_front(&is_alike))
                .or_else(|| layout.used_last(|group| group.tabs.iter().any(|tab| is_alike(*tab))))
                .unwrap_or(layout.in_use());
            let last = group.tabs.iter().rposition(|tab| of(*tab).is_some_and(|other| other <= kind));
            Target::In(group.key, last.map_or(0, |at| at + 1))
        })
    }

    /// Have it at this place among those of its kind.
    fn take_in(&self, at: usize, document: OpenDocument) {
        fn insert<T: 'static>(list: RwSignal<Vec<T>>, at: usize, one: T) {
            list.update(|list| list.insert(at.min(list.len()), one));
        }
        match document {
            OpenDocument::Source(source) => insert(self.sources, at, source),
            OpenDocument::Lean(lean) => insert(self.lean, at, lean),
            OpenDocument::Reference(reference) => insert(self.references, at, reference),
        }
    }

    /// Have it no longer. Returns its place among those of its kind, if it was there.
    fn forget(&self, document: &OpenDocument) -> Option<usize> {
        let at = self.numbers(document.kind()).iter().position(|one| *one == document.number())?;
        match document {
            OpenDocument::Source(_) => self.sources.update(|all| _ = all.remove(at)),
            OpenDocument::Lean(_) => self.lean.update(|all| _ = all.remove(at)),
            OpenDocument::Reference(_) => self.references.update(|all| _ = all.remove(at)),
        }
        Some(at)
    }

    /// Close a document. What cannot be saved stays open, and the reason is returned.
    pub fn close(&self, document: &OpenDocument) -> Result<(), String> {
        document.settle()?;
        self.give_up(document);
        Ok(())
    }

    /// Close a document as it is. The caller has saved it, or was told that nobody wants what is not saved. The one
    /// beside it comes to the front if it was there, which does not count as used for that.
    pub fn give_up(&self, document: &OpenDocument) {
        let (number, beside) = (document.number(), self.beside(document));
        Effect::batch(|| {
            if self.forget(document).is_none() {
                return;
            }
            document.let_go();
            if let Some(beside) = beside {
                self.dock.uncover(beside);
            }
            self.dock.remove(&[number]);
        });
    }

    /// Have a document that was read anew take the place of this one, which is closed as it is.
    pub fn replace(&self, old: &OpenDocument, new: OpenDocument) {
        Effect::batch(|| {
            let Some(at) = self.forget(old) else { return };
            old.let_go();
            let (number, before) = (new.number(), old.number());
            self.take_in(at, new);
            // It is the same paper for whoever reads it.
            self.drawn.update(|drawn| drawn.iter_mut().filter(|one| **one == before).for_each(|one| *one = number));
            self.dock.swap(before, number);
        });
    }

    /// Write down where the tabs are, and which of them are PDFs. `name` says what a path is called there. Lean files are
    /// left out.
    pub fn write(&self, name: impl Fn(&Path) -> String) -> WorkArea {
        let paper =
            |tab| if let Some(OpenDocument::Reference(paper)) = self.document(tab) { Some(paper) } else { None };
        let tabs = self.dock.layout.with_untracked(Layout::tabs);
        let layout = self.dock.write(|tab| {
            let path = match self.document(tab)? {
                OpenDocument::Source(source) => source.file.path(),
                OpenDocument::Reference(paper) => paper.path.clone(),
                OpenDocument::Lean(_) => return None,
            };
            // Each has a line of its own.
            Some(name(&path)).filter(|name| !name.contains(['\n', '\r']))
        });
        WorkArea { pdfs: tabs.into_iter().filter_map(paper).map(|paper| name(&paper.path)).collect(), layout }
    }

    /// Arrange what is open as it was written down. `known` finds the number of a document by its name in the text. If
    /// the text makes no sense, everything stays where it is. Returns what is not in the text, and is where a new one
    /// would be.
    pub fn arrange(&self, text: &str, known: impl FnMut(&str) -> Option<u64>) -> Vec<u64> {
        let mut others = self.dock.layout.with_untracked(Layout::tabs);
        Effect::batch(|| {
            if !self.dock.read(text, known) {
                return others.clear();
            }
            others.retain(|tab| self.dock.layout.with_untracked(|layout| layout.group_of(*tab).is_none()));
            for tab in &others {
                let document = self.document(*tab).expect("a document that is open");
                self.dock.add(*tab, self.place_for(document.kind()), false);
            }
        });
        others
    }

    /// Put the sources in this order, in the places that they have among the other tabs of their groups. Those that are
    /// equal in it stay as they are.
    pub fn order_sources<K: Ord>(&self, order: impl FnMut(&Rc<SourceView>) -> K) {
        let mut sources = self.sources_by_tab();
        sources.sort_by_key(order);
        let numbers: Vec<u64> = sources.iter().map(|source| source.file.number).collect();
        let groups: Vec<Group> =
            self.dock.layout.with_untracked(|layout| layout.groups().into_iter().cloned().collect());
        Effect::batch(|| {
            for group in groups {
                let mut own = numbers.iter().filter(|number| group.tabs.contains(number));
                let next = |tab| if numbers.contains(tab) { own.next().expect("one for each") } else { tab };
                let place = Target::In(group.key, usize::MAX);
                group.tabs.iter().map(next).for_each(|tab| self.dock.add(*tab, place, false));
            }
            self.sources.set(sources);
        });
    }

    // What lies over the tabs

    /// Whether the conversation takes the place of the tabs.
    pub fn is_lemma_expanded(&self) -> bool {
        self.layout.with(|layout| layout.expanded) && !self.revealed.get() && !self.settings.get()
    }

    /// Whether the tabs have their place.
    pub fn tabs_show(&self) -> bool {
        !self.is_lemma_expanded()
    }
}
