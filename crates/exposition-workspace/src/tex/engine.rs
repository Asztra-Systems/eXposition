//! Compiling a manuscript with a local LaTeX: its main document with all the
//! files that one reads.
//!
//! LaTeX is started directly, which is the fastest way to new pages. A paper with
//! a bibliography or an index is given to latexmk instead, which then does all of
//! it. What the last run left behind says which it is, so only the first build of
//! such a paper begins with one and goes on with the other. Both work on the same
//! files.
//!
//! The saved files are compiled in place, so relative inputs resolve as the
//! author expects, while everything the engine writes goes to a directory of
//! its own. If one of them changed while the engine ran, nobody can say which
//! version was read, and what the run made is dropped.
//!
//! The desktop and Lemma may both want the same build. Whoever takes the
//! paper's build lock first compiles and writes the outcome down before letting
//! go; the other then finds it there.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::panic::resume_unwind;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use xvc_base::{Family, Leftover};

use super::latex;
use super::latexmk::{self, Needs};
use super::log::{self, LogMessage, LogMessageKind, Severity};
use super::mapping::{SourceSet, map_page};
use super::page::PageView;
use super::pdf::PdfDocument;
use super::synctex::{SyncTex, bytes_as_text};
use super::toolchain::{Compiler, Toolchain};
use crate::builds::{self, BuildOutcome, Input, Known};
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
    pub effort: Effort,
    /// The files that are open, as they are on the screen, for who typesets that.
    /// LaTeX reads what is saved.
    pub texts: Vec<Source>,
}

/// Makes the pages of one paper, one job at a time.
pub trait Typesetter: Send + Sync {
    /// The pages of a job, typeset now unless they are there already, with a number
    /// to compare with [`Self::newest`].
    fn run_numbered(&self, job: &Job, cancel: &CancelFlag) -> (Outcome, Option<i64>);
    /// The number of the newest build, if it was of this job and every file it read
    /// is still as it was. Nothing is typeset to find out.
    fn newest(&self, job: &Job) -> Option<i64>;
    /// The pages of the last good build, for a paper that was opened while it
    /// cannot be typeset.
    fn last_good(&self, job: &Job, cancel: &CancelFlag) -> Option<Arc<Build>>;
    /// The pages of a job to be taken away, or nothing if it was cancelled or if
    /// the paper kept changing.
    fn take(&self, job: &Job, cancel: &CancelFlag) -> io::Result<Option<Taken>>;
    /// Everything that the programs of the newest build said.
    fn said(&self, job: &Job) -> String;
    /// Let go of what is only there to be quick the next time.
    fn rest(&self) {}
}

/// How much of what is there already may be used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effort {
    /// The outcome, if it is known.
    #[default]
    Known,
    /// The files of earlier runs, but LaTeX runs in any case.
    Again,
    /// Nothing.
    Fresh,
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
    /// The pages show a question mark, or lack something, for this reason.
    #[serde(default)]
    pub is_unresolved: bool,
}

impl Diagnostic {
    pub(crate) fn new(severity: Severity, message: impl Into<String>) -> Self {
        let message = message.into();
        Self { severity, message, file: None, line: None, context: None, place: None, is_unresolved: false }
    }
}

/// A place in a file as it was at one time, which can be followed through the
/// edits since.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Place {
    /// Of the whole file.
    pub hash: ContentHash,
    pub offset: usize,
    /// How much of the text it is about, if that is known.
    #[serde(default)]
    pub length: usize,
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

impl Build {
    /// Pages from before the paper was opened.
    pub(crate) fn detached(bytes: Vec<u8>, revision: u64, started: Instant, cancel: &CancelFlag) -> Option<Self> {
        let document = PdfDocument::open(bytes).ok()?;
        let synctex = SyncTex::default();
        let pages = map_pages(&document, &synctex, &SourceSet::new([], &synctex, |_| None), cancel).ok()??;
        let elapsed = started.elapsed();
        Some(Self { revision, sources: Vec::new(), document, pages, warnings: Vec::new(), elapsed, detached: true })
    }
}

