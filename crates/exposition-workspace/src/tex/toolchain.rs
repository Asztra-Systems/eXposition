//! TeX toolchain discovery.
//!
//! Discovery is read-only: a configured bin directory, then `PATH`, then the
//! well-known install locations of TinyTeX, TeX Live and MiKTeX. Nothing is
//! ever installed.

use std::path::{Path, PathBuf};

/// Names the bin directory to use, ahead of everything else.
pub const BIN_VARIABLE: &str = "EXPOSITION_TEX_BIN";

/// Shown when no toolchain is found.
pub const GUIDANCE: &str = "No LaTeX toolchain was found. Install TeX Live, MiKTeX or TinyTeX so that pdflatex is on PATH, \
                            or set EXPOSITION_TEX_BIN to its bin directory. Then start eXposition again.";

/// A discovered TeX distribution.
#[derive(Clone, Debug)]
pub struct Toolchain {
    pub bin_dir: PathBuf,
    pub pdflatex: PathBuf,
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
        let pdflatex = bin_dir.join(if cfg!(windows) { "pdflatex.exe" } else { "pdflatex" });
        (bin_dir.is_absolute() && pdflatex.is_file()).then(|| Self { bin_dir: bin_dir.to_path_buf(), pdflatex })
    }

    /// Whether a file is part of a TeX distribution. Its trees have names that
    /// authors do not give to their folders.
    pub fn owns(&self, path: &Path) -> bool {
        path.starts_with(&self.bin_dir)
            || path.components().any(|part| {
                let name = part.as_os_str().to_string_lossy().to_lowercase();
                name.starts_with("texmf")
                    || name.starts_with(".texlive")
                    || matches!(name.as_str(), "miktex" | "texlive" | "tinytex")
            })
    }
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
