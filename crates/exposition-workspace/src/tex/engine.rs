//! Compiling a manuscript with a local `pdflatex`: its main document with all
//! the files that one reads.
//!
//! The saved files are compiled in place, so relative inputs resolve as the
//! author expects, while everything the engine writes goes to a directory of
//! its own. If one of them changed while the engine ran, nobody can say which
//! version was read, and what the run made is dropped.
//!
//! The desktop and Lemma may both want the same build. Whoever takes the
//! paper's build lock first compiles and writes the outcome down before letting
//! go; the other then finds it there.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::panic::resume_unwind;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use super::latex;
use super::log::{self, LogMessage, LogMessageKind, Severity};
use super::mapping::{SourceSet, map_page};
use super::page::PageView;
use super::pdf::PdfDocument;
use super::synctex::{SyncTex, bytes_as_text};
use super::toolchain::Toolchain;
use crate::builds::{self, BuildOutcome, Input};
use crate::files::{self, ContentHash};
use crate::os;
use crate::rehearsal::trace;
use crate::state::{Lock, PaperId, State};

/// What to compile: a saved main document, and the revision of it that was
/// saved. The other files are compiled as they are on disk.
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
    /// The file it concerns, if the engine says so. It is always one of the
    /// author's.
    #[serde(default)]
    pub file: Option<PathBuf>,
    /// 1-based line in `file`, or in the main document when there is none.
    pub line: Option<u32>,
    /// The source excerpt the engine printed.
    pub context: Option<String>,
    /// Where that line is, in the text that was compiled.
    #[serde(default)]
    pub place: Option<Place>,
}

/// A place in a file as it was at one time, which can be followed through the
/// edits since.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Place {
    /// Of the whole file.
    pub hash: ContentHash,
    pub offset: usize,
}

/// One file as it was compiled.
#[derive(Clone, Debug)]
pub struct Source {
    pub path: PathBuf,
    pub text: Arc<str>,
    /// Of the bytes on disk. It tells which revision of an open document this
    /// was, if it was one.
    pub hash: ContentHash,
}

