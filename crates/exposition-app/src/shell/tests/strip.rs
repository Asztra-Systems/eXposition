//! The row of tabs: what stands in it and what it says, what its parts do, and what a tab in front or behind
//! others means for what it shows.

use std::collections::HashMap;

use floem::accessibility::tree_update;
use floem::accesskit::{Node, NodeId, Role};
use floem::kurbo::{Affine, Point, Rect, Size};
use floem::peniko::Brush;
use floem::style::Background;
use floem::ui_events::pointer::{
    PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerState, PointerType,
};

use super::citing::{refuse_notes, typed, with_note_open};
use super::projects::{Desk, desk, patiently};
use super::*;
use crate::file::SaveState;
use crate::over::Question;

pub(super) const CHAPTER: &str = "Book/open/proof.tex";

/// In the list of files, where no tab can go.
const ELSEWHERE: Point = Point::new(60.0, 600.0);

/// A button, or whatever else has a name to be read out, in the window.
pub(super) struct Named {
    pub(super) name: String,
    pub(super) place: Rect,
    pub(super) has_keyboard: bool,
}

impl Desk {
    /// Everything that is read out, in that order, with its place in the window.
    fn read_out(&self) -> Vec<(NodeId, Node, Rect)> {
        let tree = tree_update(self.test.window.root_id());
        let mut nodes = tree.nodes.into_iter().collect::<HashMap<NodeId, _>>();
        let root = tree.tree.unwrap().root;
        let (mut all, mut left) = (Vec::new(), vec![(root, Affine::IDENTITY)]);
        while let Some((id, parent)) = left.pop() {
            let node = nodes.remove(&id).unwrap();
            let own = node.transform().map_or(Affine::IDENTITY, |own| Affine::new(own.as_coeffs()));
            let here = if id == root { parent } else { parent * own };
            left.extend(node.children().iter().rev().map(|child| (*child, here)));
            if let Some(place) = node.bounds() {
                let place = here.transform_rect_bbox(Rect::new(place.x0, place.y0, place.x1, place.y1));
                all.push((id, node, place));
            }
        }
        all
    }

    /// Everything with a role to press on.
    pub(super) fn named(&self) -> Vec<Named> {
        let focus = tree_update(self.test.window.root_id()).focus;
        let named = |(id, node, place): (NodeId, Node, Rect)| {
            let name =
                node.label().filter(|_| matches!(node.role(), Role::Button | Role::Tab | Role::CheckBox))?.into();
            Some(Named { name, place, has_keyboard: id == focus })
        };
        self.read_out().into_iter().filter_map(named).collect()
    }

    /// Where a sentence with these words is.
    pub(super) fn said(&self, words: &str) -> Rect {
        self.sees(words).unwrap_or_else(|| panic!("nothing says: {words}"))
    }

    pub(super) fn sees(&self, words: &str) -> Option<Rect> {
        let is_it = |(_, node, _): &(NodeId, Node, Rect)| {
            node.value().or(node.label()).is_some_and(|said| said.contains(words))
        };
        self.read_out().into_iter().find(is_it).map(|(_, _, place)| place)
    }

    pub(super) fn place_of(&self, name: &str) -> Option<Rect> {
        self.named().into_iter().find(|one| one.name == name).map(|one| one.place)
    }

    /// The tabs in their order, with what is said of them.
    pub(super) fn strip(&self) -> Vec<Named> {
        let shell = &self.test.shell;
        let mut open: Vec<PathBuf> = shell.sources.list.get_untracked().iter().map(|one| one.file.path()).collect();
        open.extend(shell.lean.files.get_untracked().iter().map(|one| one.file.path()));
        open.extend(shell.references.get_untracked().iter().map(|one| one.path.clone()));
        let names: Vec<_> = open.iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        let row = theme::TITLE_BAR..theme::TITLE_BAR + theme::PANE_HEADER;
        let is_tab = |one: &Named| {
            row.contains(&one.place.center().y) && names.iter().any(|name| one.name.starts_with(name.as_str()))
        };
        self.named().into_iter().filter(is_tab).collect()
    }

