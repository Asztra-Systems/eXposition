//! Every document that is open: which one is in front, and the one way in and out.

use exposition_workspace::state::{PaperId, Typesetting};
use exposition_workspace::unsaved;
use floem::accessibility::tree_update;

use super::projects::{Desk, desk, patiently};
use super::*;
use crate::file::SaveState;

const OPEN: &str = "Book/open/proof.tex";

impl Desk {
    fn file(&self, path: &str) -> Rc<OpenFile> {
        self.test.shell.sources.find(&self.at(path)).unwrap().file.clone()
    }

    /// The names of the tabs that can be closed, as they are read out.
    fn closable(&self) -> Vec<String> {
        let tree = tree_update(self.test.window.root_id());
        let labels = tree.nodes.iter().filter_map(|(_, node)| node.label());
        labels.filter_map(|label| Some(label.strip_prefix("Close ")?.to_owned())).collect()
    }

    /// Close the tab of a file, as its button does.
    fn close(&mut self, path: &Path) {
        let shell = self.test.shell.clone();
        shell.close_document(&shell.document_at(path).unwrap());
        self.test.settle();
    }

    /// Have something at the top of the book deleted, up to where its files are about to go.
    pub(super) fn begin_to_delete(&mut self, name: &str) {
        let shell = self.test.shell.clone();
        let entry = project::list(&self.at("Book")).unwrap().into_iter().find(|entry| entry.name == name).unwrap();
        shell.ask_to_delete(&entry);
        self.test.settle();
        self.test.press(NamedKey::Tab);
        self.test.press(NamedKey::Enter);
        assert!(shell.is_deleting.get());
    }

    /// Whether this is in front, and what Ctrl+S saves.
    fn is_worked_on(&self, file: &Rc<OpenFile>) -> bool {
        let shell = &self.test.shell;
        self.front() == Some(file.path())
            && Effect::untrack(|| shell.file()).is_some_and(|front| Rc::ptr_eq(&front, file))
    }
}

/// Two chapters, of which the first is in front and has the keyboard.
fn book() -> Desk {
    let mut desk = desk();
    let book = desk.book("Book");
    for path in ["", "closed/proof.tex", "open/proof.tex"] {
        desk.open(&book.join(path));
    }
    desk
}

#[test]
fn a_renamed_chapter_in_front_stays_there_and_goes_on_being_saved() {
    let mut desk = book();
    let (book, shell) = (desk.at("Book"), desk.test.shell.clone());
    let file = desk.file(OPEN);
    let save = |desk: &mut Desk, text: &str, path: &str| {
        desk.test.focus(Region::Tabs);
        desk.test.window.type_text(text);
        desk.test.control("s");
        desk.until("it is saved there", |desk| desk.read(path).unwrap().contains(text));
    };
    shell.relocate(&desk.at(OPEN), &book, "opening.tex");
    desk.test.settle();
    assert!(desk.is_worked_on(&file));
    assert!(desk.closable().contains(&"opening.tex".into()), "{:?}", desk.closable());
    save(&mut desk, "New ", "Book/opening.tex");
    let kept = shell.projects.find(&book).unwrap();
    assert_eq!(kept.front.as_deref(), Some("opening.tex"), "that is where the project goes on next time");

    // The tabs hear of the new path from the file, whoever moved it.
    let to = book.join("last.tex");
    let reserved = file.reserve(&to).unwrap();
    file.leave();
    patiently(|| fs::rename(book.join("opening.tex"), &to));
    file.arrived(&to, reserved);
    desk.test.settle();
    assert!(desk.is_worked_on(&file));
    assert!(desk.closable().contains(&"last.tex".into()), "{:?}", desk.closable());
    save(&mut desk, "Quite ", "Book/last.tex");

    // Another program says nothing of what it does, so this is a file that is gone.
    patiently(|| fs::rename(&to, book.join("theirs.tex")));
    shell.look_again();
    desk.until("it is missed", |_| file.save_state.get_untracked() == SaveState::Missing);
    assert!(desk.is_worked_on(&file));
    desk.test.focus(Region::Tabs);
    desk.test.type_in("Not ");
    desk.test.control("s");
    assert!(!to.exists());
    file.write_again();
    desk.until("it is there again", |desk| desk.read("Book/last.tex").is_some());
    assert_eq!(desk.read("Book/last.tex").unwrap(), "New Quite Not An open proof.\n");
    assert_eq!(desk.read("Book/theirs.tex").unwrap(), "New Quite An open proof.\n");
}

