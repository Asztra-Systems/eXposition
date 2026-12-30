//! From a citation to its paper and back, and what is noted in between.

use exposition_workspace::files::ContentHash;
use exposition_workspace::research::library::{Cited, Library, MarkKind, Scope};
use exposition_workspace::research::shelf;

use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document as _;

use super::projects::{Desk, desk, patiently};
use super::*;
use crate::citing::Entry;
use crate::over::Over;
use crate::reader::document::tests::pdf_from;
use crate::reader::marks::{Marks, Saving};

const MAIN: &str = "\\documentclass{article}\n\\begin{document}\nA bound holds \\cite{nash50,tao06}.\n\nLast line.\n\
    \\bibliography{refs}\n\\end{document}\n";
const REFS: &str = "@article{nash50,\n  title = {Equilibrium points},\n  author = {Nash, John F.},\n  year = 1950\n}\n\n\
    @book{tao06,\n  title = {Nonlinear dispersive equations},\n  author = {Tao, Terence},\n  year = 2006\n}\n";

const PROOF: [&str; 3] =
    ["Proof. We take a point of the ball.", "By compactness the bound is", "uniform, which ends the proof."];

/// A PDF with these lines on its pages.
fn pdf(pages: &[&[&str]]) -> Vec<u8> {
    let count = pages.len();
    let kids: String = (0..count).map(|at| format!("{} 0 R ", 4 + 2 * at)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    for (at, lines) in pages.iter().enumerate() {
        let shown: String = lines.iter().map(|line| format!("({line}) Tj 0 -16 Td ")).collect();
        let text = format!("BT /F 12 Tf 72 700 Td {shown}ET");
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * at
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()));
    }
    pdf_from(&objects.iter().map(String::as_str).collect::<Vec<_>>())
}

pub fn old() -> Vec<u8> {
    pdf(&[&["A title page."], &PROOF, &["The end."]])
}

fn library(desk: &Desk) -> Arc<Library> {
    desk.test.shell.state.library().unwrap()
}

/// A project with a citation and a PDF that is not linked to it yet.
fn book() -> Desk {
    let mut desk = desk();
    desk.make(&[("Book/main.tex", MAIN), ("Book/refs.bib", REFS)]);
    fs::write(desk.at("nash.pdf"), old()).unwrap();
    let book = desk.at("Book");
    desk.open(&book);
    desk
}

fn caret(desk: &mut Desk, text: &str) {
    let source = desk.test.session().source.clone();
    let at = source.file.text().find(text).unwrap();
    source.select(at..at);
    desk.test.focus(Region::Tabs);
}

fn follow(desk: &mut Desk) {
    desk.test.window.key_press(Key::Named(NamedKey::F12), Code::Unidentified, Modifiers::CONTROL);
    desk.test.settle();
}

fn asked(desk: &Desk) -> String {
    match desk.test.shell.over.get_untracked() {
        Some(Over::Question(asked)) => asked.title.clone(),
        Some(_) => "something else".into(),
        None => String::new(),
    }
}

/// Take the choice of the open question that begins with this.
fn choose(desk: &mut Desk, label: &str) {
    let Some(Over::Question(asked)) = desk.test.shell.over.get_untracked() else { panic!("nothing is asked") };
    let choice = asked.choices.iter().find(|choice| choice.label.starts_with(label)).expect(label);
    desk.test.shell.close_over();
    (choice.action)(&desk.test.shell);
    desk.test.settle();
}

fn entry(desk: &Desk, key: &str) -> Entry {
    // The project is renamed in one of the tests.
    let book = ["Book/refs.bib", "Thesis/refs.bib"].map(|name| desk.at(name)).into_iter().find(|book| book.is_file());
    let book = book.unwrap();
    let work = shelf::works(&book, &fs::read_to_string(&book).unwrap()).into_iter().find(|work| work.key == key);
    Entry { book, work: work.unwrap() }
}

fn link(desk: &mut Desk, key: &str, name: &str) {
    let (entry, path) = (entry(desk, key), desk.at(name));
    desk.test.shell.link_pdf(&entry, &path);
    desk.until("the paper is shown", |desk| paper(desk).is_some_and(|paper| paper.path == path && is_shown(&paper)));
}

fn paper(desk: &Desk) -> Option<Rc<Reference>> {
    Effect::untrack(|| desk.test.shell.reference())
}

