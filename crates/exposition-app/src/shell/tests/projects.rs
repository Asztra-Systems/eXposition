//! Projects as a whole: what is open, what is built, and what files go where.

use std::sync::atomic::{AtomicU32, Ordering};

use exposition_workspace::state::PaperId;
use exposition_workspace::tex::Place;
use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document;

use super::*;
use crate::explorer::Naming;
use crate::file::SaveState;
use crate::projects::Tab;
use crate::source::Left;

const MAIN: &str =
    "\\documentclass{article}\n\\begin{document}\n\\input{open/proof}\n\\input{closed/proof}\n\\end{document}\n";

/// A window with a state of its own and a place for projects.
pub struct Desk {
    pub test: Test,
}

/// Floem lets go of an editor before it lets go of what listened to it, and
/// reports that. Here files are closed all the time.
fn without_reports(mut test: Test) -> Test {
    test.window.ignore_diagnostics();
    test
}

/// As another program does it, which waits while the typesetter has the file.
pub fn patiently(act: impl Fn() -> std::io::Result<()>) {
    let done = (0..1000).any(|_| {
        let done = act().is_ok();
        std::thread::sleep(Duration::from_millis(if done { 0 } else { 10 }));
        done
    });
    assert!(done, "a file is in use");
}

pub fn desk() -> Desk {
    let folder = tempfile::tempdir().unwrap();
    let state = State::open(&folder.path().join("state")).unwrap();
    Desk { test: without_reports(window(folder, state, None)) }
}

impl Desk {
    pub fn at(&self, path: &str) -> PathBuf {
        self.test.folder.path().join("work").join(path)
    }

    pub fn make(&self, files: &[(&str, &str)]) {
        for (path, text) in files {
            let path = self.at(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    pub fn book(&self, name: &str) -> PathBuf {
        let path = |file: &str| format!("{name}/{file}");
        self.make(&[
            (&path("main.tex"), MAIN),
            (&path("open/proof.tex"), "An open proof.\n"),
            (&path("closed/proof.tex"), "A closed proof.\n"),
            (&path("notes.md"), "A note.\n"),
        ]);
        self.at(name)
    }

    pub fn open(&mut self, path: &Path) {
        self.test.shell.open(path);
        self.test.settle();
    }

    pub fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.at(path)).ok()
    }

    pub fn front(&self) -> Option<PathBuf> {
        Effect::untrack(|| self.test.shell.front_path())
    }

    pub fn tabs(&self) -> Vec<String> {
        let shell = &self.test.shell;
        shell.sources.list.get_untracked().iter().map(|one| shell.sources.name(&one.file.path())).collect()
    }

    pub fn trouble(&self) -> String {
        self.test.shell.trouble.get_untracked().unwrap_or_default()
    }

    /// Go on until something is so. Threads take their time, and a computer that
    /// builds something else meanwhile gives them little.
    pub fn until(&mut self, what: &str, is_so: impl Fn(&Self) -> bool) {
        for _ in 0..1500 {
            if is_so(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
            self.test.settle();
        }
        panic!("it never came to this: {what}; {}", self.trouble());
    }

    /// Another window with the same state, as after coming back.
    pub fn again(self) -> Self {
        self.again_after(|_| ())
    }

    /// The same, with something done to the folder of the state before.
    pub fn again_after(self, meanwhile: impl FnOnce(&Path)) -> Self {
        assert!(self.test.shell.may_close());
        self.anew(meanwhile)
    }

    /// The same, although not everything was saved and nobody was asked.
    pub fn after_a_crash(self) -> Self {
        self.anew(|_| ())
    }

    fn anew(self, meanwhile: impl FnOnce(&Path)) -> Self {
        let Test { window: open, shell, folder, .. } = self.test;
        shell.sources.close_all_but(None);
        let state = shell.state.clone();
        drop((open, shell));
        meanwhile(&folder.path().join("state"));
        Self { test: without_reports(window(folder, state, None)) }
    }
}

#[test]
fn a_chapter_is_edited_on_its_own_and_built_with_its_paper() {
    let mut desk = desk();
    assert!(Effect::untrack(|| desk.test.shell.is_start()));
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&book.join("closed/proof.tex"));
    desk.open(&book.join("open/proof.tex"));
    assert_eq!(desk.tabs(), ["main.tex", "closed/proof.tex", "open/proof.tex"]);
    desk.test.type_in("Not ");
    desk.open(&book.join("closed/proof.tex"));
    desk.until("the chapter is saved", |desk| {
        desk.read("Book/open/proof.tex").as_deref() == Some("Not An open proof.\n")
    });
    assert_eq!(desk.read("Book/closed/proof.tex").unwrap(), "A closed proof.\n");
    assert_eq!(desk.read("Book/main.tex").unwrap(), MAIN);
    assert_eq!(desk.test.session().paper.path(), book.join("main.tex"));
    // Undo is about the text in front and no other.
    desk.test.control("z");
    assert_eq!(desk.test.shell.sources.find(&book.join("open/proof.tex")).unwrap().file.text(), "Not An open proof.\n");
}

#[test]
fn a_damaged_record_is_kept_and_the_window_says_so_once() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    let mut desk = desk.again_after(|state| {
        for name in ["projects.json", "preferences.json"] {
            fs::write(state.join(name), "{\"look\": ").unwrap();
        }
    });
    let said = desk.trouble();
    assert!(said.contains("preferences.damaged-1.json and projects.damaged-1.json were damaged"), "{said}");
    for name in ["projects", "preferences"] {
        let kept = desk.test.folder.path().join("state").join(format!("{name}.damaged-1.json"));
        assert_eq!(fs::read_to_string(kept).unwrap(), "{\"look\": ");
    }
    desk.open(&book);
    assert_eq!(desk.tabs(), ["main.tex"], "everything works all the same");
    assert_eq!(desk.again().trouble(), "");
}