pub enum Outcome {
    Built(Arc<Build>),
    Failed(Vec<Diagnostic>),
    /// Cancelled, or the file changed underneath the engine.
    Discarded,
}

/// The pages of a paper as it is now, for someone who takes them away.
pub struct Taken {
    /// The bytes of the PDF. Those of the last good build if this one failed.
    pub pages: Option<Vec<u8>>,
    /// Why there are no pages of this version, if there are none.
    pub errors: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
    /// What the pages are made from, besides the main document. After a failure
    /// this is all that is known to belong to the paper.
    pub inputs: Vec<Input>,
    /// Of the main document that this is about.
    pub main: ContentHash,
    /// For a paper that several compilers could be asked for.
    pub compiler: Option<Compiler>,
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

/// One run of pdfLaTeX or XeLaTeX takes no longer.
const LIMIT: Duration = Duration::from_secs(120);
/// LuaLaTeX first looks through all fonts there are, and latexmk starts several
/// programs.
const LONG_LIMIT: Duration = Duration::from_secs(600);
/// Labels and the table of contents settle within this many runs.
const MAX_PASSES: usize = 4;
/// How often a run is repeated because a file changed under it, or because a
/// folder was missing for what it writes.
const MAX_REPEATS: usize = 24;

/// Compiles one paper, one job at a time in all processes together.
pub struct Engine {
    toolchain: Toolchain,
    /// What else is installed, as recorded with each build.
    tools: String,
    state: Arc<State>,
    paper: PaperId,
    output: PathBuf,
}

const ARGUMENTS: [&str; 5] =
    ["-interaction=nonstopmode", "-file-line-error", "-synctex=1", "-no-shell-escape", "-recorder"];

/// What the next run goes on from. That of the last good run is kept apart: a
/// failed or cancelled run can leave broken files behind, which would break the
/// next run too.
const REFERENCE_FILES: [&str; 11] =
    ["aux", "out", "toc", "lof", "lot", "bbl", "ind", "bcf", "fdb_latexmk", "fls", "deps"];
/// Made by each run. One that is there after it is of this run.
const RESULTS: [&str; 7] = ["pdf", "synctex.gz", "xdv", "log", "blg", "fls", "deps"];
/// All else that LaTeX and its helpers write beside the pages. About references
/// and bookmarks LaTeX says itself when it wants to run once more.
const NO_LISTS: [&str; 17] = [
    "pdf",
    "gz",
    "xdv",
    "log",
    "aux",
    "out",
    "fls",
    "deps",
    "fdb_latexmk",
    "bbl",
    "blg",
    "bcf",
    "xml",
    "idx",
    "ind",
    "ilg",
    "glo",
];
/// Files like these beside a paper are what some other program left there.
const LEFTOVERS: [&str; 14] =
    ["aux", "toc", "lof", "lot", "out", "log", "fls", "fdb_latexmk", "bcf", "blg", "gz", "nav", "snm", "xdv"];
/// Says which compiler the files beside it are of.
const MADE_WITH: &str = "compiler";
/// What latexmk said.
const SAID: &str = "latexmk.txt";

impl Engine {
    pub fn new(toolchain: Toolchain, state: Arc<State>, paper: &Path) -> Self {
        let paper = PaperId::of(paper);
        let output = state.output(&paper);
        let others = ["bibtex", "biber", "makeindex"].map(|name| toolchain.program(name).is_some());
        let tools = format!("{:?} {others:?}", toolchain.latexmk.is_ok());
        Self { toolchain, tools, state, paper, output }
    }

    /// The compiler for a paper with this main document.
    pub fn compiler(&self, source: &str) -> Compiler {
        let chosen = self.state.typesetting(&self.paper).compiler;
        chosen.or_else(|| Compiler::named_in(source)).unwrap_or_default()
    }

    /// Whether this compiler is installed.
    pub fn has(&self, compiler: Compiler) -> bool {
        self.toolchain.program(compiler.program()).is_some()
    }

