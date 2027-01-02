//! Files that are pulled in the list, and files that another program brings.

use floem::kurbo::Point;
use floem::ui_events::keyboard::KeyState;

use super::projects::{Desk, desk};
use super::typesetting::{answer, question};
use super::*;
use crate::assistant::materials::Stand;
use crate::drag::To;

impl Desk {
    /// Where this is in the list of files.
    fn row(&self, name: &str) -> Point {
        let tree = &self.test.shell.tree;
        let path = self.at(name);
        tree.middle_of(&path).unwrap_or_else(|| panic!("{name} is not in the list"))
    }

    fn grab(&mut self, from: Point, to: Point) {
        self.test.window.pointer_down(from.x, from.y);
        self.test.window.pointer_move(from.x + 3.0, from.y + 12.0);
        self.test.window.pointer_move(to.x, to.y);
        self.test.settle();
    }

    fn let_fall(&mut self, at: Point) {
        self.test.window.pointer_up(at.x, at.y);
        self.test.settle();
    }

    fn pull_row(&mut self, from: &str, to: &str) {
        let (from, to) = (self.row(from), self.row(to));
        self.grab(from, to);
        self.let_fall(to);
    }

    fn hint(&self) -> String {
        let drag = self.test.shell.dragging.drag.get_untracked();
        drag.map(|drag| drag.aim.map_or_else(str::to_owned, |aim| aim.says)).unwrap_or_default()
    }

    /// Another program brings these and lets them go here.
    fn bring(&mut self, names: &[&str], at: Point) {
        let paths: Vec<PathBuf> = names.iter().map(|name| self.at(name)).collect();
        // Only a real window is told of files by the system, and this is what it does then.
        let shell = self.test.shell.clone();
        Effect::untrack(|| shell.receive(paths.into(), at));
        // The disk is asked what they are.
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(5));
            self.test.settle();
        }
        Effect::untrack(|| shell.take_in(at));
        self.test.settle();
        assert!(self.test.shell.dragging.drag.with_untracked(Option::is_none));
    }

    /// What a click with Ctrl does.
    fn pick_row(&mut self, name: &str) {
        let shell = self.test.shell.clone();
        Effect::untrack(|| shell.tree.toggle(&self.at(name)));
        self.test.settle();
    }
}

fn composer(desk: &mut Desk) -> Point {
    desk.test.control("e");
    let thread = desk.test.shell.assistant.thread();
    thread.sheet.get().expect("a composer").visual_rect().center()
}

fn opened() -> Desk {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.until("the files are there", |desk| desk.test.shell.tree.middle_of(&desk.at("Book/notes.md")).is_some());
    desk
}

#[test]
fn a_chapter_that_is_pulled_into_another_folder_stays_open_and_saves_there() {
    let mut desk = opened();
    desk.open(&desk.at("Book/open/proof.tex"));
    desk.test.type_in("Not ");
    let file = desk.test.shell.sources.find(&desk.at("Book/open/proof.tex")).unwrap().file.clone();
    desk.make(&[("Book/parts/a.tex", "a")]);
    desk.test.shell.look_again();
    desk.until("the folder is there", |desk| desk.test.shell.tree.middle_of(&desk.at("Book/parts")).is_some());
    desk.pull_row("Book/open/proof.tex", "Book/parts");
    assert_eq!(desk.trouble(), "");
    assert_eq!(file.path(), desk.at("Book/parts/proof.tex"));
    assert!(desk.read("Book/open/proof.tex").is_none());
    assert_eq!(desk.read("Book/parts/proof.tex").unwrap(), "Not An open proof.\n");
    desk.test.focus(Region::Tabs);
    desk.test.type_in("so. ");
    desk.until("it is saved where it is now", |desk| {
        desk.read("Book/parts/proof.tex").is_some_and(|text| text.contains("so. "))
    });
    assert!(desk.read("Book/open/proof.tex").is_none());
    desk.test.control("z");
    assert!(!file.text().contains("so. "), "what was done can still be undone");
}

