//! A key that is still held when what it chose has given the keyboard to a text. Its repeats are not for that text.

use exposition_workspace::language::session::Place;
use exposition_workspace::lean::positions::{Position, Span};
use floem::ui_events::keyboard::KeyState;
use xvc_core::Side;

use super::projects::{Desk, desk};
use super::strip::CHAPTER;
use super::*;
use crate::explorer::Naming;
use crate::file::SaveState;
use crate::palette::Purpose;

const MAIN: &str = "Book/main.tex";
const OTHER: &str = "Book/closed/proof.tex";
const NOTES: &str = "Book/notes.md";
const FILES: [&str; 4] = [MAIN, CHAPTER, OTHER, NOTES];
const BOTH: Modifiers = Modifiers::CONTROL.union(Modifiers::SHIFT);

impl Desk {
    /// One message of the keyboard, without time for what follows from it.
    fn send(&mut self, key: NamedKey, code: Code, state: KeyState, repeat: bool) {
        let pressed = KeyboardEvent { key: Key::Named(key), code, state, repeat, ..KeyboardEvent::default() };
        self.test.window.dispatch_event(Event::Key(pressed.into()));
    }

    /// Hold a key as a keyboard does. The first repeats come before the next frame, the others after it.
    fn hold_down(&mut self, key: NamedKey, code: Code) {
        self.send(key, code, KeyState::Down, false);
        self.go_on_holding(key, code);
    }

    fn go_on_holding(&mut self, key: NamedKey, code: Code) {
        for count in 0..11 {
            self.send(key, code, KeyState::Down, true);
            if count > 2 {
                self.test.settle();
            }
        }
    }

    fn let_go(&mut self, key: NamedKey, code: Code) {
        self.send(key, code, KeyState::Up, false);
        self.test.settle();
    }

    fn with_both(&mut self, key: &str) {
        self.test.window.key_press(Key::Character(key.into()), Code::Unidentified, BOTH);
        self.test.settle();
    }

    /// Have the list of files find one.
    fn look_for(&mut self, name: &str) {
        self.test.control("p");
        self.until("the folders are read", |desk| desk.found() > 0);
        self.test.type_in(name);
        assert_eq!(self.found(), 1, "{name}");
    }

    /// Some lists come once the sources were read.
    fn lists(&mut self) {
        self.until("there is a list", |desk| desk.test.shell.over.with_untracked(Option::is_some));
        self.test.settle();
    }

    fn found(&self) -> usize {
        match self.test.shell.over.get_untracked() {
            Some(Over::Palette(palette)) => palette.found().0,
            _ => 0,
        }
    }

    fn files(&self) -> Vec<Rc<OpenFile>> {
        let sources = self.test.shell.sources.list.get_untracked().into_iter().map(|one| one.file.clone());
        let lean = self.test.shell.lean.files.get_untracked().into_iter().map(|one| one.file.clone());
        sources.chain(lean).collect()
    }

    /// The text of each file that is open, with how often it was changed.
    fn all(&self) -> Vec<(String, String, u64)> {
        let name = |file: &OpenFile| self.test.shell.sources.name(&file.path());
        self.files().iter().map(|file| (name(file), file.text(), file.revision.get_untracked())).collect()
    }

    fn changes(&self) -> u64 {
        self.files().iter().map(|file| file.revision.get_untracked()).sum()
    }

    fn is_saved(&self) -> bool {
        self.files().iter().all(|file| file.save_state.get_untracked() == SaveState::Saved)
    }

    fn on_disk(&self) -> Vec<String> {
        FILES.map(|path| self.read(path).unwrap()).into()
    }

    fn save_all(&mut self) {
        self.until("everything is saved", |desk| desk.is_saved());
    }

    /// Take back all that can be, in the text that has the keyboard.
    fn undo_all(&mut self) {
        for _ in 0..20 {
            self.test.control("z");
        }
    }
}

/// The main document, and a chapter in front that has the keyboard.
fn book() -> Desk {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&desk.at(CHAPTER));
    desk
}