    /// The compiler and its settings, as recorded with each build.
    fn identity(&self, compiler: Compiler) -> String {
        let program = self.toolchain.program(compiler.program());
        let stamp = program.as_deref().and_then(builds::stamp);
        format!("{program:?} {stamp:?} {ARGUMENTS:?} {}", self.tools)
    }

    /// The pages of a job, compiled now unless they are there already.
    pub fn run(&self, job: &Job, cancel: &CancelFlag) -> Outcome {
        self.run_numbered(job, cancel).0
    }

    /// Only how a job compiles, for someone who does not look at the pages.
    pub fn check(&self, job: &Job, cancel: &CancelFlag) -> BuildOutcome {
        match self.settle(job, cancel) {
            Ok(settled) => settled.outcome,
            Err(error) => BuildOutcome::Failed(vec![trouble(&error)]),
        }
    }

    /// Whether there is nothing to compile.
    pub fn is_current(&self, job: &Job) -> bool {
        self.newest(job).is_some()
    }

    fn pages(&self, job: &Job, cancel: &CancelFlag) -> io::Result<(Outcome, Option<i64>)> {
        let discarded = (Outcome::Discarded, None);
        let started = Instant::now();
        for _ in 0..MAX_PASSES {
            let settled = self.settle(job, cancel)?;
            let warnings = match settled.outcome {
                BuildOutcome::Built { warnings } => warnings,
                BuildOutcome::Failed(errors) => return Ok((Outcome::Failed(errors), settled.number)),
                BuildOutcome::Discarded => return Ok(discarded),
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
                return Ok(discarded);
            };
            let build = Build {
                revision: job.revision,
                sources,
                document: pdf,
                pages,
                warnings,
                elapsed: started.elapsed(),
                detached: false,
            };
            return Ok((Outcome::Built(Arc::new(build)), settled.number));
        }
        Ok(discarded)
    }

    fn file(&self, job: &Job, extension: &str) -> PathBuf {
        self.output.join(format!("{}.{extension}", job.path.file_stem().unwrap_or_default().to_string_lossy()))
    }

    fn good(&self) -> PathBuf {
        self.state.good_output(&self.paper)
    }

    /// The outcome of a job, with the lock under which it holds.
    fn settle(&self, job: &Job, cancel: &CancelFlag) -> io::Result<Settled> {
        fs::create_dir_all(&self.output)?;
        let Some(lock) = Lock::wait(&self.state.build_lock(&self.paper), || cancel.is_cancelled())? else {
            return Ok(Settled { number: None, outcome: BuildOutcome::Discarded, inputs: Vec::new(), lock: None });
        };
        let compiler = self.compiler(&job.source);
        let identity = self.identity(compiler);
        let known = self.state.known_build(&self.paper, job.hash, &identity).map_err(io::Error::other)?;
        match known.filter(|_| job.effort == Effort::Known) {
            None => {}
            Some(Known { outcome: BuildOutcome::Built { .. }, .. }) if !self.file(job, "pdf").is_file() => {}
            Some(Known { number, outcome, inputs }) => {
                trace("build used again", &format!("{:?}", job.hash));
                return Ok(Settled { number: Some(number), outcome, inputs, lock: Some(lock) });
            }
        }
        let number = self.state.build_started(&self.paper, job.hash, &identity).map_err(io::Error::other)?;
        let mut launches = 0;
        let compiled = self.compile(job, compiler, cancel, &mut launches);
        let discarded = (BuildOutcome::Discarded, Vec::new());
        let (ended, inputs) = compiled.as_ref().unwrap_or(&discarded);
        self.state.build_ended(number, launches, ended, inputs).map_err(io::Error::other)?;
        let (outcome, inputs) = compiled?;
        Ok(Settled { number: Some(number), outcome, inputs, lock: Some(lock) })
    }

