//! Files that other programs write, take away or hold while they are open here, and
//! text that cannot be saved because of it.

use exposition_workspace::changes::ChangeSet;
use exposition_workspace::files::ContentHash;
use exposition_workspace::history::{Author, Happened};
use exposition_workspace::lemma::receipts::{EditedFile, Effect, Group, Receipt, Standing};
use exposition_workspace::state::PaperId;
use exposition_workspace::unsaved::{self, Unsaved};

use super::projects::{Desk, desk, patiently};
use super::*;
use crate::file::{Made, SaveState};

const MAIN: &str = "\\documentclass{article}\n\\begin{document}\n\\input{proof}\n\\end{document}\n";
const PROOF: &str = "Book/proof.tex";
const FIRST: &str = "An open proof.\n";

/// A project with a chapter in front that has the keyboard.
fn with_proof(text: &str) -> (Desk, Rc<OpenFile>) {
    let mut desk = desk();
    desk.make(&[("Book/main.tex", MAIN), (PROOF, text)]);
    let folder = desk.at("Book");
    desk.open(&folder);
    let state = desk.test.shell.state.clone();
    desk.until("the project was gone through", |_| {
        state.tracked().is_some_and(|timeline| timeline.is_complete().unwrap())
    });
    let proof = desk.at(PROOF);
    desk.open(&proof);
    let file = file(&desk, PROOF);
    (desk, file)
}

fn file(desk: &Desk, path: &str) -> Rc<OpenFile> {
    desk.test.shell.sources.find(&desk.at(path)).unwrap().file.clone()
}

fn is(file: &OpenFile, state: SaveState) -> bool {
    file.save_state.get_untracked() == state
}

fn write(desk: &Desk, path: &str, bytes: impl AsRef<[u8]>) {
    patiently(|| fs::write(desk.at(path), &bytes));
}

pub fn kept(desk: &Desk, path: &str) -> Option<Unsaved> {
    unsaved::find(&desk.test.shell.state, &PaperId::of(&desk.at(path)))
}

fn go_to_start(desk: &mut Desk) {
    desk.test.window.key_press(Key::Named(NamedKey::Home), Code::Home, Modifiers::CONTROL);
    desk.test.settle();
}

/// Let time go by in which nothing should happen.
fn wait(desk: &mut Desk) {
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(20));
        desk.test.settle();
    }
}

/// Go on until something is so, before any timer of the window ends.
fn at_once(desk: &mut Desk, what: &str, is_so: impl Fn() -> bool) {
    for _ in 0..2000 {
        if is_so() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
        desk.test.window.settle().unwrap();
    }
    panic!("it never came to this: {what}");
}

/// Type into a file that another program writes in the same moment.
fn both_write(desk: &mut Desk, file: &Rc<OpenFile>, theirs: impl AsRef<[u8]>) {
    go_to_start(desk);
    write(desk, PROOF, theirs);
    desk.test.window.type_text("Mine. ");
    desk.test.shell.look_again();
    desk.until("it asks", |_| is(file, SaveState::ChangedOnDisk));
}

#[test]
fn a_file_without_edits_follows_the_disk_and_nothing_is_written_back() {
    let (mut desk, file) = with_proof(FIRST);
    let theirs = "An open proof, by another program.\n";
    write(&desk, PROOF, theirs);
    let written = fs::metadata(desk.at(PROOF)).unwrap().modified().unwrap();
    desk.test.shell.look_again();
    desk.until("it follows", |_| file.text() == theirs);
    wait(&mut desk);
    assert!(is(&file, SaveState::Saved) && file.settle());
    assert_eq!(fs::metadata(desk.at(PROOF)).unwrap().modified().unwrap(), written);
    assert_eq!(file.revision.get_untracked(), 1, "it is one edit");
    let said = desk.test.shell.note.get_untracked().unwrap();
    assert!(said.contains("proof.tex was changed by another program"), "{said}");
    desk.test.control("z");
    assert_eq!(file.text(), FIRST);
    desk.until("that is saved", |desk| desk.read(PROOF).unwrap() == FIRST);
    go_to_start(&mut desk);
    desk.test.type_in("Not ");
    desk.until("and what is typed", |desk| desk.read(PROOF).unwrap() == format!("Not {FIRST}"));

    let timeline = desk.test.shell.state.tracked().unwrap();
    timeline.close().unwrap();
    let versions = timeline.versions().unwrap();
    let by = |author| versions.iter().filter(|one| one.authors() == [author]).collect::<Vec<_>>();
    let theirs = by(Author::External);
    assert_eq!(theirs.len(), 1);
    assert_eq!((&*theirs[0].changes[0].path, &theirs[0].changes[0].happened), ("proof.tex", &Happened::Modified));
    assert_eq!(by(Author::You).len(), 1, "undo is what the researcher did");
}

