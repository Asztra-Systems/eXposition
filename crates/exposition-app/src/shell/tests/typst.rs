//! Papers written in Typst, from the first page to the export. These need the program
//! that typesets them, `cargo build -p exposition-typst`, and fail without it.

use exposition_workspace::tex::mapping::GlyphTarget;
use exposition_workspace::tex::pdf::PdfDocument;
use exposition_workspace::tex::{Build, Effort};
use exposition_workspace::typst;

use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document;

use super::projects::{Desk, desk};
use super::typesetting::{answer, notice, order, question};
use super::*;
use crate::file::OpenFile;
use crate::names::Status;
use crate::over::Over;
use crate::paper::IS_WITHOUT_TYPST;
use crate::publish::{Order, Way};
use crate::reader::{Fit, Layout, Target};

const MAIN: &str =
    "#set page(width: 12cm, height: 9cm)\n= A paper\n#include \"chapters/one.typ\"\n#include \"chapters/two.typ\"\n";
const ONE: &str = "Nothing yet.\nDISK000 is here.\n";
const TWO: &str = "The other one.\n";

/// A test that did nothing would look like one that passed.
fn needs_typst() {
    assert!(typst::locate().is_some(), "no exposition-typst here: run `cargo build -p exposition-typst` first");
}

fn paper(files: &[(&str, &str)]) -> Desk {
    needs_typst();
    let mut desk = desk();
    desk.make(files);
    let book = desk.at("Book");
    desk.open(&book);
    desk.until("the first build ends", |desk| !is_busy(desk) && state(desk) != BuildState::NotBuilt);
    desk
}

fn book() -> Desk {
    paper(&[("Book/main.typ", MAIN), ("Book/chapters/one.typ", ONE), ("Book/chapters/two.typ", TWO)])
}

fn is_busy(desk: &Desk) -> bool {
    desk.test.session().paper.building.get_untracked()
}

fn state(desk: &Desk) -> BuildState {
    desk.test.session().paper.build_state.get_untracked()
}

fn has_pages(desk: &Desk) -> bool {
    desk.test.session().paper.build.with_untracked(Option::is_some)
}

fn build(desk: &Desk) -> Arc<Build> {
    desk.test.session().paper.build.get_untracked().expect("there are pages")
}

fn words_of(build: &Build) -> String {
    build.pages.iter().flat_map(|page| page.glyphs()).filter_map(|glyph| glyph.text.clone()).collect()
}

fn words(desk: &Desk) -> String {
    words_of(&build(desk))
}

fn file(desk: &mut Desk, name: &str) -> Rc<OpenFile> {
    let path = desk.at(name);
    desk.open(&path);
    desk.test.shell.sources.find(&path).unwrap().file.clone()
}

/// Put one text for another in the editor, and leave it to the window to save it.
fn change(file: &OpenFile, old: &str, new: &str) {
    let at = file.text().find(old).expect(old);
    let range = Selection::region(at, at + old.len(), CursorAffinity::Backward);
    file.document().edit_single(range, new, EditType::Other);
}

fn printed(pdf: &std::path::Path) -> String {
    let pages = PdfDocument::open(fs::read(pdf).unwrap()).unwrap();
    let glyphs = (0..pages.page_count()).flat_map(|page| pages.extract_glyphs(page).unwrap());
    glyphs.filter_map(|glyph| glyph.text).collect()
}

#[test]
fn the_pages_follow_the_text_on_the_screen_and_not_the_disk() {
    let mut desk = book();
    let one = file(&mut desk, "Book/chapters/one.typ");
    let mut before = "DISK000".to_owned();
    for turn in 1..=20 {
        let now = format!("LIVE{turn:03}");
        let saved = desk.read("Book/chapters/one.typ").unwrap();
        change(&one, &before, &now);
        desk.until("the pages show it", |desk| words(desk).contains(&now));
        assert!(!words(&desk).contains(&before));
        assert!(!saved.contains(&now), "it was not on disk when it was typed");
        assert_eq!(state(&desk), BuildState::Built);
        before = now;
    }
    // Two that are not saved, one of them the first thing after a new program.
    let two = file(&mut desk, "Book/chapters/two.typ");
    desk.test.session().paper.set_quitting(true);
    change(&two, "other", "second");
    desk.test.session().paper.set_quitting(false);
    change(&one, &before, "LIVE999");
    desk.until("both are there", |desk| words(desk).contains("LIVE999") && words(desk).contains("The second one"));
}