#[test]
fn a_project_comes_back_as_it_was_left() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&book.join("notes.md"));
    desk.open(&book.join("closed/proof.tex"));
    desk.test.press(NamedKey::ArrowRight);
    desk.test.press(NamedKey::ArrowRight);
    let shell = desk.test.shell.clone();
    shell.tree.set_open(&book.join("closed"), true);
    drop(shell);
    let mut desk = desk.again();
    fs::remove_file(book.join("notes.md")).unwrap();
    assert!(Effect::untrack(|| desk.test.shell.is_start()));
    let recent = desk.test.shell.recents.get_untracked();
    assert_eq!(recent[0].folder, book);
    assert_eq!(recent[0].tabs[2], Tab { path: "closed/proof.tex".into(), left: Left { caret: 2, top: 0, above: 0.0 } });
    desk.open(&book);
    assert_eq!(desk.tabs(), ["main.tex", "closed/proof.tex"], "a tab whose file is gone is passed over");
    assert_eq!(desk.front(), Some(book.join("closed/proof.tex")));
    assert!(desk.test.shell.tree.open.get_untracked().contains(&book.join("closed")));
    desk.test.type_in("!");
    let source = desk.test.shell.sources.find(&book.join("closed/proof.tex")).unwrap();
    assert_eq!(source.file.text(), "A !closed proof.\n");
    assert!(!book.join("notes.md").exists());
}

