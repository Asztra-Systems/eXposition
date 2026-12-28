//! The pages of earlier versions, made with the local toolchain.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use exposition_workspace::files;
use exposition_workspace::history::preview::{Pages, Preview, Recent, clean};
use exposition_workspace::history::{Context, Timeline, Version};
use exposition_workspace::state::{PaperId, State};
use exposition_workspace::tex::pdf::PdfDocument;
use exposition_workspace::tex::{CancelFlag, Effort, Engine, Job, Toolchain, Typesetter};

struct Project {
    root: PathBuf,
    state: Arc<State>,
    timeline: Arc<Timeline>,
    engine: Engine,
    /// Last, so that what is open in it is closed first.
    dir: tempfile::TempDir,
}

const MAIN: &str = "\\documentclass{article}\n\\usepackage{graphicx}\n\\begin{document}\n\\input{chapter}\n\
                    \\newsavebox{\\plot}\\sbox{\\plot}{\\includegraphics{plot.pdf}}\nWidth \\the\\wd\\plot. See \\cite{one}.\n\
                    \\bibliographystyle{plain}\\bibliography{refs}\n\\end{document}\n";

fn reference(title: &str) -> String {
    format!("@book{{one,author={{Euler, Leonhard}},title={{{title}}},publisher={{Academia}},year={{1755}}}}\n")
}

/// A PDF with nothing on it that is so many points wide, and so long as a file.
fn figure(width: u32, padding: usize) -> Vec<u8> {
    let mut bytes = b"%PDF-1.4\n".to_vec();
    bytes.extend(std::iter::repeat_n(b'%', padding));
    bytes.push(b'\n');
    let page = format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} 20] >>");
    let objects = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>", &page];
    let mut places = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        places.push(bytes.len());
        bytes.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).into_bytes());
    }
    let table = bytes.len();
    bytes.extend(b"xref\n0 4\n0000000000 65535 f \n");
    places.iter().for_each(|place| bytes.extend(format!("{place:010} 00000 n \n").into_bytes()));
    bytes.extend(format!("trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n").into_bytes());
    bytes
}

/// A project with these files, or nothing where there is no latexmk.
fn project(files: &[(&str, &[u8])]) -> Option<Project> {
    let toolchain = Toolchain::discover().filter(|toolchain| toolchain.latexmk.is_ok());
    let Some(toolchain) = toolchain else {
        eprintln!("skipped: no latexmk on this machine");
        return None;
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    fs::create_dir(&root).unwrap();
    for (name, bytes) in files {
        fs::write(root.join(name), bytes).unwrap();
    }
    let state = State::open(&dir.path().join("state")).unwrap();
    state.track(Some(&root));
    let timeline = state.tracked().unwrap();
    timeline.set_context(Context { main: Some("main.tex".into()), ..Context::default() });
    let engine = Engine::new(toolchain, state.clone(), &root.join("main.tex"));
    Some(Project { root, state, timeline, engine, dir })
}

fn study() -> Option<Project> {
    let refs = reference("Institutiones");
    project(&[
        ("main.tex", MAIN.as_bytes()),
        ("chapter.tex", b"The first proof.\n"),
        ("plot.pdf", &figure(100, 0)),
        ("refs.bib", refs.as_bytes()),
    ])
}

fn files_in(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

impl Project {
    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.root.join(name), bytes).unwrap();
    }

    /// The project as it is now, as a version.
    fn version(&self) -> Version {
        let inputs = self.state.inputs_of(&PaperId::of(&self.root.join("main.tex")));
        assert!(self.timeline.observe(&inputs, || false).unwrap());
        self.timeline.current().unwrap().unwrap()
    }

    fn preview(&self, version: &Version) -> Preview {
        self.timeline.preview(version, &Recent::default(), &CancelFlag::default())
    }

    fn pages(&self, version: &Version) -> Pages {
        match self.preview(version) {
            Preview::Pages(pages) => pages,
            other => panic!("{other:?}"),
        }
    }

    fn none(&self, version: &Version) -> String {
        match self.preview(version) {
            Preview::None(reason) => reason,
            other => panic!("{other:?}"),
        }
    }

    fn job(&self) -> Job {
        let path = self.root.join("main.tex");
        let file = files::load(&path).unwrap();
        Job {
            revision: 1,
            path,
            source: Arc::from(file.text),
            hash: file.hash,
            effort: Effort::Known,
            texts: Vec::new(),
        }
    }

    /// Nothing that previews used is left.
    fn has_cleared_up(&self) -> bool {
        files_in(&self.dir.path().join("state/previews")).is_empty()
    }
}

/// The text of the pages without its spaces.
fn text(pages: &Pages) -> String {
    let pdf = PdfDocument::open(pages.pdf.to_vec()).unwrap();
    let glyphs = (0..pdf.page_count()).flat_map(|page| pdf.extract_glyphs(page).unwrap());
    glyphs.filter_map(|glyph| glyph.text).collect::<String>().split_whitespace().collect()
}

