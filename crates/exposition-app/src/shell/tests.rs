//! The panes and the keyboard as a whole, in a window without a screen.

use std::fs;

use floem::accessibility::tree_update;
use floem::event::Event;
use floem::headless::HeadlessHarness;
use floem::ui_events::keyboard::Code;
use tempfile::TempDir;

use super::*;

mod bibliography;
mod citing;
mod closing;
mod documents;
mod outside;
mod pace;
mod past;
mod projects;
mod strip;
mod typesetting;
mod typst;

const PAPER: &str = "\\documentclass{article}\n\\begin{document}\nFirst passage.\n\nSecond passage.\n\\end{document}\n";

struct Test {
    window: HeadlessHarness,
    shell: Rc<Shell>,
    paper: PathBuf,
    folder: TempDir,
}

fn open() -> Test {
    open_with(PAPER)
}

fn open_with(text: &str) -> Test {
    let folder = tempfile::tempdir().unwrap();
    let paper = folder.path().join("main.tex");
    fs::write(&paper, text).unwrap();
    let state = State::open(&folder.path().join("state")).unwrap();
    window(folder, state, Some(paper))
}

/// A window, with this open if there is anything to open.
fn window(folder: TempDir, state: Arc<State>, path: Option<PathBuf>) -> Test {
    let made: Rc<RefCell<Option<Rc<Shell>>>> = Rc::default();
    let (keep, opened) = (made.clone(), path.clone());
    let window = HeadlessHarness::open(
        move |_| {
            let preferences = Preferences::in_folder(state.folder());
            let shell = Shell::new(state, preferences);
            if let Some(path) = &opened {
                shell.open(path);
            }
            *keep.borrow_mut() = Some(shell.clone());
            view(shell)
        },
        (1440.0, 900.0),
    );
    let shell = made.take().unwrap();
    let mut test = Test { window, shell, paper: path.unwrap_or_default(), folder };
    test.settle();
    test
}

impl Shell {
    /// A paper with a note that cannot be saved.
    fn unsaved_notes(&self) -> Option<Rc<Reference>> {
        self.unsaved_papers().first().cloned()
    }

    fn close_reference(self: &Rc<Self>, path: &Path) {
        self.close_document(&self.document_at(path).unwrap());
    }
}

impl Test {
    fn settle(&mut self) {
        for _ in 0..6 {
            self.window.settle().unwrap();
            self.window.advance_clock(Duration::from_millis(100));
        }
        self.window.settle().unwrap();
    }

