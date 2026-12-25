//! Compiling one LaTeX file with a local `pdflatex`.
//!
//! The saved file is compiled in place, so relative inputs resolve as the
//! author expects, while everything the engine writes goes to a directory of
//! its own. If the file changed while the engine ran, nobody can say which
//! version was read, and the whole result is dropped.
//!
//! The desktop and Lemma may both want the same build. Whoever takes the
//! paper's build lock first compiles and writes the outcome down before letting
//! go; the other then finds it there.

use std::fs;
use std::io;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::log::{self, LogMessage, LogMessageKind, Severity};
use super::mapping::{SourceSet, map_page};
use super::page::PageView;
use super::pdf::PdfDocument;
use super::synctex::SyncTex;
use super::toolchain::Toolchain;
use crate::builds::{BuildOutcome, Input};
use crate::files::ContentHash;
use crate::os;
use crate::rehearsal::trace;
use crate::state::{Lock, PaperId, State};

/// What to compile: a saved file, and the document revision that was saved.
#[derive(Clone, Debug)]
pub struct Job {
    pub revision: u64,
    pub path: PathBuf,
    /// The text of the revision, which the pages are mapped to.
    pub source: Arc<str>,
    /// The bytes on disk that hold this revision.
    pub hash: ContentHash,
    /// Compile even if the outcome is known.
    pub again: bool,
}

/// A message about the source, located where the engine says it is.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    /// 1-based line in the compiled file, if it concerns that file.
    pub line: Option<u32>,
    /// The source excerpt the engine printed.
    pub context: Option<String>,
}

/// The pages of one successful build together with the source they came from.
pub struct Build {
    pub revision: u64,
    pub source: Arc<str>,
    pub document: PdfDocument,
    pub pages: Vec<PageView>,
    pub warnings: Vec<Diagnostic>,
    pub elapsed: Duration,
    /// Pages from before the paper was opened, only to be read: which source
    /// they came from is no longer known.
    pub detached: bool,
}

pub enum Outcome {
    Built(Arc<Build>),
    Failed(Vec<Diagnostic>),
    /// Cancelled, or the file changed underneath the engine.
    Discarded,
}

/// Stops a running build from another thread.
#[derive(Clone, Debug, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

const TIMEOUT: Duration = Duration::from_secs(120);
/// Labels and the table of contents settle within this many runs.
const MAX_PASSES: usize = 4;

/// Compiles one paper, one job at a time in all processes together.
pub struct Engine {
    toolchain: Toolchain,
    /// The compiler and its settings, as recorded with each build.
    identity: String,
    state: Arc<State>,
    paper: PaperId,
    output: PathBuf,
}

const ARGUMENTS: [&str; 5] =
    ["-interaction=nonstopmode", "-file-line-error", "-synctex=1", "-no-shell-escape", "-recorder"];

/// Cross-reference files. Those of the last good run are kept apart: a failed
/// or cancelled run can leave broken ones behind, which would break the next
/// run too.
const REFERENCE_FILES: [&str; 5] = ["aux", "out", "toc", "lof", "lot"];

impl Engine {
    pub fn new(toolchain: Toolchain, state: Arc<State>, paper: &Path) -> Self {
        let paper = PaperId::of(paper);
        let output = state.output(&paper);
        let compiler = Input::of(&toolchain.pdflatex);
        Self { toolchain, identity: format!("{compiler:?} {ARGUMENTS:?}"), state, paper, output }
    }

    /// The pages of a job, compiled now unless they are there already.
    pub fn run(&self, job: &Job, cancel: &CancelFlag) -> Outcome {
        self.pages(job, cancel).unwrap_or_else(|error| Outcome::Failed(vec![trouble(&error)]))
    }

    /// Only how a job compiles, for someone who does not look at the pages.
    pub fn check(&self, job: &Job, cancel: &CancelFlag) -> BuildOutcome {
        match self.settle(job, cancel) {
            Ok((outcome, _)) => outcome,
            Err(error) => BuildOutcome::Failed(vec![trouble(&error)]),
        }
    }