#[test]
fn where_it_goes_is_shown_and_escape_or_the_same_folder_does_nothing() {
    let mut desk = opened();
    let (notes, folder) = (desk.row("Book/notes.md"), desk.row("Book/closed"));
    desk.grab(notes, folder);
    assert_eq!(desk.hint(), "Move to closed");
    let hold = |desk: &mut Desk, state: KeyState, modifiers: Modifiers| {
        let key = Key::Named(NamedKey::Control);
        let pressed = KeyboardEvent { key, state, modifiers, ..KeyboardEvent::default() };
        desk.test.window.dispatch_event(Event::Key(pressed.into()));
        desk.test.settle();
    };
    hold(&mut desk, KeyState::Down, Modifiers::empty());
    assert_eq!(desk.hint(), "Copy to closed");
    hold(&mut desk, KeyState::Up, Modifiers::CONTROL);
    assert_eq!(desk.hint(), "Move to closed");
    // The folder opens when the pointer stays.
    desk.until("the folder is open", |desk| {
        desk.test.shell.tree.middle_of(&desk.at("Book/closed/proof.tex")).is_some()
    });
    desk.test.press(NamedKey::Escape);
    assert!(desk.test.shell.dragging.drag.with_untracked(Option::is_none));
    desk.let_fall(folder);
    assert_eq!(desk.read("Book/notes.md").unwrap(), "A note.\n");
    // It is in this folder already.
    let main = desk.row("Book/main.tex");
    desk.grab(notes, main);
    assert_eq!(desk.hint(), "");
    desk.let_fall(main);
    assert!(desk.read("Book/notes.md").is_some() && desk.trouble().is_empty());
    // A folder does not go into itself, and the main document stays.
    desk.pull_row("Book/closed", "Book/closed/proof.tex");
    assert!(desk.read("Book/closed/proof.tex").is_some());
    desk.pull_row("Book/main.tex", "Book/closed");
    assert!(desk.trouble().contains("main document"), "{}", desk.trouble());
    assert!(desk.read("Book/main.tex").is_some());
}

#[test]
fn several_go_together_and_a_name_that_is_taken_is_asked_about() {
    let mut desk = opened();
    desk.make(&[("Book/one.txt", "1"), ("Book/two.txt", "2"), ("Book/closed/two.txt", "other")]);
    desk.test.shell.look_again();
    desk.until("they are there", |desk| desk.test.shell.tree.middle_of(&desk.at("Book/two.txt")).is_some());
    for (label, moved, both) in [("Cancel", false, false), ("Skip it", true, false), ("Keep both", true, true)] {
        desk.make(&[("Book/one.txt", "1"), ("Book/two.txt", "2")]);
        let _ = fs::remove_file(desk.at("Book/closed/one.txt"));
        desk.test.shell.look_again();
        desk.until("they are there", |desk| desk.test.shell.tree.middle_of(&desk.at("Book/one.txt")).is_some());
        let (shell, all) = (desk.test.shell.clone(), ["Book/one.txt", "Book/two.txt"].map(|name| desk.at(name)));
        Effect::untrack(|| shell.tree.choose_all(&all[..1]));
        desk.pick_row("Book/two.txt");
        assert_eq!(Effect::untrack(|| shell.tree.chosen_entries()).len(), 2);
        desk.pull_row("Book/one.txt", "Book/closed");
        assert!(question(&desk).is_some(), "{}", desk.trouble());
        answer(&mut desk, label);
        assert_eq!(desk.read("Book/closed/one.txt").is_some(), moved, "{label}: {}", desk.trouble());
        assert_eq!(desk.read("Book/closed/two copy.txt").as_deref(), both.then_some("2"), "{label}");
        assert_eq!(desk.read("Book/closed/two.txt").unwrap(), "other");
        assert_eq!(desk.read("Book/two.txt").is_some(), !both, "{label}");
    }
}

#[test]
fn what_another_program_brings_is_copied_into_the_folder_below_it() {
    let mut desk = opened();
    desk.make(&[("out/figure.pdf", "%PDF"), ("out/data/a.csv", "n\n1\n")]);
    let at = desk.row("Book/closed");
    desk.bring(&["out/figure.pdf", "out/data"], at);
    desk.until("they are there", |desk| desk.read("Book/closed/data/a.csv").is_some());
    assert!(desk.read("Book/closed/figure.pdf").is_some());
    assert!(desk.read("out/figure.pdf").is_some() && desk.read("out/data/a.csv").is_some(), "the originals stay");
    // What Lean would run is asked about first.
    desk.make(&[("out/proofs/lakefile.lean", "-- runs")]);
    desk.bring(&["out/proofs"], at);
    desk.until("it is asked", |desk| question(desk).is_some());
    answer(&mut desk, "Cancel");
    assert!(desk.read("Book/closed/proofs/lakefile.lean").is_none());
}

