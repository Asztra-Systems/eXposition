//! Real builds of the example paper with the local LaTeX toolchain.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::passage;
use exposition_workspace::state::{PaperId, State};
use exposition_workspace::tex::{
    Build, CancelFlag, Effort, Engine, Job, Outcome, PagePoint, PageSpan, Place, Toolchain, Typesetter,
};

struct Paper {
    path: PathBuf,
    state: Arc<State>,
    engine: Engine,
    /// Last, so that what is open in it is closed first.
    _dir: tempfile::TempDir,
}

/// A working copy of the example, or nothing on a machine without LaTeX.
fn paper() -> Option<Paper> {
    let Some(toolchain) = Toolchain::discover() else {
        eprintln!("skipped: no LaTeX toolchain on this machine");
        return None;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("paper").join("main.tex");
    fs::create_dir(path.parent().unwrap()).unwrap();
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/first-manuscript/main.tex");
    fs::copy(example, &path).unwrap();
    let state = State::open(&dir.path().join("state")).unwrap();
    let engine = Engine::new(toolchain, state.clone(), &path);
    Some(Paper { _dir: dir, path, state, engine })
}

impl Paper {
    fn job(&self, revision: u64) -> Job {
        let file = files::load(&self.path).unwrap();
        Job {
            revision,
            path: self.path.clone(),
            source: Arc::from(file.text),
            hash: file.hash,
            effort: Effort::Known,
            texts: Vec::new(),
        }
    }

    fn build(&self, revision: u64) -> Arc<Build> {
        match self.engine.run(&self.job(revision), &CancelFlag::default()) {
            Outcome::Built(build) => build,
            Outcome::Failed(errors) => panic!("{errors:?}"),
            Outcome::Discarded => panic!("discarded"),
        }
    }
}

/// The span of a stretch of page text, found through the page's own glyphs.
fn find(build: &Build, needle: &str) -> PageSpan {
    let needle: String = needle.split_whitespace().collect();
    for (page, view) in build.pages.iter().enumerate() {
        let mut text = String::new();
        let mut slots = Vec::new();
        for (slot, glyph) in view.glyphs().iter().enumerate() {
            let glyph = glyph.text.clone().unwrap_or_default();
            slots.extend(std::iter::repeat_n(slot, glyph.len()));
            text.push_str(&glyph);
        }
        if let Some(at) = text.find(&needle) {
            let end = slots[at + needle.len() - 1] + 1;
            return PageSpan { start: PagePoint { page, slot: slots[at] }, end: PagePoint { page, slot: end } };
        }
    }
    panic!("{needle} is not on any page");
}

#[test]
fn a_selected_theorem_leads_to_its_source() {
    let Some(paper) = paper() else { return };
    let build = paper.build(1);
    let source = &build.sources[0].text;
    let span = find(&build, "Every continuous real-valued function on a nonempty metric space attains a maximum.");
    assert_eq!(
        build.span_text(&span),
        "Every continuous real-valued function on a nonempty metric space attains a maximum."
    );
    let origin = build.span_source(&span).unwrap();
    let range = origin.range.clone();
    assert_eq!(
        &source[range.clone()],
        "Every continuous real-valued function on a nonempty metric space\nattains a maximum."
    );
    // Back from the source to the same glyphs.
    assert_eq!(build.span_of_source(&origin), Some(span));

    // A point on the generated heading stands for the theorem it introduces.
    let heading = find(&build, "Theorem 4");
    let rect = build.span_rects(&heading, heading.start.page)[0];
    let (x, y) = rect.center();
    let at = build.pages[heading.start.page].source_at(x, y).unwrap().range;
    let passage = &source[passage::paragraph_at(source, at.start)];
    assert!(passage.starts_with("\\begin{theorem}\\label{thm:maximum}"), "{heading:?} {at:?} {passage}");

    // The theorem is far enough into the paper that a jump to the top shows.
    let (page, y) = build.place_of(0, range.start, 0).unwrap();
    assert!(page > 0 || y > 500.0, "page {page}, y {y}");

    // Nearly everything on the pages is mapped, and mapped to the same text.
    let stats: Vec<_> = build.pages.iter().map(|page| &page.mapping().stats).collect();
    let (glyphs, mapped): (u32, u32) = (stats.iter().map(|s| s.glyphs).sum(), stats.iter().map(|s| s.mapped).sum());
    let (exact, checked): (u32, u32) =
        (stats.iter().map(|s| s.roundtrip_exact).sum(), stats.iter().map(|s| s.roundtrip_checked).sum());
    eprintln!("{} pages in {:?}: {mapped}/{glyphs} glyphs mapped, {exact}/{checked} exact", stats.len(), build.elapsed);
    assert!(mapped * 100 >= glyphs * 95);
    assert!(exact * 100 >= checked * 99);
}

/// Pages are read several at a time and may be finished in any order.
#[test]
fn a_longer_paper_keeps_its_pages_in_order() {
    let Some(paper) = paper() else { return };
    let body: String = (1..=30).map(|n| format!("Marker{n} stands on its own page.\n\\newpage\n")).collect();
    let text = format!("\\documentclass{{article}}\n\\begin{{document}}\n{body}\\end{{document}}\n");
    fs::write(&paper.path, &text).unwrap();
    let build = paper.build(1);
    assert_eq!(build.pages.len(), 30);
    for n in 1..=30 {
        let span = find(&build, &format!("Marker{n} stands"));
        assert_eq!((span.start.page, build.pages[n - 1].mapping().page), (n - 1, n as u32 - 1));
        let range = build.span_source(&span).unwrap().range;
        assert_eq!(&text[range], format!("Marker{n} stands"));
    }
}

#[test]
fn a_broken_paper_reports_its_line_and_the_fixed_one_builds_again() {
    let Some(paper) = paper() else { return };
    let good = fs::read_to_string(&paper.path).unwrap();
    paper.build(1);
    fs::write(&paper.path, good.replace("\\section{Remarks}", "\\sectoin{Remarks}")).unwrap();
    let Outcome::Failed(errors) = paper.engine.run(&paper.job(2), &CancelFlag::default()) else {
        panic!("a misspelled command must fail")
    };
    let line = passage::line_of(&good, good.find("\\section{Remarks}").unwrap());
    assert_eq!((errors[0].message.as_str(), errors[0].line), ("Undefined control sequence \\sectoin.", Some(line)));
    // An environment left open breaks the cross-reference file as well.
    fs::write(&paper.path, good.replace("\\end{document}", "\\begin{proof}")).unwrap();
    let broken = paper.job(3);
    assert!(matches!(paper.engine.run(&broken, &CancelFlag::default()), Outcome::Failed(_)));
    // The good pages can still be read, also by whoever opens the paper now.
    let engine = Engine::new(Toolchain::discover().unwrap(), paper.state.clone(), &paper.path);
    let kept = engine.last_good(&broken, &CancelFlag::default()).unwrap();
    assert!(kept.detached && kept.pages.len() == 2);
    assert!(kept.span_source(&find(&kept, "attains a maximum")).is_none());
    fs::write(&paper.path, &good).unwrap();
    assert_eq!(paper.build(4).revision, 4);
}

#[test]
fn a_build_of_a_file_that_changed_is_dropped() {
    let Some(paper) = paper() else { return };
    let mut job = paper.job(1);
    job.hash = ContentHash::of(b"what was saved before something else wrote the file");
    assert!(matches!(paper.engine.run(&job, &CancelFlag::default()), Outcome::Discarded));
    // Changed while the engine runs.
    let job = paper.job(2);
    let path = paper.path.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("Notes on", "On")).unwrap();
    });
    let outcome = paper.engine.run(&job, &CancelFlag::default());
    writer.join().unwrap();
    assert!(matches!(outcome, Outcome::Discarded));
    // Cancelled.
    let cancel = CancelFlag::default();
    cancel.cancel();
    assert!(matches!(paper.engine.run(&paper.job(3), &cancel), Outcome::Discarded));
}

