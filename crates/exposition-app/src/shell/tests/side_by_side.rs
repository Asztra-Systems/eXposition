//! Several documents beside each other: which one a key, a click or another part of the window is about, and what
//! has to stay where it is.

use exposition_workspace::language::session::Place;
use exposition_workspace::lean::positions::{Position, Span};
use floem::kurbo::{Point, Rect, Shape as _, Vec2};
use floem::ui_events::pointer::PointerButton;
use floem::views::editor::text::Document as _;
use xvc_core::Side;

use super::citing::{old, refuse_notes, with_note_open};
use super::projects::{Desk, desk, patiently};
use super::strip::{CHAPTER, Named, mixed};
use super::*;
use crate::file::SaveState;
use crate::layout::Placement;
use crate::reader::Reader;
use floem::paint::PaintEntry;

impl Desk {
    fn number(&self, name: &str) -> u64 {
        let tabs = self.test.shell.panes.dock.layout.with_untracked(xvc_core::Layout::tabs);
        let is_it = |tab: &u64| self.name_of(*tab) == name;
        tabs.into_iter().find(is_it).unwrap_or_else(|| panic!("{name} is not open"))
    }

    fn name_of(&self, tab: u64) -> String {
        let path = Effect::untrack(|| self.test.shell.panes.document(tab).unwrap().follow_path());
        path.file_name().unwrap().to_string_lossy().into_owned()
    }

    /// The tabs of each group in their order, with the one in front in brackets.
    pub(super) fn groups(&self) -> Vec<String> {
        let groups: Vec<_> =
            self.test.shell.panes.dock.layout.with_untracked(|layout| {
                layout.groups().into_iter().map(|one| (one.tabs.clone(), one.front)).collect()
            });
        let named = |(tabs, front): (Vec<u64>, Option<u64>)| {
            let said =
                |tab: u64| if Some(tab) == front { format!("[{}]", self.name_of(tab)) } else { self.name_of(tab) };
            tabs.into_iter().map(said).collect::<Vec<_>>().join(" ")
        };
        groups.into_iter().map(named).collect()
    }

    /// Where the group of a tab is in the window.
    pub(super) fn pane(&self, name: &str) -> Rect {
        let (dock, tab) = (self.test.shell.panes.dock, self.number(name));
        let key = dock.layout.with_untracked(|layout| layout.group_of(tab).unwrap().key);
        let origin = dock.work.get_untracked().unwrap().visual_rect().origin().to_vec2();
        dock.places.with_untracked(|places| places.group(key)).unwrap() + origin
    }

    /// Pull a tab so far to one side of what this one shows that it gets a group of its own there.
    pub(super) fn split(&mut self, name: &str, beside: &str, side: Side) {
        let pane = self.pane(beside);
        let (width, height) = (pane.width() * 0.4, pane.height() * 0.4);
        let by = match side {
            Side::Left => Vec2::new(-width, 0.0),
            Side::Right => Vec2::new(width, 0.0),
            Side::Above => Vec2::new(0.0, -height),
            Side::Below => Vec2::new(0.0, height),
        };
        self.hold(name, pane.center() + by);
        self.drop(pane.center() + by);
    }

    /// Bring a border from here to there.
    fn pull(&mut self, from: Point, to: Point) {
        self.test.window.pointer_down(from.x, from.y);
        self.test.window.pointer_move(to.x, to.y);
        self.drop(to);
    }

    fn resize(&mut self, width: f64, height: f64) {
        self.test.window.set_size(width, height);
        self.test.settle();
    }

    fn has_list(&self) -> bool {
        Effect::untrack(|| self.test.shell.shows(Region::Files))
    }

    /// Whether a document has the least room that it needs.
    fn has_room(&self, name: &str) -> bool {
        let pane = self.pane(name);
        pane.width() >= 240.0 && pane.height() >= 120.0
    }

    /// Press on what a document shows.
    pub(super) fn press_in(&mut self, name: &str) {
        self.click(self.pane(name).center());
    }

    fn key(&mut self, key: NamedKey, modifiers: Modifiers) {
        self.test.window.key_press(Key::Named(key), Code::Unidentified, modifiers);
        self.test.settle();
    }

    /// What is worked with.
    pub(super) fn used(&self) -> String {
        self.name_of(self.test.shell.panes.dock.current.get_untracked().unwrap())
    }

    /// Choose something of the menu of a tab.
    fn choose_of(&mut self, name: &str, row: &str) {
        self.click_with(PointerButton::Secondary, self.tab(name));
        // The window has a button to close it too, which comes before the menu.
        let row =
            self.named().into_iter().rfind(|one| one.name == row).unwrap_or_else(|| panic!("no {row} for {name}"));
        self.click(row.place.center());
    }

    /// The note that is open on this paper.
    fn note(&self, name: &str) -> String {
        let card = self.reader(name).marks().unwrap().card.get_untracked();
        card.map(|card| String::from(&card.text.text())).unwrap_or_default()
    }

    pub(super) fn reader(&self, name: &str) -> Rc<Reader> {
        let papers = self.test.shell.references.get_untracked();
        papers.iter().find(|one| one.name == name).unwrap().reader.clone()
    }

    pub(super) fn drawn(&self) -> Vec<String> {
        let papers = self.test.shell.references.get_untracked();
        let is_drawn = |one: &&Rc<Reference>| one.reader.visible.get_untracked();
        papers.iter().filter(is_drawn).map(|one| one.name.clone()).collect()
    }

    fn is_searching(&self) -> bool {
        self.place_of("Match case, off").is_some()
    }

    /// Close a tab with its cross.
    fn close_tab(&mut self, name: &str) {
        self.click(self.place_of(&format!("Close {name}")).unwrap().center());
    }

    /// Have something in the book deleted, and do something while its file waits to go.
    fn delete(&mut self, name: &str, meanwhile: impl FnOnce(&mut Self)) {
        let shell = self.test.shell.clone();
        let timeline = shell.state.tracked().unwrap();
        self.until("the project was gone through", |_| timeline.is_complete().unwrap());
        let held = timeline.arrange();
        self.begin_to_delete(name);
        meanwhile(self);
        drop(held);
        self.until("it is over", |_| !shell.is_deleting.get());
        self.test.settle();
    }

    /// Have what another program wrote to a file on the disk noticed.
    fn come_back_to(&mut self, path: &str, is_noticed: impl Fn(&SaveState) -> bool) {
        let file = self.test.shell.sources.find(&self.at(path)).unwrap().file.clone();
        self.test.shell.look_again();
        self.until("it is noticed", |_| file.save_state.with_untracked(&is_noticed));
        self.test.settle();
    }

    /// Have another program end the lines of a file otherwise. It is read anew then, as another document.
    fn end_lines_otherwise(&mut self, path: &str) {
        let (at, shell) = (self.at(path), self.test.shell.clone());
        let file = shell.sources.find(&at).unwrap().file.clone();
        self.until("it is saved", |_| file.save_state.get_untracked() == SaveState::Saved);
        let text = fs::read_to_string(&at).unwrap();
        let other = if text.contains('\r') { text.replace("\r\n", "\n") } else { text.replace('\n', "\r\n") };
        patiently(|| fs::write(&at, &other));
        shell.look_again();
        self.until("it is read anew", |_| shell.sources.find(&at).unwrap().file.number != file.number);
        self.test.settle();
    }
}

/// A chapter with Lean behind it, and a paper beside them.
pub(super) fn beside() -> Desk {
    let mut desk = mixed();
    desk.split("nash.pdf", "proof.tex", Side::Right);
    assert_eq!(desk.groups(), ["main.tex [proof.tex] One.lean", "[nash.pdf]"]);
    assert_eq!(desk.used(), "nash.pdf");
    desk
}