#[test]
fn an_edit_made_while_it_is_looked_at_is_not_lost() {
    let (mut desk, file) = with_proof(FIRST);
    write(&desk, PROOF, "Theirs.\n");
    desk.test.shell.look_again();
    desk.test.window.type_text("Mine. ");
    at_once(&mut desk, "it asks", || is(&file, SaveState::ChangedOnDisk));
    assert_eq!(file.text(), format!("Mine. {FIRST}"));
    assert_eq!(desk.read(PROOF).unwrap(), "Theirs.\n");
}

#[test]
fn what_is_typed_while_it_asks_is_kept_and_offered_after_a_crash() {
    let (mut desk, open) = with_proof(FIRST);
    both_write(&mut desk, &open, "Theirs.\n");
    desk.test.type_in("More. ");
    let mine = format!("Mine. More. {FIRST}");
    desk.until("it is kept", |desk| kept(desk, PROOF).is_some_and(|kept| kept.text == mine));
    assert_eq!(desk.read(PROOF).unwrap(), "Theirs.\n");
    drop(open);

    let mut desk = desk.after_a_crash();
    let proof = desk.at(PROOF);
    let folder = desk.at("Book");
    desk.open(&folder);
    desk.open(&proof);
    let open = file(&desk, PROOF);
    assert_eq!(open.text(), "Theirs.\n");
    assert_eq!(open.never_saved.get_untracked().unwrap().text, mine);
    // It goes where the file goes, and what is written meanwhile does not take its place.
    desk.test.shell.relocate(&proof, &folder, "moved.tex");
    desk.test.focus(Region::Tabs);
    go_to_start(&mut desk);
    desk.test.type_in("New. ");
    desk.until("that is saved", |desk| desk.read("Book/moved.tex").unwrap() == "New. Theirs.\n");
    assert_eq!(kept(&desk, "Book/moved.tex").unwrap().text, mine);
    assert_eq!(kept(&desk, PROOF), None);

    open.bring_back();
    assert_eq!(open.text(), mine);
    desk.until("it is saved", |_| is(&open, SaveState::Saved));
    assert_eq!(desk.read("Book/moved.tex").unwrap(), mine);
    assert_eq!((kept(&desk, "Book/moved.tex"), open.never_saved.get_untracked()), (None, None));
    desk.test.control("z");
    assert_eq!(open.text(), "New. Theirs.\n", "it was one edit");
}

#[test]
fn text_that_is_offered_stays_beside_text_that_cannot_be_saved_now() {
    let (mut desk, open) = with_proof(FIRST);
    both_write(&mut desk, &open, "Theirs.\n");
    desk.until("it is kept", |desk| kept(desk, PROOF).is_some());
    drop(open);
    let mut desk = desk.after_a_crash();
    let (folder, proof) = (desk.at("Book"), desk.at(PROOF));
    desk.open(&folder);
    desk.open(&proof);
    let open = file(&desk, PROOF);
    both_write(&mut desk, &open, "Theirs again.\n");
    let texts = |desk: &Desk| {
        let kept = kept(desk, PROOF)?;
        Some((kept.text, kept.earlier.map(|earlier| earlier.text)))
    };
    let (first, second) = (format!("Mine. {FIRST}"), "Mine. Theirs.\n".to_owned());
    desk.until("both are kept", |desk| texts(desk) == Some((second.clone(), Some(first.clone()))));
    open.discard_never_saved();
    desk.until("one is let go", |desk| texts(desk) == Some((second.clone(), None)));
    // The other version is what the researcher wants.
    open.resolve_disk_change(true);
    assert_eq!(open.text(), "Theirs again.\n");
    assert_eq!(kept(&desk, PROOF), None);
}