/// Two processes that want the same build, as two connections to one folder.
#[test]
fn the_same_inputs_are_compiled_once() {
    let Some(paper) = paper() else { return };
    let id = PaperId::of(&paper.path);
    let folder = paper.state.folder().to_path_buf();
    let engine = || Engine::new(Toolchain::discover().unwrap(), State::open(&folder).unwrap(), &paper.path);
    let start = std::sync::Barrier::new(4);
    let run = |job: Job| {
        let (engine, start) = (engine(), &start);
        move || {
            start.wait();
            engine.run(&job, &CancelFlag::default())
        }
    };
    let together = |job: &Job| -> Vec<Outcome> {
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4).map(|_| scope.spawn(run(job.clone()))).collect();
            threads.into_iter().map(|thread| thread.join().unwrap()).collect()
        })
    };
    let job = paper.job(1);
    let outcomes = together(&job);
    assert!(outcomes.iter().all(|o| matches!(o, Outcome::Built(build) if build.pages.len() == 2)));
    let (builds, launches) = paper.state.count_builds(&id, job.hash).unwrap();
    assert_eq!(builds, 1, "one compiled, three used its result");
    assert!((1..=4).contains(&launches));

    // Asked for explicitly, it is compiled again.
    let again = Job { effort: Effort::Again, ..job.clone() };
    assert!(matches!(engine().run(&again, &CancelFlag::default()), Outcome::Built(_)));
    assert_eq!(paper.state.count_builds(&id, job.hash).unwrap().0, 2);

    // A failure is shared as well.
    let text = fs::read_to_string(&paper.path).unwrap();
    fs::write(&paper.path, text.replace("\\section{Remarks}", "\\sectoin{Remarks}")).unwrap();
    let broken = paper.job(2);
    assert!(together(&broken).iter().all(|o| matches!(o, Outcome::Failed(errors) if errors[0].line.is_some())));
    assert_eq!(paper.state.count_builds(&id, broken.hash).unwrap(), (1, 1));
}