const ENTERS: [Code; 2] = [Code::Enter, Code::NumpadEnter];

#[test]
fn an_enter_that_is_still_held_after_it_chose_a_file_writes_into_none() {
    // One that is not open, one that is open behind the other, and the one that had the keyboard before.
    for (name, path) in [("closed", OTHER), ("main", MAIN), ("open/proof", CHAPTER)] {
        // What an ordinary press comes to.
        let went = |code: Code, is_held: bool| {
            let mut desk = book();
            desk.test.type_in("Kept. ");
            desk.look_for(name);
            if is_held {
                desk.hold_down(NamedKey::Enter, code)
            } else {
                desk.test.press(NamedKey::Enter)
            }
            assert!(desk.test.shell.over.with_untracked(Option::is_none));
            assert_eq!(desk.front(), Some(desk.at(path)));
            let opened = desk.all();
            desk.let_go(NamedKey::Enter, code);
            desk.save_all();
            // A press of its own counts at once, and so do its repeats.
            let before = desk.all();
            desk.hold_down(NamedKey::Enter, code);
            desk.let_go(NamedKey::Enter, code);
            let written = desk.all();
            let count = |all: &[(String, String, u64)]| {
                all.iter().map(|(_, text, ..)| text.matches('\n').count()).sum::<usize>()
            };
            assert_eq!(count(&written), count(&before) + 12, "{name}: what is held in the text goes on");
            // Nothing else can be taken back but that, and what was typed before.
            desk.undo_all();
            let undone = desk.all();
            desk.save_all();
            let saved = desk.on_disk();
            let mut desk = desk.again();
            desk.open(&desk.at(path));
            let text = desk.test.shell.sources.find(&desk.at(path)).unwrap().file.text();
            (opened, before, undone, saved, text)
        };
        let ordinary = went(Code::Enter, false);
        assert!(ordinary.0.iter().any(|(_, text, ..)| text.starts_with("Kept. ")));
        for code in ENTERS {
            assert_eq!(went(code, true), ordinary, "{name} with {code:?}");
        }
    }
}

#[test]
fn a_held_enter_writes_into_neither_of_two_texts_beside_each_other() {
    for (name, path) in [("main", MAIN), ("open/proof", CHAPTER), ("closed", OTHER)] {
        let mut desk = book();
        desk.test.control("m");
        desk.split("proof.tex", "proof.tex", Side::Right);
        assert_eq!(desk.groups(), ["[main.tex]", "[proof.tex]"]);
        desk.press_in("proof.tex");
        let before = desk.on_disk();
        desk.look_for(name);
        desk.hold_down(NamedKey::Enter, Code::Enter);
        assert_eq!(desk.front(), Some(desk.at(path)));
        assert_eq!(desk.changes(), 0, "{name}: {:?}", desk.all());
        desk.let_go(NamedKey::Enter, Code::Enter);
        desk.undo_all();
        assert_eq!(desk.on_disk(), before);
        // What is typed goes to the one that was chosen.
        desk.test.type_in("Here. ");
        assert!(desk.text_of(path).contains("Here. "));
    }
}

/// A list acts on the keys before the keyboard gets to it.
#[test]
fn an_enter_that_comes_before_the_list_has_the_keyboard_is_for_the_list() {
    let mut desk = book();
    desk.look_for("open/proof");
    desk.test.shell.sources.find(&desk.at(CHAPTER)).unwrap().focus();
    desk.test.settle();
    desk.hold_down(NamedKey::Enter, Code::Enter);
    assert!(desk.test.shell.over.with_untracked(Option::is_none));
    assert_eq!(desk.text_of(CHAPTER), "An open proof.\n");
}

