//! Builds for tests stay in a folder of their own, whatever is asked of them.
//!
//! With the feature `disposable`, which an automated window and the tests of the
//! desktop have, everything that makes, writes, moves or deletes a file for the
//! researcher asks here first. Such a build knows neither the researcher's own
//! folder for documents nor the Recycle Bin of Windows. An ordinary build has
//! no fence.

use std::io;
use std::path::{Path, PathBuf};

use crate::project::is_within;

/// Names the folder. Without it, tests have the one for temporary files, and an
/// automated window does not start.
pub const ROOT_VARIABLE: &str = "EXPOSITION_TEST_ROOT";

pub const IS_ON: bool = cfg!(any(test, feature = "disposable"));

pub fn named_root() -> Option<PathBuf> {
    std::env::var_os(ROOT_VARIABLE).filter(|root| !root.is_empty()).map(PathBuf::from)
}

fn root() -> io::Result<PathBuf> {
    std::fs::canonicalize(named_root().unwrap_or_else(std::env::temp_dir))
}

/// An error if a build for tests must not touch this. Links are followed, so
/// none leads out.
pub fn check(path: &Path) -> io::Result<()> {
    if IS_ON { check_in(&root()?, path) } else { Ok(()) }
}

fn check_in(root: &Path, path: &Path) -> io::Result<()> {
    let whole = std::path::absolute(path)?;
    // What is not there yet is where the folder is that will hold it.
    let real = whole.ancestors().find_map(|part| std::fs::canonicalize(part).ok());
    if real.is_some_and(|real| is_within(root, &real)) {
        return Ok(());
    }
    let reason = format!("this build is for tests and leaves {} alone", path.display());
    Err(io::Error::new(io::ErrorKind::PermissionDenied, reason))
}

/// Where disposable copies are made.
pub fn temporary() -> PathBuf {
    if IS_ON { root().unwrap_or_else(|_| std::env::temp_dir()) } else { std::env::temp_dir() }
}

/// Where the stand-ins are. Tests without a root of their own share a folder.
fn stand_ins() -> io::Result<PathBuf> {
    Ok(if named_root().is_some() { root()? } else { root()?.join("exposition-tests") })
}

/// What stands in for the folder for documents.
pub(crate) fn documents() -> Option<PathBuf> {
    let folder = stand_ins().ok()?.join("Documents");
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// What stands in for the Recycle Bin. A file `refuses` in it makes it one that
/// takes nothing.
pub fn bin() -> io::Result<PathBuf> {
    Ok(stand_ins()?.join("exposition-recycled"))
}

/// Where it is written down what other programs would have been given.
pub fn opened_elsewhere() -> io::Result<PathBuf> {
    Ok(stand_ins()?.join("exposition-opened.txt"))
}

pub(crate) fn open_elsewhere(path: &Path) -> io::Result<()> {
    use std::io::Write;
    let mut list = std::fs::File::options().create(true).append(true).open(opened_elsewhere()?)?;
    writeln!(list, "{}", path.display())
}

pub(crate) fn recycle(path: &Path) -> Result<(), crate::os::Kept> {
    use crate::os::Kept;
    let bin = bin().map_err(Kept::Io)?;
    if bin.join("refuses").exists() {
        return Err(Kept::NoBin);
    }
    let place = bin.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&place).map_err(Kept::Io)?;
    let kept = crate::os::move_without_replacing(path, &place.join(path.file_name().unwrap_or_default()));
    kept.map_err(|error| match error.raw_os_error() {
        Some(5 | 32 | 33) => Kept::InUse,
        _ => Kept::Io(error),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_outside_the_folder_of_the_test_is_touched() {
        let folder = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(folder.path()).unwrap().join("root");
        std::fs::create_dir_all(root.join("a")).unwrap();
        for inside in ["", "a", "a/new.tex", "new/folder/new.tex"] {
            assert!(check_in(&root, &root.join(inside)).is_ok(), "{inside}");
        }
        for outside in ["..", "../root-2", "a/../../x.tex"] {
            assert!(check_in(&root, &root.join(outside)).is_err(), "{outside}");
        }
        // Whatever the test itself may use, this is not it.
        for own in ["USERPROFILE", "LOCALAPPDATA", "HOME"] {
            if let Some(own) = std::env::var_os(own) {
                assert!(check(Path::new(&own)).is_err() && check(&Path::new(&own).join("Documents/x")).is_err());
            }
        }
        assert!(crate::os::documents().is_some_and(|folder| check(&folder).is_ok()));
        #[cfg(windows)]
        {
            let link = root.join("a/link");
            std::os::windows::fs::symlink_dir(folder.path(), &link).ok();
            if link.exists() {
                assert!(check_in(&root, &link.join("x.tex")).is_err());
            }
        }
    }
}