#[test]
fn the_view_stays_where_it_is_when_text_far_away_changes() {
    let line = |number: usize| format!("This is line {number} of the proof.\n");
    let text: String = (0..300).map(line).collect();
    let (mut desk, file) = with_proof(&text);
    let source = desk.test.shell.sources.find(&desk.at(PROOF)).unwrap();
    let caret = text.find("line 150").unwrap();
    source.reveal(caret, caret..caret);
    desk.test.settle();
    let (top, above) = source.first_in_view();
    let first = text[top..].lines().next().unwrap().to_owned();
    let height = source.caret_in_view();
    let theirs = text.replace(&line(3), "One.\nTwo.\nThree.\n").replace(&line(290), "Another end.\n");
    write(&desk, PROOF, &theirs);
    desk.test.shell.look_again();
    desk.until("it follows", |_| file.text() == theirs);
    desk.test.settle();
    assert!(theirs[source.caret()..].starts_with("line 150"));
    let (top, now_above) = source.first_in_view();
    assert_eq!((theirs[top..].lines().next().unwrap(), now_above), (&*first, above));
    assert!((source.caret_in_view() - height).abs() < 0.01);
    desk.test.type_in("The ");
    assert!(file.text().contains("This is The line 150"));
    desk.test.control("z");
    assert_eq!(file.text(), theirs, "what is typed is a step of its own");
}

#[test]
fn a_file_whose_lines_end_otherwise_is_read_again_in_the_same_place() {
    let text = "One.\nTwo.\nThree.\n";
    let (mut desk, before) = with_proof(text);
    let source = desk.test.shell.sources.find(&desk.at(PROOF)).unwrap();
    source.reveal(text.find("ree").unwrap(), 0..0);
    desk.test.settle();
    write(&desk, PROOF, text.replace('\n', "\r\n"));
    desk.test.shell.look_again();
    desk.until("it is read again", |desk| file(desk, PROOF).line_ending == "\r\n");
    wait(&mut desk);
    assert_eq!(desk.read(PROOF).unwrap(), text.replace('\n', "\r\n"));
    assert!(before.is_read_only(), "the first one is closed");
    desk.test.type_in("!");
    desk.until("it is saved", |desk| desk.read(PROOF).unwrap() == "One.\r\nTwo.\r\nTh!ree.\r\n");

    // The same, when the researcher chooses it.
    let open = file(&desk, PROOF);
    both_write(&mut desk, &open, "Theirs.\n");
    desk.until("it is kept", |desk| kept(desk, PROOF).is_some());
    open.resolve_disk_change(true);
    let open = file(&desk, PROOF);
    assert_eq!((open.text().as_str(), open.line_ending), ("Theirs.\n", "\n"));
    assert_eq!((open.never_saved.get_untracked(), kept(&desk, PROOF)), (None, None));
}