/// The window hears nothing of a key that comes up while another one is in front.
#[test]
fn an_enter_counts_again_although_nothing_was_heard_of_its_release() {
    let mut desk = book();
    desk.look_for("closed");
    desk.hold_down(NamedKey::Enter, Code::Enter);
    desk.test.window.dispatch_event(Event::Window(floem::event::WindowEvent::FocusLost));
    desk.test.settle();
    desk.test.window.dispatch_event(Event::Window(floem::event::WindowEvent::FocusGained));
    desk.test.settle();
    // It may even be held still.
    desk.go_on_holding(NamedKey::Enter, Code::Enter);
    assert_eq!(desk.text_of(OTHER), "A closed proof.\n");
    desk.hold_down(NamedKey::Enter, Code::Enter);
    assert_eq!(desk.text_of(OTHER), format!("{}A closed proof.\n", "\n".repeat(12)));
}

#[test]
fn a_held_escape_puts_away_the_list_and_nothing_below_it() {
    let mut desk = book();
    desk.test.control("f");
    desk.test.type_in("proof");
    let source = desk.test.shell.sources.find(&desk.at(CHAPTER)).unwrap();
    desk.test.focus(Region::Tabs);
    let is_searching = |desk: &Desk| desk.test.shell.finder.is_open.get_untracked();
    assert!(is_searching(&desk) && source.has_keyboard(desk.test.shell.keyboard.view.get()));
    desk.look_for("closed");
    desk.hold_down(NamedKey::Escape, Code::Escape);
    assert!(desk.test.shell.over.with_untracked(Option::is_none));
    assert!(is_searching(&desk), "that is for a press of its own");
    desk.let_go(NamedKey::Escape, Code::Escape);
    assert_eq!((desk.front(), desk.tabs().len()), (Some(desk.at(CHAPTER)), 2), "nothing was opened");
    desk.hold_down(NamedKey::Enter, Code::Enter);
    desk.let_go(NamedKey::Enter, Code::Enter);
    assert_eq!(desk.changes(), 12);
    desk.test.press(NamedKey::Escape);
    assert!(!is_searching(&desk));
}

#[test]
fn an_arrow_that_is_held_goes_on_through_a_list() {
    let mut desk = book();
    desk.test.control("p");
    desk.until("the folders are read", |desk| desk.found() == FILES.len());
    let chosen = |desk: &Desk| match desk.test.shell.over.get_untracked() {
        Some(Over::Palette(palette)) => palette.found().1,
        _ => panic!("the list is gone"),
    };
    desk.hold_down(NamedKey::ArrowDown, Code::ArrowDown);
    desk.let_go(NamedKey::ArrowDown, Code::ArrowDown);
    assert_eq!(chosen(&desk), 12 % FILES.len());
    desk.send(NamedKey::ArrowDown, Code::ArrowDown, KeyState::Down, false);
    desk.send(NamedKey::ArrowDown, Code::ArrowDown, KeyState::Down, true);
    assert_eq!(chosen(&desk), 14 % FILES.len());
}

/// Everything else that Enter chooses something in, and that gives the keyboard to a text then.
#[test]
fn a_held_enter_goes_no_further_than_the_list_that_it_chose_in() {
    let ways: [Way; 6] = [
        ("line", |desk| {
            desk.test.control("g");
            desk.test.type_in("2");
        }),
        ("search", |desk| {
            desk.with_both("F");
            desk.test.type_in("closed proof");
            desk.until("it is found", |desk| match desk.test.shell.over.get_untracked() {
                Some(Over::Places(places)) => !places.told().is_empty(),
                _ => false,
            });
        }),
        ("main document", |desk| {
            desk.test.shell.find_file(Purpose::Main);
            desk.until("the folders are read", |desk| desk.found() > 0);
        }),
        ("file of Lean", |desk| desk.look_for("one.lean")),
        ("list of files", |desk| {
            desk.test.focus(Region::Files);
            desk.test.shell.tree.cursor.set(Some(desk.at(NOTES)));
        }),
        ("name of a new file", |desk| {
            desk.test.shell.tree.name(Naming::NewFile(desk.at("Book")));
            desk.test.settle();
            desk.test.type_in("new.tex");
        }),
    ];
    for (name, go) in ways {
        for code in ENTERS {
            let mut desk = book();
            desk.make(&[("Book/One.lean", "-- One.\n")]);
            stays_with_the_list(&mut desk, name, go, code);
        }
    }
}

