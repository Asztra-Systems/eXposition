//! Project services without any user interface.
//!
//! * [`files`] reads and safely replaces files, and tracks what is saved.
//! * [`changes`] follows source ranges through edits, checks proposed edits
//!   against the current text and keeps the record that lets one response be
//!   reversed later.
//! * [`passage`] finds the paragraph or environment around a position.
//! * [`builds`] decides which build runs next, which results still count, and
//!   which can be used again.
//! * [`project`] lists the files of a project and finds its main document, and
//!   [`arrange`] makes, renames, moves and deletes them without losing any.
//! * [`history`] keeps what the files of a project were like before, and brings it
//!   back.
//! * [`export`] packs the sources of a paper, and saves what leaves a project.
//! * [`fence`] keeps builds for tests in a folder of their own.
//! * [`search`] finds and replaces text in a source, and finds it in a project.
//! * [`tex`] compiles LaTeX, reads the PDF and maps its glyphs to the source.
//! * [`state`] is what the desktop and Lemma share on disk, with its locks.
//! * [`unsaved`] keeps text there that cannot be saved where it belongs.
//! * [`lemma`] is what is known here of Lemma, which is a program of its own: whether
//!   it is the one that it should be, what its requests mean, and what became of them.
//! * [`runs`] has the record of the demonstration that was here before it.
//! * [`wire`] is the connection between the two.
//! * [`lean`] talks to Lean's language server for the desktop, and [`language`] to
//!   those of LaTeX and Typst. [`server`] runs the process of each.
//! * [`proofs`] keeps which statement of a paper corresponds to which declaration in
//!   Lean, and says what became of either.
//! * [`markup`] reads a source in whichever of the two it is written.
//! * [`research`] reads bibliographies and citations, and keeps what a researcher noted
//!   in the papers they stand for.
//! * [`typst`] typesets papers in Typst, in a program of its own.
//! * [`rehearsal`] holds and traces steps in development builds.
//!
//! Offsets are byte offsets into UTF-8 text throughout. A document *revision*
//! is a counter that grows with every edit, undo and redo included.

pub mod arrange;
pub mod builds;
pub mod changes;
pub mod export;
pub mod fence;
pub mod files;
pub mod history;
pub mod incoming;
pub mod language;
pub mod lean;
pub mod lemma;
pub mod markup;
pub mod os;
pub mod passage;
pub mod project;
pub mod proofs;
pub mod rehearsal;
pub mod research;
pub mod runs;
pub mod search;
pub mod server;
pub mod state;
pub mod tex;
pub mod typst;
pub mod unsaved;
pub mod wire;
