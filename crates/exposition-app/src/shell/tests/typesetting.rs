//! When a paper is compiled and with what, and what leaves the window. These need
//! a LaTeX installation, and pass without one.

use std::rc::Rc;

use exposition_workspace::builds::BuildOutcome;
use exposition_workspace::state::PaperId;
use exposition_workspace::tex::pdf::PdfDocument;
use exposition_workspace::tex::{CancelFlag, Compiler, Effort, Engine, Job, Toolchain};

use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document;

use super::projects::{Desk, desk, patiently};
use super::*;
use crate::file::SaveState;
use crate::over::Question;
use crate::publish::{Order, Standing, Way};

const HEAD: &str = "\\documentclass{article}\n\\begin{document}\n";
/// Keeps LaTeX busy for a good while, but not for ever.
const SLOW: &str = "\\newcount\\n\\loop\\advance\\n by 1 \\ifnum\\n<4000000\\repeat ";
const ENDLESS: &str = "\\newcount\\n\\loop\\advance\\n by 0\\ifnum\\n<9\\repeat";

fn paper(text: &str) -> Option<Desk> {
    Toolchain::discover()?;
    let mut desk = desk();
    desk.make(&[("Book/main.tex", &format!("{HEAD}{text}\n\\end{{document}}\n"))]);
    let main = desk.at("Book");
    desk.open(&main);
    desk.until("the first build ends", |desk| !is_busy(desk) && state(desk) != BuildState::NotBuilt);
    Some(desk)
}

fn is_busy(desk: &Desk) -> bool {
    desk.test.session().paper.building.get_untracked()
}

fn state(desk: &Desk) -> BuildState {
    desk.test.session().paper.build_state.get_untracked()
}

fn is_outdated(desk: &Desk) -> bool {
    desk.test.session().paper.outdated.get_untracked()
}

/// The words on the pages.
fn words(desk: &Desk) -> String {
    let build = desk.test.session().paper.build.get_untracked();
    let build = build.expect("there are pages");
    build.pages.iter().flat_map(|page| page.glyphs()).filter_map(|glyph| glyph.text.clone()).collect()
}

/// Write over the paper in its editor, and save it.
fn rewrite(desk: &mut Desk, text: &str) {
    let file = desk.test.session().source.file.clone();
    let whole = Selection::region(0, file.text().len(), CursorAffinity::Backward);
    file.document().edit_single(whole, &format!("{HEAD}{text}\n\\end{{document}}\n"), EditType::Other);
    assert!(file.settle());
    desk.test.settle();
}

/// Write over a file in its editor, and leave it to the window to save it.
fn retype(desk: &mut Desk, name: &str, text: &str) {
    let path = desk.at(name);
    desk.open(&path);
    let session = desk.test.session();
    let is_main = session.paper.path() == path;
    let other = || desk.test.shell.sources.find(&path).unwrap().file.clone();
    let file = if is_main { session.source.file.clone() } else { other() };
    let whole = Selection::region(0, file.text().len(), CursorAffinity::Backward);
    file.document().edit_single(whole, text, EditType::Other);
}

fn whole(text: &str) -> String {
    format!("{HEAD}{text}\n\\end{{document}}\n")
}

/// Export the pages without waiting for anything, and read them.
fn exported(desk: &mut Desk) -> String {
    let pdf = desk.at("out.pdf");
    let _ = fs::remove_file(&pdf);
    desk.test.shell.publish(order(Way::Pdf, &pdf));
    desk.until("it is exported", |_| pdf.is_file());
    let pages = PdfDocument::open(fs::read(pdf).unwrap()).unwrap();
    let glyphs = (0..pages.page_count()).flat_map(|page| pages.extract_glyphs(page).unwrap());
    glyphs.filter_map(|glyph| glyph.text).collect()
}

pub fn question(desk: &Desk) -> Option<Rc<Question>> {
    match desk.test.shell.over.get_untracked() {
        Some(Over::Question(question)) => Some(question),
        _ => None,
    }
}

pub fn answer(desk: &mut Desk, label: &str) {
    let question = question(desk).expect("a question");
    let choice = question.choices.iter().find(|choice| choice.label == label).expect(label);
    desk.test.shell.close_over();
    (choice.action)(&desk.test.shell);
    desk.test.settle();
}

