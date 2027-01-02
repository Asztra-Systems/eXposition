//! Closing the window, quitting and leaving a project, and what is never lost by it unasked.

use exposition_workspace::files::ContentHash;
use exposition_workspace::state::Lock;
use floem::event::WindowEvent;

use super::outside::kept;
use super::projects::{Desk, desk, patiently};
use super::*;
use crate::assistant::thread::{Origin, Passage};
use crate::file::SaveState;
use crate::opening::Wanted;
use crate::over::Question;
use crate::restoring::Phase;
use crate::widgets::Emphasis;

const CHAPTER: &str = "Book/closed/proof.tex";
const NOTES: &str = "Book/notes.md";

/// A file that cannot be written, since a folder has its place for now.
struct Blocked {
    path: PathBuf,
}

impl Blocked {
    fn new(desk: &Desk, path: &str) -> Self {
        let path = desk.at(path);
        patiently(|| fs::rename(&path, path.with_extension("aside")));
        fs::create_dir(&path).unwrap();
        Self { path }
    }

    fn end(self) {
        fs::remove_dir(&self.path).unwrap();
        fs::rename(self.path.with_extension("aside"), &self.path).unwrap();
    }

    fn on_disk(&self) -> String {
        fs::read_to_string(self.path.with_extension("aside")).unwrap()
    }
}

/// A paper with a chapter in front.
fn book() -> Desk {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    desk.open(&book.join("closed/proof.tex"));
    desk
}

fn file(desk: &Desk, path: &str) -> Rc<OpenFile> {
    desk.test.shell.sources.find(&desk.at(path)).unwrap().file.clone()
}

/// The book with text in a chapter that cannot be saved. It is kept elsewhere until somebody gives it up.
fn blocked() -> (Desk, Blocked) {
    let mut desk = book();
    let block = Blocked::new(&desk, CHAPTER);
    desk.test.type_in("Mine. ");
    desk.until("the save failed", |desk| {
        matches!(file(desk, CHAPTER).save_state.get_untracked(), SaveState::Failed(_))
    });
    desk.until("it is kept", |desk| kept(desk, CHAPTER).is_some());
    (desk, block)
}

impl Desk {
    /// As the close button and the taskbar do it.
    pub fn request_close(&mut self) {
        self.test.window.dispatch_event(Event::Window(WindowEvent::CloseRequested));
        self.test.see_what_follows();
    }

    fn quit(&mut self) {
        self.test.shell.quit();
        self.test.settle();
    }

    pub fn is_closed(&self) -> bool {
        self.test.window.is_window_closed()
    }

    fn asked(&self) -> Option<Rc<Question>> {
        match self.test.shell.over.get_untracked() {
            Some(Over::Question(asked)) => Some(asked),
            _ => None,
        }
    }

    /// Take the choice that is not the safe one.
    pub fn discard(&mut self) {
        self.test.press_once(NamedKey::Tab);
        self.test.press_once(NamedKey::Enter);
    }

    fn waits_for_the_end(&mut self) {
        for _ in 0..500 {
            if self.is_closed() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
            self.test.see_what_follows();
        }
        panic!("it never came to an end");
    }

    fn type_to_lemma(&mut self, text: &str) {
        self.test.focus(Region::Lemma);
        self.test.type_in(text);
    }
}

impl Test {
    /// Less time goes by here than a save waits for. So none is under way when the window closes.
    fn press_once(&mut self, key: NamedKey) {
        for _ in 0..3 {
            self.window.settle().unwrap();
            self.window.advance_clock(Duration::from_millis(20));
        }
        let code = if key == NamedKey::Enter { Code::Enter } else { Code::Unidentified };
        self.window.key_press(Key::Named(key), code, Modifiers::empty());
        self.see_what_follows();
    }

    /// Nobody is there to hear what still arrives for a window that is closed.
    fn see_what_follows(&mut self) {
        if !self.window.is_window_closed() {
            self.window.settle().unwrap();
        }
    }
}