#[test]
fn a_document_that_is_opened_again_has_another_number() {
    let mut desk = book();
    fs::write(desk.at("Book/nash.pdf"), super::citing::old()).unwrap();
    desk.make(&[("Book/One.lean", "-- One.\n")]);
    let mut seen = Vec::new();
    for path in [OPEN, "Book/One.lean", "Book/nash.pdf"].repeat(2) {
        let path = desk.at(path);
        desk.open(&path);
        let number = desk.test.shell.document_at(&path).unwrap().number();
        assert!(Effect::untrack(|| desk.test.shell.panes.is_in_front(number)));
        assert!(!seen.contains(&number), "{} had this number before", path.display());
        seen.push(number);
        desk.close(&path);
        assert!(!desk.test.shell.is_open(&path));
    }
}

#[test]
fn closing_a_tab_brings_up_the_one_beside_it() {
    let mut desk = book();
    desk.make(&[("Book/One.lean", "-- One.\n"), ("Book/Two.lean", "-- Two.\n")]);
    for name in ["Book/a.pdf", "Book/b.pdf"] {
        fs::write(desk.at(name), super::citing::old()).unwrap();
    }
    let main = desk.at("Book/main.tex");
    for [one, two] in
        [["Book/closed/proof.tex", OPEN], ["Book/One.lean", "Book/Two.lean"], ["Book/a.pdf", "Book/b.pdf"]]
    {
        let (one, two) = (desk.at(one), desk.at(two));
        desk.open(&one);
        desk.open(&two);
        // One that is not in front goes and nothing else moves.
        desk.close(&one);
        assert_eq!(desk.front().as_ref(), Some(&two));
        desk.open(&one);
        desk.close(&one);
        assert_eq!(desk.front().as_ref(), Some(&two), "the one before it, where none follows");
        desk.open(&one);
        desk.open(&two);
        desk.close(&two);
        assert_eq!(desk.front().as_ref(), Some(&one), "the one after it");
        desk.close(&one);
        assert_eq!(desk.front().as_ref(), Some(&main), "the main document has its place whatever is closed");
    }
}

#[cfg(windows)]
#[test]
fn a_tab_stays_open_while_its_text_cannot_be_saved() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut desk = book();
    desk.make(&[("Book/One.lean", "-- One.\n")]);
    for path in [OPEN, "Book/One.lean"] {
        let (at, before) = (desk.at(path), desk.read(path).unwrap());
        desk.open(&at);
        let number = desk.test.shell.document_at(&at).unwrap().number();
        // Others may read and write it, but not replace it.
        let held = fs::OpenOptions::new().read(true).share_mode(3).open(&at).unwrap();
        desk.test.focus(Region::Tabs);
        desk.test.window.type_text("Mine. ");
        desk.close(&at);
        assert_eq!(desk.test.shell.document_at(&at).map(|one| one.number()), Some(number), "{path}");
        assert!(desk.trouble().ends_with("could not be saved, so it stays open."), "{path}: {}", desk.trouble());
        assert_eq!((desk.front().as_ref(), desk.read(path).as_ref()), (Some(&at), Some(&before)));
        drop(held);
        desk.close(&at);
        assert!(!desk.test.shell.is_open(&at), "{path}: {}", desk.trouble());
        assert_eq!(desk.read(path).unwrap(), format!("Mine. {before}"));
    }
}