#[test]
fn a_changed_input_makes_the_last_build_stale() {
    let Some(paper) = paper() else { return };
    let part = paper.path.with_file_name("part.tex");
    fs::write(&part, "First.").unwrap();
    fs::write(&paper.path, "\\documentclass{article}\\begin{document}\\input{part}\\end{document}").unwrap();
    let id = PaperId::of(&paper.path);
    let job = paper.job(1);
    let count = || paper.state.count_builds(&id, job.hash).unwrap().0;
    paper.build(1);
    paper.build(1);
    assert_eq!(count(), 1);
    fs::write(&part, "Second, and longer.").unwrap();
    paper.build(1);
    assert_eq!(count(), 2);
}

/// A manuscript in several files, two of which have the same name and hold the
/// same sentence.
fn chapters() -> Option<Paper> {
    let paper = paper()?;
    let folder = paper.path.parent().unwrap();
    for (file, text) in [
        (
            "main.tex",
            "\\documentclass{article}\n\\begin{document}\nOne.\\clearpage\n\\input{chapters/open/proof}\\clearpage\n\
             \\input{chapters/closed/proof.tex}\n\\include{parts/afterword}\n\\end{document}\n",
        ),
        ("chapters/open/proof.tex", "\\section{Open}\nConsider the identity function.\n"),
        ("chapters/closed/proof.tex", "\\section{Closed}\nConsider the identity function.\n"),
        ("parts/afterword.tex", "\\section{After}\\label{after}\nBoth ranges, see \\ref{after}.\n"),
    ] {
        let path = folder.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    Some(paper)
}

impl Paper {
    fn beside(&self, name: &str) -> PathBuf {
        self.path.parent().unwrap().join(name)
    }

    fn builds(&self) -> (u32, u32) {
        self.state.count_builds(&PaperId::of(&self.path), self.job(1).hash).unwrap()
    }

    /// Change a file so that its time of change is another one.
    fn change(&self, name: &str, from: &str, to: &str) {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let text = fs::read_to_string(self.beside(name)).unwrap();
        assert!(text.contains(from));
        fs::write(self.beside(name), text.replace(from, to)).unwrap();
    }
}

/// The file and the text that the middle of a stretch of page text leads to.
fn origin(build: &Build, span: &PageSpan) -> (String, String) {
    let (x, y) = build.span_rects(span, span.start.page)[0].center();
    let at = build.pages[span.start.page].source_at(x, y).unwrap();
    let source = &build.sources[at.file];
    let folder = source.path.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    (folder, source.text[passage::paragraph_at(&source.text, at.range.start)].to_owned())
}

#[test]
fn each_page_leads_to_its_own_file() {
    let Some(paper) = chapters() else { return };
    let build = paper.build(1);
    assert_eq!((build.pages.len(), build.sources.len()), (4, 4));
    let sentence = "Consider the identity function.";
    let page = |page: usize| {
        let mut span = find(&build, "Consider the identity");
        (span.start.page, span.end.page) = (page, page);
        span
    };
    assert_eq!(origin(&build, &page(1)).0, "open");
    assert_eq!(origin(&build, &page(2)).0, "closed");
    assert!(origin(&build, &page(2)).1.contains(sentence));
    assert_eq!(origin(&build, &find(&build, "Both ranges")).0, "parts");
    assert_eq!(build.span_source(&find(&build, "One.")).unwrap().file, 0);
    // Over the edge of a file there is no one place.
    let across = PageSpan { start: page(1).start, end: page(2).end };
    assert_eq!(build.span_source(&across), None);
    // And back, to the page of the right one.
    let closed = build.file_of(&paper.beside("chapters/closed/proof.tex")).unwrap();
    let at = build.sources[closed].text.find(sentence).unwrap();
    assert_eq!(build.place_of(closed, at, 0).unwrap().0, 2);
    let anchors = build.anchors_below(1, 0.0);
    assert_eq!(anchors[0].file, build.file_of(&paper.beside("chapters/open/proof.tex")).unwrap());
    assert_eq!(anchors[1].file, closed);
}

#[test]
fn a_changed_chapter_is_built_though_the_main_document_is_the_same() {
    let Some(paper) = chapters() else { return };
    paper.build(1);
    paper.build(1);
    assert_eq!(paper.builds().0, 1);
    assert!(paper.engine.is_current(&paper.job(1)));
    paper.change("chapters/closed/proof.tex", "identity", "constant");
    assert!(!paper.engine.is_current(&paper.job(1)));
    let build = paper.build(1);
    assert_eq!(paper.builds().0, 2);
    assert_eq!(find(&build, "constant function").start.page, 2);
    assert_eq!(find(&build, "identity function").start.page, 1);
    // A note that the paper does not read changes nothing.
    fs::write(paper.beside("notes.md"), "Later.").unwrap();
    fs::write(paper.beside("chapters/unused.tex"), "Later.").unwrap();
    assert!(paper.engine.is_current(&paper.job(1)));
}

/// LaTeX reads the table before it writes it, and says nothing when the two
/// differ.
#[test]
fn the_table_of_contents_has_what_the_chapters_have() {
    let Some(paper) = chapters() else { return };
    paper.change("main.tex", "One.\\clearpage", "\\tableofcontents\\clearpage");
    paper.build(1);
    paper.change("chapters/closed/proof.tex", "Consider", "\\subsection{A new one}\nConsider");
    let build = paper.build(1);
    assert_eq!(find(&build, "A new one").start.page, 0);
    // A sentence more is one run more.
    let runs = paper.builds().1;
    paper.change("chapters/closed/proof.tex", "Consider", "Now consider");
    paper.build(1);
    assert_eq!(paper.builds().1, runs + 1);
}

/// The engine has read the chapter by the time that it changes.
#[test]
fn a_chapter_that_changes_during_a_build_is_not_taken_for_the_old_one() {
    let Some(paper) = chapters() else { return };
    let late = "\\newcount\\n\\loop\\advance\\n by 1 \\ifnum\\n<12000000 \\repeat\n";
    fs::write(paper.beside("parts/afterword.tex"), format!("{late}The end.\n")).unwrap();
    let paper = &paper;
    for first in [true, false] {
        // Known from an earlier build or not.
        let (from, to) = if first { ("identity", "constant") } else { ("constant", "quadratic") };
        let outcome = std::thread::scope(|scope| {
            let again = Job { effort: Effort::Again, ..paper.job(1) };
            let running = scope.spawn(move || match paper.engine.run(&again, &CancelFlag::default()) {
                Outcome::Built(build) => build,
                _ => panic!("it must be built"),
            });
            std::thread::sleep(std::time::Duration::from_millis(400));
            assert!(!running.is_finished(), "the chapter is to change while the engine runs");
            paper.change("chapters/open/proof.tex", from, to);
            running.join().unwrap()
        });
        assert_eq!(find(&outcome, &format!("{to} function")).start.page, 1);
        let open = outcome.file_of(&paper.beside("chapters/open/proof.tex")).unwrap();
        assert!(outcome.sources[open].text.contains(to));
        assert!(paper.engine.is_current(&paper.job(1)));
    }
}

#[test]
fn an_error_in_a_chapter_names_the_chapter() {
    let Some(paper) = chapters() else { return };
    paper.build(1);
    paper.change("chapters/closed/proof.tex", "Consider", "\\Consider");
    let failed = |paper: &Paper| match paper.engine.run(&paper.job(1), &CancelFlag::default()) {
        Outcome::Failed(errors) => errors,
        _ => panic!("it must fail"),
    };
    let errors = failed(&paper);
    assert_eq!(errors[0].file, Some(paper.beside("chapters/closed/proof.tex")));
    assert_eq!((errors[0].line, errors[0].message.as_str()), (Some(2), "Undefined control sequence \\Consider."));
    let compiled = fs::read(paper.beside("chapters/closed/proof.tex")).unwrap();
    let place = Place { hash: ContentHash::of(&compiled), offset: "\\section{Closed}\n".len(), length: 0 };
    assert_eq!(errors[0].place, Some(place));
    let kept = paper.engine.last_good(&paper.job(1), &CancelFlag::default()).unwrap();
    assert_eq!(kept.pages.len(), 4);
    assert!(paper.engine.is_current(&paper.job(1)), "a failure is known as well");
    paper.change("chapters/closed/proof.tex", "\\Consider", "Consider");
    let build = paper.build(1);
    assert_eq!(build.pages.len(), 4);
    find(&build, "see 3");

    // A chapter that is gone, and comes back under its name.
    let (there, away) = (paper.beside("chapters/open/proof.tex"), paper.beside("chapters/open/lost.tex"));
    fs::rename(&there, &away).unwrap();
    let errors = failed(&paper);
    assert_eq!((errors[0].file.as_ref(), errors[0].line), (Some(&paper.path), Some(4)));
    assert!(errors[0].message.contains("chapters/open/proof.tex"), "{errors:?}");
    fs::rename(&away, &there).unwrap();
    assert!(!paper.engine.is_current(&paper.job(1)));
    assert_eq!(paper.build(1).pages.len(), 4);
    // `\include` goes on without its file.
    let (there, away) = (paper.beside("parts/afterword.tex"), paper.beside("parts/lost.tex"));
    fs::rename(&there, &away).unwrap();
    assert_eq!(paper.build(1).pages.len(), 3);
    fs::rename(&away, &there).unwrap();
    assert_eq!(paper.build(1).pages.len(), 4);
}

#[test]
fn a_folder_with_spaces_and_accents_is_as_good_as_another() {
    let Some(paper) = chapters() else { return };
    let folder = paper.path.parent().unwrap().with_file_name("Étude des séries β");
    fs::rename(paper.path.parent().unwrap(), &folder).unwrap();
    let path = folder.join("Mon étude.tex");
    fs::rename(folder.join("main.tex"), &path).unwrap();
    fs::rename(folder.join("chapters"), folder.join("Les chapitres")).unwrap();
    let text = fs::read_to_string(&path).unwrap().replace("chapters/", "Les chapitres/");
    fs::write(&path, text.replace("parts/afterword", "Fin été/afterword")).unwrap();
    fs::rename(folder.join("parts"), folder.join("Fin été")).unwrap();
    let engine = Engine::new(Toolchain::discover().unwrap(), paper.state.clone(), &path);
    let paper = Paper { path, engine, ..paper };
    let build = paper.build(1);
    assert_eq!((build.pages.len(), build.sources.len()), (4, 4));
    assert_eq!(origin(&build, &find(&build, "Both ranges")).0, "Fin été");
    paper.change("Les chapitres/closed/proof.tex", "Consider", "\\Consider");
    let Outcome::Failed(errors) = paper.engine.run(&paper.job(1), &CancelFlag::default()) else { panic!() };
    assert_eq!(errors[0].file, Some(paper.beside("Les chapitres/closed/proof.tex")), "{errors:?}");
}

#[test]
fn pages_render_at_the_requested_scale() {
    let Some(paper) = paper() else { return };
    let build = paper.build(1);
    let page = build.document.render_page(0, 1.5).unwrap();
    assert_eq!((page.width, page.height), (918, 1188));
    assert_eq!(page.rgba.len(), (page.width * page.height * 4) as usize);
    assert_eq!(page.rgba[..4], [255, 255, 255, 255]);
    assert!(page.rgba.chunks(4).any(|pixel| pixel[0] < 64), "there is ink on the page");
}

#[test]
fn a_file_that_comes_while_it_is_missed_is_read() {
    let Some(paper) = paper() else { return };
    let busy = "\\newcount\\n\\loop\\advance\\n by 1 \\ifnum\\n<12000000 \\repeat";
    let text = format!("\\documentclass{{article}}\\begin{{document}}One.\\include{{late}}{busy}\\end{{document}}");
    fs::write(&paper.path, text).unwrap();
    let paper = &paper;
    let build = std::thread::scope(|scope| {
        let running = scope.spawn(move || paper.build(1));
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!running.is_finished(), "the file is to come while the engine runs");
        fs::write(paper.beside("late.tex"), "Two.").unwrap();
        running.join().unwrap()
    });
    find(&build, "Two.");
    assert!(paper.engine.is_current(&paper.job(1)));
    paper.change("late.tex", "Two", "Three");
    assert!(!paper.engine.is_current(&paper.job(1)));
}