    pub(super) fn names(&self) -> Vec<String> {
        // Without what is said of a file that is not saved.
        self.strip().into_iter().map(|tab| tab.name.split(',').next().unwrap().to_owned()).collect()
    }

    pub(super) fn tab(&self, name: &str) -> Point {
        let tab = self.strip().into_iter().find(|tab| tab.name.starts_with(name)).expect(name);
        Point::new(tab.place.x0 + 24.0, tab.place.center().y)
    }

    pub(super) fn click(&mut self, at: Point) {
        self.test.window.click(at.x, at.y);
        self.test.settle();
    }

    pub(super) fn click_with(&mut self, button: PointerButton, at: Point) {
        let state = PointerState { position: (at.x, at.y).into(), scale_factor: 1.0, ..PointerState::default() };
        let pointer = PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        };
        let press = PointerButtonEvent { button: Some(button), pointer, state };
        self.test.window.dispatch_event(Event::Pointer(PointerEvent::Down(press.clone())));
        self.test.window.dispatch_event(Event::Pointer(PointerEvent::Up(press)));
        self.test.settle();
    }

    /// Hold a tab, and have the pointer at this point.
    pub(super) fn hold(&mut self, name: &str, at: Point) {
        let from = self.tab(name);
        self.test.window.pointer_down(from.x, from.y);
        for step in 1..=4 {
            let to = from.lerp(at, f64::from(step) / 4.0);
            self.test.window.pointer_move(to.x, to.y);
        }
        self.test.settle();
        assert!(self.test.shell.panes.dock.held().is_some());
    }

    pub(super) fn drop(&mut self, at: Point) {
        self.test.window.pointer_up(at.x, at.y);
        self.test.settle();
    }

    /// Pull a tab to the place before another one.
    pub(super) fn pull_before(&mut self, name: &str, other: &str) {
        let other = self.tab(other);
        let place = Point::new(other.x - 20.0, other.y);
        self.hold(name, place);
        self.drop(place);
    }

    /// What is said of what the pointer rests on.
    fn tip(&mut self, at: Point) -> Vec<String> {
        self.test.window.pointer_move(at.x, at.y);
        self.test.settle();
        self.test.settle();
        let tree = tree_update(self.test.window.root_id());
        let text = |node: &floem::accesskit::Node| node.value().or(node.label()).map(str::to_owned);
        let said = tree.nodes.iter().filter_map(|(_, node)| text(node)).collect();
        self.test.window.pointer_move(700.0, 500.0);
        self.test.settle();
        said
    }

    /// The colour of the dot in a tab, if it has one that is seen.
    fn dot(&self, name: &str) -> Option<Color> {
        let tab = self.strip().into_iter().find(|tab| tab.name.starts_with(name)).expect(name).place;
        let (mut left, mut dots) = (vec![self.test.window.root_id()], Vec::new());
        while let Some(view) = left.pop() {
            let place = view.visual_rect();
            if place.size() == Size::new(8.0, 8.0) && tab.contains(place.center()) {
                dots.push(self.test.window.computed_style(view).get(Background));
            }
            left.extend(view.children());
        }
        match dots.as_slice() {
            [Some(Brush::Solid(colour))] => Some(*colour).filter(|colour| colour.components[3] > 0.0),
            _ => None,
        }
    }

    pub(super) fn text_of(&self, path: &str) -> String {
        self.test.shell.sources.text_of(&self.at(path)).unwrap()
    }
}

/// A paper, a chapter, a Lean file and a PDF, opened in another order than they stand in.
pub(super) fn mixed() -> Desk {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.make(&[("Book/One.lean", "-- One.\n")]);
    fs::write(book.join("nash.pdf"), super::citing::old()).unwrap();
    for path in ["main.tex", "nash.pdf", "One.lean", "open/proof.tex"] {
        desk.open(&book.join(path));
    }
    // Without the pages there is room for all of the tabs.
    desk.test.control("m");
    desk
}

