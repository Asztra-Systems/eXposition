//! Real builds of the example paper with the local LaTeX toolchain.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::passage;
use exposition_workspace::state::{PaperId, State};
use exposition_workspace::tex::{Build, CancelFlag, Engine, Job, Outcome, PagePoint, PageSpan, Toolchain};

struct Paper {
    _dir: tempfile::TempDir,
    path: PathBuf,
    state: Arc<State>,
    engine: Engine,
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
        Job { revision, path: self.path.clone(), source: Arc::from(file.text), hash: file.hash, again: false }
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
        for (slot, glyph) in view.mapping.glyphs.iter().enumerate() {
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
    let source = &build.source;
    let span = find(&build, "Every continuous real-valued function on a nonempty metric space attains a maximum.");
    assert_eq!(
        build.span_text(&span),
        "Every continuous real-valued function on a nonempty metric space attains a maximum."
    );
    let range = build.span_source(&span).unwrap().range;
    assert_eq!(
        &source[range.clone()],
        "Every continuous real-valued function on a nonempty metric space\nattains a maximum."
    );
    // Back from the source to the same glyphs.
    assert_eq!(build.span_of_source(&range), Some(span));

    // A point on the generated heading stands for the theorem it introduces.
    let heading = find(&build, "Theorem 4");
    let rect = build.span_rects(&heading, heading.start.page)[0];
    let (x, y) = rect.center();
    let at = build.pages[heading.start.page].source_at(x, y).unwrap();
    let passage = &source[passage::paragraph_at(source, at.start)];
    assert!(passage.starts_with("\\begin{theorem}\\label{thm:maximum}"), "{heading:?} {at:?} {passage}");

    // The theorem is far enough into the paper that a jump to the top shows.
    let (page, y) = build.place_of(range.start).unwrap();
    assert!(page > 0 || y > 500.0, "page {page}, y {y}");

    // Nearly everything on the pages is mapped, and mapped to the same text.
    let stats: Vec<_> = build.pages.iter().map(|page| &page.mapping.stats).collect();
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
        assert_eq!((span.start.page, build.pages[n - 1].mapping.page), (n - 1, n as u32 - 1));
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
    assert_eq!((errors[0].message.as_str(), errors[0].line), ("Undefined control sequence.", Some(line)));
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
    let again = Job { again: true, ..job.clone() };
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