#[test]
fn a_text_that_cannot_be_typeset_keeps_the_pages_and_says_so() {
    let mut desk = book();
    let one = file(&mut desk, "Book/chapters/one.typ");
    let good = words(&desk);
    change(&one, "Nothing yet.", "Nothing $integral_0^1 yet.");
    desk.until("it is said", |desk| matches!(state(desk), BuildState::Failed(_)));
    let BuildState::Failed(errors) = state(&desk) else { unreachable!() };
    assert_eq!((errors[0].message.as_str(), errors[0].line), ("Unclosed delimiter", Some(1)));
    assert_eq!(words(&desk), good);
    let pdf = desk.at("out.pdf");
    desk.test.shell.publish(Order { to: Some(pdf.clone()), ..Order::new(Way::Pdf) });
    desk.until("it is asked", |desk| desk.test.shell.over.with_untracked(Option::is_some));
    desk.test.press(NamedKey::Escape);
    assert!(!pdf.exists());
    change(&one, "yet.", "x$ yet.");
    desk.until("it is right again", |desk| state(desk) == BuildState::Built && words(desk) != good);
    desk.test.shell.publish(Order { to: Some(pdf.clone()), ..Order::new(Way::Pdf) });
    desk.until("it is exported", |_| pdf.is_file());
    assert_eq!(printed(&pdf), words(&desk));
}

#[test]
fn a_jump_reaches_the_place_that_was_meant_or_none() {
    let mut desk = book();
    let one = file(&mut desk, "Book/chapters/one.typ");
    let span = |build: &Build, word: &str| {
        let file = build.sources.iter().position(|source| source.path.ends_with("one.typ")).unwrap();
        let at = build.sources[file].text.find(word).unwrap();
        for (page, view) in build.pages.iter().enumerate() {
            let is_it = |target: &GlyphTarget| matches!(target, GlyphTarget::Source { file: of, range, .. } if *of == file && range.contains(&at));
            if let Some(index) = view.mapping().targets.iter().position(is_it) {
                let glyph = &view.glyphs()[index];
                return (page, view.source_at(glyph.origin_x + 1.0, glyph.origin_y - 2.0).unwrap());
            }
        }
        panic!("{word} is on no page");
    };
    let old = build(&desk);
    let (page, target) = span(&old, "DISK000");
    assert_eq!(page, 0);
    // What was meant is on the next page now, and something else where it was.
    change(&one, "Nothing yet.\n", "Nothing yet.\nDECOY00 is here.\n#pagebreak()\n\n\n");
    desk.until("the pages follow", |desk| words(desk).contains("DECOY00"));
    let session = desk.test.session();
    let source = desk.test.shell.sources.find(&one.path()).unwrap();
    let caret = |desk: &mut Desk| {
        desk.test.settle();
        let text = one.text();
        text[source.caret()..].lines().next().unwrap_or_default().to_owned()
    };
    session.reveal_source(&old, target);
    assert_eq!(caret(&mut desk), "DISK000 is here.");
    let new = build(&desk);
    let (page, target) = span(&new, "DISK000");
    assert_eq!(page, 1);
    // Once the words are gone there is nothing to reach, and the caret stays.
    session.reveal_source(&new, span(&new, "DECOY00").1);
    assert_eq!(caret(&mut desk), "DECOY00 is here.");
    change(&one, "DISK000 is here.", "Gone.");
    session.reveal_source(&new, target);
    assert_eq!(caret(&mut desk), "DECOY00 is here.");
}