#[test]
fn an_open_lean_file_follows_the_disk_too() {
    let mut desk = desk();
    let (one, two) = ("Lean/One.lean", "Lean/Two.lean");
    desk.make(&[(one, "theorem one : True :=\n  trivial\n"), (two, "-- Two.\n")]);
    for path in ["Lean", one, two, one] {
        let path = desk.at(path);
        desk.open(&path);
    }
    let open = |desk: &Desk, path: &str| {
        let (files, path) = (desk.test.shell.lean.files.get_untracked(), desk.at(path));
        files.into_iter().find(|lean| lean.file.path() == path).unwrap()
    };
    let lean = open(&desk, one);
    lean.view.reveal(lean.file.text().find("trivial").unwrap());
    desk.test.settle();
    let theirs = "-- Another program.\ntheorem one : True :=\n  trivial\n";
    write(&desk, one, theirs);
    write(&desk, two, "-- Two.\r\n-- More.\r\n");
    desk.test.shell.look_again();
    desk.until("both follow", |desk| lean.file.text() == theirs && open(desk, two).file.line_ending == "\r\n");
    wait(&mut desk);
    assert_eq!((desk.read(one).unwrap().as_str(), desk.read(two).unwrap().len()), (theirs, 19));
    desk.test.type_in("by ");
    desk.until("it is saved", |desk| desk.read(one).unwrap() == theirs.replace("trivial", "by trivial"));

    // This one is in front when it is read again.
    write(&desk, one, desk.read(one).unwrap().replace('\n', "\r\n"));
    desk.test.shell.look_again();
    desk.until("it is read again", |desk| open(desk, one).file.line_ending == "\r\n");
    wait(&mut desk);
    let names: Vec<String> = desk.test.shell.lean.files.get_untracked().iter().map(|lean| lean.file.name()).collect();
    assert_eq!(names, ["One.lean", "Two.lean"]);
    assert_eq!(desk.front(), Some(desk.at(one)));
    desk.test.type_in("by ");
    let expected = theirs.replace("trivial", "by by trivial").replace('\n', "\r\n");
    desk.until("it is written on in the same place", |desk| desk.read(one).unwrap() == expected);
    write(&desk, one, "Theirs.\r\n");
    desk.test.window.type_text("mine ");
    desk.test.shell.look_again();
    desk.until("it asks", |desk| is(&open(desk, one).file, SaveState::ChangedOnDisk));
}

#[test]
fn a_file_that_is_gone_is_not_saved_until_it_is_there_again() {
    let (mut desk, file) = with_proof(FIRST);
    let path = desk.at(PROOF);
    fs::remove_file(&path).unwrap();
    desk.test.shell.look_again();
    desk.until("it is missed", |_| is(&file, SaveState::Missing));
    assert!(!file.settle());
    // It comes back as it was.
    write(&desk, PROOF, FIRST);
    desk.test.shell.look_again();
    desk.until("that is seen", |_| is(&file, SaveState::Saved));
    assert_eq!(kept(&desk, PROOF), None);

    // A save finds out too, and makes no new file by itself.
    fs::remove_file(&path).unwrap();
    desk.test.type_in("Mine. ");
    desk.until("it is missed", |_| is(&file, SaveState::Missing));
    let mine = format!("Mine. {FIRST}");
    desk.until("it is kept", |desk| kept(desk, PROOF).is_some_and(|kept| kept.text == mine));
    wait(&mut desk);
    assert!(!path.exists());
    let copy = desk.at("copy.tex");
    file.save_copy(copy.clone());
    desk.until("there is a copy", |_| fs::read_to_string(&copy).is_ok_and(|text| text == mine));
    assert!(is(&file, SaveState::Missing));
    let tree = desk.test.shell.tree.clone();
    desk.until("the copy is in the list", |_| !tree.misses(&copy));
    assert!(tree.misses(&path));
    file.write_again();
    desk.until("it is there again", |_| is(&file, SaveState::Saved));
    desk.until("it is in the list again", |_| !tree.misses(&path));
    assert_eq!((desk.read(PROOF).unwrap(), kept(&desk, PROOF)), (mine.clone(), None));

    // Something else came to its place in the meantime.
    fs::remove_file(&path).unwrap();
    desk.test.shell.look_again();
    desk.until("it is missed", |_| is(&file, SaveState::Missing));
    write(&desk, PROOF, "Theirs.\n");
    file.write_again();
    desk.until("it asks", |_| is(&file, SaveState::ChangedOnDisk));
    assert_eq!((desk.read(PROOF).unwrap().as_str(), file.text()), ("Theirs.\n", mine));
}

#[test]
fn a_file_that_is_to_be_written_again_is_not_given_up_by_an_earlier_save() {
    let (mut desk, file) = with_proof(FIRST);
    fs::remove_file(desk.at(PROOF)).unwrap();
    file.write_in(&[(0..0, "Mine. ".into())]);
    file.save();
    // Time for that save to end. Nobody has heard of it yet.
    std::thread::sleep(Duration::from_millis(200));
    assert!(!file.settle());
    file.write_again();
    desk.until("it is there again", |_| is(&file, SaveState::Saved));
    assert_eq!(desk.read(PROOF).unwrap(), format!("Mine. {FIRST}"));
}