#[test]
fn what_is_typed_goes_into_the_document_that_was_pressed_on() {
    let mut desk = beside();
    assert_eq!(desk.drawn(), ["nash.pdf"]);
    desk.press_in("proof.tex");
    assert_eq!((desk.used().as_str(), desk.drawn()), ("proof.tex", vec!["nash.pdf".into()]));
    desk.test.type_in("More.");
    assert!(desk.text_of(CHAPTER).contains("More."));
    // The paper takes no letters, and none of them goes to the text beside it.
    let before = desk.text_of(CHAPTER);
    desk.press_in("nash.pdf");
    assert_eq!(desk.used(), "nash.pdf");
    desk.test.type_in("lost");
    assert_eq!((desk.text_of(CHAPTER), desk.text_of("Book/main.tex").contains("lost")), (before, false));
    // Two texts beside each other.
    desk.split("main.tex", "proof.tex", Side::Left);
    assert_eq!(desk.groups(), ["[main.tex]", "[proof.tex] One.lean", "[nash.pdf]"]);
    desk.press_in("proof.tex");
    desk.test.control("a");
    desk.test.type_in("Chapter.");
    desk.press_in("main.tex");
    desk.test.control("a");
    desk.test.type_in("Main.");
    assert_eq!((desk.text_of(CHAPTER), desk.text_of("Book/main.tex")), ("Chapter.".into(), "Main.".into()));
    desk.test.control("z");
    assert_ne!(desk.text_of("Book/main.tex"), "Main.");
    assert_eq!(desk.text_of(CHAPTER), "Chapter.");
}

#[test]
fn keys_go_to_the_next_tab_and_to_the_document_beside() {
    let mut desk = beside();
    let (control, back) = (Modifiers::CONTROL, Modifiers::CONTROL.union(Modifiers::SHIFT));
    let across = Modifiers::CONTROL.union(Modifiers::ALT);
    // There is nothing further on this side.
    desk.key(NamedKey::ArrowRight, across);
    assert_eq!(desk.used(), "nash.pdf");
    desk.key(NamedKey::ArrowLeft, across);
    assert_eq!(desk.used(), "proof.tex");
    desk.test.type_in("Here ");
    assert_eq!(desk.text_of(CHAPTER), "Here An open proof.\n");
    desk.key(NamedKey::Tab, control);
    assert_eq!(desk.used(), "One.lean");
    desk.key(NamedKey::Tab, control);
    assert_eq!(desk.used(), "main.tex");
    desk.key(NamedKey::Tab, back);
    desk.key(NamedKey::Tab, back);
    desk.test.type_in("again ");
    assert_eq!(desk.text_of(CHAPTER), "Here again An open proof.\n");
    // Settings lie over all of them, and give way to what is asked for.
    desk.test.control(",");
    desk.key(NamedKey::Tab, control);
    assert_eq!((desk.used().as_str(), desk.test.shell.panes.settings.get_untracked()), ("One.lean", false));
    desk.key(NamedKey::ArrowRight, across);
    // F6 comes to the group that is in use and marks it.
    desk.key(NamedKey::F6, Modifiers::SHIFT);
    assert_eq!(desk.test.shell.region(), Some(Region::Files));
    desk.test.press(NamedKey::F6);
    let shell = desk.test.shell.clone();
    assert!(Effect::untrack(|| shell.region() == Some(Region::Tabs) && shell.keyboard.is_marked_at(Region::Tabs)));
    assert_eq!(desk.used(), "nash.pdf");
}

#[test]
fn the_menu_of_a_tab_moves_and_splits_and_gives_the_keyboard_back() {
    let mut desk = mixed();
    desk.choose_of("nash.pdf", "Split to the right");
    assert_eq!(desk.groups(), ["main.tex [proof.tex] One.lean", "[nash.pdf]"]);
    assert_eq!(desk.used(), "nash.pdf");
    desk.choose_of("One.lean", "Move to the tabs on the right");
    assert_eq!(desk.groups(), ["main.tex [proof.tex]", "nash.pdf [One.lean]"]);
    desk.test.type_in("- ");
    assert_eq!(desk.test.shell.lean.files.get_untracked()[0].file.text(), "- -- One.\n");
    desk.choose_of("One.lean", "One place to the left");
    assert_eq!(desk.groups(), ["main.tex [proof.tex]", "[One.lean] nash.pdf"]);
    // The main document stays open.
    desk.click_with(PointerButton::Secondary, desk.tab("main.tex"));
    let closes = |desk: &Desk| desk.named().iter().filter(|one| one.name == "Close").count();
    assert!(closes(&desk) == 1 && desk.place_of("Split to the left").is_some());
    desk.test.press(NamedKey::Escape);
    // What was looked for goes on after a menu that came to nothing.
    desk.press_in("proof.tex");
    desk.test.control("f");
    desk.test.type_in("o");
    desk.click_with(PointerButton::Secondary, desk.tab("nash.pdf"));
    assert_eq!(closes(&desk), 2);
    desk.test.press(NamedKey::Escape);
    desk.test.type_in("pen");
    let chapter = desk.test.shell.sources.find(&desk.at(CHAPTER)).unwrap();
    assert_eq!((chapter.selected(), desk.text_of(CHAPTER).as_str()), (3..7, "An open proof.\n"));
    desk.choose_of("nash.pdf", "Close");
    assert_eq!(desk.groups(), ["main.tex [proof.tex]", "[One.lean]"]);
    // All of them are in one row again.
    desk.test.shell.reset_layout();
    desk.test.settle();
    assert_eq!(desk.groups(), ["main.tex [proof.tex] One.lean"]);
}

#[test]
fn a_divider_gives_the_keyboard_back_to_what_had_it() {
    let mut desk = beside();
    let pull = |desk: &mut Desk| {
        let (left, right) = (desk.pane("proof.tex"), desk.pane("nash.pdf"));
        // The one between them, and the one before the list of files.
        for x in [(left.x1 + right.x0) / 2.0, left.x0 - theme::GAP / 2.0] {
            let (from, to) = (Point::new(x, left.center().y), Point::new(x + 30.0, left.center().y));
            desk.test.window.pointer_down(from.x, from.y);
            desk.test.window.pointer_move(to.x, to.y);
            desk.drop(to);
        }
        assert!(desk.pane("proof.tex").x0 > left.x0 && desk.pane("nash.pdf").x0 > right.x0);
    };
    desk.press_in("proof.tex");
    desk.test.control("a");
    desk.test.type_in("One");
    pull(&mut desk);
    desk.test.type_in(" two");
    assert_eq!(desk.text_of(CHAPTER), "One two");
    // A field for words to look for is not the text.
    desk.test.control("f");
    desk.test.type_in("t");
    pull(&mut desk);
    desk.test.type_in("wo");
    assert_eq!(desk.text_of(CHAPTER), "One two");
    let chapter = desk.test.shell.sources.find(&desk.at(CHAPTER)).unwrap();
    assert_eq!(chapter.selected(), 4..7);
    // Nor is what is written to Lemma.
    desk.test.control("j");
    desk.test.type_in("Dear ");
    pull(&mut desk);
    desk.test.type_in("all");
    assert_eq!((desk.test.draft().as_str(), desk.text_of(CHAPTER).as_str()), ("Dear all", "One two"));
}