fn labels(asked: &Question) -> Vec<&str> {
    asked.choices.iter().map(|choice| choice.label.as_str()).collect()
}

/// The choices that are coloured.
fn coloured(asked: &Question) -> Vec<&str> {
    let is_coloured = |at: &usize| asked.choices[*at].emphasis == Emphasis::Primary;
    (0..asked.choices.len()).filter(is_coloured).map(|at| labels(asked)[at]).collect()
}

#[test]
fn what_keeps_unsaved_work_is_what_stands_out() {
    let (mut desk, _block) = blocked();
    desk.request_close();
    assert_eq!(coloured(&desk.asked().unwrap()), ["Stay"]);
    desk.test.press(NamedKey::Escape);
    desk.quit();
    desk.until("it is asked", |desk| desk.asked().is_some());
    assert_eq!(coloured(&desk.asked().unwrap()), ["Stay"]);
    desk.test.press(NamedKey::Escape);
    // A message that is not sent is about the project, whatever its main document is.
    let mut desk = book();
    desk.test.control("j");
    desk.type_to_lemma("a question");
    desk.test.shell.set_main(&desk.at(CHAPTER));
    assert!(desk.asked().is_none());
    assert!(desk.test.shell.is_main(&desk.at(CHAPTER)));
    assert_eq!(desk.test.draft(), "a question");
    // To delete is what was asked for, and nothing is lost by it.
    let asked = Question::new("Delete it?", "", "Cancel").or("Delete", |_| {});
    assert_eq!(coloured(&asked), ["Delete"]);
}

#[test]
fn no_number_of_requests_to_close_discards_anything() {
    let (mut desk, block) = blocked();
    desk.open(&desk.at("Book/main.tex"));
    desk.request_close();
    let asked = desk.asked().expect("it is asked");
    assert_eq!(asked.title, "closed/proof.tex is not saved");
    assert!(asked.text.contains("the last changes in closed/proof.tex"), "{}", asked.text);
    assert_eq!(labels(&asked), ["Stay", "Discard and close"]);
    assert_eq!(desk.front(), Some(desk.at(CHAPTER)), "what stands in the way is in view");
    // The close button, the taskbar and the key, again and again.
    for _ in 0..3 {
        desk.request_close();
        desk.test.window.double_click(1440.0 - 20.0, 12.0);
        desk.test.settle();
        desk.test.control("q");
        assert!(desk.asked().is_some_and(|now| Rc::ptr_eq(&now, &asked)), "there is one question");
    }
    assert!(!desk.is_closed() && !desk.test.shell.quitting.get_untracked());

    // Its first choice has the keyboard, and stays. So does Escape.
    for key in [NamedKey::Enter, NamedKey::Escape] {
        desk.request_close();
        desk.test.press(key);
        assert!(desk.asked().is_none() && !desk.is_closed());
        assert_eq!(file(&desk, CHAPTER).text(), "Mine. A closed proof.\n");
    }
    assert_eq!(block.on_disk(), "A closed proof.\n");
    block.end();
    desk.test.focus(Region::Tabs);
    desk.test.type_in("Still ");
    desk.until("it is saved after all", |desk| desk.read(CHAPTER).as_deref() == Some("Mine. Still A closed proof.\n"));
}

#[test]
fn a_double_click_on_the_close_button_only_asks() {
    let (mut desk, _block) = blocked();
    desk.test.window.double_click(1440.0 - 20.0, 12.0);
    desk.test.settle();
    assert!(!desk.is_closed() && desk.asked().is_some());
}

#[test]
fn the_window_closes_once_it_is_agreed_to_lose_the_changes() {
    let (mut desk, block) = blocked();
    desk.request_close();
    assert!(kept(&desk, CHAPTER).is_some());
    desk.discard();
    assert!(desk.is_closed());
    assert_eq!((block.on_disk(), kept(&desk, CHAPTER)), ("A closed proof.\n".into(), None));
}

