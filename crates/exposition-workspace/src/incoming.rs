//! Copying files and folders into a project, from anywhere, and finding the names that
//! something gets in another folder of it.
//!
//! Nothing here replaces anything or takes a source away. A name that is taken stays with what
//! has it, also when it is taken at the last moment. All of it may block.

use std::collections::HashSet;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering::Relaxed};

use crate::arrange::Project;
use crate::fence;
use crate::project;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// Something that was not done, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub path: PathBuf,
    pub why: String,
}

impl Problem {
    pub fn new(path: &Path, why: impl Into<String>) -> Self {
        Self { path: path.to_owned(), why: why.into() }
    }
}

/// What bringing something into a folder comes to. Nothing has been done yet.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub folder: PathBuf,
    pub steps: Vec<Step>,
    /// Their names are taken in that folder.
    pub taken: Vec<PathBuf>,
    pub refused: Vec<Problem>,
    /// What Lean would run once it is in the project.
    pub runs: Vec<PathBuf>,
}

/// What was done.
#[derive(Debug, Default)]
pub struct Outcome {
    pub done: Vec<Step>,
    pub failed: Vec<Problem>,
    /// Links in a folder that was copied. A copy leaves them out.
    pub links: usize,
    pub is_stopped: bool,
}

/// How far it is, and the way to stop it.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    /// Windows looks at it while it copies.
    stop: AtomicI32,
}

impl Progress {
    pub fn stop(&self) {
        self.stop.store(1, Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Relaxed) != 0
    }
}

/// An error of the system in words that help.
fn says(error: &io::Error) -> String {
    let why = match error.raw_os_error() {
        _ if error.kind() == ErrorKind::NotFound => "It is not there any more.",
        Some(5) => "Windows denies access to it. It may be protected, or something in it may be in use.",
        Some(32 | 33) => "It is in use by another program.",
        Some(80 | 183) => "Something with this name is there already.",
        Some(39 | 112) => "There is not enough space on the disk.",
        Some(19) => "The disk is protected against writing.",
        Some(206) => "The path would be too long.",
        _ => return error.to_string(),
    };
    why.into()
}

fn is_there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Without those that are in another one, as they come along with it.
pub fn outermost(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    paths.retain(|path| seen.insert(lowered(path)));
    let all = paths.clone();
    paths.retain(|path| !all.iter().any(|other| path != other && project::is_within(other, path)));
    paths
}

/// Where something from anywhere is, with a link itself and not what it leads to.
fn locate(path: &Path) -> io::Result<PathBuf> {
    if !fs::symlink_metadata(path)?.is_symlink() {
        return fs::canonicalize(path);
    }
    let (folder, name) = (path.parent(), path.file_name());
    let folder = fs::canonicalize(folder.ok_or(ErrorKind::NotFound)?)?;
    Ok(folder.join(name.ok_or(ErrorKind::NotFound)?))
}

/// See what it takes to copy all of these into a folder of a project.
pub fn plan(sources: &[PathBuf], root: &Path, folder: &Path) -> Result<Plan, String> {
    Project { root }.check_folder(folder).map_err(|error| error.to_string())?;
    let here = fs::canonicalize(folder).map_err(|error| says(&error))?;
    let mut plan = Plan { folder: folder.to_owned(), ..Plan::default() };
    let mut found = Vec::new();
    for source in sources {
        match locate(source) {
            Ok(path) => found.push(path),
            Err(error) => plan.refused.push(Problem::new(source, says(&error))),
        }
    }
    let mut names = HashSet::new();
    for from in outermost(found) {
        let Some(name) = from.file_name() else {
            plan.refused.push(Problem::new(&from, "A whole drive cannot be brought into a folder."));
            continue;
        };
        let Ok(data) = fs::symlink_metadata(&from) else { continue };
        let to = folder.join(name);
        if data.is_symlink() {
            plan.refused.push(Problem::new(&from, "It is a link, and those are not copied."));
        } else if data.is_dir() && project::is_within(&from, &here) {
            plan.refused.push(Problem::new(&from, "A folder cannot go into itself."));
        } else if from.parent() == Some(&here) {
            // It is there already, so this is another one of it.
            plan.steps.push(Step { to: free_name(&from, folder, &mut names), from });
        } else if is_there(&to) || !names.insert(lowered(&to)) {
            plan.taken.push(from);
        } else {
            plan.steps.push(Step { from, to });
        }
    }
    let all = plan.steps.iter().map(|step| &step.from).chain(&plan.taken);
    plan.runs = all.filter(|path| may_run(path)).cloned().collect();
    Ok(plan)
}