#[test]
fn a_note_that_is_being_written_goes_along_with_its_paper() {
    let (mut desk, ..) = with_note_open();
    let before = desk.note("nash.pdf");
    desk.test.type_in("Half ");
    let half = desk.note("nash.pdf");
    let caret = half.find("Half ").unwrap() + 5;
    desk.split("nash.pdf", "nash.pdf", Side::Right);
    assert_eq!(desk.groups(), ["[main.tex]", "[nash.pdf]"]);
    desk.test.type_in("a word");
    let whole = format!("{}a word{}", &half[..caret], &half[caret..]);
    assert_eq!(desk.note("nash.pdf"), whole);
    // Below the text, and back into its row by the menu.
    desk.choose_of("nash.pdf", "Move to the tabs on the left");
    desk.split("nash.pdf", "nash.pdf", Side::Below);
    desk.test.type_in(", and");
    assert_eq!(desk.note("nash.pdf"), whole.replace("a word", "a word, and"));
    for _ in 0..4 {
        desk.test.control("z");
    }
    assert_eq!(desk.note("nash.pdf"), before);
    // A click on the text beside leaves the note open, as it was.
    desk.press_in("main.tex");
    desk.test.type_in("Text.");
    assert!(desk.text_of("Book/main.tex").contains("Text."));
    assert_eq!(desk.note("nash.pdf"), before);
}

#[test]
fn what_was_typed_last_in_a_note_is_undone_by_itself() {
    let (mut desk, ..) = with_note_open();
    let before = desk.note("nash.pdf");
    desk.test.type_in(" One.");
    // Time goes by.
    desk.test.settle();
    desk.test.settle();
    desk.test.type_in(" Two.");
    assert_eq!(desk.note("nash.pdf"), format!("{before} One. Two."));
    desk.test.control("z");
    assert_eq!(desk.note("nash.pdf"), format!("{before} One."));
    // The same for another place in it.
    desk.test.press(NamedKey::Home);
    desk.test.type_in("So ");
    desk.test.control("z");
    assert_eq!(desk.note("nash.pdf"), format!("{before} One."));
    desk.test.control("z");
    assert_eq!(desk.note("nash.pdf"), before);
    desk.test.control("y");
    assert_eq!(desk.note("nash.pdf"), format!("{before} One."));
}

#[test]
fn a_note_can_be_read_and_written_in_the_lowest_group() {
    let (mut desk, ..) = with_note_open();
    desk.split("nash.pdf", "main.tex", Side::Below);
    let gap = |desk: &Desk| {
        let (above, below) = (desk.pane("main.tex"), desk.pane("nash.pdf"));
        Point::new(above.center().x, (above.y1 + below.y0) / 2.0)
    };
    desk.pull(gap(&desk), Point::new(500.0, 890.0));
    let pane = desk.pane("nash.pdf");
    assert_eq!(pane.height(), 120.0);
    // Below the tabs, with a line or two to read, and nothing of it over anything else.
    let within = Rect { y0: pane.y0 + theme::PANE_HEADER, ..pane };
    let note = desk.said("Note");
    assert!(within.union(note) == within && note.height() >= 40.0, "{note} in {within}");
    desk.click(note.center());
    desk.test.type_in("Typed here.");
    assert!(desk.note("nash.pdf").contains("Typed here."), "{}", desk.note("nash.pdf"));
    // That it is not saved is said there too.
    let db = refuse_notes(&desk);
    desk.test.type_in(" And there.");
    desk.test.settle();
    for place in [desk.said("Not saved."), desk.said("Note"), desk.place_of("Try again").unwrap()] {
        assert!(within.union(place) == within && place.height() >= 14.0, "{place} in {within}");
    }
    let (said, note) = (desk.said("Not saved."), desk.said("Note"));
    assert!(note.y1 <= said.y0, "{note} over {said}");
    db.execute_batch("DROP TRIGGER refuse").unwrap();
    desk.click(desk.place_of("Try again").unwrap().center());
    assert_eq!(desk.place_of("Try again"), None);
    // With more room all of it is there again.
    let is_whole = |desk: &Desk| desk.place_of("Remove this highlight").is_some();
    assert!(!is_whole(&desk));
    desk.pull(gap(&desk), Point::new(500.0, 500.0));
    assert!(is_whole(&desk) && desk.note("nash.pdf").contains("And there."));
    desk.pull(gap(&desk), Point::new(500.0, 890.0));
    desk.click(desk.said("Note").center());
    desk.test.press(NamedKey::Escape);
    assert_eq!(desk.note("nash.pdf"), "", "it is put away");
}

#[test]
fn no_document_gets_less_room_than_it_needs_while_the_window_has_it() {
    let mut desk = beside();
    let shell = desk.test.shell.clone();
    let columns = |desk: &Desk| Effect::untrack(|| desk.test.shell.columns());
    desk.test.control("m");
    // The border of the pages, and then that of the list.
    let work = desk.pane("proof.tex").union(desk.pane("nash.pdf"));
    desk.pull(Point::new(work.x1 + theme::GAP / 2.0, 400.0), Point::new(300.0, 400.0));
    assert!(desk.has_room("proof.tex") && desk.has_room("nash.pdf"), "{:?}", columns(&desk));
    let work = desk.pane("proof.tex").union(desk.pane("nash.pdf"));
    assert_eq!(work.width(), 2.0 * 240.0 + theme::GAP);
    desk.pull(Point::new(work.x0 - theme::GAP / 2.0, 400.0), Point::new(900.0, 400.0));
    assert!(desk.has_room("proof.tex") && desk.has_room("nash.pdf"), "{:?}", columns(&desk));
    // In a narrow window the list goes first, and then the pages get narrower.
    let (before, chosen) = (columns(&desk), shell.panes.layout.get_untracked());
    desk.resize(980.0, 620.0);
    assert!(desk.has_room("proof.tex") && desk.has_room("nash.pdf"), "{:?}", columns(&desk));
    assert!(!desk.has_list() && columns(&desk).pages >= 360.0);
    // Its key says why, and the next region is another one.
    desk.test.control("b");
    assert!(desk.trouble().contains("no room for the list of files"), "{}", desk.trouble());
    desk.press_in("proof.tex");
    desk.key(NamedKey::F6, Modifiers::SHIFT);
    assert_eq!(desk.test.shell.region(), Some(Region::Pages));
    // Three of them share what there is.
    desk.resize(1440.0, 900.0);
    assert_eq!((columns(&desk), shell.panes.layout.get_untracked()), (before, chosen));
    desk.test.control("m");
    desk.split("One.lean", "proof.tex", Side::Left);
    desk.test.control("m");
    desk.resize(980.0, 620.0);
    let widths = ["One.lean", "proof.tex", "nash.pdf"].map(|name| desk.pane(name).width());
    assert!(widths.iter().all(|width| (190.0..240.0).contains(width)), "{widths:?}");
    assert_eq!(columns(&desk).pages, 360.0);
}

#[test]
fn a_list_that_has_no_room_gets_nothing_that_is_typed() {
    let mut desk = beside();
    desk.test.control("m");
    desk.press_in("proof.tex");
    desk.test.focus(Region::Files);
    // A window that is minimized has room for nothing, and takes nothing away.
    desk.resize(0.0, 0.0);
    desk.resize(1440.0, 900.0);
    assert_eq!(desk.test.shell.region(), Some(Region::Files));
    desk.resize(980.0, 620.0);
    assert_eq!(desk.test.shell.region(), Some(Region::Tabs));
    desk.test.type_in("Typed. ");
    assert!(desk.text_of(CHAPTER).contains("Typed. "), "{}", desk.text_of(CHAPTER));
    desk.test.shell.new_file();
    desk.test.settle();
    assert!(desk.test.shell.tree.naming.with_untracked(Option::is_none), "nobody would see the name");
}

