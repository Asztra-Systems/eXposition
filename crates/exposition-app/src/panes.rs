//! The panes of the window, the documents that are open in them, and where the tabs of these are.
//!
//! A document has a number for as long as it is open, whatever becomes of its path. Opened again it is another
//! document with another number. Its tab in the dock has the same number. There is one way in and one way out for all
//! of them, so that what is open and what has a tab is always the same, and nothing is forgotten that has to be told
//! of it.

use std::path::PathBuf;
use std::rc::Rc;

use floem::kurbo::Size;
use floem::prelude::*;
use floem::reactive::ReadSignal;
use xvc_core::{Dock, Group, GroupKey, Layout, Rules, Target};

use crate::file::OpenFile;
use crate::layout::Arrangement;
use crate::lean::LeanFile;
use crate::reader::reference::Reference;
use crate::source::SourceView;

/// All tabs are in one group.
const RULES: Rules = Rules { least: Size::new(240.0, 120.0), has_bottom: false, may_split: false };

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
            Self::Reference(reference) => reference.reader.focus(),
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
    /// The tabs, and which of them are in front. Tabs come and go only here. The pointer can move them.
    pub dock: Dock,
    /// The number of the main document. It can become another one of those that are open.
    pub main: Memo<Option<u64>>,
    sources: RwSignal<Vec<Rc<SourceView>>>,
    lean: RwSignal<Vec<Rc<LeanFile>>>,
    references: RwSignal<Vec<Rc<Reference>>>,
}

impl Panes {
    pub fn new(scope: Scope, main: Memo<Option<u64>>) -> Self {
        Self {
            layout: scope.create_rw_signal(Arrangement::default()),
            revealed: scope.create_rw_signal(false),
            settings: scope.create_rw_signal(false),
            dock: Dock::new(scope, RULES),
            main,
            sources: scope.create_rw_signal(Vec::new()),
            lean: scope.create_rw_signal(Vec::new()),
            references: scope.create_rw_signal(Vec::new()),
        }
    }

    // What is in front

    /// The number of the document that is worked on, which is the one in front of the group that was used last. There
    /// is one as long as anything is open.
    pub fn in_use(&self) -> Option<u64> {
        self.dock.current.get()
    }

    /// Whether this document is in front of its group, also while something lies over all of them.
    pub fn is_in_front(&self, number: u64) -> bool {
        self.dock.layout.with(|layout| layout.in_front().contains(&number))
    }

    /// The document in front of a group.
    pub fn front_of(&self, group: GroupKey) -> Option<OpenDocument> {
        self.document(self.dock.layout.with(|layout| layout.group(group)?.front)?)
    }

    /// Bring the tab of a document into sight, or that of the main document.
    pub fn show(&self, number: Option<u64>) {
        Effect::batch(|| {
            self.settings.set(false);
            self.revealed.set(true);
            self.bring_forward(number);
        });
    }

    /// Put a document in front of the others, whatever lies over them. Without one, or if it was closed meanwhile, it
    /// is the main document, and where there is none, another file.
    pub fn bring_forward(&self, number: Option<u64>) {
        let is_open = |number: &u64| self.document(*number).is_some();
        if let Some(number) = number.filter(is_open).or_else(|| self.usual(|_| true)) {
            self.dock.show(number);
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

    /// Everything that is open, in the order of the tabs, some of which may have been moved.
    pub fn by_tab(&self) -> Vec<OpenDocument> {
        let tabs = self.dock.layout.with_untracked(Layout::tabs);
        tabs.into_iter().filter_map(|tab| self.document(tab)).collect()
    }

    /// The sources in the order of their tabs.
    pub fn sources_by_tab(&self) -> Vec<Rc<SourceView>> {
        let source = |document| if let OpenDocument::Source(source) = document { Some(source) } else { None };
        self.by_tab().into_iter().filter_map(source).collect()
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
        let (number, kind) = (document.number(), document.kind());
        let is_before = |tab: &u64| self.document(*tab).is_some_and(|other| other.kind() <= kind);
        let place = self.dock.layout.with_untracked(|layout| {
            let group = layout.in_use();
            Target::In(group.key, group.tabs.iter().rposition(is_before).map_or(0, |at| at + 1))
        });
        Effect::batch(|| {
            self.take_in(usize::MAX, document);
            self.dock.add(number, place, false);
        });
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
    /// beside it comes to the front if it was there.
    pub fn give_up(&self, document: &OpenDocument) {
        let (number, used) = (document.number(), self.dock.current.get_untracked());
        let beside = self.beside(document);
        Effect::batch(|| {
            if self.forget(document).is_none() {
                return;
            }
            document.let_go();
            if let Some(beside) = beside {
                self.dock.show(beside);
            }
            self.dock.remove(&[number]);
            // Another group may be the one that is worked in.
            if let Some(used) = used.filter(|used| *used != number) {
                self.dock.show(used);
            }
        });
    }

    /// Have a document that was read anew take the place of this one, which is closed as it is.
    pub fn replace(&self, old: &OpenDocument, new: OpenDocument) {
        Effect::batch(|| {
            let Some(at) = self.forget(old) else { return };
            old.let_go();
            let number = new.number();
            self.take_in(at, new);
            self.dock.swap(old.number(), number);
        });
    }

    /// Put the sources in this order, in the places that they have among the other tabs of their groups. Those that are
    /// equal in it stay as they are.
    pub fn order_sources<K: Ord>(&self, order: impl FnMut(&Rc<SourceView>) -> K) {
        let mut sources = self.sources_by_tab();
        sources.sort_by_key(order);
        let numbers: Vec<u64> = sources.iter().map(|source| source.file.number).collect();
        Effect::batch(|| {
            self.order_tabs(|group| {
                let mut own = numbers.iter().filter(|number| group.tabs.contains(number));
                let next = |tab| if numbers.contains(tab) { own.next().expect("one for each") } else { tab };
                group.tabs.iter().map(next).copied().collect()
            });
            self.sources.set(sources);
        });
    }

    /// Put everything that is open in this order, and leave it in its group.
    pub fn order<K: Ord>(&self, order: impl Fn(&OpenDocument) -> K) {
        Effect::batch(|| {
            self.order_tabs(|group| {
                let mut tabs = group.tabs.clone();
                tabs.sort_by_key(|tab| self.document(*tab).map(|document| order(&document)));
                tabs
            });
            self.sources.set(self.sources_by_tab());
        });
    }

    /// Give each group its tabs in another order.
    fn order_tabs(&self, order: impl Fn(&Group) -> Vec<u64>) {
        let groups: Vec<Group> =
            self.dock.layout.with_untracked(|layout| layout.groups().into_iter().cloned().collect());
        for group in groups {
            order(&group).into_iter().for_each(|tab| self.dock.add(tab, Target::In(group.key, usize::MAX), false));
        }
    }

    // What lies over the tabs

    /// Whether the conversation takes the place of the tabs.
    pub fn is_lemma_expanded(&self) -> bool {
        self.layout.with(|layout| layout.expanded) && !self.revealed.get() && !self.settings.get()
    }

    /// Whether the tabs have their place. Without a paper there would be nothing else.
    pub fn tabs_show(&self) -> bool {
        self.main.with(Option::is_none) || !self.is_lemma_expanded()
    }
}
