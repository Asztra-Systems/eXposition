//! The history over the workspace, and what comes back from it.

use exposition_workspace::history::restore::{Outcome, Scope as What, write_file};
use exposition_workspace::history::{Author, Timeline, Version};
use exposition_workspace::runs::{End, Run, Stage};
use exposition_workspace::state::Lock;

use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document;

use super::projects::{Desk, desk, patiently};
use super::*;
use crate::file::SaveState;
use crate::over::Over;
use crate::past::{Past, Sight, Standing};
use crate::restoring::Phase;

const MAIN: &str =
    "\\documentclass{article}\n\\begin{document}\n\\input{open/proof}\n\\input{closed/proof}\n\\end{document}\n";
const OPEN: &str = "Book/open/proof.tex";
const CLOSED: &str = "Book/closed/proof.tex";

/// A project whose first version is there.
fn book() -> Desk {
    let mut desk = desk();
    desk.make(&[
        ("Book/main.tex", MAIN),
        (OPEN, "Consider this interval.\n"),
        (CLOSED, "Consider this interval.\n"),
        ("Book/notes.md", "A note.\n"),
    ]);
    let folder = desk.at("Book");
    desk.open(&folder);
    desk.until("the project was gone through", |desk| !desk.versions().is_empty());
    desk
}

impl Desk {
    fn timeline(&self) -> Arc<Timeline> {
        self.test.shell.state.tracked().unwrap()
    }

    fn versions(&self) -> Vec<Version> {
        self.timeline().versions().unwrap()
    }

    fn past(&self) -> Rc<Past> {
        self.test.shell.past.get_untracked().unwrap()
    }

    fn history(&mut self) -> Rc<Past> {
        let shell = self.test.shell.clone();
        shell.open_history();
        self.test.settle();
        self.past()
    }

    /// Write into a file as its editor does, and have it saved.
    fn change(&mut self, path: &str, text: &str) {
        let full = self.at(path);
        self.open(&full);
        self.test.focus(Region::Tabs);
        self.test.type_in(text);
        self.until("it is saved", |desk| desk.read(path).unwrap().starts_with(text));
    }

    fn source(&self, path: &str) -> Rc<crate::source::SourceView> {
        self.test.shell.sources.find(&self.at(path)).unwrap()
    }

    fn phase(&self) -> Option<Phase> {
        let over = self.test.shell.over.get_untracked();
        over.and_then(|over| if let Over::Restore(asked) = over { Some(asked.phase.get_untracked()) } else { None })
    }

    fn asks_to_restore(&mut self, version: &Version, what: What) {
        let shell = self.test.shell.clone();
        shell.ask_to_restore(&Rc::new(version.clone()), what);
        self.until("the plan is there", |desk| !matches!(desk.phase(), Some(Phase::Looking)));
    }

    /// Have another program take a file away, and wait until everybody knows of it.
    fn lose(&mut self, path: &str) {
        let (full, count) = (self.at(path), self.versions().len());
        patiently(|| fs::remove_file(&full));
        self.test.shell.look_again();
        let file = self.source(path).file.clone();
        self.until("it is missed", |_| file.save_state.get_untracked() == SaveState::Missing);
        // What was typed before is a version of its own then.
        self.until("the history has it", |desk| desk.versions().len() > count + 1);
    }

    /// Bring it back, and agree to what is shown.
    fn restore(&mut self, version: &Version, what: What) {
        self.asks_to_restore(version, what);
        assert!(matches!(self.phase(), Some(Phase::Ready { .. })));
        self.test.settle();
        // From the button that has the keyboard to the one that does it.
        self.test.press(NamedKey::Tab);
        self.test.press(NamedKey::Enter);
        self.until("it is done", |desk| match desk.phase() {
            Some(Phase::Refused(reason)) => panic!("{reason}"),
            phase => phase.is_none(),
        });
    }

    fn question(&self) -> Option<String> {
        let over = self.test.shell.over.get_untracked();
        over.and_then(|over| if let Over::Question(question) = over { Some(question.text.clone()) } else { None })
    }
}