#[test]
fn a_version_is_typeset_from_its_own_files_and_leaves_the_project_alone() {
    let Some(project) = study() else { return };
    let first = project.version();
    project.write("chapter.tex", "The second proof.\n");
    project.write("plot.pdf", figure(200, 0));
    project.write("refs.bib", reference("Disquisitiones"));
    let second = project.version();
    let before = files_in(&project.root);

    let old = text(&project.pages(&first));
    for part in ["Thefirstproof.", "Width100", "Institutiones"] {
        assert!(old.contains(part), "{part} in {old}");
    }
    let new = text(&project.pages(&second));
    for part in ["Thesecondproof.", "Width200", "Disquisitiones"] {
        assert!(new.contains(part), "{part} in {new}");
    }
    assert!(!project.pages(&first).is_exact && project.pages(&first).notes.is_empty());
    assert_eq!(files_in(&project.root), before, "nothing is generated beside the paper");
    let main = files::load(&project.root.join("main.tex")).unwrap().hash;
    let builds = project.state.count_builds(&PaperId::of(&project.root.join("main.tex")), main).unwrap();
    assert_eq!(builds, (0, 0), "no build of the paper is recorded");
    assert_eq!(project.timeline.versions().unwrap().len(), 2);
    assert!(project.has_cleared_up());
}

#[test]
fn what_a_version_lacks_is_not_taken_from_today() {
    let Some(project) = study() else { return };
    fs::remove_file(project.root.join("chapter.tex")).unwrap();
    let without = project.version();
    project.write("chapter.tex", "It is there today.\n");
    let reason = project.none(&without);
    assert!(reason.starts_with("It does not compile.") && reason.contains("chapter"), "{reason}");

    // A figure that was too large to keep.
    project.write("plot.pdf", figure(100, 9 << 20));
    let large = project.version();
    assert_eq!(large.omitted.iter().map(|one| one.path.as_str()).collect::<Vec<_>>(), ["plot.pdf"]);
    project.write("plot.pdf", figure(100, 0));
    let reason = project.none(&large);
    assert!(reason.contains("plot.pdf is not in this version"), "{reason}");
    assert!(project.has_cleared_up());
}

#[test]
fn a_full_path_into_the_project_makes_no_pages() {
    let Some(project) = study() else { return };
    let chapter = project.root.join("chapter.tex").to_string_lossy().replace('\\', "/");
    project.write("main.tex", MAIN.replace("\\input{chapter}", &format!("\\input{{{chapter}}}")));
    let reason = project.none(&project.version());
    assert!(reason.starts_with("It reads chapter.tex by its full path"), "{reason}");
}

#[test]
fn a_version_that_does_not_compile_says_where() {
    let Some(project) = study() else { return };
    project.write("chapter.tex", "A proof.\n\\wrong\n");
    let reason = project.none(&project.version());
    assert!(reason.contains("chapter.tex:2: ") && reason.contains("Undefined control sequence"), "{reason}");
    // The project had no paper yet.
    let mut early = project.version();
    early.main = None;
    assert_eq!(project.none(&early), "There was no main document at that time.");
}

#[test]
fn pages_that_were_kept_are_the_same_after_a_restart() {
    let Some(project) = study() else { return };
    let taken = project.engine.take(&project.job(), &CancelFlag::default()).unwrap().unwrap();
    let pages = taken.pages.clone().unwrap();
    let version = project.version();
    assert!(project.timeline.keep_pages(version.number, &taken).unwrap());
    // They belong to no version after it.
    project.write("chapter.tex", "Another proof.\n");
    let later = project.version();
    assert!(!project.timeline.keep_pages(later.number, &taken).unwrap());

    let Project { root, state, timeline, engine, dir } = project;
    drop((state, timeline, engine));
    let state = State::open(&dir.path().join("state")).unwrap();
    state.track(Some(&root));
    let timeline = state.tracked().unwrap();
    let kept = timeline.version(version.number).unwrap();
    let Preview::Pages(shown) = timeline.preview(&kept, &Recent::default(), &CancelFlag::default()) else { panic!() };
    assert!(shown.is_exact && *shown.pdf == pages);
    assert_eq!(timeline.versions().unwrap().iter().filter(|version| version.has_pdf).count(), 1);
}

/// Prints whether there is a plot, with it or without.
const PLOT: &str = "\\documentclass{article}\n\\usepackage{graphicx}\n\\begin{document}\n\
                    \\IfFileExists{plot.pdf}{\\includegraphics{plot.pdf}}{There is no plot.}\n\\end{document}\n";