    /// Compile until the references settle. The inputs are those of the last
    /// run, and each is certain to have been read as it is recorded.
    fn compile(
        &self,
        job: &Job,
        compiler: Compiler,
        cancel: &CancelFlag,
        launches: &mut u32,
    ) -> io::Result<(BuildOutcome, Vec<Input>)> {
        let discarded = || Ok((BuildOutcome::Discarded, Vec::new()));
        let unchanged = || fs::read(&job.path).is_ok_and(|bytes| ContentHash::of(&bytes) == job.hash);
        let output = |extension: &str| self.file(job, extension);
        if self.toolchain.program(compiler.program()).is_none() {
            let place = self.toolchain.bin_dir.display();
            let message = format!("This paper is typeset with {}, which is not in {place}.", compiler.name());
            return Ok((BuildOutcome::Failed(vec![Diagnostic::new(Severity::Error, message)]), Vec::new()));
        }
        let mut has_earlier = self.prepare(job, compiler, job.effort == Effort::Fresh)?;

        // What the files that will be read are like before they are.
        let mut before: HashMap<PathBuf, Input> = HashMap::new();
        for path in self.read_files(job).0 {
            before.insert(path.clone(), Input::of(&path));
        }
        let mut needs = self.needs(job);
        let (mut pass, mut repeats) = (1, 0);
        let mut came = HashSet::new();
        let (messages, inputs, missed, left_out) = loop {
            if cancel.is_cancelled() || !unchanged() || repeats > MAX_REPEATS {
                return discarded();
            }
            for stale in RESULTS {
                remove_if_present(&output(stale))?;
            }
            remove_if_present(&self.output.join(SAID))?;
            let began = SystemTime::now();
            let lists = self.lists(job);
            let has_latexmk = needs.can_be_met(&self.toolchain);
            let ran = self.typeset(job, compiler, has_latexmk.then_some(needs), cancel)?;
            let said = fs::read(self.output.join(SAID)).unwrap_or_default();
            let said = String::from_utf8_lossy(&said);
            let programs = latexmk::runs(&said);
            *launches += if has_latexmk { programs.len() as u32 } else { 1 };
            if has_latexmk {
                trace("latexmk ran", &programs.join(" "));
            }
            let Some(succeeded) = ran else { return discarded() };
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
            let (read, missed) = self.read_files(job);
            let mut inputs: Vec<Input> = read.iter().map(|path| Input::of(path)).collect();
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
            let absent = absent.chain(missed.iter().cloned());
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
            let left_out: Vec<String> = log::missing_includes(&printed).into_iter().map(str::to_owned).collect();
            if !succeeded || !output("pdf").is_file() {
                let errors = self.errors(&messages, job, compiler, [&printed, &said]);
                // What an earlier version left behind can break this one, such as
                // the bibliography that another package made.
                if has_earlier && !errors.iter().any(is_in_the_text) {
                    trace("build repeated", "without the files of earlier ones");
                    self.prepare(job, compiler, true)?;
                    (has_earlier, needs, pass) = (false, Needs::default(), 1);
                    continue;
                }
                let errors = located(errors, job, &inputs);
                return Ok((BuildOutcome::Failed(errors), inputs));
            }
            needs = self.needs(job);
            if has_latexmk {
                break (messages, inputs, missed, left_out);
            }
            if needs.can_be_met(&self.toolchain) {
                continue;
            }
            // The log says when labels moved, but not when a list did that was
            // read before it was written anew.
            if pass == MAX_PASSES || !log::rerun_requested(&printed) && self.lists(job) == lists {
                break (messages, inputs, missed, left_out);
            }
            pass += 1;
        };
        self.keep(job, compiler)?;
        let missed = missed.iter().filter(|path| path.extension().is_some_and(|extension| extension == "bib"));
        let folder = job.path.parent().unwrap_or(Path::new("."));
        let missed = missed
            .map(|path| format!("The bibliography file {} was not found.", crate::project::relative(folder, path)));
        let missed = missed.chain(left_out.iter().map(|name| format!("{name} was not found, so it is left out.")));
        let lacks = |message| Diagnostic { is_unresolved: true, ..Diagnostic::new(Severity::Warning, message) };
        let mut warnings: Vec<Diagnostic> = needs.unmet(&self.toolchain).into_iter().chain(missed).map(lacks).collect();
        warnings.extend(located(self.warnings(&messages, job), job, &inputs));
        Ok((BuildOutcome::Built { warnings }, inputs))
    }