#[test]
fn nothing_is_asked_when_all_can_be_saved() {
    let mut desk = book();
    file(&desk, CHAPTER).write_in(&[(0..0, "Mine. ".into())]);
    desk.request_close();
    assert!(desk.is_closed());
    assert_eq!(desk.read(CHAPTER).unwrap(), "Mine. A closed proof.\n");
}

#[test]
fn what_can_be_saved_when_it_is_answered_is_saved() {
    let (mut desk, block) = blocked();
    desk.request_close();
    desk.test.settle();
    block.end();
    desk.discard();
    assert!(desk.is_closed());
    assert_eq!(desk.read(CHAPTER).unwrap(), "Mine. A closed proof.\n");
}

#[test]
fn what_was_not_named_is_asked_about_anew() {
    let (mut desk, _block) = blocked();
    desk.test.shell.open(&desk.at(NOTES));
    desk.test.settle();
    let _other = Blocked::new(&desk, NOTES);
    desk.request_close();
    // As Lemma may write while it is asked, or the last letters arrive.
    file(&desk, NOTES).write_in(&[(0..0, "Also mine. ".into())]);
    desk.discard();
    let asked = desk.asked().expect("another file is unsaved");
    assert!(asked.text.contains("closed/proof.tex, notes.md"), "{}", asked.text);
    // The same file, with more in it than when it was named.
    file(&desk, CHAPTER).write_in(&[(0..0, "More. ".into())]);
    desk.discard();
    assert!(desk.asked().is_some_and(|now| !Rc::ptr_eq(&now, &asked)) && !desk.is_closed());
    desk.discard();
    assert!(desk.is_closed());
}

#[test]
fn a_double_click_on_a_choice_does_not_answer_the_question_that_follows() {
    let (mut desk, _block) = blocked();
    desk.request_close();
    desk.test.settle();
    let asked = desk.asked().expect("it is asked");
    file(&desk, CHAPTER).write_in(&[(0..0, "More. ".into())]);
    let button = *desk.test.shell.stops_over.borrow().last().unwrap();
    let at = button.visual_rect().center();
    desk.test.window.double_click(at.x, at.y);
    // It came late, because the attempt to save took so long.
    desk.test.window.advance_clock(Duration::from_millis(100));
    desk.test.see_what_follows();
    let now = desk.asked().expect("it is asked anew");
    assert!(!desk.is_closed() && !Rc::ptr_eq(&now, &asked));
    // Once there was time to read it, a click counts.
    desk.test.settle();
    desk.test.window.click(at.x, at.y);
    assert!(desk.is_closed());
}

#[test]
fn only_a_question_about_a_loss_has_to_be_read_first() {
    let mut desk = book();
    let is_done = Rc::new(Cell::new(false));
    let done = is_done.clone();
    desk.test.shell.ask(Question::new("Delete it?", "", "Cancel").or("Delete", move |_| done.set(true)));
    desk.test.window.settle().unwrap();
    let button = *desk.test.shell.stops_over.borrow().last().unwrap();
    let at = button.visual_rect().center();
    desk.test.window.click(at.x, at.y);
    assert!(is_done.get());
}

#[test]
fn a_click_beside_the_choices_takes_nothing_from_the_keyboard() {
    let (mut desk, _block) = blocked();
    let click_beside = |desk: &mut Desk| {
        let stay = desk.test.shell.stops_over.borrow()[0];
        let at = stay.visual_rect();
        desk.test.window.click(at.x0 - 20.0, at.center().y);
        stay
    };
    desk.request_close();
    desk.test.settle();
    click_beside(&mut desk);
    desk.test.press(NamedKey::Enter);
    assert!(desk.asked().is_none() && !desk.is_closed(), "to stay has the keyboard");

    // As the second click of a double click, when the question came just now.
    desk.request_close();
    let stay = click_beside(&mut desk);
    stay.request_focus();
    desk.test.press_once(NamedKey::Enter);
    assert!(desk.asked().is_none(), "the key counts at once");
}

