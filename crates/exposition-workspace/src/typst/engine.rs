//! Making the pages of a Typst paper from the text on the screen.
//!
//! What goes to the program is all text that is open, so that pages, places and
//! messages are about that text and nothing else can get in between. The files
//! that are not open it reads from the disk, and it says what was in them. If one
//! of them is something else by the time it is looked at here, the answer is
//! dropped and asked for once more.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::names;
use super::process::{Program, Reply};
use super::wire::{self, Answer, Glyphs, Question, Reader, Sheet};
use crate::builds::{Input, read_paths};
use crate::files::{self, ContentHash};
use crate::os;
use crate::project::{is_within, relative};
use crate::rehearsal::trace;
use crate::server::hold;
use crate::state::{PaperId, State};
use crate::tex::engine::trouble;
use crate::tex::latex::{Construct, Mode};
use crate::tex::mapping::{GlyphTarget, MappingStats, PageMapping, UnmappedReason};
use crate::tex::page::{Packed, PageView};
use crate::tex::pdf::{PageGlyph, PdfDocument};
use crate::tex::{
    Build, CancelFlag, Diagnostic, Effort, Job, Outcome, PageRect, Place, Severity, Source, SourceSpan, Taken,
    Typesetter,
};

/// How often to ask again because a file changed meanwhile.
const REPEATS: usize = 4;

/// Where a file came from that the pages are made of.
#[derive(Clone, Debug)]
enum Origin {
    /// It was open. Its text had this hash, as it would be on disk.
    Screen(ContentHash),
    Disk(Input),
}

impl Origin {
    fn hash(&self) -> Option<ContentHash> {
        match self {
            Self::Screen(hash) => Some(*hash),
            Self::Disk(input) => input.hash(),
        }
    }

    /// Whether the file still is what it was, with these texts open.
    fn is_current(&self, path: &Path, texts: &[Source]) -> bool {
        match (texts.iter().find(|open| is_same(&open.path, path)), self) {
            (Some(open), _) => self.hash() == Some(open.hash),
            (None, Self::Disk(input)) => Input::of(path) == *input,
            (None, Self::Screen(hash)) => Input::known(path, *hash).is_some(),
        }
    }
}

/// The newest build, and what it was made of.
struct Last {
    number: i64,
    main: PathBuf,
    files: Vec<(PathBuf, Origin)>,
    pdf: Option<Arc<Vec<u8>>>,
    errors: Vec<Diagnostic>,
    warnings: Vec<Diagnostic>,
    said: String,
    /// The pages are kept for the next time the paper is opened.
    is_kept: bool,
}

impl Last {
    fn is_current(&self, job: &Job) -> bool {
        is_same(&self.main, &job.path) && self.files.iter().all(|(path, origin)| origin.is_current(path, &job.texts))
    }
}

pub struct Engine {
    root: PathBuf,
    /// The pages of the last good build.
    kept: PathBuf,
    program: Mutex<Program>,
    last: Mutex<Option<Last>>,
    /// The files of the project that the last good build read, without the main document.
    good: Mutex<Vec<PathBuf>>,
    /// Where the same are written down.
    read: PathBuf,
    /// The texts of files that are not open, by what was in them.
    texts: Mutex<HashMap<ContentHash, Arc<str>>>,
    count: Mutex<i64>,
}

fn is_same(one: &Path, other: &Path) -> bool {
    one == other || one.to_string_lossy().to_lowercase() == other.to_string_lossy().to_lowercase() && cfg!(windows)
}

impl Engine {
    /// `folder` is that of the project, which is where a path with a slash before
    /// it counts from. A paper outside of it has its own folder.
    pub fn new(program: PathBuf, state: &State, folder: Option<&Path>, paper: &Path) -> Self {
        let own = paper.parent().unwrap_or(Path::new("."));
        let root = folder.filter(|folder| is_within(folder, paper)).unwrap_or(own);
        let name = Path::new(paper.file_stem().unwrap_or_default()).with_extension("pdf");
        let (id, read) = (PaperId::of(paper), state.read_by(&PaperId::of(paper)));
        Self {
            root: root.to_path_buf(),
            kept: state.good_output(&id).join(name),
            program: Mutex::new(Program::new(program)),
            last: Mutex::default(),
            good: Mutex::new(read_paths(&read)),
            read,
            texts: Mutex::default(),
            count: Mutex::default(),
        }
    }