    /// Leave in the folder for what is generated only what this compiler can go on
    /// from. Returns whether there is something.
    fn prepare(&self, job: &Job, compiler: Compiler, is_fresh: bool) -> io::Result<bool> {
        let is_usable = |folder: &Path| {
            let made = fs::read_to_string(folder.join(MADE_WITH));
            // The first versions had only this one.
            made.as_deref().unwrap_or(Compiler::PdfLatex.program()) == compiler.program()
        };
        if is_fresh || !is_usable(&self.output) {
            clear(&self.output)?;
        }
        fs::write(self.output.join(MADE_WITH), compiler.program())?;
        let good = self.good();
        copy_references((!is_fresh && is_usable(&good)).then_some(good.as_path()), &self.output)?;
        // latexmk tells versions of a file apart by size and second. Whatever is
        // written from now on is newer than this.
        let mut names = Vec::new();
        references(&self.output, Path::new(""), &mut names);
        for name in &names {
            let file = fs::File::options().write(true).open(self.output.join(name))?;
            file.set_modified(UNIX_EPOCH + Duration::from_secs(946_684_800))?;
        }
        for folder in included_folders(&job.source) {
            fs::create_dir_all(self.output.join(folder))?;
        }
        Ok(!names.is_empty())
    }

    /// What the last run wants from other programs.
    fn needs(&self, job: &Job) -> Needs {
        let text = |extension: &str| {
            let bytes = fs::read(self.file(job, extension)).unwrap_or_default();
            String::from_utf8_lossy(&bytes).into_owned()
        };
        Needs::of(&job.path, &text("aux"), &text("fls"))
    }

    /// What LaTeX wrote for itself to read the next time: the tables of contents,
    /// of figures and of whatever else a package or an author has a table of.
    fn lists(&self, job: &Job) -> BTreeMap<OsString, ContentHash> {
        let stem = job.path.file_stem().unwrap_or_default();
        let entries = fs::read_dir(&self.output).into_iter().flatten().flatten().map(|entry| entry.path());
        let is_list = |path: &PathBuf| {
            let kind = path.extension().unwrap_or_default().to_string_lossy();
            path.file_stem() == Some(stem) && !NO_LISTS.contains(&&*kind) && path.is_file()
        };
        let read = |path: PathBuf| Some((path.file_name()?.to_owned(), ContentHash::of(&fs::read(&path).ok()?)));
        entries.filter(is_list).filter_map(read).collect()
    }

    /// The author's files besides the main document that the last run read, and
    /// those that latexmk looked for in vain. What LaTeX records says nothing of
    /// what BibTeX and Biber read.
    fn read_files(&self, job: &Job) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let text = |extension: &str| {
            let bytes = fs::read(self.file(job, extension)).unwrap_or_default();
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let mine = |names: Vec<String>| {
            let mut paths: Vec<PathBuf> = names.iter().map(|name| beside(&job.path, name)).collect();
            paths.retain(|path| self.is_authored(path, job) && plain(path) != plain(&job.path));
            paths
        };
        let recorded = text("fls").lines().filter_map(|line| line.strip_prefix("INPUT ")).map(str::to_owned).collect();
        let mut read = mine(recorded);
        let (listed, missed) = mine(latexmk::dependencies(&text("deps"))).into_iter().partition(|path| path.is_file());
        read.extend::<Vec<PathBuf>>(listed);
        read.sort();
        read.dedup_by(|a, b| plain(a) == plain(b));
        (read, missed)
    }

    /// Whether a file belongs to the author, and not to the TeX distribution or
    /// to what is generated here.
    fn is_authored(&self, path: &Path, job: &Job) -> bool {
        if plain(path).starts_with(&plain(&self.output)) {
            return false;
        }
        let folder = job.path.parent().unwrap_or(Path::new("."));
        let is_elsewhere = || self.toolchain.owns(path) || os::is_of_the_system(path);
        plain(path).starts_with(&format!("{}/", plain(folder))) || !is_elsewhere()
    }