#[test]
fn a_message_to_lemma_is_asked_about_like_a_file() {
    let mut desk = book();
    desk.test.control("j");
    desk.type_to_lemma("a question");
    desk.request_close();
    let asked = desk.asked().expect("it is asked");
    assert!(asked.text.contains("your message to Lemma"), "{}", asked.text);
    desk.test.press(NamedKey::Escape);
    assert_eq!(desk.test.draft(), "a question");

    // The passage alone counts too.
    let thread = desk.test.shell.assistant.thread();
    thread.set_draft("");
    let passage = Passage {
        path: desk.at("Book/main.tex"),
        file: "main.tex".into(),
        text: "A closed proof.".into(),
        range: None,
        origin: Origin::Page { hash: ContentHash::of(b"") },
    };
    thread.attach(passage.clone());
    desk.request_close();
    assert!(desk.asked().expect("it is asked").text.contains("passage"));
    desk.test.press(NamedKey::Escape);
    assert_eq!(thread.attached.get_untracked(), Some(passage));

    let _block = Blocked::new(&desk, CHAPTER);
    file(&desk, CHAPTER).write_in(&[(0..0, "Mine. ".into())]);
    thread.set_draft("a question");
    desk.request_close();
    let text = desk.asked().expect("it is asked").text.clone();
    assert!(text.contains("closed/proof.tex") && text.contains("your message to Lemma"), "all in one: {text}");
    desk.discard();
    assert!(desk.is_closed());
}

#[test]
fn of_many_files_the_first_are_named_and_the_rest_counted() {
    let mut desk = desk();
    let names: Vec<String> = (1..=7).map(|number| format!("Notes/{number}.md")).collect();
    names.iter().for_each(|name| desk.make(&[(name, "Ours.\n")]));
    desk.open(&desk.at("Notes"));
    for name in &names {
        desk.open(&desk.at(name));
        fs::write(desk.at(name), "Theirs.\n").unwrap();
        file(&desk, name).write_in(&[(0..0, "Mine. ".into())]);
    }
    desk.until("each was tried", |desk| {
        names.iter().all(|name| matches!(file(desk, name).save_state.get_untracked(), SaveState::ChangedOnDisk))
    });
    desk.request_close();
    let asked = desk.asked().expect("it is asked");
    assert_eq!(asked.title, "Not everything is saved");
    assert!(asked.text.contains("1.md, 2.md, 3.md, 4.md and 3 more files"), "{}", asked.text);
    desk.discard();
    assert!(desk.is_closed());
    assert_eq!(desk.read("Notes/7.md").unwrap(), "Theirs.\n");
}

#[test]
fn leaving_a_project_asks_once_about_all_of_it() {
    let (mut desk, block) = blocked();
    let other = desk.book("Other");
    desk.test.control("j");
    desk.type_to_lemma("a question");
    desk.open(&other);
    let asked = desk.asked().expect("it is asked");
    assert_eq!(labels(&asked), ["Stay", "Discard and leave"]);
    // The message stays with the conversation about this project.
    assert!(asked.text.contains("closed/proof.tex") && !asked.text.contains("Lemma"), "{}", asked.text);
    desk.test.press(NamedKey::Escape);
    assert_eq!(desk.test.shell.sources.folder.get_untracked(), Some(desk.at("Book")));
    assert_eq!(
        (desk.test.draft(), file(&desk, CHAPTER).text()),
        ("a question".into(), "Mine. A closed proof.\n".into())
    );

    // To close the window is something else than to leave the project, so that is asked instead.
    desk.open(&other);
    desk.request_close();
    assert_eq!(labels(&desk.asked().expect("it is asked")), ["Stay", "Discard and close"]);
    desk.test.press(NamedKey::Escape);
    desk.open(&other);
    desk.discard();
    desk.test.settle();
    assert_eq!(desk.test.shell.sources.folder.get_untracked(), Some(other));
    assert!(desk.asked().is_none() && desk.test.draft().is_empty());
    assert_eq!(block.on_disk(), "A closed proof.\n");
    desk.open(&desk.at("Book"));
    assert_eq!(desk.test.draft(), "a question");
}