#[test]
fn an_open_chapter_moves_with_its_text_and_leaves_nothing_behind() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&book.join("open/proof.tex"));
    desk.test.type_in("New ");
    let shell = desk.test.shell.clone();
    // Before it was saved.
    shell.relocate(&book.join("open/proof.tex"), &book, "opening.tex");
    desk.test.settle();
    assert_eq!(desk.read("Book/opening.tex").unwrap(), "New An open proof.\n");
    assert_eq!(desk.front(), Some(book.join("opening.tex")));
    desk.test.focus(Region::Tabs);
    desk.test.type_in("and ");
    desk.until("it is saved there", |desk| desk.read("Book/opening.tex").unwrap().starts_with("New and "));
    // A folder with something open in it.
    desk.open(&book.join("closed/proof.tex"));
    shell.relocate(&book.join("closed"), &book, "shut");
    desk.test.settle();
    assert_eq!(desk.tabs(), ["main.tex", "opening.tex", "shut/proof.tex"]);
    assert_eq!(desk.front(), Some(book.join("shut/proof.tex")));
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(10));
        desk.test.settle();
    }
    assert!(!book.join("open/proof.tex").exists() && !book.join("closed").exists());
    // LaTeX may have named the folder with other capitals.
    let named = crate::explorer::moved_path(&book.join("SHUT/Proof.tex"), &book.join("shut"), &book.join("closed"));
    assert_eq!(named, if cfg!(windows) { book.join("closed/Proof.tex") } else { book.join("SHUT/Proof.tex") });
}

#[test]
fn what_another_program_wrote_is_asked_about_where_something_was_typed() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&book.join("open/proof.tex"));
    let shell = desk.test.shell.clone();
    let state = |path: &str| shell.sources.find(&book.join(path)).unwrap().file.save_state.get_untracked();
    let file = |path: &str| shell.sources.find(&book.join(path)).unwrap().file.clone();
    let theirs = MAIN.replace("closed", "open");
    fs::write(book.join("main.tex"), &theirs).unwrap();
    fs::write(book.join("open/proof.tex"), "Theirs.\n").unwrap();
    for path in ["main.tex", "open/proof.tex"] {
        file(path).write_in(&[(0..0, "% Mine.\n".into())]);
    }
    shell.look_again();
    desk.until("both are noticed", |_| {
        state("main.tex") == SaveState::ChangedOnDisk && state("open/proof.tex") == SaveState::ChangedOnDisk
    });
    let mine = "% Mine.\nAn open proof.\n";
    assert_eq!(file("open/proof.tex").text(), mine, "nothing is replaced without a word");
    file("main.tex").resolve_disk_change(true);
    file("open/proof.tex").resolve_disk_change(false);
    desk.until("both are settled", |_| {
        state("main.tex") == SaveState::Saved && state("open/proof.tex") == SaveState::Saved
    });
    assert_eq!(file("main.tex").text(), theirs);
    assert_eq!(desk.read("Book/main.tex").unwrap(), theirs);
    assert_eq!(desk.read("Book/open/proof.tex").unwrap(), mine);
    shell.look_again();
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(10));
        desk.test.settle();
    }
    assert_eq!(state("open/proof.tex"), SaveState::Saved, "what is ours is not taken for another's");
}

#[test]
fn a_line_that_latex_named_is_found_after_lines_were_put_above_it() {
    let mut desk = desk();
    let book = desk.book("Book");
    fs::write(book.join("open/proof.tex"), "One.\nTwo.\nThree.\n").unwrap();
    desk.open(&book);
    desk.open(&book.join("open/proof.tex"));
    let path = book.join("open/proof.tex");
    let hash = desk.test.shell.sources.find(&path).unwrap().file.hash();
    let compiled = Place { hash, offset: "One.\nTwo.\n".len(), length: 0 };
    desk.test.type_in("Zero. ");
    desk.test.press(NamedKey::Enter);
    desk.test.press(NamedKey::Enter);
    desk.test.session().reveal_line(Some(&path), 3, Some(&compiled));
    desk.test.settle();
    desk.test.focus(Region::Tabs);
    desk.test.type_in("Here: ");
    let text = desk.test.shell.sources.find(&path).unwrap().file.text();
    assert_eq!(text, "Zero. \n\nOne.\nTwo.\nHere: Three.\n");
}

