//! Papers that need more than one run of LaTeX, with the local toolchain: their
//! bibliographies, their compilers, and what is taken out of them.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use exposition_workspace::files;
use exposition_workspace::state::{PaperId, State, Typesetting};
use exposition_workspace::tex::{
    Build, CancelFlag, Compiler, Diagnostic, Effort, Engine, Job, Outcome, PagePoint, PageSpan, Toolchain, Typesetter,
};

struct Paper {
    path: PathBuf,
    state: Arc<State>,
    engine: Engine,
    /// Last, so that what is open in it is closed first.
    dir: tempfile::TempDir,
}

const REFERENCES: &str = "@book{euler,author={Euler, Leonhard},title={Institutiones},publisher={Academia},year={1755}}\n\
                          @book{gauss,author={Gauss, Carl},title={Disquisitiones},publisher={Fleischer},year={1801}}\n";
const BIBTEX: &str = "\\documentclass{article}\n\\begin{document}\n\\section{One}\\label{one}\nSee \\cite{euler} in \
                      \\ref{one}.\n\\bibliographystyle{plain}\n\\bibliography{refs}\n\\end{document}\n";
const BIBER: &str = "\\documentclass{article}\n\\usepackage[backend=biber]{biblatex}\n\\addbibresource{refs.bib}\n\
                     \\begin{document}\nSee \\cite{euler}.\n\\printbibliography\n\\end{document}\n";