/// The pages of one successful build together with the source they came from.
pub struct Build {
    /// Of the main document.
    pub revision: u64,
    /// The main document first, then the files with text of the author's that
    /// it reads. A place in the source names one of them by its index. Empty
    /// when it is not known what the pages came from.
    pub sources: Vec<Source>,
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
/// How often a run is repeated because a file changed under it, or because a
/// folder was missing for what it writes.
const MAX_REPEATS: usize = 24;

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
        let compiler = format!("{:?} {:?}", toolchain.pdflatex, builds::stamp(&toolchain.pdflatex));
        Self { toolchain, identity: format!("{compiler} {ARGUMENTS:?}"), state, paper, output }
    }

    /// The pages of a job, compiled now unless they are there already.
    pub fn run(&self, job: &Job, cancel: &CancelFlag) -> Outcome {
        self.pages(job, cancel).unwrap_or_else(|error| Outcome::Failed(vec![trouble(&error)]))
    }

    /// Only how a job compiles, for someone who does not look at the pages.
    pub fn check(&self, job: &Job, cancel: &CancelFlag) -> BuildOutcome {
        match self.settle(job, cancel) {
            Ok(settled) => settled.outcome,
            Err(error) => BuildOutcome::Failed(vec![trouble(&error)]),
        }
    }

    /// Whether the newest build was of this job, with every file it read still
    /// as it was. Nothing is compiled to find out.
    pub fn is_current(&self, job: &Job) -> bool {
        self.state.known_build(&self.paper, job.hash, &self.identity).is_ok_and(|known| known.is_some())
    }

    fn pages(&self, job: &Job, cancel: &CancelFlag) -> io::Result<Outcome> {
        let started = Instant::now();
        for _ in 0..MAX_PASSES {
            let settled = self.settle(job, cancel)?;
            let warnings = match settled.outcome {
                BuildOutcome::Built { warnings } => warnings,
                BuildOutcome::Failed(errors) => return Ok(Outcome::Failed(errors)),
                BuildOutcome::Discarded => return Ok(Outcome::Discarded),
            };
            // Read while nobody can replace them.
            let pdf = PdfDocument::open(fs::read(self.file(job, "pdf"))?).map_err(io::Error::other)?;
            let synctex = SyncTex::read(&self.file(job, "synctex.gz")).map_err(io::Error::other)?;
            // One that was changed since is compiled first.
            let Some(sources) = snapshot(job, &settled.inputs) else { continue };
            drop(settled.lock);
            let names: Vec<String> = sources.iter().map(|source| plain(&source.path)).collect();
            let coded: Vec<String> = sources.iter().map(|source| plain_in_code_page(&source.path)).collect();
            let texts = names.iter().cloned().zip(sources.iter().map(|source| source.text.clone()));
            let set = SourceSet::new(texts, &synctex, |input| {
                let input = plain(&beside(&job.path, input));
                if names.contains(&input) {
                    return Some(input);
                }
                // Two names may look alike in the code page. Then it is not
                // known which one is meant.
                let mut alike = coded.iter().zip(&names).filter(|(coded, _)| **coded == input);
                alike.next().filter(|_| alike.next().is_none()).map(|(_, name)| name.clone())
            });
            let Some(pages) = map_pages(&pdf, &synctex, &set, cancel)? else {
                return Ok(Outcome::Discarded);
            };
            return Ok(Outcome::Built(Arc::new(Build {
                revision: job.revision,
                sources,
                document: pdf,
                pages,
                warnings,
                elapsed: started.elapsed(),
                detached: false,
            })));
        }
        Ok(Outcome::Discarded)
    }

    /// The pages of the last good build, for a paper that was opened while it
    /// does not compile.
    pub fn last_good(&self, job: &Job, cancel: &CancelFlag) -> Option<Arc<Build>> {
        let started = Instant::now();
        let kept = self.good().join(self.file(job, "pdf").file_name()?);
        let lock = Lock::wait(&self.state.build_lock(&self.paper), || cancel.is_cancelled()).ok()??;
        let bytes = fs::read(kept).ok()?;
        drop(lock);
        let pdf = PdfDocument::open(bytes).ok()?;
        let synctex = SyncTex::default();
        let pages = map_pages(&pdf, &synctex, &SourceSet::new([], &synctex, |_| None), cancel).ok()??;
        Some(Arc::new(Build {
            revision: job.revision,
            sources: Vec::new(),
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

    /// Where the files of the last good build are kept. No folder that a paper
    /// includes files from is called this.
    fn good(&self) -> PathBuf {
        self.output.join(".good")
    }

    /// The outcome of a job, with the lock under which it holds.
    fn settle(&self, job: &Job, cancel: &CancelFlag) -> io::Result<Settled> {
        fs::create_dir_all(&self.output)?;
        let Some(lock) = Lock::wait(&self.state.build_lock(&self.paper), || cancel.is_cancelled())? else {
            return Ok(Settled { outcome: BuildOutcome::Discarded, inputs: Vec::new(), lock: None });
        };
        let known = self.state.known_build(&self.paper, job.hash, &self.identity).map_err(io::Error::other)?;
        match known.filter(|_| !job.again) {
            None => {}
            Some((BuildOutcome::Built { .. }, _)) if !self.file(job, "pdf").is_file() => {}
            Some((outcome, inputs)) => {
                trace("build used again", &format!("{:?}", job.hash));
                return Ok(Settled { outcome, inputs, lock: Some(lock) });
            }
        }
        let number = self.state.build_started(&self.paper, job.hash, &self.identity).map_err(io::Error::other)?;
        let mut launches = 0;
        let compiled = self.compile(job, cancel, &mut launches);
        let discarded = (BuildOutcome::Discarded, Vec::new());
        let (ended, inputs) = compiled.as_ref().unwrap_or(&discarded);
        self.state.build_ended(number, launches, ended, inputs).map_err(io::Error::other)?;
        let (outcome, inputs) = compiled?;
        Ok(Settled { outcome, inputs, lock: Some(lock) })
    }

    /// Compile until the references settle. The inputs are those of the last
    /// run, and each is certain to have been read as it is recorded.
    fn compile(&self, job: &Job, cancel: &CancelFlag, launches: &mut u32) -> io::Result<(BuildOutcome, Vec<Input>)> {
        let discarded = || Ok((BuildOutcome::Discarded, Vec::new()));
        let unchanged = || fs::read(&job.path).is_ok_and(|bytes| ContentHash::of(&bytes) == job.hash);
        let output = |extension: &str| self.file(job, extension);
        self.restore_references()?;
        for folder in included_folders(&job.source) {
            fs::create_dir_all(self.output.join(folder))?;
        }

        // What the files that will be read are like before they are.
        let mut before: HashMap<PathBuf, Input> = HashMap::new();
        for path in self.read_files(job) {
            before.insert(path.clone(), Input::of(&path));
        }
        let (mut pass, mut repeats) = (1, 0);
        let mut came = HashSet::new();
        let (messages, inputs) = loop {
            if cancel.is_cancelled() || !unchanged() || repeats > MAX_REPEATS {
                return discarded();
            }
            *launches += 1;
            for stale in ["pdf", "synctex.gz", "log", "fls"] {
                remove_if_present(&output(stale))?;
            }
            let began = SystemTime::now();
            let lists = self.lists(job);
            let Some(succeeded) = self.typeset(job, cancel)? else { return discarded() };
            if !unchanged() {
                return discarded();
            }
            let printed = fs::read(output("log")).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            let printed = printed.unwrap_or_default();
            // LaTeX writes a file for each included one, in the same folders.
            if let Some(folder) = log::unwritable(&printed).and_then(|file| folder_of(&file))
                && !self.output.join(&folder).is_dir()
            {
                fs::create_dir_all(self.output.join(folder))?;
                repeats += 1;
                continue;
            }
            let mut inputs: Vec<Input> = self.read_files(job).iter().map(|path| Input::of(path)).collect();
            let changed = inputs.iter().any(|input| match before.get(input.path()) {
                Some(known) => known != input,
                // Seen for the first time, after it was read.
                None => !input.is_older_than(began),
            });
            before.extend(inputs.iter().map(|input| (input.path().to_path_buf(), input.clone())));
            if changed {
                trace("build repeated", "an input changed");
                repeats += 1;
                continue;
            }
            // The outcome holds only while these stay away.
            let absent = log::missing_files(&printed).into_iter().map(|name| beside(&job.path, &name));
            let is_read = |path: &Path| inputs.iter().any(|input| plain(input.path()) == plain(path));
            let absent: Vec<PathBuf> =
                absent.filter(|path| !path.starts_with(&self.output) && !path.is_dir() && !is_read(path)).collect();
            // One that is there now may have come after it was looked for. If it
            // is not read the next time either, it is not what was meant.
            if absent.iter().filter(|path| path.is_file() && came.insert(path.to_path_buf())).count() > 0 {
                trace("build repeated", "a missing file is there");
                repeats += 1;
                continue;
            }
            inputs.extend(absent.iter().map(|path| Input::of(path)));
            let messages = log::parse_log(&printed);
            if !succeeded || !output("pdf").is_file() {
                let errors = located(self.errors(&messages, job, &printed), job, &inputs);
                return Ok((BuildOutcome::Failed(errors), inputs));
            }
            // The log says when labels moved, but not when a list did that was
            // read before it was written anew.
            if pass == MAX_PASSES || !log::rerun_requested(&printed) && self.lists(job) == lists {
                break (messages, inputs);
            }
            pass += 1;
        };
        self.keep(job)?;
        Ok((BuildOutcome::Built { warnings: located(self.warnings(&messages, job), job, &inputs) }, inputs))
    }

    /// The tables of contents, of figures and the like, as they were written last.
    fn lists(&self, job: &Job) -> [Vec<u8>; 4] {
        ["toc", "lof", "lot", "lol"].map(|kind| fs::read(self.file(job, kind)).unwrap_or_default())
    }

    /// The author's files besides the main document that the last run read.
    fn read_files(&self, job: &Job) -> Vec<PathBuf> {
        let recorded = fs::read(self.file(job, "fls")).unwrap_or_default();
        let recorded = String::from_utf8_lossy(&recorded);
        let mut paths: Vec<PathBuf> = recorded
            .lines()
            .filter_map(|line| line.strip_prefix("INPUT "))
            .map(|name| beside(&job.path, name))
            .filter(|path| self.is_authored(path, job) && plain(path) != plain(&job.path))
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// Whether a file belongs to the author, and not to the TeX distribution or
    /// to what is generated here.
    fn is_authored(&self, path: &Path, job: &Job) -> bool {
        if plain(path).starts_with(&plain(&self.output)) {
            return false;
        }
        let folder = job.path.parent().unwrap_or(Path::new("."));
        plain(path).starts_with(&format!("{}/", plain(folder))) || !self.toolchain.owns(path)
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

    fn restore_references(&self) -> io::Result<()> {
        copy_references(&self.good(), &self.output)
    }

    /// Put aside what a later failure would overwrite.
    fn keep(&self, job: &Job) -> io::Result<()> {
        let good = self.good();
        fs::create_dir_all(&good)?;
        let pages = self.file(job, "pdf");
        fs::copy(&pages, good.join(pages.file_name().unwrap_or_default()))?;
        copy_references(&self.output, &good)
    }

    fn diagnostic(&self, message: &LogMessage, job: &Job) -> Diagnostic {
        let named = message.file.as_deref().map(|file| beside(&job.path, file));
        // A name that leads nowhere was not read correctly.
        let file = named.clone().filter(|path| self.is_authored(path, job) && path.is_file());
        let context = message.context.first().map(|line| {
            // `l.24 text up to the error`
            let excerpt = line.strip_prefix("l.").map(|rest| rest.trim_start_matches(|c: char| c.is_ascii_digit()));
            excerpt.unwrap_or(line).trim().to_owned()
        });
        Diagnostic {
            severity: message.severity,
            message: message.message.clone(),
            line: message.lines.map(|(first, _)| first).filter(|_| named.is_none() || file.is_some()),
            file,
            context: context.filter(|text| !text.is_empty()),
            place: None,
        }
    }

    fn errors(&self, messages: &[LogMessage], job: &Job, printed: &str) -> Vec<Diagnostic> {
        let mut errors: Vec<Diagnostic> =
            messages.iter().filter(|m| m.severity == Severity::Error).map(|m| self.diagnostic(m, job)).collect();
        errors.dedup();
        if errors.is_empty() {
            let last = printed.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("it wrote no log");
            errors.push(Diagnostic {
                severity: Severity::Error,
                message: format!("pdflatex stopped without producing pages: {}", last.trim()),
                file: None,
                line: None,
                context: None,
                place: None,
            });
        }
        errors
    }

    fn warnings(&self, messages: &[LogMessage], job: &Job) -> Vec<Diagnostic> {
        messages
            .iter()
            .filter(|m| m.severity == Severity::Warning && m.kind != LogMessageKind::BadBox)
            .map(|m| self.diagnostic(m, job))
            .collect()
    }
}

/// An outcome with what the build read, and the lock under which it holds.
struct Settled {
    outcome: BuildOutcome,
    inputs: Vec<Input>,
    lock: Option<Lock>,
}

/// Note where the lines of messages are, in the files as they were compiled.
fn located(mut messages: Vec<Diagnostic>, job: &Job, inputs: &[Input]) -> Vec<Diagnostic> {
    let mut texts: HashMap<PathBuf, Option<(ContentHash, Arc<str>)>> = HashMap::new();
    for message in &mut messages {
        let Some(line) = message.line else { continue };
        let path = message.file.clone().unwrap_or_else(|| job.path.clone());
        let read = || {
            if plain(&path) == plain(&job.path) {
                return Some((job.hash, job.source.clone()));
            }
            let file = files::load(&path).ok()?;
            let is_same =
                inputs.iter().any(|input| plain(input.path()) == plain(&path) && Input::of(input.path()) == *input);
            is_same.then(|| (file.hash, Arc::from(file.text)))
        };
        if let Some((hash, text)) = texts.entry(path.clone()).or_insert_with(read) {
            let before = text.split_inclusive('\n').take(line.saturating_sub(1) as usize);
            message.place = Some(Place { hash: *hash, offset: before.map(str::len).sum() });
        }
    }
    messages
}

/// The files with text of the author's as they were compiled, or nothing when
/// one was changed since.
fn snapshot(job: &Job, inputs: &[Input]) -> Option<Vec<Source>> {
    let main = Source { path: job.path.clone(), text: job.source.clone(), hash: job.hash };
    let mut sources = vec![main];
    for input in inputs.iter().filter(|input| input.is_there() && latex::is_document(input.path())) {
        let file = files::load(input.path());
        if Input::of(input.path()) != *input {
            return None;
        }
        // Without its text its pages have no source.
        let Ok(file) = file else { continue };
        sources.push(Source { path: input.path().to_path_buf(), text: Arc::from(file.text), hash: file.hash });
    }
    Some(sources)
}

/// The folders that `\include` names in a text. LaTeX writes to the same ones
/// beside its own files.
fn included_folders(text: &str) -> Vec<PathBuf> {
    let names = text.split("\\include{").skip(1).filter_map(|rest| rest.split_once('}'));
    names.filter_map(|(name, _)| folder_of(name.trim())).collect()
}

/// The folder of a file below the main document's, if it is in one.
fn folder_of(name: &str) -> Option<PathBuf> {
    let folder = Path::new(name.trim_matches('"')).parent()?;
    let inside = |part: Component| matches!(part, Component::Normal(_) | Component::CurDir);
    let folder: Option<PathBuf> = folder.components().map(|part| inside(part).then_some(part)).collect();
    folder.filter(|folder| !folder.as_os_str().is_empty())
}

/// The cross-reference files in a folder and those below it.
fn references(folder: &Path, below: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder.join(below)) else { return };
    for entry in entries.flatten().filter(|entry| entry.file_name() != ".good") {
        let path = below.join(entry.file_name());
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            references(folder, &path, found);
        } else if path.extension().is_some_and(|extension| REFERENCE_FILES.iter().any(|known| extension == *known)) {
            found.push(path);
        }
    }
}

/// Make the cross-reference files in `to` those in `from`.
fn copy_references(from: &Path, to: &Path) -> io::Result<()> {
    let (mut wanted, mut present) = (Vec::new(), Vec::new());
    references(from, Path::new(""), &mut wanted);
    references(to, Path::new(""), &mut present);
    for name in present.iter().filter(|name| !wanted.contains(name)) {
        remove_if_present(&to.join(name))?;
    }
    for name in wanted {
        if let Some(folder) = name.parent() {
            fs::create_dir_all(to.join(folder))?;
        }
        fs::copy(from.join(&name), to.join(&name))?;
    }
    Ok(())
}

fn trouble(error: &io::Error) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        message: format!("The paper could not be compiled: {error}"),
        file: None,
        line: None,
        context: None,
        place: None,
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

/// A file that the engine names, relative to the main document's folder unless
/// the name is whole.
fn beside(main: &Path, name: &str) -> PathBuf {
    let path = main.parent().unwrap_or(Path::new(".")).join(name.trim_matches('"'));
    let mut tidy = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if tidy.file_name().is_some() => {
                tidy.pop();
            }
            part => tidy.push(part),
        }
    }
    tidy
}

/// A path as it is compared: the engine writes other slashes, and Windows
/// other letters.
fn plain(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text);
    if cfg!(windows) { text.to_lowercase() } else { text.to_owned() }
}

/// The same for a path that the engine wrote in the code page of the system.
fn plain_in_code_page(path: &Path) -> String {
    plain(Path::new(&bytes_as_text(&os::in_code_page(&path.to_string_lossy()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_names_are_matched_to_the_authors_files() {
        let path = if cfg!(windows) { Path::new(r"C:\Papers\One\main.tex") } else { Path::new("/papers/one/main.tex") };
        let absolute = if cfg!(windows) { "c:/papers/one/./main.tex" } else { "/papers/one/./main.tex" };
        let same = |name: &str| plain(&beside(path, name)) == plain(path);
        assert!([absolute, "./main.tex", "main.tex", "../One/main.tex", "\"main.tex\""].into_iter().all(same));
        assert!(!["./sections/main.tex", "../main.tex", "main.aux"].into_iter().any(same));
    }

    #[test]
    fn only_folders_below_the_paper_are_made_for_what_latex_writes() {
        let text = "\\include{afterword}\n\\include{chapters/one}\\include{ parts/two/three }\\include{../else/four}\\include{C:/x/y}";
        let folders = included_folders(text);
        assert_eq!(folders, [PathBuf::from("chapters"), PathBuf::from("parts/two")]);
    }
}