#[test]
fn nothing_reaches_the_workspace_below_the_history() {
    let mut desk = book();
    desk.change(CLOSED, "Now ");
    desk.test.focus(Region::Lemma);
    desk.test.control("j");
    desk.test.type_in("a draft");
    let shell = desk.test.shell.clone();
    let layout = shell.panes.layout.get_untracked();
    let caret = desk.source(CLOSED).left();

    let past = desk.history();
    assert_eq!(past.versions.get_untracked().len(), 1);
    assert_eq!(past.waiting.get_untracked().len(), 1, "what was written since is told");
    desk.test.type_in("lost");
    for key in ["b", "e", "j", "m", "z", "h", "p", ",", "s"] {
        desk.test.control(key);
    }
    desk.test.press(NamedKey::Enter);
    desk.test.press(NamedKey::Tab);
    desk.test.type_in("lost");
    assert!(shell.past.get_untracked().is_some());
    // First the comparison goes, then the history.
    past.is_comparing.set(true);
    desk.test.press(NamedKey::Escape);
    assert!(shell.past.get_untracked().is_some() && !past.is_comparing.get_untracked());
    desk.test.press(NamedKey::Escape);
    assert!(shell.past.get_untracked().is_none());

    assert_eq!(shell.panes.layout.get_untracked(), layout);
    assert_eq!(desk.source(CLOSED).left(), caret);
    assert_eq!(desk.source(CLOSED).file.text(), "Now Consider this interval.\n");
    // The keyboard is where it was.
    desk.test.type_in("!");
    assert_eq!(desk.test.draft(), "a draft!");
}

#[test]
fn a_version_is_looked_at_and_compared_with_now() {
    let mut desk = book();
    desk.change(CLOSED, "Now ");
    let past = desk.history();
    past.look_at("closed/proof.tex".into());
    let is_closed = |desk: &Desk| {
        let shown = desk.past().shown.get_untracked();
        shown.is_some_and(|shown| shown.path == "closed/proof.tex")
    };
    desk.until("the old text is there", is_closed);
    assert_eq!(past.shown.get_untracked().unwrap().text, "Consider this interval.\n");
    past.is_comparing.set(true);
    desk.until("both are", |desk| desk.past().shown.get_untracked().is_some_and(|shown| shown.is_compared));
    let shown = past.shown.get_untracked().unwrap();
    assert_eq!(shown.text, "Consider this interval.\nNow Consider this interval.\n");
    assert_eq!(shown.changes.len(), 1);
    let standings: Vec<_> = past.items.get_untracked().iter().map(|item| item.standing.clone()).collect();
    assert_eq!(standings, [Standing::Changed, Standing::Same, Standing::Same, Standing::Same]);
    // A name stays with it, and with what is chosen.
    let shell = desk.test.shell.clone();
    let version = past.version.get_untracked().unwrap();
    desk.timeline().set_name(version.number, Some("Before")).unwrap();
    past.refresh();
    assert_eq!(past.version.get_untracked().unwrap().name.as_deref(), Some("Before"));
    shell.remove_name(&version);
    assert_eq!(past.version.get_untracked().unwrap().name, None);
}

#[test]
fn a_file_that_is_written_again_can_be_restored_at_once() {
    let mut desk = book();
    let first = desk.versions().remove(0);
    desk.change(CLOSED, "Now ");
    desk.lose(CLOSED);
    let file = desk.source(CLOSED).file.clone();
    desk.test.focus(Region::Tabs);
    desk.test.type_in("and ");
    file.write_again();
    desk.until("it is there again", |_| file.save_state.get_untracked() == SaveState::Saved);
    desk.test.type_in("again ");
    let text = "Now and again Consider this interval.\n";
    desk.until("it is saved", |desk| desk.read(CLOSED).as_deref() == Some(text));
    let count = desk.versions().len();
    for what in [What::Project, What::File("closed/proof.tex".into())] {
        desk.asks_to_restore(&first, what);
        let Some(Phase::Ready { plan, .. }) = desk.phase() else { panic!("there is a plan") };
        assert_eq!(plan.obstacles, []);
        desk.test.press(NamedKey::Escape);
    }
    assert_eq!(desk.versions().len(), count, "what was written again is no version yet");
    desk.restore(&first, What::File("closed/proof.tex".into()));
    assert_eq!(fs::read(desk.at(CLOSED)).unwrap(), b"Consider this interval.\n");
    assert_eq!(file.text(), "Consider this interval.\n");
    let before = desk.versions().into_iter().find(|version| version.is_before_restore).unwrap();
    desk.restore(&before, What::Project);
    assert_eq!(fs::read(desk.at(CLOSED)).unwrap(), text.as_bytes());
}