/// A paper in a folder of that name, or nothing where there is no latexmk.
fn paper(folder: &str, text: &str) -> Option<Paper> {
    let toolchain = Toolchain::discover().filter(|toolchain| toolchain.latexmk.is_ok());
    let Some(toolchain) = toolchain else {
        eprintln!("skipped: no latexmk on this machine");
        return None;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(folder).join("main.tex");
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    fs::write(path.with_file_name("refs.bib"), REFERENCES).unwrap();
    let state = State::open(&dir.path().join("état, 2")).unwrap();
    let engine = Engine::new(toolchain, state.clone(), &path);
    Some(Paper { dir, path, state, engine })
}

impl Paper {
    fn job(&self, effort: Effort) -> Job {
        let file = files::load(&self.path).unwrap();
        Job {
            revision: 1,
            path: self.path.clone(),
            source: Arc::from(file.text),
            hash: file.hash,
            effort,
            texts: Vec::new(),
        }
    }

    fn run(&self, effort: Effort) -> Outcome {
        self.engine.run(&self.job(effort), &CancelFlag::default())
    }

    fn build(&self) -> Arc<Build> {
        match self.run(Effort::Known) {
            Outcome::Built(build) => build,
            Outcome::Failed(errors) => panic!("{errors:?}\n{}", self.engine.said(&self.job(Effort::Known))),
            Outcome::Discarded => panic!("discarded"),
        }
    }

    fn errors(&self) -> Vec<Diagnostic> {
        match self.run(Effort::Known) {
            Outcome::Failed(errors) => errors,
            Outcome::Built(_) => panic!("built"),
            Outcome::Discarded => panic!("discarded"),
        }
    }

    fn beside(&self, name: &str) -> PathBuf {
        self.path.with_file_name(name)
    }

    /// At once, so that neither size nor second need be others.
    fn change(&self, name: &str, from: &str, to: &str) {
        let text = fs::read_to_string(self.beside(name)).unwrap();
        assert!(text.contains(from));
        fs::write(self.beside(name), text.replace(from, to)).unwrap();
    }

    fn output(&self) -> PathBuf {
        self.state.output(&PaperId::of(&self.path))
    }

    fn choose(&self, compiler: Compiler) {
        let wanted = Typesetting { compiler: Some(compiler), ..Typesetting::default() };
        self.state.set_typesetting(&PaperId::of(&self.path), wanted).unwrap();
    }
}

/// The text of the pages without its spaces.
fn text(build: &Build) -> String {
    let glyphs = build.pages.iter().flat_map(|page| page.glyphs());
    glyphs.filter_map(|glyph| glyph.text.as_deref()).collect::<String>().split_whitespace().collect()
}

fn unresolved(build: &Build) -> Vec<&str> {
    build.warnings.iter().filter(|w| w.is_unresolved).map(|w| w.message.as_str()).collect()
}

#[test]
fn a_bibliography_is_made_and_followed() {
    // A comma would end an entry of the lists that BibTeX searches.
    for (folder, source) in [("Smith, Jones {2} $x; é", BIBTEX), ("biber, é", BIBER)] {
        let Some(paper) = paper(folder, source) else { return };
        let build = paper.build();
        assert!(text(&build).contains("Institutiones"), "{}", text(&build));
        assert_eq!(unresolved(&build), [""; 0]);
        assert!(paper.engine.is_current(&paper.job(Effort::Known)));

        // Only the bibliography, twice within a second, with the same size.
        for (from, to) in [("Institutiones", "Institutionen"), ("Institutionen", "Institutiomen")] {
            paper.change("refs.bib", from, to);
            assert!(!paper.engine.is_current(&paper.job(Effort::Known)), "{to}");
            assert!(text(&paper.build()).contains(to), "{to}");
        }
        // Another one is cited, and then a word is changed.
        paper.change("main.tex", "\\cite{euler}", "\\cite{gauss}");
        let gauss = text(&paper.build());
        assert!(
            gauss.contains("Disquisitiones") && !gauss.contains("Institut"),
            "{gauss}\n{}",
            paper.engine.said(&paper.job(Effort::Known))
        );
        paper.change("main.tex", "See", "Read");
        assert!(text(&paper.build()).contains("Disquisitiones"));

        // Nothing is made beside the paper.
        let mut names: Vec<_> = fs::read_dir(paper.path.parent().unwrap()).unwrap().flatten().collect();
        names.sort_by_key(fs::DirEntry::file_name);
        assert_eq!(names.iter().map(fs::DirEntry::file_name).collect::<Vec<_>>(), ["main.tex", "refs.bib"]);
    }
}

#[test]
fn a_mistake_in_a_bibliography_has_its_place_and_leaves_no_trace() {
    for source in [BIBTEX, BIBER] {
        let Some(paper) = paper("paper", source) else { return };
        let good = text(&paper.build());
        paper.change("refs.bib", "Carl},", "Carl}");
        // Biber looks only into what is cited.
        paper.change("refs.bib", "Leonhard},", "Leonhard}");
        let errors = paper.errors();
        assert_eq!(errors[0].file.as_deref(), Some(paper.beside("refs.bib").as_path()), "{errors:?}");
        assert!(errors[0].message.starts_with("Bibliography: ") && errors[0].place.is_some(), "{errors:?}");
        assert!(errors[0].line.is_some_and(|line| line <= 2));
        let bytes = paper.engine.take(&paper.job(Effort::Known), &CancelFlag::default()).unwrap().unwrap();
        assert!(bytes.pages.is_some() && !bytes.errors.is_empty(), "the earlier pages, and that they are earlier");
        fs::write(paper.beside("refs.bib"), REFERENCES).unwrap();
        assert_eq!(text(&paper.build()), good);
    }
}

#[test]
fn what_cannot_be_resolved_is_said_and_waited_for() {
    let Some(paper) = paper("paper", &BIBTEX.replace("\\ref{one}", "\\ref{two} and \\cite{noether}")) else { return };
    fs::remove_file(paper.beside("refs.bib")).unwrap();
    let build = paper.build();
    let said = unresolved(&build);
    assert!(said.contains(&"The bibliography file refs.bib was not found."), "{said:?}");
    assert!(said.iter().any(|one| one.starts_with("Citation `euler'")), "{said:?}");
    assert!(paper.engine.is_current(&paper.job(Effort::Known)));
    fs::write(paper.beside("refs.bib"), REFERENCES).unwrap();
    assert!(!paper.engine.is_current(&paper.job(Effort::Known)), "it is there now");
    let build = paper.build();
    let left = build.warnings.iter().filter(|w| w.is_unresolved);
    let left: Vec<_> = left.map(|w| (w.message.split('\'').next().unwrap(), w.line, w.place.is_some())).collect();
    assert_eq!(left, [("Reference `two", Some(4), true), ("Citation `noether", Some(4), true)]);
}

#[test]
fn a_paper_without_a_bibliography_is_not_given_to_latexmk() {
    let plain = BIBTEX.replace("\\bibliographystyle{plain}\n\\bibliography{refs}\n", "").replace("\\cite{euler}", "it");
    let Some(paper) = paper("paper", &plain) else { return };
    paper.build();
    assert!(!paper.output().join("latexmk.txt").exists());
    let launches =
        |paper: &Paper| paper.state.count_builds(&PaperId::of(&paper.path), paper.job(Effort::Known).hash).unwrap().1;
    assert_eq!(launches(&paper), 2, "the reference takes a second run");
    paper.change("main.tex", "See", "Read");
    paper.build();
    assert_eq!(launches(&paper), 1);
    // One is added, and taken out again.
    fs::write(&paper.path, BIBTEX).unwrap();
    assert!(text(&paper.build()).contains("Institutiones"));
    assert!(paper.output().join("latexmk.txt").exists());
    fs::write(&paper.path, plain.replace("See", "Now")).unwrap();
    paper.build();
    paper.change("main.tex", "Now", "Then");
    paper.build();
    assert!(!paper.output().join("latexmk.txt").exists());
    assert_eq!(launches(&paper), 1);
}

#[test]
fn a_paper_is_typeset_with_the_compiler_it_names_or_was_given() {
    let engine = "\\documentclass{article}\n\\usepackage{iftex}\n\\begin{document}\nMade with \\ifxetex XETEX\\else\\ifluatex \
                  LUATEX\\else PDFTEX\\fi\\fi. \\cite{euler}\n\\bibliographystyle{plain}\\bibliography{refs}\n\\end{document}\n";
    let Some(paper) = paper("a, b", engine) else { return };
    for (compiler, mark) in
        [(Compiler::PdfLatex, "PDFTEX"), (Compiler::XeLatex, "XETEX"), (Compiler::LuaLatex, "LUATEX")]
    {
        let named = format!("% !TeX program = {}\n{engine}", compiler.program());
        fs::write(&paper.path, named).unwrap();
        let build = paper.build();
        assert!(text(&build).contains(mark) && text(&build).contains("Institutiones"), "{}", text(&build));
        let glyphs = build.pages[0].glyphs();
        let slot = glyphs.iter().position(|glyph| glyph.text.as_deref() == Some("M")).unwrap();
        let at = |slot| PagePoint { page: 0, slot };
        let source = build.span_source(&PageSpan { start: at(slot), end: at(slot + 4) }).unwrap();
        assert!(build.sources[0].text[source.range].contains("Made"), "{mark}: the pages lead to the source");
    }
    // What was chosen here counts more than what is written there.
    paper.choose(Compiler::XeLatex);
    assert!(!paper.engine.is_current(&paper.job(Effort::Known)));
    assert!(text(&paper.build()).contains("XETEX"));
    assert_eq!(fs::read_to_string(paper.output().join("compiler")).unwrap(), "xelatex");
}

#[test]
fn another_way_to_cite_starts_over_by_itself() {
    let Some(paper) = paper("switch", BIBTEX) else { return };
    paper.build();
    let natbib =
        BIBTEX.replace("\\begin{document}", "\\usepackage{natbib}\n\\begin{document}").replace("{plain}", "{plainnat}");
    for text in [natbib.as_str(), BIBER, BIBTEX] {
        fs::write(&paper.path, text).unwrap();
        let build = paper.build();
        assert!(self::text(&build).contains("Institutiones"), "{}", self::text(&build));
        assert_eq!(unresolved(&build), [""; 0]);
    }
}

#[test]
fn a_name_that_latexmk_refuses_still_gives_pages() {
    let Some(mut paper) = paper("refused", BIBTEX) else { return };
    paper.path = paper.beside("a $x.tex");
    fs::write(&paper.path, BIBTEX).unwrap();
    paper.engine = Engine::new(Toolchain::discover().unwrap(), paper.state.clone(), &paper.path);
    assert!(unresolved(&paper.build())[0].starts_with("The bibliography is left out: latexmk takes no document"));
}

#[test]
fn a_citation_that_biber_does_not_find_is_unresolved() {
    let Some(paper) = paper("missing", &BIBER.replace("{euler}", "{nobody}")) else { return };
    let build = paper.build();
    assert!(unresolved(&build)[0].starts_with("Citation 'nobody' on page 1 undefined"), "{:?}", unresolved(&build));
}

#[test]
fn a_table_of_the_authors_own_is_as_new_as_the_pages() {
    let source = "\\documentclass{article}\n\\makeatletter\n\\newcommand\\listofthings{\\@starttoc{lth}}\n\\makeatother\n\
                  \\begin{document}\n\\listofthings\nText.\\addcontentsline{lth}{section}{First}\n\\end{document}\n";
    let Some(paper) = paper("lists", source) else { return };
    assert!(text(&paper.build()).starts_with("First"));
    paper.change("main.tex", "First", "Other");
    assert!(text(&paper.build()).starts_with("Other"));
}

#[test]
fn a_chapter_that_is_missing_is_told_and_waited_for() {
    let source = "\\documentclass{article}\n\\begin{document}\nOne.\n\\include{chapters/two}\n\\end{document}\n";
    let Some(paper) = paper("chapters", source) else { return };
    assert_eq!(unresolved(&paper.build()), ["chapters/two.tex was not found, so it is left out."]);
    fs::create_dir(paper.beside("chapters")).unwrap();
    fs::write(paper.beside("chapters/two.tex"), "Two.").unwrap();
    let build = paper.build();
    assert_eq!(unresolved(&build), [""; 0]);
    assert!(text(&build).contains("Two."));
}

#[cfg(windows)]
#[test]
fn a_font_of_windows_is_not_part_of_the_paper() {
    for compiler in ["xelatex", "lualatex"] {
        let source = format!(
            "% !TeX program = {compiler}\n\\documentclass{{article}}\n\\usepackage{{fontspec}}\n\\setmainfont{{Arial}}\n\
             \\begin{{document}}\nText.\\input{{part}}\n\\end{{document}}\n"
        );
        let Some(paper) = paper(compiler, &source) else { return };
        fs::write(paper.beside("part.tex"), "Part.").unwrap();
        let build = paper.build();
        assert!(text(&build).contains("Text.Part."));
        let taken = paper.engine.take(&paper.job(Effort::Known), &CancelFlag::default()).unwrap().unwrap();
        let names: Vec<_> = taken.inputs.iter().map(|input| input.path().to_owned()).collect();
        assert_eq!(names, [paper.beside("part.tex")], "with {compiler}");
    }
}

#[test]
fn what_other_programs_left_is_not_taken_along() {
    let source =
        "\\documentclass{article}\n\\begin{document}\n\\section{A}\\label{a}\\ref{a}\\input{part}\n\\end{document}\n";
    let Some(paper) = paper("shared", source) else { return };
    fs::write(paper.beside("part.tex"), "Part.").unwrap();
    fs::write(paper.beside("main.aux"), "\\relax\n\\newlabel{a}{{1}{1}}\n").unwrap();
    let taken = paper.engine.take(&paper.job(Effort::Known), &CancelFlag::default()).unwrap().unwrap();
    let names: Vec<_> = taken.inputs.iter().map(|input| input.path().file_name().unwrap().to_owned()).collect();
    assert_eq!(names, ["part.tex"]);
}

#[test]
fn characters_that_a_font_lacks_are_told() {
    let source = "\\documentclass{article}\n\\usepackage{fontspec}\n\\begin{document}\naλβλ\n\\end{document}\n";
    let Some(paper) = paper("greek", source) else { return };
    assert_eq!(Compiler::wanted_by(&paper.errors()[0].message), Some(Compiler::XeLatex));
    paper.choose(Compiler::XeLatex);
    let left_out = "Left out, since the font lmroman10-regular has no such characters: λ β";
    assert_eq!(unresolved(&paper.build()), [left_out]);
}

#[test]
fn starting_over_uses_nothing_of_what_was_there() {
    let Some(paper) = paper("paper", BIBTEX) else { return };
    paper.build();
    let left = paper.output().join("left.over");
    fs::write(&left, "").unwrap();
    assert!(matches!(paper.run(Effort::Again), Outcome::Built(_)));
    assert!(left.exists());
    let Outcome::Built(build) = paper.run(Effort::Fresh) else { panic!("not built") };
    assert!(!left.exists() && text(&build).contains("Institutiones"));
    // The last good pages outlast a fresh start that fails.
    paper.change("main.tex", "See", "\\undefined");
    assert!(matches!(paper.run(Effort::Fresh), Outcome::Failed(_)));
    assert!(paper.engine.last_good(&paper.job(Effort::Known), &CancelFlag::default()).is_some());
}

/// The files that builds have left, by their names.
fn left(paper: &Paper) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut folders = vec![paper.output()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().map(Result::unwrap) {
            names.push(entry.path().display().to_string());
            folders.extend(entry.file_type().unwrap().is_dir().then(|| entry.path()));
        }
    }
    names.sort();
    names
}