    fn pages(&self, job: &Job, cancel: &CancelFlag) -> io::Result<Outcome> {
        let started = Instant::now();
        let (outcome, lock) = self.settle(job, cancel)?;
        let warnings = match outcome {
            BuildOutcome::Built { warnings } => warnings,
            BuildOutcome::Failed(errors) => return Ok(Outcome::Failed(errors)),
            BuildOutcome::Discarded => return Ok(Outcome::Discarded),
        };
        // Read while nobody can replace them.
        let pdf = PdfDocument::open(fs::read(self.file(job, "pdf"))?).map_err(io::Error::other)?;
        let synctex = SyncTex::read(&self.file(job, "synctex.gz")).map_err(io::Error::other)?;
        drop(lock);
        let name = job.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let sources = SourceSet::new([(name.clone(), job.source.clone())], &synctex, |input| {
            same_file(input, &job.path).then(|| name.clone())
        });
        let Some(pages) = map_pages(&pdf, &synctex, &sources, cancel)? else {
            return Ok(Outcome::Discarded);
        };
        Ok(Outcome::Built(Arc::new(Build {
            revision: job.revision,
            source: job.source.clone(),
            document: pdf,
            pages,
            warnings,
            elapsed: started.elapsed(),
            detached: false,
        })))
    }

    /// The pages of the last good build, for a paper that was opened while it
    /// does not compile.
    pub fn last_good(&self, job: &Job, cancel: &CancelFlag) -> Option<Arc<Build>> {
        let started = Instant::now();
        let kept = self.output.join("good").join(self.file(job, "pdf").file_name()?);
        let lock = Lock::wait(&self.state.build_lock(&self.paper), || cancel.is_cancelled()).ok()??;
        let bytes = fs::read(kept).ok()?;
        drop(lock);
        let pdf = PdfDocument::open(bytes).ok()?;
        let synctex = SyncTex::default();
        let pages = map_pages(&pdf, &synctex, &SourceSet::new([], &synctex, |_| None), cancel).ok()??;
        Some(Arc::new(Build {
            revision: job.revision,
            source: Arc::from(""),
            document: pdf,
            pages,
            warnings: Vec::new(),
            elapsed: started.elapsed(),
            detached: true,
        }))
    }

    fn file(&self, job: &Job, extension: &str) -> PathBuf {
        self.output.join(format!("{}.{extension}", job.path.file_stem().unwrap_or_default().to_string_lossy()))
    }

    /// The outcome of a job, with the lock under which it holds.
    fn settle(&self, job: &Job, cancel: &CancelFlag) -> io::Result<(BuildOutcome, Option<Lock>)> {
        fs::create_dir_all(&self.output)?;
        let Some(lock) = Lock::wait(&self.state.build_lock(&self.paper), || cancel.is_cancelled())? else {
            return Ok((BuildOutcome::Discarded, None));
        };
        let known = self.state.known_build(&self.paper, job.hash, &self.identity).map_err(io::Error::other)?;
        match known.filter(|_| !job.again) {
            Some(BuildOutcome::Discarded) | None => {}
            Some(BuildOutcome::Built { .. }) if !self.file(job, "pdf").is_file() => {}
            Some(outcome) => {
                trace("build used again", &format!("{:?}", job.hash));
                return Ok((outcome, Some(lock)));
            }
        }
        let number = self.state.build_started(&self.paper, job.hash, &self.identity).map_err(io::Error::other)?;
        let mut launches = 0;
        let outcome = self.compile(job, cancel, &mut launches);
        let ended = outcome.as_ref().unwrap_or(&BuildOutcome::Discarded);
        self.state.build_ended(number, launches, ended, &self.inputs(job)).map_err(io::Error::other)?;
        Ok((outcome?, Some(lock)))
    }

    fn compile(&self, job: &Job, cancel: &CancelFlag, launches: &mut u32) -> io::Result<BuildOutcome> {
        let unchanged = || fs::read(&job.path).is_ok_and(|bytes| ContentHash::of(&bytes) == job.hash);
        let output = |extension: &str| self.file(job, extension);
        self.restore_references(job)?;

        let mut messages = Vec::new();
        for pass in 1..=MAX_PASSES {
            if cancel.is_cancelled() || !unchanged() {
                return Ok(BuildOutcome::Discarded);
            }
            *launches += 1;
            for stale in ["pdf", "synctex.gz", "log"] {
                remove_if_present(&output(stale))?;
            }
            let succeeded = match self.typeset(job, cancel)? {
                Some(succeeded) => succeeded,
                None => return Ok(BuildOutcome::Discarded),
            };
            if !unchanged() {
                return Ok(BuildOutcome::Discarded);
            }
            let printed = fs::read(output("log")).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            let printed = printed.unwrap_or_default();
            messages = log::parse_log(&printed);
            if !succeeded || !output("pdf").is_file() {
                return Ok(BuildOutcome::Failed(errors(&messages, job, &printed)));
            }
            if pass == MAX_PASSES || !log::rerun_requested(&printed) {
                break;
            }
        }
        self.keep(job)?;
        Ok(BuildOutcome::Built { warnings: warnings(&messages, job) })
    }

