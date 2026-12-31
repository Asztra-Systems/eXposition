//! Typst papers, typeset by the program of their own. Without it these fail:
//! `cargo build -p exposition-typst` makes it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::history::Context;
use exposition_workspace::history::preview::{Preview, Recent};
use exposition_workspace::state::{PaperId, State};
use exposition_workspace::tex::page::PageView;
use exposition_workspace::tex::{Build, CancelFlag, Diagnostic, Effort, Job, Outcome, Source, Taken, Typesetter};
use exposition_workspace::typst::{Engine, locate};
use tempfile::TempDir;

struct Paper {
    dir: TempDir,
    root: PathBuf,
    main: PathBuf,
    engine: Engine,
}

impl Paper {
    fn new(files: &[(&str, &str)]) -> Self {
        let program = locate().expect("no exposition-typst here: run `cargo build -p exposition-typst` first");
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("paper");
        let state = State::open(&dir.path().join("state")).unwrap();
        let main = root.join(files[0].0);
        let engine = Engine::new(program, &state, Some(&root), &main);
        let paper = Self { root, main, engine, dir };
        for (name, text) in files {
            paper.write(name, text.as_bytes());
        }
        paper
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn open(&self, name: &str, text: &str) -> Source {
        Source { path: self.root.join(name), text: Arc::from(text), hash: ContentHash::of(&files::encode(text, false)) }
    }

    /// The paper with these files open. What they hold need not be saved.
    fn job(&self, open: &[(&str, &str)]) -> Job {
        let texts: Vec<Source> = open.iter().map(|(name, text)| self.open(name, text)).collect();
        let main = texts.iter().find(|open| open.path == self.main).cloned();
        let main = main.unwrap_or_else(|| {
            let file = files::load(&self.main).unwrap();
            Source { path: self.main.clone(), text: Arc::from(file.text), hash: file.hash }
        });
        Job { revision: 1, path: main.path, source: main.text, hash: main.hash, effort: Effort::Known, texts }
    }

    fn run(&self, open: &[(&str, &str)]) -> Outcome {
        self.engine.run_numbered(&self.job(open), &CancelFlag::default()).0
    }

    fn built(&self, open: &[(&str, &str)]) -> Arc<Build> {
        match self.run(open) {
            Outcome::Built(build) => build,
            Outcome::Failed(errors) => panic!("{errors:?}"),
            Outcome::Discarded => panic!("discarded"),
        }
    }

    fn errors(&self, open: &[(&str, &str)]) -> Vec<Diagnostic> {
        match self.run(open) {
            Outcome::Failed(errors) => errors,
            _ => panic!("it did not fail"),
        }
    }

    fn take(&self) -> Option<Taken> {
        self.engine.take(&self.job(&[]), &CancelFlag::default()).unwrap()
    }
}

fn text(view: &PageView) -> String {
    view.glyphs().iter().filter_map(|glyph| glyph.text.as_deref()).collect()
}

fn pages(build: &Build) -> Vec<String> {
    build.pages.iter().map(text).collect()
}

/// Where a word is on the pages: the page and the middle of its first letter.
fn spot(build: &Build, word: &str) -> (usize, f64, f64) {
    for (page, view) in build.pages.iter().enumerate() {
        let glyphs = view.glyphs();
        for start in 0..glyphs.len() {
            let mut said = String::new();
            for glyph in &glyphs[start..] {
                said += glyph.text.as_deref().unwrap_or_default();
                if said.len() >= word.len() {
                    break;
                }
            }
            if said.starts_with(word) {
                let (x, y) = glyphs[start].bbox.center();
                return (page, x, y);
            }
        }
    }
    panic!("{word} is not in {:?}", pages(build));
}

/// The file and the text from the place that a word leads to, for as long as the word is.
fn behind(build: &Build, word: &str) -> (String, String) {
    let (page, x, y) = spot(build, word);
    let found = build.pages[page].source_at(x, y).unwrap();
    let source = &build.sources[found.file];
    let name = source.path.file_name().unwrap().to_string_lossy().into_owned();
    let end = (found.range.start + word.len()).min(source.text.len());
    (name, source.text[found.range.start..source.text.floor_char_boundary(end)].to_owned())
}

fn taken_names(taken: &Taken) -> Vec<String> {
    let mut names: Vec<String> =
        taken.inputs.iter().map(|input| input.path().file_name().unwrap().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

const MAIN: &str = "#set page(width: 300pt, height: 200pt)\n= Beginning\n#include \"chapters/one.typ\"\n";

#[test]
fn the_pages_are_of_what_is_on_the_screen() {
    let paper = Paper::new(&[("main.typ", MAIN), ("chapters/one.typ", "DISK000 here.\n")]);
    // The very first pages already.
    let build = paper.built(&[("chapters/one.typ", "LIVE001 here.\n")]);
    assert!(pages(&build)[0].contains("LIVE001") && !pages(&build)[0].contains("DISK000"));
    assert_eq!(behind(&build, "LIVE001"), ("one.typ".into(), "LIVE001".into()));
    assert_eq!(fs::read_to_string(paper.root.join("chapters/one.typ")).unwrap(), "DISK000 here.\n");
    // Both of them changed, and then the chapter is closed again.
    let main = MAIN.replace("Beginning", "Opening");
    let build = paper.built(&[("main.typ", &main), ("chapters/one.typ", "LIVE002 here.\n")]);
    assert!(pages(&build)[0].contains("Opening") && pages(&build)[0].contains("LIVE002"));
    let build = paper.built(&[("main.typ", &main)]);
    assert!(pages(&build)[0].contains("DISK000"));
    // What another program saves counts as soon as it is there.
    paper.write("chapters/one.typ", b"SAVED03 here.\n");
    assert!(pages(&paper.built(&[]))[0].contains("SAVED03"));
}

#[test]
fn a_place_moves_with_its_text() {
    let chapter = "First line.\n\nTARGET0 stands here.\n";
    let paper = Paper::new(&[("main.typ", MAIN), ("chapters/one.typ", chapter)]);
    let before = paper.built(&[]);
    let (page, x, y) = spot(&before, "TARGET0");
    let moved = "First line.\n\nDECOY00 stands here.\n#pagebreak()\n\nTARGET0 stands here.\n";
    let after = paper.built(&[("chapters/one.typ", moved)]);
    // The old pages still say what they said, and the new ones where it went.
    assert_eq!(before.pages[page].source_at(x, y).map(|found| found.range.start), chapter.find("TARGET0"));
    assert_eq!(after.pages[page].source_at(x, y).map(|found| found.range.start), moved.find("DECOY00"));
    let (page, x, y) = spot(&after, "TARGET0");
    assert_eq!(page, 1);
    let found = after.pages[page].source_at(x, y).unwrap();
    assert_eq!(Some(found.range.start), moved.find("TARGET0"));
    // And back from the source.
    let place = after.place_of(found.file, found.range.start, 0).unwrap();
    assert_eq!(place.0, 1);
}

#[test]
fn text_of_every_kind_leads_to_its_source() {
    let chapter = "\u{1D6FC}\u{1F600} naïve Größe “quoted” TARGET0\r\n\r\n$ integral_0^1 x^2 dif x = 1/3 $\r\n\r\nLast word: ENDING";
    let main = "#set page(width: 300pt, height: 200pt)\n#outline()\n= Heading one\n#include \"a/part.typ\"\n#include \"b/part.typ\"\n";
    let files = [("main.typ", main), ("a/part.typ", chapter), ("b/part.typ", "The SAME words.\n")];
    let paper = Paper::new(&files);
    let build = paper.built(&[]);
    for word in ["TARGET0", "Größe", "ENDING"] {
        assert_eq!(behind(&build, word), ("part.typ".into(), word.into()));
    }
    let path = |word: &str| {
        let (page, x, y) = spot(&build, word);
        build.sources[build.pages[page].source_at(x, y).unwrap().file].path.clone()
    };
    // Files of the same name are told apart.
    assert!(path("TARGET0").ends_with(Path::new("a/part.typ")) && path("SAME").ends_with(Path::new("b/part.typ")));
    // The formula is there, and leads to the formula.
    let math = chapter.find("integral").unwrap();
    let index = build.sources.iter().position(|source| source.path.ends_with(Path::new("a/part.typ"))).unwrap();
    let (page, height) = build.place_of(index, math, 0).unwrap();
    let sign = build.pages[page].glyphs().iter().find(|glyph| glyph.text.as_deref() == Some("∫")).unwrap();
    assert!((sign.bbox.y0..=sign.bbox.y1).contains(&height), "{height} {:?}", sign.bbox);
    // A line of the contents leads to its heading, and the heading not to the contents.
    let heading = main.find("Heading one").unwrap();
    let (page, x, y) = spot(&build, "Heading one");
    assert_eq!(build.pages[page].source_at(x, y).unwrap().range.start, heading);
    let (on, height) = build.place_of(0, heading, 0).unwrap();
    assert!(on > page || height > y + 5.0);
}

#[test]
fn an_error_says_where_it_is_and_the_next_text_is_typeset() {
    let paper = Paper::new(&[("main.typ", MAIN), ("chapters/one.typ", "Good.\n")]);
    paper.built(&[]);
    let broken = "Größe.\n\nThen $ integral_0^1 x dif x\n";
    let errors = paper.errors(&[("chapters/one.typ", broken)]);
    assert_eq!(errors[0].message, "Unclosed delimiter");
    assert_eq!((errors[0].line, errors[0].file.clone()), (Some(3), Some(paper.root.join("chapters").join("one.typ"))));
    let place = errors[0].place.clone().unwrap();
    assert_eq!((place.offset, place.length), (broken.find('$').unwrap(), 1));
    assert_eq!(place.hash, ContentHash::of(broken.as_bytes()));
    paper.built(&[("chapters/one.typ", "Good again.\n")]);
    // A file that is not there, and then is.
    let missing = "#include \"two.typ\"\n";
    let errors = paper.errors(&[("chapters/one.typ", missing)]);
    assert!(errors[0].message.starts_with("File not found"), "{errors:?}");
    paper.write("chapters/two.typ", b"SECOND\n");
    assert!(pages(&paper.built(&[("chapters/one.typ", missing)]))[0].contains("SECOND"));
}

#[test]
fn nothing_is_read_outside_of_the_project_or_fetched() {
    let paper = Paper::new(&[("main.typ", "#read(\"../secret.txt\")\n")]);
    fs::write(paper.dir.path().join("secret.txt"), "SECRET").unwrap();
    assert_eq!(paper.errors(&[]).len(), 1);
    let errors = paper.errors(&[("main.typ", "#import \"@preview/no-such-thing-of-exposition:9.9.9\": *\n")]);
    assert!(errors[0].message.contains("not fetched by eXposition"), "{errors:?}");
}

#[test]
fn pages_are_taken_with_all_they_are_made_of() {
    let main = "#set page(width: 300pt, height: 200pt)\nSee @known.\n#image(\"figure.svg\")\n#include \"part.typ\"\n#bibliography(\"refs.bib\")\n";
    let svg =
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"9\" height=\"9\"/></svg>";
    let bib = "@article{known, title={A Title}, author={Known, Ann}, year={2001}, journal={J}}\n";
    let files =
        [("main.typ", main), ("part.typ", "Part.\n"), ("figure.svg", svg), ("refs.bib", bib), ("other.typ", "")];
    let paper = Paper::new(&files);
    let taken = paper.take().unwrap();
    assert_eq!(taken_names(&taken), ["figure.svg", "part.typ", "refs.bib"]);
    assert!(taken.errors.is_empty() && taken.pages.unwrap().starts_with(b"%PDF"));
    // The same as long as nothing changed.
    let job = paper.job(&[]);
    let number = paper.engine.newest(&job);
    assert!(number.is_some());
    assert_eq!((paper.take().is_some(), paper.engine.newest(&job)), (true, number));
    // Any of the files counts.
    paper.write("refs.bib", bib.replace("A Title", "Another").as_bytes());
    assert_eq!(paper.engine.newest(&job), None);
    let said: String = pages(&paper.built(&[])).concat();
    assert!(said.contains("Another"), "{said}");
    // Unsaved text is not what would be taken away.
    let live = [("part.typ", "Unsaved.\n")];
    paper.built(&live);
    assert!(paper.engine.newest(&paper.job(&live)).is_some());
    assert_eq!(paper.engine.newest(&job), None);
    let taken = paper.take().unwrap();
    assert_eq!(taken.inputs.len(), 3);
    assert_eq!(pages_of(&taken), pages(&paper.built(&[])));
}

fn pages_of(taken: &Taken) -> Vec<String> {
    let pdf = exposition_workspace::tex::pdf::PdfDocument::open(taken.pages.clone().unwrap()).unwrap();
    let said =
        |page| -> String { pdf.extract_glyphs(page).unwrap().iter().filter_map(|glyph| glyph.text.clone()).collect() };
    (0..pdf.page_count()).map(said).collect()
}

/// Everything after the second chapter is only there for a paper that compiles.
const STOPS: [(&str, &str); 7] = [
    (
        "main.typ",
        "#include \"chapters/one.typ\"\n#include \"chapters/two.typ\"\n#include \"chapters/three.typ\"\n#let last = \"four\"\n#include \"chapters/\" + last + \".typ\"\n#bibliography(\"refs.bib\")\n",
    ),
    ("chapters/one.typ", "One.\n"),
    ("chapters/two.typ", "Two, #missing.\n"),
    ("chapters/three.typ", "Three. #image(\"../figure.svg\") #let secret = \"../notes.txt\"\n"),
    ("chapters/four.typ", "Four, see @known.\n"),
    ("refs.bib", "@article{known, title={A Title}, author={Known, Ann}, year={2001}, journal={J}}\n"),
    ("notes.txt", "Not of the paper.\n"),
];

#[test]
fn a_paper_that_stops_early_is_taken_with_what_it_did_not_get_to() {
    let paper = Paper::new(&STOPS);
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"/>";
    paper.write("figure.svg", svg.as_bytes());
    let errors = paper.errors(&[]);
    assert_eq!((errors.len(), errors[0].message.as_str()), (1, "Unknown variable: missing"));
    // A name that the paper puts together itself cannot be told from the text.
    let taken = paper.take().unwrap();
    assert!(!taken.errors.is_empty() && taken.pages.is_none());
    assert_eq!(taken_names(&taken), ["figure.svg", "one.typ", "refs.bib", "three.typ", "two.typ"]);
    // Once it was compiled, that one is known too.
    paper.write("chapters/two.typ", b"Two.\n");
    let all = ["figure.svg", "four.typ", "one.typ", "refs.bib", "three.typ", "two.typ"];
    assert_eq!(taken_names(&paper.take().unwrap()), all);
    paper.write("chapters/two.typ", STOPS[2].1.as_bytes());
    let taken = paper.take().unwrap();
    assert!(!taken.errors.is_empty());
    assert_eq!(taken_names(&taken), all);
}

#[test]
fn what_a_source_names_outside_of_the_project_is_not_taken() {
    let main = "#missing\n#read(\"../secret.txt\")\n#include \"../../secret.typ\"\n#image(\"none.png\")\n";
    let paper = Paper::new(&[("main.typ", main)]);
    fs::write(paper.dir.path().join("secret.txt"), "SECRET").unwrap();
    fs::write(paper.dir.path().join("secret.typ"), "SECRET").unwrap();
    assert!(taken_names(&paper.take().unwrap()).is_empty());
}

#[test]
fn the_last_good_pages_are_there_the_next_time() {
    let paper = Paper::new(&[("main.typ", "GOOD pages.\n")]);
    let job = paper.job(&[]);
    assert!(paper.engine.last_good(&job, &CancelFlag::default()).is_none());
    paper.built(&[]);
    assert!(paper.engine.newest(&job).is_some());
    paper.write("main.typ", b"#(\n");
    paper.errors(&[]);
    let kept = paper.engine.last_good(&job, &CancelFlag::default()).unwrap();
    assert!(kept.detached && pages(&kept)[0].contains("GOOD"));
    assert!(kept.pages[0].source_at(80.0, 80.0).is_none());
}

#[test]
fn work_that_is_given_up_or_breaks_does_no_harm() {
    let endless = "#{ let n = 0; for a in range(100000) { for b in range(100000) { n += a + b } } }\n";
    let paper = Paper::new(&[("main.typ", "Fine.\n")]);
    paper.built(&[]);
    let first = paper.engine.process().unwrap();
    let cancel = CancelFlag::default();
    let (outcome, _) = std::thread::scope(|scope| {
        let work = scope.spawn(|| paper.engine.run_numbered(&paper.job(&[("main.typ", endless)]), &cancel));
        std::thread::sleep(std::time::Duration::from_millis(200));
        cancel.cancel();
        work.join().unwrap()
    });
    assert!(matches!(outcome, Outcome::Discarded) && paper.engine.process().is_none());
    assert_eq!(pages(&paper.built(&[])), ["Fine."]);
    assert_ne!(paper.engine.process(), Some(first));
}

#[test]
fn a_font_of_the_project_does_not_mix_up_its_files() {
    let main = "#set text(font: \"eXposition Sans\")\nFront words here.\n#include \"sections/last.typ\"\n";
    let last = "\n\nBackmost words here.\n";
    let paper = Paper::new(&[("main.typ", main), ("sections/last.typ", last)]);
    let font = include_bytes!("fonts/eXpositionSans-Regular.ttf");
    paper.write("fonts/own.ttf", font);
    let build = paper.built(&[]);
    assert_eq!(behind(&build, "Front"), ("main.typ".into(), "Front".into()));
    assert_eq!(behind(&build, "Backmost"), ("last.typ".into(), "Backmost".into()));
    assert_eq!(taken_names(&paper.take().unwrap()), ["last.typ", "own.ttf"]);
}

#[test]
fn a_font_that_is_missing_in_many_places_is_one_thing_that_is_missing() {
    let one = "#text(font: \"No Such Face\")[one]\n";
    let main = one.repeat(3) + "#text(font: \"Nor This\")[two]\n";
    let build = Paper::new(&[("main.typ", &main)]).built(&[]);
    let lacking: Vec<_> =
        build.warnings.iter().filter(|one| one.is_unresolved).map(|one| (one.message.as_str(), one.line)).collect();
    assert_eq!(lacking, [("Unknown font family: no such face", Some(1)), ("Unknown font family: nor this", Some(4))]);
    assert_eq!(build.warnings.len(), 4, "each is still in the compiler's output");
}

#[test]
fn an_earlier_version_has_the_files_that_only_a_build_knows() {
    let main = "#set page(width: 300pt, height: 200pt)\n#let sign(name) = image(\"signs/\" + name + \".svg\")\n\
                #sign(\"round\")\nBefore. #read(\"code/Makefile\") #read(\"code/run.log\")\n";
    let sign = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><circle cx='4' cy='4' r='3'/></svg>";
    let files =
        [("main.typ", main), ("signs/round.svg", sign), ("code/Makefile", "all: proof"), ("code/run.log", "42")];
    let mut paper = Paper::new(&files);
    let state = State::open(&paper.dir.path().join("state")).unwrap();
    // A paper is known by where it really is, which can be told now that it is there.
    paper.engine = Engine::new(locate().unwrap(), &state, Some(&paper.root), &paper.main);
    state.track(Some(&paper.root));
    let timeline = state.tracked().unwrap();
    timeline.set_context(Context { main: Some("main.typ".into()), ..Context::default() });
    let look = || {
        assert!(timeline.observe(&state.inputs_of(&PaperId::of(&paper.main)), || false).unwrap());
        timeline.current().unwrap().unwrap()
    };
    // The first look is over before the first build is, and so may be the second.
    let first = look();
    paper.write("main.typ", main.replace("Before", "Later").as_bytes());
    let second = look();
    assert_ne!(second.number, first.number);
    paper.built(&[]);
    assert_eq!(look().number, second.number, "they were there all along");
    paper.write("main.typ", main.replace("Before", "After").as_bytes());
    paper.write("signs/round.svg", b"not a picture any more");
    for version in [&first, &second] {
        match timeline.preview(version, &Recent::default(), &CancelFlag::default()) {
            Preview::Pages(shown) => assert_eq!(shown.notes, [""; 0]),
            other => panic!("{other:?}"),
        }
    }
    // The next session knows them before it has typeset anything.
    let next = Engine::new(locate().unwrap(), &state, Some(&paper.root), &paper.main);
    fs::write(&paper.main, "#nothing").unwrap();
    let taken = next.take(&paper.job(&[]), &CancelFlag::default()).unwrap().unwrap();
    assert_eq!(taken_names(&taken), ["Makefile", "round.svg", "run.log"]);
}

#[test]
fn a_folder_may_be_named_in_other_capitals() {
    let mut paper = Paper::new(&[("main.typ", "#include \"One.typ\"\n"), ("One.typ", "Same.\n")]);
    if !cfg!(windows) {
        return;
    }
    let shouted = PathBuf::from(paper.root.to_string_lossy().to_uppercase());
    let state = State::open(&paper.dir.path().join("other")).unwrap();
    paper.main = shouted.join("main.typ");
    paper.engine = Engine::new(locate().unwrap(), &state, Some(&paper.root), &paper.main);
    let build = paper.built(&[("main.typ", "Mine. #include \"One.typ\"\n")]);
    assert_eq!(pages(&build), ["Mine. Same."]);
    assert_eq!(behind(&build, "Mine").0, "main.typ");
}

#[cfg(windows)]
#[test]
fn a_file_that_another_program_holds_is_named_and_read_later() {
    use std::os::windows::fs::OpenOptionsExt;
    let paper = Paper::new(&[("main.typ", "#include \"held.typ\"\n"), ("held.typ", "Free.\n")]);
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(paper.root.join("held.typ")).unwrap();
    assert_eq!(paper.errors(&[]).len(), 1);
    drop(held);
    assert!(paper.engine.newest(&paper.job(&[])).is_none());
    assert_eq!(pages(&paper.built(&[])), ["Free."]);
}

/// A large file is known by its size and its time, which a copy of another one can have as well.
#[test]
fn a_large_file_in_the_place_of_another_is_read_again() {
    let paper = Paper::new(&[("main.typ", "#read(\"large.txt\").slice(0, 5)\n")]);
    let large = |word: &str| format!("{word}{}", " ".repeat(5 * 1024 * 1024)).into_bytes();
    let path = paper.root.join("large.txt");
    paper.write("large.txt", &large("First"));
    let time = fs::metadata(&path).unwrap().modified().unwrap();
    assert_eq!(pages(&paper.built(&[])), ["First"]);
    paper.write("large.txt", &large("Other"));
    fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
    assert_eq!(pages(&paper.built(&[])), ["Other"]);
}

#[test]
fn a_program_that_ended_while_nobody_asked_is_started_again() {
    let paper = Paper::new(&[("main.typ", "Before.\n")]);
    paper.built(&[]);
    let first = paper.engine.process().unwrap();
    end(first);
    assert_eq!(pages(&paper.built(&[("main.typ", "After.\n")])), ["After."]);
    assert_ne!(paper.engine.process(), Some(first));
}

/// End a process of this test from outside, as a crash would.
fn end(process: u32) {
    let done = match cfg!(windows) {
        true => std::process::Command::new("taskkill").args(["/F", "/PID", &process.to_string()]).output(),
        false => std::process::Command::new("kill").args(["-9", &process.to_string()]).output(),
    };
    assert!(done.unwrap().status.success());
    std::thread::sleep(std::time::Duration::from_millis(300));
}