#[test]
fn a_press_on_a_tab_does_not_move_the_keyboard_to_the_tabs() {
    let mut desk = beside();
    desk.test.focus(Region::Files);
    let before = desk.test.shell.keyboard.view.get();
    assert!(before.is_some());
    // The menu of a tab. What is asked for later goes by where the keyboard is said to be.
    desk.click_with(PointerButton::Secondary, desk.tab("nash.pdf"));
    assert!(desk.test.shell.is_covered());
    assert_eq!(desk.test.shell.region(), Some(Region::Files));
    desk.test.press(NamedKey::Escape);
    assert_eq!((desk.test.shell.keyboard.view.get(), desk.test.shell.region()), (before, Some(Region::Files)));
}

#[test]
fn what_lies_over_the_window_keeps_the_keyboard_when_the_list_goes() {
    let mut desk = beside();
    desk.test.control("m");
    desk.press_in("proof.tex");
    let before = desk.text_of(CHAPTER);
    let ways: [fn(&mut Desk); 4] = [
        |desk| {
            desk.test.shell.tree.cursor.set(Some(desk.at("Book/notes.md")));
            desk.test.press(NamedKey::Delete);
            assert!(desk.place_of("Cancel").is_some());
        },
        |desk| desk.test.control("p"),
        |desk| desk.click_with(PointerButton::Secondary, Point::new(60.0, 600.0)),
        |desk| desk.click_with(PointerButton::Secondary, desk.tab("nash.pdf")),
    ];
    for (way, bring_up) in ways.into_iter().enumerate() {
        desk.resize(1440.0, 900.0);
        desk.test.focus(Region::Files);
        bring_up(&mut desk);
        desk.resize(980.0, 620.0);
        assert!(!desk.has_list() && desk.test.shell.is_covered(), "{way}");
        desk.test.type_in("note");
        assert_eq!(desk.text_of(CHAPTER), before, "{way}: typed below what is asked");
        // What had it before is not seen any more, so the text gets it.
        desk.test.press(NamedKey::Escape);
        assert!(!desk.test.shell.is_covered(), "{way}");
        desk.test.type_in("Typed. ");
        assert_ne!(desk.text_of(CHAPTER), before, "{way}: typed for nothing");
        desk.test.control("z");
        assert_eq!(desk.text_of(CHAPTER), before, "{way}");
    }
    // Something that ends in the list does so in the text.
    desk.resize(1440.0, 900.0);
    desk.test.focus(Region::Files);
    desk.test.shell.begin_move(&[desk.at("Book/notes.md")]);
    desk.test.settle();
    desk.resize(980.0, 620.0);
    desk.test.type_in("closed");
    desk.test.press(NamedKey::Enter);
    assert!(desk.read("Book/closed/notes.md").is_some(), "{}", desk.trouble());
    desk.test.type_in("Typed. ");
    assert_ne!(desk.text_of(CHAPTER), before);
}

#[test]
fn a_list_that_was_put_away_stays_away_when_its_key_finds_no_room() {
    let mut desk = beside();
    desk.test.control("m");
    desk.test.control("b");
    desk.resize(980.0, 620.0);
    for _ in 0..2 {
        desk.test.control("b");
        assert!(desk.trouble().contains("no room for the list of files"), "{}", desk.trouble());
    }
    desk.resize(1440.0, 900.0);
    assert!(!desk.has_list(), "it was put away");
    desk.test.control("b");
    assert!(desk.has_list());
}

#[test]
fn documents_keep_the_height_that_they_need_below_what_is_said_of_the_main_document() {
    let mut desk = mixed();
    desk.split("nash.pdf", "proof.tex", Side::Below);
    let book = desk.at("Book");
    let mut desk = desk.again();
    patiently(|| fs::remove_file(book.join("main.tex")));
    desk.open(&book);
    desk.open(&book.join("One.lean"));
    assert_eq!(desk.groups(), ["proof.tex [One.lean]", "[nash.pdf]"]);
    desk.said("The main document, main.tex, is no longer here.");
    desk.resize(1440.0, 620.0);
    desk.test.shell.panes.layout.update(|layout| layout.info_placement = Some(Placement::Below));
    desk.test.settle();
    let border = desk.pane("nash.pdf").y1 + theme::GAP / 2.0;
    desk.pull(Point::new(700.0, border), Point::new(700.0, 100.0));
    assert!(desk.has_room("One.lean") && desk.has_room("nash.pdf"), "{}", desk.pane("nash.pdf"));
}

#[test]
fn lemma_leaves_documents_above_each_other_the_height_that_they_need() {
    let mut desk = mixed();
    desk.split("nash.pdf", "proof.tex", Side::Below);
    desk.test.control("j");
    let border = desk.pane("nash.pdf").y1 + theme::GAP / 2.0;
    desk.pull(Point::new(700.0, border), Point::new(700.0, 100.0));
    assert!(desk.has_room("proof.tex") && desk.has_room("nash.pdf"), "{}", desk.pane("nash.pdf"));
    // InfoView is between them.
    desk.click(desk.tab("One.lean"));
    assert!(Effect::untrack(|| desk.test.shell.info_shows()));
    assert!(desk.has_room("One.lean") && desk.has_room("nash.pdf"), "{}", desk.pane("nash.pdf"));
    let border = desk.pane("nash.pdf").y1 + theme::GAP / 2.0;
    desk.pull(Point::new(700.0, border), Point::new(700.0, 100.0));
    assert!(desk.has_room("One.lean") && desk.has_room("nash.pdf"), "{}", desk.pane("nash.pdf"));
}

#[test]
fn a_file_that_moves_comes_back_to_the_group_and_the_place_that_it_had() {
    let mut desk = beside();
    let (book, shell) = (desk.at("Book"), desk.test.shell.clone());
    desk.split("main.tex", "proof.tex", Side::Left);
    // The chapter that is written in, in front of its group.
    desk.press_in("proof.tex");
    desk.test.control("a");
    desk.test.type_in("Typed.");
    shell.relocate(&desk.at(CHAPTER), &desk.at("Book/open"), "lemma.tex");
    desk.test.settle();
    assert_eq!(desk.groups(), ["[main.tex]", "[lemma.tex] One.lean", "[nash.pdf]"]);
    desk.test.focus(Region::Tabs);
    desk.test.type_in(" On.");
    assert_eq!(desk.text_of("Book/open/lemma.tex"), "Typed. On.");
    // The paper is read on where it was, also if it is not the one that is worked with.
    let reader = desk.reader("nash.pdf");
    desk.until("the paper is read", |_| reader.shown.with_untracked(Option::is_some));
    reader.go_to_page(2);
    desk.test.settle();
    let place = reader.whereabouts().unwrap();
    assert!(place.1.spot.page > 0);
    shell.relocate(&book.join("nash.pdf"), &book, "equilibria.pdf");
    desk.test.settle();
    assert_eq!(desk.groups(), ["[main.tex]", "[lemma.tex] One.lean", "[equilibria.pdf]"]);
    let reader = desk.reader("equilibria.pdf");
    desk.until("the paper is read", |_| reader.shown.with_untracked(Option::is_some));
    desk.test.settle();
    assert!(reader.whereabouts().unwrap() == place && desk.used() == "lemma.tex");
    // Lean, behind the others and in another folder.
    shell.relocate(&book.join("One.lean"), &book.join("open"), "Two.lean");
    desk.test.settle();
    assert_eq!(desk.groups(), ["[main.tex]", "[lemma.tex] Two.lean", "[equilibria.pdf]"]);
    // A name that cannot be used changes nothing.
    fs::write(book.join("open/Three.lean"), "").unwrap();
    shell.relocate(&book.join("open/Two.lean"), &book.join("open"), "Three.lean");
    desk.test.settle();
    assert!(!desk.trouble().is_empty());
    assert_eq!(desk.groups(), ["[main.tex]", "[lemma.tex] Two.lean", "[equilibria.pdf]"]);
}