    /// The files besides the paper that the engine read from its folder.
    fn inputs(&self, job: &Job) -> Vec<Input> {
        let folder = job.path.parent().unwrap_or(Path::new("."));
        let recorded = fs::read(self.file(job, "fls")).unwrap_or_default();
        let recorded = String::from_utf8_lossy(&recorded);
        let mut paths: Vec<PathBuf> = recorded
            .lines()
            .filter_map(|line| line.strip_prefix("INPUT "))
            .map(|name| folder.join(name))
            .filter(|path| path.starts_with(folder) && !path.starts_with(&self.output))
            .filter(|path| !same_file(&path.to_string_lossy(), &job.path))
            .collect();
        paths.sort();
        paths.dedup();
        paths.iter().map(|path| Input::of(path)).collect()
    }

    /// Run the engine once. `None` when it was cancelled.
    fn typeset(&self, job: &Job, cancel: &CancelFlag) -> io::Result<Option<bool>> {
        let directory = job.path.parent().unwrap_or(Path::new("."));
        let mut command = Command::new(&self.toolchain.pdflatex);
        command
            .args(ARGUMENTS)
            .arg(format!("-output-directory={}", self.output.display()))
            .arg(job.path.file_name().unwrap_or_default())
            .current_dir(directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        self.restrict_environment(&mut command);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let started = Instant::now();
        let mut child = command.spawn()?;
        trace("compiler", &format!("{} {:?}", child.id(), job.hash));
        if let Err(error) = os::tie_to_this_process(&child) {
            // It may have ended already. If not, it must not run unattended.
            if child.try_wait()?.is_none() {
                child.kill()?;
                child.wait()?;
                return Err(error);
            }
        }
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(Some(status.success()));
            }
            let timed_out = started.elapsed() > TIMEOUT;
            if timed_out || cancel.is_cancelled() {
                child.kill()?;
                child.wait()?;
                return if timed_out { Err(io::Error::other("it took longer than two minutes")) } else { Ok(None) };
            }
            thread::sleep(Duration::from_millis(4));
        }
    }

    /// The engine sees the system locations it needs and nothing else of this
    /// process's environment.
    fn restrict_environment(&self, command: &mut Command) {
        const INHERITED: &[&str] = &[
            "SystemRoot",
            "windir",
            "SystemDrive",
            "TEMP",
            "TMP",
            "TMPDIR",
            "USERPROFILE",
            "HOMEDRIVE",
            "HOMEPATH",
            "HOME",
            "APPDATA",
            "LOCALAPPDATA",
            "LANG",
        ];
        command.env_clear();
        let mut path = vec![self.toolchain.bin_dir.clone()];
        match std::env::var_os("SystemRoot") {
            Some(root) => path.push(PathBuf::from(root).join("System32")),
            None => path.extend(["/usr/bin".into(), "/bin".into()]),
        }
        if let Ok(joined) = std::env::join_paths(path) {
            command.env("PATH", joined);
        }
        for name in INHERITED {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        // Keeps file names and messages in the log on one line.
        command.env("max_print_line", "1000").env("error_line", "254").env("half_error_line", "238");
    }

    fn restore_references(&self, job: &Job) -> io::Result<()> {
        self.copy_references(job, &self.output.join("good"), &self.output)
    }

    /// Put aside what a later failure would overwrite.
    fn keep(&self, job: &Job) -> io::Result<()> {
        let good = self.output.join("good");
        fs::create_dir_all(&good)?;
        let pages = self.file(job, "pdf");
        fs::copy(&pages, good.join(pages.file_name().unwrap_or_default()))?;
        self.copy_references(job, &self.output, &good)
    }

    fn copy_references(&self, job: &Job, from: &Path, to: &Path) -> io::Result<()> {
        for extension in REFERENCE_FILES {
            let name = self.file(job, extension);
            let name = name.file_name().unwrap_or_default();
            match fs::read(from.join(name)) {
                Ok(bytes) => fs::write(to.join(name), bytes)?,
                Err(_) => remove_if_present(&to.join(name))?,
            }
        }
        Ok(())
    }
}