/// Whether Lean would run something of this by itself once it is in a project: what says how
/// a project is built, and what was built already.
fn may_run(path: &Path) -> bool {
    let is_it = |name: &str| {
        let name = name.to_lowercase();
        matches!(name.as_str(), "lakefile.lean" | "lakefile.toml" | "lean-toolchain" | "lake-manifest.json" | ".lake")
    };
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    is_it(&name(path))
        || (path.is_dir() && {
            let inside = fs::read_dir(path).into_iter().flatten().flatten();
            let mut inside = inside.map(|entry| entry.path());
            inside.any(|one| is_it(&name(&one)))
        })
}

impl Plan {
    /// Bring those along too whose names are taken, under other names.
    pub fn keep_both(mut self) -> Self {
        let mut names: HashSet<_> = self.steps.iter().map(|step| lowered(&step.to)).collect();
        for from in std::mem::take(&mut self.taken) {
            let to = free_name(&from, &self.folder, &mut names);
            self.steps.push(Step { from, to });
        }
        self
    }

    pub fn skip_taken(mut self) -> Self {
        self.taken.clear();
        self
    }
}

fn lowered(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// "name copy.txt" and so on, the first one that nothing has.
pub fn free_name(from: &Path, folder: &Path, names: &mut HashSet<String>) -> PathBuf {
    let whole = from.file_name().unwrap_or_default();
    // Only the name of a file has an extension.
    let is_folder = fs::symlink_metadata(from).is_ok_and(|data| data.is_dir());
    let (stem, extension) =
        if is_folder { (whole, None) } else { (from.file_stem().unwrap_or(whole), from.extension()) };
    let numbered = |number: u32| {
        let mut name = stem.to_owned();
        name.push(if number == 1 { " copy".into() } else { format!(" copy {number}") });
        if let Some(extension) = extension {
            name.push(".");
            name.push(extension);
        }
        folder.join(name)
    };
    let is_free = |path: &PathBuf| !is_there(path) && !names.contains(&lowered(path));
    let free = (1..).map(numbered).find(is_free).expect("numbers without end");
    names.insert(lowered(&free));
    free
}

/// Do what was planned. One that fails does not keep the others from going on.
pub fn carry_out(plan: &Plan, root: &Path, progress: &Progress) -> Outcome {
    let mut outcome = Outcome { failed: plan.refused.clone(), ..Outcome::default() };
    for step in &plan.steps {
        if progress.is_stopped() {
            outcome.is_stopped = true;
            break;
        }
        // The folder may have become something else since the plan was made.
        if let Err(error) = (Project { root }).check_folder(&plan.folder) {
            outcome.failed.push(Problem::new(&step.from, error.to_string()));
            continue;
        }
        if copy(&step.from, &step.to, progress, &mut outcome) {
            outcome.done.push(step.clone());
        }
    }
    outcome
}

/// Whether all of it was copied, apart from links.
fn copy(from: &Path, to: &Path, progress: &Progress, outcome: &mut Outcome) -> bool {
    let mut fail = |error: &io::Error| {
        outcome.failed.push(Problem::new(from, says(error)));
        false
    };
    let kind = match fence::check(to).and_then(|()| fs::symlink_metadata(from)) {
        Ok(data) => data.file_type(),
        Err(error) => return fail(&error),
    };
    if kind.is_symlink() {
        outcome.links += 1;
        return true;
    }
    if !kind.is_dir() {
        return match copy_file(from, to, progress) {
            Ok(()) => {
                progress.files.fetch_add(1, Relaxed);
                true
            }
            Err(_) if progress.is_stopped() => {
                outcome.is_stopped = true;
                false
            }
            Err(error) => fail(&error),
        };
    }
    let entries = match fs::read_dir(from).and_then(|entries| fs::create_dir(to).map(|()| entries)) {
        Ok(entries) => entries,
        Err(error) => return fail(&error),
    };
    let mut is_whole = true;
    for entry in entries {
        if progress.is_stopped() {
            outcome.is_stopped = true;
            return false;
        }
        is_whole &= match entry {
            Ok(entry) => copy(&entry.path(), &to.join(entry.file_name()), progress, outcome),
            Err(error) => {
                outcome.failed.push(Problem::new(from, says(&error)));
                false
            }
        };
    }
    is_whole
}

/// Fails if something has the name. A copy that is stopped leaves nothing behind.
#[cfg(windows)]
#[allow(unsafe_code)]
fn copy_file(from: &Path, to: &Path, progress: &Progress) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, CopyFileExW};
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: Both paths end in a zero, and they and the flag outlive the call. Windows only
    // reads the flag. There is no callback, so there is nothing to hand to it.
    let is_done = unsafe {
        let stop = progress.stop.as_ptr();
        CopyFileExW(from.as_ptr(), to.as_ptr(), None, std::ptr::null(), stop, COPY_FILE_FAIL_IF_EXISTS)
    };
    if is_done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(windows))]