#[test]
fn a_file_that_cannot_be_saved_stays_where_it_is() {
    let mut desk = beside();
    desk.split("proof.tex", "nash.pdf", Side::Below);
    let groups = ["main.tex [One.lean]", "[nash.pdf]", "[proof.tex]"];
    assert_eq!(desk.groups(), groups);
    let path = desk.at(CHAPTER);
    patiently(|| fs::rename(&path, path.with_extension("aside")));
    fs::create_dir(&path).unwrap();
    desk.test.type_in("Lost ");
    let file = desk.test.shell.sources.find(&path).unwrap().file.clone();
    desk.until("it cannot be saved", |_| {
        !matches!(file.save_state.get_untracked(), SaveState::Saved | SaveState::Unsaved)
    });
    desk.press_in("One.lean");
    desk.click(desk.place_of("Close proof.tex").unwrap().center());
    assert!(desk.trouble().contains("could not be saved"), "{}", desk.trouble());
    assert_eq!((desk.groups(), desk.used()), (groups.map(String::from).to_vec(), "One.lean".into()));
    assert!(desk.text_of(CHAPTER).starts_with("Lost "));
}

#[test]
fn another_main_document_leaves_every_tab_in_its_group() {
    let mut desk = beside();
    desk.open(&desk.at("Book/notes.md"));
    desk.split("notes.md", "nash.pdf", Side::Below);
    desk.click(desk.tab("proof.tex"));
    assert_eq!(desk.groups(), ["main.tex [proof.tex] One.lean", "[nash.pdf]", "[notes.md]"]);
    desk.press_in("nash.pdf");
    desk.test.shell.set_main(&desk.at(CHAPTER));
    desk.test.settle();
    assert_eq!(desk.groups(), ["[proof.tex] main.tex One.lean", "[nash.pdf]", "[notes.md]"]);
    desk.test.shell.set_main(&desk.at("Book/main.tex"));
    desk.test.settle();
    assert_eq!(desk.groups(), ["main.tex [proof.tex] One.lean", "[nash.pdf]", "[notes.md]"]);
}

#[test]
fn a_file_that_is_deleted_takes_nothing_else_out_of_its_place() {
    let mut desk = beside();
    desk.open(&desk.at("Book/notes.md"));
    desk.split("notes.md", "nash.pdf", Side::Below);
    desk.click(desk.tab("proof.tex"));
    desk.press_in("notes.md");
    desk.delete("notes.md", |_| {});
    assert_eq!(desk.groups(), ["main.tex [proof.tex] One.lean", "[nash.pdf]"]);
}

#[test]
fn a_paper_that_fills_the_screen_is_the_one_that_is_left() {
    let mut desk = beside();
    let reader = desk.reader("nash.pdf");
    desk.until("the paper is read", |_| reader.shown.with_untracked(Option::is_some));
    desk.press_in("proof.tex");
    desk.test.control("a");
    desk.test.type_in("Typed.");
    desk.click(desk.place_of("Full screen (F11)").unwrap().center());
    assert!(reader.is_full() && desk.used() == "nash.pdf");
    desk.key(NamedKey::F12, Modifiers::CONTROL);
    assert!(!reader.is_full() && desk.used() == "proof.tex");
    desk.test.type_in(" On.");
    assert_eq!(desk.text_of(CHAPTER), "Typed. On.");
    assert_eq!(desk.groups(), ["main.tex [proof.tex] One.lean", "[nash.pdf]"]);
}

#[test]
fn infoview_stays_while_the_paper_beside_is_read() {
    let mut desk = beside();
    let infos = |desk: &Desk| Effect::untrack(|| desk.test.shell.info_shows());
    assert!(!infos(&desk));
    desk.click(desk.tab("One.lean"));
    assert!(infos(&desk));
    desk.press_in("nash.pdf");
    assert_eq!(desk.used(), "nash.pdf");
    assert!(infos(&desk));
    // Its key goes on putting it away and bringing it back.
    desk.test.control("i");
    assert!(!infos(&desk));
    desk.test.control("i");
    assert!(infos(&desk));
    // Nothing of Lean can be seen any more.
    desk.click(desk.tab("main.tex"));
    assert!(!infos(&desk));
}

#[test]
fn what_is_opened_never_covers_the_paper_that_is_read() {
    let mut desk = beside();
    // From the page, while the paper beside is worked with.
    desk.test.session().reveal_line(Some(&desk.at("Book/closed/proof.tex")), 1, None);
    desk.test.settle();
    assert_eq!(desk.groups(), ["main.tex proof.tex [proof.tex] One.lean", "[nash.pdf]"]);
    // A paper goes to the papers while a text is written.
    fs::write(desk.at("Book/tao.pdf"), old()).unwrap();
    desk.press_in("proof.tex");
    desk.open(&desk.at("Book/tao.pdf"));
    assert_eq!(desk.groups(), ["main.tex proof.tex [proof.tex] One.lean", "nash.pdf [tao.pdf]"]);
    // Lean goes to Lean, and a text to the text beside it.
    desk.split("One.lean", "tao.pdf", Side::Below);
    fs::write(desk.at("Book/Two.lean"), "-- Two.\n").unwrap();
    desk.press_in("proof.tex");
    desk.open(&desk.at("Book/Two.lean"));
    desk.press_in("tao.pdf");
    desk.open(&desk.at("Book/notes.md"));
    assert_eq!(desk.groups(), ["main.tex proof.tex proof.tex [notes.md]", "nash.pdf [tao.pdf]", "One.lean [Two.lean]"]);
    // What is open already comes up where it is.
    desk.open(&desk.at("Book/nash.pdf"));
    assert_eq!(desk.groups()[1], "[nash.pdf] tao.pdf");
}

#[test]
fn only_two_papers_draw_their_pages() {
    let mut desk = desk();
    let book = desk.book("Book");
    for name in ["a.pdf", "b.pdf", "c.pdf"] {
        fs::write(book.join(name), old()).unwrap();
        desk.open(&book.join(name));
    }
    desk.test.control("m");
    desk.split("b.pdf", "c.pdf", Side::Right);
    desk.split("c.pdf", "b.pdf", Side::Below);
    assert_eq!(desk.groups(), ["[a.pdf]", "[b.pdf]", "[c.pdf]"]);
    // The one that came into sight last waits, and says so.
    assert_eq!(desk.drawn(), ["b.pdf", "c.pdf"]);
    let show = desk.place_of("Show here").expect("a way to see it");
    assert!(desk.pane("a.pdf").contains(show.center()));
    // The one that was used last goes on.
    desk.press_in("b.pdf");
    desk.click(desk.place_of("Show here").unwrap().center());
    assert_eq!((desk.drawn(), desk.used().as_str()), (vec!["a.pdf".into(), "b.pdf".into()], "a.pdf"));
    assert!(desk.pane("c.pdf").contains(desk.place_of("Show here").unwrap().center()));
    // By the keys: it is reached like any other, and Enter shows it.
    let across = Modifiers::CONTROL.union(Modifiers::ALT);
    desk.key(NamedKey::ArrowRight, across);
    desk.key(NamedKey::ArrowDown, across);
    assert_eq!((desk.used().as_str(), desk.drawn().len()), ("c.pdf", 2));
    // It has nothing to look for something in, and the pages of another one are not meant.
    desk.test.control("f");
    let is_open = |name: &str| desk.reader(name).find.is_open.get_untracked();
    assert!(!["a.pdf", "b.pdf", "c.pdf"].into_iter().any(is_open));
    desk.test.press(NamedKey::Enter);
    assert_eq!(desk.drawn(), ["b.pdf", "c.pdf"]);
    // Once there is room, it needs no asking.
    desk.test.shell.close_reference(&book.join("c.pdf"));
    desk.test.settle();
    assert_eq!(desk.drawn(), ["a.pdf", "b.pdf"]);
    assert!(desk.place_of("Show here").is_none());
}

