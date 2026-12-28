//! Language servers, as the desktop uses them: one for a project and a language,
//! which answers from the texts it is given and from the files beside them.
//!
//! They are somebody else's programs and may be missing. Nothing here installs or
//! fetches one, and nothing but help with writing depends on it. The document,
//! its history and the builds stay where they are.
//!
//! * [`session`] is the conversation with one server.

pub mod session;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::project::Kind;

/// The programs there are. Each knows one language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    TexLab,
    Tinymist,
}

impl Program {
    pub fn name(self) -> &'static str {
        match self {
            Self::TexLab => "TexLab",
            Self::Tinymist => "Tinymist",
        }
    }

    /// Names the program to use, ahead of everything else.
    pub fn variable(self) -> &'static str {
        match self {
            Self::TexLab => "EXPOSITION_TEXLAB",
            Self::Tinymist => "EXPOSITION_TINYMIST",
        }
    }

    fn file(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Self::TexLab, true) => "texlab.exe",
            (Self::TexLab, false) => "texlab",
            (Self::Tinymist, true) => "tinymist.exe",
            (Self::Tinymist, false) => "tinymist",
        }
    }

    /// Whether it knows the language of a file.
    pub fn knows(self, path: &Path) -> bool {
        match self {
            Self::TexLab => Kind::of(path) == Kind::Tex || is_bibliography(path),
            Self::Tinymist => Kind::of(path) == Kind::Typst,
        }
    }

    /// Find it where it is installed, or say what is missing.
    pub fn locate(self) -> Result<PathBuf, String> {
        let (variable, file) = (self.variable(), self.file());
        if let Some(named) = std::env::var_os(variable).map(PathBuf::from) {
            let is_usable = named.is_absolute() && named.is_file();
            let message = || format!("{variable} names {}, which is no program.", named.display());
            return is_usable.then(|| named.clone()).ok_or_else(message);
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        find(file, std::env::split_paths(&path).chain(self.usual_folders())).ok_or_else(|| {
            format!("{} was not found. Install it so that it is on PATH, or set {variable} to {file}.", self.name())
        })
    }

    /// Where Cargo, WinGet and Scoop put programs.
    fn usual_folders(self) -> Vec<PathBuf> {
        let below = |variable: &str, folder: &str| std::env::var_os(variable).map(|home| Path::new(&home).join(folder));
        let own = format!("Programs/{}", self.name().to_lowercase());
        let folders = [
            below("USERPROFILE", ".cargo/bin"),
            below("LOCALAPPDATA", "Microsoft/WinGet/Links"),
            below("LOCALAPPDATA", &own),
            below("USERPROFILE", "scoop/shims"),
            below("HOME", ".cargo/bin"),
        ];
        folders.into_iter().flatten().collect()
    }

    /// How it is started, so that it answers from the project alone.
    fn command(self, program: &Path, root: &Path) -> Command {
        let mut command = Command::new(program);
        // A process keeps the folder it is in from being renamed.
        command.current_dir(program.parent().unwrap_or(root));
        // TexLab would ask a TeX distribution for every file it has, and look for a
        // previewer.
        let system = std::env::var_os("SystemRoot").map(|root| Path::new(&root).join("System32"));
        command.env("PATH", system.unwrap_or_default());
        if self == Self::Tinymist {
            command.args(["lsp", "--ignore-system-fonts"]);
            // It would fetch a list of packages, and those that a paper names.
            // Nobody answers here.
            for proxy in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
                command.env(proxy, "http://127.0.0.1:9");
            }
        }
        command
    }

    /// What it is told of itself when it starts.
    fn options(self) -> Value {
        match self {
            Self::TexLab => Value::Null,
            // It typesets nothing. That is done elsewhere, once for every edit.
            Self::Tinymist => json!({
                "syntaxOnly": "enable", "exportPdf": "never", "compileStatus": "disable", "systemFonts": false,
            }),
        }
    }
}

fn is_bibliography(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("bib"))
}

fn find(program: &str, folders: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    let programs = folders.filter(|folder| folder.is_absolute()).map(|folder| folder.join(program));
    programs.into_iter().find(|program| program.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_folder_with_the_program_counts() {
        let dir = tempfile::tempdir().unwrap();
        let folders = ["a", "b", "c"].map(|name| dir.path().join(name));
        folders.iter().for_each(|folder| std::fs::create_dir(folder).unwrap());
        let file = Program::Tinymist.file();
        let all = || std::iter::once(PathBuf::from("here")).chain(folders.clone());
        assert_eq!(find(file, all()), None);
        for folder in &folders[1..] {
            std::fs::write(folder.join(file), "").unwrap();
        }
        assert_eq!(find(file, all()), Some(folders[1].join(file)));
    }

    #[test]
    fn each_program_has_a_language_of_its_own() {
        let knows = |program: Program| ["a.tex", "a.bib", "a.typ", "a.md"].map(|name| program.knows(Path::new(name)));
        assert_eq!(knows(Program::TexLab), [true, true, false, false]);
        assert_eq!(knows(Program::Tinymist), [false, false, true, false]);
    }
}
