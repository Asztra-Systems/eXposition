//! Papers written in Typst, from the first page to the export. These need the program
//! that typesets them, `cargo build -p exposition-typst`, and pass without it.

use exposition_workspace::tex::Build;
use exposition_workspace::tex::mapping::GlyphTarget;
use exposition_workspace::tex::pdf::PdfDocument;
use exposition_workspace::typst;

use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document;

use super::projects::{Desk, desk};
use super::*;
use crate::file::OpenFile;
use crate::names::Status;
use crate::over::Over;
use crate::publish::{Order, Way};
use crate::reader::{Fit, Layout, Target};

const MAIN: &str =
    "#set page(width: 12cm, height: 9cm)\n= A paper\n#include \"chapters/one.typ\"\n#include \"chapters/two.typ\"\n";
const ONE: &str = "Nothing yet.\nDISK000 is here.\n";
const TWO: &str = "The other one.\n";

fn paper(files: &[(&str, &str)]) -> Option<Desk> {
    typst::locate()?;
    let mut desk = desk();
    desk.make(files);
    let book = desk.at("Book");
    desk.open(&book);
    desk.until("the first build ends", |desk| !is_busy(desk) && state(desk) != BuildState::NotBuilt);
    Some(desk)
}

fn book() -> Option<Desk> {
    paper(&[("Book/main.typ", MAIN), ("Book/chapters/one.typ", ONE), ("Book/chapters/two.typ", TWO)])
}

fn is_busy(desk: &Desk) -> bool {
    desk.test.session().paper.building.get_untracked()
}

fn state(desk: &Desk) -> BuildState {
    desk.test.session().paper.build_state.get_untracked()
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
    let Some(mut desk) = book() else { return };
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
    let Some(mut desk) = book() else { return };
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
    let Some(mut desk) = book() else { return };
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
    let Some(mut desk) = paper(&files) else { return };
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

#[test]
fn a_link_to_an_equation_leads_to_all_of_it() {
    let Some(mut desk) = paper(&NAMED) else { return };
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
    let Some(mut desk) = paper(&NAMED) else { return };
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
    let Some(_) = typst::locate() else { return };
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
    let Some(mut desk) = book() else { return };
    let one = file(&mut desk, "Book/chapters/one.typ");
    change(&one, "DISK000", "LIVE001");
    let zip = desk.at("out.zip");
    desk.test.shell.publish(Order { to: Some(zip.clone()), ..Order::new(Way::Sources) });
    desk.until("it is exported", |_| zip.is_file());
    let names = names_in(&fs::read(&zip).unwrap());
    assert_eq!(names, ["chapters/one.typ", "chapters/two.typ", "main.typ"]);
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