#[test]
fn tabs_stand_by_what_they_are_and_then_as_they_were_opened() {
    let mut desk = mixed();
    assert_eq!(desk.names(), ["main.tex", "proof.tex", "One.lean", "nash.pdf"]);
    desk.open(&desk.at("Book/notes.md"));
    fs::write(desk.at("Book/tao.pdf"), super::citing::old()).unwrap();
    desk.open(&desk.at("Book/tao.pdf"));
    assert_eq!(desk.names(), ["main.tex", "proof.tex", "notes.md", "One.lean", "nash.pdf", "tao.pdf"]);
    // Files of one name say which folder they are in, for as long as there are two.
    desk.open(&desk.at("Book/closed/proof.tex"));
    let names = desk.names();
    assert_eq!([&names[1], &names[3]], ["proof.tex", "proof.tex"]);
    let shown = desk.tip(desk.tab("notes.md"));
    assert!(shown.contains(&"open".into()) && shown.contains(&"closed".into()), "{shown:?}");
    desk.click(desk.place_of("Close proof.tex, open").unwrap().center());
    // Another main document comes first.
    fs::write(desk.at("Book/talk.tex"), PAPER).unwrap();
    desk.test.shell.set_main(&desk.at("Book/talk.tex"));
    desk.test.settle();
    assert_eq!(desk.names()[0], "talk.tex");
    assert_eq!(desk.names()[1], "main.tex");
    assert_eq!(desk.front(), Some(desk.at("Book/closed/proof.tex")), "what is in front stays there");
}

#[test]
fn the_main_document_cannot_be_closed_whichever_that_is() {
    let mut desk = mixed();
    let closable = |desk: &Desk| -> Vec<String> {
        desk.named().iter().filter_map(|one| Some(one.name.strip_prefix("Close ")?.to_owned())).collect()
    };
    assert_eq!(closable(&desk), ["proof.tex", "One.lean", "nash.pdf"]);
    desk.click_with(PointerButton::Auxiliary, desk.tab("main.tex"));
    assert_eq!(desk.names().len(), 4);
    desk.test.shell.set_main(&desk.at(CHAPTER));
    desk.test.settle();
    assert_eq!(desk.names()[0], "proof.tex");
    assert_eq!(closable(&desk), ["main.tex", "One.lean", "nash.pdf"]);
}

#[test]
fn what_comes_to_the_front_is_of_the_same_kind_or_else_the_main_document() {
    let mut desk = mixed();
    desk.open(&desk.at("Book/notes.md"));
    // Neither Lean nor the PDF, although they stand right behind it.
    desk.click(desk.place_of("Close notes.md").unwrap().center());
    assert_eq!(desk.front(), Some(desk.at(CHAPTER)));
    desk.test.type_in("Here ");
    assert_eq!(desk.text_of(CHAPTER), "Here An open proof.\n");
    desk.click(desk.place_of("Close proof.tex").unwrap().center());
    assert_eq!(desk.front(), Some(desk.at("Book/main.tex")));
    // One that is behind goes without a change, and what is in front has the keyboard.
    desk.click(desk.place_of("Close One.lean").unwrap().center());
    assert_eq!(desk.front(), Some(desk.at("Book/main.tex")));
    desk.test.type_in("Also ");
    assert_eq!(desk.text_of("Book/main.tex")[..5], *"Also ");
    assert_eq!(desk.names(), ["main.tex", "nash.pdf"]);
}