#[test]
fn mine_can_be_kept_against_bytes_that_are_no_text() {
    let (mut desk, file) = with_proof(FIRST);
    let theirs = b"caf\xE9\n";
    write(&desk, PROOF, theirs);
    desk.test.shell.look_again();
    desk.until("it asks", |_| is(&file, SaveState::ChangedOnDisk));
    file.resolve_disk_change(true);
    assert!(is(&file, SaveState::ChangedOnDisk));
    assert!(desk.test.shell.trouble.get_untracked().unwrap().contains("not UTF-8"));
    assert_eq!((fs::read(desk.at(PROOF)).unwrap(), file.text()), (theirs.to_vec(), FIRST.to_owned()));
    file.resolve_disk_change(false);
    desk.until("mine is saved", |_| is(&file, SaveState::Saved));
    assert_eq!(desk.read(PROOF).unwrap(), FIRST);
}

#[test]
fn theirs_is_taken_with_its_byte_order_mark() {
    let (mut desk, file) = with_proof(FIRST);
    both_write(&mut desk, &file, "\u{FEFF}Theirs.\n");
    file.resolve_disk_change(true);
    assert_eq!(file.text(), "Theirs.\n");
    wait(&mut desk);
    assert!(is(&file, SaveState::Saved));
    assert_eq!(desk.read(PROOF).unwrap(), "\u{FEFF}Theirs.\n");
    desk.test.control("z");
    assert_eq!(file.text(), format!("Mine. {FIRST}"), "what was mine can be had again");
    desk.until("it is saved with the mark", |desk| desk.read(PROOF).unwrap() == format!("\u{FEFF}Mine. {FIRST}"));
}

#[cfg(windows)]
#[test]
fn a_save_that_failed_is_made_up_for_without_a_word() {
    use std::os::windows::fs::OpenOptionsExt;
    let (mut desk, file) = with_proof(FIRST);
    let is_failed = |file: &OpenFile| matches!(file.save_state.get_untracked(), SaveState::Failed(_));
    // Others may read and write it, but not replace it.
    let hold = |desk: &Desk| fs::OpenOptions::new().read(true).share_mode(3).open(desk.at(PROOF)).unwrap();
    let held = hold(&desk);
    desk.test.type_in("Mine. ");
    desk.until("it fails", |_| is_failed(&file));
    let SaveState::Failed(reason) = file.save_state.get_untracked() else { unreachable!() };
    assert!(reason.starts_with(&format!("{}: ", file.name())), "without its folders: {reason}");
    let mine = format!("Mine. {FIRST}");
    desk.until("it is kept", |desk| kept(desk, PROOF).is_some_and(|kept| kept.text == mine));
    assert!(is_failed(&file), "it goes on saying so");
    drop(held);
    desk.until("it is saved by itself", |_| is(&file, SaveState::Saved));
    assert_eq!((desk.read(PROOF).unwrap(), kept(&desk, PROOF)), (mine, None));

    // Coming back to the window is enough, however long the next try is away.
    let held = hold(&desk);
    desk.test.type_in("More. ");
    desk.until("it fails", |_| is_failed(&file));
    drop(held);
    desk.test.shell.look_again();
    at_once(&mut desk, "it is saved", || is(&file, SaveState::Saved));
}

#[test]
fn lines_that_end_in_the_old_way_are_told_of_before_they_are_saved_otherwise() {
    let old = "One.\rTwo.\r";
    let (mut desk, file) = with_proof(old);
    let said = desk.test.shell.note.get_untracked().unwrap();
    assert!(said.contains("how the lines of proof.tex end") && said.contains("history"), "{said}");
    wait(&mut desk);
    assert_eq!((desk.read(PROOF).unwrap().as_str(), file.text().as_str()), (old, "One.\nTwo.\n"));
    desk.test.type_in("Mine. ");
    desk.until("it is saved", |desk| desk.read(PROOF).unwrap() == "Mine. One.\nTwo.\n");
    let timeline = desk.test.shell.state.tracked().unwrap();
    let first = timeline.versions().unwrap().pop().unwrap();
    let before = &timeline.tree(first.number).unwrap()["proof.tex"];
    assert_eq!(timeline.history.bytes(before).unwrap(), old.as_bytes());
}