#[test]
fn nothing_is_discarded_unless_the_project_is_left() {
    let (mut desk, block) = blocked();
    let (book, other, elsewhere) = (desk.at("Book"), desk.book("Other"), desk.at("Elsewhere"));
    desk.open(&other);
    // By the time of the answer it cannot be opened.
    fs::rename(&other, &elsewhere).unwrap();
    desk.discard();
    desk.test.settle();
    assert!(desk.asked().is_none() && desk.test.shell.trouble.with_untracked(Option::is_some));
    assert_eq!(desk.test.shell.sources.folder.get_untracked(), Some(book));
    assert_eq!(file(&desk, CHAPTER).text(), "Mine. A closed proof.\n");
    assert!(kept(&desk, CHAPTER).is_some(), "it is still open");

    fs::rename(&elsewhere, &other).unwrap();
    desk.open(&other);
    desk.discard();
    desk.test.settle();
    assert_eq!(desk.test.shell.sources.folder.get_untracked(), Some(other));
    assert_eq!((block.on_disk(), kept(&desk, CHAPTER)), ("A closed proof.\n".into(), None));
}

#[test]
fn a_file_that_comes_along_is_not_discarded() {
    let mut desk = book();
    desk.open(&desk.at(NOTES));
    for path in [CHAPTER, NOTES] {
        fs::write(desk.at(path), "Theirs.\n").unwrap();
        file(&desk, path).write_in(&[(0..0, "Mine. ".into())]);
        desk.until("it is kept", |desk| kept(desk, path).is_some());
    }
    let folder = desk.at("Book/closed");
    desk.test.shell.enter(&folder, Wanted { main: Some(desk.at(CHAPTER)), ..Wanted::default() });
    desk.test.settle();
    desk.discard();
    desk.test.settle();
    assert_eq!(desk.test.shell.sources.folder.get_untracked(), Some(folder));
    assert_eq!(file(&desk, CHAPTER).text(), "Mine. A closed proof.\n");
    assert!(kept(&desk, CHAPTER).is_some() && kept(&desk, NOTES).is_none());
}

#[test]
fn what_lies_over_the_window_is_not_lost_and_neither_is_the_request() {
    let mut desk = book();
    fs::write(desk.at(CHAPTER), "Theirs.\n").unwrap();
    file(&desk, CHAPTER).write_in(&[(0..0, "Mine. ".into())]);
    let shell = desk.test.shell.clone();
    // A list holds nothing, so it makes room for the question.
    desk.test.control("p");
    assert!(matches!(shell.over.get_untracked(), Some(Over::Palette(_))));
    desk.request_close();
    assert!(desk.asked().is_some());
    desk.test.press(NamedKey::Escape);

    // What is typed into a form would go with it.
    shell.new_paper();
    desk.test.settle();
    desk.test.type_in("A new paper");
    let Some(Over::NewPaper(form)) = shell.over.get_untracked() else { panic!("the form is there") };
    desk.request_close();
    let is_there = |desk: &Desk| matches!(desk.test.shell.over.get_untracked(), Some(Over::NewPaper(now)) if Rc::ptr_eq(&now, &form));
    assert!(is_there(&desk) && !desk.is_closed());
    let reason = shell.trouble.get_untracked().expect("it is said why");
    assert!(reason.contains("closed/proof.tex"), "{reason}");
    desk.quit();
    assert!(is_there(&desk) && !shell.quitting.get_untracked());
    // What it names may be saved by then.
    desk.test.window.advance_clock(Duration::from_secs(12));
    desk.test.settle();
    assert_eq!(shell.trouble.get_untracked(), None, "it is not said for good");
}