#[test]
fn a_file_that_is_missed_is_waited_for_however_it_is_named() {
    let Some(paper) = paper() else { return };
    let failed = || matches!(paper.engine.run(&paper.job(1), &CancelFlag::default()), Outcome::Failed(_));
    for input in ["\\input part ", "\\input{part}"] {
        fs::write(&paper.path, format!("\\documentclass{{article}}\\begin{{document}}{input}\\end{{document}}"))
            .unwrap();
        // This is not what is missed, and is there all the time.
        fs::write(paper.beside("part.pdf"), "A figure.").unwrap();
        assert!(failed() && paper.engine.is_current(&paper.job(1)), "{input}");
        fs::write(paper.beside("part.tex"), "It is here.").unwrap();
        assert!(!paper.engine.is_current(&paper.job(1)), "{input}");
        find(&paper.build(1), "It is here.");
        fs::remove_file(paper.beside("part.tex")).unwrap();
    }
}

/// As after unpacking an archive, in which all files have one time.
#[test]
fn chapters_that_trade_places_are_not_mistaken_for_each_other() {
    let Some(paper) = chapters() else { return };
    let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for (name, text) in [("open", "An open one."), ("closed", "A shut one..")] {
        let path = paper.beside(&format!("chapters/{name}/proof.tex"));
        fs::write(&path, text).unwrap();
        fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
    }
    paper.build(1);
    let at = |name: &str| paper.beside(&format!("chapters/{name}"));
    fs::rename(at("open"), at("other")).unwrap();
    fs::rename(at("closed"), at("open")).unwrap();
    fs::rename(at("other"), at("closed")).unwrap();
    assert!(!paper.engine.is_current(&paper.job(1)));
    assert_eq!(find(&paper.build(1), "A shut one").start.page, 1);
}
