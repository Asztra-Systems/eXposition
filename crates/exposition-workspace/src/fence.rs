//! Builds for tests stay in a folder of their own, whatever is asked of them.
//!
//! With the feature `disposable`, which an automated window and all tests have,
//! everything that makes, writes, moves or deletes a file for the researcher asks
//! the fence of `xvc-base` first. Such a build knows neither the researcher's own
//! folder for documents nor the Recycle Bin of Windows, and gives nothing to other
//! programs. What it uses instead is in its folder. An ordinary build has no fence.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use xvc_base::fence::root;
pub use xvc_base::fence::{IS_ON, check};

/// Names the folder of a program. Without it, neither an automated window nor its
/// Lemma starts. Tests have the folder for temporary files, whatever it says.
const ROOT_VARIABLE: &str = "EXPOSITION_TEST_ROOT";

/// This is a program that was told its folder, and not a test.
static HAS_OWN_ROOT: AtomicBool = AtomicBool::new(false);

/// Both programs call this before anything else, and end with what it says if it
/// fails.
pub fn start() -> Result<(), String> {
    xvc_base::fence::start(ROOT_VARIABLE, "exposition-recycled")?;
    HAS_OWN_ROOT.store(IS_ON, Relaxed);
    Ok(())
}

/// Where disposable copies are made.
pub fn temporary() -> PathBuf {
    if IS_ON { root().unwrap_or_else(|_| std::env::temp_dir()) } else { std::env::temp_dir() }
}

/// Where the stand-ins are. Tests have no root of their own and share a folder.
fn stand_ins() -> io::Result<PathBuf> {
    Ok(if HAS_OWN_ROOT.load(Relaxed) { root()? } else { root()?.join("exposition-tests") })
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
    use crate::arrange::{Project, new_paper};
    use crate::files::{self, ContentHash};
    use crate::project::Kind;
    use crate::state::State;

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

    #[test]
    fn everything_that_changes_a_file_asks_first() {
        // Tests may write to all of the folder for temporary files, and even this
        // program can be in there. So it runs this test again with a smaller fence, and
        // then there is a place outside that is thrown away as well.
        const SMALLER: &str = "EXPOSITION_SMALLER_FENCE";
        if std::env::var_os(SMALLER).is_none() {
            let folder = tempfile::tempdir().unwrap();
            let [inside, outside] = ["inside", "outside"].map(|name| folder.path().join(name));
            std::fs::create_dir(&inside).and_then(|()| std::fs::create_dir(outside)).unwrap();
            let mut again = std::process::Command::new(std::env::current_exe().unwrap());
            again.args(["--exact", "fence::tests::everything_that_changes_a_file_asks_first"]);
            let said = again.env(SMALLER, "1").env(ROOT_VARIABLE, inside).output().unwrap().stdout;
            let said = String::from_utf8(said).unwrap();
            return assert!(said.contains("1 passed"), "{said}");
        }
        // Only a program is told its folder. Other tests never start one here, so they
        // stay where they are although the variable is there.
        assert_eq!(documents(), Some(root().unwrap().join("exposition-tests").join("Documents")));
        start().unwrap();
        let root = root().unwrap();
        // Whoever automates a window looks for these.
        assert_eq!(documents(), Some(root.join("Documents")));
        assert_eq!(xvc_base::fence::bin(&root).unwrap(), root.join("exposition-recycled"));
        let folder = &root.with_file_name("outside");
        let (path, new, theirs) = (folder.join("theirs.tex"), folder.join("new.tex"), ContentHash::of(b"theirs"));
        std::fs::write(&path, "theirs").unwrap();
        for text in ["theirs", "mine"] {
            assert!(files::save(&path, text, false, theirs).is_err(), "{text}");
        }
        assert!(files::create(&new, b"mine").is_err());
        assert!(crate::export::save(&path, b"mine").is_err() && crate::export::save(&new, b"mine").is_err());
        assert!(State::open(&folder.join("state")).is_err());
        let project = Project { root: folder };
        assert!(project.new_file(folder, "new.tex").is_err() && project.new_folder(folder, "new").is_err());
        assert!(project.relocate(&path, folder, "new.tex").is_err() && project.recycle(&path).is_err());
        assert!(new_paper(folder, "new", Kind::Tex).is_err());
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
    }
}