impl Project {
    /// Another project in the same window, with this main document.
    fn beside(&self, name: &str, main: &str) -> (PathBuf, Arc<Timeline>) {
        let root = self.dir.path().join(name);
        fs::create_dir(&root).unwrap();
        fs::write(root.join("main.tex"), main).unwrap();
        self.state.track(Some(&root));
        let timeline = self.state.tracked().unwrap();
        timeline.set_context(Context { main: Some("main.tex".into()), ..Context::default() });
        (root, timeline)
    }
}

fn version_of(timeline: &Timeline) -> Version {
    assert!(timeline.observe(&[], || false).unwrap());
    timeline.current().unwrap().unwrap()
}

fn shown(timeline: &Timeline, version: &Version, recent: &Recent) -> Result<Pages, String> {
    match timeline.preview(version, recent, &CancelFlag::default()) {
        Preview::Pages(pages) => Ok(pages),
        Preview::None(reason) => Err(reason),
        Preview::Discarded => panic!("nothing else was asked for"),
    }
}

#[test]
fn what_one_version_lacks_is_not_said_of_another_with_the_same_files() {
    for lacking_first in [true, false] {
        let Some(project) = project(&[("main.tex", PLOT.as_bytes()), ("plot.pdf", &figure(100, 9 << 20))]) else {
            return;
        };
        let lacking = project.version();
        let (_, beside) = project.beside("beside", PLOT);
        let whole = version_of(&beside);
        assert_eq!((lacking.omitted.len(), whole.omitted.len()), (1, 0));
        // The same version, as it is once the plot is gone for good.
        let later = Version { omitted: Vec::new(), ..lacking.clone() };

        let recent = Recent::default();
        let mut order = [(&project.timeline, &lacking), (&beside, &whole), (&project.timeline, &later)];
        if !lacking_first {
            order.reverse();
        }
        for (timeline, version) in order {
            let notes = shown(timeline, version, &recent).unwrap().notes;
            assert_eq!(notes.len(), version.omitted.len(), "{notes:?}");
        }
    }
}

#[test]
fn pages_with_something_of_today_are_made_anew() {
    let Some(project) = study() else { return };
    let recent = Recent::default();
    let chapter = project.root.join("chapter.tex");
    let main = |path: &Path| {
        let path = path.to_string_lossy().replace('\\', "/");
        format!("\\documentclass{{article}}\n\\begin{{document}}\n\\input{{{path}}}\n\\end{{document}}\n")
    };
    // It belongs to another project, so it is read as it is.
    let (_, beside) = project.beside("beside", &main(&chapter));
    let version = version_of(&beside);
    let pages = shown(&beside, &version, &recent).unwrap();
    assert!(text(&pages).contains("Thefirstproof.") && pages.notes[0].contains("as it is today"), "{:?}", pages.notes);
    project.write("chapter.tex", "The newest proof.\n");
    let pages = shown(&beside, &version, &recent).unwrap();
    assert!(text(&pages).contains("Thenewestproof."), "it says that this is of today");
}

#[test]
fn pages_of_one_project_do_not_stand_for_another() {
    let Some(project) = study() else { return };
    let recent = Recent::default();
    let chapter = project.root.join("chapter.tex").to_string_lossy().replace('\\', "/");
    let main = format!("\\documentclass{{article}}\n\\begin{{document}}\n\\input{{{chapter}}}\n\\end{{document}}\n");
    // Nothing else is in either, so that they are the same but for their places.
    ["chapter.tex", "plot.pdf", "refs.bib"].iter().for_each(|name| fs::remove_file(project.root.join(name)).unwrap());
    project.write("main.tex", &main);
    let own = project.version();
    let (_, beside) = project.beside("beside", &main);
    let other = version_of(&beside);
    project.write("chapter.tex", "It is there today.\n");
    assert!(shown(&beside, &other, &recent).is_ok());
    let reason = shown(&project.timeline, &own, &recent).unwrap_err();
    assert!(reason.starts_with("It reads chapter.tex by its full path"), "{reason}");
}

#[test]
fn a_preview_can_be_called_off_and_made_again_from_memory() {
    let Some(project) = study() else { return };
    let (version, recent) = (project.version(), Recent::default());
    let stopped = CancelFlag::default();
    let stop = stopped.clone();
    let stopping = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        stop.cancel();
    });
    assert_eq!(project.timeline.preview(&version, &recent, &stopped), Preview::Discarded);
    stopping.join().unwrap();
    assert!(project.has_cleared_up());
    let Preview::Pages(made) = project.timeline.preview(&version, &recent, &CancelFlag::default()) else { panic!() };
    // What is known needs no compiler, whatever was called off.
    assert_eq!(project.timeline.preview(&version, &recent, &stopped), Preview::Pages(made));

    // A program that ended left this behind.
    let previews = project.dir.path().join("state/previews");
    fs::create_dir_all(previews.join("0123abcd/t")).unwrap();
    fs::write(previews.join("0123abcd.lock"), "").unwrap();
    clean(&project.dir.path().join("state"));
    assert!(project.has_cleared_up());
}