#[test]
fn files_that_are_being_written_keep_the_window_open() {
    let mut desk = book();
    desk.until("the project was gone through", |desk| {
        desk.test.shell.state.tracked().is_some_and(|timeline| timeline.versions().is_ok_and(|all| !all.is_empty()))
    });
    // Pages that arrive while the window goes find nothing to be shown in.
    desk.until("the paper was typeset", |desk| {
        let (paper, reader) = (desk.test.session().paper.clone(), desk.test.session().viewer.reader.clone());
        let is_made = paper.build.with_untracked(Option::is_some);
        !paper.building.get_untracked() && is_made == reader.shown.with_untracked(Option::is_some)
    });
    let shell = desk.test.shell.clone();
    let version = Rc::new(shell.state.tracked().unwrap().versions().unwrap().remove(0));
    shell.ask_to_restore(&version, exposition_workspace::history::restore::Scope::Project);
    let phase = |desk: &Desk| match desk.test.shell.over.get_untracked() {
        Some(Over::Restore(restoring)) => Some(restoring.phase),
        _ => None,
    };
    desk.until("the plan is there", |desk| {
        phase(desk).is_some_and(|phase| matches!(phase.get_untracked(), Phase::Ready { .. }))
    });
    let phase_now = phase(&desk).unwrap();
    phase_now.set(Phase::Writing);
    desk.request_close();
    desk.quit();
    assert!(!desk.is_closed() && !shell.quitting.get_untracked());
    assert!(phase(&desk).is_some(), "it goes on");
    assert!(shell.note.get_untracked().is_some(), "it is said why");
    phase_now.set(Phase::Refused(String::new()));
    desk.request_close();
    assert!(desk.is_closed());
}

#[test]
fn quitting_asks_before_lemma_is_told_and_again_about_what_was_typed_since() {
    let mut desk = book();
    let shell = desk.test.shell.clone();
    // Lemma runs, and takes its time to end.
    let running = Lock::try_take(&shell.state.lemma_lock()).unwrap().unwrap();
    desk.test.control("j");
    desk.type_to_lemma("a question");
    desk.quit();
    let asked = desk.asked().expect("it is asked");
    assert_eq!(labels(&asked), ["Stay", "Discard and quit"]);
    assert!(!shell.quitting.get_untracked(), "Lemma was not told yet");
    desk.test.press(NamedKey::Escape);
    assert!(!shell.quitting.get_untracked());

    desk.quit();
    desk.discard();
    assert!(shell.quitting.get_untracked() && !desk.is_closed());
    desk.type_to_lemma(", and more");
    let _block = Blocked::new(&desk, CHAPTER);
    file(&desk, CHAPTER).write_in(&[(0..0, "Mine. ".into())]);
    // It is on its way already.
    desk.request_close();
    assert!(!desk.is_closed() && desk.asked().is_none());
    drop(running);
    desk.until("it is asked about what is new", |desk| desk.asked().is_some());
    assert!(desk.asked().unwrap().text.contains("closed/proof.tex"));
    assert!(!shell.quitting.get_untracked(), "nothing is ended while it is asked");
    desk.test.press(NamedKey::Escape);
    assert_eq!(desk.test.draft(), "a question, and more");

    desk.quit();
    desk.discard();
    desk.waits_for_the_end();
}

#[test]
fn quitting_saves_what_was_typed_while_lemma_ended() {
    let mut desk = book();
    let running = Lock::try_take(&desk.test.shell.state.lemma_lock()).unwrap().unwrap();
    desk.quit();
    assert!(desk.test.shell.quitting.get_untracked() && desk.asked().is_none());
    file(&desk, CHAPTER).write_in(&[(0..0, "Mine. ".into())]);
    drop(running);
    desk.waits_for_the_end();
    assert_eq!(desk.read(CHAPTER).unwrap(), "Mine. A closed proof.\n");
}

/// Another program that lets nobody else at a file, for as long as a save tries again.
#[cfg(windows)]
fn held_elsewhere(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new().read(true).write(true).share_mode(0).open(path).unwrap()
}