#[test]
fn a_file_comes_back_as_one_step_of_its_editor_and_goes_again() {
    let mut desk = book();
    let first = desk.versions().remove(0);
    desk.change(CLOSED, "Now ");
    desk.change(OPEN, "Also ");
    desk.history();
    desk.restore(&first, What::File("closed/proof.tex".into()));
    assert_eq!(desk.read(CLOSED).unwrap(), "Consider this interval.\n");
    assert_eq!(desk.read(OPEN).unwrap(), "Also Consider this interval.\n");
    let source = desk.source(CLOSED);
    assert_eq!(source.file.text(), "Consider this interval.\n");
    assert!(source.file.settle());

    let versions = desk.versions();
    let [restored, before, _] = &versions[..] else { panic!("{versions:#?}") };
    assert_eq!(
        (restored.origin.as_ref().map(|from| from.version), restored.authors()),
        (Some(first.number), vec![Author::Restored])
    );
    assert!(before.is_before_restore && before.authors() == [Author::You]);
    // It is one step, and what was typed before it is another.
    desk.test.press(NamedKey::Escape);
    let closed = desk.at(CLOSED);
    desk.open(&closed);
    desk.test.control("z");
    assert_eq!(source.file.text(), "Now Consider this interval.\n");
    desk.until("that is saved too", |desk| desk.read(CLOSED).unwrap().starts_with("Now"));
    // Back again from the history, to what it was before.
    desk.restore(before, What::Project);
    assert_eq!(desk.read(CLOSED).unwrap(), "Now Consider this interval.\n");
}

#[test]
fn a_file_with_other_line_endings_is_opened_anew() {
    let mut desk = desk();
    desk.make(&[("Book/main.tex", &MAIN.replace('\n', "\r\n")), (OPEN, "One.\n"), (CLOSED, "Two.\n")]);
    let folder = desk.at("Book");
    desk.open(&folder);
    desk.until("the project was gone through", |desk| !desk.versions().is_empty());
    let first = desk.versions().remove(0);
    let shell = desk.test.shell.clone();
    desk.test.shell.assistant.thread().set_draft("Is it right?");
    // Another program changed all the lines of the main document.
    fs::write(desk.at("Book/main.tex"), MAIN.replace("open/proof", "open/proof.tex")).unwrap();
    shell.look_again();
    desk.until("the window has it", |desk| desk.test.text().contains("proof.tex}"));
    let open = desk.at(OPEN);
    desk.open(&open);
    desk.restore(&first, What::Project);
    assert_eq!(desk.read("Book/main.tex").unwrap(), MAIN.replace('\n', "\r\n"));
    assert_eq!(desk.test.text().replace("\r\n", "\n"), MAIN);
    assert_eq!(desk.test.draft(), "Is it right?");
    assert_eq!(shell.sources.list.get_untracked().len(), 2);
    assert_eq!(Effect::untrack(|| shell.front_path()), Some(open), "what was in front stays there");
    // It can be written on, with the ends it has.
    desk.test.session().source.file.document().edit_single(
        Selection::caret(0, CursorAffinity::Backward),
        "% x\n",
        EditType::InsertChars,
    );
    desk.until("that is saved", |desk| desk.read("Book/main.tex").unwrap().starts_with("% x\r\n"));
}

#[test]
fn files_that_are_gone_come_back_into_their_editors() {
    let mut desk = book();
    let first = desk.versions().remove(0);
    let text = "Consider this interval.\n";
    let paths = [OPEN, CLOSED];
    let shell = desk.test.shell.clone();
    for path in paths {
        let path = desk.at(path);
        desk.open(&path);
    }
    // The lines of one end otherwise by now, so it has to be opened anew.
    patiently(|| fs::write(desk.at(CLOSED), text.replace('\n', "\r\n")));
    shell.look_again();
    desk.until("it is read again", |desk| desk.source(CLOSED).file.line_ending == "\r\n");
    let is = |desk: &Desk, path: &str, state| desk.source(path).file.save_state.get_untracked() == state;
    paths.iter().for_each(|path| patiently(|| fs::remove_file(desk.at(path))));
    shell.look_again();
    desk.until("both are missed", |desk| paths.iter().all(|path| is(desk, path, SaveState::Missing)));
    desk.restore(&first, What::Project);
    for path in paths {
        let file = desk.source(path).file.clone();
        assert_eq!((desk.read(path).unwrap().as_str(), file.text().as_str()), (text, text));
        assert!(is(&desk, path, SaveState::Saved));
        assert_eq!(file.never_saved.get_untracked(), None, "all of it was saved");
        file.write_in(&[(0..0, "Now. ".into())]);
        desk.until("it is saved there", |desk| desk.read(path).unwrap() == format!("Now. {text}"));
    }
    // What is only in the window is not given up for it.
    patiently(|| fs::remove_file(desk.at(OPEN)));
    desk.source(OPEN).file.write_in(&[(0..0, "Mine. ".into())]);
    desk.until("it is missed", |desk| is(desk, OPEN, SaveState::Missing));
    desk.asks_to_restore(&first, What::Project);
    assert!(matches!(desk.phase(), Some(Phase::Refused(reason)) if reason.contains("cannot be saved now")));
}