    /// The process that is at work, if there is one.
    pub fn process(&self) -> Option<u32> {
        hold(&self.program).id()
    }

    fn make(&self, job: &Job, cancel: &CancelFlag) -> io::Result<(Outcome, Option<i64>)> {
        let started = Instant::now();
        for turn in 0..REPEATS {
            let question = self.question(job, job.effort > Effort::Known || turn > 0);
            let answer = {
                let mut program = hold(&self.program);
                if job.effort == Effort::Fresh && turn == 0 {
                    program.end();
                }
                match program.ask(question, cancel)? {
                    Reply::Answer(answer) => *answer,
                    Reply::Dropped => return Ok((Outcome::Discarded, None)),
                }
            };
            let received = started.elapsed();
            let Some(known) = self.known(job, &answer) else {
                trace("typst asked again", "a file changed meanwhile");
                continue;
            };
            let number = {
                let mut count = hold(&self.count);
                *count += 1;
                *count
            };
            let outcome = self.outcome(job, answer, &known, number, started)?;
            trace(
                "typst answered",
                &format!("in {} ms, read in {} ms", received.as_millis(), started.elapsed().as_millis()),
            );
            return Ok((outcome, Some(number)));
        }
        Ok((Outcome::Discarded, None))
    }

    fn question(&self, job: &Job, is_fresh: bool) -> Question {
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let mut texts: Vec<(String, String)> =
            job.texts.iter().map(|open| (text(&open.path), open.text.to_string())).collect();
        if job.texts.iter().all(|open| !is_same(&open.path, &job.path)) {
            texts.push((text(&job.path), job.source.to_string()));
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Question {
            number: 0,
            root: text(&self.root),
            main: text(&job.path),
            texts,
            ahead: os::ahead_of_utc(now.as_millis() as u64),
            is_fresh,
        }
    }

    /// What the files of an answer were, or nothing if one is not that any more.
    fn known(&self, job: &Job, answer: &Answer) -> Option<Vec<(PathBuf, Origin)>> {
        let given = |path: &Path| match is_same(path, &job.path) {
            true => Some(job.hash),
            false => job.texts.iter().find(|open| is_same(&open.path, path)).map(|open| open.hash),
        };
        let read = |file: &wire::File| {
            let path = PathBuf::from(&file.path);
            let origin = match (given(&path), file.hash) {
                (Some(hash), _) => Origin::Screen(hash),
                (None, Some(hash)) => Origin::Disk(Input::known(&path, ContentHash::from(hash))?),
                (None, None) => {
                    let input = Input::of(&path);
                    // It may have come since it was looked for.
                    if file.is_missing && input.is_there() && path.is_file() {
                        return None;
                    }
                    Origin::Disk(input)
                }
            };
            Some((path, origin))
        };
        answer.files.iter().map(read).collect()
    }

    fn outcome(
        &self,
        job: &Job,
        answer: Answer,
        known: &[(PathBuf, Origin)],
        number: i64,
        started: Instant,
    ) -> io::Result<Outcome> {
        // The main document first, then every other text that something is from.
        let mut sources = vec![Source { path: job.path.clone(), text: job.source.clone(), hash: job.hash }];
        let mut places: Vec<Option<usize>> = vec![None; known.len()];
        for (at, (path, origin)) in known.iter().enumerate() {
            if is_same(path, &job.path) {
                places[at] = Some(0);
            } else if let Some(text) = self.text_of(job, path, origin) {
                places[at] = Some(sources.len());
                sources.push(Source { path: path.clone(), text, hash: origin.hash().unwrap_or(job.hash) });
            }
        }
        let mut problems: Vec<Diagnostic> =
            answer.problems.iter().map(|said| diagnostic(said, &sources, &places)).collect();
        // A font that is not there is said wherever it is asked for. It is one thing that is missing.
        let mut lacking = HashSet::new();
        for said in problems.iter_mut().filter(|said| said.is_unresolved) {
            said.is_unresolved = lacking.insert(said.message.clone());
        }
        let (errors, warnings): (Vec<_>, Vec<_>) =
            problems.into_iter().partition(|said| said.severity == Severity::Error);
        let said = self.report(&answer, &errors, &warnings);
        let mut last = Last {
            number,
            main: job.path.clone(),
            files: known.to_vec(),
            pdf: None,
            errors: errors.clone(),
            warnings: warnings.clone(),
            said,
            is_kept: false,
        };
        let Some(pages) = answer.pages.filter(|_| errors.is_empty()) else {
            hold(&self.last).replace(last);
            return Ok(Outcome::Failed(errors));
        };
        let pdf = Arc::new(pages.pdf);
        let document = PdfDocument::open(pdf.to_vec()).map_err(io::Error::other)?;
        let places: Arc<[Option<usize>]> = places.into();
        let views = pages.sheets.into_iter().enumerate();
        let views = views.map(|(page, sheet)| view(page, sheet, &places)).collect::<Vec<_>>();
        if document.page_count() != views.len() {
            return Err(io::Error::other("the pages and their glyphs do not belong together"));
        }
        last.pdf = Some(pdf);
        self.note_read(&last);
        hold(&self.last).replace(last);
        Ok(Outcome::Built(Arc::new(Build {
            revision: job.revision,
            sources,
            document,
            pages: views,
            warnings,
            elapsed: started.elapsed(),
            detached: false,
        })))
    }

    fn text_of(&self, job: &Job, path: &Path, origin: &Origin) -> Option<Arc<str>> {
        if let Some(open) = job.texts.iter().find(|open| is_same(&open.path, path)) {
            return Some(open.text.clone());
        }
        let is_text = ["typ", "bib", "yml", "yaml"];
        path.extension().filter(|kind| is_text.iter().any(|text| kind.eq_ignore_ascii_case(text)))?;
        let hash = origin.hash()?;
        let mut texts = hold(&self.texts);
        if let Some(text) = texts.get(&hash) {
            return Some(text.clone());
        }
        let file = files::load(path).ok().filter(|file| file.hash == hash)?;
        let text: Arc<str> = Arc::from(file.text);
        // As many as a paper has files, and some that were changed since.
        const MOST: usize = 512;
        if texts.len() >= MOST {
            texts.clear();
        }
        texts.insert(hash, text.clone());
        Some(text)
    }

    fn report(&self, answer: &Answer, errors: &[Diagnostic], warnings: &[Diagnostic]) -> String {
        let [layout, pdf, map] = answer.spent;
        let mut said = format!("Typst: layout {layout:.1} ms, PDF {pdf:.1} ms, places of the glyphs {map:.1} ms\n");
        let place = |one: &Diagnostic| match (&one.file, one.line) {
            (Some(file), Some(line)) => format!("{}:{line}: ", relative(&self.root, file)),
            _ => String::new(),
        };
        for (kind, one) in errors.iter().map(|one| ("error", one)).chain(warnings.iter().map(|one| ("warning", one))) {
            said += &format!("\n{}{kind}: {}\n", place(one), one.message);
        }
        if !answer.packages.is_empty() {
            said += &format!("\nPackages: {}\n", answer.packages.join(", "));
        }
        said + "\nFiles:\n"
            + &answer
                .files
                .iter()
                .map(|file| {
                    let missing = if file.is_missing { " (not there)" } else { "" };
                    format!("  {}{missing}\n", relative(&self.root, Path::new(&file.path)))
                })
                .collect::<String>()
    }

    /// The files that a build which failed may not have got to: those of the last good
    /// one, and those that the sources name. There can be more. Nothing outside of the
    /// project is taken because a text names it.
    fn unread(&self, main: &Path, inputs: &[Input]) -> Vec<Input> {
        let real = fs::canonicalize(&self.root).ok();
        let is_own = |path: &PathBuf| {
            real.as_ref().zip(fs::canonicalize(path).ok()).is_some_and(|(real, path)| path.starts_with(real))
        };
        let named = names::read_by(&self.root, main).into_iter().filter(is_own);
        let good = hold(&self.good).clone();
        let mut found: Vec<Input> = Vec::new();
        for path in good.into_iter().chain(named).filter(|path| path.is_file()) {
            let is_known = |input: &Input| is_same(input.path(), &path);
            if !is_same(main, &path) && !inputs.iter().any(is_known) && !found.iter().any(is_known) {
                found.push(Input::of(&path));
            }
        }
        found
    }

    /// Write down what a good build read, unless it is what the one before did.
    fn note_read(&self, last: &Last) {
        let is_own = |path: &&PathBuf| is_within(&self.root, path) && !is_same(path, &last.main);
        let read: Vec<PathBuf> = last.files.iter().map(|(path, _)| path).filter(is_own).cloned().collect();
        let mut good = hold(&self.good);
        if *good == read && self.read.is_file() {
            return;
        }
        let written = serde_json::to_vec(&read).map_err(io::Error::from).and_then(|list| {
            fs::create_dir_all(self.read.parent().unwrap_or(Path::new(".")))?;
            files::retry(|| fs::write(&self.read, &list))
        });
        if let Err(error) = written {
            trace("typst trouble", &error.to_string());
        }
        *good = read;
    }

    /// Keep the pages for when the paper is opened again, once all they are made of
    /// is saved.
    fn keep(&self, last: &mut Last) {
        let is_saved = |(path, origin): &(PathBuf, Origin)| match origin {
            Origin::Screen(hash) => Input::known(path, *hash).is_some(),
            Origin::Disk(_) => true,
        };
        let Some(pdf) = last.pdf.as_ref().filter(|_| !last.is_kept && last.files.iter().all(is_saved)) else { return };
        let written = fs::create_dir_all(self.kept.parent().unwrap_or(Path::new(".")))
            .and_then(|()| files::retry(|| fs::write(&self.kept, &**pdf)));
        last.is_kept = written.is_ok();
    }
}

impl Typesetter for Engine {
    fn run_numbered(&self, job: &Job, cancel: &CancelFlag) -> (Outcome, Option<i64>) {
        self.make(job, cancel).unwrap_or_else(|error| {
            trace("typst trouble", &error.to_string());
            (Outcome::Failed(vec![trouble(&error)]), None)
        })
    }