#[test]
fn a_double_click_opens_its_own_chapter_at_every_size_and_layout() {
    let same =
        "= Same\n𝕏 before.\n\nThe same words stand here.\n#pagebreak()\nThe same words stand here.\n#pagebreak()\n";
    let files = [("Book/main.typ", MAIN), ("Book/chapters/one.typ", same), ("Book/chapters/two.typ", same)];
    let mut desk = paper(&files);
    let build = build(&desk);
    let reader = desk.test.session().viewer.reader.clone();
    desk.until("the pages are there", |_| reader.shown.with_untracked(Option::is_some));
    // Every place of the words, with the file and the line it is from.
    let mut places = Vec::new();
    for (page, view) in build.pages.iter().enumerate() {
        for (index, glyph) in view.glyphs().iter().enumerate() {
            let GlyphTarget::Source { file, range, .. } = &view.mapping().targets[index] else { continue };
            let text = &build.sources[*file].text;
            if text[range.start..].starts_with("same words") {
                let line = text[..range.start].matches('\n').count();
                places.push((page, glyph.bbox.center(), build.sources[*file].path.clone(), line));
            }
        }
    }
    assert_eq!(places.len(), 4);
    let fits = [Fit::Width, Fit::Page, Fit::Zoom(1.0), Fit::Zoom(2.5)];
    for (fit, layout) in fits
        .into_iter()
        .flat_map(|fit| [Layout::Continuous, Layout::Single, Layout::Spread, Layout::Book].map(|layout| (fit, layout)))
    {
        reader.set_layout(layout);
        reader.set_fit(fit);
        for (page, (x, y), path, line) in &places {
            reader.follow(Target { page: *page, x: Some(*x), y: Some(*y) });
            desk.test.settle();
            let at = reader.in_window(*page, *x, *y);
            desk.test.window.double_click(at.x, at.y);
            desk.test.settle();
            let front = desk.test.shell.front_source().unwrap();
            let text = front.file.text();
            let found = (front.file.path(), text[..front.caret()].matches('\n').count());
            assert_eq!(found, (path.clone(), *line), "page {page}, {fit:?}, {layout:?}");
            // The next double-click is not the second half of this one.
            desk.test.window.advance_clock(Duration::from_secs(1));
        }
    }
}

const NAMED: [(&str, &str); 3] = [
    (
        "Book/main.typ",
        "#set math.equation(numbering: \"(1)\")\n= A paper <sec:a>\n#include \"chapters/one.typ\"\nSee .\n",
    ),
    ("Book/chapters/one.typ", "== Areas\n𝔽 is a field.\n$ integral_0^1 x dif x $ <eq:gauss>\nSee @eq:gauss.\n"),
    ("Book/other.typ", "Another one, with @eq:gauss.\n"),
];

/// Whoever puts the missing program back has not to open the paper again.
#[test]
fn the_program_that_was_missing_is_found_when_it_is_asked_for() {
    needs_typst();
    for is_saved in [false, true] {
        let mut desk = desk();
        desk.make(&[("Book/main.typ", "= A paper\nFirst.\n")]);
        IS_WITHOUT_TYPST.set(true);
        let book = desk.at("Book");
        desk.open(&book);
        desk.test.settle();
        let paper = desk.test.session().paper.clone();
        paper.compile(Effort::Known);
        desk.test.settle();
        assert_eq!((state(&desk), is_busy(&desk), has_pages(&desk)), (BuildState::NoToolchain, false, false));
        IS_WITHOUT_TYPST.set(false);
        if is_saved {
            // A save is enough as well.
            desk.test.focus(Region::Tabs);
            desk.test.type_in("More. ");
            desk.test.control("s");
        } else {
            paper.compile(Effort::Known);
        }
        desk.until("it is typeset", |desk| state(desk) == BuildState::Built && has_pages(desk));
        assert!(words(&desk).contains("First."));
        // From then on as ever.
        desk.test.focus(Region::Tabs);
        desk.test.type_in("Again. ");
        desk.until("an edit is typeset", |desk| words(desk).contains("Again."));
    }
}

#[test]
fn a_link_to_an_equation_leads_to_all_of_it() {
    let mut desk = paper(&NAMED);
    let reader = desk.test.session().viewer.reader.clone();
    desk.until("the pages are there", |_| reader.shown.with_untracked(Option::is_some));
    let document = reader.shown.get_untracked().unwrap().document.clone();
    let link = document.links(0).last().unwrap();
    let text = document.span_text(&document.line_at(&link.target).unwrap());
    let plain: String = text.chars().filter(|letter| !letter.is_whitespace()).collect();
    assert_eq!(plain, "∫10𝑥d𝑥");
}