#[test]
fn a_version_that_is_no_text_leaves_the_open_file_as_it_is() {
    let mut desk = desk();
    desk.make(&[("Book/main.tex", MAIN), (OPEN, "An open proof.\n"), (CLOSED, "")]);
    let bytes = b"caf\xE9\n";
    fs::write(desk.at(CLOSED), bytes).unwrap();
    desk.open(&desk.at("Book"));
    desk.until("the project was gone through", |desk| !desk.versions().is_empty());
    let first = desk.versions().remove(0);
    fs::write(desk.at(CLOSED), "A closed proof.\n").unwrap();
    desk.timeline().observe(&[], || false).unwrap();
    desk.open(&desk.at(CLOSED));
    let file = desk.source(CLOSED).file.clone();
    desk.restore(&first, What::File("closed/proof.tex".into()));
    assert_eq!(fs::read(desk.at(CLOSED)).unwrap(), bytes);
    assert!(Rc::ptr_eq(&desk.source(CLOSED).file, &file) && !file.is_read_only());
    assert_eq!(file.text(), "A closed proof.\n");
    assert!(desk.trouble().contains("not UTF-8"), "{}", desk.trouble());
    desk.until("it asks which one stays", |_| file.save_state.get_untracked() == SaveState::ChangedOnDisk);
}

#[test]
fn a_change_by_another_program_is_shown_before_it_is_replaced() {
    let mut desk = book();
    let first = desk.versions().remove(0);
    desk.change(CLOSED, "Now ");
    let shell = desk.test.shell.clone();
    shell.ask_to_restore(&Rc::new(first), What::Project);
    desk.until("the plan is there", |desk| matches!(desk.phase(), Some(Phase::Ready { .. })));
    fs::write(desk.at("Book/notes.md"), "Another note.\n").unwrap();
    desk.test.press(NamedKey::Tab);
    desk.test.press(NamedKey::Enter);
    desk.until("it is shown again", |desk| matches!(desk.phase(), Some(Phase::Ready { is_other: true, .. })));
    assert_eq!(desk.read("Book/notes.md").unwrap(), "Another note.\n");
    assert!(desk.read(CLOSED).unwrap().starts_with("Now"), "nothing was written");
    let Some(Phase::Ready { plan, .. }) = desk.phase() else { panic!() };
    assert_eq!(plan.steps.iter().map(|step| step.path.as_str()).collect::<Vec<_>>(), ["closed/proof.tex", "notes.md"]);
    // The file that was let go of is saved again as before.
    desk.test.press(NamedKey::Escape);
    desk.test.focus(Region::Tabs);
    desk.test.type_in("and then ");
    desk.until("it is saved", |desk| desk.read(CLOSED).unwrap().starts_with("Now and then"));
}

#[test]
fn files_that_came_later_send_a_version_to_a_folder_of_its_own() {
    let mut desk = book();
    let first = desk.versions().remove(0);
    let shell = desk.test.shell.clone();
    let folder = desk.at("Book");
    shell.tree.name(crate::explorer::Naming::NewFile(folder));
    desk.test.settle();
    shell.finish_naming("later.tex");
    desk.test.settle();
    desk.change("Book/later.tex", "Later.");
    desk.asks_to_restore(&first, What::Project);
    let Some(Phase::Ready { plan, .. }) = desk.phase() else { panic!() };
    assert!(!plan.is_possible());
    // Its first button gives up, and its second one leads there.
    desk.test.press(NamedKey::Tab);
    desk.test.press(NamedKey::Enter);
    assert!(matches!(shell.over.get_untracked(), Some(Over::Recover(_))));
    desk.test.press(NamedKey::Enter);
    desk.until("it is there", |desk| desk.question().is_some_and(|text| text.contains("stays as it is")));
    let made = fs::read_dir(desk.at("")).unwrap().flatten().map(|entry| entry.path());
    let made = made.filter(|path| !path.ends_with("Book")).collect::<Vec<_>>();
    assert_eq!(made.len(), 1);
    assert_eq!(fs::read_to_string(made[0].join("main.tex")).unwrap(), MAIN);
    assert!(!made[0].join("later.tex").exists() && desk.at("Book/later.tex").exists());
}