    fn newest(&self, job: &Job) -> Option<i64> {
        let mut last = hold(&self.last);
        let last = last.as_mut().filter(|last| last.is_current(job))?;
        self.keep(last);
        Some(last.number)
    }

    fn last_good(&self, job: &Job, cancel: &CancelFlag) -> Option<Arc<Build>> {
        let started = Instant::now();
        Build::detached(fs::read(&self.kept).ok()?, job.revision, started, cancel).map(Arc::new)
    }

    /// Everything is saved, so what is on the screen is what is on disk.
    fn take(&self, job: &Job, cancel: &CancelFlag) -> io::Result<Option<Taken>> {
        let is_there = hold(&self.last).as_ref().is_some_and(|last| last.is_current(job));
        if !is_there && matches!(self.make(job, cancel)?.0, Outcome::Discarded) {
            return Ok(None);
        }
        let last = hold(&self.last);
        let Some(last) = last.as_ref().filter(|last| last.is_current(job)) else { return Ok(None) };
        let mut inputs = Vec::new();
        for (path, origin) in last.files.iter().filter(|(path, _)| !is_same(path, &job.path)) {
            match origin {
                Origin::Disk(input) => inputs.extend((input.is_there() && path.is_file()).then(|| input.clone())),
                Origin::Screen(hash) => match Input::known(path, *hash) {
                    Some(input) => inputs.push(input),
                    // It is not saved after all.
                    None => return Ok(None),
                },
            }
        }
        if !last.errors.is_empty() {
            inputs.extend(self.unread(&job.path, &inputs));
        }
        let pages = match &last.pdf {
            Some(pdf) => Some(pdf.to_vec()),
            None => fs::read(&self.kept).ok(),
        };
        let (errors, warnings) = (last.errors.clone(), last.warnings.clone());
        Ok(Some(Taken { pages, errors, warnings, inputs, main: job.hash, compiler: None }))
    }

