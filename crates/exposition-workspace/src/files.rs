//! Reading and safely replacing text files.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
/// On Windows another process that has the file open for a moment (the
/// typesetter, an indexer, a virus scanner) makes reads and moves fail.
pub(crate) use xvc_base::patiently as retry;
use xvc_base::{Expected, WriteError, create_file, replace_file};

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Identity of a file's bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// Of all that can still be read from it.
    pub fn of_all(from: &mut dyn Read) -> io::Result<Self> {
        let mut digest = Sha256::new();
        io::copy(from, &mut digest)?;
        Ok(Self(digest.finalize().into()))
    }
}

impl std::fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02x}{:02x}{:02x}{:02x}", self.0[0], self.0[1], self.0[2], self.0[3])
    }
}

impl From<[u8; 32]> for ContentHash {
    fn from(hash: [u8; 32]) -> Self {
        Self(hash)
    }
}

/// All of it, in hexadecimal. This is how it is written down.
impl std::fmt::Display for ContentHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl From<ContentHash> for String {
    fn from(hash: ContentHash) -> Self {
        hash.to_string()
    }
}

impl TryFrom<String> for ContentHash {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let mut hash = [0; 32];
        if text.len() != 64 || !text.is_ascii() {
            return Err("not a content hash");
        }
        for (byte, digits) in hash.iter_mut().zip(text.as_bytes().chunks(2)) {
            let digits = std::str::from_utf8(digits).map_err(|_| "not a content hash")?;
            *byte = u8::from_str_radix(digits, 16).map_err(|_| "not a content hash")?;
        }
        Ok(Self(hash))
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
    decode(bytes).ok_or_else(|| FileError::NotUtf8(path.to_path_buf()))
}

/// The text of a file with these bytes, if it is text.
pub fn decode(bytes: Vec<u8>) -> Option<LoadedFile> {
    let hash = ContentHash::of(&bytes);
    let bom = bytes.starts_with(BOM);
    let body = if bom { bytes[BOM.len()..].to_vec() } else { bytes };
    Some(LoadedFile { text: String::from_utf8(body).ok()?, bom, hash })
}

/// Replace the contents of `path`, provided they still are the `expected`
/// ones. A reader sees the old file or the new one, never part of one, and
/// whoever writes it at the last moment keeps what they wrote.
pub fn save(path: &Path, text: &str, bom: bool, expected: ContentHash) -> Result<ContentHash, FileError> {
    replace(path, &encode(text, bom), expected)
}

/// The same for contents that need not be text.
pub fn replace(path: &Path, bytes: &[u8], expected: ContentHash) -> Result<ContentHash, FileError> {
    // For contents that are there already, nothing else would ask.
    crate::fence::check(path).map_err(io_error(path))?;
    let is_expected = |file: &mut dyn Read| Ok(ContentHash::of_all(file)? == expected);
    let hash = ContentHash::of(bytes);
    if hash == expected {
        let is_same = retry(|| is_expected(&mut File::open(path)?)).map_err(io_error(path))?;
        return if is_same { Ok(hash) } else { Err(FileError::ChangedOnDisk(path.to_path_buf())) };
    }
    let replaced = replace_file(path, [bytes].into_iter(), Expected::Version(&is_expected));
    replaced.map_err(|error| match error {
        WriteError::Changed => FileError::ChangedOnDisk(path.to_path_buf()),
        error => io_error(path)(as_io(error)),
    })?;
    crate::rehearsal::trace("write", &format!("{hash:?}"));
    Ok(hash)
}

/// The same with the kind of error that others ask for.
pub(crate) fn as_io(error: WriteError) -> io::Error {
    match error {
        WriteError::Io(error) => error,
        WriteError::Missing => io::Error::new(io::ErrorKind::NotFound, error),
        WriteError::ReadOnly => io::Error::new(io::ErrorKind::PermissionDenied, error),
        WriteError::Changed => io::Error::other(error),
    }
}

