//! Copies of what was attached to a question and is in no file of the researcher, or must
//! stay as it was: a text that was pasted, a picture, the unsaved text of a document.
//!
//! They are in the folder of this application, never in a project. Each has a folder that is
//! named by its bytes, so the same thing is there once and never changes.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::papers::Given;
use crate::fence;
use crate::files::ContentHash;
use crate::state::State;

/// The folder of all of them.
fn folder(state: &State) -> PathBuf {
    state.folder().join("attached")
}

/// A name that Windows takes for a file, as close to this one as it can be.
pub fn plain_name(name: &str) -> String {
    let is_bad = |one: char| one.is_control() || "<>:\"/\\|?*".contains(one);
    let name: String = name.chars().map(|one| if is_bad(one) { '_' } else { one }).collect();
    let name = name.trim().trim_end_matches('.').trim();
    let (stem, ending) = name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).unwrap_or((name, ""));
    const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "com", "lpt"];
    let lower = stem.to_lowercase();
    let is_device = DEVICES.iter().any(|one| lower.strip_prefix(one).is_some_and(|rest| rest.len() <= 1));
    let mut stem: String = stem.chars().take(120).collect();
    if stem.is_empty() || is_device {
        stem.push('_');
    }
    let ending: String = ending.chars().take(16).collect();
    if ending.is_empty() { stem } else { format!("{stem}.{ending}") }
}

/// Keep a copy of this, or find the one that is there.
pub fn keep(state: &State, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let hash = ContentHash::of(bytes).to_string();
    let folder = folder(state).join(&hash[..24]);
    let path = folder.join(plain_name(name));
    fence::check(&path)?;
    if fs::read(&path).is_ok_and(|there| there == bytes) {
        return Ok(path);
    }
    fs::create_dir_all(&folder)?;
    let half = folder.join(format!(".{}.half", std::process::id()));
    fs::write(&half, bytes)?;
    fs::rename(&half, &path)?;
    Ok(path)
}

/// Whether this is one of these copies.
pub fn is_copy(state: &State, path: &Path) -> bool {
    path.starts_with(folder(state))
}

/// Remove the copies that nobody has named for a day: no question, and nothing that is
/// `needed` by what is being written.
pub fn sweep(state: &State, needed: &HashSet<PathBuf>) {
    const WHILE: Duration = Duration::from_secs(24 * 3600);
    let Ok(given) = state.all_given() else { return };
    let given: HashSet<PathBuf> = given.into_iter().map(|one: Given| one.path).collect();
    for entry in fs::read_dir(folder(state)).into_iter().flatten().flatten() {
        let folder = entry.path();
        let is_old = entry
            .metadata()
            .and_then(|data| data.modified())
            .is_ok_and(|written| SystemTime::now().duration_since(written).is_ok_and(|since| since > WHILE));
        let is_in = |all: &HashSet<PathBuf>| all.iter().any(|path| path.parent() == Some(&folder));
        if is_old && !is_in(&given) && !is_in(needed) && fence::check(&folder).is_ok() {
            _ = fs::remove_dir_all(folder);
        }
    }
}

/// The picture that was copied last, as a PNG. `None` if there is none.
#[cfg(windows)]
pub fn copied_picture() -> Option<Vec<u8>> {
    use clipboard_win::{Clipboard, raw};
    let (mut bytes, mut is_png) = (Vec::new(), false);
    {
        let _open = Clipboard::new_attempts(5).ok()?;
        if let Some(png) = raw::register_format("PNG") {
            is_png = raw::is_format_avail(png.get()) && raw::get_vec(png.get(), &mut bytes).is_ok();
        }
        if !is_png {
            bytes.clear();
            raw::get_bitmap(&mut bytes).ok()?;
        }
    }
    let format = if is_png { image::ImageFormat::Png } else { image::ImageFormat::Bmp };
    let picture = image::load_from_memory_with_format(&bytes, format).ok()?;
    if is_png {
        return Some(bytes);
    }
    let mut png = io::Cursor::new(Vec::new());
    picture.to_rgb8().write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

#[cfg(not(windows))]
pub fn copied_picture() -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_there_once_and_stays_as_it_was() {
        let desk = tempfile::tempdir().unwrap();
        let state = State::open(desk.path()).unwrap();
        let text = "Satz: ∀ε>0 ∃δ>0\r\n\tx ≤ y  \r\n";
        let path = keep(&state, "Pasted text.txt", text.as_bytes()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), text.as_bytes());
        assert_eq!(keep(&state, "Pasted text.txt", text.as_bytes()).unwrap(), path);
        let other = keep(&state, "Pasted text.txt", b"another").unwrap();
        assert_ne!(other, path);
        assert!(is_copy(&state, &path) && !is_copy(&state, desk.path()));
        // What is new stays, whoever needs it.
        sweep(&state, &HashSet::new());
        assert!(path.is_file() && other.is_file());
    }

    #[test]
    fn a_name_is_one_that_windows_takes() {
        for (name, plain) in [
            ("Pasted text.txt", "Pasted text.txt"),
            ("a/b\\c:d?.tex", "a_b_c_d_.tex"),
            ("con.txt", "con_.txt"),
            ("  ", "_"),
            ("Übung.pdf", "Übung.pdf"),
            ("x. ", "x"),
        ] {
            assert_eq!(plain_name(name), plain);
        }
    }
}
