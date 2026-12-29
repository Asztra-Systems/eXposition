//! The papers of others: what a bibliography says of them, and what a researcher
//! notes about them.
//!
//! * [`bib`] reads a bibliography as it is written.
//! * [`cites`] finds where a source cites, and [`shelf`] what can be cited.
//! * [`placing`] says how something is cited at a place, and [`entry`] what is added to a
//!   bibliography.
//! * [`identifier`] reads a DOI or a number of arXiv, [`fetch`] asks a public register for
//!   it, and [`records`] makes an entry of the answer.
//! * [`library`] keeps which PDF a citation stands for, and the notes in it.

pub mod bib;
pub mod cites;
pub mod entry;
pub mod fetch;
pub mod identifier;
pub mod library;
pub mod placing;
pub mod records;
pub mod shelf;