/// Write a file where there is none. One that comes there at the last moment is
/// not replaced.
pub fn create(path: &Path, bytes: &[u8]) -> Result<ContentHash, FileError> {
    create_file(path, [bytes].into_iter()).map_err(io_error(path))?;
    let hash = ContentHash::of(bytes);
    crate::rehearsal::trace("write", &format!("{hash:?} new"));
    Ok(hash)
}

/// The bytes a text is saved as.
pub fn encode(text: &str, bom: bool) -> Vec<u8> {
    let mark = if bom { BOM } else { &[] };
    [mark, text.as_bytes()].concat()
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
    /// Something else took the place of what was saved.
    is_replaced: bool,
}

impl SaveTracker {
    pub fn edited(&mut self, revision: u64) {
        self.current = self.current.max(revision);
    }

    /// This revision is on disk by another way than the save that may be running.
    pub fn settled(&mut self, revision: u64) {
        self.saved = self.saved.max(revision);
        self.is_replaced = false;
    }

    /// The text is to be written once more, although nobody edited it.
    pub fn replaced(&mut self) {
        self.is_replaced = true;
    }

    pub fn is_saved(&self) -> bool {
        self.saved == self.current && !self.is_replaced
    }

    /// Whether all is on disk and nothing is being written.
    pub fn is_at_rest(&self) -> bool {
        self.is_saved() && self.writing.is_none()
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
            self.settled(revision);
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

    #[cfg(windows)]
    #[test]
    fn a_save_waits_for_a_reader_and_keeps_what_else_the_file_has() {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const HIDDEN: u32 = 2;
        const NOBODY_MAY_REPLACE_IT: u32 = 3;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paper.tex");
        drop(File::options().write(true).create_new(true).attributes(HIDDEN).open(&path).unwrap());
        fs::write(dir.path().join("paper.tex:note"), "stays").unwrap();
        let held = File::options().read(true).share_mode(NOBODY_MAY_REPLACE_IT).open(&path).unwrap();
        let reader = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(held);
        });
        save(&path, "mine", false, ContentHash::of(b"")).unwrap();
        reader.join().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert_ne!(fs::metadata(&path).unwrap().file_attributes() & HIDDEN, 0);
        assert_eq!(fs::read_to_string(dir.path().join("paper.tex:note")).unwrap(), "stays");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_save_of_the_same_text_writes_nothing_and_still_looks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paper.tex");
        fs::write(&path, "mine").unwrap();
        let (hash, written) = (ContentHash::of(b"mine"), || fs::metadata(&path).unwrap().modified().unwrap());
        let before = written();
        assert_eq!(save(&path, "mine", false, hash).unwrap(), hash);
        assert_eq!(written(), before);
        fs::write(&path, "theirs").unwrap();
        assert!(matches!(save(&path, "mine", false, hash), Err(FileError::ChangedOnDisk(_))));
        fs::remove_file(&path).unwrap();
        for text in ["mine", "mine, edited"] {
            let Err(FileError::Io { source, .. }) = save(&path, text, false, hash) else { panic!("it is gone") };
            assert_eq!(source.kind(), io::ErrorKind::NotFound);
        }
        assert!(!path.exists());
        create(&path, b"new").unwrap();
        let Err(FileError::Io { source, .. }) = create(&path, b"newer") else { panic!("it is there") };
        assert_eq!((source.kind(), fs::read_to_string(&path).unwrap().as_str()), (io::ErrorKind::AlreadyExists, "new"));
    }

    #[test]
    fn what_was_replaced_is_written_again_without_an_edit() {
        let mut saves = SaveTracker::default();
        saves.replaced();
        assert!(!saves.is_saved());
        assert_eq!(saves.begin(), Some(0));
        saves.settled(0);
        assert!(saves.is_saved() && !saves.is_at_rest(), "one still runs");
        assert!(!saves.finished(0, true));
        assert!(saves.is_at_rest());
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