#[test]
fn a_paper_that_is_moved_draws_its_pages() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book.join("notes.md"));
    for name in ["a.pdf", "b.pdf", "c.pdf"] {
        fs::write(book.join(name), old()).unwrap();
        desk.open(&book.join(name));
    }
    desk.split("b.pdf", "c.pdf", Side::Right);
    desk.split("c.pdf", "b.pdf", Side::Below);
    assert_eq!(desk.groups(), ["main.tex notes.md [a.pdf]", "[b.pdf]", "[c.pdf]"]);
    assert_eq!(desk.drawn(), ["b.pdf", "c.pdf"]);
    desk.choose_of("a.pdf", "Split below");
    assert_eq!(desk.groups(), ["main.tex [notes.md]", "[a.pdf]", "[b.pdf]", "[c.pdf]"]);
    // The one that was used last goes on.
    assert_eq!((desk.used().as_str(), desk.drawn()), ("a.pdf", vec!["a.pdf".into(), "c.pdf".into()]));
    desk.split("b.pdf", "notes.md", Side::Right);
    assert_eq!((desk.used().as_str(), desk.drawn()), ("b.pdf", vec!["a.pdf".into(), "b.pdf".into()]));
    let reader = desk.reader("b.pdf");
    desk.until("it is read", |_| reader.shown.with_untracked(Option::is_some));
}

#[test]
fn what_is_looked_for_is_in_the_text_that_was_used_last() {
    let mut desk = beside();
    desk.press_in("proof.tex");
    desk.test.control("f");
    desk.test.type_in("proof");
    assert!(desk.is_searching());
    // The bar stays above that text while the paper is worked with, and the paper has its own.
    desk.press_in("nash.pdf");
    assert!(desk.is_searching() && desk.used() == "nash.pdf");
    desk.test.control("f");
    assert!(desk.reader("nash.pdf").find.is_open.get_untracked());
    desk.test.press(NamedKey::Escape);
    assert!(!desk.reader("nash.pdf").find.is_open.get_untracked() && desk.is_searching());
    // Replacing is about that text, also while the paper is worked with.
    desk.click(desk.place_of("Replace too (Ctrl+H)").unwrap().center());
    desk.click(desk.place_of("Replace all").unwrap().center());
    assert_eq!(desk.text_of(CHAPTER), "An open .\n");
}

#[test]
fn the_list_opens_a_folder_only_for_what_is_asked_for() {
    let mut desk = beside();
    let shell = desk.test.shell.clone();
    let open = desk.at("Book/open");
    let is_open = |desk: &Desk| desk.test.shell.tree.open.with_untracked(|open_now| open_now.contains(&open));
    assert!(is_open(&desk));
    shell.tree.set_open(&open, false);
    // Neither a click into the text beside, nor a tab that is moved.
    desk.press_in("proof.tex");
    assert!(desk.used() == "proof.tex" && !is_open(&desk));
    desk.split("One.lean", "nash.pdf", Side::Below);
    desk.press_in("proof.tex");
    assert!(!is_open(&desk));
    desk.press_in("nash.pdf");
    desk.click(desk.tab("proof.tex"));
    assert!(desk.used() == "proof.tex" && is_open(&desk));
    // One that the researcher closes over it stays closed.
    shell.tree.set_open(&open, false);
    desk.click(desk.tab("proof.tex"));
    assert!(!is_open(&desk));
}

/// Make the group at the right as narrow as it can be. Then: what there is to press on in it, and is not all inside.
fn squeeze(desk: &mut Desk, left: &str, right: &str) -> impl Fn(&Desk) -> Vec<String> + use<> {
    let from = Point::new((desk.pane(left).x1 + desk.pane(right).x0) / 2.0, 400.0);
    desk.test.window.pointer_down(from.x, from.y);
    desk.test.window.pointer_move(1400.0, from.y);
    desk.drop(Point::new(1400.0, from.y));
    let pane = desk.pane(right);
    assert!((240.0..250.0).contains(&pane.width()), "{pane:?}");
    let within = pane.inset(1.0);
    move |desk| {
        let is_cut = |one: &Named| {
            let is_beside = one.place.x1 > pane.x0 && (pane.y0..pane.y1).contains(&one.place.center().y);
            is_beside && within.union(one.place) != within
        };
        desk.named().into_iter().filter(is_cut).map(|one| one.name).collect()
    }
}

#[test]
fn everything_can_be_pressed_on_in_the_narrowest_group() {
    let mut desk = beside();
    let cut = squeeze(&mut desk, "proof.tex", "nash.pdf");
    let reader = desk.reader("nash.pdf");
    desk.until("the paper is read", |_| reader.shown.with_untracked(Option::is_some));
    desk.test.settle();
    assert_eq!(cut(&desk), [""; 0]);
    desk.test.control("f");
    desk.test.type_in("proof");
    assert_eq!(cut(&desk), [""; 0]);
    desk.test.press(NamedKey::Escape);
    desk.click(desk.place_of("Zoom and layout").unwrap().center());
    assert!(desk.place_of("Two pages").is_some());
    assert_eq!(cut(&desk), [""; 0]);
    desk.test.press(NamedKey::Escape);
    // A text, with all that there is to look for something and to replace it.
    desk.choose_of("nash.pdf", "Close");
    desk.split("proof.tex", "proof.tex", Side::Right);
    let cut = squeeze(&mut desk, "One.lean", "proof.tex");
    desk.test.control("h");
    assert!(desk.place_of("Replace all").is_some());
    assert_eq!(cut(&desk), [""; 0]);
}

#[test]
fn what_closes_elsewhere_changes_neither_the_search_nor_infoview() {
    let mut desk = beside();
    desk.open(&desk.at("Book/notes.md"));
    desk.split("notes.md", "nash.pdf", Side::Right);
    let into = |desk: &mut Desk, name: &str, other: &str| {
        let to = desk.pane(other).center();
        desk.hold(name, to);
        desk.drop(to);
    };
    into(&mut desk, "main.tex", "notes.md");
    desk.click(desk.tab("proof.tex"));
    desk.click(desk.tab("notes.md"));
    assert_eq!(desk.groups(), ["[proof.tex] One.lean", "[nash.pdf]", "[notes.md] main.tex"]);
    let main = desk.text_of("Book/main.tex");
    desk.press_in("proof.tex");
    desk.test.control("h");
    desk.test.type_in("e");
    desk.press_in("nash.pdf");
    desk.close_tab("notes.md");
    assert_eq!((desk.groups()[2].as_str(), desk.used().as_str()), ("[main.tex]", "nash.pdf"));
    desk.click(desk.place_of("Replace all").unwrap().center());
    assert_eq!((desk.text_of(CHAPTER).as_str(), desk.text_of("Book/main.tex")), ("An opn proof.\n", main));
    // The same for Lean.
    desk.make(&[("Book/Two.lean", "-- Two.\n"), ("Book/Three.lean", "-- Three.\n")]);
    for name in ["Two.lean", "Three.lean"] {
        desk.open(&desk.at("Book").join(name));
        into(&mut desk, name, "main.tex");
    }
    desk.click(desk.tab("One.lean"));
    desk.press_in("nash.pdf");
    assert_eq!(desk.groups(), ["proof.tex [One.lean]", "[nash.pdf]", "main.tex Two.lean [Three.lean]"]);
    desk.close_tab("Three.lean");
    assert_eq!(desk.groups()[2], "main.tex [Two.lean]");
    let shell = desk.test.shell.clone();
    assert_eq!(Effect::untrack(|| shell.lean.seen_file()).unwrap().file.name(), "One.lean");
}

