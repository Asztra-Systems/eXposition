//! Every document that is open: which one is in front, and the one way in and out.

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
        if let Some(source) = shell.sources.find(path) {
            shell.close_source(&source);
        } else if shell.lean.files.with_untracked(|all| all.iter().any(|lean| lean.file.path() == path)) {
            shell.close_lean(path);
        } else {
            shell.close_reference(path);
        }
        self.test.settle();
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
        let number = desk.test.shell.number_at(&path).unwrap();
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