    fn said(&self, _: &Job) -> String {
        hold(&self.last).as_ref().map(|last| last.said.clone()).unwrap_or_default()
    }

    fn rest(&self) {
        hold(&self.program).end();
        hold(&self.texts).clear();
    }
}

/// What the compiler said, as a sentence with its advice.
fn diagnostic(said: &wire::Problem, sources: &[Source], places: &[Option<usize>]) -> Diagnostic {
    let severity = if said.is_error { Severity::Error } else { Severity::Warning };
    let mut message = sentence(&said.text);
    for hint in &said.hints {
        let end = if message.ends_with(['.', '!', '?', ':']) { "" } else { "." };
        message = format!("{message}{end} {}", sentence(hint));
    }
    let mut found = Diagnostic::new(severity, message);
    // The pages are there but do not look as they were meant to.
    found.is_unresolved = !said.is_error
        && ["unknown font family", "layout did not converge"].iter().any(|start| said.text.starts_with(start));
    if let Some((source, start, end)) = said.place.and_then(|(file, start, end)| {
        Some((&sources[places.get(file as usize).copied()??], start as usize, end as usize))
    }) {
        let (start, end) = (source.text.floor_char_boundary(start), source.text.floor_char_boundary(end));
        let before = &source.text[..start];
        let begins = before.rfind('\n').map_or(0, |at| at + 1);
        found.file = Some(source.path.clone());
        found.line = Some(before.matches('\n').count() as u32 + 1);
        found.context =
            source.text[begins..].lines().next().map(|line| line.trim().to_owned()).filter(|line| !line.is_empty());
        found.place = Some(Place { hash: source.hash, offset: start, length: end.saturating_sub(start) });
    }
    found
}

fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// The glyphs of a page as they came.
struct Folded {
    page: u32,
    glyphs: Vec<u8>,
    reach: Vec<SourceSpan>,
    places: Arc<[Option<usize>]>,
}

fn view(page: usize, sheet: Sheet, places: &Arc<[Option<usize>]>) -> PageView {
    let reach = sheet.reach.iter().filter_map(|(file, start, end)| {
        let file = places.get(*file as usize).copied()??;
        Some(SourceSpan { file, range: *start as usize..*end as usize })
    });
    let folded = Folded { page: page as u32, reach: reach.collect(), glyphs: sheet.glyphs, places: places.clone() };
    PageView::packed((f64::from(sheet.width), f64::from(sheet.height)), Box::new(folded))
}

impl Packed for Folded {
    fn reach(&self) -> &[SourceSpan] {
        &self.reach
    }

