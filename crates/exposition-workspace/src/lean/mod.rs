//! Lean, as the desktop uses it: one language server for a Lake project.
//!
//! * [`project`] finds the project of a file and says what it lacks.
//! * [`session`] is the conversation with one server: the open files, what was
//!   asked about them, and which answers still count.
//! * [`server`] runs the process and reads what it writes.
//! * [`frames`], [`uri`] and [`positions`] are the protocol's envelope, its
//!   names of files and its way of counting.
//! * [`declaration`] finds a proof by the name of its theorem.
//! * [`abbreviations`] turns `\alpha` into α.

pub mod abbreviations;
pub mod declaration;
pub mod frames;
pub mod inspection;
pub mod names;
pub mod positions;
pub mod project;
pub mod server;
pub mod session;
pub mod uri;