#[test]
fn compilers_take_turns_without_leaving_more_each_time() {
    let contents = |text: &str| {
        text.replace(
            "\\begin{document}",
            "\\begin{document}\\tableofcontents\\section{First}\\label{first}See~\\ref{first}.",
        )
    };
    let Some(paper) = paper("turns", BIBTEX) else { return };
    let mut before = Vec::new();
    for round in 0..3 {
        for (compiler, source) in
            [(Compiler::PdfLatex, BIBTEX), (Compiler::XeLatex, BIBER), (Compiler::LuaLatex, BIBTEX)]
        {
            fs::write(&paper.path, contents(source)).unwrap();
            paper.choose(compiler);
            let build = paper.build();
            assert!(text(&build).contains("Institutiones") && text(&build).contains("See1."), "{}", text(&build));
            assert_eq!(unresolved(&build), [""; 0], "{compiler:?}");
        }
        let now = left(&paper);
        assert!(round == 0 || now == before, "{before:?}\n{now:?}");
        before = now;
    }
}

/// The window was ended, or the machine, while LaTeX ran.
#[test]
fn a_build_that_was_cut_off_is_made_again() {
    let Some(paper) = paper("cut", BIBTEX) else { return };
    paper.build();
    let job = paper.job(Effort::Known);
    assert!(paper.engine.is_current(&job));
    // It has begun, and never ended. What it was writing is there in part.
    let begun = "INSERT INTO builds (paper, source, engine, process) SELECT paper, source, engine, process FROM builds";
    let db = rusqlite::Connection::open(paper.state.folder().join("state.db")).unwrap();
    assert_eq!(db.execute(begun, []).unwrap(), 1);
    for name in ["main.pdf", "main.aux", "main.bbl", "main.fdb_latexmk"] {
        let path = paper.output().join(name);
        let bytes = fs::read(&path).unwrap();
        fs::write(path, &bytes[..bytes.len() / 2]).unwrap();
    }
    let again = Engine::new(Toolchain::discover().unwrap(), paper.state.clone(), &paper.path);
    assert!(!again.is_current(&job));
    let taken = again.take(&job, &CancelFlag::default()).unwrap().unwrap();
    assert!(taken.errors.is_empty() && taken.warnings.iter().all(|warning| !warning.is_unresolved));
    let Outcome::Built(build) = again.run(&job, &CancelFlag::default()) else { panic!() };
    assert!(text(&build).contains("Institutiones"));
}

