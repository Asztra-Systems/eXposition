//! Lean, as the desktop uses it: one language server for a Lake project.
//!
//! * [`project`] finds the project of a file and says what it lacks.
//! * [`session`] is the conversation with one server: the open files, what was
//!   asked about them, and which answers still count.
//! * [`server`] runs the process and reads what it writes.
//! * [`frames`], [`uri`] and [`positions`] are the protocol's envelope, its
//!   names of files and its way of counting.
//! * [`rpc`] keeps count of what Lean holds for us, and [`rich`] reads goals whose
//!   parts can be looked into.
//! * [`edits`] says whether something that Lean offers to write may be written.
//! * [`outline`] and [`tokens`] are what files declare and what is unfinished.
//! * [`code`] reads the surface of a file without Lean, and [`declaration`]
//!   finds a proof by the name of its theorem.
//! * [`abbreviations`] turns `\alpha` into α.

pub mod abbreviations;
pub mod code;
pub mod declaration;
pub mod edits;
pub mod frames;
pub mod inspection;
pub mod names;
pub mod outline;
pub mod positions;
pub mod project;
pub mod rich;
pub mod rpc;
pub mod server;
pub mod session;
pub mod tokens;
pub mod uri;
