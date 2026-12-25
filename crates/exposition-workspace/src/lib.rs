//! Project services without any user interface.
//!
//! * [`files`] reads and safely replaces files, and tracks what is saved.
//! * [`changes`] follows source ranges through edits, checks proposed edits
//!   against the current text and keeps the record that lets one response be
//!   reversed later.
//! * [`passage`] finds the paragraph or environment around a position.
//! * [`builds`] decides which build runs next and which results still count.
//! * [`tex`] compiles LaTeX, reads the PDF and maps its glyphs to the source.
//!
//! Offsets are byte offsets into UTF-8 text throughout. A document *revision*
//! is a counter that grows with every edit, undo and redo included.

pub mod builds;
pub mod changes;
pub mod files;
pub mod passage;
pub mod project;
pub mod tex;