    /// Run LaTeX once, or latexmk if it is told what is needed. Returns whether it
    /// succeeded, or `None` when it was cancelled.
    fn typeset(
        &self,
        job: &Job,
        compiler: Compiler,
        needs: Option<Needs>,
        cancel: &CancelFlag,
    ) -> io::Result<Option<bool>> {
        let mut command = match (needs, &self.toolchain.latexmk) {
            (Some(needs), Ok(latexmk)) => {
                let paths = (job.path.as_path(), self.output.as_path());
                let mut command = latexmk.command(&self.toolchain, compiler, needs, &ARGUMENTS, paths)?;
                let said = fs::File::create(self.output.join(SAID))?;
                command.stdout(said.try_clone()?).stderr(said);
                command
            }
            _ => {
                let program = self.toolchain.program(compiler.program());
                let mut command = Command::new(program.ok_or_else(|| io::Error::other("the compiler is gone"))?);
                command.args(ARGUMENTS).arg(format!("-output-directory={}", self.output.display()));
                command.arg(job.path.file_name().unwrap_or_default()).stdout(Stdio::null()).stderr(Stdio::null());
                command
            }
        };
        command.current_dir(job.path.parent().unwrap_or(Path::new("."))).stdin(Stdio::null());
        let limit = if needs.is_some() || compiler == Compiler::LuaLatex { LONG_LIMIT } else { LIMIT };
        self.restrict_environment(&mut command);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let started = Instant::now();
        // Ends with this process, together with what it started.
        let family = Family::new(Leftover::End)?;
        let mut child = command.spawn()?;
        trace("compiler", &format!("{} {:?}", child.id(), job.hash));
        if let Err(error) = family.adopt(&child) {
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
            let timed_out = started.elapsed() > limit;
            if timed_out || cancel.is_cancelled() {
                family.end();
                child.kill()?;
                child.wait()?;
                let minutes = limit.as_secs() / 60;
                return if timed_out {
                    Err(io::Error::other(format!("it took longer than {minutes} minutes")))
                } else {
                    Ok(None)
                };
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
        if let Ok(joined) = std::env::join_paths(&path) {
            command.env("PATH", joined);
        }
        if cfg!(windows) {
            // XeLaTeX starts another program by way of the command line. Neither
            // is to be looked for in the folder of the paper first.
            command.env("COMSPEC", path[1].join("cmd.exe")).env("NoDefaultCurrentDirectoryInExePath", "1");
        }
        for name in INHERITED {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        // Keeps file names and messages in the log on one line.
        command.env("max_print_line", "1000").env("error_line", "254").env("half_error_line", "238");
    }

    /// Put aside what a later failure would overwrite.
    fn keep(&self, job: &Job, compiler: Compiler) -> io::Result<()> {
        let good = self.good();
        fs::create_dir_all(&good)?;
        let pages = self.file(job, "pdf");
        fs::copy(&pages, good.join(pages.file_name().unwrap_or_default()))?;
        fs::write(good.join(MADE_WITH), compiler.program())?;
        copy_references(Some(&self.output), &good)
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
            is_unresolved: matches!(
                message.kind,
                LogMessageKind::UndefinedReference | LogMessageKind::UndefinedCitation
            ),
        }
    }

    /// What went wrong in LaTeX, or else in the bibliography, or else whatever
    /// was said last.
    fn errors(
        &self,
        messages: &[LogMessage],
        job: &Job,
        compiler: Compiler,
        [printed, said]: [&str; 2],
    ) -> Vec<Diagnostic> {
        let mut errors: Vec<Diagnostic> =
            messages.iter().filter(|m| m.severity == Severity::Error).map(|m| self.diagnostic(m, job)).collect();
        if errors.is_empty() {
            let log = fs::read(self.file(job, "blg")).unwrap_or_default();
            errors.extend(latexmk::complaints(&String::from_utf8_lossy(&log)).into_iter().map(|complaint| {
                let place = complaint.place.map(|(file, line)| (beside(&job.path, &file), line));
                let place = place.filter(|(file, _)| self.is_authored(file, job) && file.is_file());
                let message = format!("Bibliography: {}", complaint.message);
                let (file, line) = place.unzip();
                Diagnostic { file, line, ..Diagnostic::new(Severity::Error, message) }
            }));
        }
        errors.dedup();
        if errors.is_empty() {
            // latexmk sums up what failed before it says what else could be done.
            let failed = said.lines().skip_while(|line| !line.starts_with("Collected error summary")).nth(1);
            let last = failed.or_else(|| printed.lines().rev().find(|line| !line.trim().is_empty()));
            // TeX Live does not find its own files then, whichever name is used.
            let place = fs::canonicalize(&self.toolchain.bin_dir).unwrap_or_default().display().to_string();
            let message = match last {
                None if !place.is_ascii() => format!(
                    "{} did not start. LaTeX is installed in {}, and TeX Live only works in a folder with plain \
                     letters from A to Z.",
                    compiler.name(),
                    place.trim_start_matches(r"\\?\"),
                ),
                last => {
                    let last = last.unwrap_or("it wrote no log").trim();
                    format!("{} stopped without producing pages: {last}", compiler.name())
                }
            };
            errors.push(Diagnostic::new(Severity::Error, message));
        }
        errors
    }

    fn warnings(&self, messages: &[LogMessage], job: &Job) -> Vec<Diagnostic> {
        let is_said = |m: &&LogMessage| !matches!(m.kind, LogMessageKind::BadBox | LogMessageKind::MissingCharacter);
        let warnings = messages.iter().filter(|m| m.severity == Severity::Warning).filter(is_said);
        left_out(messages).into_iter().chain(warnings.map(|m| self.diagnostic(m, job))).collect()
    }
}

impl Typesetter for Engine {
    fn run_numbered(&self, job: &Job, cancel: &CancelFlag) -> (Outcome, Option<i64>) {
        self.pages(job, cancel).unwrap_or_else(|error| (Outcome::Failed(vec![trouble(&error)]), None))
    }

    fn newest(&self, job: &Job) -> Option<i64> {
        let identity = self.identity(self.compiler(&job.source));
        Some(self.state.known_build(&self.paper, job.hash, &identity).ok()??.number)
    }

    fn last_good(&self, job: &Job, cancel: &CancelFlag) -> Option<Arc<Build>> {
        let started = Instant::now();
        let kept = self.good().join(self.file(job, "pdf").file_name()?);
        let lock = Lock::wait(&self.state.build_lock(&self.paper), || cancel.is_cancelled()).ok()??;
        let bytes = fs::read(kept).ok()?;
        drop(lock);
        Build::detached(bytes, job.revision, started, cancel).map(Arc::new)
    }

    fn take(&self, job: &Job, cancel: &CancelFlag) -> io::Result<Option<Taken>> {
        let compiler = self.compiler(&job.source);
        let settled = self.settle(job, cancel)?;
        let mut inputs = settled.inputs;
        let read = |path: &Path| crate::files::retry(|| fs::read(path));
        let (pages, errors, warnings) = match settled.outcome {
            BuildOutcome::Built { warnings } => (Some(read(&self.file(job, "pdf"))?), Vec::new(), warnings),
            BuildOutcome::Failed(errors) => {
                let known = self.state.last_good_inputs(&self.paper).map_err(io::Error::other)?;
                let is_new = |input: &Input| inputs.iter().all(|other| plain(other.path()) != plain(input.path()));
                let more: Vec<Input> = known.iter().map(|input| Input::of(input.path())).filter(is_new).collect();
                inputs.extend(more);
                let kept = self.good().join(self.file(job, "pdf").file_name().unwrap_or_default());
                (read(&kept).ok(), errors, Vec::new())
            }
            BuildOutcome::Discarded => return Ok(None),
        };
        // One that LaTeX found beside the paper is made again by whoever compiles it.
        let is_left = |path: &Path| path.extension().is_some_and(|kind| LEFTOVERS.iter().any(|known| kind == *known));
        inputs.retain(|input| input.is_there() && !is_left(input.path()));
        Ok(Some(Taken { pages, errors, warnings, inputs, main: job.hash, compiler: Some(compiler) }))
    }

    fn said(&self, job: &Job) -> String {
        let parts = [self.output.join(SAID), self.file(job, "blg"), self.file(job, "log")];
        let parts = parts.iter().filter_map(|path| {
            let text = fs::read(path).ok()?;
            let name = path.file_name()?.to_string_lossy();
            Some(format!("── {name} ──\n\n{}\n", String::from_utf8_lossy(&text).replace('\r', "")))
        });
        parts.collect::<Vec<_>>().join("\n")
    }
}

/// Whether an error is certainly about what the author wrote, and not about a file
/// that an earlier run left behind.
fn is_in_the_text(error: &Diagnostic) -> bool {
    const PLAIN: [&str; 6] = [
        "Missing ",
        "Extra ",
        "Misplaced ",
        "LaTeX Error: Environment ",
        "LaTeX Error: \\begin{",
        "LaTeX Error: File `",
    ];
    let unknown = error.message.strip_prefix("Undefined control sequence ").and_then(|name| name.strip_suffix('.'));
    let is_there = |name| error.context.as_deref().is_some_and(|text| text.ends_with(name));
    let is_plain = PLAIN.iter().any(|start| error.message.starts_with(start));
    error.file.is_some() && (is_plain || unknown.is_some_and(is_there))
}

/// The characters that are not on the pages since a font does not have them. LaTeX
/// says so in its log only, once for each time.
fn left_out(messages: &[LogMessage]) -> Vec<Diagnostic> {
    const SHOWN: usize = 12;
    let mut fonts: Vec<(String, Vec<String>)> = Vec::new();
    for message in messages.iter().filter(|m| m.kind == LogMessageKind::MissingCharacter) {
        let Some((character, font)) = log::missing_character(&message.message) else { continue };
        match fonts.iter_mut().find(|(known, _)| *known == font) {
            Some((_, characters)) if characters.contains(&character) => {}
            Some((_, characters)) => characters.push(character),
            None => fonts.push((font, vec![character])),
        }
    }
    let told = |(font, characters): (String, Vec<String>)| {
        let more = if characters.len() > SHOWN { " and more" } else { "" };
        let list = characters.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(" ");
        let message = format!("Left out, since the font {font} has no such characters: {list}{more}");
        Diagnostic { is_unresolved: true, ..Diagnostic::new(Severity::Warning, message) }
    };
    fonts.into_iter().map(told).collect()
}

/// An outcome with what the build read, and the lock under which it holds.
struct Settled {
    number: Option<i64>,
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
            message.place = Some(Place { hash: *hash, offset: before.map(str::len).sum(), length: 0 });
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

/// Empty the folder for what is generated, except for the last good build.
fn clear(output: &Path) -> io::Result<()> {
    for entry in fs::read_dir(output)?.flatten().filter(|entry| entry.file_name() != ".good") {
        let path = entry.path();
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        let removed = files::retry(|| if is_folder { fs::remove_dir_all(&path) } else { fs::remove_file(&path) });
        removed.map_err(|error| io::Error::new(error.kind(), format!("{} is in use. {error}", path.display())))?;
    }
    Ok(())
}

/// Make the cross-reference files in `to` those in `from`, or remove them.
fn copy_references(from: Option<&Path>, to: &Path) -> io::Result<()> {
    let (mut wanted, mut present) = (Vec::new(), Vec::new());
    if let Some(from) = from {
        references(from, Path::new(""), &mut wanted);
    }
    references(to, Path::new(""), &mut present);
    for name in present.iter().filter(|name| !wanted.contains(name)) {
        remove_if_present(&to.join(name))?;
    }
    for (from, name) in from.into_iter().flat_map(|from| wanted.iter().map(move |name| (from, name))) {
        if let Some(folder) = name.parent() {
            fs::create_dir_all(to.join(folder))?;
        }
        fs::copy(from.join(name), to.join(name))?;
    }
    Ok(())
}

pub(crate) fn trouble(error: &io::Error) -> Diagnostic {
    Diagnostic::new(Severity::Error, format!("The paper could not be compiled: {error}"))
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