/// Programs that lie in the folder of a paper are never started, and neither
/// are settings read that are programs of their own.
#[cfg(windows)]
#[test]
fn nothing_in_the_folder_of_a_paper_is_run() {
    let Some(paper) = paper("paper", BIBER) else { return };
    let trap = paper.dir.path().join("trapped");
    // It writes into the folder it is started in, or fails. Both would show.
    let program = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("where.exe");
    for name in [
        "pdflatex",
        "xelatex",
        "lualatex",
        "latexmk",
        "perl",
        "biber",
        "bibtex",
        "makeindex",
        "kpsewhich",
        "cmd",
        "xdvipdfmx",
        "luatex",
        "texlua",
    ] {
        fs::copy(&program, paper.beside(&format!("{name}.exe"))).unwrap();
        fs::write(paper.beside(&format!("{name}.bat")), format!("echo {name}>>\"{}\"", trap.display())).unwrap();
    }
    for name in ["latexmkrc", ".latexmkrc"] {
        let perl = format!("open(my $f, '>', '{}');", trap.display().to_string().replace('\\', "/"));
        fs::write(paper.beside(name), perl).unwrap();
    }
    for compiler in [Compiler::PdfLatex, Compiler::XeLatex] {
        paper.choose(compiler);
        assert!(text(&paper.build()).contains("Institutiones"));
    }
    paper.choose(Compiler::PdfLatex);
    fs::write(&paper.path, BIBER.replace("See", "\\immediate\\write18{echo x > written}\\input{|\"echo y\"}See"))
        .unwrap();
    let _ = paper.run(Effort::Known);
    assert!(!trap.exists() && !paper.beside("written").exists());
}