#[test]
fn a_tab_that_is_chosen_gets_the_keyboard() {
    let mut desk = mixed();
    desk.click(desk.tab("main.tex"));
    desk.test.type_in("% ");
    assert!(desk.text_of("Book/main.tex").starts_with("% \\documentclass"));
    desk.click(desk.tab("One.lean"));
    desk.test.type_in("- ");
    let lean = desk.test.shell.lean.files.get_untracked()[0].file.clone();
    assert_eq!(lean.text(), "- -- One.\n");
    // The keyboard gets to the tabs on the way on from the files, and Enter chooses one.
    desk.test.focus(Region::Files);
    let is_there = |desk: &Desk| desk.strip().iter().any(|tab| tab.name == "proof.tex" && tab.has_keyboard);
    for _ in 0..60 {
        if is_there(&desk) {
            break;
        }
        desk.test.window.key_press(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::empty());
        desk.test.window.settle().unwrap();
    }
    assert!(is_there(&desk));
    desk.test.press(NamedKey::Enter);
    assert_eq!(desk.front(), Some(desk.at(CHAPTER)));
    desk.test.type_in("Now ");
    assert_eq!(desk.text_of(CHAPTER), "Now An open proof.\n");
}

#[test]
fn a_right_press_on_a_tab_only_brings_up_its_menu() {
    let mut desk = mixed();
    desk.test.type_in("One ");
    desk.click_with(PointerButton::Secondary, desk.tab("main.tex"));
    assert!(desk.test.shell.frame.popup.with_untracked(Option::is_some));
    desk.test.press(NamedKey::Escape);
    assert_eq!(desk.front(), Some(desk.at(CHAPTER)));
    assert!(desk.test.shell.frame.popup.with_untracked(Option::is_none));
    desk.test.type_in("two ");
    assert_eq!(desk.text_of(CHAPTER), "One two An open proof.\n");
}

#[test]
fn the_middle_button_closes_a_tab_unless_it_is_the_main_document() {
    let mut desk = mixed();
    desk.click_with(PointerButton::Auxiliary, desk.tab("nash.pdf"));
    assert_eq!(desk.names(), ["main.tex", "proof.tex", "One.lean"]);
    desk.test.type_in("On ");
    assert_eq!(desk.text_of(CHAPTER), "On An open proof.\n");
    desk.click_with(PointerButton::Auxiliary, desk.tab("main.tex"));
    assert_eq!((desk.names().len(), desk.front()), (3, Some(desk.at(CHAPTER))));
    desk.test.type_in("and on ");
    assert_eq!(desk.text_of(CHAPTER), "On and on An open proof.\n");
}

#[test]
fn a_tab_can_be_moved_along_the_row_and_is_there_again_next_time() {
    let mut desk = mixed();
    desk.open(&desk.at("Book/notes.md"));
    desk.pull_before("notes.md", "proof.tex");
    assert_eq!(desk.names(), ["main.tex", "notes.md", "proof.tex", "One.lean", "nash.pdf"]);
    desk.test.type_in("My ");
    assert_eq!(desk.text_of("Book/notes.md"), "My A note.\n");
    desk.test.settle();
    let kept = desk.test.shell.projects.find(&desk.at("Book")).unwrap();
    assert_eq!(
        kept.tabs.iter().map(|tab| tab.path.as_str()).collect::<Vec<_>>(),
        ["main.tex", "notes.md", "open/proof.tex"]
    );
    // A drop that brings up a paper keeps the way back to the text, as a click does.
    let end = desk.tab("nash.pdf") + (60.0, 0.0);
    desk.hold("nash.pdf", end);
    desk.drop(end);
    assert_eq!(desk.front(), Some(desk.at("Book/nash.pdf")));
    desk.click(desk.place_of("Return to writing (Ctrl+F12)").expect("a way back").center());
    desk.test.type_in("own ");
    assert_eq!(desk.text_of("Book/notes.md"), "My own A note.\n");
    let mut desk = desk.again();
    desk.open(&desk.at("Book"));
    desk.test.control("m");
    assert_eq!(desk.names(), ["main.tex", "notes.md", "proof.tex", "nash.pdf"]);
    assert_eq!(desk.front(), Some(desk.at("Book/notes.md")));
}