fn is_shown(paper: &Reference) -> bool {
    paper.reader.shown.with_untracked(Option::is_some)
}

/// Select the proof on this page with the pointer, from its second word to the last line.
fn select_proof(desk: &mut Desk, page: usize) {
    let reader = paper(desk).unwrap().reader.clone();
    reader.go_to_page(page);
    // Nobody selects a page before it is on the screen, and its text is read with it.
    desk.until("the page is read", |_| {
        reader.shown.get_untracked().is_some_and(|shown| shown.document.is_loaded(page))
    });
    let (from, to) = (reader.in_window(page, 108.0, 89.0), reader.in_window(page, 500.0, 121.0));
    let window = &mut desk.test.window;
    window.pointer_down(from.x, from.y);
    window.pointer_move((from.x + to.x) / 2.0, to.y);
    window.pointer_move(to.x, to.y);
    window.pointer_up(to.x, to.y);
    desk.test.settle();
}

fn front(desk: &Desk) -> Option<PathBuf> {
    Effect::untrack(|| desk.test.shell.front_path())
}

fn marks(desk: &Desk) -> Rc<Marks> {
    paper(desk).unwrap().reader.marks().unwrap().clone()
}

fn notes(desk: &Desk) -> Vec<(String, String)> {
    marks(desk)
        .all
        .get_untracked()
        .iter()
        .map(|mark| (mark.latest().unwrap().quote.clone(), mark.note.clone()))
        .collect()
}

const QUOTE: &str = "We take a point of the ball. By compactness the bound is uniform, which ends the proof.";