fn listed(desk: &Desk) -> Vec<String> {
    let over = desk.test.shell.over.get_untracked();
    let Some(Over::Places(places)) = over else { return Vec::new() };
    places.told().into_iter().map(|(what, note)| format!("{what} | {note}")).collect()
}

#[test]
fn what_a_paper_consists_of_is_known_without_a_server() {
    let mut desk = paper(&NAMED);
    let source = desk.test.session().source.clone();
    desk.test.shell.outline(&source);
    desk.until("the outline is there", |desk| !listed(desk).is_empty());
    let outline = listed(&desk);
    assert_eq!(outline.len(), 3, "{outline:?}");
    assert!(outline[0].starts_with("A paper") && outline[1].starts_with("Areas") && outline[2].starts_with("Equation"));
    desk.test.press(NamedKey::Escape);
    // A name from a chapter that is closed.
    desk.test.focus(Region::Tabs);
    let end = source.file.text().find("See ").unwrap() + 4;
    source.reveal(end, end..end);
    desk.test.settle();
    for letter in ["@", "g", "a", "u"] {
        desk.test.type_in(letter);
    }
    let offered = |desk: &Desk| desk.test.session().source.writing.offered();
    desk.until("names are offered", |desk| !offered(desk).is_empty());
    assert_eq!(offered(&desk), ["eq:gauss"]);
    desk.test.press(NamedKey::Tab);
    assert!(source.file.text().ends_with("See @eq:gauss.\n"), "{}", source.file.text());
    let at = source.file.text().find("eq:gauss").unwrap();
    desk.test.shell.find_references(&source, at);
    desk.until("the references are there", |desk| listed(desk).len() == 3);
    assert!(listed(&desk)[0].ends_with("Defined here"), "{:?}", listed(&desk));
    desk.test.press(NamedKey::Escape);
    desk.test.shell.follow_name(&source, at);
    let one = desk.at("Book/chapters/one.typ");
    desk.until("its place is shown", |desk| {
        desk.test.shell.front_source().is_some_and(|front| front.file.path() == one)
    });
    desk.test.settle();
    let front = desk.test.shell.front_source().unwrap();
    assert_eq!(&front.file.text()[front.caret()..][..8], "eq:gauss");
    assert_eq!(desk.test.shell.tinymist.status.get_untracked(), Status::Off);
    assert_eq!(desk.test.shell.texlab.status.get_untracked(), Status::Off);
}

#[test]
fn a_new_paper_can_be_written_in_typst_and_is_so_the_next_time() {
    needs_typst();
    let mut desk = desk();
    fs::create_dir_all(desk.at("Papers")).unwrap();
    let papers = desk.at("Papers");
    let shell = desk.test.shell.clone();
    shell.projects.set_place_for_papers(&papers);
    shell.new_paper();
    desk.test.settle();
    desk.test.type_in("On #sets");
    desk.test.press(NamedKey::Tab);
    desk.test.press(NamedKey::Tab);
    desk.test.press(NamedKey::Enter);
    for _ in 0..3 {
        desk.test.press(NamedKey::Tab);
    }
    desk.test.press(NamedKey::Enter);
    desk.test.type_in("What I write.");
    desk.until("it is typeset", |desk| {
        desk.test.shell.session.with_untracked(Option::is_some)
            && desk.test.session().paper.build.with_untracked(Option::is_some)
            && words(desk).contains("What I write.")
    });
    assert!(words(&desk).starts_with("On #sets"), "{}", words(&desk));
    assert!(papers.join("On #sets/main.typ").is_file());
    assert_eq!(shell.projects.language_for_papers(), exposition_workspace::project::Kind::Typst);
}

#[test]
fn the_sources_are_exported_as_they_lie_in_the_project() {
    let mut desk = book();
    let one = file(&mut desk, "Book/chapters/one.typ");
    change(&one, "DISK000", "LIVE001");
    let zip = desk.at("out.zip");
    desk.test.shell.publish(Order { to: Some(zip.clone()), ..Order::new(Way::Sources) });
    desk.until("it is exported", |_| zip.is_file());
    let names = names_in(&fs::read(&zip).unwrap());
    assert_eq!(names, ["chapters/one.typ", "chapters/two.typ", "main.typ"]);
}