#[test]
fn a_file_that_is_renamed_keeps_the_place_its_tab_was_pulled_to() {
    let mut desk = mixed();
    desk.pull_before("nash.pdf", "proof.tex");
    desk.pull_before("One.lean", "main.tex");
    assert_eq!(desk.names(), ["One.lean", "main.tex", "nash.pdf", "proof.tex"]);
    let (book, shell) = (desk.at("Book"), desk.test.shell.clone());
    shell.relocate(&book.join("nash.pdf"), &book, "equilibria.pdf");
    desk.test.settle();
    assert_eq!(desk.names(), ["One.lean", "main.tex", "equilibria.pdf", "proof.tex"]);
    assert_eq!(desk.front(), Some(book.join("One.lean")));
    shell.relocate(&book.join("One.lean"), &book.join("open"), "Two.lean");
    desk.test.settle();
    assert_eq!(desk.names(), ["Two.lean", "main.tex", "equilibria.pdf", "proof.tex"]);
    assert_eq!(desk.front(), Some(book.join("open/Two.lean")));
}

#[test]
fn escape_lets_go_of_a_tab_and_does_nothing_else() {
    let mut desk = mixed();
    desk.test.control("f");
    desk.test.type_in("o");
    let (before, bar) = (desk.names(), desk.place_of("Match case, off"));
    let place = Point::new(desk.tab("main.tex").x - 20.0, desk.tab("main.tex").y);
    desk.hold("nash.pdf", place);
    // Nor does any other key do something meanwhile.
    desk.test.control(",");
    desk.test.window.type_text("lost");
    desk.test.press(NamedKey::Escape);
    desk.drop(place);
    assert_eq!((desk.names(), desk.front()), (before, Some(desk.at(CHAPTER))));
    assert!(bar.is_some() && desk.place_of("Match case, off") == bar);
    assert!(!desk.test.shell.panes.settings.get_untracked());
    // Who was looking for something goes on with that, and what was found is not written over.
    desk.test.type_in("pen");
    let chapter = desk.test.shell.sources.find(&desk.at(CHAPTER)).unwrap();
    assert_eq!((chapter.selected(), desk.text_of(CHAPTER).as_str()), (3..7, "An open proof.\n"));
}

#[test]
fn a_press_on_a_tab_that_comes_to_nothing_leaves_the_keyboard_where_it_was() {
    let mut desk = mixed();
    desk.test.control("j");
    desk.test.type_in("Dear ");
    desk.hold("One.lean", ELSEWHERE);
    desk.drop(ELSEWHERE);
    desk.test.type_in("all, ");
    desk.hold("One.lean", ELSEWHERE);
    desk.test.press(NamedKey::Escape);
    desk.drop(ELSEWHERE);
    desk.test.type_in("this ");
    // On a cross, and gone from there before it was let go of.
    let cross = desk.place_of("Close nash.pdf").unwrap().center();
    desk.test.window.pointer_down(cross.x, cross.y);
    desk.test.window.pointer_move(ELSEWHERE.x, ELSEWHERE.y);
    desk.drop(ELSEWHERE);
    desk.test.type_in("is ");
    // The main document does not close.
    desk.click_with(PointerButton::Auxiliary, desk.tab("main.tex"));
    desk.test.type_in("it");
    assert_eq!(desk.test.draft(), "Dear all, this is it");
    assert_eq!((desk.names().len(), desk.front()), (4, Some(desk.at(CHAPTER))));
    assert_eq!(desk.text_of(CHAPTER), "An open proof.\n");
}