/// Text that a crash left behind.
fn leave_text(desk: &Desk, path: &str, text: &str) {
    let path = desk.at(path);
    let left = Unsaved {
        path: path.display().to_string(),
        text: text.into(),
        bom: false,
        base: ContentHash::of(b"an earlier one"),
        kept: 7,
        earlier: None,
    };
    unsaved::keep(&desk.test.shell.state, &PaperId::of(&path), Some(&left)).unwrap();
}

/// The texts from one time after the other.
fn texts(kept: Option<Unsaved>) -> Vec<String> {
    std::iter::successors(kept, |kept| kept.earlier.as_deref().cloned()).map(|kept| kept.text).collect()
}

fn lean_file(desk: &Desk, path: &str) -> Rc<OpenFile> {
    let (files, path) = (desk.test.shell.lean.files.get_untracked(), desk.at(path));
    files.into_iter().find(|lean| lean.file.path() == path).unwrap().file.clone()
}

#[test]
fn a_file_that_is_gone_can_be_closed_if_nothing_in_it_was_unsaved() {
    let mut desk = desk();
    let lean = "Book/One.lean";
    desk.make(&[("Book/main.tex", MAIN), (PROOF, FIRST), (lean, "-- One.\n")]);
    let (folder, proof, one) = (desk.at("Book"), desk.at(PROOF), desk.at(lean));
    [&folder, &one, &proof].into_iter().for_each(|path| desk.open(path));
    let shell = desk.test.shell.clone();
    let files = [lean_file(&desk, lean), file(&desk, PROOF)];
    let take_away = |desk: &mut Desk| {
        [&one, &proof].into_iter().for_each(|path| patiently(|| fs::remove_file(path)));
        shell.look_again();
        desk.until("both are missed", |_| files.iter().all(|file| is(file, SaveState::Missing)));
    };
    let close = |desk: &mut Desk| {
        shell.close_document(&shell.document_at(&proof).unwrap());
        shell.close_document(&shell.document_at(&one).unwrap());
        desk.test.settle();
    };
    take_away(&mut desk);
    // What was typed is nowhere else.
    files.iter().for_each(|file| file.write_in(&[(0..0, "Mine. ".into())]));
    assert_eq!(shell.at_risk().len(), 2, "no export or version goes on without it");
    close(&mut desk);
    assert!(shell.is_open(&one) && shell.is_open(&proof));
    assert!(shell.trouble.get_untracked().unwrap().contains("could not be saved"));
    files.iter().for_each(|file| file.write_again());
    desk.until("both are there again", |_| files.iter().all(|file| is(file, SaveState::Saved)));
    take_away(&mut desk);
    assert!(shell.at_risk().is_empty());
    close(&mut desk);
    assert!(!shell.is_open(&one) && !shell.is_open(&proof));
    assert_eq!(shell.trouble.get_untracked(), None);
    assert!(!one.exists() && !proof.exists(), "nothing is put back");
}