    fn press(&mut self, key: NamedKey) {
        // Floem tells by the code whether a button is pressed.
        let code = match key {
            NamedKey::Enter => Code::Enter,
            NamedKey::Tab => Code::Tab,
            _ => Code::Unidentified,
        };
        self.window.key_press(Key::Named(key), code, Modifiers::empty());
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

    fn session(&self) -> Rc<Session> {
        Effect::untrack(|| self.shell.session()).unwrap()
    }

    fn text(&self) -> String {
        self.session().paper.text().to_string()
    }

    fn draft(&self) -> String {
        self.session().conversation.draft_text()
    }

    fn focus(&mut self, region: Region) {
        self.shell.focus(region);
        self.settle();
    }
}

#[test]
fn stepping_through_the_regions_skips_the_hidden_ones() {
    use Region::*;
    let shown = |region| !matches!(region, InfoView | Lemma);
    let walk = |from, forward| next_region(from, forward, shown);
    assert_eq!([walk(None, true), walk(None, false)], [Some(Files), Some(Pages)]);
    assert_eq!([walk(Some(Tabs), true), walk(Some(Pages), true)], [Some(Pages), Some(Files)]);
    assert_eq!([walk(Some(Pages), false), walk(Some(Files), false)], [Some(Tabs), Some(Pages)]);
    // From a region that was hidden meanwhile, and with nothing to go to.
    assert_eq!(walk(Some(Lemma), true), Some(Pages));
    assert_eq!(next_region(Some(Tabs), true, |_| false), None);
}

#[test]
fn no_order_of_the_controls_leaves_the_window_empty() {
    let test = open();
    let shell = &test.shell;
    let controls: [fn(&Rc<Shell>); 7] = [
        Shell::toggle_files,
        Shell::toggle_pages,
        Shell::toggle_dock,
        Shell::toggle_lemma_expanded,
        Shell::toggle_settings,
        Shell::reset_layout,
        |shell| shell.panes.show(None),
    ];
    for order in 0..controls.len().pow(4) {
        shell.reset_layout();
        shell.panes.settings.set(false);
        for place in 0..4 {
            controls[order / controls.len().pow(place) % controls.len()](shell);
            Effect::untrack(|| {
                assert!(shell.tabs_show() || shell.lemma_shows(), "order {order}");
                assert!(!shell.panes.settings.get() || shell.tabs_show(), "Settings are out of sight in order {order}");
            });
        }
    }
}

#[test]
fn what_is_typed_after_settings_goes_where_the_caret_was() {
    let mut test = open();
    test.focus(Region::Tabs);
    test.control(",");
    assert!(test.shell.panes.settings.get_untracked());
    test.type_in("lost");
    assert_eq!(test.text(), PAPER);
    test.press(NamedKey::Escape);
    test.type_in("x");
    assert_eq!(test.text(), format!("x{PAPER}"));
    test.control("z");
    assert_eq!(test.text(), PAPER);

    test.focus(Region::Lemma);
    test.control("j");
    test.type_in("a draft");
    test.control(",");
    test.press(NamedKey::Enter);
    test.press(NamedKey::Escape);
    test.control(",");
    test.press(NamedKey::Escape);
    test.type_in("!");
    assert_eq!(test.draft(), "a draft!");
    assert!(!test.session().conversation.busy.get_untracked());
    assert_eq!(test.text(), PAPER);
}

#[test]
fn undo_reaches_only_a_document_that_can_be_seen() {
    let mut test = open();
    test.focus(Region::Tabs);
    test.type_in("x");
    test.control("e");
    test.control("z");
    test.focus(Region::Pages);
    test.control("z");
    assert_eq!(test.text(), format!("x{PAPER}"));
    test.control("e");
    test.control("z");
    assert_eq!(test.text(), PAPER);
}

#[test]
fn a_new_look_keeps_the_caret_and_the_undo_history() {
    let mut test = open();
    test.focus(Region::Tabs);
    test.type_in("ab");
    theme::set_code_size(18);
    theme::set_appearance(theme::Appearance::Light);
    test.settle();
    test.type_in("c");
    assert_eq!(test.text(), format!("abc{PAPER}"));
    while test.text() != PAPER {
        test.control("z");
        assert!(test.text().len() >= PAPER.len());
    }
}

#[test]
fn a_reveal_or_settings_change_nothing_that_is_remembered() {
    let mut test = open();
    test.control("e");
    let before = test.shell.panes.layout.get_untracked();
    test.session().reveal_line(None, 3, None);
    test.settle();
    assert!(Effect::untrack(|| test.shell.tabs_show()));
    test.control(",");
    test.press(NamedKey::Escape);
    test.window.set_size(980.0, 620.0);
    test.settle();
    test.window.set_size(1440.0, 900.0);
    test.settle();
    assert_eq!(test.shell.panes.layout.get_untracked(), before);
    let kept = Preferences::in_folder(&test.folder.path().join("state"));
    assert_eq!(kept.arrangement(&Owner::Paper(test.paper.clone())), Some(before));
    assert_eq!(test.text(), PAPER);
}

#[test]
fn the_view_menu_gives_the_keyboard_back_however_it_is_closed() {
    let mut test = open();
    test.focus(Region::Tabs);
    let mut typed = String::new();
    let ways: [fn(&mut Test); 4] = [
        |test| test.press(NamedKey::Escape),
        |test| {
            test.window.click(700.0, 600.0);
            test.settle();
        },
        |test| test.control("s"),
        |test| test.control("b"),
    ];
    for (letter, close) in ["a", "b", "c", "d"].into_iter().zip(ways) {
        test.shell.toggle_menu();
        test.settle();
        assert!(!has_caret());
        close(&mut test);
        assert!(test.shell.frame.popup.with_untracked(Option::is_none));
        test.type_in(letter);
        typed += letter;
        assert_eq!(test.text(), format!("{typed}{PAPER}"));
    }
}

#[test]
fn the_tab_key_stays_in_an_open_menu() {
    let mut test = open();
    test.shell.toggle_menu();
    test.settle();
    let focus = |test: &Test| tree_update(test.window.root_id()).focus;
    let first = focus(&test);
    test.press(NamedKey::ArrowUp);
    assert_ne!(focus(&test), first);
    test.press(NamedKey::Tab);
    assert_eq!(focus(&test), first, "after the last row");
}

#[test]
fn closing_settings_leaves_the_keyboard_in_a_pane_that_was_chosen_since() {
    let mut test = open();
    test.focus(Region::Tabs);
    test.shell.toggle_dock();
    test.settle();
    test.focus(Region::Tabs);
    test.control(",");
    test.focus(Region::Lemma);
    test.type_in("one");
    test.press(NamedKey::Escape);
    assert!(!test.shell.panes.settings.get_untracked());
    test.type_in("two");
    assert_eq!((test.draft(), test.text()), ("onetwo".into(), PAPER.into()));
}

#[test]
fn an_enter_that_is_still_held_sends_no_draft() {
    let mut test = open();
    test.control("j");
    test.type_in("a draft");
    let held = KeyboardEvent { key: Key::Named(NamedKey::Enter), repeat: true, ..KeyboardEvent::default() };
    test.window.dispatch_event(Event::Key(held.into()));
    test.settle();
    assert_eq!(test.draft(), "a draft");
}

#[test]
fn a_divider_that_cannot_move_forgets_nothing() {
    let mut test = open();
    test.shell.panes.layout.update(|layout| layout.files_width = 420.0);
    test.window.set_size(980.0, 620.0);
    test.settle();
    let squeezed = Effect::untrack(|| test.shell.columns().files);
    assert!(squeezed < 420.0);
    let drag = |test: &mut Test, from: f64, to: f64| {
        test.window.pointer_down(from, 300.0);
        test.window.pointer_move(to, 300.0);
        test.window.pointer_up(to, 300.0);
        test.settle();
    };
    let divider = theme::GAP * 1.5 + squeezed;
    drag(&mut test, divider, divider + 60.0);
    assert_eq!(test.shell.panes.layout.get_untracked().files_width, 420.0);
    drag(&mut test, divider, divider - 30.0);
    assert_eq!(test.shell.panes.layout.get_untracked().files_width, squeezed - 30.0);
}

/// A window that is minimized has no size, and so its text wraps at every letter.
#[test]
fn a_window_that_is_minimized_comes_back_to_the_same_lines() {
    let paragraph = "A familiar argument shows that a continuous function attains its bounds. ".repeat(4);
    let mut test = open_with(&format!("{paragraph}\n\n").repeat(60));
    let source = test.session().source.clone();
    test.window.click(500.0, 400.0);
    for lines in [0.0, 5.0, 40.0] {
        test.window.scroll_lines(500.0, 400.0, 0.0, -lines);
        test.settle();
        let before = source.first_in_view();
        test.window.set_size(0.0, 0.0);
        test.settle();
        test.window.set_size(1440.0, 900.0);
        test.settle();
        assert_eq!(source.first_in_view(), before, "{lines} lines further");
    }
}

#[test]
fn a_divider_leaves_the_keyboard_where_it_was() {
    let mut test = open();
    test.focus(Region::Tabs);
    let divider = theme::GAP * 1.5 + Effect::untrack(|| test.shell.columns().files);
    test.window.pointer_down(divider, 300.0);
    test.window.pointer_move(divider + 20.0, 300.0);
    test.settle();
    test.type_in("a");
    test.window.pointer_up(divider + 20.0, 300.0);
    test.settle();
    test.type_in("b");
    assert_eq!(test.text(), format!("ab{PAPER}"));
    // A list has no caret, and the arrow keys are for it.
    test.focus(Region::Files);
    let list = test.shell.stops.borrow()[&Region::Files];
    assert!(test.window.is_focused(list));
    test.window.click(divider + 20.0, 300.0);
    test.settle();
    assert!(test.window.is_focused(list));
}

#[test]
fn an_edit_leaves_the_text_where_it_is() {
    let paragraph =
        "A familiar argument shows that a continuous function on a compact set attains its bounds. ".repeat(4);
    let text = format!("{paragraph}\n\n").repeat(60);
    let mut test = open_with(&text);
    let source = test.session().source.clone();
    for _ in 0..12 {
        test.window.scroll_lines(500.0, 400.0, 0.0, -9.0);
        test.settle();
    }
    test.window.click(500.0, 400.0);
    test.settle();
    let before = source.first_in_view();
    assert!(before.0 > text.len() / 8, "the source is scrolled: {before:?}");
    // Looked at before the next frame as well.
    test.window.type_text("a");
    assert_eq!(source.first_in_view(), before);
    test.type_in("b");
    assert_eq!(source.first_in_view(), before);
    test.window.scroll_lines(500.0, 400.0, 0.0, -3.0);
    test.settle();
    let later = source.first_in_view();
    test.type_in("c");
    assert_eq!(source.first_in_view(), later);
    test.control("z");
    assert_eq!(source.first_in_view(), later);

    // The caret is followed out of the view, and no further.
    for _ in 0..40 {
        test.press(NamedKey::Enter);
    }
    let caret = source.caret_in_view();
    assert!((0.8..1.0).contains(&caret), "the caret is at {caret} of the view");
}