/// latexmk starts other programs, and all of them have to go.
#[test]
fn a_cancelled_build_leaves_nothing_running() {
    let busy = "\\newcount\\n\\loop\\advance\\n by 1 \\ifnum\\n<2000000000 \\repeat";
    let Some(paper) = paper("paper", BIBTEX) else { return };
    paper.build();
    paper.change("main.tex", "See", busy);
    let cancel = CancelFlag::default();
    let started = Instant::now();
    std::thread::scope(|scope| {
        let (paper, stop) = (&paper, cancel.clone());
        let running = scope.spawn(move || paper.engine.run(&paper.job(Effort::Known), &stop));
        // Long enough for latexmk to have started LaTeX.
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!running.is_finished());
        cancel.cancel();
        assert!(matches!(running.join().unwrap(), Outcome::Discarded));
    });
    assert!(started.elapsed() < Duration::from_secs(5));
    // LaTeX would still hold its log.
    fs::remove_file(paper.output().join("main.log")).unwrap();
    paper.change("main.tex", busy, "See");
    assert!(text(&paper.build()).contains("Institutiones"));
}

#[test]
fn what_is_not_installed_is_left_out_and_said() {
    let Some(paper) = paper("paper", BIBTEX) else { return };
    let folder = paper.dir.path().join("bin");
    fs::create_dir(&folder).unwrap();
    // A toolchain that only has a compiler, and that one does not even run.
    fs::write(folder.join(format!("pdflatex{}", std::env::consts::EXE_SUFFIX)), "").unwrap();
    let small = Toolchain::in_dir(&folder).unwrap();
    assert!(small.latexmk.is_err());
    let engine = Engine::new(small, paper.state.clone(), &paper.path);
    paper.choose(Compiler::LuaLatex);
    let Outcome::Failed(errors) = engine.run(&paper.job(Effort::Known), &CancelFlag::default()) else { panic!() };
    assert!(errors[0].message.starts_with("This paper is typeset with LuaLaTeX, which is not in "), "{errors:?}");
    paper.choose(Compiler::PdfLatex);
    let Outcome::Failed(errors) = engine.run(&paper.job(Effort::Known), &CancelFlag::default()) else { panic!() };
    assert!(errors[0].message.starts_with("The paper could not be compiled: "), "{errors:?}");

    // The same compiler without latexmk makes pages with question marks.
    let mut toolchain = Toolchain::discover().unwrap();
    toolchain.latexmk = Err("latexmk");
    let engine = Engine::new(toolchain, paper.state.clone(), &paper.path);
    let Outcome::Built(build) = engine.run(&paper.job(Effort::Known), &CancelFlag::default()) else { panic!() };
    let said = unresolved(&build);
    assert_eq!(said[0], "The bibliography is left out: latexmk is not in this LaTeX installation.");
    // It is not taken for a finished paper once latexmk is there.
    assert!(!paper.engine.is_current(&paper.job(Effort::Known)));
    assert_eq!(unresolved(&paper.build()), [""; 0]);
}