#[test]
fn a_change_that_is_refused_changes_nothing() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&book.join("open/proof.tex"));
    desk.test.type_in("Kept ");
    let shell = desk.test.shell.clone();
    let move_it = |desk: &mut Desk, from: &str, to: &str, name: &str| {
        shell.relocate(&book.join(from), &book.join(to), name);
        desk.test.settle();
        desk.trouble()
    };
    assert!(move_it(&mut desk, "open/proof.tex", "closed", "proof.tex").contains("already exists"));
    assert!(move_it(&mut desk, "open/proof.tex", "open", "a:b.tex").contains("does not allow"));
    assert!(move_it(&mut desk, "open", "open", "in").contains("into itself"));
    assert!(move_it(&mut desk, "main.tex", "", "paper.tex").contains("main document"));
    // Someone else has the other one.
    let other = PaperId::of(&book.join("closed/proof.tex"));
    let held = exposition_workspace::state::Lock::try_take(&shell.state.paper_lock(&other)).unwrap();
    assert!(move_it(&mut desk, "closed", "", "shut").contains("another eXposition window"));
    drop(held);
    assert_eq!(desk.tabs(), ["main.tex", "open/proof.tex"]);
    desk.test.focus(Region::Tabs);
    desk.test.type_in("and ");
    desk.until("typing goes on", |desk| {
        desk.read("Book/open/proof.tex").as_deref() == Some("Kept and An open proof.\n")
    });
    assert_eq!(desk.read("Book/closed/proof.tex").unwrap(), "A closed proof.\n");
}

#[test]
fn a_name_is_typed_in_the_list() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    let shell = desk.test.shell.clone();
    shell.tree.name(Naming::NewFile(book.clone()));
    desk.test.settle();
    desk.test.type_in("main.tex");
    desk.test.press(NamedKey::Enter);
    assert!(desk.trouble().contains("already exists"));
    assert!(shell.tree.naming.with_untracked(Option::is_some), "the name can be corrected");
    desk.test.control("a");
    desk.test.type_in("lemma");
    desk.test.press(NamedKey::Enter);
    assert_eq!(desk.read("Book/lemma.tex").unwrap(), "");
    assert_eq!(desk.front(), Some(book.join("lemma.tex")));
    // The ending stays when a name is typed over the old one.
    desk.test.focus(Region::Files);
    desk.test.press(NamedKey::F2);
    desk.test.type_in("claim");
    desk.test.press(NamedKey::Enter);
    assert!(book.join("claim.tex").exists() && !book.join("lemma.tex").exists());
    desk.test.press(NamedKey::F2);
    desk.test.type_in("never");
    desk.test.press(NamedKey::Escape);
    assert!(book.join("claim.tex").exists() && shell.tree.naming.with_untracked(Option::is_none));
    // The paper is written while it is built, so its name stays.
    shell.tree.cursor.set(Some(book.join("main.tex")));
    desk.test.press(NamedKey::F2);
    assert!(shell.tree.naming.with_untracked(Option::is_none) && desk.trouble().contains("main document"));
    assert_eq!(desk.read("Book/main.tex").unwrap(), MAIN);
}

#[test]
fn a_click_on_a_folder_gives_its_keys_to_the_list() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    let shell = desk.test.shell.clone();
    desk.test.focus(Region::Tabs);
    // The first row is the folder `closed`.
    let list = shell.tree_area.get().unwrap().visual_rect().origin();
    desk.test.window.click(list.x + 60.0, list.y + 14.0);
    desk.test.settle();
    assert_eq!(shell.tree.cursor.get_untracked(), Some(book.join("closed")));
    desk.test.press(NamedKey::F2);
    assert!(shell.tree.naming.with_untracked(Option::is_some), "F2 asks for a name");
    desk.test.type_in("shut");
    desk.test.press(NamedKey::Enter);
    assert!(book.join("shut").is_dir() && !book.join("closed").exists());
    desk.test.window.click(list.x + 60.0, list.y + 14.0);
    desk.test.settle();
    desk.test.press(NamedKey::Delete);
    assert!(shell.over.with_untracked(Option::is_some), "Delete asks first");
    desk.test.press(NamedKey::Escape);
    // In the text the same keys are about the text.
    desk.test.focus(Region::Tabs);
    desk.test.press(NamedKey::Delete);
    desk.test.press(NamedKey::F2);
    assert!(shell.over.with_untracked(Option::is_none) && shell.tree.naming.with_untracked(Option::is_none));
    assert_eq!(desk.test.text(), MAIN[1..]);
}

