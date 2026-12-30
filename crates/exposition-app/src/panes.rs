//! The panes of the window, the documents that are open in them, and which of these is in front.
//!
//! A document has a number for as long as it is open, whatever becomes of its path. Opened again it is another
//! document with another number. There is one way in and one way out for all of them, so that nothing is forgotten
//! that has to be told of it.

use std::rc::Rc;

use floem::prelude::*;
use floem::reactive::ReadSignal;

use crate::layout::Arrangement;
use crate::lean::LeanFile;
use crate::reader::reference::Reference;
use crate::source::SourceView;

/// An open document.
#[derive(Clone)]
pub enum OpenDocument {
    Source(Rc<SourceView>),
    Lean(Rc<LeanFile>),
    Reference(Rc<Reference>),
}

impl OpenDocument {
    pub fn number(&self) -> u64 {
        match self {
            Self::Source(source) => source.file.number,
            Self::Lean(lean) => lean.file.number,
            Self::Reference(reference) => reference.number,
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

/// Which panes are shown, what is open, and what of it is in front in the working area.
#[derive(Clone, Copy)]
pub struct Panes {
    /// What the researcher arranged, and what is remembered.
    pub layout: RwSignal<Arrangement>,
    /// Something behind the expanded conversation was asked for. It shows until
    /// the researcher goes back, and the arrangement stays as it is.
    pub revealed: RwSignal<bool>,
    /// Settings lie over what is in front.
    pub settings: RwSignal<bool>,
    /// The number of the document in front. Nothing is there only while nothing is open, or for a moment.
    front: RwSignal<Option<u64>>,
    sources: RwSignal<Vec<Rc<SourceView>>>,
    lean: RwSignal<Vec<Rc<LeanFile>>>,
    references: RwSignal<Vec<Rc<Reference>>>,
}

impl Panes {
    pub fn new(scope: Scope) -> Self {
        Self {
            layout: scope.create_rw_signal(Arrangement::default()),
            revealed: scope.create_rw_signal(false),
            settings: scope.create_rw_signal(false),
            front: scope.create_rw_signal(None),
            sources: scope.create_rw_signal(Vec::new()),
            lean: scope.create_rw_signal(Vec::new()),
            references: scope.create_rw_signal(Vec::new()),
        }
    }

    // What is in front

    /// The number of the document in front.
    pub fn front(&self) -> Option<u64> {
        self.front.get()
    }

    /// Whether this document is in front, also while Settings lie over it.
    pub fn is_in_front(&self, number: u64) -> bool {
        self.front.with(|front| *front == Some(number))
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
    /// is up to the window which one comes there.
    pub fn bring_forward(&self, number: Option<u64>) {
        self.front.set(number.filter(|number| self.is_open(*number)));
    }

    // What is open

    /// Whether the document with this number is still open.
    pub fn is_open(&self, number: u64) -> bool {
        self.sources.with_untracked(|all| all.iter().any(|one| one.file.number == number))
            || self.lean.with_untracked(|all| all.iter().any(|one| one.file.number == number))
            || self.references.with_untracked(|all| all.iter().any(|one| one.number == number))
    }

    /// The sources in the order of their tabs, the main document first.
    pub fn sources(&self) -> ReadSignal<Vec<Rc<SourceView>>> {
        self.sources.read_only()
    }

    pub fn lean_files(&self) -> ReadSignal<Vec<Rc<LeanFile>>> {
        self.lean.read_only()
    }

    pub fn references(&self) -> ReadSignal<Vec<Rc<Reference>>> {
        self.references.read_only()
    }

    /// Take in a document that was read. Its tab comes behind the others of its kind.
    pub fn open(&self, document: OpenDocument) {
        self.open_at(usize::MAX, document);
    }

    /// Take it in at this place among those of its kind.
    pub fn open_at(&self, at: usize, document: OpenDocument) {
        fn insert<T: 'static>(list: RwSignal<Vec<T>>, at: usize, one: T) {
            list.update(|list| list.insert(at.min(list.len()), one));
        }
        match document {
            OpenDocument::Source(source) => insert(self.sources, at, source),
            OpenDocument::Lean(lean) => insert(self.lean, at, lean),
            OpenDocument::Reference(reference) => insert(self.references, at, reference),
        }
    }

    /// Close a document. What cannot be saved stays open, and the reason is returned.
    pub fn close(&self, document: &OpenDocument) -> Result<(), String> {
        document.settle()?;
        self.give_up(document);
        Ok(())
    }

    /// Close a document as it is. The caller has saved it, or was told that nobody wants what is not saved. The one
    /// beside it comes to the front if it was there. Returns its place among those of its kind.
    pub fn give_up(&self, document: &OpenDocument) -> usize {
        let number = document.number();
        let all: Vec<u64> = match document {
            OpenDocument::Source(_) => {
                self.sources.with_untracked(|all| all.iter().map(|one| one.file.number).collect())
            }
            OpenDocument::Lean(_) => self.lean.with_untracked(|all| all.iter().map(|one| one.file.number).collect()),
            OpenDocument::Reference(_) => {
                self.references.with_untracked(|all| all.iter().map(|one| one.number).collect())
            }
        };
        let Some(at) = all.iter().position(|one| *one == number) else { return all.len() };
        let beside = all.get(at + 1).or_else(|| all.get(at.checked_sub(1)?)).copied();
        Effect::batch(|| {
            document.let_go();
            if self.front.get_untracked() == Some(number) {
                self.front.set(beside);
            }
            match document {
                OpenDocument::Source(_) => _ = self.sources.try_update(|all| all.remove(at)),
                OpenDocument::Lean(_) => _ = self.lean.try_update(|all| all.remove(at)),
                OpenDocument::Reference(_) => _ = self.references.try_update(|all| all.remove(at)),
            }
        });
        at
    }

    /// Have a document that was read anew take the place of this one, which is closed as it is.
    pub fn replace(&self, old: &OpenDocument, new: OpenDocument) {
        let (number, was_in_front) = (new.number(), self.front.get_untracked() == Some(old.number()));
        Effect::batch(|| {
            let at = self.give_up(old);
            self.open_at(at, new);
            if was_in_front {
                self.front.set(Some(number));
            }
        });
    }

    /// Put the tabs of the sources in this order. Those that are equal in it stay as they are.
    pub fn order_sources<K: Ord>(&self, order: impl FnMut(&Rc<SourceView>) -> K) {
        self.sources.update(|all| all.sort_by_key(order));
    }

    /// Whether the conversation takes the place of the tabs.
    pub fn is_lemma_expanded(&self) -> bool {
        self.layout.with(|layout| layout.expanded) && !self.revealed.get() && !self.settings.get()
    }
}