#[test]
fn a_restore_that_was_cut_short_is_told_of_and_taken_back() {
    let mut desk = book();
    let first = desk.versions().remove(0);
    desk.change(CLOSED, "Now ");
    desk.change(OPEN, "Also ");
    let timeline = desk.timeline();
    desk.test.shell.end_stretch();
    // As if the program had ended after the first of two files.
    let plan = timeline.plan(first.number, &What::Project).unwrap();
    let mut count = 0;
    let outcome = timeline.restore(&plan, &[], |path, step, bytes| {
        count += 1;
        if count > 1 {
            let source = std::io::Error::other("the disk is gone");
            return Err(exposition_workspace::files::FileError::Io { path: path.to_path_buf(), source });
        }
        write_file(path, step, bytes)
    });
    assert!(matches!(outcome, Outcome::Stopped(_)));
    drop(timeline);

    let folder = desk.at("Book");
    let mut desk = desk.again();
    desk.open(&folder);
    desk.until("it is told", |desk| desk.question().is_some());
    let text = desk.question().unwrap();
    assert!(text.contains("closed/proof.tex is as it was then. open/proof.tex is still as before."), "{text}");
    // Go back, which is the last of its buttons.
    (0..3).for_each(|_| desk.test.press(NamedKey::Tab));
    desk.test.press(NamedKey::Enter);
    desk.until("the plan is there", |desk| matches!(desk.phase(), Some(Phase::Ready { .. })));
    desk.test.press(NamedKey::Tab);
    desk.test.press(NamedKey::Enter);
    desk.until("it is done", |desk| desk.phase().is_none());
    assert_eq!(desk.read(CLOSED).unwrap(), "Now Consider this interval.\n");
    assert_eq!(desk.read(OPEN).unwrap(), "Also Consider this interval.\n");
    assert_eq!(desk.timeline().interrupted().unwrap(), None);
}

#[test]
fn nothing_is_restored_while_lemma_is_at_work() {
    let mut desk = book();
    let first = desk.versions().remove(0);
    desk.change(CLOSED, "Now ");
    let state = desk.test.shell.state.clone();
    let lemma = Lock::try_take(&state.lemma_lock()).unwrap().unwrap();
    let run = Run::new(&desk.at("Book/main.tex"), "Correct this.".into(), None);
    assert!(state.accept(&run).unwrap());
    state.change_run(&run.id, |run| run.stage = Stage::Prepared).unwrap();
    desk.asks_to_restore(&first, What::Project);
    assert!(matches!(desk.phase(), Some(Phase::Busy(_))));
    // Its first button gives up, and its second one stops Lemma. None restores.
    desk.until("it goes on looking", |desk| matches!(desk.phase(), Some(Phase::Busy(_))));
    assert!(desk.read(CLOSED).unwrap().starts_with("Now"));
    state.change_run(&run.id, |run| run.end = Some(End::Withheld("Proof".into()))).unwrap();
    drop(lemma);
    desk.until("Lemma is done", |desk| {
        std::thread::sleep(Duration::from_millis(20));
        matches!(desk.phase(), Some(Phase::Ready { .. }))
    });
    desk.test.press(NamedKey::Tab);
    desk.test.press(NamedKey::Enter);
    desk.until("it is done", |desk| desk.phase().is_none());
    assert_eq!(desk.read(CLOSED).unwrap(), "Consider this interval.\n");
}

#[test]
fn a_project_without_a_paper_has_a_history_of_its_files() {
    let mut desk = desk();
    desk.make(&[
        ("Lean/lean-toolchain", "leanprover/lean4:v4.9.0\n"),
        ("Lean/Proof.lean", "theorem one : 1 = 1 := rfl\n"),
    ]);
    let folder = desk.at("Lean");
    desk.open(&folder);
    desk.until("the project was gone through", |desk| !desk.versions().is_empty());
    let past = desk.history();
    assert_eq!(past.sight.get_untracked(), Sight::NoPaper);
    desk.until("a file is shown", |desk| desk.past().shown.get_untracked().is_some());
    assert!(past.shown.get_untracked().unwrap().text.contains("leanprover"));
    // Another project has a history of its own, and this one is put away.
    desk.make(&[("Other/main.tex", "Other.\n")]);
    let other = desk.at("Other");
    desk.open(&other);
    assert!(desk.test.shell.past.get_untracked().is_none());
    desk.until("that one was gone through", |desk| !desk.versions().is_empty());
    assert_eq!(desk.versions().len(), 1);
}