#[test]
fn text_that_is_offered_goes_along_with_a_file_that_has_to_be_opened_again() {
    let mut desk = desk();
    let first = "Lean/Part/One.lean";
    desk.make(&[(first, "-- One.\n"), ("Lean/notes.md", "A note.\n")]);
    leave_text(&desk, first, "-- Never saved.\n");
    leave_text(&desk, "Lean/notes.md", "A longer note.\n");
    for path in ["Lean", "Lean/notes.md", first] {
        let path = desk.at(path);
        desk.open(&path);
    }
    let offered = |desk: &Desk, path: &str| texts(lean_file(desk, path).never_saved.get_untracked());
    assert_eq!(offered(&desk, first), ["-- Never saved.\n"]);
    let relocate = |desk: &mut Desk, from: &str, folder: &str, name: &str| {
        desk.test.shell.relocate(&desk.at(from), &desk.at(folder), name);
        desk.test.settle();
    };
    relocate(&mut desk, first, "Lean/Part", "Moved.lean");
    assert_eq!(offered(&desk, "Lean/Part/Moved.lean"), ["-- Never saved.\n"]);
    assert_eq!(kept(&desk, first), None);
    relocate(&mut desk, "Lean/Part", "Lean", "Chapter");
    assert_eq!(offered(&desk, "Lean/Chapter/Moved.lean"), ["-- Never saved.\n"]);
    // This one is no text for a while, and then Lean, which has another editor.
    relocate(&mut desk, "Lean/notes.md", "Lean", "notes.png");
    relocate(&mut desk, "Lean/notes.png", "Lean", "notes.md");
    let notes = desk.at("Lean/notes.md");
    desk.open(&notes);
    assert_eq!(texts(file(&desk, "Lean/notes.md").never_saved.get_untracked()), ["A longer note.\n"]);
    relocate(&mut desk, "Lean/notes.md", "Lean", "Notes.lean");
    assert_eq!(offered(&desk, "Lean/Notes.lean"), ["A longer note.\n"]);
    let folder = desk.test.shell.state.folder().join("unsaved");
    assert_eq!(fs::read_dir(folder).unwrap().count(), 2, "nothing stays under an old name");
    lean_file(&desk, "Lean/Chapter/Moved.lean").bring_back();
    desk.until("it is saved", |desk| desk.read("Lean/Chapter/Moved.lean").unwrap() == "-- Never saved.\n");
}

#[test]
fn text_that_was_kept_where_a_file_comes_to_is_not_lost() {
    let mut desk = desk();
    desk.make(&[("Book/main.tex", MAIN), (PROOF, FIRST)]);
    let (gone, other) = ("Book/gone.tex", "Book/other.tex");
    for (path, text) in [(PROOF, "Proof.\n"), (gone, "Gone.\n"), (other, "Other.\n")] {
        leave_text(&desk, path, text);
    }
    let (folder, proof) = (desk.at("Book"), desk.at(PROOF));
    desk.open(&folder);
    desk.open(&proof);
    let file = file(&desk, PROOF);
    let offered = || texts(file.never_saved.get_untracked());
    desk.test.shell.relocate(&proof, &folder, "gone.tex");
    assert_eq!((offered(), texts(kept(&desk, gone))), (vec!["Proof.\n".into(), "Gone.\n".into()], offered()));
    assert_eq!(kept(&desk, PROOF), None);
    // Other capitals are the same place.
    desk.test.shell.relocate(&desk.at(gone), &folder, "Gone.tex");
    assert_eq!(texts(kept(&desk, gone)), offered());
    file.discard_never_saved();
    assert_eq!(offered(), ["Gone.\n"]);
    file.discard_never_saved();
    // A file that brings none is asked about what is there.
    desk.test.shell.relocate(&desk.at("Book/Gone.tex"), &folder, "other.tex");
    assert_eq!(offered(), ["Other.\n"]);
}

#[test]
fn an_edit_of_lemmas_that_made_way_for_theirs_is_not_put_on_record_later() {
    let (mut desk, file) = with_proof(FIRST);
    let state = desk.test.shell.state.clone();
    let made = Made { engine: "exposition/openai".into(), operation: "o1".into(), run: "r1".into() };
    let text = EditedFile {
        path: desk.at(PROOF),
        before: ContentHash::of(FIRST.as_bytes()),
        after: None,
        changes: Vec::new(),
    };
    let receipt = Receipt {
        engine: made.engine.clone(),
        operation: made.operation.clone(),
        run: made.run.clone(),
        tool: "edit_document".into(),
        project: "p1".into(),
        arguments: String::new(),
        document: None,
        revision: None,
        approval: None,
        group: Group::default(),
        standing: Standing::Begun,
        effect: Some(Effect::Edit(text)),
        answer: None,
    };
    state.begin_receipt(&receipt).unwrap();
    write(&desk, PROOF, "Theirs.\n");
    file.write_in(&[(0..0, "Lemma's. ".into())]);
    let told: Rc<RefCell<Vec<Result<(), String>>>> = Rc::default();
    let hears = told.clone();
    file.save_edit(made.clone(), RwSignal::new(ChangeSet::default()), move |saved| hears.borrow_mut().push(saved));
    desk.until("it asks", |_| is(&file, SaveState::ChangedOnDisk));
    file.resolve_disk_change(true);
    assert!(matches!(told.borrow()[..], [Err(_)]));
    go_to_start(&mut desk);
    desk.test.type_in("Mine. ");
    desk.until("mine is saved", |desk| desk.read(PROOF).unwrap() == "Mine. Theirs.\n");
    desk.until("that is known", |_| is(&file, SaveState::Saved));
    assert_eq!(state.receipt(&made.engine, &made.operation).unwrap().unwrap().standing, Standing::Begun);
    let timeline = state.tracked().unwrap();
    timeline.close().unwrap();
    assert!(timeline.versions().unwrap().iter().all(|version| version.runs.is_empty()));
}