pub fn notice(desk: &Desk) -> String {
    desk.test.session().notice.get_untracked().unwrap_or_default()
}

pub fn order(way: Way, to: &Path) -> Order {
    Order { to: Some(to.to_path_buf()), ..Order::new(way) }
}

#[test]
fn a_paper_can_wait_until_it_is_to_be_compiled() {
    let Some(mut desk) = paper("One.") else { return };
    desk.test.session().paper.set_by_hand(true);
    rewrite(&mut desk, "Two.");
    desk.until("it is marked", is_outdated);
    assert_eq!((is_busy(&desk), words(&desk)), (false, "One.1".into()));
    // What was compiled is there again.
    rewrite(&mut desk, "One.");
    desk.until("the mark is gone", |desk| !is_outdated(desk));
    rewrite(&mut desk, "Three.");
    desk.until("it is marked", is_outdated);

    // It is so after coming back too, with the pages of before to read.
    let mut desk = desk.again();
    let book = desk.at("Book");
    desk.open(&book);
    desk.until("the earlier pages are there", |desk| {
        is_outdated(desk) && desk.test.session().paper.build.with_untracked(Option::is_some)
    });
    assert_eq!((words(&desk), state(&desk)), ("One.1".into(), BuildState::NotBuilt));
    desk.test.press(NamedKey::F5);
    desk.until("it is compiled", |desk| !is_busy(desk) && !is_outdated(desk));
    assert_eq!((words(&desk), state(&desk)), ("Three.1".into(), BuildState::Built));

    rewrite(&mut desk, "Four.");
    desk.until("it is marked", is_outdated);
    desk.test.session().paper.set_by_hand(false);
    desk.until("it catches up", |desk| words(desk) == "Four.1");
}

#[test]
fn a_build_that_was_stopped_waits_for_the_next_save() {
    let Some(mut desk) = paper("One.") else { return };
    rewrite(&mut desk, "\\newcount\\n\\loop\\advance\\n by 0\\ifnum\\n<9\\repeat");
    desk.until("it runs", is_busy);
    std::thread::sleep(Duration::from_millis(300));
    desk.test.session().paper.stop();
    desk.until("it is stopped", |desk| !is_busy(desk));
    assert!(is_outdated(&desk));
    // Looking at the files is no reason to begin again.
    desk.test.session().paper.see_whether_current();
    std::thread::sleep(Duration::from_millis(100));
    desk.test.settle();
    assert_eq!((is_busy(&desk), words(&desk)), (false, "One.1".into()));
    rewrite(&mut desk, "Two.");
    desk.until("the next one is built", |desk| words(desk) == "Two.1" && !is_outdated(desk));
}

#[test]
fn a_chapter_that_is_saved_ends_a_stop() {
    let Some(mut desk) = paper("One \\input{part}.") else { return };
    desk.make(&[("Book/part.tex", "\\newcount\\n\\loop\\advance\\n by 0\\ifnum\\n<9\\repeat")]);
    let session = desk.test.session();
    session.compile(Effort::Again);
    desk.until("it runs", is_busy);
    std::thread::sleep(Duration::from_millis(300));
    session.paper.stop();
    desk.until("it is stopped", |desk| !is_busy(desk) && is_outdated(desk));
    let part = desk.at("Book/part.tex");
    desk.open(&part);
    let file = desk.test.shell.sources.find(&part).unwrap().file.clone();
    let whole = Selection::region(0, file.text().len(), CursorAffinity::Backward);
    file.document().edit_single(whole, "two", EditType::Other);
    assert!(file.settle());
    desk.until("it is built", |desk| {
        desk.test.session().paper.build.with_untracked(Option::is_some) && words(desk) == "Onetwo.1"
    });
}

