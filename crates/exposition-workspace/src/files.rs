//! Reading and safely replacing text files.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Identity of a file's bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }
}

impl std::fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02x}{:02x}{:02x}{:02x}", self.0[0], self.0[1], self.0[2], self.0[3])
    }
}

/// A text file as read from disk. The text keeps its line endings; a byte
/// order mark is taken off and put back when saving.
#[derive(Clone, Debug)]
pub struct LoadedFile {
    pub text: String,
    pub bom: bool,
    pub hash: ContentHash,
}

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("{} is not UTF-8 text", .0.display())]
    NotUtf8(PathBuf),
    /// Something else wrote the file since it was read or last saved.
    #[error("{} changed on disk", .0.display())]
    ChangedOnDisk(PathBuf),
    #[error("{}: {source}", .path.display())]
    Io { path: PathBuf, source: io::Error },
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> FileError {
    let path = path.to_path_buf();
    move |source| FileError::Io { path, source }
}

pub fn load(path: &Path) -> Result<LoadedFile, FileError> {
    let bytes = fs::read(path).map_err(io_error(path))?;
    let hash = ContentHash::of(&bytes);
    let bom = bytes.starts_with(BOM);
    let body = if bom { bytes[BOM.len()..].to_vec() } else { bytes };
    let text = String::from_utf8(body).map_err(|_| FileError::NotUtf8(path.to_path_buf()))?;
    Ok(LoadedFile { text, bom, hash })
}

/// Replace the contents of `path`, provided they still are the `expected`
/// ones. The new contents are written beside the file and renamed over it, so
/// a reader sees the old file or the new one, never part of one.
pub fn save(path: &Path, text: &str, bom: bool, expected: ContentHash) -> Result<ContentHash, FileError> {
    let mut bytes = Vec::with_capacity(text.len() + BOM.len());
    if bom {
        bytes.extend_from_slice(BOM);
    }
    bytes.extend_from_slice(text.as_bytes());

    let on_disk = ContentHash::of(&retry(|| fs::read(path)).map_err(io_error(path))?);
    if on_disk != expected {
        return Err(FileError::ChangedOnDisk(path.to_path_buf()));
    }
    let hash = ContentHash::of(&bytes);
    if hash == on_disk {
        return Ok(hash);
    }

    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temporary = path.with_file_name(format!(".{name}.{}.saving", std::process::id()));
    let written = write_new(&temporary, &bytes).and_then(|()| retry(|| fs::rename(&temporary, path)));
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(io_error(path)(error));
    }
    Ok(hash)
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// On Windows another process that has the file open for a moment (the
/// typesetter, an indexer, a virus scanner) makes reads and renames fail.
fn retry<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut wait = Duration::from_millis(5);
    loop {
        match operation() {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied || error.raw_os_error() == Some(32) => {
                if wait > Duration::from_millis(400) {
                    return Err(error);
                }
                std::thread::sleep(wait);
                wait *= 2;
            }
            other => return other,
        }
    }
}

/// Which revision of a document is on disk, and which save is under way.
///
/// One save runs at a time. A save that finishes late only ever vouches for
/// the revision it wrote, so edits made meanwhile stay pending.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveTracker {
    current: u64,
    saved: u64,
    writing: Option<u64>,
}

impl SaveTracker {
    pub fn edited(&mut self, revision: u64) {
        self.current = self.current.max(revision);
    }

    pub fn is_saved(&self) -> bool {
        self.saved == self.current
    }

    pub fn saved_revision(&self) -> u64 {
        self.saved
    }

    /// The revision to write now, unless a save is running or nothing changed.
    pub fn begin(&mut self) -> Option<u64> {
        if self.writing.is_some() || self.is_saved() {
            return None;
        }
        self.writing = Some(self.current);
        self.writing
    }

    /// Record the end of the running save. True when it succeeded and newer
    /// edits are waiting to be written.
    pub fn finished(&mut self, revision: u64, succeeded: bool) -> bool {
        self.writing = None;
        if succeeded {
            self.saved = self.saved.max(revision);
        }
        succeeded && !self.is_saved()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_keeps_bytes_line_endings_and_the_byte_order_mark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paper.tex");
        fs::write(&path, b"\xEF\xBB\xBFcaf\xC3\xA9\r\nend\r\n").unwrap();
        let file = load(&path).unwrap();
        assert_eq!((file.text.as_str(), file.bom), ("café\r\nend\r\n", true));
        let hash = save(&path, "café∎\r\nend\r\n", file.bom, file.hash).unwrap();
        assert_eq!(fs::read(&path).unwrap(), "\u{FEFF}café∎\r\nend\r\n".as_bytes());
        assert_eq!(load(&path).unwrap().hash, hash);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "no temporary file stays behind");
    }

    #[test]
    fn a_file_changed_by_something_else_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paper.tex");
        fs::write(&path, "mine").unwrap();
        let file = load(&path).unwrap();
        fs::write(&path, "theirs").unwrap();
        assert!(matches!(save(&path, "mine, edited", false, file.hash), Err(FileError::ChangedOnDisk(_))));
        assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
    }

    #[test]
    fn a_late_save_leaves_newer_edits_pending() {
        let mut saves = SaveTracker::default();
        assert_eq!(saves.begin(), None);
        saves.edited(1);
        saves.edited(2);
        assert_eq!(saves.begin(), Some(2));
        saves.edited(3);
        assert_eq!(saves.begin(), None, "one save at a time");
        assert!(saves.finished(2, true), "revision 3 still has to be written");
        assert!(!saves.is_saved());
        assert_eq!((saves.saved_revision(), saves.begin()), (2, Some(3)));
        assert!(!saves.finished(3, false), "a failed save is not retried at once");
        assert!(!saves.is_saved());
        assert_eq!(saves.begin(), Some(3));
        assert!(!saves.finished(3, true));
        assert!(saves.is_saved());
    }
}
