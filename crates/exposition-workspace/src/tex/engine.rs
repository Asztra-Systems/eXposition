//! Compiling one LaTeX file with a local `pdflatex`.
//!
//! The saved file is compiled in place, so relative inputs resolve as the
//! author expects, while everything the engine writes goes to a directory of
//! its own. If the file changed while the engine ran, nobody can say which
//! version was read, and the whole result is dropped.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::log::{self, LogMessage, LogMessageKind, Severity};
use super::mapping::{SourceSet, map_page};
use super::page::PageView;
use super::pdf::PdfDocument;
use super::synctex::SyncTex;
use super::toolchain::Toolchain;
use crate::files::ContentHash;

/// What to compile: a saved file, and the document revision that was saved.
#[derive(Clone, Debug)]
pub struct Job {
    pub revision: u64,
    pub path: PathBuf,
    /// The text of the revision, which the pages are mapped to.
    pub source: Arc<str>,
    /// The bytes on disk that hold this revision.
    pub hash: ContentHash,
}

/// A message about the source, located where the engine says it is.
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// Compiles one paper, one job at a time.
pub struct Engine {
    toolchain: Toolchain,
    output: PathBuf,
    /// Cross-reference files of the last good run. A failed or cancelled run
    /// can leave broken ones behind, which would break the next run too.
    references: Mutex<HashMap<&'static str, Vec<u8>>>,
}

const REFERENCE_FILES: [&str; 5] = ["aux", "out", "toc", "lof", "lot"];

impl Engine {
    /// `output` belongs to this engine; it is created when needed.
    pub fn new(toolchain: Toolchain, output: PathBuf) -> Self {
        Self { toolchain, output, references: Mutex::default() }
    }

    pub fn run(&self, job: &Job, cancel: &CancelFlag) -> Outcome {
        let started = Instant::now();
        match self.compile(job, cancel, started) {
            Ok(outcome) => outcome,
            Err(error) => Outcome::Failed(vec![Diagnostic {
                severity: Severity::Error,
                message: format!("The paper could not be compiled: {error}"),
                line: None,
                context: None,
            }]),
        }
    }

    fn compile(&self, job: &Job, cancel: &CancelFlag, started: Instant) -> io::Result<Outcome> {
        let unchanged = || fs::read(&job.path).is_ok_and(|bytes| ContentHash::of(&bytes) == job.hash);
        let stem = job.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let output = |extension: &str| self.output.join(format!("{stem}.{extension}"));
        fs::create_dir_all(&self.output)?;
        self.restore_references(&output)?;

        let mut messages = Vec::new();
        for pass in 1..=MAX_PASSES {
            if cancel.is_cancelled() || !unchanged() {
                return Ok(Outcome::Discarded);
            }
            for stale in ["pdf", "synctex.gz", "log"] {
                remove_if_present(&output(stale))?;
            }
            let succeeded = match self.typeset(job, cancel)? {
                Some(succeeded) => succeeded,
                None => return Ok(Outcome::Discarded),
            };
            if !unchanged() {
                return Ok(Outcome::Discarded);
            }
            let printed = fs::read(output("log")).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            let printed = printed.unwrap_or_default();
            messages = log::parse_log(&printed);
            if !succeeded || !output("pdf").is_file() {
                return Ok(Outcome::Failed(errors(&messages, job, &printed)));
            }
            if pass == MAX_PASSES || !log::rerun_requested(&printed) {
                break;
            }
        }

        let pdf = PdfDocument::open(fs::read(output("pdf"))?).map_err(io::Error::other)?;
        let synctex = SyncTex::read(&output("synctex.gz")).map_err(io::Error::other)?;
        self.keep_references(&output);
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
            warnings: warnings(&messages, job),
            elapsed: started.elapsed(),
        })))
    }

    /// Run the engine once. `None` when it was cancelled.
    fn typeset(&self, job: &Job, cancel: &CancelFlag) -> io::Result<Option<bool>> {
        let directory = job.path.parent().unwrap_or(Path::new("."));
        let mut command = Command::new(&self.toolchain.pdflatex);
        command
            .args(["-interaction=nonstopmode", "-file-line-error", "-synctex=1", "-no-shell-escape"])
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

    fn restore_references(&self, output: &impl Fn(&str) -> PathBuf) -> io::Result<()> {
        let references = self.references.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for extension in REFERENCE_FILES {
            match references.get(extension) {
                Some(bytes) => fs::write(output(extension), bytes)?,
                None => remove_if_present(&output(extension))?,
            }
        }
        Ok(())
    }

    fn keep_references(&self, output: &impl Fn(&str) -> PathBuf) {
        let mut references = self.references.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *references =
            REFERENCE_FILES.into_iter().filter_map(|e| fs::read(output(e)).ok().map(|bytes| (e, bytes))).collect();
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