#[test]
fn pages_that_someone_else_made_are_shown_before_they_count() {
    let Some(mut desk) = paper("One.") else { return };
    desk.test.session().paper.set_by_hand(true);
    rewrite(&mut desk, "Two.");
    desk.until("it is marked", is_outdated);
    // As Lemma does it, with an engine of its own.
    let path = desk.at("Book/main.tex");
    let engine = Engine::new(Toolchain::discover().unwrap(), desk.test.shell.state.clone(), &path);
    let file = exposition_workspace::files::load(&path).unwrap();
    let job =
        Job { revision: 0, path, source: file.text.into(), hash: file.hash, effort: Effort::Known, texts: Vec::new() };
    assert!(matches!(engine.check(&job, &CancelFlag::default()), BuildOutcome::Built { .. }));
    desk.test.session().paper.see_whether_current();
    desk.until("the mark is gone", |desk| !is_outdated(desk));
    assert_eq!(words(&desk), "Two.1");
}

/// A build is known to whoever asks for it. That does not put it in the window.
#[test]
fn the_window_catches_up_with_what_an_export_compiled() {
    let Some(mut desk) = paper("One \\input{part}.") else { return };
    desk.make(&[("Book/part.tex", "two")]);
    desk.test.session().paper.see_whether_current();
    desk.until("the part is there", |desk| state(desk) == BuildState::Built && !is_busy(desk));
    assert_eq!(words(&desk), "Onetwo.1");
    // Another program changes it, and nobody has come back to the window yet.
    desk.make(&[("Book/part.tex", "six")]);
    assert_eq!(exported(&mut desk), "Onesix.1");
    desk.until("the window shows them too", |desk| words(desk) == "Onesix.1" && !is_busy(desk));

    // The same if it is Lemma who compiles.
    desk.make(&[("Book/part.tex", "ten")]);
    let path = desk.at("Book/main.tex");
    let engine = Engine::new(Toolchain::discover().unwrap(), desk.test.shell.state.clone(), &path);
    let file = exposition_workspace::files::load(&path).unwrap();
    let job =
        Job { revision: 0, path, source: file.text.into(), hash: file.hash, effort: Effort::Known, texts: Vec::new() };
    assert!(matches!(engine.check(&job, &CancelFlag::default()), BuildOutcome::Built { .. }));
    desk.test.session().paper.see_whether_current();
    desk.until("the window shows Lemma's too", |desk| words(desk) == "Oneten.1");
}

#[test]
fn a_paper_keeps_its_compiler_wherever_it_goes() {
    let Some(mut desk) = paper("\\ifdefined\\XeTeXversion Xe\\else Pdf\\fi") else { return };
    let session = desk.test.session();
    assert_eq!(words(&desk), "Pdf1");
    if !session.paper.compilers().contains(&Compiler::XeLatex) {
        return;
    }
    session.paper.choose_compiler(Compiler::XeLatex);
    desk.until("it is typeset anew", |desk| words(desk) == "Xe1");
    let (from, to) = (desk.at("Book/main.tex"), desk.at("Book/paper.tex"));
    session.source.file.arrived(&to, None);
    let state = desk.test.shell.state.clone();
    // Another paper may come to be where it was.
    assert_eq!(state.typesetting(&PaperId::of(&from)).compiler, None);
    assert_eq!(state.typesetting(&PaperId::of(&to)).compiler, Some(Compiler::XeLatex));
}

#[test]
fn what_is_exported_is_the_paper_as_it_is_now() {
    let Some(mut desk) = paper("One.") else { return };
    let pdf = desk.at("out.pdf");
    desk.test.session().paper.set_by_hand(true);
    rewrite(&mut desk, "Two.");
    desk.until("it is marked", is_outdated);
    desk.test.shell.publish(order(Way::Pdf, &pdf));
    desk.until("it is exported", |desk| notice(desk).starts_with("Exported out.pdf"));
    // The window shows the same pages.
    desk.until("they are shown", |desk| words(desk) == "Two.1" && !is_outdated(desk));
    let two = fs::read(&pdf).unwrap();

    // What does not compile has no pages of its own.
    rewrite(&mut desk, "\\nothing");
    desk.test.shell.publish(order(Way::Pdf, &pdf));
    desk.until("it is asked", |desk| question(desk).is_some());
    let asked = question(&desk).unwrap();
    assert_eq!(asked.title, "The paper does not compile");
    assert!(asked.text.starts_with("main.tex:3 Undefined control sequence"), "{}", asked.text);
    fs::remove_file(&pdf).unwrap();
    answer(&mut desk, "Export the earlier version");
    desk.until("the earlier one is exported", |_| pdf.is_file());
    assert_eq!(fs::read(&pdf).unwrap(), two);

    // Consent to one shortcoming is none to a worse one.
    desk.test.shell.publish(Order { accepted: Standing::Unresolved, ..order(Way::Pdf, &pdf) });
    desk.until("it is asked", |desk| question(desk).is_some());
    answer(&mut desk, "Cancel");

    rewrite(&mut desk, "See \\ref{none}.");
    desk.test.shell.publish(order(Way::Pdf, &pdf));
    desk.until("it is asked", |desk| question(desk).is_some());
    assert_eq!(question(&desk).unwrap().title, "Something is unresolved");
    fs::remove_file(&pdf).unwrap();
    answer(&mut desk, "Export anyway");
    desk.until("it is exported", |_| pdf.is_file());
}