/// The list of files has the keyboard after that, with the file that was moved.
#[test]
fn a_held_enter_that_moves_a_file_does_not_open_it() {
    for code in ENTERS {
        let mut desk = book();
        desk.test.shell.find_file(Purpose::MoveTo([desk.at(NOTES)].into()));
        desk.until("the folders are read", |desk| desk.found() > 0);
        desk.test.type_in("open");
        desk.hold_down(NamedKey::Enter, code);
        rest(&mut desk, 30, |desk| desk.send(NamedKey::Enter, code, KeyState::Down, true));
        assert_eq!(desk.read("Book/open/notes.md").unwrap(), "A note.\n");
        assert_eq!(desk.tabs(), ["main.tex", "open/proof.tex"]);
        assert_eq!(desk.changes(), 0);
        desk.let_go(NamedKey::Enter, code);
        desk.test.press(NamedKey::Enter);
        assert_eq!(desk.front(), Some(desk.at("Book/open/notes.md")));
    }
}

/// These need to know what is in the sources. For LaTeX that takes TexLab, and for Typst nothing.
#[test]
fn a_held_enter_goes_no_further_than_a_list_of_what_is_in_the_sources() {
    let ways: [Way; 3] = [
        ("statements", |desk| {
            desk.test.control("t");
            desk.lists();
            desk.test.type_in("Zorn");
        }),
        ("outline", |desk| {
            desk.with_both("O");
            desk.lists();
        }),
        ("references", |desk| {
            // Where they are, Tinymist says.
            let (shell, path) = (desk.test.shell.clone(), desk.at("Book/one.typ"));
            let place = |line: u32| {
                let at = |character: u32| Position { line, character };
                Place { file: path.clone(), span: Span { start: at(0), end: at(2) } }
            };
            let places = vec![place(0), place(1)];
            let names = shell.names_for(&path).clone();
            names.map(move |map| shell.list_uses("zorn", places, &map, &path));
            desk.lists();
        }),
    ];
    for (name, go) in ways {
        for code in ENTERS {
            let mut desk = desk();
            let one = "== Zorn <zorn>\nAs in @zorn.\n";
            desk.make(&[("Book/main.typ", "= A paper\n#include \"one.typ\"\n"), ("Book/one.typ", one)]);
            desk.open(&desk.at("Book"));
            desk.open(&desk.at("Book/one.typ"));
            stays_with_the_list(&mut desk, name, go, code);
        }
    }
}

