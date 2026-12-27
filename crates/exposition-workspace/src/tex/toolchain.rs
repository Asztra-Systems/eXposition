//! TeX toolchain discovery.
//!
//! Discovery is read-only: a configured bin directory, then `PATH`, then the
//! well-known install locations of TinyTeX, TeX Live and MiKTeX. Nothing is
//! ever installed.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::latexmk::Latexmk;
use crate::os;

/// Names the bin directory to use, ahead of everything else.
pub const BIN_VARIABLE: &str = "EXPOSITION_TEX_BIN";

/// Shown when no toolchain is found.
pub const GUIDANCE: &str = "No LaTeX toolchain was found. Install TeX Live, MiKTeX or TinyTeX so that pdflatex is on PATH, \
                            or set EXPOSITION_TEX_BIN to its bin directory. Then start eXposition again.";

/// The program that makes the pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Compiler {
    #[default]
    PdfLatex,
    XeLatex,
    LuaLatex,
}

impl Compiler {
    pub const ALL: [Self; 3] = [Self::PdfLatex, Self::XeLatex, Self::LuaLatex];

    pub fn name(self) -> &'static str {
        match self {
            Self::PdfLatex => "pdfLaTeX",
            Self::XeLatex => "XeLaTeX",
            Self::LuaLatex => "LuaLaTeX",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Self::PdfLatex => "pdflatex",
            Self::XeLatex => "xelatex",
            Self::LuaLatex => "lualatex",
        }
    }

    /// The one that a package asks for in an error message.
    pub fn wanted_by(message: &str) -> Option<Self> {
        let message = message.to_lowercase();
        let asks = ["require", "must", "need"].iter().any(|word| message.contains(word));
        let named = |names: [&str; 2]| names.iter().any(|name| message.contains(name));
        match (asks, named(["xetex", "xelatex"]), named(["luatex", "lualatex"])) {
            (true, true, _) => Some(Self::XeLatex),
            (true, _, true) => Some(Self::LuaLatex),
            _ => None,
        }
    }

    /// The one that a document names in a comment at its top, as other editors
    /// read it too: `% !TeX program = xelatex`.
    pub fn named_in(source: &str) -> Option<Self> {
        let comments = source.lines().take(20).filter_map(|line| line.trim_start().strip_prefix('%'));
        comments.filter_map(|comment| comment.trim_start().split_once('=')).find_map(|(name, value)| {
            let name = name.to_lowercase();
            let name: Vec<&str> = name.split_whitespace().collect();
            let is_meant = matches!(name[..], ["!tex", "program" | "ts-program"]);
            Self::ALL.into_iter().find(|one| is_meant && value.trim().eq_ignore_ascii_case(one.program()))
        })
    }
}

/// A discovered TeX distribution.
#[derive(Clone, Debug)]
pub struct Toolchain {
    pub bin_dir: PathBuf,
    /// The folder with its trees, if it is laid out like TeX Live.
    root: Option<PathBuf>,
    /// Or what is missing for it.
    pub latexmk: Result<Latexmk, &'static str>,
}

impl Toolchain {
    /// The first directory that holds `pdflatex` wins.
    pub fn discover() -> Option<Self> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        candidates.extend(std::env::var_os(BIN_VARIABLE).map(PathBuf::from));
        if let Some(path) = std::env::var_os("PATH") {
            candidates.extend(std::env::split_paths(&path));
        }
        candidates.extend(well_known_bin_dirs());
        candidates.into_iter().find_map(|dir| Self::in_dir(&dir))
    }

    pub fn in_dir(bin_dir: &Path) -> Option<Self> {
        if !bin_dir.is_absolute() || find_program(bin_dir, "pdflatex").is_none() {
            return None;
        }
        // latexmk cannot start a program from a folder with other letters.
        let plain = Some(bin_dir).filter(|dir| !dir.to_string_lossy().is_ascii()).and_then(os::short_name);
        let bin_dir = plain.unwrap_or_else(|| bin_dir.to_path_buf());
        let above = bin_dir.ancestors().skip(1).take(4);
        let root = above.filter(|above| above.join("texmf-dist").is_dir()).map(Path::to_path_buf).next();
        Some(Self { latexmk: Latexmk::find(&bin_dir), bin_dir, root })
    }

    /// The whole path of a program of the distribution, if it has it.
    pub fn program(&self, name: &str) -> Option<PathBuf> {
        find_program(&self.bin_dir, name)
    }

    /// Whether a file is part of a TeX distribution. Its trees have names that
    /// authors do not give to their folders. A tree of someone's own is called
    /// `texmf`, or `texmf-local` beside the others, and what is in it is not
    /// found elsewhere.
    pub fn owns(&self, path: &Path) -> bool {
        let names = path.components().map(|part| part.as_os_str().to_string_lossy().to_lowercase());
        let names: Vec<String> = names.collect();
        let is_theirs = |name: &String| {
            name.starts_with("texmf-")
                || name == "texmf" && path.starts_with("/usr")
                || name.starts_with(".texlive")
                || matches!(name.as_str(), "miktex" | "texlive" | "tinytex")
        };
        let is_local = names.iter().any(|name| name == "texmf-local");
        let is_below = |folder: &PathBuf| crate::project::is_within(folder, path);
        is_below(&self.bin_dir) || !is_local && (self.root.iter().any(is_below) || names.iter().any(is_theirs))
    }
}