#[test]
fn files_over_the_message_are_attached_and_nothing_else_happens() {
    let mut desk = opened();
    desk.make(&[("out/outside.txt", "from outside"), ("out/deep/a.txt", "a")]);
    let at = composer(&mut desk);
    let thread = desk.test.shell.assistant.thread();
    thread.set_draft("What is this?");
    desk.bring(&["out/outside.txt"], at);
    // One of the project goes as it is on the screen, and its file is neither moved nor saved for it.
    let notes = desk.row("Book/notes.md");
    desk.grab(notes, at);
    assert!(desk.hint().starts_with("Attach to "), "{}", desk.hint());
    let is_chat = |desk: &Desk| {
        let aim = desk.test.shell.dragging.drag.get_untracked().and_then(|drag| drag.aim.ok());
        matches!(aim.map(|aim| aim.to), Some(To::Chat(_)))
    };
    assert!(is_chat(&desk));
    desk.let_fall(at);
    desk.until("both are attached", |_| {
        let all = thread.materials.get_untracked();
        all.len() == 2 && all.iter().all(|one| one.stand.get_untracked() != Stand::Reading)
    });
    let names: Vec<String> = thread.materials.get_untracked().iter().map(|one| one.name.get_untracked()).collect();
    assert_eq!(names, ["outside.txt", "notes.md"]);
    assert_eq!(thread.draft_text(), "What is this?");
    assert!(thread.materials.get_untracked().iter().all(|one| !Effect::untrack(|| one.has_programs())));
    assert!(desk.read("Book/notes.md").is_some() && desk.read("Book/outside.txt").is_none());
    assert!(thread.asked.get_untracked().is_empty(), "nothing is sent");
    // A folder is refused, and it does not go anywhere else either.
    desk.bring(&["out/deep"], at);
    assert_eq!(thread.materials.get_untracked().len(), 2);
    assert!(desk.test.shell.note.get_untracked().is_some_and(|note| note.contains("folder cannot be attached")));
    let folder = desk.row("Book/closed");
    desk.grab(folder, at);
    desk.let_fall(at);
    assert!(desk.read("Book/closed/proof.tex").is_some() && thread.materials.get_untracked().len() == 2);
}

/// The same as the system tells it, one after another with nothing done in the window between.
#[test]
fn another_program_can_bring_files_twice_in_a_row() {
    use floem::{AppConfig, Application};
    let folder = tempfile::tempdir().unwrap();
    let (book, out) = (folder.path().join("Book"), folder.path().join("out"));
    fs::create_dir_all(&book).unwrap();
    fs::create_dir_all(out.join("Sources")).unwrap();
    for (name, text) in [("Book/main.tex", PAPER), ("out/a.txt", "a"), ("out/b.txt", "b"), ("out/Sources/c.txt", "c")] {
        fs::write(folder.path().join(name), text).unwrap();
    }
    let state = State::open(&folder.path().join("state")).unwrap();
    let made: Rc<RefCell<Option<Rc<Shell>>>> = Rc::default();
    let (keep, opened) = (made.clone(), book.clone());
    let view = move |_| {
        let preferences = Preferences::in_folder(state.folder());
        let shell = Shell::new(state, preferences);
        shell.open(&opened);
        *keep.borrow_mut() = Some(shell.clone());
        view(shell)
    };
    let size = floem::window::WindowConfig::default().size((1440.0, 900.0));
    let mut app = Application::new_headless(AppConfig::default()).open_window(view, Some(size)).run_headless();
    let window = app.windows()[0];
    let shell = made.take().unwrap();
    let settle = |app: &mut floem::HeadlessApp, what: &str, done: &dyn Fn() -> bool| {
        for _ in 0..200 {
            app.settle().unwrap();
            app.advance_clock(Duration::from_millis(50));
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{what} did not arrive");
    };
    app.advance_clock(Duration::from_millis(100));
    settle(&mut app, "the list", &|| shell.tree.middle_of(&book.join("main.tex")).is_some());
    for (from, name) in [("a.txt", "a.txt"), ("b.txt", "b.txt"), ("Sources", "Sources/c.txt")] {
        let below = shell.tree.place().unwrap();
        app.drop_files(window, Point::new(below.center().x, below.y1 - 60.0), [out.join(from)]);
        settle(&mut app, name, &|| book.join(name).exists());
    }
}

#[test]
fn a_row_can_be_opened_by_what_reads_the_screen() {
    use floem::accessibility::{perform_action, tree_update};
    use floem::accesskit::{Action, ActionRequest, Role, TreeId};
    let mut desk = opened();
    let press = |desk: &mut Desk, name: &str| {
        let root = desk.test.window.root_id();
        let nodes = tree_update(root).nodes;
        let (row, node) = nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::TreeItem && node.label().is_some_and(|label| label.starts_with(name))
            })
            .unwrap_or_else(|| panic!("{name} is not read out"));
        assert!(node.supports_action(Action::Click), "{name}");
        let asked = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: *row, data: None };
        assert!(perform_action(root, asked));
        desk.test.settle();
    };
    press(&mut desk, "notes.md");
    desk.until("the file is open", |desk| desk.test.shell.front_path() == Some(desk.at("Book/notes.md")));
    let (open, folder) = (desk.test.shell.tree.open, desk.at("Book/open"));
    let was = open.with_untracked(|open| open.contains(&folder));
    press(&mut desk, "open");
    assert_ne!(open.with_untracked(|open| open.contains(&folder)), was, "the folder opens or closes once");
}