#[test]
fn an_export_takes_what_was_typed_last() {
    let Some(mut desk) = paper("One.") else { return };
    desk.make(&[("Book/part.tex", "text"), ("Book/refs.bib", "@misc{key, title={Old}}")]);
    // Nothing of this is saved when the export begins.
    retype(&mut desk, "Book/main.tex", &whole("Two \\input{part}."));
    assert_eq!(exported(&mut desk), "Twotext.1");
    retype(&mut desk, "Book/part.tex", "words");
    assert_eq!(exported(&mut desk), "Twowords.1");
    desk.until("the window shows them too", |desk| words(desk) == "Twowords.1");
    if Toolchain::discover().unwrap().latexmk.is_err() {
        return;
    }
    retype(&mut desk, "Book/main.tex", &whole("\\cite{key}\\bibliographystyle{plain}\\bibliography{refs}"));
    assert!(exported(&mut desk).contains("[1]Old."));
    retype(&mut desk, "Book/refs.bib", "@misc{key, title={New}}");
    assert!(exported(&mut desk).contains("[1]New."));
}

#[test]
fn an_export_during_a_build_is_of_that_text_or_none() {
    let Some(mut desk) = paper("One.") else { return };
    rewrite(&mut desk, &format!("{SLOW}Two."));
    desk.until("it runs", is_busy);
    assert_eq!(exported(&mut desk), "Two.1");
    // The window and the export share one build.
    let session = desk.test.session();
    let count = desk.test.shell.state.count_builds(&PaperId::of(&session.paper.path()), session.paper.hash());
    assert_eq!(count.unwrap(), (1, 1));

    // Something newer is there before the pages are.
    let pdf = desk.at("out.pdf");
    fs::remove_file(&pdf).unwrap();
    rewrite(&mut desk, &format!("{SLOW}Three."));
    desk.test.shell.publish(order(Way::Pdf, &pdf));
    std::thread::sleep(Duration::from_millis(100));
    rewrite(&mut desk, "Four.");
    desk.until("it is said", |desk| notice(desk).starts_with("The paper changed"));
    desk.until("the newest is shown", |desk| words(desk) == "Four.1" && !is_busy(desk));
    assert!(!pdf.exists());
}

/// LaTeX keeps the main document open for as long as it runs, and Windows
/// replaces no file that is open.
#[test]
fn a_running_build_does_not_keep_the_text_from_being_saved() {
    let Some(mut desk) = paper("One.") else { return };
    for by_hand in [false, true] {
        let session = desk.test.session();
        session.paper.set_by_hand(by_hand);
        retype(&mut desk, "Book/main.tex", &whole(ENDLESS));
        assert!(session.source.file.settle());
        if by_hand {
            session.compile(Effort::Known);
        }
        desk.until("it runs", is_busy);
        std::thread::sleep(Duration::from_millis(300));
        desk.test.settle();
        assert!(is_busy(&desk));
        let text = if by_hand { "Three." } else { "Two." };
        // Left to autosave, as a researcher does.
        retype(&mut desk, "Book/main.tex", &whole(text));
        desk.until("it is saved", |desk| desk.read("Book/main.tex").unwrap() == whole(text));
        // The window hears of it a moment after the file is there.
        desk.until("it says so", |_| session.source.file.save_state.get_untracked() == SaveState::Saved);
        // What was asked for by hand is done for the newer text.
        desk.until("it is shown", |desk| words(desk) == format!("{text}1") && !is_busy(desk) && !is_outdated(desk));
    }
}