#[test]
fn leaving_a_project_asks_about_a_draft_and_takes_nothing_along() {
    let mut desk = desk();
    let (one, two) = (desk.book("One"), desk.book("Two"));
    desk.open(&one);
    desk.test.focus(Region::Lemma);
    desk.test.control("j");
    desk.test.type_in("a question");
    desk.open(&two);
    let shell = desk.test.shell.clone();
    assert!(shell.over.with_untracked(Option::is_some));
    // Nothing else hears the keys meanwhile, and Escape stays.
    desk.test.control("m");
    desk.test.press(NamedKey::Escape);
    assert_eq!(shell.sources.folder.get_untracked(), Some(one.clone()));
    assert_eq!(desk.test.draft(), "a question");
    assert!(shell.panes.layout.get_untracked().pages);
    desk.open(&two);
    desk.test.press(NamedKey::Tab);
    desk.test.press(NamedKey::Enter);
    assert_eq!(shell.sources.folder.get_untracked(), Some(two.clone()));
    assert_eq!((desk.test.draft(), desk.test.session().paper.path()), (String::new(), two.join("main.tex")));
    assert_eq!(desk.tabs(), ["main.tex"]);
    let folders: Vec<_> = shell.recents.get_untracked().iter().map(|one| one.folder.clone()).collect();
    assert_eq!(folders, [two, one]);
}

#[test]
fn the_list_follows_the_file_in_front_and_nothing_else() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    let tree = desk.test.shell.tree.clone();
    desk.open(&book.join("closed/proof.tex"));
    assert_eq!(tree.cursor.get_untracked(), Some(book.join("closed/proof.tex")));
    // A folder is closed over the file in front, and another is gone to.
    desk.test.focus(Region::Files);
    desk.test.press(NamedKey::ArrowLeft);
    desk.test.press(NamedKey::ArrowLeft);
    assert!(tree.open.with_untracked(|open| open.is_empty()));
    desk.test.press(NamedKey::ArrowDown);
    desk.test.press(NamedKey::ArrowRight);
    assert_eq!(tree.cursor.get_untracked(), Some(book.join("open")));
    assert_eq!(tree.place(), Some(book.join("open")));
    assert_eq!(desk.front(), Some(book.join("closed/proof.tex")));
}

#[test]
fn a_paper_that_another_window_has_leaves_this_one_as_it_is() {
    let mut desk = desk();
    let (one, two) = (desk.book("One"), desk.book("Two"));
    desk.open(&one);
    desk.test.focus(Region::Tabs);
    desk.test.type_in("x");
    let shell = desk.test.shell.clone();
    let held = PaperId::of(&two.join("main.tex"));
    let held = exposition_workspace::state::Lock::try_take(&shell.state.paper_lock(&held)).unwrap();
    desk.open(&two);
    assert!(!desk.trouble().is_empty());
    assert_eq!(shell.sources.folder.get_untracked(), Some(one.clone()));
    desk.test.control("z");
    assert_eq!(desk.test.text(), MAIN);
    drop(held);
    desk.open(&two);
    assert_eq!(shell.sources.folder.get_untracked(), Some(two));
    // The other project can be written by someone else now.
    let free = PaperId::of(&one.join("main.tex"));
    assert!(exposition_workspace::state::Lock::try_take(&shell.state.paper_lock(&free)).unwrap().is_some());
}