#[test]
fn only_a_document_that_is_open_comes_to_the_front() {
    let mut desk = book();
    let (main, shell, before) = (desk.at("Book/main.tex"), desk.test.shell.clone(), desk.test.session());
    assert!(shell.open_anew(&main));
    desk.test.settle();
    assert_eq!(desk.front(), Some(desk.at(OPEN)));
    // A menu can still be about the paper as it was, and ask for the document that was closed.
    before.reveal_line(None, 1, None);
    desk.test.settle();
    assert!(desk.is_worked_on(&desk.file("Book/main.tex")), "{:?}", desk.front());
}

#[test]
fn without_a_main_document_another_file_comes_to_the_front() {
    let mut desk = desk();
    desk.make(&[("Notes/a.md", "A.\n"), ("Notes/b.md", "B.\n"), ("Notes/One.lean", "-- One.\n")]);
    fs::write(desk.at("Notes/nash.pdf"), super::citing::old()).unwrap();
    desk.open(&desk.at("Notes"));
    assert_eq!(desk.front(), None);
    for path in ["a.md", "b.md", "One.lean", "nash.pdf"] {
        desk.open(&desk.at("Notes").join(path));
    }
    for (closed, front) in [("nash.pdf", "b.md"), ("b.md", "a.md"), ("a.md", "One.lean")] {
        desk.close(&desk.at("Notes").join(closed));
        assert_eq!(desk.front(), Some(desk.at("Notes").join(front)));
    }
    desk.close(&desk.at("Notes/One.lean"));
    assert_eq!(desk.front(), None);
    assert!(!Effect::untrack(|| desk.test.shell.has_front()));
    // The first paper that is written in there is in front as soon as it is one.
    desk.make(&[("Notes/main.tex", "\\documentclass{article}\n\\begin{document}\nA.\n\\end{document}\n")]);
    desk.test.shell.set_main(&desk.at("Notes/main.tex"));
    desk.test.settle();
    assert_eq!(desk.front(), Some(desk.at("Notes/main.tex")));
}

#[test]
fn one_tab_is_enough_for_looking_things_up_in_lean() {
    let mut desk = desk();
    desk.make(&[("Lean/One.lean", "-- One.\n"), ("Other/A.lean", "-- A.\n"), ("Other/B.lean", "-- B.\n")]);
    desk.open(&desk.at("Lean"));
    desk.open(&desk.at("Lean/One.lean"));
    let lean = desk.test.shell.lean.clone();
    let own = lean.files.get_untracked()[0].workspace.clone();
    for name in ["A.lean", "B.lean"] {
        let path = desk.at("Other").join(name);
        assert!(lean.open_in(&path, &own).unwrap().is_foreign());
        desk.test.settle();
        assert_eq!(desk.front(), Some(path));
        let names: Vec<String> = lean.files.get_untracked().iter().map(|lean| lean.file.name()).collect();
        assert_eq!(names, ["One.lean", name]);
    }
}

#[test]
fn a_file_that_cannot_be_read_again_stays_open_as_it_was() {
    let mut desk = book();
    desk.make(&[("Book/One.lean", "-- One.\n")]);
    desk.open(&desk.at("Book/One.lean"));
    let shell = desk.test.shell.clone();
    let (session, draft) = (desk.test.session().number, "What about this?");
    desk.test.shell.assistant.thread().set_draft(draft);
    let lean = shell.lean.files.get_untracked()[0].file.clone();
    for (path, file) in
        [("Book/main.tex", desk.file("Book/main.tex")), (OPEN, desk.file(OPEN)), ("Book/One.lean", lean)]
    {
        let (before, front) = (file.text(), desk.front());
        let bytes = b"caf\xE9\r\n";
        patiently(|| fs::write(desk.at(path), bytes));
        shell.open_anew(&desk.at(path));
        desk.test.settle();
        assert!(desk.trouble().contains("not UTF-8"), "{path}: {}", desk.trouble());
        assert_eq!(shell.document_at(&desk.at(path)).map(|one| one.number()), Some(file.number), "{path}");
        assert!(!file.is_read_only() && file.text() == before);
        assert_eq!(desk.front(), front);
        assert_eq!((desk.test.session().number, desk.test.draft().as_str()), (session, draft));
        assert_eq!(fs::read(desk.at(path)).unwrap(), bytes);
        // It can be edited, and whose text stays is asked as ever.
        file.write_in(&[(0..0, "% Mine.\n".into())]);
        desk.until("it asks", |_| file.save_state.get_untracked() == SaveState::ChangedOnDisk);
    }
    assert_eq!(desk.tabs(), ["main.tex", "closed/proof.tex", "open/proof.tex"]);
}