#[test]
fn a_tab_that_closes_leaves_the_keyboard_where_it_was() {
    let ways: [fn(&mut Desk, &str); 2] = [Desk::close_tab, |desk, name| desk.choose_of(name, "Close")];
    for close in ways {
        let mut desk = mixed();
        desk.test.control("f");
        desk.test.type_in("o");
        close(&mut desk, "One.lean");
        desk.test.type_in("pen");
        let chapter = desk.test.shell.sources.find(&desk.at(CHAPTER)).unwrap();
        assert_eq!((chapter.selected(), desk.text_of(CHAPTER).as_str()), (3..7, "An open proof.\n"));
        desk.test.control("j");
        desk.test.type_in("Dear ");
        close(&mut desk, "nash.pdf");
        desk.test.type_in("all");
        assert_eq!((desk.test.draft().as_str(), desk.text_of(CHAPTER).as_str()), ("Dear all", "An open proof.\n"));
        // With what has it, it goes on to what comes up.
        desk.press_in("proof.tex");
        close(&mut desk, "proof.tex");
        desk.test.type_in("% ");
        assert!(desk.text_of("Book/main.tex").starts_with("% "));

        let (mut desk, ..) = with_note_open();
        desk.make(&[("Book/notes.md", "A note.\n")]);
        desk.open(&desk.at("Book/notes.md"));
        desk.click(desk.tab("nash.pdf"));
        desk.reader("nash.pdf").write_note();
        desk.test.settle();
        desk.test.type_in("Half ");
        close(&mut desk, "notes.md");
        desk.test.type_in("a word");
        assert!(desk.note("nash.pdf").contains("Half a word"), "{}", desk.note("nash.pdf"));
    }
    // The same for one that is deleted.
    let mut desk = mixed();
    desk.delete("nash.pdf", |desk| {
        desk.test.control("j");
        desk.test.type_in("Dear ");
    });
    desk.test.type_in("all");
    assert_eq!((desk.test.draft().as_str(), desk.text_of(CHAPTER).as_str()), ("Dear all", "An open proof.\n"));
    // Nor does it stay in what goes away with a tab.
    let mut desk = mixed();
    desk.click(desk.tab("One.lean"));
    desk.test.focus(Region::InfoView);
    desk.close_tab("One.lean");
    desk.test.type_in("% ");
    assert!(desk.text_of("Book/main.tex").starts_with("% "));
}

#[test]
fn a_file_that_is_read_anew_takes_the_keyboard_from_nothing_else() {
    let (mut desk, ..) = with_note_open();
    desk.make(&[("Book/notes.md", "A note.\nOne.\n")]);
    desk.open(&desk.at("Book/notes.md"));
    desk.split("nash.pdf", "notes.md", Side::Right);
    desk.reader("nash.pdf").write_note();
    desk.test.settle();
    desk.test.type_in("Half ");
    desk.end_lines_otherwise("Book/notes.md");
    desk.test.type_in("a word");
    assert!(desk.note("nash.pdf").contains("Half a word"), "{}", desk.note("nash.pdf"));
    // Who writes in it goes on there, and who looks for something in it goes on with that.
    desk.click(desk.tab("notes.md"));
    desk.test.type_in("My ");
    desk.end_lines_otherwise("Book/notes.md");
    desk.test.type_in("own ");
    assert!(desk.text_of("Book/notes.md").starts_with("My own A note."), "{}", desk.text_of("Book/notes.md"));
    desk.test.control("f");
    desk.test.type_in("o");
    desk.end_lines_otherwise("Book/notes.md");
    desk.test.type_in("te");
    let notes = desk.test.shell.sources.find(&desk.at("Book/notes.md")).unwrap();
    let text = desk.text_of("Book/notes.md");
    assert!(text.starts_with("My own A note."), "{text}");
    assert_eq!(text.get(notes.selected()), Some("ote"));
}

#[test]
fn the_menu_of_a_tab_goes_away_with_its_document() {
    let mut desk = beside();
    desk.open(&desk.at("Book/notes.md"));
    desk.press_in("nash.pdf");
    desk.click(desk.tab("proof.tex"));
    let is_open = |desk: &Desk| desk.place_of("Split to the left").is_some();
    desk.click_with(PointerButton::Secondary, desk.tab("notes.md"));
    assert!(is_open(&desk));
    let groups = desk.groups();
    desk.end_lines_otherwise("Book/notes.md");
    assert!(!is_open(&desk));
    assert_eq!(desk.groups(), groups);
    desk.test.type_in("Still ");
    assert_eq!(desk.text_of(CHAPTER), "Still An open proof.\n");
    // One that is on its way to the Recycle Bin.
    desk.delete("notes.md", |desk| {
        desk.click_with(PointerButton::Secondary, desk.tab("notes.md"));
        assert!(is_open(desk));
    });
    assert!(!is_open(&desk));
    assert_eq!(desk.groups(), ["main.tex [proof.tex] One.lean", "[nash.pdf]"]);
}

#[test]
fn going_to_the_document_beside_and_back_is_no_step_of_the_way() {
    let mut desk = beside();
    let (alt, across) = (Modifiers::ALT, Modifiers::CONTROL.union(Modifiers::ALT));
    desk.click(desk.tab("main.tex"));
    let place = Position { line: 0, character: 3 };
    desk.test.shell.go_to(&Place { file: desk.at(CHAPTER), span: Span { start: place, end: place } });
    desk.test.settle();
    let to_and_fro = |desk: &mut Desk, text: &str, times: usize| {
        for _ in 0..times {
            desk.press_in("nash.pdf");
            desk.press_in(text);
            desk.key(NamedKey::ArrowRight, across);
            desk.key(NamedKey::ArrowLeft, across);
        }
    };
    // More often than a way is long.
    to_and_fro(&mut desk, "proof.tex", 51);
    desk.key(NamedKey::ArrowLeft, alt);
    assert_eq!(desk.used(), "main.tex");
    // What is ahead is still there.
    to_and_fro(&mut desk, "main.tex", 2);
    for _ in 0..3 {
        desk.press_in("nash.pdf");
        desk.key(NamedKey::ArrowLeft, alt);
        assert_eq!(desk.used(), "main.tex");
    }
    for name in ["nash.pdf", "proof.tex"] {
        desk.key(NamedKey::ArrowRight, alt);
        assert_eq!(desk.used(), name);
    }
    // From the paper there is a way to where something was written, and one back to it.
    let chapter = desk.test.shell.sources.find(&desk.at(CHAPTER)).unwrap();
    for _ in 0..3 {
        chapter.select(3..7);
        desk.press_in("nash.pdf");
        desk.key(NamedKey::F12, Modifiers::CONTROL);
        assert_eq!((desk.used().as_str(), chapter.selected()), ("proof.tex", 3..7));
        desk.key(NamedKey::ArrowRight, alt);
        assert_eq!(desk.used(), "nash.pdf");
        desk.key(NamedKey::ArrowLeft, alt);
        assert_eq!((desk.used().as_str(), chapter.selected()), ("proof.tex", 3..7));
    }
    // One went on from the paper then, so there it was a step.
    for name in ["nash.pdf", "main.tex"] {
        desk.key(NamedKey::ArrowLeft, alt);
        assert_eq!(desk.used(), name);
    }
}

