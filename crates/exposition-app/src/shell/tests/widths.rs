//! What a text shows when its place gets another size: the same lines from its top on, each beside its number and
//! from its first letter, and the caret if that could be seen.

use std::collections::HashMap;

use floem::ViewId;
use floem::kurbo::Point;
use floem::paint::PaintEntry;
use floem::views::editor::Editor;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::selection::Selection;
use xvc_core::Side;

use super::projects::{Desk, desk};
use super::*;

/// They all have a line that wraps at its beginning, where the caret is until somebody clicks.
const KINDS: [&str; 3] = ["long.tex", "long.typ", "Long.lean"];
const ROW: f64 = 20.0;
/// So wide is the bar at the side of a text.
const BAR: f64 = 6.0;
const LETTER: f64 = 7.6;

/// Lines that begin with their number, and of which some wrap. Every word is made of digits and is there only once,
/// so a row on the screen says where in the text it is.
fn long(lines: usize) -> String {
    let line = |line: usize| {
        let count = if (2..=10).contains(&line) { 3 } else { (line * 7) % 29 + 3 };
        let words = (1..=count).map(|word| format!(" {line:04}{word:02}"));
        format!("{line}{}\n", words.collect::<String>())
    };
    (1..=lines).map(line).collect()
}

/// A row as it is painted: where it begins in the text, and how far below the top of the view.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    at: usize,
    y: f64,
    /// How far its first letter begins from the left, and its last one from the right.
    sides: (f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
struct Page {
    rows: Vec<Row>,
    height: f64,
}

impl Page {
    fn top(&self) -> Row {
        *self.rows.iter().find(|row| row.y + ROW > 0.5).unwrap()
    }

    /// The row that this part of the text is in.
    fn row_of(&self, at: usize) -> Option<Row> {
        self.rows
            .iter()
            .rfind(|row| row.at <= at)
            .copied()
            .filter(|row| row.y > -0.5 && row.y + ROW < self.height + 0.5)
    }

    /// Whether it begins where another one did, with rows of another length.
    fn assert_begins_as(&self, other: &Page, when: &str) {
        let (top, at) = (self.top(), other.top());
        let next = self.rows.iter().find(|row| row.at > top.at).unwrap();
        let is_same = (top.at..next.at).contains(&at.at) && (top.y - at.y).abs() < 0.5;
        assert!(is_same, "{when}: {top:?} at the top, and not {at:?}");
    }
}

/// The letters that a view paints, row by row.
fn letters(desk: &mut Desk, view: ViewId) -> Vec<(f64, Vec<(f64, u32)>)> {
    let record = desk.test.window.paint_record();
    let mut rows: Vec<(f64, Vec<(f64, u32)>)> = Vec::new();
    for entry in record.draws_of(view) {
        let PaintEntry::Glyphs { glyphs, .. } = entry else { continue };
        for glyph in glyphs {
            let (y, letter) = (glyph.baseline.y, (glyph.baseline.x, glyph.id));
            match rows.iter_mut().find(|row| (row.0 - y).abs() < 1.0) {
                Some(row) => row.1.push(letter),
                None => rows.push((y, vec![letter])),
            }
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.iter_mut().for_each(|row| row.1.sort_by(|a, b| a.0.total_cmp(&b.0)));
    rows
}

/// A window with a long text in front of another one.
struct Sheet {
    desk: Desk,
    name: &'static str,
    text: String,
    /// The digits, by the shapes that stand for them.
    digits: HashMap<u32, char>,
}

impl Sheet {
    fn new(name: &'static str, lines: usize) -> Self {
        let mut desk = desk();
        let (book, text) = (desk.book("Book"), long(lines));
        fs::write(book.join(name), &text).unwrap();
        desk.open(&book.join("main.tex"));
        desk.open(&book.join(name));
        let mut sheet = Self { desk, name, text, digits: HashMap::new() };
        let (_, gutter) = sheet.views();
        for (index, (_, number)) in letters(&mut sheet.desk, gutter).into_iter().enumerate() {
            let digits = (index + 1).to_string();
            sheet.digits.extend(number.into_iter().zip(digits.chars()).map(|((_, shape), digit)| (shape, digit)));
        }
        assert_eq!(sheet.digits.len(), 10);
        sheet
    }

    /// The same, scrolled down to where lines wrapped above, and with the caret in this row or at the beginning.
    fn scrolled(name: &'static str, clicked: Option<usize>) -> Self {
        let mut sheet = Self::new(name, 400);
        sheet.scroll();
        if let Some(row) = clicked {
            sheet.click(row, 60.0);
        }
        sheet
    }

    /// Too narrow for all that was in view when somebody clicked near its foot, so the text gave way to its caret.
    fn gave_way(name: &'static str) -> Self {
        let mut sheet = Self::scrolled(name, None);
        sheet.turn();
        let last = sheet.page().rows.iter().filter(|row| row.y > -0.5).count() - 3;
        sheet.click(last, 60.0);
        let before = sheet.page().top();
        assert!(sheet.turn().top().at > before.at + 500, "{name} did not give way");
        sheet
    }

    fn scroll(&mut self) {
        let place = self.desk.pane(self.name).center();
        for _ in 0..2 {
            self.desk.test.window.scroll_lines(place.x, place.y, 0.0, -9.0);
            self.desk.test.settle();
        }
    }

    fn write(&mut self, text: &str) {
        self.desk.test.type_in(text);
        self.text = self.editor().doc().text().to_string();
    }

    /// Another program writes the file.
    fn write_from_outside(&mut self, text: String) {
        fs::write(self.desk.at("Book").join(self.name), &text).unwrap();
        self.desk.test.shell.look_again();
        let editor = self.editor();
        self.desk.until("the text follows", |_| editor.doc().text().to_string() == text);
        self.desk.test.settle();
        self.text = text;
    }

    /// The same, and somebody asks for that text.
    fn take_from_outside(&mut self, text: String) {
        let path = self.desk.at("Book").join(self.name);
        fs::write(&path, &text).unwrap();
        let source = self.desk.test.shell.sources.find(&path).map(|source| source.file.clone());
        let lean = self.desk.test.shell.lean.files.get_untracked();
        let lean = || lean.iter().find(|lean| lean.file.path() == path).unwrap().file.clone();
        source.unwrap_or_else(lean).resolve_disk_change(true);
        self.desk.test.settle();
        self.text = text;
    }

    fn go_behind_and_back(&mut self) {
        for name in ["main.tex", self.name] {
            let tab = self.desk.tab(name);
            self.desk.click(tab);
        }
    }

    fn editor(&self) -> Editor {
        let path = self.desk.at("Book").join(self.name);
        if let Some(source) = self.desk.test.shell.sources.find(&path) {
            return source.editor().unwrap();
        }
        let lean = self.desk.test.shell.lean.files.get_untracked();
        lean.into_iter().find(|lean| lean.file.path() == path).unwrap().view.editor().unwrap()
    }

    fn caret(&self) -> usize {
        self.editor().cursor.with_untracked(|cursor| cursor.offset())
    }

    /// The text itself and its numbers.
    fn views(&self) -> (ViewId, ViewId) {
        let text = self.editor().editor_view_id.get_untracked().unwrap();
        let both = text.parent().unwrap().parent().unwrap();
        (text, both.children()[0])
    }

    /// Click into a row that is in view, so far from its right end.
    fn click(&mut self, row: usize, before_end: f64) {
        let place = self.views().0.parent().unwrap().visual_rect();
        let rows = self.page().rows;
        let y = rows.iter().filter(|row| row.y > -0.5).nth(row).unwrap().y;
        self.desk.test.window.click(place.x1 - before_end, place.y0 + y + ROW / 2.0);
        self.desk.test.settle();
    }

    /// What is painted now. Numbers stand beside the lines they are of, and there is text from top to bottom.
    fn page(&mut self) -> Page {
        let (text, gutter) = self.views();
        let place = text.parent().unwrap().visual_rect();
        let (rows, numbers) = (letters(&mut self.desk, text), letters(&mut self.desk, gutter));
        let read = |letters: &[(f64, u32)]| {
            letters.iter().map(|(_, shape)| self.digits.get(shape).copied().unwrap_or(' ')).collect::<String>()
        };
        let row = |(y, letters): &(f64, Vec<(f64, u32)>)| {
            let words = read(letters);
            let at = self.text.find(words.trim_end()).unwrap_or_else(|| panic!("this is no row: {words}"));
            let beside = numbers.iter().find(|(number, _)| (number - y).abs() < 2.0).map(|(_, number)| read(number));
            let is_first = at == 0 || self.text.as_bytes()[at - 1] == b'\n';
            let number = is_first.then(|| words.split(' ').next().unwrap().to_owned());
            assert_eq!(beside, number, "beside {words}");
            // A letter stands on a line 14 below the top of its row.
            let last = letters.iter().rfind(|(_, shape)| self.digits.contains_key(shape)).unwrap().0;
            Row { at, y: y - 14.0 - place.y0, sides: (letters[0].0 - place.x0, place.x1 - last) }
        };
        let page = Page { rows: rows.iter().map(row).collect(), height: place.height() };
        let is_whole = page.rows.windows(2).all(|two| (two[1].y - two[0].y - ROW).abs() < 0.5);
        let (first, last) = (page.rows[0], *page.rows.last().unwrap());
        assert!(is_whole && first.y < 0.5 && last.y + ROW > place.height() - 0.5, "from {first:?} to {last:?}");
        page
    }

    /// The same after something was done to the window: in the first frame, and in the one that stays.
    fn after(&mut self, change: impl FnOnce(&mut Desk)) -> Page {
        change(&mut self.desk);
        let first = self.page();
        self.desk.test.settle();
        assert_eq!(self.page(), first, "it moved after the first frame");
        first
    }

    /// Show the pages or hide them, which takes width from the text or gives it back.
    fn turn(&mut self) -> Page {
        self.after(|desk| {
            desk.test.window.key_press(Key::Character("m".into()), Code::Unidentified, Modifiers::CONTROL);
        })
    }
}

#[test]
fn a_text_keeps_the_line_at_its_top_at_another_width() {
    for name in KINDS {
        for clicked in [None, Some(4)] {
            let mut sheet = Sheet::scrolled(name, clicked);
            let before = sheet.page();
            let wide = sheet.turn();
            for turn in 0..10 {
                let when = format!("{name}, {clicked:?}, turn {turn}");
                let (page, same) = (sheet.turn(), if turn % 2 == 0 { &before } else { &wide });
                page.assert_begins_as(&before, &when);
                assert_eq!(&page, same, "{when}");
                assert!(clicked.is_none() || page.row_of(sheet.caret()).is_some(), "{when}: the caret is gone");
            }
        }
    }
}

#[test]
fn a_text_stands_still_at_its_top_while_a_gap_beside_it_is_dragged() {
    for name in KINDS {
        for clicked in [false, true] {
            let mut sheet = Sheet::new(name, 400);
            sheet.desk.test.control("m");
            sheet.desk.split("main.tex", name, Side::Left);
            sheet.scroll();
            if clicked {
                sheet.click(2, 60.0);
            }
            let (before, pane) = (sheet.page(), sheet.desk.pane(name));
            let (mut x, y) = (pane.x0 - theme::GAP / 2.0, pane.center().y);
            sheet.desk.test.window.pointer_down(x, y);
            for step in 0..60 {
                x += if step < 30 { 7.0 } else { -9.0 };
                sheet.desk.test.window.pointer_move(x, y);
                sheet.page().assert_begins_as(&before, &format!("{name}, step {step}"));
                // Some steps come before the next frame, and some later.
                if step % 3 == 0 {
                    sheet.desk.test.settle();
                    sheet.page().assert_begins_as(&before, &format!("{name}, after step {step}"));
                }
            }
            assert!(sheet.desk.pane(name).x0 < pane.x0 - 40.0, "the gap was moved");
            sheet.after(|desk| desk.test.window.pointer_up(x, y)).assert_begins_as(&before, name);
        }
    }
}

#[test]
fn a_text_behind_another_keeps_the_line_at_its_top_too() {
    for name in KINDS {
        for clicked in [None, Some(4)] {
            let mut sheet = Sheet::scrolled(name, clicked);
            let before = sheet.page();
            let turn_behind = |sheet: &mut Sheet| {
                let other = sheet.desk.tab("main.tex");
                sheet.desk.click(other);
                sheet.desk.test.control("m");
                let tab = sheet.desk.tab(name);
                sheet.after(|desk| desk.test.window.click(tab.x, tab.y))
            };
            let wide = turn_behind(&mut sheet);
            assert_ne!(wide.rows, before.rows);
            wide.assert_begins_as(&before, name);
            assert_eq!(turn_behind(&mut sheet), before, "{name}, {clicked:?}");
        }
    }
}

#[test]
fn a_caret_that_could_be_seen_can_be_seen_at_another_width() {
    for name in KINDS {
        // In the last row of a wide text, which is far below the last one of a narrow text.
        let mut sheet = Sheet::scrolled(name, None);
        sheet.turn();
        let last = sheet.page().rows.iter().filter(|row| row.y > -0.5).count() - 3;
        sheet.click(last, 60.0);
        let before = sheet.page();
        let narrow = sheet.turn();
        assert!(narrow.row_of(sheet.caret()).is_some(), "{name}: the caret is gone");
        assert_eq!(sheet.turn(), before, "{name}");
        assert_eq!(sheet.turn(), narrow, "{name}");
        // What is written goes on there.
        sheet.after(|desk| desk.test.window.type_text(" "));
        assert!(sheet.page().row_of(sheet.caret()).is_some(), "{name}: the caret is gone");
    }
}

#[test]
fn a_text_that_gave_way_to_its_caret_stays_there_for_who_goes_on() {
    type Deed = (&'static str, fn(&mut Sheet));
    let deeds: [Deed; 5] = [
        ("a letter", |sheet| sheet.write("7")),
        ("another height", |sheet| {
            sheet.desk.test.window.set_size(1440.0, 896.0);
            sheet.desk.test.settle();
        }),
        ("another tab and back", Sheet::go_behind_and_back),
        ("another theme", |sheet| {
            for appearance in [theme::Appearance::Dark, theme::Appearance::Light] {
                theme::set_appearance(appearance);
                sheet.desk.test.settle();
            }
        }),
        ("another program", |sheet| sheet.write_from_outside(format!("{}The end.\n", sheet.text))),
    ];
    for name in KINDS {
        for (what, deed) in deeds {
            let mut sheet = Sheet::gave_way(name);
            sheet.click(5, 60.0);
            let before = sheet.page().top();
            deed(&mut sheet);
            assert_eq!(sheet.page().top(), before, "{name}, {what}");
        }
        // After writing where the caret was, too.
        let mut sheet = Sheet::gave_way(name);
        sheet.write("7");
        sheet.click(5, 60.0);
        let before = sheet.page().top();
        sheet.write("7");
        assert_eq!(sheet.page().top(), before, "{name}, a letter here and one there");
        // Nobody clicked, and the caret goes along with its text.
        for write in [Sheet::write_from_outside, Sheet::take_from_outside] {
            let mut sheet = Sheet::gave_way(name);
            let (before, caret) = (sheet.page().top(), sheet.caret());
            let text = sheet.text.replacen("\n2 ", "\n2 777777 ", 1);
            write(&mut sheet, text);
            let after = sheet.page().top();
            assert_eq!((after.at, after.y, sheet.caret()), (before.at + 7, before.y, caret + 7), "{name}, above it");
        }
    }
}

#[test]
fn a_text_that_gave_way_to_its_caret_begins_there_again() {
    // Lean files do not come back with their project.
    for name in &KINDS[..2] {
        let mut sheet = Sheet::gave_way(name);
        let before = sheet.page();
        let Sheet { desk, text, digits, .. } = sheet;
        let mut desk = desk.again();
        desk.open(&desk.at("Book"));
        sheet = Sheet { desk, name, text, digits };
        assert_eq!(sheet.page(), before, "{name}, in another window");
    }
    // One that is another as a whole is read anew.
    for name in KINDS {
        let mut sheet = Sheet::gave_way(name);
        let (before, first) = (sheet.page(), sheet.editor());
        fs::write(sheet.desk.at("Book").join(name), sheet.text.replace('\n', "\r\n")).unwrap();
        sheet.desk.test.shell.look_again();
        sheet.desk.until("it is read anew", |_| !crate::source::is_there(&first));
        sheet.desk.test.settle();
        assert_eq!(sheet.page(), before, "{name}, read anew");
    }
}

#[test]
fn a_caret_in_a_row_that_is_cut_moves_nothing_at_another_size() {
    for name in KINDS {
        for at_foot in [false, true] {
            let mut sheet = Sheet::scrolled(name, Some(8));
            let caret = sheet.caret();
            let y = |page: &Page| page.rows.iter().rfind(|row| row.at <= caret).unwrap().y;
            let (page, place) = (sheet.page(), sheet.desk.pane(name).center());
            // Six pixels of its row are out of sight.
            let to = if at_foot { page.height - ROW + 6.0 } else { -6.0 };
            sheet.desk.test.window.scroll_lines(place.x, place.y, 0.0, ((to - y(&page)) / 40.0) as f32);
            sheet.desk.test.settle();
            let before = sheet.page();
            assert!((y(&before) - to).abs() < 0.1, "{name}: {} and not {to}", y(&before));
            for height in [905.0, 880.0, 850.0, 900.0] {
                let when = format!("{name}, {height} high, at the foot {at_foot}");
                let page = sheet.after(|desk| _ = desk.test.window.set_size(1440.0, height));
                if at_foot && height < 900.0 {
                    assert!((y(&page) - (page.height - ROW + 6.0)).abs() < 0.1, "{when}: {}", y(&page));
                } else {
                    let count = page.rows.len().min(before.rows.len());
                    assert_eq!(page.rows[..count], before.rows[..count], "{when}");
                }
            }
            let wide = sheet.turn();
            assert!(y(&wide) > -6.1 && y(&wide) < wide.height - ROW + 6.1, "{name}: {}", y(&wide));
            assert_eq!(sheet.turn(), before, "{name}, at the foot {at_foot}");
        }
    }
}

#[test]
fn the_wheel_turns_a_text_that_is_about_to_go_back() {
    for name in KINDS {
        let mut sheet = Sheet::scrolled(name, Some(4));
        let (before, place) = (sheet.page().top(), sheet.desk.pane(name).center());
        // Before the next frame, which looks after the place once more.
        let turned = sheet.after(|desk| {
            desk.test.window.set_size(1400.0, 900.0);
            desk.test.window.scroll_lines(place.x, place.y, 0.0, -9.0);
        });
        assert!(turned.top().at > before.at + 500, "{name}: {:?} after {before:?}", turned.top());
        let page = sheet.after(|desk| _ = desk.test.window.set_size(1440.0, 900.0));
        page.assert_begins_as(&turned, name);
        let (other, tab) = (sheet.desk.tab("main.tex"), sheet.desk.tab(name));
        sheet.desk.click(other);
        let turned = sheet.after(|desk| {
            desk.test.window.click(tab.x, tab.y);
            desk.test.window.scroll_lines(place.x, place.y, 0.0, -9.0);
        });
        assert!(turned.top().at > page.top().at + 500, "{name}: {:?} after {:?}", turned.top(), page.top());
    }
}

#[test]
fn another_height_alone_moves_nothing() {
    for name in KINDS {
        for row in [0, 1, 5, 12, 13, 14, 36, 37, 38] {
            let mut sheet = Sheet::scrolled(name, None);
            let rows = sheet.page().rows.iter().filter(|row| row.y > -0.5).count();
            if row >= rows - 1 {
                continue;
            }
            sheet.click(row, 60.0);
            let before = sheet.page();
            for height in [899.0, 893.0, 870.0, 700.0, 903.0, 900.0] {
                let when = format!("{name}, {height} high, caret in row {row}");
                let page = sheet.after(|desk| _ = desk.test.window.set_size(1440.0, height));
                let caret = before.row_of(sheet.caret()).unwrap();
                if caret.y + ROW < page.height {
                    let count = page.rows.len().min(before.rows.len());
                    assert_eq!(page.rows[..count], before.rows[..count], "{when}");
                } else {
                    // Only as far as the caret needs.
                    assert_eq!(page.row_of(caret.at).map(|row| row.y + ROW), Some(page.height), "{when}");
                }
            }
        }
    }
}

#[test]
fn a_text_begins_at_its_first_letters_and_ends_before_the_bar_at_any_width() {
    for name in KINDS {
        let mut sheet = Sheet::scrolled(name, None);
        // At the end of a full row, which Floem goes along with.
        let rows: Vec<_> = sheet.page().rows.into_iter().filter(|row| row.y > -0.5).collect();
        let is_full = |row: &Row| rows.iter().all(|other| other.sides.1 >= row.sides.1);
        sheet.click(rows.iter().position(is_full).unwrap(), 12.0);
        for step in 1..=30 {
            let width = 1440.0 - 5.0 * f64::from(step);
            let page = sheet.after(|desk| _ = desk.test.window.set_size(width, 900.0));
            assert!(page.rows.iter().all(|row| row.sides.0 == 0.0), "{name}, {width} wide: {page:?}");
            assert!(page.rows.iter().all(|row| row.sides.1 > BAR + LETTER), "{name}, {width} wide: {page:?}");
        }
    }
}

/// The bar has a strip of its own, so that a press on the last letter of a row is not one on the bar.
#[test]
fn the_bar_is_beside_the_text_and_moves_it() {
    for name in KINDS {
        let mut sheet = Sheet::new(name, 200);
        let place = sheet.views().0.parent().unwrap().visual_rect();
        let before = sheet.page();
        sheet.desk.click(Point::new(place.x1 - BAR - 1.0, place.y0 + 300.0));
        assert_eq!(sheet.page(), before, "{name}: a press beside it");
        sheet.desk.click(Point::new(place.x1 - BAR / 2.0, place.y0 + 300.0));
        sheet.desk.test.window.advance_clock(std::time::Duration::from_millis(400));
        sheet.desk.test.settle();
        assert!(sheet.page().rows[0].at > before.rows[0].at + 500, "{name}: a press on it");
    }
}

#[test]
fn only_what_is_in_view_is_wrapped_anew() {
    let mut sheet = Sheet::new("long.tex", 5000);
    let source = sheet.desk.test.shell.sources.find(&sheet.desk.at("Book/long.tex")).unwrap();
    let there = sheet.text.find("\n2500 ").unwrap() + 1;
    source.reveal(there, there..there);
    sheet.desk.test.settle();
    let before = sheet.page();
    for step in 1..=10 {
        let width = 1440.0 - 7.0 * f64::from(step);
        sheet.after(|desk| _ = desk.test.window.set_size(width, 900.0)).assert_begins_as(&before, "far down");
        let editor = sheet.editor();
        let (state, config) = (editor.doc().cache_rev().get_untracked(), editor.config_id());
        let is_wrapped = |line: &usize| editor.lines().try_get_text_layout(state, config, *line).is_some();
        let wrapped = (0..5000).filter(is_wrapped).count();
        assert!(wrapped < 60, "{wrapped} lines");
    }
}

/// What has no gap to wrap at, as an address or a path, goes on in the next row. The text itself stays as it is.
#[test]
fn a_word_that_is_wider_than_its_pane_can_be_read_to_its_end() {
    let long: String = (0..848).map(|at| char::from(b'a' + (at % 26) as u8)).collect();
    let text =
        format!("{long}\nSee https://example.org/{}?q=1 there.\n\nshort\n{}\n", "path/".repeat(60), "ä𝔽→".repeat(90));
    for name in KINDS {
        let mut desk = desk();
        let book = desk.book("Book");
        fs::write(book.join(name), &text).unwrap();
        desk.open(&book.join("main.tex"));
        desk.open(&book.join(name));
        desk.split("main.tex", name, Side::Left);
        if name.ends_with(".lean") {
            // InfoView leaves no room for all of the rows.
            desk.test.control("i");
        }
        let mut sheet = Sheet { desk, name, text: text.clone(), digits: HashMap::new() };
        for turn in 0..4 {
            let view = sheet.views().0;
            let place = view.parent().unwrap().visual_rect();
            let rows = letters(&mut sheet.desk, view);
            for (y, row) in &rows {
                assert!(
                    row.iter().all(|(x, _)| *x > place.x0 - 0.5 && *x + LETTER <= place.x1 + 0.5),
                    "{name}, {turn}: {y}"
                );
            }
            // All of the first word can be seen, in as many rows as it takes.
            let per_row = rows[0].1.len();
            assert!((20..200).contains(&per_row), "{name}, {turn}: {per_row}");
            let first: usize = rows.iter().take(848usize.div_ceil(per_row)).map(|(_, row)| row.len()).sum();
            assert!((848..848 + 2).contains(&first), "{name}, {turn}: {first}");
            sheet.desk.test.control("m");
        }
        // The caret goes to its last letter, which is where something is written.
        let view = sheet.views().0;
        let last_row = 847 / letters(&mut sheet.desk, view)[0].1.len();
        let place = sheet.views().0.parent().unwrap().visual_rect();
        sheet.desk.click(Point::new(place.x1 - 12.0, place.y0 + (last_row as f64 + 0.5) * ROW));
        assert_eq!(sheet.caret(), 848, "{name}");
        // All of it can be selected across its rows, and what would be copied has no line break.
        let editor = sheet.editor();
        let all = Selection::region(0, 848, CursorAffinity::Backward);
        editor.cursor.set(Cursor::new(CursorMode::Insert(all), None, None));
        sheet.desk.test.settle();
        let (from, to) = editor.cursor.with_untracked(|cursor| cursor.get_selection().unwrap());
        assert_eq!(editor.doc().text().slice_to_cow(from..to), long, "{name}");
        sheet.desk.test.press(NamedKey::ArrowRight);
        assert_eq!(sheet.caret(), 848, "{name}");
        sheet.desk.test.press(NamedKey::ArrowLeft);
        assert_eq!(sheet.caret(), 847, "{name}");
        sheet.desk.test.type_in("Z");
        assert!(sheet.editor().doc().text().to_string().starts_with(&format!("{}Z", &long[..847])));
        sheet.desk.test.control("z");
        assert!(sheet.editor().doc().text().to_string() == text, "{name}");
        sheet.desk.test.control("s");
        // What is saved has no line break that was not there.
        sheet.desk.until("it is saved", |_| fs::read_to_string(book.join(name)).unwrap() == text);
    }
}