#[test]
fn a_paper_that_stays_open_for_its_note_gives_the_note_the_keyboard() {
    let (mut desk, _, _) = with_note_open();
    let _db = refuse_notes(&desk);
    desk.test.type_in("Not ");
    let close = |desk: &mut Desk| {
        desk.click(desk.place_of("Close nash.pdf").unwrap().center());
        assert_eq!(desk.trouble(), "A note on nash.pdf is not saved, so it stays open.");
    };
    close(&mut desk);
    desk.test.type_in("lost, ");
    desk.click_with(PointerButton::Auxiliary, desk.tab("nash.pdf"));
    desk.test.type_in("nor ");
    desk.hold("nash.pdf", ELSEWHERE);
    desk.test.press(NamedKey::Escape);
    desk.drop(ELSEWHERE);
    desk.test.type_in("this, ");
    // Also when somebody was in the text meanwhile.
    desk.click(desk.tab("main.tex"));
    let before = desk.text_of("Book/main.tex");
    close(&mut desk);
    assert_eq!(desk.front(), Some(desk.at("nash.pdf")));
    desk.test.type_in("nor that.");
    assert!(typed(&desk).contains("Not lost, nor this, nor that."), "{}", typed(&desk));
    assert_eq!(desk.text_of("Book/main.tex"), before);
}

#[test]
fn a_question_that_comes_up_while_a_tab_is_held_keeps_the_keyboard() {
    let mut desk = mixed();
    let texts = |desk: &Desk| {
        let lean = desk.test.shell.lean.files.get_untracked()[0].file.text();
        (desk.text_of(CHAPTER), lean)
    };
    let mut hold = |is_dropped: bool| {
        let end = desk.tab("nash.pdf") + (60.0, 0.0);
        desk.hold("One.lean", end);
        // As from an export that is ready.
        desk.test.shell.ask(Question::new("Exported", "All of it is in one file.", "Good"));
        desk.test.settle();
        if !is_dropped {
            desk.test.press(NamedKey::Escape);
        }
        desk.drop(end);
        assert!(desk.test.shell.panes.dock.held().is_none());
        let before = texts(&desk);
        desk.test.type_in("behind");
        assert!(desk.test.shell.over.with_untracked(Option::is_some));
        assert_eq!(texts(&desk), before);
        desk.test.press(NamedKey::Escape);
        assert!(desk.test.shell.over.with_untracked(Option::is_none));
        desk.test.type_in("- ");
        texts(&desk)
    };
    assert_eq!(hold(false), ("- An open proof.\n".into(), "-- One.\n".into()));
    // What was dropped is in front, and is written in once there is an answer.
    assert_eq!(hold(true), ("- An open proof.\n".into(), "- -- One.\n".into()));
}

#[test]
fn a_tab_tells_the_whole_path() {
    let mut desk = mixed();
    for (tab, path) in [("main.tex", "Book/main.tex"), ("One.lean", "Book/One.lean"), ("nash.pdf", "Book/nash.pdf")] {
        let path = desk.at("Book").join(path.trim_start_matches("Book/")).display().to_string().replace('/', "\\");
        let said = desk.tip(desk.tab(tab));
        assert!(said.contains(&path), "{tab}: {said:?}");
    }
}

#[test]
fn a_dot_tells_of_what_is_not_on_disk() {
    let mut desk = mixed();
    assert_eq!(desk.dot("proof.tex"), None);
    desk.test.window.type_text("New ");
    desk.test.window.settle().unwrap();
    assert_eq!(desk.dot("proof.tex"), Some(theme::subtle()));
    desk.until("it is saved", |desk| desk.dot("proof.tex").is_none());
    // A folder has its place, so it cannot be written.
    let path = desk.at(CHAPTER);
    patiently(|| fs::rename(&path, path.with_extension("aside")));
    fs::create_dir(&path).unwrap();
    desk.test.type_in("Lost ");
    let file = desk.test.shell.sources.find(&path).unwrap().file.clone();
    desk.until("it cannot be saved", |_| {
        !matches!(file.save_state.get_untracked(), SaveState::Saved | SaveState::Unsaved)
    });
    assert_eq!(desk.dot("proof.tex"), Some(theme::danger().text));
    // And so it cannot be closed.
    desk.click(desk.place_of("Close proof.tex").unwrap().center());
    assert!(desk.trouble().contains("could not be saved"), "{}", desk.trouble());
    assert_eq!((desk.names().len(), desk.front()), (4, Some(path)));
    desk.test.type_in("either ");
    assert_eq!(desk.text_of(CHAPTER), "New Lost either An open proof.\n");
}

