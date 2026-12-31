//! Typst: papers that are typeset while they are written.
//!
//! A program of its own does that, which is told the text of every open file and
//! answers with pages of just that text. Another one, Tinymist, helps with writing.
//! Either may be missing, and the texts are edited and saved all the same.
//!
//! * [`engine`] makes the pages, by way of [`process`], which speaks [`wire`].
//! * [`syntax`] reads a source as Typst does, and [`names`] all sources of a paper.

pub mod engine;
pub mod names;
pub mod process;
pub mod syntax;
pub mod wire;

pub use engine::Engine;

use std::path::{Path, PathBuf};

/// Names the program that typesets, ahead of the one beside this one.
pub const PROGRAM_VARIABLE: &str = "EXPOSITION_TYPST";
const PROGRAM: &str = if cfg!(windows) { "exposition-typst.exe" } else { "exposition-typst" };

/// Shown when it is not there.
pub const GUIDANCE: &str = "The part of eXposition that typesets Typst is not installed. It is a program of its own, \
                            exposition-typst, which belongs in the same folder. Your files can be edited and saved \
                            without it. Once it is there, typeset again.";

/// Whether a file is Typst by its name.
pub fn is_document(path: &Path) -> bool {
    path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("typ"))
}

/// The program that typesets, if it is there.
pub fn locate() -> Option<PathBuf> {
    let named = std::env::var_os(PROGRAM_VARIABLE).map(PathBuf::from).filter(|path| path.is_absolute());
    let beside = || {
        let folder = std::env::current_exe().ok()?.parent()?.to_path_buf();
        // Cargo puts the tests one folder further down.
        [folder.join(PROGRAM), folder.parent()?.join(PROGRAM)].into_iter().find(|path| path.is_file())
    };
    named.map_or_else(beside, |named| named.is_file().then_some(named))
}