    fn unpack(&self) -> PageMapping {
        let (mut glyphs, mut targets) = (Vec::new(), Vec::new());
        for (index, glyph) in Glyphs(Reader(&self.glyphs)).enumerate() {
            let [x, y, advance, size] = [glyph.x, glyph.y, glyph.advance, glyph.size].map(f64::from);
            let file = |origin: &wire::Origin| self.places.get(origin.file as usize).copied().flatten();
            targets.push(match glyph.origin.as_ref().and_then(|origin| Some((origin, file(origin)?))) {
                Some((origin, file)) => {
                    let range = origin.start as usize..origin.end as usize;
                    GlyphTarget::Source {
                        file,
                        boundaries: vec![range.start, range.end],
                        range,
                        mode: Mode::Text,
                        construct: Construct::Prose,
                        literal: false,
                        equation: None,
                        is_echo: origin.is_echo,
                    }
                }
                None if glyph.is_hyphen => GlyphTarget::Unmapped { reason: UnmappedReason::Hyphenation },
                None => GlyphTarget::Unmapped { reason: UnmappedReason::Generated },
            });
            glyphs.push(PageGlyph {
                index: index as u32,
                text: Some(glyph.text).filter(|text| !text.is_empty()),
                char_code: 0,
                font: 0,
                size,
                origin_x: x,
                origin_y: y,
                advance,
                bbox: PageRect::new(x, y - 0.75 * size, x + advance, y + 0.25 * size),
                ink: None,
            });
        }
        PageMapping { page: self.page, glyphs, targets, stats: MappingStats::default() }
    }
}