#[test]
fn the_tab_in_front_is_in_view_however_many_there_are() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    let names: Vec<String> = (0..14).map(|at| format!("chapter-{at:02}.tex")).collect();
    for name in &names {
        fs::write(book.join(name), "A chapter.\n").unwrap();
        desk.open(&book.join(name));
    }
    let files = Effect::untrack(|| desk.test.shell.columns());
    let row = theme::GAP + files.files..theme::GAP + files.files + files.work + theme::GAP;
    let is_seen = |desk: &Desk, name: &str| {
        let tab = desk.strip().into_iter().find(|tab| tab.name == name).unwrap().place;
        row.contains(&tab.x0) && row.contains(&tab.x1)
    };
    assert!(is_seen(&desk, &names[13]) && !is_seen(&desk, &names[0]));
    desk.open(&book.join(&names[0]));
    assert!(is_seen(&desk, &names[0]) && !is_seen(&desk, &names[13]));
    // The wheel turns the row, and a narrower window keeps the one in front in it.
    let at = desk.tab(&names[1]);
    desk.test.window.scroll_lines(at.x, at.y, 0.0, -9.0);
    desk.test.settle();
    assert!(!is_seen(&desk, &names[0]));
    desk.open(&book.join(&names[7]));
    assert!(is_seen(&desk, &names[7]));
}

#[test]
fn a_paper_draws_nothing_while_it_cannot_be_seen() {
    let mut desk = mixed();
    let reader = desk.test.shell.references.get_untracked()[0].reader.clone();
    let is_drawn = |desk: &mut Desk| {
        desk.test.settle();
        reader.visible.get_untracked()
    };
    assert!(!is_drawn(&mut desk), "it is behind a chapter");
    desk.click(desk.tab("nash.pdf"));
    assert!(is_drawn(&mut desk));
    desk.test.control(",");
    assert!(!is_drawn(&mut desk), "Settings lie over it");
    desk.test.press(NamedKey::Escape);
    assert!(is_drawn(&mut desk));
    desk.test.control("e");
    assert!(!is_drawn(&mut desk), "Lemma has its place");
    desk.test.control("e");
    assert!(is_drawn(&mut desk));
    desk.click(desk.tab("main.tex"));
    assert!(!is_drawn(&mut desk));
}

#[test]
fn a_text_stays_where_it_was_scrolled_to_whatever_covers_it() {
    let mut desk = mixed();
    let long = "A line of a long chapter.\n".repeat(900);
    desk.make(&[("Book/long.tex", &long)]);
    desk.open(&desk.at("Book/long.tex"));
    let source = desk.test.shell.sources.find(&desk.at("Book/long.tex")).unwrap();
    for _ in 0..12 {
        desk.test.window.scroll_lines(500.0, 400.0, 0.0, -9.0);
        desk.test.settle();
    }
    let before = source.first_in_view();
    assert!(before.0 > long.len() / 8, "{before:?}");
    for (cover, uncover) in [(",", ","), ("e", "e")] {
        desk.test.control(cover);
        desk.test.control(uncover);
        assert_eq!(source.first_in_view(), before, "after Ctrl+{cover}");
    }
    desk.click(desk.tab("main.tex"));
    desk.click(desk.tab("long.tex"));
    assert_eq!(source.first_in_view(), before);
}

#[test]
fn a_click_on_a_paper_remembers_where_something_was_written() {
    let mut desk = mixed();
    let at = desk.text_of(CHAPTER).find("proof").unwrap();
    desk.test.shell.sources.find(&desk.at(CHAPTER)).unwrap().select(at..at);
    desk.click(desk.tab("nash.pdf"));
    desk.click(desk.tab("nash.pdf"));
    let back = desk.place_of("Return to writing (Ctrl+F12)").expect("a way back").center();
    desk.click(back);
    assert_eq!(desk.front(), Some(desk.at(CHAPTER)));
    desk.test.type_in("short ");
    assert_eq!(desk.text_of(CHAPTER), "An open short proof.\n");
}