#[test]
fn what_another_program_wrote_is_typeset_without_being_asked_for() {
    let Some(mut desk) = paper("One.") else { return };
    let main = desk.at("Book/main.tex");
    patiently(|| fs::write(&main, whole("Two.")));
    desk.test.shell.look_again();
    desk.until("the new pages are shown", |desk| words(desk) == "Two.1" && !is_busy(desk));
    assert_eq!(desk.read("Book/main.tex").unwrap(), whole("Two."));
    // Its lines end otherwise, so it is another document now.
    patiently(|| fs::write(&main, whole("Three.").replace('\n', "\r\n")));
    desk.test.shell.look_again();
    let has_pages = |desk: &Desk| desk.test.session().paper.build.with_untracked(Option::is_some);
    desk.until("those are shown too", |desk| has_pages(desk) && words(desk) == "Three.1" && !is_busy(desk));
}

/// The build gave way to a save that did not get there.
#[cfg(windows)]
#[test]
fn what_is_saved_is_built_if_what_follows_cannot_be() {
    use std::os::windows::fs::OpenOptionsExt;
    let Some(mut desk) = paper("One.") else { return };
    rewrite(&mut desk, &format!("{SLOW}Two."));
    desk.until("it runs", is_busy);
    // Others may read and write it, but not replace it.
    let held = fs::OpenOptions::new().read(true).share_mode(3).open(desk.at("Book/main.tex")).unwrap();
    retype(&mut desk, "Book/main.tex", &whole("Three."));
    let file = desk.test.session().source.file.clone();
    assert!(!file.settle());
    desk.until("what is on disk is shown", |desk| words(desk) == "Two.1" && !is_busy(desk));
    drop(held);
    assert!(file.settle());
    desk.until("the rest is shown", |desk| words(desk) == "Three.1");
}

#[test]
fn an_older_build_never_shows_over_a_newer_text() {
    let Some(mut desk) = paper("One.") else { return };
    // The one before last is begun and overtaken, at another point each time.
    for (wait, text) in [(0, "Two."), (120, "Three."), (400, "Four.")] {
        rewrite(&mut desk, &format!("{SLOW}Old."));
        std::thread::sleep(Duration::from_millis(wait));
        rewrite(&mut desk, text);
        let new = format!("{text}1");
        desk.until("the newest is shown", |desk| {
            assert_ne!(words(desk), "Old.1");
            words(desk) == new && !is_busy(desk)
        });
        let build = desk.test.session().paper.build.get_untracked().unwrap();
        assert!(build.sources[0].text.contains(text), "the pages lead into the text they are of");
        assert_eq!(exported(&mut desk), new);
    }
}

#[test]
fn an_export_after_a_stop_compiles_and_can_be_stopped() {
    let Some(mut desk) = paper("One.") else { return };
    rewrite(&mut desk, &format!("{SLOW}Two."));
    desk.until("it runs", is_busy);
    std::thread::sleep(Duration::from_millis(100));
    desk.test.session().paper.stop();
    desk.until("it is stopped", |desk| !is_busy(desk));
    assert_eq!((words(&desk), is_outdated(&desk)), ("One.1".into(), true));
    assert_eq!(exported(&mut desk), "Two.1");
    desk.until("the window shows them too", |desk| words(desk) == "Two.1" && !is_outdated(desk));

    let pdf = desk.at("out.pdf");
    fs::remove_file(&pdf).unwrap();
    rewrite(&mut desk, ENDLESS);
    desk.test.shell.publish(order(Way::Pdf, &pdf));
    std::thread::sleep(Duration::from_millis(200));
    desk.test.session().paper.stop();
    desk.until("both are stopped", |desk| !is_busy(desk));
    std::thread::sleep(Duration::from_millis(200));
    desk.test.settle();
    assert!(!pdf.exists() && question(&desk).is_none());
    assert_eq!((words(&desk), is_outdated(&desk)), ("Two.1".into(), true));
}

