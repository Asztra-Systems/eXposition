//! TexLab, as the desktop uses it: one language server for a project, which
//! answers from the texts it is given and from the files beside them.
//!
//! It is somebody else's program and may be missing. Nothing here installs or
//! fetches it, and nothing but help with writing depends on it. The document,
//! its history and the builds stay where they are.
//!
//! * [`session`] is the conversation with one server.

pub mod session;

use std::path::{Path, PathBuf};

/// Names the program to use, ahead of everything else.
pub const PROGRAM_VARIABLE: &str = "EXPOSITION_TEXLAB";

const PROGRAM: &str = if cfg!(windows) { "texlab.exe" } else { "texlab" };

/// Find an installed TexLab, or say what is missing.
pub fn locate() -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os(PROGRAM_VARIABLE).map(PathBuf::from) {
        let is_usable = named.is_absolute() && named.is_file();
        let message = || format!("{PROGRAM_VARIABLE} names {}, which is no program.", named.display());
        return is_usable.then(|| named.clone()).ok_or_else(message);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    find(std::env::split_paths(&path).chain(usual_folders())).ok_or_else(|| {
        format!("TexLab was not found. Install it so that it is on PATH, or set {PROGRAM_VARIABLE} to {PROGRAM}.")
    })
}

fn find(folders: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    let programs = folders.filter(|folder| folder.is_absolute()).map(|folder| folder.join(PROGRAM));
    programs.into_iter().find(|program| program.is_file())
}

/// Where Cargo, WinGet and Scoop put programs.
fn usual_folders() -> Vec<PathBuf> {
    let below = |variable: &str, folder: &str| std::env::var_os(variable).map(|home| Path::new(&home).join(folder));
    let folders = [
        below("USERPROFILE", ".cargo/bin"),
        below("LOCALAPPDATA", "Microsoft/WinGet/Links"),
        below("LOCALAPPDATA", "Programs/texlab"),
        below("USERPROFILE", "scoop/shims"),
        below("HOME", ".cargo/bin"),
    ];
    folders.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_folder_with_the_program_counts() {
        let dir = tempfile::tempdir().unwrap();
        let folders = ["a", "b", "c"].map(|name| dir.path().join(name));
        folders.iter().for_each(|folder| std::fs::create_dir(folder).unwrap());
        let all = || std::iter::once(PathBuf::from("here")).chain(folders.clone());
        assert_eq!(find(all()), None);
        for folder in &folders[1..] {
            std::fs::write(folder.join(PROGRAM), "").unwrap();
        }
        assert_eq!(find(all()), Some(folders[1].join(PROGRAM)));
    }
}