type Way = (&'static str, fn(&mut Desk));

/// Have Enter choose something there and hold it, until a text has the keyboard and for a while after that.
fn stays_with_the_list(desk: &mut Desk, name: &str, go: fn(&mut Desk), code: Code) {
    go(desk);
    rest(desk, 10, |_| ());
    let from = desk.test.shell.keyboard.view.get();
    let is_in_text = desk.test.shell.source_with_keyboard().is_some_and(|source| source.has_keyboard(from));
    assert!(!is_in_text, "{name}: the list has the keyboard");
    desk.hold_down(NamedKey::Enter, code);
    // Some of them look into a file first.
    desk.until(name, |desk| {
        let shell = &desk.test.shell;
        !shell.is_covered() && shell.is_in_tabs() && has_caret() && shell.keyboard.view.get() != from
    });
    rest(desk, 30, |desk| desk.send(NamedKey::Enter, code, KeyState::Down, true));
    assert!(desk.changes() == 0 && desk.is_saved(), "{name} with {code:?}: {:?}", desk.all());
    desk.let_go(NamedKey::Enter, code);
    desk.undo_all();
    assert_eq!(desk.changes(), 0, "{name}: there is nothing to take back");
    // One of its own counts at once.
    desk.hold_down(NamedKey::Enter, code);
    assert_eq!(desk.changes(), 12, "{name}");
}

fn rest(desk: &mut Desk, turns: usize, each: impl Fn(&mut Desk)) {
    for _ in 0..turns {
        std::thread::sleep(Duration::from_millis(10));
        each(desk);
        desk.test.settle();
    }
}

#[test]
fn a_held_enter_cites_a_paper_once_and_writes_nothing_after_it() {
    for code in ENTERS {
        let mut desk = desk();
        let refs = "@article{nash50,\n  author = {Nash, John},\n  title = {Equilibrium points},\n  year = {1950}\n}\n";
        let main = "\\documentclass{article}\n\\begin{document}\nSee .\n\\bibliography{refs}\n\\end{document}\n";
        desk.make(&[(MAIN, main), ("Book/refs.bib", refs)]);
        desk.open(&desk.at("Book"));
        let source = desk.test.session().source.clone();
        let at = main.find(".\n").unwrap();
        source.select(at..at);
        desk.test.focus(Region::Tabs);
        desk.with_both("C");
        desk.until("the bibliographies are read", |desk| match desk.test.shell.over.get_untracked() {
            Some(Over::Cite(list)) => list.is_read(),
            _ => false,
        });
        desk.test.type_in("nash");
        desk.hold_down(NamedKey::Enter, code);
        // The bibliographies are read once more before it is written.
        desk.until("it is cited", |desk| desk.test.text() != main);
        rest(&mut desk, 30, |desk| desk.send(NamedKey::Enter, code, KeyState::Down, true));
        assert_eq!(desk.test.text(), main.replace("See .", "See \\cite{nash50}."));
        desk.let_go(NamedKey::Enter, code);
        // One undo takes it back, and there is nothing else.
        desk.test.control("z");
        assert_eq!(desk.test.text(), main);
    }
}

/// A list that lies in the text leaves it the keyboard all the time.
#[test]
fn a_key_that_took_a_name_from_a_list_in_the_text_writes_nothing_else() {
    for (key, code) in
        [(NamedKey::Enter, Code::Enter), (NamedKey::Enter, Code::NumpadEnter), (NamedKey::Tab, Code::Tab)]
    {
        let mut desk = desk();
        desk.make(&[("Book/main.typ", "= A paper\n== Zorn <zorn>\n")]);
        desk.open(&desk.at("Book"));
        desk.open(&desk.at("Book/main.typ"));
        let source = desk.test.session().source.clone();
        source.select(0..0);
        desk.test.focus(Region::Tabs);
        for letter in ["@", "z", "o"] {
            desk.test.type_in(letter);
        }
        desk.until("the name is offered", |_| !source.writing.offered().is_empty());
        // What is offered at first is what was known. The rest comes a moment later, and nothing is chosen of that yet.
        rest(&mut desk, 10, |_| ());
        desk.test.press(NamedKey::ArrowDown);
        desk.hold_down(key, code);
        assert!(source.file.text().starts_with("@zorn= A paper\n"), "{key:?}: {:?}", source.file.text());
        desk.let_go(key, code);
        // One of its own counts at once.
        if key == NamedKey::Enter {
            desk.hold_down(key, code);
            assert!(source.file.text().starts_with(&format!("@zorn{}= A", "\n".repeat(12))));
        }
    }
}

/// Enter is a new line there as long as nothing was gone to, and goes on being one.
#[test]
fn an_enter_that_only_closes_the_list_in_the_text_goes_on() {
    let mut desk = desk();
    desk.make(&[("Book/main.typ", "= A paper\n== Zorn <zorn>\n")]);
    desk.open(&desk.at("Book"));
    desk.open(&desk.at("Book/main.typ"));
    let source = desk.test.session().source.clone();
    source.select(0..0);
    desk.test.focus(Region::Tabs);
    for letter in ["@", "z", "o"] {
        desk.test.type_in(letter);
    }
    desk.until("the name is offered", |_| !source.writing.offered().is_empty());
    desk.hold_down(NamedKey::Enter, Code::Enter);
    assert!(source.file.text().starts_with(&format!("@zo{}= A", "\n".repeat(12))), "{:?}", source.file.text());
}

#[test]
fn a_held_enter_takes_a_name_that_lean_gave_and_writes_nothing_else() {
    for code in ENTERS {
        let mut desk = book();
        desk.make(&[("Book/One.lean", "Nat.ad\n")]);
        desk.open(&desk.at("Book/One.lean"));
        let lean = desk.test.shell.lean.files.get_untracked()[0].clone();
        desk.test.focus(Region::Tabs);
        lean.view.put_caret(6);
        desk.test.settle();
        lean.view.offer_names(&["Nat.add_comm", "Nat.add_assoc"]);
        desk.test.settle();
        desk.hold_down(NamedKey::Enter, code);
        assert_eq!(lean.file.text(), "Nat.add_comm\n");
        desk.let_go(NamedKey::Enter, code);
        desk.hold_down(NamedKey::Enter, code);
        assert_eq!(lean.file.text(), format!("Nat.add_comm{}", "\n".repeat(13)));
    }
}

#[test]
fn a_held_tab_finishes_an_abbreviation_of_lean_and_writes_nothing_else() {
    let mut desk = book();
    desk.make(&[("Book/One.lean", "\n")]);
    desk.open(&desk.at("Book/One.lean"));
    let lean = desk.test.shell.lean.files.get_untracked()[0].clone();
    desk.test.focus(Region::Tabs);
    lean.view.put_caret(0);
    for letter in ["\\", "a"] {
        desk.test.type_in(letter);
    }
    desk.hold_down(NamedKey::Tab, Code::Tab);
    assert_eq!(lean.file.text(), "α\n");
}

/// While text is composed, Windows gives the Enter that ends it another name, and its repeats the usual one.
#[test]
fn an_enter_that_ended_what_was_composed_writes_nothing_else() {
    let mut desk = book();
    desk.hold_down(NamedKey::Enter, Code::Enter);
    assert_eq!(desk.changes(), 12);
    desk.send(NamedKey::Process, Code::Enter, KeyState::Down, false);
    desk.go_on_holding(NamedKey::Enter, Code::Enter);
    assert_eq!(desk.changes(), 12);
}

/// It may have chosen something there, as in a window of Windows that opens a file, or have ended what was composed.
#[test]
fn an_enter_that_went_down_in_another_window_is_for_nothing_here() {
    let mut desk = book();
    desk.go_on_holding(NamedKey::Enter, Code::Enter);
    assert_eq!(desk.changes(), 0, "nothing was heard of its press");
    // One of its own first, so that this text is known to have had one.
    desk.test.window.key_press(Key::Named(NamedKey::Enter), Code::Enter, Modifiers::empty());
    desk.test.settle();
    assert_eq!(desk.changes(), 1);
    desk.test.window.dispatch_event(Event::Window(floem::event::WindowEvent::FocusLost));
    desk.test.settle();
    desk.test.window.dispatch_event(Event::Window(floem::event::WindowEvent::FocusGained));
    desk.test.settle();
    desk.go_on_holding(NamedKey::Enter, Code::Enter);
    assert_eq!(desk.changes(), 1);
    desk.let_go(NamedKey::Enter, Code::Enter);
    desk.hold_down(NamedKey::Enter, Code::Enter);
    assert_eq!(desk.changes(), 13);
}

#[test]
fn a_held_escape_closes_the_list_in_the_text_and_not_the_search_as_well() {
    let mut desk = desk();
    desk.make(&[("Book/main.typ", "= A paper\n== Zorn <zorn>\n")]);
    desk.open(&desk.at("Book"));
    desk.open(&desk.at("Book/main.typ"));
    let source = desk.test.session().source.clone();
    desk.test.focus(Region::Tabs);
    desk.test.control("f");
    source.select(0..0);
    desk.test.focus(Region::Tabs);
    for letter in ["@", "z", "o"] {
        desk.test.type_in(letter);
    }
    desk.until("the name is offered", |_| !source.writing.offered().is_empty());
    desk.hold_down(NamedKey::Escape, Code::Escape);
    assert!(source.writing.offered().is_empty() && desk.test.shell.finder.is_open.get_untracked());
    desk.let_go(NamedKey::Escape, Code::Escape);
    desk.test.press(NamedKey::Escape);
    assert!(!desk.test.shell.finder.is_open.get_untracked());
}