#[test]
fn what_is_typed_while_a_file_goes_to_the_recycle_bin_is_kept() {
    let mut desk = book();
    desk.make(&[("Book/open/other.tex", "Another one.\n")]);
    desk.open(&desk.at("Book/open/other.tex"));
    desk.open(&desk.at(OPEN));
    let (book, shell) = (desk.at("Book"), desk.test.shell.clone());
    let (typed, saved) = (desk.file(OPEN), desk.file("Book/open/other.tex"));
    let timeline = shell.state.tracked().unwrap();
    desk.until("the project was gone through", |_| timeline.is_complete().unwrap());

    // As it is known by for as long as its folder is there, and again when that is restored.
    let id = PaperId::of(&desk.at(OPEN));
    // The files wait for this before they go.
    let held = timeline.arrange();
    desk.begin_to_delete("open");
    desk.test.focus(Region::Tabs);
    desk.test.type_in("Not ");
    drop(held);
    desk.until("it is over", |_| !shell.is_deleting.get());
    desk.test.settle();

    assert!(!book.join("open").exists());
    assert_eq!(desk.tabs(), ["main.tex", "closed/proof.tex", "open/proof.tex"]);
    assert!(saved.is_read_only() && !typed.is_read_only());
    assert!(desk.is_worked_on(&typed));
    let text = "Not An open proof.\n";
    assert_eq!((typed.text().as_str(), typed.save_state.get_untracked()), (text, SaveState::Missing));
    assert_eq!(desk.trouble(), "proof.tex could not be saved, so it stays open.");
    desk.until("it is kept", |_| unsaved::find(&shell.state, &id).is_some_and(|kept| kept.text == text));
    typed.write_again();
    desk.until("it is there again", |desk| desk.read(OPEN).as_deref() == Some(text));
}

#[test]
fn a_paper_goes_on_with_a_file_that_was_on_its_way_to_the_recycle_bin() {
    let mut desk = book();
    desk.make(&[("Book/paper.tex", PAPER)]);
    desk.open(&desk.at("Book/paper.tex"));
    let (shell, file) = (desk.test.shell.clone(), desk.file("Book/paper.tex"));
    let timeline = shell.state.tracked().unwrap();
    desk.until("the project was gone through", |_| timeline.is_complete().unwrap());
    let held = timeline.arrange();
    desk.begin_to_delete("paper.tex");
    // Otherwise the typesetter may have the file in the moment it should go, and then it is not deleted.
    let by_hand = Typesetting { by_hand: true, ..Typesetting::default() };
    shell.state.set_typesetting(&PaperId::of(&desk.at("Book/paper.tex")), by_hand).unwrap();
    shell.set_main(&desk.at("Book/paper.tex"));
    desk.test.settle();
    drop(held);
    desk.until("it is over", |_| !shell.is_deleting.get());
    desk.test.settle();

    assert!(!desk.at("Book/paper.tex").exists(), "{}", desk.trouble());
    assert_eq!(desk.tabs(), ["paper.tex", "main.tex", "closed/proof.tex", "open/proof.tex"]);
    assert!(Rc::ptr_eq(&desk.test.session().source.file, &file));
    assert!(desk.is_worked_on(&file) && !file.is_read_only());
    desk.until("it is missed", |_| file.save_state.get_untracked() == SaveState::Missing);
    file.write_again();
    desk.until("it is there again", |desk| desk.read("Book/paper.tex").as_deref() == Some(PAPER));
}