#[test]
fn the_main_document_is_a_choice_that_is_kept() {
    let mut desk = desk();
    let paper = |title: &str| format!("\\documentclass{{article}}\\begin{{document}}{title}\\end{{document}}\n");
    desk.make(&[("Two/paper.tex", &paper("P")), ("Two/supplement.tex", &paper("S"))]);
    let two = desk.at("Two");
    desk.open(&two);
    let shell = desk.test.shell.clone();
    assert!(shell.session.with_untracked(Option::is_none));
    assert_eq!(shell.candidates.get_untracked().len(), 2);
    shell.set_main(&two.join("supplement.tex"));
    desk.test.settle();
    desk.open(&two.join("paper.tex"));
    desk.test.type_in("%");
    assert_eq!(desk.test.session().paper.path(), two.join("supplement.tex"));
    // Another one, with the text, its history and what is in front as they were.
    shell.set_main(&two.join("paper.tex"));
    desk.test.settle();
    assert_eq!(
        (desk.tabs(), desk.front()),
        (vec!["paper.tex".into(), "supplement.tex".into()], Some(two.join("paper.tex")))
    );
    desk.test.focus(Region::Tabs);
    desk.test.control("z");
    assert_eq!(desk.test.text(), paper("P"));
    shell.set_main(&two.join("supplement.tex"));
    desk.test.settle();
    drop(shell);

    // One that cannot be read is still the one that was chosen.
    let mut desk = desk.again();
    let good = fs::read(two.join("supplement.tex")).unwrap();
    patiently(|| fs::write(two.join("supplement.tex"), b"\\documentclass{article} caf\xe9"));
    desk.open(&two);
    assert!(desk.test.shell.session.with_untracked(Option::is_none) && !desk.trouble().is_empty());
    let mut desk = desk.again();
    patiently(|| fs::write(two.join("supplement.tex"), &good));
    desk.open(&two);
    assert_eq!(desk.test.session().paper.path(), two.join("supplement.tex"));

    let mut desk = desk.again();
    patiently(|| fs::remove_file(two.join("supplement.tex")));
    desk.open(&two);
    let shell = desk.test.shell.clone();
    assert!(shell.session.with_untracked(Option::is_none), "no other document takes its place");
    assert_eq!(shell.vanished.get_untracked(), Some(two.join("supplement.tex")));
    fs::write(two.join("supplement.tex"), paper("S")).unwrap();
    shell.look_again();
    desk.test.settle();
    assert_eq!(desk.test.session().paper.path(), two.join("supplement.tex"));
}

#[test]
fn a_folder_without_a_paper_is_usable_and_can_become_one() {
    let mut desk = desk();
    fs::create_dir_all(desk.at("Empty")).unwrap();
    let empty = desk.at("Empty");
    desk.open(&empty);
    let shell = desk.test.shell.clone();
    assert!(shell.session.with_untracked(Option::is_none));
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0, "nothing is put into a folder that is opened");
    shell.tree.name(Naming::NewFile(empty.clone()));
    desk.test.settle();
    desk.test.type_in("draft");
    desk.test.press(NamedKey::Enter);
    desk.test.type_in("Some text.");
    desk.until("it is saved", |desk| desk.read("Empty/draft.tex").as_deref() == Some("Some text."));
    assert!(shell.session.with_untracked(Option::is_none));
    desk.test.type_in(" \\documentclass{article}");
    desk.test.press(NamedKey::Home);
    desk.test.type_in("\\documentclass{article}%");
    desk.until("it is a paper", |desk| desk.test.shell.session.with_untracked(Option::is_some));
    desk.test.type_in("!");
    assert!(desk.test.text().starts_with("\\documentclass{article}%!"), "the caret stays: {}", desk.test.text());
}

