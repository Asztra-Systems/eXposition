//! Finding a paper to cite, looking one up and adding it. Nothing here asks the network.

use std::sync::Mutex;

use exposition_workspace::research::fetch::{Broken, Registers, Reply, Wire};

use super::projects::{Desk, desk};
use super::*;
use crate::over::Over;

const MAIN: &str = "\\documentclass{article}\n\\begin{document}\nA bound holds \\cite[Thm.~2]{tao06}.\n\nLast line.\n\
    \\bibliography{refs}\n\\end{document}\n";
const REFS: &str = "% Mine.\n@article{nash50,\n  title = {Equilibrium points},\n  author = {Nash, John F.},\n  year = 1950\n}\n\n\
    @book{tao06,\n  title = {Nonlinear dispersive equations},\n  author = {Tao, Terence},\n  year = 2006\n}";
const PERELMAN: &str = "<feed xmlns='http://www.w3.org/2005/Atom'><entry><id>http://arxiv.org/abs/math/0211159v1</id>\
    <title>The entropy formula for the Ricci flow</title><published>2002-11-11T16:11:49Z</published>\
    <author><name>Grisha Perelman</name></author></entry></feed>";

/// A register that has one answer for everything, once it is let go.
#[derive(Clone)]
struct Made {
    answer: Result<(u16, &'static str), Broken>,
    asked: Arc<Mutex<Vec<String>>>,
    goes_on: Arc<Mutex<()>>,
}

impl Wire for Made {
    fn get(&self, address: &str, _: &str) -> Result<Reply, Broken> {
        self.asked.lock().unwrap().push(address.to_owned());
        drop(self.goes_on.lock().unwrap());
        self.answer.map(|(status, body)| Reply { status, wait: None, body: body.into() })
    }
}

fn answers(desk: &Desk, answer: Result<(u16, &'static str), Broken>) -> Made {
    let made = Made { answer, asked: Arc::default(), goes_on: Arc::default() };
    let registers = Registers::by(Box::new(made.clone()), desk.test.shell.state.folder(), Duration::ZERO);
    assert!(desk.test.shell.registers.set(Arc::new(registers)).is_ok());
    made
}

fn paper(main: &str, refs: Option<&str>) -> Desk {
    let mut desk = desk();
    let mut files = vec![("Book/main.tex", main)];
    files.extend(refs.map(|refs| ("Book/refs.bib", refs)));
    desk.make(&files);
    let book = desk.at("Book");
    desk.open(&book);
    desk
}

/// Put the caret before this text and ask for a paper to cite.
fn ask(desk: &mut Desk, before: &str) {
    let source = desk.test.session().source.clone();
    let at = source.file.text().find(before).unwrap();
    source.select(at..at);
    desk.test.focus(Region::Tabs);
    desk.test.window.key_press(Key::Character("C".into()), Code::Unidentified, Modifiers::CONTROL | Modifiers::SHIFT);
    desk.test.settle();
    desk.until("the bibliographies are read", |desk| match desk.test.shell.over.get_untracked() {
        Some(Over::Cite(list)) => list.is_read(),
        _ => false,
    });
}

/// Let time pass in which nothing should happen.
fn rest(desk: &mut Desk, milliseconds: u64) {
    let end = std::time::Instant::now() + Duration::from_millis(milliseconds);
    while std::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
        desk.test.settle();
    }
}

fn is_over(desk: &Desk) -> bool {
    desk.test.shell.over.with_untracked(Option::is_some)
}

fn adding(desk: &Desk) -> Rc<crate::bibliography::Adding> {
    match desk.test.shell.over.get_untracked() {
        Some(Over::Adding(form)) => form,
        _ => panic!("nothing is being added"),
    }
}

fn main_text(desk: &Desk) -> String {
    desk.test.session().source.file.text()
}

fn refs(desk: &Desk) -> String {
    desk.test.shell.sources.text_of(&desk.at("Book/refs.bib")).unwrap()
}

#[test]
fn a_paper_is_found_by_its_author_and_only_its_key_is_added() {
    let mut desk = paper(MAIN, Some(REFS));
    ask(&mut desk, "}.\n\nLast");
    desk.test.type_in("nash equil");
    desk.test.press(NamedKey::Enter);
    desk.until("it is cited", |desk| main_text(desk).contains("nash50"));
    assert_eq!(main_text(&desk), MAIN.replace("{tao06}", "{tao06, nash50}"));
    assert!(!is_over(&desk) && desk.test.shell.source_with_keyboard().is_some());
    // What is written next comes behind it, and one undo takes the citation back.
    desk.test.window.key_press(Key::Character("z".into()), Code::Unidentified, Modifiers::CONTROL);
    desk.test.settle();
    assert_eq!(main_text(&desk), MAIN);

    // It has this one already, which is said and changes nothing.
    ask(&mut desk, "}.\n\nLast");
    desk.test.type_in("tao");
    desk.test.press(NamedKey::Enter);
    desk.until("it is said", |desk| {
        desk.test.session().source.writing.told().is_some_and(|told| told.contains("already"))
    });
    assert_eq!(main_text(&desk), MAIN);
}

#[test]
fn a_paper_that_is_looked_up_is_added_and_cited_with_an_undo_for_each() {
    let mut desk = paper(MAIN, Some(REFS));
    let made = answers(&desk, Ok((200, PERELMAN)));
    ask(&mut desk, " holds");
    desk.test.type_in("https://arxiv.org/abs/math/0211159v1");
    assert!(made.asked.lock().unwrap().is_empty(), "nothing is asked while it is typed");
    desk.test.press(NamedKey::Enter);
    desk.until("the entry is shown", |desk| adding(desk).is_ready());
    assert_eq!(made.asked.lock().unwrap().len(), 1);
    assert!(adding(&desk).shown().contains("The entropy formula for the {Ricci} flow"));
    assert_eq!(
        (main_text(&desk).as_str(), fs::read_to_string(desk.at("Book/refs.bib")).unwrap().as_str()),
        (MAIN, REFS)
    );

    desk.test.window.key_press(Key::Named(NamedKey::Enter), Code::Unidentified, Modifiers::CONTROL);
    desk.until("it is added", |desk| !is_over(desk));
    let cited = MAIN.replace("bound holds", "bound\\cite{perelman2002} holds");
    assert_eq!(main_text(&desk), cited);
    let after = refs(&desk);
    assert!(after.starts_with(&format!("{REFS}\n\n@misc{{perelman2002,\n")), "{after}");
    assert!(after.contains("eprint        = {math/0211159v1}"), "{after}");

    // Each of the two is taken back where it was made.
    desk.test.window.key_press(Key::Character("z".into()), Code::Unidentified, Modifiers::CONTROL);
    desk.test.settle();
    assert_eq!((main_text(&desk).as_str(), refs(&desk)), (MAIN, after));
    let book = desk.test.shell.sources.find(&desk.at("Book/refs.bib")).unwrap();
    desk.test.shell.panes.show(desk.test.shell.front_of(&book));
    desk.test.settle();
    desk.test.focus(Region::Tabs);
    desk.test.window.key_press(Key::Character("z".into()), Code::Unidentified, Modifiers::CONTROL);
    desk.test.settle();
    assert_eq!(refs(&desk), REFS);
}

#[test]
fn what_goes_wrong_leaves_the_paper_as_it_was() {
    let mut desk = paper(MAIN, Some(REFS));
    answers(&desk, Err(Broken::Offline));
    ask(&mut desk, " holds");
    desk.test.type_in("10.1073/pnas.36.1.48");
    desk.test.press(NamedKey::Enter);
    desk.until("it is said", |desk| adding(desk).fault().is_some());
    assert_eq!(adding(&desk).fault().unwrap(), "There is no connection to the internet.");
    // It can be written by hand, with the number in it.
    adding(&desk).write_by_hand();
    desk.test.settle();
    assert!(adding(&desk).shown().contains("doi     = {10.1073/pnas.36.1.48}"));
    desk.test.press(NamedKey::Escape);
    assert!(!is_over(&desk));
    assert_eq!(
        (main_text(&desk).as_str(), fs::read_to_string(desk.at("Book/refs.bib")).unwrap().as_str()),
        (MAIN, REFS)
    );
}

#[test]
fn an_answer_that_nobody_waits_for_any_more_does_nothing() {
    let mut desk = paper(MAIN, Some(REFS));
    let made = answers(&desk, Ok((200, PERELMAN)));
    let holds = made.goes_on.clone();
    let held = holds.lock().unwrap();
    ask(&mut desk, " holds");
    desk.test.type_in("math/0211159v1");
    desk.test.press(NamedKey::Enter);
    desk.until("it is asked", |_| !made.asked.lock().unwrap().is_empty());
    desk.test.press(NamedKey::Escape);
    assert!(!is_over(&desk));
    // Something else is open by the time it comes.
    ask(&mut desk, " holds");
    drop(held);
    rest(&mut desk, 300);
    assert!(matches!(desk.test.shell.over.get_untracked(), Some(Over::Cite(_))));
    assert_eq!(main_text(&desk), MAIN);
}

#[test]
fn an_answer_does_not_follow_into_another_project() {
    let mut desk = paper(MAIN, Some(REFS));
    desk.make(&[("Other/main.tex", MAIN), ("Other/refs.bib", REFS)]);
    let made = answers(&desk, Ok((200, PERELMAN)));
    let holds = made.goes_on.clone();
    let held = holds.lock().unwrap();
    ask(&mut desk, " holds");
    desk.test.type_in("math/0211159v1");
    desk.test.press(NamedKey::Enter);
    desk.until("it is asked", |_| !made.asked.lock().unwrap().is_empty());
    let first = desk.test.session().source.file.path();
    let other = desk.at("Other");
    desk.open(&other);
    drop(held);
    rest(&mut desk, 300);
    assert!(!is_over(&desk), "the sheet was about the first project");
    assert_ne!(desk.test.session().source.file.path(), first);
    assert_eq!(main_text(&desk), MAIN);
    assert_eq!(std::fs::read_to_string(first).unwrap(), MAIN);
    assert_eq!(std::fs::read_to_string(desk.at("Book/refs.bib")).unwrap(), REFS);
}

#[test]
fn the_key_that_opened_a_form_does_not_close_it_when_it_comes_up() {
    let mut desk = paper(MAIN, Some(REFS));
    let made = answers(&desk, Ok((200, PERELMAN)));
    let holds = made.goes_on.clone();
    let held = holds.lock().unwrap();
    ask(&mut desk, " holds");
    desk.test.type_in("math/0211159v1");
    let enter = |desk: &mut Desk, is_down: bool, modifiers| {
        let window = &mut desk.test.window;
        match is_down {
            true => window.key_down(Key::Named(NamedKey::Enter), Code::Enter, modifiers),
            false => window.key_up(Key::Named(NamedKey::Enter), Code::Enter, modifiers),
        };
        desk.test.settle();
    };
    enter(&mut desk, true, Modifiers::empty());
    rest(&mut desk, 60);
    enter(&mut desk, false, Modifiers::empty());
    assert!(is_over(&desk));
    // Nor does the way to add it, before there is anything to add.
    enter(&mut desk, true, Modifiers::CONTROL);
    enter(&mut desk, false, Modifiers::CONTROL);
    assert!(is_over(&desk));
    // A key that goes down on the button itself is meant for it.
    rest(&mut desk, 40);
    enter(&mut desk, true, Modifiers::empty());
    enter(&mut desk, false, Modifiers::empty());
    assert!(!is_over(&desk));
    drop(held);
}

#[test]
fn nothing_is_asked_while_looking_up_is_switched_off() {
    let mut desk = paper(MAIN, Some(REFS));
    let made = answers(&desk, Ok((200, PERELMAN)));
    desk.test.shell.lookups.set(false);
    ask(&mut desk, " holds");
    desk.test.type_in("math/0211159v1");
    desk.test.press(NamedKey::Enter);
    rest(&mut desk, 100);
    assert!(made.asked.lock().unwrap().is_empty() && !adding(&desk).is_ready());
}

#[test]
fn a_first_bibliography_is_made_together_with_what_names_it() {
    let bare = MAIN.replace("\\bibliography{refs}\n", "").replace("\\cite[Thm.~2]{tao06}", "");
    let mut desk = paper(&bare, None);
    answers(&desk, Ok((200, PERELMAN)));
    ask(&mut desk, " holds");
    desk.test.type_in("math/0211159v1");
    desk.test.press(NamedKey::Enter);
    desk.until("the entry is shown", |desk| adding(desk).is_ready());
    assert!(!desk.at("Book/references.bib").exists(), "nothing is made before it is agreed to");
    desk.test.window.key_press(Key::Named(NamedKey::Enter), Code::Unidentified, Modifiers::CONTROL);
    desk.until("it is added", |desk| {
        let told = matches!(desk.test.shell.over.get_untracked(), Some(Over::Adding(_))).then(|| adding(desk).told());
        assert_eq!(told.flatten(), None);
        !is_over(desk)
    });
    let now = main_text(&desk);
    assert!(now.contains("bound\\cite{perelman2002} holds"), "{now}");
    assert!(now.contains("\\bibliographystyle{plain}\n\\bibliography{references}\n\\end{document}"), "{now}");
    let book = desk.test.shell.sources.text_of(&desk.at("Book/references.bib")).unwrap();
    assert!(book.starts_with("@misc{perelman2002,\n"), "{book}");
    // The style that is written prints no number of a preprint, so the entry has it as a note.
    assert!(book.contains("{arXiv:math/0211159v1}"), "{book}");
}

#[test]
fn a_key_that_was_taken_meanwhile_and_a_broken_entry_are_not_added() {
    let mut desk = paper(MAIN, Some(REFS));
    answers(&desk, Ok((200, PERELMAN)));
    ask(&mut desk, " holds");
    desk.test.type_in("math/0211159v1");
    desk.test.press(NamedKey::Enter);
    desk.until("the entry is shown", |desk| adding(desk).is_ready());
    let more = format!("{REFS}\n@misc{{Perelman2002, title={{Another}}}}\n");
    fs::write(desk.at("Book/refs.bib"), &more).unwrap();
    desk.test.window.key_press(Key::Named(NamedKey::Enter), Code::Unidentified, Modifiers::CONTROL);
    desk.until("it is said", |desk| adding(desk).told().is_some());
    assert!(adding(&desk).told().unwrap().contains("differs only in capitals"));
    assert_eq!((main_text(&desk).as_str(), fs::read_to_string(desk.at("Book/refs.bib")).unwrap()), (MAIN, more));
}

#[test]
fn nothing_that_is_typed_or_clicked_while_a_bibliography_is_read_stops_it() {
    let mut desk = paper(MAIN, Some(REFS));
    let source = desk.test.session().source.clone();
    let click = |desk: &mut Desk| {
        desk.test.window.pointer_down(700.0, 5.0);
        desk.test.window.pointer_up(700.0, 5.0);
    };
    source.select(3..3);
    source.select(source.file.text().find(" holds").map(|at| at..at).unwrap());
    desk.test.focus(Region::Tabs);
    // The list is typed in at once, before anything is read.
    desk.test.window.key_press(Key::Character("C".into()), Code::Unidentified, Modifiers::CONTROL | Modifiers::SHIFT);
    desk.test.settle();
    let is_read = |desk: &Desk| match desk.test.shell.over.get_untracked() {
        Some(Over::Cite(list)) => list.is_read(),
        _ => false,
    };
    for letter in "nash".chars() {
        desk.test.window.key_press(Key::Character(letter.to_string()), Code::Unidentified, Modifiers::empty());
    }
    desk.until("the bibliography is read", is_read);
    desk.test.press(NamedKey::Escape);
    assert_eq!(main_text(&desk), MAIN, "no letter went into the paper");

    // The answer comes and it is clicked while what is there is compared.
    answers(&desk, Ok((200, PERELMAN)));
    ask(&mut desk, " holds");
    desk.test.type_in("math/0211159v1");
    desk.test.press(NamedKey::Enter);
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !adding(&desk).is_ready() {
        assert!(std::time::Instant::now() < end, "no answer came");
        desk.test.window.key_press(Key::Named(NamedKey::ArrowDown), Code::Unidentified, Modifiers::empty());
        desk.test.settle();
    }
    // To add it twice adds it once.
    for _ in 0..3 {
        desk.test.window.key_press(Key::Named(NamedKey::Enter), Code::Unidentified, Modifiers::CONTROL);
    }
    click(&mut desk);
    desk.until("it is added", |desk| !is_over(desk));
    assert_eq!(main_text(&desk).matches("perelman2002").count(), 1);
    assert_eq!(refs(&desk).matches("perelman2002").count(), 1);

    // Where the text has changed since, nothing is cited, and that is said.
    ask(&mut desk, "Last line");
    desk.test.type_in("nash");
    source.writing.replace(&[(0..0, "% ".into())], Some(2));
    desk.test.press(NamedKey::Enter);
    desk.until("it is said", |desk| {
        desk.test.shell.note.get_untracked().is_some_and(|told| told.contains("was not cited"))
    });
    assert!(!main_text(&desk).contains("nash50"));
}

#[test]
fn a_first_citation_at_the_end_of_a_text_in_typst_is_before_its_bibliography() {
    let mut desk = desk();
    desk.make(&[("Book/main.typ", "= Flows\n\nAs shown by ")]);
    let book = desk.at("Book");
    desk.open(&book);
    answers(&desk, Ok((200, PERELMAN)));
    let source = desk.test.session().source.clone();
    let end = source.file.text().len();
    ask(&mut desk, "As shown");
    desk.test.press(NamedKey::Escape);
    source.select(end..end);
    desk.test.focus(Region::Tabs);
    desk.test.window.key_press(Key::Character("C".into()), Code::Unidentified, Modifiers::CONTROL | Modifiers::SHIFT);
    desk.test.settle();
    desk.until(
        "the bibliographies are read",
        |desk| matches!(desk.test.shell.over.get_untracked(), Some(Over::Cite(list)) if list.is_read()),
    );
    desk.test.type_in("math/0211159v1");
    desk.test.press(NamedKey::Enter);
    desk.until("the entry is shown", |desk| adding(desk).is_ready());
    desk.test.window.key_press(Key::Named(NamedKey::Enter), Code::Unidentified, Modifiers::CONTROL);
    desk.until("it is added", |desk| !is_over(desk));
    assert_eq!(main_text(&desk), "= Flows\n\nAs shown by @perelman2002\n\n#bibliography(\"references.bib\")\n");
}

#[test]
fn what_is_not_found_here_is_not_taken_for_missing() {
    // One of the two is somewhere where only TeX looks.
    let main = MAIN.replace("{refs}", "{refs, library}").replace("{tao06}", "{gauss}");
    let mut desk = paper(&main, Some(REFS));
    ask(&mut desk, "}.\n\nLast");
    // What was begun is in the field already, with the caret behind it.
    for _ in 0.."gauss".len() {
        desk.test.press(NamedKey::Backspace);
    }
    desk.test.type_in("nash");
    desk.test.press(NamedKey::Enter);
    desk.until("it is cited", |desk| main_text(desk).contains("nash50"));
    assert!(main_text(&desk).contains("{gauss, nash50}"), "{}", main_text(&desk));

    // What a macro names is not known, and the paper gets no second one.
    let mut desk = paper(&MAIN.replace("{refs}", "{\\refs}"), None);
    answers(&desk, Ok((200, PERELMAN)));
    ask(&mut desk, " holds");
    desk.test.type_in("math/0211159v1");
    desk.test.press(NamedKey::Enter);
    desk.until("the entry is shown", |desk| adding(desk).is_ready());
    desk.test.window.key_press(Key::Named(NamedKey::Enter), Code::Unidentified, Modifiers::CONTROL);
    desk.until("it is said", |desk| adding(desk).told().is_some());
    assert!(adding(&desk).told().unwrap().contains("not followed here"));
    assert!(!desk.at("Book/references.bib").exists());
}

/// How long the list takes with a large bibliography. The numbers are in the evidence.
#[test]
#[ignore = "measures"]
fn five_thousand_entries_are_listed_and_searched() {
    use std::fmt::Write as _;
    use std::time::Instant;
    let mut refs = String::new();
    for i in 0..5000 {
        let (who, what) = (["Noether", "Hopf", "Lax", "Tao"][i % 4], ["Bounds", "Flows", "Groups"][i % 3]);
        let _ = write!(
            refs,
            "@article{{k{i},\n  author = {{{who}, A. and Riesz, B.}},\n  title = {{Uniform {what}, Part {i}}},\n  journal = {{Journal of {what}}},\n  year = {{{}}},\n  doi = {{10.1000/x.{i}}}\n}}\n\n",
            1900 + i % 120
        );
    }
    let mut desk = paper(MAIN, Some(&refs));
    for round in ["first", "again"] {
        let began = Instant::now();
        ask(&mut desk, " holds");
        println!("{round}: the list is there after {:?}", began.elapsed());
        for letter in "noether 1984 part".chars() {
            let began = Instant::now();
            desk.test.type_in(&letter.to_string());
            println!("{letter:?}: {:?}", began.elapsed());
        }
        desk.test.press(NamedKey::Escape);
    }
}