fn find_program(bin_dir: &Path, name: &str) -> Option<PathBuf> {
    let program = bin_dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    program.is_file().then_some(program)
}

fn well_known_bin_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(windows) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("TinyTeX").join("bin").join("windows"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(&local).join("Programs").join("MiKTeX").join("miktex").join("bin").join("x64"));
        }
        dirs.push(PathBuf::from(r"C:\Program Files\MiKTeX\miktex\bin\x64"));
        for year in (2020..=2030).rev() {
            dirs.push(PathBuf::from(format!(r"C:\texlive\{year}\bin\windows")));
            dirs.push(PathBuf::from(format!(r"C:\texlive\{year}\bin\win64")));
        }
    } else {
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            dirs.push(home.join(".TinyTeX").join("bin").join("x86_64-linux"));
            dirs.push(home.join("Library").join("TinyTeX").join("bin").join("universal-darwin"));
        }
        dirs.push(PathBuf::from("/Library/TeX/texbin"));
        dirs.push(PathBuf::from("/usr/bin"));
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_can_name_its_compiler() {
        let named = |text: &str| Compiler::named_in(text);
        assert_eq!(named("% !TeX program = xelatex\n\\documentclass{article}"), Some(Compiler::XeLatex));
        assert_eq!(named("\n%!TEX TS-program=LuaLaTeX\n"), Some(Compiler::LuaLatex));
        for other in
            ["\\documentclass{article}", "% !TeX root = xelatex", "% !TeX program = latexmk -xelatex", "xelatex"]
        {
            assert_eq!(named(other), None, "{other}");
        }
        assert_eq!(named(&format!("{}% !TeX program = xelatex", "\n".repeat(20))), None);
    }

    #[test]
    fn a_tree_of_ones_own_is_no_part_of_the_distribution() {
        let bin_dir = if cfg!(windows) { r"C:\TeX\bin\windows" } else { "/opt/tex/bin/x86_64-linux" };
        let root = Path::new(bin_dir).ancestors().nth(2).map(Path::to_path_buf);
        let toolchain = Toolchain { bin_dir: bin_dir.into(), root, latexmk: Err("latexmk") };
        let owns = |path: &str| toolchain.owns(Path::new(path));
        for own in [
            "C:/Users/ada/texmf/tex/latex/mine.sty",
            "/home/ada/texmf/tex/mine.sty",
            "C:/Papers/texts/a.tex",
            "C:/Users/ada/AppData/Roaming/TinyTeX/texmf-local/tex/mine.sty",
        ] {
            assert!(!owns(own), "{own}");
        }
        for theirs in [
            "C:/TeX/texmf-dist/tex/latex/base/article.cls",
            "C:/Users/ada/AppData/Roaming/TinyTeX/texmf-var/fonts/map.map",
            "C:/Program Files/MiKTeX/tex/latex/base/article.cls",
            "/home/ada/.texlive2026/texmf-var/web2c/pdftex.fmt",
        ] {
            assert!(owns(theirs), "{theirs}");
        }
        assert!(owns(&format!("{bin_dir}/pdflatex.exe")));
        // Whatever the folder is called that it was put into.
        let root = toolchain.root.clone().unwrap();
        assert!(toolchain.owns(&root.join("texmf.cnf")));
        assert!(!toolchain.owns(&root.join("texmf-local").join("mine.sty")));
        assert!(owns("/usr/share/texmf/tex/latex/base/article.cls"));
    }

    #[cfg(windows)]
    #[test]
    fn a_distribution_in_a_folder_with_other_letters_has_a_plain_name() {
        let root = tempfile::tempdir().unwrap();
        let bin_dir = root.path().join("Tëχ Live").join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(bin_dir.join("pdflatex.exe"), "").unwrap();
        let toolchain = Toolchain::in_dir(&bin_dir).unwrap();
        // Not every volume keeps short names. Then there is only the long one.
        match os::short_name(&bin_dir) {
            Some(short) => assert_eq!(toolchain.bin_dir, short),
            None => assert_eq!(toolchain.bin_dir, bin_dir),
        }
        let program = toolchain.program("pdflatex").unwrap();
        assert_eq!(
            std::fs::canonicalize(program).unwrap(),
            std::fs::canonicalize(bin_dir.join("pdflatex.exe")).unwrap()
        );
    }

    #[test]
    fn a_package_can_ask_for_a_compiler() {
        let wanted = Compiler::wanted_by;
        assert_eq!(
            wanted("Package fontspec Error: The fontspec package requires either XeTeX or"),
            Some(Compiler::XeLatex)
        );
        assert_eq!(
            wanted("Package luacode Error: LuaTeX is required for this package. Aborting."),
            Some(Compiler::LuaLatex)
        );
        assert_eq!(wanted("Undefined control sequence \\XeTeX"), None);
        assert_eq!(wanted("Missing $ inserted"), None);
    }
}
