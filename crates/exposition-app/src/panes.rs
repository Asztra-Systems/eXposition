//! The panes of the window, and which of the open documents is in front.
//!
//! A document has a number for as long as it is open, whatever becomes of its path. Opened again it is another
//! document with another number.

use floem::prelude::*;

use crate::layout::Arrangement;

/// Which panes are shown, and what is in front in the working area.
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
}

impl Panes {
    pub fn new(scope: Scope) -> Self {
        Self {
            layout: scope.create_rw_signal(Arrangement::default()),
            revealed: scope.create_rw_signal(false),
            settings: scope.create_rw_signal(false),
            front: scope.create_rw_signal(None),
        }
    }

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

    /// Put a document in front of the others, whatever lies over them. Without one it is up to the window which one
    /// comes there.
    pub fn bring_forward(&self, number: Option<u64>) {
        self.front.set(number);
    }

    /// Whether the conversation takes the place of the tabs.
    pub fn is_lemma_expanded(&self) -> bool {
        self.layout.with(|layout| layout.expanded) && !self.revealed.get() && !self.settings.get()
    }
}