#[test]
fn a_new_paper_has_a_folder_of_its_own() {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let mut desk = desk();
    fs::create_dir_all(desk.at("Papers")).unwrap();
    let papers = desk.at("Papers");
    let shell = desk.test.shell.clone();
    shell.projects.set_place_for_papers(&papers);
    for name in ["Über Räume", "Second"] {
        shell.new_paper();
        desk.test.settle();
        desk.test.type_in(name);
        desk.test.press(NamedKey::Enter);
        assert!(shell.over.with_untracked(Option::is_none));
        desk.test.type_in("What I write.");
        let text = desk.test.text();
        assert!(text.contains("\n\nWhat I write.\n\n\\end{document}"), "{text}");
        COUNT.fetch_add(1, Ordering::Relaxed);
    }
    assert_eq!(fs::read_dir(&papers).unwrap().count(), COUNT.load(Ordering::Relaxed) as usize);
    shell.new_paper();
    desk.test.settle();
    desk.test.type_in("second");
    desk.test.press(NamedKey::Enter);
    let taken = cfg!(windows);
    assert_eq!(shell.over.with_untracked(Option::is_some), taken);
    if taken {
        desk.test.press(NamedKey::Escape);
        assert_eq!(shell.sources.folder.get_untracked(), Some(papers.join("Second")));
    }
    // A draft is asked about once.
    desk.test.focus(Region::Lemma);
    desk.test.control("j");
    desk.test.type_in("a question");
    shell.new_paper();
    desk.test.settle();
    desk.test.type_in("Third");
    desk.test.press(NamedKey::Enter);
    assert!(!papers.join("Third").exists());
    desk.test.press(NamedKey::Tab);
    desk.test.press(NamedKey::Enter);
    assert_eq!(shell.sources.folder.get_untracked(), Some(papers.join("Third")));
    assert!(shell.over.with_untracked(Option::is_none));
}

#[test]
fn a_pdf_on_its_own_opens_no_folder() {
    let mut desk = desk();
    desk.book("Book");
    let pdf = desk.at("Book/away.pdf");
    fs::write(&pdf, b"%PDF-1.4").unwrap();
    desk.open(&pdf);
    let shell = &desk.test.shell;
    assert_eq!(shell.sources.folder.get_untracked(), None);
    assert!(shell.recents.get_untracked().is_empty() && shell.session.with_untracked(Option::is_none));
    assert_eq!(shell.references.with_untracked(Vec::len), 1);
}

#[test]
fn a_file_that_moves_keeps_its_history_and_its_caret() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&book.join("open/proof.tex"));
    let shell = desk.test.shell.clone();
    let source = shell.sources.find(&book.join("open/proof.tex")).unwrap();
    desk.test.focus(Region::Tabs);
    desk.test.type_in("One ");
    desk.test.press(NamedKey::ArrowRight);
    desk.test.type_in("two ");
    let text = "One Atwo n open proof.\n";
    assert_eq!(source.file.text(), text);
    let left = source.left();
    let lock = |path: &Path| shell.state.paper_lock(&PaperId::of(path));
    let is_held = |path: &Path| exposition_workspace::state::Lock::try_take(&lock(path)).unwrap().is_none();

    shell.relocate(&book.join("open/proof.tex"), &book.join("open"), "claim.tex");
    desk.test.settle();
    shell.relocate(&book.join("open"), &book.join("closed"), "Ouvert é");
    desk.test.settle();
    let now = book.join("closed/Ouvert é/claim.tex");
    assert_eq!((desk.trouble(), desk.front()), (String::new(), Some(now.clone())));
    assert_eq!(desk.tabs(), ["main.tex", "closed/Ouvert é/claim.tex"]);
    assert!(Rc::ptr_eq(&shell.sources.find(&now).unwrap(), &source));
    assert_eq!(source.left(), left);
    assert!(is_held(&now) && !is_held(&book.join("open/proof.tex")), "the lock goes along");

    // The keyboard goes back, and nothing else was touched.
    desk.test.focus(Region::Tabs);
    desk.test.control("z");
    assert_eq!(source.file.text(), "One An open proof.\n");
    desk.test.control("z");
    assert_eq!(source.file.text(), "An open proof.\n");
    let read = "Book/closed/Ouvert é/claim.tex";
    desk.until("the undone text is saved there", |desk| desk.read(read).unwrap() == "An open proof.\n");
    desk.test.control("y");
    desk.test.control("y");
    assert_eq!(source.file.text(), text);
    desk.test.type_in("three ");
    desk.until("and the redone one", |desk| desk.read(read).unwrap() == "One Atwo three n open proof.\n");

    // A note, and LaTeX again.
    shell.relocate(&now, &book, "claim.md");
    desk.test.settle();
    assert_eq!(source.kind.get_untracked(), project::Kind::Text);
    shell.relocate(&book.join("claim.md"), &book, "Claim.tex");
    desk.test.settle();
    shell.relocate(&book.join("Claim.tex"), &book, "claim.tex");
    desk.test.settle();
    assert!(is_held(&book.join("claim.tex")), "other capitals are the same file");
    desk.test.focus(Region::Tabs);
    desk.test.control("z");
    desk.until("it is saved at its last place", |desk| desk.read("Book/claim.tex").unwrap() == text);
    for old in ["open/proof.tex", "open/claim.tex", "closed/Ouvert é/claim.tex", "claim.md"] {
        assert!(!book.join(old).exists(), "{old}");
    }
}