fn trouble(error: &io::Error) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        message: format!("The paper could not be compiled: {error}"),
        line: None,
        context: None,
    }
}

/// Read and map the pages, several at a time. `None` when it was cancelled.
fn map_pages(
    pdf: &PdfDocument,
    synctex: &SyncTex,
    sources: &SourceSet,
    cancel: &CancelFlag,
) -> io::Result<Option<Vec<PageView>>> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while !cancel.is_cancelled() {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= pdf.page_count() {
                break;
            }
            let glyphs = pdf.extract_glyphs_and_rules(index).map_err(io::Error::other)?;
            let size = pdf.page_size(index).map_err(io::Error::other)?;
            done.push((index, PageView::new(size, map_page(index as u32, glyphs, synctex, sources))));
        }
        Ok(done)
    };
    // Half of the processor stays free: the writer is probably still typing.
    let workers = thread::available_parallelism().map_or(1, |all| all.get().div_ceil(2)).min(pdf.page_count());
    let done: io::Result<Vec<_>> = thread::scope(|scope| {
        let workers: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
        workers.into_iter().map(|worker| worker.join().unwrap_or_else(|panic| resume_unwind(panic))).collect()
    });
    let mut pages: Vec<(usize, PageView)> = done?.into_iter().flatten().collect();
    if cancel.is_cancelled() {
        return Ok(None);
    }
    pages.sort_unstable_by_key(|(index, _)| *index);
    Ok(Some(pages.into_iter().map(|(_, page)| page).collect()))
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Whether a file name the engine recorded is the compiled file. It may be
/// relative to the file's directory and hold `./` parts.
fn same_file(recorded: &str, path: &Path) -> bool {
    let plain = |path: &Path| {
        let path: PathBuf = path.components().filter(|c| !matches!(c, std::path::Component::CurDir)).collect();
        let text = path.to_string_lossy().replace('\\', "/");
        let text = text.strip_prefix("//?/").unwrap_or(&text).to_owned();
        if cfg!(windows) { text.to_lowercase() } else { text }
    };
    let recorded = Path::new(recorded);
    let absolute = match path.parent() {
        Some(directory) if !recorded.is_absolute() => directory.join(recorded),
        _ => recorded.to_path_buf(),
    };
    plain(&absolute) == plain(path)
}

fn diagnostic(message: &LogMessage, job: &Job) -> Diagnostic {
    let here = message.file.as_deref().is_none_or(|file| same_file(file, &job.path));
    let context = message.context.first().map(|line| {
        // `l.24 text up to the error`
        let excerpt = line.strip_prefix("l.").map(|rest| rest.trim_start_matches(|c: char| c.is_ascii_digit()));
        excerpt.unwrap_or(line).trim().to_owned()
    });
    Diagnostic {
        severity: message.severity,
        message: message.message.clone(),
        line: message.lines.map(|(first, _)| first).filter(|_| here),
        context: context.filter(|text| !text.is_empty()),
    }
}

fn errors(messages: &[LogMessage], job: &Job, printed: &str) -> Vec<Diagnostic> {
    let mut errors: Vec<Diagnostic> =
        messages.iter().filter(|m| m.severity == Severity::Error).map(|m| diagnostic(m, job)).collect();
    errors.dedup();
    if errors.is_empty() {
        let last = printed.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("it wrote no log");
        errors.push(Diagnostic {
            severity: Severity::Error,
            message: format!("pdflatex stopped without producing pages: {}", last.trim()),
            line: None,
            context: None,
        });
    }
    errors
}

fn warnings(messages: &[LogMessage], job: &Job) -> Vec<Diagnostic> {
    messages
        .iter()
        .filter(|m| m.severity == Severity::Warning && m.kind != LogMessageKind::BadBox)
        .map(|m| diagnostic(m, job))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_names_are_matched_to_the_compiled_file() {
        let path = if cfg!(windows) { Path::new(r"C:\Papers\One\main.tex") } else { Path::new("/papers/one/main.tex") };
        let absolute = if cfg!(windows) { "c:/papers/one/./main.tex" } else { "/papers/one/./main.tex" };
        assert!(same_file(absolute, path));
        assert!(same_file("./main.tex", path));
        assert!(same_file("main.tex", path));
        assert!(!same_file("./sections/main.tex", path));
        assert!(!same_file("main.aux", path));
    }
}