#[test]
fn a_paper_that_does_not_compile_comes_back_with_its_last_pages() {
    let Some(mut desk) = paper("One.") else { return };
    rewrite(&mut desk, "\\nothing");
    desk.until("it failed", |desk| matches!(state(desk), BuildState::Failed(_)));
    let mut desk = desk.again();
    let (book, pdf) = (desk.at("Book"), desk.at("out.pdf"));
    desk.open(&book);
    desk.until("the earlier pages are there", |desk| {
        matches!(state(desk), BuildState::Failed(_)) && desk.test.session().paper.build.with_untracked(Option::is_some)
    });
    assert_eq!(words(&desk), "One.1");
    // They leave the window only as what they are.
    desk.test.shell.publish(order(Way::Pdf, &pdf));
    desk.until("it is asked", |desk| question(desk).is_some());
    assert!(question(&desk).unwrap().text.ends_with("from an earlier version, without your last changes."));
    answer(&mut desk, "Cancel");
    assert!(!pdf.exists());

    // Also if the first build after coming back is stopped.
    rewrite(&mut desk, ENDLESS);
    desk.until("it runs", is_busy);
    std::thread::sleep(Duration::from_millis(100));
    desk.test.session().paper.stop();
    desk.until("it is stopped", |desk| !is_busy(desk));
    let mut desk = desk.again();
    desk.open(&book);
    desk.until("it runs", is_busy);
    std::thread::sleep(Duration::from_millis(100));
    desk.test.session().paper.stop();
    desk.until("the earlier pages are there after a stop", |desk| {
        !is_busy(desk) && desk.test.session().paper.build.with_untracked(Option::is_some)
    });
    assert_eq!((words(&desk), is_outdated(&desk)), ("One.1".into(), true));
}

#[test]
fn a_bibliography_that_is_saved_ends_a_stop_and_a_note_does_not() {
    let Some(mut desk) = paper("One.") else { return };
    desk.make(&[("Book/refs.bib", ""), ("Book/notes.md", "")]);
    rewrite(&mut desk, ENDLESS);
    desk.until("it runs", is_busy);
    std::thread::sleep(Duration::from_millis(100));
    desk.test.session().paper.stop();
    desk.until("it is stopped", |desk| !is_busy(desk));
    for (name, starts) in [("Book/notes.md", false), ("Book/refs.bib", true)] {
        retype(&mut desk, name, "@misc{key, title={New}}");
        let file = desk.test.shell.sources.find(&desk.at(name)).unwrap().file.clone();
        assert!(file.settle());
        std::thread::sleep(Duration::from_millis(100));
        desk.test.settle();
        assert_eq!((is_busy(&desk), is_outdated(&desk)), (starts, true), "{name}");
    }
    desk.test.session().paper.stop();
    desk.until("it is stopped", |desk| !is_busy(desk));
}

#[test]
fn an_export_never_replaces_a_part_of_the_paper() {
    let Some(mut desk) = paper("One \\input{part.zip}.") else { return };
    // LaTeX does not care what a file is called.
    desk.make(&[("Book/part.zip", "text")]);
    desk.test.session().compile(Effort::Again);
    desk.until("the part is there", |desk| !is_busy(desk) && words(desk) == "Onetext.1");
    let part = desk.at("Book/part.zip");
    desk.test.shell.publish(order(Way::Sources, &part));
    desk.until("it is refused", |desk| question(desk).is_some());
    assert_eq!(question(&desk).unwrap().title, "Nothing was exported");
    assert_eq!(desk.read("Book/part.zip").unwrap(), "text");
    desk.test.shell.close_over();

    // Another file is asked about when it lies elsewhere.
    desk.make(&[("shared.tex", "shared")]);
    rewrite(&mut desk, "One \\input{../shared}.");
    let zip = desk.at("sources.zip");
    desk.test.shell.publish(order(Way::Sources, &zip));
    desk.until("it is asked", |desk| question(desk).is_some());
    assert!(question(&desk).unwrap().text.contains("shared.tex"));
    assert!(!zip.exists());
    answer(&mut desk, "Export without them");
    desk.until("it is exported", |desk| notice(desk).starts_with("Exported sources.zip with 1 file"));
}