fn copy_file(from: &Path, to: &Path, _: &Progress) -> io::Result<()> {
    let mut new = fs::File::options().write(true).create_new(true).open(to)?;
    io::copy(&mut fs::File::open(from)?, &mut new)?;
    new.set_permissions(fs::metadata(from)?.permissions())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn desk(files: &[(&str, &str)]) -> (TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = folder.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let root = folder.path().join("Book");
        fs::create_dir_all(&root).unwrap();
        (folder, root)
    }

    fn read(folder: &TempDir, name: &str) -> String {
        fs::read_to_string(folder.path().join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    #[test]
    fn files_and_folders_are_copied_and_nothing_is_replaced() {
        let files =
            [("out/a.tex", "new"), ("out/deep/b.txt", "b"), ("out/deep/c/d.txt", "d"), ("Book/parts/a.tex", "old")];
        let (folder, root) = desk(&files);
        let sources = ["out/a.tex", "out/deep", "out/deep/b.txt", "out/gone"].map(|name| folder.path().join(name));
        let plan = plan(&sources, &root, &root.join("parts")).unwrap();
        // What is in a folder comes with it.
        assert_eq!((plan.steps.len(), plan.taken.len(), plan.refused.len()), (1, 1, 1), "{plan:?}");
        let outcome = carry_out(&plan.clone().skip_taken(), &root, &Progress::default());
        assert_eq!((outcome.done.len(), outcome.failed.len()), (1, 1));
        assert_eq!(read(&folder, "Book/parts/deep/c/d.txt"), "d");
        let both = super::plan(&sources[..1], &root, &root.join("parts")).unwrap().keep_both();
        carry_out(&both, &root, &Progress::default());
        assert_eq!(read(&folder, "Book/parts/a.tex"), "old");
        assert_eq!(read(&folder, "Book/parts/a copy.tex"), "new");
        assert_eq!(read(&folder, "out/a.tex"), "new", "the original stays");
    }

    #[test]
    fn a_name_that_is_taken_at_the_last_moment_stays_with_what_has_it() {
        let (folder, root) = desk(&[("out/a.tex", "new")]);
        let plan = plan(&[folder.path().join("out/a.tex")], &root, &root).unwrap();
        fs::write(root.join("a.tex"), "faster").unwrap();
        let outcome = carry_out(&plan, &root, &Progress::default());
        assert!(outcome.done.is_empty() && outcome.failed[0].why.contains("there already"), "{outcome:?}");
        assert_eq!(read(&folder, "Book/a.tex"), "faster");
    }

    #[test]
    fn a_folder_does_not_go_into_itself_or_out_of_the_project() {
        let (folder, root) = desk(&[("Book/parts/deep/a.tex", "a"), ("out/b.tex", "b")]);
        let into = plan(&[root.join("parts")], &root, &root.join("parts/deep")).unwrap();
        assert!(into.steps.is_empty() && into.refused[0].why.contains("into itself"), "{into:?}");
        assert!(plan(&[folder.path().join("out/b.tex")], &root, &folder.path().join("out")).is_err());
        // A copy beside itself gets another name.
        let beside = plan(&[root.join("parts/deep/a.tex")], &root, &root.join("parts/deep")).unwrap();
        assert!(beside.steps[0].to.ends_with("a copy.tex"), "{beside:?}");
        if cfg!(windows) {
            let (link, to) = (root.join("away"), folder.path().join("out"));
            let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&to).output();
            assert!(made.unwrap().status.success());
            assert!(plan(&[root.join("parts/deep/a.tex")], &root, &link).is_err(), "a junction leads out of it");
            // One in a folder that is copied is left out.
            let all = plan(&[root.join("away")], &root, &root.join("parts")).unwrap();
            assert!(all.steps.is_empty() && all.refused[0].why.contains("link"), "{all:?}");
        }
    }

    #[test]
    fn it_stops_when_it_is_told_to_and_says_what_lean_would_run() {
        let (folder, root) = desk(&[("out/proofs/lakefile.lean", ""), ("out/proofs/A.lean", ""), ("out/b.tex", "b")]);
        let sources = [folder.path().join("out/proofs"), folder.path().join("out/b.tex")];
        let plan = plan(&sources, &root, &root).unwrap();
        assert_eq!(plan.runs.len(), 1);
        let progress = Progress::default();
        progress.stop();
        let outcome = carry_out(&plan, &root, &progress);
        assert!(outcome.is_stopped && outcome.done.is_empty());
        assert!(!root.join("b.tex").exists() && !root.join("proofs").exists());
    }
}