/// Begin to save what is typed in the chapter, and return while that save still waits for the file. It gets there a
/// moment later, with what the other program has done `last`.
#[cfg(windows)]
fn while_it_is_saved(desk: &mut Desk, last: impl FnOnce(&mut fs::File) + Send + 'static) {
    let mut held = held_elsewhere(&desk.at(CHAPTER));
    desk.test.window.type_text("Mine. ");
    desk.test.settle();
    assert_ne!(file(desk, CHAPTER).save_state.get_untracked(), SaveState::Saved, "it cannot get there");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        last(&mut held);
    });
}

#[cfg(windows)]
#[test]
fn quitting_during_a_save_waits_for_it_and_saves_what_comes_later() {
    let mut desk = book();
    let running = Lock::try_take(&desk.test.shell.state.lemma_lock()).unwrap().unwrap();
    while_it_is_saved(&mut desk, |_| ());
    desk.quit();
    assert!(desk.asked().is_none() && desk.test.shell.quitting.get_untracked());
    assert_eq!(desk.read(CHAPTER).unwrap(), "Mine. A closed proof.\n");
    // Lemma ends late, and there is time to go on.
    file(&desk, CHAPTER).write_in(&[(0..0, "Also mine. ".into())]);
    drop(running);
    desk.waits_for_the_end();
    assert_eq!(desk.read(CHAPTER).unwrap(), "Also mine. Mine. A closed proof.\n");
}

#[cfg(windows)]
#[test]
fn quitting_during_a_save_that_finds_another_version_asks_every_time() {
    use std::io::Write;
    let mut desk = book();
    while_it_is_saved(&mut desk, |held| {
        held.set_len(0).unwrap();
        held.write_all(b"Theirs.\n").unwrap();
    });
    for later in ["Later. ", "Later still. ", ""] {
        desk.quit();
        assert!(desk.asked().is_some_and(|asked| asked.text.contains("closed/proof.tex")), "before {later:?}");
        assert!(!desk.test.shell.quitting.get_untracked());
        desk.test.press(NamedKey::Escape);
        file(&desk, CHAPTER).write_in(&[(0..0, later.into())]);
    }
    assert_eq!(desk.read(CHAPTER).unwrap(), "Theirs.\n");
    desk.quit();
    desk.discard();
    desk.waits_for_the_end();
    assert_eq!(desk.read(CHAPTER).unwrap(), "Theirs.\n");
}

#[test]
fn another_version_that_comes_while_lemma_ends_is_asked_about() {
    let mut desk = book();
    let running = Lock::try_take(&desk.test.shell.state.lemma_lock()).unwrap().unwrap();
    desk.test.type_in("Mine. ");
    desk.quit();
    assert!(desk.test.shell.quitting.get_untracked() && desk.asked().is_none(), "all of it is saved");
    patiently(|| fs::write(desk.at(CHAPTER), "Theirs.\n"));
    file(&desk, CHAPTER).write_in(&[(0..0, "Later. ".into())]);
    drop(running);
    desk.until("it is asked", |desk| desk.asked().is_some());
    assert!(!desk.test.shell.quitting.get_untracked() && !desk.is_closed());
    assert_eq!(desk.read(CHAPTER).unwrap(), "Theirs.\n");
    assert_eq!(file(&desk, CHAPTER).text(), "Later. Mine. A closed proof.\n");
}

#[test]
fn nothing_of_a_window_outlives_it() {
    let mut desk = book();
    desk.make(&[("Book/One.lean", "-- One.\n")]);
    fs::write(desk.at("Book/nash.pdf"), super::citing::old()).unwrap();
    for name in ["One.lean", "nash.pdf"] {
        desk.open(&desk.at("Book").join(name));
    }
    desk.test.control(",");
    let Test { window, shell, folder, .. } = desk.test;
    let left = Rc::downgrade(&shell);
    drop((window, shell));
    assert_eq!(left.strong_count(), 0);
    drop(folder);
}
