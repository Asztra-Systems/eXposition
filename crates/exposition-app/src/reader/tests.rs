//! The reader as a whole, in a window without a screen.

use std::fs;
use std::path::Path;
use std::time::Duration;

use exposition_workspace::research::library;
use exposition_workspace::state::State;
use floem::headless::HeadlessHarness;
use floem::ui_events::keyboard::{Code, Modifiers};

use super::document::tests::{linked, pdf_from};
use super::find::Progress;
use super::*;

const WINDOW: (f64, f64) = (800.0, 600.0);

struct Test {
    window: HeadlessHarness,
    readers: Vec<Rc<Reader>>,
    folder: PathBuf,
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// A window with a reader for each document, side by side.
fn read(name: &str, papers: Vec<Vec<u8>>) -> Test {
    let folder = std::env::temp_dir().join(format!("exposition-reader-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    open(folder, papers)
}

fn open(folder: PathBuf, papers: Vec<Vec<u8>>) -> Test {
    let readers: Rc<RefCell<Vec<_>>> = Rc::default();
    let (made, views) = (readers.clone(), Rc::new(Views::in_folder(&folder)));
    let count = papers.len();
    let row = move |_| {
        let desk = Desk { views, stage: RwSignal::new(None) };
        let pane = |index: usize| {
            let reader = Reader::new(Scope::current(), desk.clone(), format!("{index}.pdf").into());
            made.borrow_mut().push(reader.clone());
            Stack::new().children(view(&reader)).style(|s| s.flex_grow(1.0).flex_basis(0.0).height_full())
        };
        let panes: Vec<_> = (0..count).map(pane).collect();
        let stage = desk.stage;
        let full = move || stage.get().map(|reader| full_view(&reader).into_any()).into_iter().collect::<Vec<_>>();
        let full = Stack::new()
            .children(full)
            .style(move |s| s.absolute().inset(0.0).size_full().apply_if(stage.with(Option::is_none), |s| s.hide()));
        Stack::horizontal()
            .children((Stack::horizontal().children(panes).style(|s| s.size_full()), full))
            .style(|s| s.size_full())
    };
    let window = HeadlessHarness::open(row, WINDOW);
    let readers = readers.take();
    let mut test = Test { window, readers, folder };
    for (index, paper) in papers.into_iter().enumerate() {
        test.readers[index].bring(Arc::new(Document::open(paper).unwrap()));
    }
    let readers = test.readers.clone();
    test.wait_until(|| readers.iter().all(|reader| reader.shown.with_untracked(Option::is_some)));
    readers[0].focus();
    test
}

/// An owner that is asked for the source of a passage, and of which pages.
struct Asked(RefCell<Vec<*const Document>>);

impl Host for Asked {
    fn carry(&self, _from: &Document, _to: &Document, spot: Spot) -> Option<Spot> {
        Some(spot)
    }

    fn double_click(&self, document: &Document, _page: usize, _x: f64, _y: f64) -> bool {
        self.0.borrow_mut().push(document);
        true
    }

    fn reveals(&self) -> bool {
        true
    }
}

impl Test {
    /// Show other pages, so soon that a second click still makes a double-click.
    fn bring_at_once(&mut self, bytes: Vec<u8>) -> Arc<Document> {
        let (reader, next) = (self.reader(), Arc::new(Document::open(bytes).unwrap()));
        reader.bring(next.clone());
        let is_shown = || reader.shown.with_untracked(|shown| Arc::ptr_eq(&shown.as_ref().unwrap().document, &next));
        for _ in 0..80 {
            if is_shown() {
                break;
            }
            std::thread::sleep(Duration::from_millis(3));
            self.window.advance_clock(Duration::from_millis(3));
            self.window.settle().unwrap();
        }
        assert!(is_shown());
        next
    }

    /// Wait for the pages, for a search, for timers and for a glide to end.
    fn settle(&mut self) {
        let readers = self.readers.clone();
        self.wait_until(|| {
            readers.iter().all(|reader| {
                let shown = reader.shown.get_untracked();
                let is_drawing = shown.is_some_and(|shown| shown.pictures.is_busy());
                !is_drawing && reader.find.progress.get_untracked() != Progress::Searching
            })
        });
    }

    fn wait_until(&mut self, is_done: impl Fn() -> bool) {
        for _ in 0..500 {
            self.window.settle().unwrap();
            self.window.advance_clock(Duration::from_millis(500));
            self.window.settle().unwrap();
            if is_done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        panic!("it takes too long");
    }

    fn reader(&self) -> Rc<Reader> {
        self.readers[0].clone()
    }

    /// Where a point of a page is in the window.
    fn on_screen(&self, page: usize, x: f64, y: f64) -> Point {
        let reader = &self.readers[0];
        reader.placement.get_untracked().on_sheet(page, x, y) - reader.offset().to_vec2()
    }

    fn click(&mut self, page: usize, x: f64, y: f64) {
        let at = self.on_screen(page, x, y);
        self.window.click(at.x, at.y);
        self.settle();
    }

    fn press(&mut self, key: NamedKey, modifiers: Modifiers) {
        self.window.key_press(Key::Named(key), Code::Unidentified, modifiers);
        self.settle();
    }

    fn control(&mut self, key: &str) {
        self.window.key_press(Key::Character(key.into()), Code::Unidentified, Modifiers::CONTROL);
        self.settle();
    }

    fn type_in(&mut self, text: &str) {
        self.window.type_text(text);
        self.settle();
    }

    fn page(&self) -> usize {
        self.readers[0].page.get_untracked() + 1
    }
}

/// One page more than the four of the fixture, with text only on some.
fn paper() -> Vec<u8> {
    linked()
}

#[test]
fn a_link_leads_away_and_back_to_the_same_line_at_the_same_height() {
    let mut test = read("decisive", vec![paper()]);
    let reader = test.reader();
    reader.zoom_at(Fit::Zoom(1.37), Point::new(100.0, 100.0));
    reader.move_to(reader.offset() + Vec2::new(0.0, 37.0));
    test.settle();
    let before = test.on_screen(0, 72.0, 92.0);
    let place = reader.place();

    test.click(0, 80.0, 86.0);
    assert_eq!(test.page(), 2);
    let line = test.on_screen(1, 72.0, 92.0);
    assert!((0.0..200.0).contains(&line.y), "the target is near the top: {line}");

    test.window.scroll_lines(400.0, 300.0, 0.0, -3.0);
    test.settle();
    let there = reader.place();
    test.press(NamedKey::ArrowLeft, Modifiers::ALT);
    assert_eq!((test.on_screen(0, 72.0, 92.0), reader.place()), (before, place));
    test.press(NamedKey::ArrowRight, Modifiers::ALT);
    assert_eq!(reader.place(), there);
    test.press(NamedKey::ArrowLeft, Modifiers::ALT);
    assert_eq!(test.on_screen(0, 72.0, 92.0), before);

    // Another jump from here takes the place of the way forward.
    reader.go_to_page(2);
    assert!(!reader.history.get_untracked().can_go_forward());
    test.press(NamedKey::ArrowLeft, Modifiers::ALT);
    assert_eq!(test.on_screen(0, 72.0, 92.0), before);
}

#[test]
fn scrolling_and_zooming_are_not_jumps() {
    let mut test = read("quiet", vec![paper()]);
    let reader = test.reader();
    for _ in 0..5 {
        test.window.scroll_lines(400.0, 300.0, 0.0, -3.0);
        test.control("+");
        test.press(NamedKey::PageDown, Modifiers::empty());
    }
    assert!(!reader.history.get_untracked().can_go_back());
    test.press(NamedKey::Home, Modifiers::empty());
    assert!(reader.history.get_untracked().can_go_back());
}

#[test]
fn dragging_over_a_link_selects_and_does_not_follow() {
    let mut test = read("drag", vec![paper()]);
    let reader = test.reader();
    let (from, to) = (test.on_screen(0, 73.0, 86.0), test.on_screen(0, 150.0, 86.0));
    test.window.pointer_down(from.x, from.y);
    test.window.pointer_move((from.x + to.x) / 2.0, to.y);
    test.window.pointer_up(to.x, to.y);
    test.settle();
    assert_eq!(test.page(), 1);
    let (document, span) = reader.selected().unwrap();
    assert!("The least period of the pair".starts_with(&document.span_text(&span)));
    assert!(!reader.history.get_untracked().can_go_back());
}

#[test]
fn the_zoom_leaves_the_point_under_the_pointer_where_it_is() {
    let test = read("zoom", vec![paper()]);
    let reader = test.reader();
    reader.go_to_page(1);
    let at = Point::new(310.0, 222.0);
    let under = || reader.placement.get_untracked().to_page(reader.offset() + at.to_vec2()).unwrap();
    let (page, x, y) = under();
    for factor in [1.3, 1.3, 1.2, 0.9, 1.25] {
        reader.zoom_by(factor, at);
        let now = under();
        // The view begins on whole pixels.
        let slack = 1.0 / reader.placement.get_untracked().scale;
        // From left to right the page stays in the middle while it is narrow.
        let is_wide = reader.placement.get_untracked().size.width > WINDOW.0;
        assert!(now.0 == page && (now.2 - y).abs() <= slack, "{now:?}");
        assert!(!is_wide || (now.1 - x).abs() < 80.0, "{now:?}");
    }
}

#[test]
fn a_search_is_one_detour_and_ends_where_it_began() {
    let mut test = read("find", vec![paper()]);
    let reader = test.reader();
    let place = reader.place();
    test.control("f");
    test.type_in("least period");
    assert_eq!(reader.find.position(), (Some(1), 2));
    for (page, position) in [(2, 2), (1, 1), (2, 2)] {
        test.press(NamedKey::Enter, Modifiers::empty());
        assert_eq!((test.page(), reader.find.position().0), (page, Some(position)));
    }
    test.press(NamedKey::Enter, Modifiers::SHIFT);
    assert_eq!(reader.find.position().0, Some(1));
    test.press(NamedKey::Enter, Modifiers::SHIFT);
    assert_eq!(test.page(), 2);
    test.press(NamedKey::Escape, Modifiers::empty());
    assert!(!reader.find.is_open.get_untracked() && reader.find.matches.get_untracked().is_empty());
    test.press(NamedKey::ArrowLeft, Modifiers::ALT);
    assert_eq!(reader.place(), place);
    assert!(!reader.history.get_untracked().can_go_back());
}

#[test]
fn keys_that_are_typed_do_not_move_the_pages() {
    let mut test = read("typing", vec![paper()]);
    let reader = test.reader();
    reader.go_to_page(1);
    test.settle();
    let place = reader.place();
    test.control("f");
    test.type_in("a b");
    for key in [NamedKey::Home, NamedKey::End, NamedKey::ArrowLeft, NamedKey::ArrowDown, NamedKey::ArrowUp] {
        test.press(key, Modifiers::empty());
        test.press(key, Modifiers::empty());
    }
    assert_eq!(reader.place(), place);
}

#[test]
fn keys_stay_with_the_paper_that_took_them() {
    let mut test = read("keys", vec![paper(), paper()]);
    let (one, two) = (test.readers[0].clone(), test.readers[1].clone());
    one.go_to_page(2);
    test.press(NamedKey::ArrowLeft, Modifiers::ALT);
    test.press(NamedKey::ArrowRight, Modifiers::ALT);
    assert_eq!(one.page.get_untracked(), 2);
    test.press(NamedKey::Home, Modifiers::empty());
    assert_eq!((one.page.get_untracked(), two.page.get_untracked()), (0, 0));
}

#[test]
fn two_papers_do_not_know_of_each_other() {
    let mut test = read("two", vec![paper(), paper()]);
    let (one, two) = (test.readers[0].clone(), test.readers[1].clone());
    let place = two.place();
    one.set_layout(Layout::Single);
    one.set_fit(Fit::Page);
    one.go_to_page(2);
    test.control("f");
    test.settle();
    assert_eq!(two.place(), place);
    assert!(!two.history.get_untracked().can_go_back());
    one.close();
    test.settle();
    assert!(one.shown.get_untracked().is_none() && two.shown.get_untracked().is_some());
}

#[test]
fn what_comes_late_for_an_older_document_is_dropped() {
    let mut test = read("late", vec![paper()]);
    let reader = test.reader();
    let one_page = || {
        let page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] >>";
        let pages = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>";
        Arc::new(Document::open(pdf_from(&["<< /Type /Catalog /Pages 2 0 R >>", pages, page])).unwrap())
    };
    let latest = Arc::new(Document::open(paper()).unwrap());
    reader.open_find();
    reader.find.typed.set("least period".into());
    reader.search("least period");
    reader.bring(one_page());
    reader.bring(latest.clone());
    let shown = |document: &Arc<Document>| {
        reader.shown.with_untracked(|shown| shown.as_ref().is_some_and(|shown| Arc::ptr_eq(&shown.document, document)))
    };
    test.wait_until(|| shown(&latest));
    test.settle();
    std::thread::sleep(Duration::from_millis(60));
    test.settle();
    assert!(shown(&latest));
    assert_eq!(reader.find.matches.get_untracked().len(), 2, "the search was made again");

    reader.search("least period");
    reader.search("theorem");
    test.settle();
    assert_eq!(reader.find.matches.get_untracked().len(), 1);

    // Closed while a document was still to be drawn and searched.
    reader.bring(one_page());
    reader.search("least period");
    reader.close();
    std::thread::sleep(Duration::from_millis(60));
    test.settle();
    assert!(reader.shown.get_untracked().is_none() && reader.find.matches.get_untracked().is_empty());
}

#[test]
fn full_screen_returns_to_the_same_arrangement_and_keeps_the_place() {
    let mut test = read("full", vec![paper(), paper()]);
    let (one, two) = (test.readers[0].clone(), test.readers[1].clone());
    one.set_fit(Fit::Zoom(1.25));
    test.settle();
    let (place, other, pane) = (one.place(), two.place(), one.pane.get_untracked());

    one.enter_full();
    test.settle();
    assert_eq!(one.pane.get_untracked(), Size::new(WINDOW.0, WINDOW.1));
    test.press(NamedKey::Escape, Modifiers::empty());
    assert_eq!((one.place(), one.pane.get_untracked()), (place, pane), "nothing moved");

    one.enter_full();
    test.settle();
    one.go_to_page(2);
    test.control("f");
    test.press(NamedKey::Escape, Modifiers::empty());
    assert!(one.is_full(), "the first Escape only closes the search");
    test.press(NamedKey::Escape, Modifiers::empty());
    assert!(!one.is_full());
    assert_eq!((one.page.get_untracked(), one.place().fit), (2, Fit::Zoom(1.25)));
    assert_eq!((two.place(), one.pane.get_untracked()), (other, pane));
}

#[test]
fn a_paper_opens_where_it_was_left_unless_it_changed() {
    let test = read("again", vec![paper()]);
    let reader = test.reader();
    reader.set_layout(Layout::Spread);
    reader.zoom_at(Fit::Zoom(0.9), Point::new(100.0, 100.0));
    reader.go_to_page(3);
    let place = reader.place();
    reader.save_place();
    let folder = test.folder.join("kept");
    fs::create_dir_all(&folder).unwrap();
    fs::copy(test.folder.join("reading.json"), folder.join("reading.json")).unwrap();

    let again = open(folder.clone(), vec![paper()]);
    assert_eq!(again.reader().place(), place);

    let folder = test.folder.join("changed");
    fs::create_dir_all(&folder).unwrap();
    fs::copy(test.folder.join("reading.json"), folder.join("reading.json")).unwrap();
    let changed = open(folder, vec![[paper(), b"% changed\n".to_vec()].concat()]);
    let now = changed.reader().place();
    assert_eq!((now.fit, now.layout, now.spot.page), (place.fit, place.layout, 0));
}

#[test]
fn a_page_turns_at_its_end_and_a_layout_keeps_the_page() {
    let mut test = read("paged", vec![paper()]);
    let reader = test.reader();
    reader.go_to_page(2);
    for layout in [Layout::Single, Layout::Spread, Layout::Book, Layout::Continuous] {
        reader.set_layout(layout);
        test.settle();
        assert_eq!(test.page(), 3, "{layout:?}");
    }
    reader.set_layout(Layout::Single);
    reader.set_fit(Fit::Page);
    test.window.scroll_lines(400.0, 300.0, 0.0, -3.0);
    test.settle();
    assert_eq!(test.page(), 4);
    test.window.scroll_lines(400.0, 300.0, 0.0, 3.0);
    test.settle();
    assert_eq!(test.page(), 3);
}

#[test]
fn a_link_works_on_the_second_page_of_a_spread() {
    let mut test = read("spread", vec![paper()]);
    let reader = test.reader();
    reader.set_layout(Layout::Book);
    reader.set_fit(Fit::Page);
    reader.go_to_page(1);
    test.settle();
    assert_eq!(reader.placement.get_untracked().companions(2), 1..3, "the third page is at the right");
    let place = reader.place();
    test.click(2, 80.0, 86.0);
    assert_eq!(test.page(), 1);
    test.press(NamedKey::ArrowLeft, Modifiers::ALT);
    assert_eq!(reader.place(), place);
}

#[test]
fn a_key_that_does_nothing_here_does_nothing_elsewhere() {
    let mut test = read("elsewhere", vec![paper(), paper()]);
    let (one, two) = (test.readers[0].clone(), test.readers[1].clone());
    let place = one.place();
    two.focus();
    test.settle();
    test.press(NamedKey::Escape, Modifiers::empty());
    test.press(NamedKey::PageDown, Modifiers::empty());
    assert_eq!(one.place(), place);
    assert!(two.offset().y > 100.0);

    one.open_find();
    test.settle();
    two.focus();
    test.settle();
    test.press(NamedKey::Escape, Modifiers::empty());
    assert!(one.find.is_open.get_untracked(), "Escape is for the paper with the keyboard");
}

#[test]
fn full_screen_keeps_the_keyboard() {
    let mut test = read("keyboard", vec![paper(), paper()]);
    let (one, two) = (test.readers[0].clone(), test.readers[1].clone());
    two.enter_full();
    test.settle();
    one.enter_full();
    assert!(!one.is_full() && two.is_full(), "one at a time");

    // The bar is hidden by now, and comes for the page to be typed.
    test.control("g");
    test.type_in("3");
    test.press(NamedKey::Enter, Modifiers::empty());
    assert_eq!((one.page.get_untracked(), two.page.get_untracked()), (0, 2));

    // A press on the name in the bar.
    test.window.pointer_move(200.0, 5.0);
    test.window.click(200.0, 30.0);
    test.settle();
    test.press(NamedKey::Home, Modifiers::empty());
    assert_eq!(two.page.get_untracked(), 0);
    test.control("g");
    test.press(NamedKey::Escape, Modifiers::empty());
    assert!(two.is_full(), "the first Escape leaves the field");
    test.press(NamedKey::Escape, Modifiers::empty());
    assert!(!two.is_full());
}

#[test]
fn tab_stays_in_full_screen_and_space_presses_what_it_is_on() {
    let mut test = read("tab", vec![paper(), paper()]);
    let (one, two) = (test.readers[0].clone(), test.readers[1].clone());
    let space = |test: &mut Test| {
        test.window.key_press(Key::Character(" ".into()), Code::Space, Modifiers::empty());
        test.settle();
    };
    // The other pages come first, then the buttons of the menu.
    one.toggle_panel(Panel::Menu);
    test.settle();
    test.press(NamedKey::Tab, Modifiers::empty());
    test.press(NamedKey::Tab, Modifiers::empty());
    space(&mut test);
    assert!(one.offset().y < 20.0 && one.place().fit != Fit::Width, "it zooms and does not scroll");
    one.panel.set(None);
    one.focus();
    test.settle();
    space(&mut test);
    assert!(one.offset().y > 100.0);
    test.control("f");
    test.type_in("theorem");
    assert_eq!(one.find.position().1, 1, "a field gets the keyboard after Tab was used");
    test.press(NamedKey::Escape, Modifiers::empty());

    // Behind the full screen lie the buttons of this menu.
    two.toggle_panel(Panel::Menu);
    for tabs in 1..18 {
        one.enter_full();
        test.settle();
        for _ in 0..tabs {
            test.press(NamedKey::Tab, Modifiers::empty());
        }
        test.press(NamedKey::F11, Modifiers::empty());
        assert!(!one.is_full(), "after {tabs}");
    }
}

#[test]
fn a_field_that_went_or_passed_the_keyboard_on_does_not_hold_the_keys() {
    let mut test = read("fields", vec![paper()]);
    let reader = test.reader();
    test.control("g");
    test.control("f");
    test.type_in("least period");
    test.settle();
    assert_eq!(reader.find.position(), (Some(1), 2));
    test.press(NamedKey::Enter, Modifiers::empty());
    assert_eq!((reader.find.position(), test.page()), ((Some(2), 2), 2));
    test.press(NamedKey::ArrowLeft, Modifiers::ALT);
    assert_eq!(test.page(), 1, "back works from the field as well");

    test.press(NamedKey::F11, Modifiers::empty());
    test.control("f");
    test.press(NamedKey::F11, Modifiers::empty());
    assert!(!reader.is_full());
    test.press(NamedKey::End, Modifiers::empty());
    assert_eq!(test.page(), 4);
}

#[test]
fn full_screen_does_not_search_again() {
    let mut test = read("again-full", vec![paper()]);
    let reader = test.reader();
    test.control("f");
    test.type_in("least period");
    test.settle();
    reader.go_to_page(3);
    test.settle();
    let history = reader.history.get_untracked().can_go_forward();
    test.press(NamedKey::F11, Modifiers::empty());
    test.settle();
    assert_eq!((test.page(), reader.find.position().1), (4, 2));
    assert_eq!(reader.history.get_untracked().can_go_forward(), history);
}

#[test]
fn a_double_click_on_a_link_that_leads_nowhere_else_does_not_go_back() {
    struct Source(Cell<usize>);
    impl Host for Source {
        fn double_click(&self, _document: &Document, _page: usize, _x: f64, _y: f64) -> bool {
            self.0.set(self.0.get() + 1);
            true
        }

        fn reveals(&self) -> bool {
            true
        }
    }
    let mut test = read("double", vec![paper()]);
    let (reader, host) = (test.reader(), Rc::new(Source(Cell::new(0))));
    reader.set_host(host.clone());
    reader.go_to_page(3);
    test.settle();
    // The link of the last page leads to that page.
    let place = reader.place();
    let at = test.on_screen(3, 706.0, 100.0);
    test.window.double_click(at.x, at.y);
    test.settle();
    assert_eq!((reader.place(), host.0.get()), (place, 1));
    assert!(reader.history.get_untracked().can_go_back());
}

#[test]
fn a_double_click_means_the_pages_of_its_first_click() {
    let mut test = read("between", vec![paper()]);
    let (reader, host) = (test.reader(), Rc::new(Asked(RefCell::default())));
    reader.set_host(host.clone());
    let first = reader.shown.get_untracked().unwrap().document.clone();
    let at = test.on_screen(0, 73.0, 86.0);
    test.window.click(at.x, at.y);
    let next = test.bring_at_once([paper(), b"% changed\n".to_vec()].concat());
    test.window.click(at.x, at.y);
    assert_eq!(*host.0.borrow(), [Arc::as_ptr(&first)]);
    // Later it is about the pages that are there then.
    test.settle();
    test.window.double_click(at.x, at.y);
    assert_eq!(host.0.borrow()[1], Arc::as_ptr(&next));
}

#[test]
fn a_link_is_not_followed_when_its_pages_go_before_the_release() {
    let mut test = read("held-link", vec![paper()]);
    let (reader, host) = (test.reader(), Rc::new(Asked(RefCell::default())));
    reader.set_host(host.clone());
    let first = reader.shown.get_untracked().unwrap().document.clone();
    let at = test.on_screen(0, 80.0, 86.0);
    test.window.pointer_down(at.x, at.y);
    test.bring_at_once([paper(), b"% changed\n".to_vec()].concat());
    test.window.pointer_up(at.x, at.y);
    assert!(!reader.history.get_untracked().can_go_back());
    test.window.click(at.x, at.y);
    assert_eq!(*host.0.borrow(), [Arc::as_ptr(&first)]);
}

#[test]
fn a_double_click_on_a_link_means_the_pages_the_link_was_in() {
    let mut test = read("swapped-link", vec![paper()]);
    let (reader, host) = (test.reader(), Rc::new(Asked(RefCell::default())));
    reader.set_host(host.clone());
    let (first, place) = (reader.shown.get_untracked().unwrap().document.clone(), reader.place());
    let at = test.on_screen(0, 80.0, 86.0);
    test.window.click(at.x, at.y);
    test.bring_at_once([paper(), b"% changed\n".to_vec()].concat());
    test.window.click(at.x, at.y);
    assert_eq!(*host.0.borrow(), [Arc::as_ptr(&first)]);
    test.settle();
    assert_eq!(reader.place(), place);
}

#[test]
fn a_drag_does_not_go_on_in_another_version() {
    let mut test = read("version", vec![paper()]);
    let reader = test.reader();
    let (from, to) = (test.on_screen(0, 73.0, 86.0), test.on_screen(0, 150.0, 86.0));
    test.window.pointer_down(from.x, from.y);
    test.window.pointer_move((from.x + to.x) / 2.0, to.y);
    let next = Arc::new(Document::open([paper(), b"% changed\n".to_vec()].concat()).unwrap());
    reader.bring(next.clone());
    test.wait_until(|| {
        reader.shown.with_untracked(|shown| shown.as_ref().is_some_and(|shown| Arc::ptr_eq(&shown.document, &next)))
    });
    test.window.pointer_move(to.x, to.y);
    test.window.pointer_up(to.x, to.y);
    test.settle();
    assert!(reader.selected().is_none());
}

#[test]
fn a_page_of_any_size_can_be_shown_and_a_name_tree_may_lead_back() {
    let mut test = read("hostile", vec![paper()]);
    let reader = test.reader();
    let page = |size: &str| format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {size}] >>");
    let (large, long, vast) = (page("1000000 1000000"), page("1000000 2"), page("9e30 9e30"));
    let document = pdf_from(&[
        "<< /Type /Catalog /Pages 2 0 R /Names << /Dests 6 0 R >> >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
        &large,
        &long,
        &vast,
        "<< /Kids [6 0 R 6 0 R 6 0 R] >>",
    ]);
    let next = Arc::new(Document::open(document).unwrap());
    reader.bring(next.clone());
    test.wait_until(|| {
        reader.shown.with_untracked(|shown| shown.as_ref().is_some_and(|shown| Arc::ptr_eq(&shown.document, &next)))
    });
    for fit in [Fit::Page, Fit::Width, Fit::Zoom(5.0)] {
        reader.set_fit(fit);
        test.settle();
        test.press(NamedKey::End, Modifiers::empty());
        test.press(NamedKey::Home, Modifiers::empty());
    }
}

#[test]
fn a_path_is_only_read() {
    let test = read("reference", vec![paper()]);
    let path = test.folder.join("someone's.pdf");
    fs::write(&path, paper()).unwrap();
    let before = fs::read_dir(&test.folder).unwrap().count();
    let desk = test.reader().desk.clone();
    let scope = test.reader().scope;
    let reference = {
        let state = State::open(&test.folder.join("state")).unwrap();
        let keep = Keep { state, scope: library::Scope::default() };
        reference::Reference::open(scope, desk, Path::new(&path), keep)
    };
    let mut test = test;
    // It has no view, so nothing is drawn.
    test.wait_until(|| reference.reader.shown.with_untracked(Option::is_some));
    assert_eq!(fs::read(&path).unwrap(), paper());

    // Chosen again, it is read again only if it changed.
    let shown = || reference.reader.shown.get_untracked().unwrap().document.clone();
    let first = shown();
    reference.load();
    std::thread::sleep(Duration::from_millis(60));
    test.settle();
    assert!(Arc::ptr_eq(&first, &shown()));
    fs::write(&path, [paper(), b"% changed\n".to_vec()].concat()).unwrap();
    reference.load();
    test.wait_until(|| !Arc::ptr_eq(&first, &shown()));
    fs::write(&path, "half a fi").unwrap();
    let second = shown();
    reference.load();
    std::thread::sleep(Duration::from_millis(60));
    test.settle();
    assert!(Arc::ptr_eq(&second, &shown()), "what cannot be read changes nothing");
    let kept = fs::read_dir(&test.folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let own = ["reading.json", "state"];
    assert!(kept.filter(|name| !own.contains(&name.as_str())).count() <= before);
}

#[test]
fn a_monitor_of_another_scale_draws_the_pages_anew() {
    let mut test = read("scale", vec![paper()]);
    let reader = test.reader();
    test.settle();
    let before = reader.placement.get_untracked().scale;
    // The size stays the same in what the window counts in.
    test.window.set_scale(1.5);
    test.window.set_size(WINDOW.0, WINDOW.1);
    test.settle();
    assert_eq!(reader.device.get_untracked(), 1.5);
    assert!((reader.placement.get_untracked().scale - before).abs() < 0.01);
}

/// Pieces are asked for faster than they are drawn when an arrow key is held.
#[test]
fn a_document_is_let_go_of_though_pieces_of_it_were_never_drawn() {
    let mut test = read("overtaken", vec![paper()]);
    let reader = test.reader();
    let old = Arc::downgrade(&reader.shown.get_untracked().unwrap().document);
    let drawn = Rc::new(Cell::new(0));
    for _ in 0..5 {
        let shown = reader.shown.get_untracked().unwrap();
        let place = peek::Place::Target(shown.document.links(0)[0].target);
        let drawn = drawn.clone();
        reader.draw_piece(&shown, place, Size::new(400.0, 200.0), move |_, _| drawn.set(drawn.get() + 1));
    }
    let count = drawn.clone();
    test.wait_until(|| count.get() == 2);
    reader.bring(Arc::new(Document::open(paper()).unwrap()));
    let is_gone = old.clone();
    test.wait_until(move || is_gone.strong_count() == 0);
    assert_eq!(drawn.get(), 2, "the first one, and the last one that was wanted");
}