#[test]
fn a_paper_that_waits_shows_the_note_that_it_stays_open_for() {
    let (mut desk, ..) = with_note_open();
    let _db = refuse_notes(&desk);
    desk.test.type_in("Not ");
    for name in ["b.pdf", "c.pdf"] {
        fs::write(desk.at(name), old()).unwrap();
        desk.open(&desk.at(name));
    }
    desk.split("b.pdf", "c.pdf", Side::Right);
    desk.split("c.pdf", "b.pdf", Side::Below);
    assert_eq!(
        (desk.groups()[0].as_str(), desk.drawn()),
        ("main.tex [nash.pdf]", vec!["b.pdf".into(), "c.pdf".into()])
    );
    desk.close_tab("nash.pdf");
    assert_eq!(desk.trouble(), "A note on nash.pdf is not saved, so it stays open.");
    assert!(desk.drawn().contains(&"nash.pdf".into()), "{:?}", desk.drawn());
    desk.test.type_in("lost");
    assert!(desk.note("nash.pdf").contains("Not lost"), "{}", desk.note("nash.pdf"));
    // The same for the question before the window closes.
    for _ in 0..2 {
        desk.click(desk.place_of("Show here").unwrap().center());
    }
    assert_eq!(desk.drawn(), ["b.pdf", "c.pdf"]);
    desk.request_close();
    assert!(!desk.is_closed() && desk.drawn().contains(&"nash.pdf".into()), "{:?}", desk.drawn());
}

#[test]
fn what_is_said_can_be_read_in_the_narrowest_group() {
    let mut desk = beside();
    let name = "Book/Hairer_2014_A_theory_of_regularity_structures_for_singular_equations.pdf";
    fs::write(desk.at(name), "no PDF").unwrap();
    desk.split("proof.tex", "nash.pdf", Side::Right);
    let cut = squeeze(&mut desk, "nash.pdf", "proof.tex");
    let is_readable = |desk: &Desk, what: &str, name: &str| {
        let (place, pane) = (desk.said(what), desk.pane(name));
        assert!(place.width() >= 150.0 && pane.union(place) == pane, "{what}: {place} in {pane}");
    };
    let path = desk.at(CHAPTER);
    patiently(|| fs::remove_file(&path));
    desk.come_back_to(CHAPTER, |state| *state == SaveState::Missing);
    is_readable(&desk, "is no longer on disk", "proof.tex");
    assert_eq!(cut(&desk), [""; 0]);
    fs::write(&path, "Theirs.\n").unwrap();
    desk.press_in("proof.tex");
    desk.test.type_in("Mine.");
    desk.come_back_to(CHAPTER, |state| *state == SaveState::ChangedOnDisk);
    is_readable(&desk, "changed on disk", "proof.tex");
    assert_eq!(cut(&desk), [""; 0]);
    // A PDF that is none, with a name that has nowhere to break.
    desk.press_in("nash.pdf");
    desk.open(&desk.at(name));
    let name = name.strip_prefix("Book/").unwrap();
    let to = desk.pane("proof.tex").center();
    desk.hold(name, to);
    desk.drop(to);
    desk.until("it cannot be read", |desk| desk.place_of("Try again").is_some());
    is_readable(&desk, "cannot be read.", name);
    let close = desk.place_of(&format!("Close {name}")).unwrap();
    assert!(desk.pane(name).contains(close.center()), "{close} in {}", desk.pane(name));
    desk.click(close.center());
    assert_eq!(desk.place_of(&format!("Close {name}")), None);
}

/// Goals of a pinned place, goals at the caret, what is not finished and long messages, all at once.
#[test]
fn every_part_of_infoview_keeps_a_place_in_it() {
    use exposition_workspace::lean::rich::Rich;
    use exposition_workspace::lean::session::{Message, Severity};
    use exposition_workspace::lean::tokens::{Gap, Unfinished};
    let mut desk = beside();
    desk.click(desk.tab("One.lean"));
    let lean = desk.test.shell.lean.clone();
    let file = lean.seen_file().unwrap();
    let info = desk.test.shell.keyboard.stop(Region::InfoView).unwrap();
    let goals = |lines: usize| Rc::new(Rich::plain("h : a long hypothesis that takes a line\n".repeat(lines)));
    let message =
        |lines: usize| Message { severity: Severity::Error, range: 0..1, text: "a long line\n".repeat(lines) };
    file.unfinished.set(Rc::new(vec![Unfinished { range: 0..1, gap: Gap::Sorry }; 12]));
    lean.info.pin.shown.set(crate::infoview::Shown::Goals(1));
    lean.info.is_pinned.set(true);
    for size in [(1440.0, 900.0), (1440.0, 700.0), (980.0, 620.0)] {
        desk.resize(size.0, size.1);
        for (pinned, own, messages) in [(1, 1, 1), (40, 40, 40), (40, 0, 40), (0, 40, 3), (40, 40, 1)] {
            lean.info.pin.sheet.rich.set(goals(pinned));
            lean.info.caret.sheet.rich.set(goals(own));
            lean.info.caret.shown.set(if own == 0 {
                crate::infoview::Shown::NoGoal
            } else {
                crate::infoview::Shown::Goals(1)
            });
            file.messages.set(Rc::new(vec![message(messages), message(2)]));
            desk.test.settle();
            let (all, when) = (info.visual_rect_no_clip(), format!("{size:?}, {pinned}, {own}, {messages}"));
            // The card in front of them is the last.
            let parts: Vec<_> = info.children()[..6].iter().map(|part| part.visual_rect_no_clip()).collect();
            let mut end = all.y0;
            for part in parts.iter().filter(|part| part.area() > 0.0) {
                assert!(
                    part.y0 >= end - 0.5 && part.y1 <= all.y1 + 0.5,
                    "{when}: {part:?} after {end} in {all:?} of {parts:?}"
                );
                end = part.y1;
            }
            assert!(own == 0 || parts[3].height() > 30.0, "{when}: {parts:?}");
            // What is cut by a shape without an end is not drawn on every graphics card.
            for entry in desk.test.window.paint_record().entries() {
                if let PaintEntry::Clip { path, .. } | PaintEntry::PushLayer { path, .. } = entry {
                    assert!(path.is_finite() && path.bounding_box().width() < 1e5, "{when}: {path:?}");
                }
            }
            // The last message is reached.
            let last = parts.iter().rfind(|part| part.area() > 0.0).unwrap();
            assert!(last.height() > 50.0, "{when}: {last:?}");
            desk.test.window.scroll_down(last.center().x, last.y1 - 12.0, 5000.0);
            desk.test.settle();
            let link = desk.named().into_iter().rfind(|one| one.name == "Go to line 1").unwrap().place;
            // It has two lines, and in the lowest window there is one below the name.
            let is_low = last.height() < 72.0;
            assert!((is_low || link.y0 >= last.y0) && link.y1 + 20.0 <= last.y1, "{when}: {link:?} in {last:?}");
        }
    }
    // Back to nothing.
    file.messages.set(Rc::default());
    lean.info.unpin();
    desk.test.settle();
    assert!(desk.sees("Messages ·").is_none_or(|place| place.area() == 0.0));
}