#[test]
fn an_archive_of_a_paper_that_does_not_compile_says_that_it_may_lack_files() {
    let main = "#include \"chapters/one.typ\"\n#include \"chapters/two.typ\"\n#let last = \"three\"\n#include \"chapters/\" + last + \".typ\"\n";
    let files = [
        ("Book/main.typ", main),
        ("Book/chapters/one.typ", "One, #missing.\n"),
        ("Book/chapters/two.typ", "Two.\n"),
        ("Book/chapters/three.typ", "Three.\n"),
    ];
    let mut desk = paper(&files);
    let zip = desk.at("out.zip");
    let export = |desk: &mut Desk| desk.test.shell.publish(order(Way::Sources, &zip));
    export(&mut desk);
    desk.until("it is asked", |desk| question(desk).is_some());
    let asked = question(&desk).unwrap();
    assert_eq!(asked.title, "The paper does not compile");
    assert!(asked.text.starts_with("chapters/one.typ:1 Unknown variable: missing"), "{}", asked.text);
    assert!(asked.text.contains("may lack"), "{}", asked.text);
    assert!(!zip.exists());
    answer(&mut desk, "Export anyway");
    desk.until("it is exported", |desk| notice(desk).starts_with("Exported out.zip"));
    assert!(notice(&desk).contains("with 3 files") && notice(&desk).contains("may be incomplete"), "{}", notice(&desk));
    // The third chapter is not known yet, and whoever gets the archive is told.
    let names = names_in(&fs::read(&zip).unwrap());
    assert_eq!(names, ["INCOMPLETE.txt", "chapters/one.typ", "chapters/two.typ", "main.typ"]);
    let one = file(&mut desk, "Book/chapters/one.typ");
    change(&one, "#missing", "good");
    export(&mut desk);
    desk.until("it is exported", |desk| notice(desk).contains("with 4 files"));
    assert!(!notice(&desk).contains("incomplete"), "{}", notice(&desk));
    let names = names_in(&fs::read(&zip).unwrap());
    assert_eq!(names, ["chapters/one.typ", "chapters/three.typ", "chapters/two.typ", "main.typ"]);
}

#[test]
fn a_missing_font_is_named_once_before_an_export() {
    let face = |name: &str| format!("#text(font: \"{name}\")[a] ");
    let main = face("No Such Face").repeat(3) + &face("Nor This");
    let mut desk = paper(&[("Book/main.typ", &main)]);
    let pdf = desk.at("out.pdf");
    desk.test.shell.publish(order(Way::Pdf, &pdf));
    desk.until("it is asked", |desk| question(desk).is_some());
    let asked = question(&desk).unwrap();
    assert_eq!(asked.title, "Some things are unresolved");
    assert_eq!(asked.text, "Font no such face in main.typ:1\nFont nor this in main.typ:1");
}