#[test]
fn a_file_that_a_save_missed_is_seen_again_while_one_goes_on_typing() {
    let (mut desk, file) = with_proof(FIRST);
    let path = desk.at(PROOF);
    patiently(|| fs::remove_file(&path));
    desk.test.type_in("Mine. ");
    desk.until("it is missed", |_| is(&file, SaveState::Missing));
    write(&desk, PROOF, FIRST);
    desk.test.type_in("More. ");
    desk.until("it is saved", |_| is(&file, SaveState::Saved));
    assert_eq!((desk.read(PROOF).unwrap(), kept(&desk, PROOF)), (format!("Mine. More. {FIRST}"), None));
}

#[cfg(windows)]
#[test]
fn a_file_that_another_program_still_holds_is_followed_once_it_can_be_read() {
    use std::os::windows::fs::OpenOptionsExt;
    let (mut desk, file) = with_proof(FIRST);
    write(&desk, PROOF, "Theirs.\n");
    let held = RefCell::new(None);
    patiently(|| {
        held.replace(Some(fs::OpenOptions::new().read(true).share_mode(0).open(desk.at(PROOF))?));
        Ok(())
    });
    desk.test.shell.look_again();
    wait(&mut desk);
    assert_eq!(file.text(), FIRST);
    drop(held);
    desk.until("it follows", |_| file.text() == "Theirs.\n");
}

#[test]
fn lines_that_end_in_two_ways_stay_so_when_text_is_brought_back() {
    let mut desk = desk();
    let mixed = "One.\r\nTwo.\nThree.\n";
    let (notes, turned) = ("Book/notes.md", "Book/turned.md");
    desk.make(&[("Book/main.tex", MAIN), (PROOF, mixed), (notes, mixed), (turned, "One.\r\nTwo.\r\n")]);
    leave_text(&desk, PROOF, &format!("{mixed}Four.\n"));
    leave_text(&desk, notes, mixed);
    // The whole file was made another since.
    leave_text(&desk, turned, "One.\nTwo.\nThree.\n");
    for path in ["Book", notes, turned, PROOF] {
        let path = desk.at(path);
        desk.open(&path);
    }
    assert_eq!((file(&desk, notes).never_saved.get_untracked(), kept(&desk, notes)), (None, None), "it is all there");
    file(&desk, turned).bring_back();
    file(&desk, PROOF).bring_back();
    desk.until("both are saved", |desk| [PROOF, turned].iter().all(|path| is(&file(desk, path), SaveState::Saved)));
    assert_eq!(desk.read(PROOF).unwrap(), "One.\r\nTwo.\nThree.\nFour.\r\n");
    assert_eq!(desk.read(turned).unwrap(), "One.\r\nTwo.\r\nThree.\r\n");
}

#[test]
fn old_line_ends_that_another_program_wrote_are_told_of_with_its_change() {
    let (mut desk, _file) = with_proof(FIRST);
    write(&desk, PROOF, "One.\rTwo.\r");
    desk.test.shell.look_again();
    desk.until("it is read again", |desk| file(desk, PROOF).text() == "One.\nTwo.\n");
    wait(&mut desk);
    let said = desk.test.shell.note.get_untracked().unwrap();
    assert!(said.contains("proof.tex was changed by another program"), "{said}");
    assert!(said.contains("how the lines of proof.tex end") && said.contains("history"), "{said}");
}