#[test]
fn the_find_bar_is_there_for_a_source_and_for_nothing_else() {
    let mut desk = mixed();
    desk.test.control("f");
    desk.test.type_in("proof");
    let is_there = |desk: &Desk| desk.place_of("Match case, off").is_some();
    assert!(is_there(&desk));
    desk.test.press(NamedKey::Escape);
    assert!(!is_there(&desk));
    desk.test.type_in("!");
    assert_eq!(desk.text_of(CHAPTER), "An open !.\n", "what was found is selected and has the keyboard");
    desk.test.control("f");
    for (tab, has_bar) in [("One.lean", false), ("main.tex", true), ("nash.pdf", false), ("proof.tex", true)] {
        desk.click(desk.tab(tab));
        assert_eq!(is_there(&desk), has_bar, "{tab}");
    }
    desk.test.control("f");
    "proof".chars().for_each(|_| desk.test.press(NamedKey::Backspace));
    desk.test.type_in("open");
    desk.test.press(NamedKey::Escape);
    desk.test.type_in("shut");
    assert_eq!(desk.text_of(CHAPTER), "An shut !.\n");
}

#[test]
fn a_paper_has_its_controls_above_its_pages_and_out_of_the_row_of_tabs() {
    let mut desk = mixed();
    let reader = desk.test.shell.references.get_untracked()[0].reader.clone();
    desk.until("it is read", |_| reader.shown.with_untracked(Option::is_some));
    let zoom = |desk: &Desk| desk.place_of("Zoom and layout");
    assert_eq!(zoom(&desk), None);
    desk.click(desk.tab("nash.pdf"));
    let work = desk.test.shell.panes.dock.work.get_untracked().unwrap().visual_rect();
    let place = zoom(&desk).unwrap();
    let below = work.y0 + theme::PANE_HEADER..work.y0 + 2.0 * theme::PANE_HEADER;
    assert!(below.contains(&place.y0) && below.contains(&place.y1) && work.x1 - place.x1 < 200.0, "{place} in {work}");
    // They act on this paper, and hand the keyboard back to its pages.
    desk.click(desk.place_of("Find (Ctrl+F)").unwrap().center());
    desk.test.type_in("equilibrium");
    assert!(desk.text_of(CHAPTER).starts_with("An open") && zoom(&desk) == Some(place));
    desk.click(desk.tab("One.lean"));
    assert_eq!(zoom(&desk), None);
}

#[test]
fn settings_lie_over_the_tabs_with_a_name_and_a_way_out() {
    let mut desk = mixed();
    desk.test.control(",");
    assert!(desk.strip().is_empty());
    desk.click(desk.place_of("Close Settings").unwrap().center());
    assert_eq!((desk.names().len(), desk.place_of("Close Settings")), (4, None));
    desk.test.type_in("Then ");
    assert_eq!(desk.text_of(CHAPTER), "Then An open proof.\n");
}

#[test]
fn a_press_beside_the_list_of_an_empty_project_leaves_the_keyboard_there() {
    let mut desk = desk();
    desk.make(&[("Notes/one.md", "One.\n"), ("Notes/two.md", "Two.\n")]);
    desk.open(&desk.at("Notes"));
    let has_list = |desk: &Desk| desk.test.shell.region() == Some(Region::Files);
    desk.test.focus(Region::Files);
    assert!(has_list(&desk) && desk.front().is_none());
    desk.click(desk.place_of("Choose the main document…").unwrap().center());
    desk.test.press(NamedKey::Escape);
    assert!(has_list(&desk));
    // Nor is there anything else to go to with F6.
    desk.test.press(NamedKey::F6);
    assert!(has_list(&desk));
}