#[test]
fn a_citation_leads_to_its_paper_and_one_step_leads_back() {
    let mut desk = book();
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("it is asked which PDF this is", |desk| !asked(desk).is_empty());
    assert_eq!(asked(&desk), "Link a PDF to this citation");
    desk.test.press(NamedKey::Escape);
    assert_eq!(library(&desk).linked(&Scope::project(&desk.at("Book")), cited(&desk)).unwrap(), None);

    link(&mut desk, "nash50", "nash.pdf");
    desk.test.shell.return_to_writing();
    desk.test.settle();
    assert_eq!(front(&desk), Some(desk.at("Book/main.tex")));

    // Something is typed and selected, and not saved yet.
    let source = desk.test.session().source.clone();
    caret(&mut desk, "Last line");
    desk.test.type_in("New ");
    let at = source.file.text().find("sh50,").unwrap();
    source.select(at..at + 2);
    let left = (source.selected(), source.file.text());
    follow(&mut desk);
    desk.until("the paper is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));

    select_proof(&mut desk, 1);
    desk.test.window.key_press(Key::Character("N".into()), Code::Unidentified, Modifiers::CONTROL | Modifiers::SHIFT);
    desk.test.settle();
    desk.test.type_in("Uniform in the radius?");
    assert!(marks(&desk).card.with_untracked(Option::is_some));
    let place = paper(&desk).unwrap().reader.place();

    follow(&mut desk);
    assert_eq!(front(&desk), Some(desk.at("Book/main.tex")));
    assert_eq!((source.selected(), source.file.text()), left);
    assert!(desk.test.shell.source_with_keyboard().is_some());
    assert_eq!(fs::read(desk.at("nash.pdf")).unwrap(), old(), "the PDF itself is never changed");

    // Forward again, the paper is where it was left.
    desk.test.window.key_press(Key::Named(NamedKey::ArrowRight), Code::Unidentified, Modifiers::ALT);
    desk.test.settle();
    assert_eq!(front(&desk), Some(desk.at("nash.pdf")));
    let now = paper(&desk).unwrap().reader.place();
    assert_eq!((now.spot.page, now.spot.y.round()), (place.spot.page, place.spot.y.round()));
    assert_eq!(notes(&desk), [(QUOTE.to_owned(), "Uniform in the radius?".to_owned())]);
    // The way back leads through the paper first, and then out of it.
    for _ in 0..3 {
        assert!(paper(&desk).is_some());
        desk.test.window.key_press(Key::Named(NamedKey::ArrowLeft), Code::Unidentified, Modifiers::ALT);
        desk.test.settle();
        if front(&desk) != Some(desk.at("nash.pdf")) {
            break;
        }
    }
    assert_eq!(front(&desk), Some(desk.at("Book/main.tex")));

    // And all of it is there after the application was closed.
    let mut desk = desk.again();
    desk.open(&desk.at("Book"));
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("the paper is shown again", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    assert_eq!(notes(&desk), [(QUOTE.to_owned(), "Uniform in the radius?".to_owned())]);
    let drawn = marks(&desk).drawn.get_untracked();
    assert_eq!(drawn.keys().copied().collect::<Vec<_>>(), [1]);
}

fn cited(desk: &Desk) -> Cited<'static> {
    let book: &'static Path = Box::leak(desk.at("Book/refs.bib").into_boxed_path());
    Cited { bibliography: book, key: "nash50" }
}

/// The book with a note on the proof, and the PDF closed again.
fn noted() -> Desk {
    let mut desk = book();
    link(&mut desk, "nash50", "nash.pdf");
    select_proof(&mut desk, 1);
    paper(&desk).unwrap().reader.highlight(true);
    desk.test.settle();
    desk.test.type_in("Mine");
    assert!(desk.test.shell.unsaved_notes().is_none());
    assert_eq!(notes(&desk), [(QUOTE.to_owned(), "Mine".to_owned())]);
    desk.test.shell.close_reference(&desk.at("nash.pdf"));
    desk.test.settle();
    desk
}

#[test]
fn another_version_of_a_paper_asks_where_a_note_belongs() {
    let mut desk = noted();
    // The same proof is there twice now, with the same text around it.
    fs::write(desk.at("nash.pdf"), pdf(&[&["A title page."], &["A new page."], &PROOF, &["The end."]])).unwrap();
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("the new version is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    let kept = marks(&desk);
    assert!(kept.has_changed());
    assert!(kept.drawn.get_untracked().is_empty(), "nothing is drawn where it was in the old version");
    assert_eq!(notes(&desk), [(QUOTE.to_owned(), "Mine".to_owned())]);
    let reader = paper(&desk).unwrap().reader.clone();
    reader.open_marks();
    desk.until("the passage is looked for", |desk| !marks(desk).places.get_untracked().is_empty());
    let number = kept.all.get_untracked()[0].number;
    let places = kept.places.get_untracked();
    assert_eq!((places[&number].count, places[&number].best[0].span.start.page), (1, 2));
    assert!(kept.drawn.get_untracked().is_empty(), "it is only offered");
    reader.look_at_place(number);
    reader.attach_to_place(number);
    desk.test.settle();
    let now = kept.drawn.get_untracked();
    assert_eq!(now.keys().copied().collect::<Vec<_>>(), [2]);
    assert_eq!(notes(&desk), [(QUOTE.to_owned(), "Mine".to_owned())]);
}

#[test]
fn a_mark_that_was_put_on_other_words_is_known_by_them() {
    let mut desk = noted();
    // Instead of the proof there is another one, and a version later it is a page further on.
    let other = ["Proof. A shorter one.", "It is the principle of", "uniform bounds, as before."];
    fs::write(desk.at("nash.pdf"), pdf(&[&["A title page."], &other])).unwrap();
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("the new version is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    let number = marks(&desk).all.get_untracked()[0].number;
    select_proof(&mut desk, 1);
    paper(&desk).unwrap().reader.attach_to_selection(number);
    let now = "A shorter one. It is the principle of uniform bounds, as before.";
    assert_eq!(notes(&desk), [(now.to_owned(), "Mine".to_owned())]);
    replace_open(&mut desk, pdf(&[&["A title page."], &["A new page."], &other]));
    desk.until("the words are found", |desk| {
        marks(desk).places.get_untracked().get(&number).is_some_and(|places| places.count == 1)
    });
    assert_eq!(marks(&desk).places.get_untracked()[&number].best[0].span.start.page, 2);
}

#[test]
fn a_version_that_comes_between_two_actions_gets_no_mark_of_the_old_one() {
    let mut desk = noted();
    let path = desk.at("nash.pdf");
    let removed = pdf(&[&["A title page."], &["Nothing of it is here."]]);
    fs::write(&path, pdf(&[&PROOF, &["The end."]])).unwrap();
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("the new version is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    let reader = paper(&desk).unwrap().reader.clone();
    reader.open_marks();
    desk.until("the passage is looked for", |desk| !marks(desk).places.get_untracked().is_empty());
    let kept = marks(&desk);
    let number = kept.all.get_untracked()[0].number;
    let first = reader.shown.get_untracked().unwrap().document.fingerprint.clone();
    // It is replaced after its place was shown and before that is confirmed.
    fs::write(&path, &removed).unwrap();
    paper(&desk).unwrap().load();
    desk.until("the other version is shown", |_| {
        reader.shown.get_untracked().is_some_and(|shown| shown.document.fingerprint != first)
    });
    reader.attach_to_place(number);
    desk.test.settle();
    assert!(kept.drawn.get_untracked().is_empty());
    assert_eq!(kept.all.get_untracked()[0].anchors.len(), 1);
    assert_eq!(notes(&desk), [(QUOTE.to_owned(), "Mine".to_owned())]);
}

#[test]
fn a_paper_that_was_moved_is_found_again_and_a_copy_is_another_one() {
    let mut desk = noted();
    // A copy, opened by itself, has no notes.
    fs::copy(desk.at("nash.pdf"), desk.at("copy.pdf")).unwrap();
    desk.test.shell.open_reference(&desk.at("copy.pdf"));
    desk.until("the copy is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    assert_eq!(notes(&desk), []);
    desk.test.shell.close_reference(&desk.at("copy.pdf"));
    fs::remove_file(desk.at("copy.pdf")).unwrap();

    fs::rename(desk.at("nash.pdf"), desk.at("elsewhere.pdf")).unwrap();
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("it is asked where it is", |desk| !asked(desk).is_empty());
    assert_eq!(asked(&desk), "nash.pdf is not there any more");
    let library = library(&desk);
    let scope = Scope::project(&desk.at("Book"));
    let link = library.linked(&scope, cited(&desk)).unwrap().unwrap();
    desk.test.shell.close_over();
    let (entry, there) = (entry(&desk, "nash50"), desk.at("elsewhere.pdf"));
    desk.test.shell.found_again(&entry, &link, &there);
    desk.until("the paper is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    assert_eq!(front(&desk), Some(there));
    assert_eq!(notes(&desk), [(QUOTE.to_owned(), "Mine".to_owned())]);
    assert_eq!(marks(&desk).drawn.get_untracked().len(), 1);
}

#[test]
fn a_key_that_stands_for_another_work_now_is_asked_about() {
    let mut desk = noted();
    let other = REFS.replace("Equilibrium points", "Real algebraic manifolds");
    desk.make(&[("Book/refs.bib", &other)]);
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("it is asked whether it is right", |desk| !asked(desk).is_empty());
    assert_eq!(asked(&desk), "Is this still the right paper?");
    assert!(paper(&desk).is_none());
    choose(&mut desk, "Keep");
    desk.until("the paper is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
}

#[test]
fn a_citation_of_several_works_asks_which_and_an_unknown_key_says_so() {
    let mut desk = book();
    caret(&mut desk, "\\cite");
    follow(&mut desk);
    desk.until("both are offered", |desk| matches!(desk.test.shell.over.get_untracked(), Some(Over::Places(_))));
    desk.test.press(NamedKey::Escape);
    desk.make(&[("Book/refs.bib", "")]);
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    let source = desk.test.session().source.clone();
    desk.until("it is said", |_| source.writing.told().is_some());
    assert_eq!(source.writing.told().unwrap(), "No bibliography of this paper has “nash50”.");
}

#[test]
fn a_project_that_was_renamed_elsewhere_can_have_its_notes_back() {
    let mut desk = desk();
    desk.make(&[("Book/main.tex", MAIN), ("Book/refs.bib", REFS)]);
    fs::write(desk.at("Book/nash.pdf"), old()).unwrap();
    desk.open(&desk.at("Book"));
    link(&mut desk, "nash50", "Book/nash.pdf");
    select_proof(&mut desk, 1);
    paper(&desk).unwrap().reader.highlight(false);
    desk.test.settle();
    let mut desk = desk.again();
    patiently(|| fs::rename(desk.at("Book"), desk.at("Thesis")));
    desk.open(&desk.at("Thesis"));
    desk.until("it is asked", |desk| !asked(desk).is_empty());
    assert_eq!(asked(&desk), "Was this project somewhere else before?");
    choose(&mut desk, "Bring");
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("the paper is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    assert_eq!(front(&desk), Some(desk.at("Thesis/nash.pdf")));
    assert_eq!(notes(&desk), [(QUOTE.to_owned(), String::new())]);
}

#[test]
fn a_paper_that_is_renamed_in_the_project_keeps_its_notes() {
    let mut desk = desk();
    desk.make(&[("Book/main.tex", MAIN), ("Book/refs.bib", REFS), ("Book/papers/x.txt", "")]);
    fs::write(desk.at("Book/nash.pdf"), old()).unwrap();
    desk.open(&desk.at("Book"));
    link(&mut desk, "nash50", "Book/nash.pdf");
    select_proof(&mut desk, 1);
    paper(&desk).unwrap().reader.highlight(false);
    desk.test.settle();
    let (from, to) = (desk.at("Book/nash.pdf"), desk.at("Book/papers"));
    desk.test.shell.relocate(&from, &to, "Nash 1950.pdf");
    let moved = desk.at("Book/papers/Nash 1950.pdf");
    desk.until("it is open again", |desk| paper(desk).is_some_and(|paper| paper.path == moved && is_shown(&paper)));
    assert_eq!(notes(&desk).len(), 1);
    desk.test.shell.return_to_writing();
    desk.test.settle();
    desk.test.shell.close_reference(&moved);
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("the paper is shown", |desk| paper(desk).is_some_and(|paper| paper.path == moved && is_shown(&paper)));
}

#[test]
fn a_page_has_a_bookmark_and_notes_and_an_empty_note_is_none() {
    let mut desk = noted();
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("the paper is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    let reader = paper(&desk).unwrap().reader.clone();
    let count = |desk: &Desk| {
        let pages = marks(desk).all.get_untracked().iter().filter(|mark| mark.kind == MarkKind::Page).count();
        // What is shown is what is kept.
        assert_eq!(marks(desk).all.get_untracked().len(), notes(desk).len());
        pages
    };
    reader.note_page_in_view();
    desk.test.settle();
    desk.test.press(NamedKey::Escape);
    assert_eq!(count(&desk), 0, "nothing was written");

    reader.note_page_in_view();
    desk.test.settle();
    desk.test.type_in("Compare with the 1974 paper.");
    desk.test.press(NamedKey::Escape);
    assert_eq!(count(&desk), 1);
    // A bookmark comes and goes beside it.
    for expected in [2, 1, 2] {
        reader.bookmark();
        desk.test.settle();
        assert_eq!(count(&desk), expected);
    }
}

#[test]
fn undo_beside_a_message_is_about_the_mark_that_it_names() {
    let (mut desk, _, number) = with_note_open();
    desk.test.press(NamedKey::Escape);
    let (reader, marks) = (paper(&desk).unwrap().reader.clone(), marks(&desk));
    let has = |number| marks.all.get_untracked().iter().any(|mark| mark.number == number);
    let is_named = |number| marks.told.get_untracked().is_some_and(|(_, named)| named == number);

    // Something new is marked while the message is there.
    marks.remove(number);
    reader.bookmark();
    let bookmark = marks.all.get_untracked()[0].number;
    assert!(is_named(number) && bookmark != number);
    marks.bring_back();
    assert!(has(number) && has(bookmark));
    assert!(notes(&desk).iter().any(|(_, note)| !note.is_empty()), "with its note");

    // A mark that was taken back right after it was made, with another removed before.
    marks.remove(number);
    marks.bring_back();
    marks.remove(number);
    assert!(marks.undo() && has(number));
    marks.remove(number);
    reader.bookmark();
    reader.bookmark();
    let last = marks.all.get_untracked()[0].number;
    marks.undo();
    assert!(is_named(last) && !has(last));
    marks.bring_back();
    assert!(has(last) && !has(number));
    // It can be taken back again, and then the one that was removed comes.
    marks.undo();
    assert!(!has(last));
}

/// The book with the note open that is on the proof.
pub(super) fn with_note_open() -> (Desk, Arc<Library>, i64) {
    let mut desk = noted();
    caret(&mut desk, "sh50,");
    follow(&mut desk);
    desk.until("the paper is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    let number = marks(&desk).all.get_untracked()[0].number;
    paper(&desk).unwrap().reader.open_note(number, true);
    desk.test.settle();
    let other = Library::open(desk.test.shell.state.folder()).unwrap();
    (desk, other, number)
}

fn write_elsewhere(other: &Library, number: i64, note: &str) {
    other.write_note(number, other.mark(number).unwrap().revision, note).unwrap();
}

pub(super) fn typed(desk: &Desk) -> String {
    marks(desk).card.get_untracked().map(|card| String::from(&card.text.text())).unwrap_or_default()
}

/// Have the PDF replaced while it is open.
fn replace_open(desk: &mut Desk, bytes: Vec<u8>) {
    let hash = ContentHash::of(&bytes).to_string();
    fs::write(desk.at("nash.pdf"), bytes).unwrap();
    desk.test.shell.look_again();
    desk.until("the new version is shown", |desk| {
        let shown = paper(desk).unwrap().reader.shown.get_untracked();
        shown.is_some_and(|shown| shown.document.fingerprint == hash)
    });
    desk.test.settle();
}

fn newer() -> Vec<u8> {
    pdf(&[&["A title page."], &["A new page."], &PROOF, &["The end."]])
}

#[test]
fn only_the_researcher_decides_between_two_windows_with_other_text() {
    let (mut desk, other, number) = with_note_open();
    write_elsewhere(&other, number, "From the other window");
    desk.test.type_in(" more");
    for _ in 0..2 {
        desk.test.press(NamedKey::Escape);
        assert!(desk.test.shell.unsaved_notes().is_some());
        assert_eq!(marks(&desk).saving.get_untracked(), Saving::Changed);
        assert_eq!(other.mark(number).unwrap().note, "From the other window");
        assert!(typed(&desk).contains("more"));
    }
    let here = typed(&desk);
    marks(&desk).keep_both();
    desk.test.settle();
    assert_eq!(other.mark(number).unwrap().note, format!("From the other window\n\n{here}"));
    desk.test.press(NamedKey::Escape);
    assert!(desk.test.shell.unsaved_notes().is_none());
    assert_eq!(typed(&desk), "");
}

#[test]
fn a_pdf_that_changes_under_an_open_note_loses_no_text() {
    let (mut desk, other, number) = with_note_open();
    // Nothing was typed, so what is there now is shown.
    write_elsewhere(&other, number, "From the other window");
    replace_open(&mut desk, newer());
    assert_eq!(typed(&desk), "From the other window");
    assert!(marks(&desk).close_card());
    assert_eq!(other.mark(number).unwrap().note, "From the other window");

    // Something was typed that is not saved yet.
    paper(&desk).unwrap().reader.open_note(number, true);
    desk.test.settle();
    write_elsewhere(&other, number, "Again");
    desk.test.type_in("Mine. ");
    replace_open(&mut desk, old());
    assert!(!marks(&desk).close_card());
    assert_eq!(other.mark(number).unwrap().note, "Again");
    assert!(typed(&desk).contains("Mine. "));
}

/// Have no note saved from now on.
pub(super) fn refuse_notes(desk: &Desk) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(desk.test.shell.state.folder().join("references.db")).unwrap();
    let refuse = "CREATE TRIGGER refuse BEFORE UPDATE ON marks BEGIN SELECT RAISE(ABORT, 'the disk is full'); END";
    db.execute_batch(refuse).unwrap();
    db
}

#[test]
fn a_note_that_cannot_be_saved_stays_open_until_it_can() {
    let (mut desk, other, number) = with_note_open();
    let before = other.mark(number).unwrap().note;
    let db = refuse_notes(&desk);
    desk.test.type_in("Not lost. ");
    for _ in 0..2 {
        desk.test.press(NamedKey::Escape);
        let Saving::Failed(reason) = marks(&desk).saving.get_untracked() else { panic!("it is said") };
        assert!(reason.contains("the disk is full"), "{reason}");
        assert!(typed(&desk).contains("Not lost. "));
        assert!(desk.test.shell.unsaved_notes().is_some(), "who leaves is asked first");
        assert_eq!(other.mark(number).unwrap().note, before);
    }
    // Nor does the tab of the paper close.
    let nash = desk.at("nash.pdf");
    desk.test.shell.close_reference(&nash);
    desk.test.settle();
    assert_eq!(desk.trouble(), "A note on nash.pdf is not saved, so it stays open.");
    assert!(desk.front() == Some(nash) && typed(&desk).contains("Not lost. "));
    db.execute_batch("DROP TRIGGER refuse").unwrap();
    let text = typed(&desk);
    desk.test.press(NamedKey::Escape);
    assert_eq!(typed(&desk), "");
    assert_eq!(other.mark(number).unwrap().note, text);
}

#[test]
fn the_window_does_not_close_over_a_note_that_is_not_saved() {
    let (mut desk, other, number) = with_note_open();
    write_elsewhere(&other, number, "From the other window");
    desk.test.type_in("Not lost. ");
    desk.open(&desk.at("Book/main.tex"));
    for _ in 0..3 {
        desk.request_close();
        assert_eq!(asked(&desk), "A note on nash.pdf is not saved");
        assert_eq!(desk.front(), Some(desk.at("nash.pdf")), "it is in view");
    }
    // More is written in it than there was when it was named.
    let text = marks(&desk).card.get_untracked().unwrap().text;
    text.edit_single(Selection::caret(0, CursorAffinity::Backward), "More. ", EditType::Other);
    desk.discard();
    assert_eq!(asked(&desk), "A note on nash.pdf is not saved");
    assert!(typed(&desk).starts_with("More. "));
    desk.discard();
    assert!(desk.is_closed());
    assert_eq!(other.mark(number).unwrap().note, "From the other window");
}

#[test]
fn text_for_a_mark_that_was_removed_elsewhere_brings_it_back() {
    let (mut desk, other, number) = with_note_open();
    other.remove(number, other.mark(number).unwrap().revision).unwrap();
    marks(&desk).saving.set(Saving::Changed);
    desk.test.type_in("Still wanted. ");
    replace_open(&mut desk, newer());
    marks(&desk).saving.set(Saving::Soon);
    assert!(paper(&desk).unwrap().reader.settle_notes());
    assert_eq!(other.mark(number).unwrap().note, typed(&desk));
    assert_eq!(notes(&desk).len(), 1);

    // One that is attached meanwhile has its text saved first.
    desk.until("the passage is looked for", |desk| !marks(desk).places.get_untracked().is_empty());
    marks(&desk).saving.set(Saving::Changed);
    desk.test.type_in("And more. ");
    marks(&desk).saving.set(Saving::Soon);
    paper(&desk).unwrap().reader.attach_to_place(number);
    desk.test.settle();
    assert_eq!(marks(&desk).trouble.get_untracked(), None);
    assert!(other.mark(number).unwrap().note.contains("And more. "));
    assert_eq!(marks(&desk).drawn.get_untracked().len(), 1);
}

#[test]
fn a_moved_pdf_that_is_open_already_gets_its_notes_at_once() {
    let mut desk = noted();
    let there = desk.at("elsewhere.pdf");
    fs::rename(desk.at("nash.pdf"), &there).unwrap();
    desk.test.shell.open_reference(&there);
    desk.until("the paper is shown", |desk| paper(desk).is_some_and(|paper| is_shown(&paper)));
    assert_eq!(notes(&desk), []);
    let link = library(&desk).linked(&Scope::project(&desk.at("Book")), cited(&desk)).unwrap().unwrap();
    desk.test.shell.found_again(&entry(&desk, "nash50"), &link, &there);
    desk.until("its notes are there", |desk| !notes(desk).is_empty());
    assert_eq!(notes(&desk), [(QUOTE.to_owned(), "Mine".to_owned())]);
    assert_eq!(marks(&desk).lost.get_untracked(), None);
}

#[test]
fn a_renamed_project_is_known_by_what_it_cites() {
    let mut desk = noted();
    assert!(desk.at("nash.pdf").is_file(), "it is not in the project");
    desk.test.shell.close_project();
    desk.test.settle();
    patiently(|| fs::rename(desk.at("Book"), desk.at("Thesis")));
    for _ in 0..2 {
        desk.open(&desk.at("Thesis"));
        desk.until("it is asked", |desk| !asked(desk).is_empty());
        assert_eq!(asked(&desk), "Was this project somewhere else before?");
        desk.test.press(NamedKey::Escape);
        // A mark that is made meanwhile is no answer.
        link(&mut desk, "nash50", "nash.pdf");
        paper(&desk).unwrap().reader.bookmark();
        desk.test.shell.close_project();
        desk.test.settle();
    }
    desk.open(&desk.at("Thesis"));
    desk.until("it is asked", |desk| !asked(desk).is_empty());
    choose(&mut desk, "Bring the notes along");
    let scope = Scope::project(&desk.at("Thesis"));
    let paper = library(&desk).paper(&scope, &desk.at("nash.pdf")).unwrap().unwrap();
    assert!(library(&desk).marks(paper.number).unwrap().iter().any(|mark| mark.note == "Mine"));
}
