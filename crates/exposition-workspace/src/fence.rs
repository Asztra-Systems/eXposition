//! Builds for tests stay in a folder of their own, whatever is asked of them.
//!
//! With the feature `disposable`, which an automated window and all tests have,
//! everything that makes, writes, moves or deletes a file for the researcher asks
//! the fence of `xvc-base` first. Such a build knows neither the researcher's own
//! folder for documents nor the Recycle Bin of Windows, and gives nothing to other
//! programs. What it uses instead is in its folder. An ordinary build has no fence.

use std::io;
use std::path::{Path, PathBuf};

use xvc_base::fence::root;
pub use xvc_base::fence::{IS_ON, check};

/// Names the folder. Without it, tests have the one for temporary files, and
/// neither an automated window nor its Lemma starts.
const ROOT_VARIABLE: &str = "EXPOSITION_TEST_ROOT";

/// Both programs call this before anything else, and end with what it says if it
/// fails.
pub fn start() -> Result<(), String> {
    xvc_base::fence::start(ROOT_VARIABLE, "exposition-recycled")
}

/// Where disposable copies are made.
pub fn temporary() -> PathBuf {
    if IS_ON { root().unwrap_or_else(|_| std::env::temp_dir()) } else { std::env::temp_dir() }
}

/// Where the stand-ins are. Tests without a root of their own share a folder.
fn stand_ins() -> io::Result<PathBuf> {
    let is_named = std::env::var_os(ROOT_VARIABLE).is_some_and(|root| !root.is_empty());
    Ok(if is_named { root()? } else { root()?.join("exposition-tests") })
}

/// What stands in for the folder for documents.
pub(crate) fn documents() -> Option<PathBuf> {
    let folder = stand_ins().ok()?.join("Documents");
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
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

#[cfg(test)]
mod tests {
    use super::*;

    // The tests would use the folders and the Recycle Bin of whoever runs them.
    const _: () = assert!(IS_ON, "tests need xvc-base with its feature `disposable`");

    #[test]
    fn nothing_that_belongs_to_the_researcher_is_touched() {
        // This only asks, so nothing is changed even if it fails.
        for own in ["USERPROFILE", "LOCALAPPDATA", "HOME"] {
            if let Some(own) = std::env::var_os(own) {
                assert!(check(Path::new(&own)).is_err() && check(&Path::new(&own).join("Documents/x")).is_err());
            }
        }
        assert!(crate::os::documents().is_some_and(|folder| check(&folder).is_ok()));
    }
}