#[test]
fn the_earlier_version_that_is_exported_is_the_one_on_the_screen() {
    let mut desk = book();
    let one = file(&mut desk, "Book/chapters/one.typ");
    // It is typeset, but the next edit comes before it is saved.
    change(&one, "DISK000", "LIVE001");
    for _ in 0..500 {
        if words(&desk).contains("LIVE001") {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
        desk.test.window.settle().unwrap();
        desk.test.window.advance_clock(Duration::from_millis(10));
    }
    assert!(words(&desk).contains("LIVE001") && !desk.read("Book/chapters/one.typ").unwrap().contains("LIVE001"));
    change(&one, "Nothing yet.", "Nothing $yet.");
    desk.until("it is said", |desk| matches!(state(desk), BuildState::Failed(_)));
    let pdf = desk.at("out.pdf");
    desk.test.shell.publish(order(Way::Pdf, &pdf));
    desk.until("it is asked", |desk| question(desk).is_some());
    answer(&mut desk, "Export the earlier version");
    desk.until("it is exported", |desk| notice(desk).starts_with("Exported out.pdf"));
    assert_eq!(printed(&pdf), words(&desk));
    assert!(notice(&desk).contains("earlier version"), "{}", notice(&desk));
}

#[test]
fn what_is_exported_is_the_paper_that_the_dialog_was_opened_for() {
    let mut desk = book();
    desk.make(&[("Other/main.typ", "Another paper.\n")]);
    let (main, pdf) = (desk.at("Book/main.typ"), desk.at("out.pdf"));
    // The dialog of Windows leaves the window as it is, and another paper can be opened meanwhile.
    let other = desk.at("Other");
    desk.open(&other);
    desk.until("the other one is there", |desk| has_pages(desk) && words(desk).starts_with("Another paper"));
    let chosen = |desk: &mut Desk| {
        desk.test.shell.target_chosen(&main, &Order::new(Way::Pdf), desk.at("out"), "pdf");
        desk.test.settle();
    };
    chosen(&mut desk);
    assert_eq!(question(&desk).unwrap().title, "Nothing was exported");
    desk.test.shell.close_over();
    let book = desk.at("Book");
    desk.open(&book);
    desk.until("it is there again", |desk| has_pages(desk) && words(desk).contains("DISK000"));
    assert!(!pdf.exists());
    // What was typed since the dialog was opened is in it.
    let one = file(&mut desk, "Book/chapters/one.typ");
    change(&one, "DISK000", "LIVE001");
    chosen(&mut desk);
    desk.until("it is exported", |desk| notice(desk).starts_with("Exported out.pdf"));
    assert!(printed(&pdf).contains("LIVE001"));
    // No name was asked about with this ending, so nothing is replaced.
    fs::write(&pdf, "mine").unwrap();
    chosen(&mut desk);
    assert!(question(&desk).unwrap().text.starts_with("out.pdf is there already"));
    assert_eq!(fs::read(&pdf).unwrap(), b"mine");
}

fn names_in(zip: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut at = 0;
    while zip.get(at..at + 4) == Some(b"PK\x03\x04".as_slice()) {
        let number = |from: usize, size: usize| {
            zip[at + from..at + from + size].iter().rev().fold(0usize, |sum, byte| sum << 8 | usize::from(*byte))
        };
        let (packed, name, extra) = (number(18, 4), number(26, 2), number(28, 2));
        names.push(String::from_utf8_lossy(&zip[at + 30..at + 30 + name]).into_owned());
        at += 30 + name + extra + packed;
    }
    names.sort();
    names
}

#[test]
fn what_is_shown_of_the_pages_leaves_the_row_below_it_free() {
    let text: String =
        (1..40).map(|line| format!("Line {line} of a text that fills the page from its top on.\n\n")).collect();
    let mut desk = paper(&[("Book/main.typ", &format!("= One\n{text}= Two\n{text}"))]);
    let source = desk.test.session().source.clone();
    desk.test.shell.outline(&source);
    let page = |desk: &Desk| desk.sees("where this is");
    desk.until("a page is shown", |desk| page(desk).is_some());
    // The border of the row, which its buttons stand in the middle of.
    let foot = |desk: &Desk| desk.place_of("Open source").expect("a way to the source").center().y - 19.0;
    let high = page(&desk).unwrap().height();
    assert!(high > 160.0 && page(&desk).unwrap().y1 <= foot(&desk) + 1.0, "{high}");
    // At the next turn already, and while windows are drawn faster than pages are.
    for height in [701.0, 700.0, 699.0, 700.0, 698.0, 760.0, 620.0] {
        desk.test.window.set_size(980.0, height);
        desk.test.window.settle().unwrap();
        let (shown, foot) = (page(&desk).unwrap(), foot(&desk));
        assert!(shown.y1 <= foot + 1.0 && foot + 38.0 <= height, "{height}: {shown:?}, {foot}");
    }
    let low = |desk: &Desk| page(desk).is_some_and(|page| page.height() < 148.5);
    desk.until("it is drawn for a low window", low);
    // One that is gone to while the piece for another size is on its way.
    desk.test.window.set_size(980.0, 900.0);
    desk.test.press(NamedKey::ArrowDown);
    desk.until("there is more of it again", |desk| page(desk).is_some_and(|page| page.height() > 160.0));
    desk.test.window.set_size(980.0, 699.0);
    desk.click(desk.place_of("Open source").unwrap().center());
    assert!(desk.test.shell.over.with_untracked(Option::is_none));
    let two = source.file.text().find("= Two").unwrap();
    assert!((two..two + 7).contains(&source.caret()), "{}", source.caret());
}