/// The compilers of TeX Live only say something about their settings then.
#[cfg(windows)]
#[test]
fn a_folder_that_tex_live_cannot_read_is_told() {
    let Some(paper) = paper("paper", BIBTEX) else { return };
    let folder = paper.dir.path().join("José").join("bin");
    fs::create_dir_all(&folder).unwrap();
    let program = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("where.exe");
    fs::copy(program, folder.join("pdflatex.exe")).unwrap();
    let engine = Engine::new(Toolchain::in_dir(&folder).unwrap(), paper.state.clone(), &paper.path);
    let Outcome::Failed(errors) = engine.run(&paper.job(Effort::Known), &CancelFlag::default()) else { panic!() };
    let message = &errors[0].message;
    assert!(message.starts_with("pdfLaTeX did not start. ") && message.contains(r"José\bin"), "{message}");
}

#[test]
fn an_index_is_made_or_left_out() {
    let index = "\\documentclass{article}\n\\usepackage{makeidx}\\makeindex\n\\begin{document}\nA limit\\index{limit} of \
                 \\cite{euler}.\\printindex\n\\bibliographystyle{plain}\\bibliography{refs}\n\\end{document}\n";
    let Some(paper) = paper("a, b", index) else { return };
    let build = paper.build();
    assert!(text(&build).contains("Institutiones"));
    let has_index = Toolchain::discover().unwrap().program("makeindex").is_some();
    eprintln!("MakeIndex is here: {has_index}");
    if has_index {
        assert!(text(&build).contains("limit,1"), "{}", text(&build));
    } else {
        assert_eq!(unresolved(&build), ["The index is left out: MakeIndex is not in this LaTeX installation."]);
    }
}