#[test]
fn history_that_cannot_be_kept_is_asked_about_first() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&book.join("open/proof.tex"));
    let shell = desk.test.shell.clone();
    let source = shell.sources.find(&book.join("open/proof.tex")).unwrap();
    // It would be no text any more.
    let rename = |desk: &mut Desk| {
        shell.relocate(&book.join("open/proof.tex"), &book.join("open"), "proof.png");
        desk.test.settle();
    };
    desk.test.focus(Region::Tabs);
    desk.test.type_in("One ");
    rename(&mut desk);
    assert!(shell.over.with_untracked(Option::is_some));
    desk.test.press(NamedKey::Escape);
    assert!(book.join("open/proof.tex").exists() && !book.join("open/proof.png").exists());
    desk.test.focus(Region::Tabs);
    desk.test.control("z");
    assert_eq!(source.file.text(), "An open proof.\n");
    rename(&mut desk);
    desk.test.press(NamedKey::Tab);
    desk.test.press(NamedKey::Enter);
    assert_eq!(desk.trouble(), "");
    assert_eq!(desk.read("Book/open/proof.png").unwrap(), "An open proof.\n");
    assert_eq!(desk.tabs(), ["main.tex"]);
}

#[cfg(windows)]
#[test]
fn a_file_that_cannot_be_deleted_keeps_its_history() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&book.join("open/proof.tex"));
    let shell = desk.test.shell.clone();
    let source = shell.sources.find(&book.join("open/proof.tex")).unwrap();
    desk.test.focus(Region::Tabs);
    desk.test.type_in("One ");
    let entry = |name: &str| project::list(&book).unwrap().into_iter().find(|entry| entry.name == name).unwrap();
    let delete = |desk: &mut Desk, name: &str| {
        shell.ask_to_delete(&entry(name));
        desk.test.settle();
        desk.test.press(NamedKey::Tab);
        desk.test.press(NamedKey::Enter);
        desk.until("it is over", |_| !shell.is_deleting.get());
    };
    desk.until("it is saved", |desk| desk.read("Book/open/proof.tex").unwrap().starts_with("One "));
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(book.join("open/proof.tex")).unwrap();
    delete(&mut desk, "open");
    assert!(desk.trouble().contains("in use"), "{}", desk.trouble());
    drop(held);
    assert_eq!(desk.tabs(), ["main.tex", "open/proof.tex"]);
    desk.test.focus(Region::Tabs);
    desk.test.control("z");
    desk.until("it is saved as before", |desk| desk.read("Book/open/proof.tex").unwrap() == "An open proof.\n");
    desk.test.type_in("Two ");
    // A closed file is not written again, whatever becomes of a deletion.
    source.file.settle();
    let other = shell.sources.load(&book.join("closed/proof.tex"), false).unwrap().file.clone();
    other.leave();
    other.close();
    other.stay();
    other.document().edit_single(Selection::caret(0, CursorAffinity::Forward), "Late ", EditType::Other);
    other.save();
    std::thread::sleep(Duration::from_millis(50));
    desk.test.settle();
    assert_eq!(desk.read("Book/closed/proof.tex").unwrap(), "A closed proof.\n");
    delete(&mut desk, "open");
    assert_eq!((desk.tabs(), desk.trouble()), (vec!["main.tex".to_owned()], String::new()));
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(10));
        desk.test.settle();
    }
    assert!(!book.join("open").exists());
    assert!(source.file.text().starts_with("Two "));
}
