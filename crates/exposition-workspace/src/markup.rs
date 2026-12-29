//! What a source says about its labels, in LaTeX or in Typst.
//!
//! The two are read by [`crate::tex::syntax`] and by [`crate::typst::syntax`]. What
//! asks here does not have to know which it is.

use std::ops::Range;

use crate::project::Kind;
use crate::tex::statement::{self, Statements};
use crate::tex::syntax::{self, Context};
use crate::typst::syntax::Parsed;

/// The keys of the labels that a text gives.
pub fn labels(kind: Kind, text: &str) -> Vec<Range<usize>> {
    match kind {
        Kind::Typst => Parsed::of(text).labels(),
        _ => syntax::labels(text),
    }
}

/// A text that is asked about several places.
pub enum Labelled<'a> {
    Tex(Statements<'a>),
    Typst(Box<Parsed>),
}

impl<'a> Labelled<'a> {
    pub fn of(kind: Kind, text: &'a str) -> Self {
        match kind {
            Kind::Typst => Self::Typst(Box::new(Parsed::of(text))),
            _ => Self::Tex(Statements::of(text)),
        }
    }

    /// The labels of what is around an offset.
    pub fn labels_at(&self, offset: usize) -> Vec<Range<usize>> {
        match self {
            Self::Tex(statements) => statements.labels_at(offset),
            Self::Typst(parsed) => parsed.labels_at(offset),
        }
    }

    /// The labels of the statement that an offset is in or at the edge of. A heading
    /// is none.
    pub fn stated_at(&self, offset: usize) -> Vec<Range<usize>> {
        match self {
            Self::Tex(statements) => statements.stated_at(offset),
            Self::Typst(parsed) => parsed.stated_at(offset),
        }
    }
}

/// Where a label of an older text is in a newer one, if that is certain.
pub fn carry(kind: Kind, old: &str, label: &Range<usize>, new: &str) -> Option<Range<usize>> {
    match kind {
        Kind::Typst => Parsed::of(old).carry(label, new),
        _ => statement::carry(old, label, new),
    }
}

/// All of what has a label: a theorem, an equation or the item of a list.
/// `None` for a heading, and for a label that belongs to nothing.
pub fn stated(kind: Kind, text: &str, label: &Range<usize>) -> Option<Range<usize>> {
    match kind {
        Kind::Typst => Parsed::of(text).stated(label),
        _ => Statements::of(text).stated(label),
    }
}

/// A text without what a reader does not see of it: comments, and how it is spaced.
pub fn plain(kind: Kind, text: &str) -> String {
    match kind {
        Kind::Typst => Parsed::of(text).plain(),
        _ => statement::plain(text),
    }
}

/// The name at an offset that something can be said about.
pub fn thing_at(kind: Kind, text: &str, offset: usize) -> Option<Range<usize>> {
    match kind {
        Kind::Typst => Parsed::of(text).thing_at(offset),
        _ => syntax::thing_at(text, offset),
    }
}

/// What is being written at the caret.
pub fn context(kind: Kind, text: &str, caret: usize) -> Context {
    match kind {
        Kind::Tex => syntax::context(text, caret),
        Kind::Typst => Parsed::of(text).context(caret),
        _ => syntax::entry_context(text, caret),
    }
}

/// The other half of what opens something.
pub fn closer(kind: Kind, opener: char) -> Option<char> {
    match (kind, opener) {
        (Kind::Typst, '$' | '"') => Some(opener),
        _ => syntax::closer(opener),
    }
}

/// Whether what is written at the caret gets its other half.
pub fn wants_closing(kind: Kind, text: &str, caret: usize, opener: char) -> bool {
    match kind {
        Kind::Typst => Parsed::of(text).wants_closing(caret, opener),
        _ => syntax::wants_closing(text, caret, opener),
    }
}
