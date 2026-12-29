//! When pages come, and what is said about them until then, for a paper that is typeset while
//! it is written. A stand-in typesets here: it is as slow as it is told to be, fails where a
//! text says `#wrong`, and needs no program.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Instant;

use exposition_workspace::tex::mapping::{MappingStats, PageMapping};
use exposition_workspace::tex::page::PageView;
use exposition_workspace::tex::pdf::PdfDocument;
use exposition_workspace::tex::{Build, CancelFlag, Diagnostic, Job, Outcome, Severity, Source, Taken, Typesetter};
use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text::Document;

use super::projects::{Desk, desk};
use super::*;
use crate::paper::STAND_IN;
use crate::reader::pdf_from;

#[derive(Default)]
struct StandIn {
    takes: Mutex<Duration>,
    number: AtomicI64,
    /// How long each of them ran, and whether it came to an end.
    runs: Mutex<Vec<(Duration, bool)>>,
}

impl Typesetter for StandIn {
    fn run_numbered(&self, job: &Job, cancel: &CancelFlag) -> (Outcome, Option<i64>) {
        let (started, takes) = (Instant::now(), *self.takes.lock().unwrap());
        while started.elapsed() < takes && !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.runs.lock().unwrap().push((started.elapsed(), !cancel.is_cancelled()));
        if cancel.is_cancelled() {
            return (Outcome::Discarded, None);
        }
        let number = Some(self.number.fetch_add(1, Ordering::SeqCst) + 1);
        if job.source.contains("#wrong") {
            let severity = Severity::Error;
            let (message, place) = ("Unknown variable: wrong".to_owned(), None);
            let error =
                Diagnostic { severity, message, file: None, line: Some(1), context: None, place, is_unresolved: false };
            return (Outcome::Failed(vec![error]), number);
        }
        let page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>";
        let pdf = pdf_from(&["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>", page]);
        let mapping = PageMapping { page: 0, glyphs: Vec::new(), targets: Vec::new(), stats: MappingStats::default() };
        let build = Build {
            revision: job.revision,
            sources: vec![Source { path: job.path.clone(), text: job.source.clone(), hash: job.hash }],
            document: PdfDocument::open(pdf).unwrap(),
            pages: vec![PageView::new((200.0, 100.0), mapping)],
            warnings: Vec::new(),
            elapsed: started.elapsed(),
            detached: false,
        };
        (Outcome::Built(Arc::new(build)), number)
    }

    /// Nothing changes here but what the window itself has typeset.
    fn newest(&self, _: &Job) -> Option<i64> {
        Some(self.number.load(Ordering::SeqCst))
    }

    fn last_good(&self, _: &Job, _: &CancelFlag) -> Option<Arc<Build>> {
        None
    }

    fn take(&self, _: &Job, _: &CancelFlag) -> std::io::Result<Option<Taken>> {
        Ok(None)
    }

    fn said(&self, _: &Job) -> String {
        String::new()
    }
}

/// A paper of one file, typeset by a stand-in.
fn paper() -> (Desk, Arc<StandIn>) {
    let stand_in = Arc::new(StandIn::default());
    STAND_IN.set(Some(stand_in.clone()));
    let mut desk = desk();
    desk.make(&[("Book/main.typ", "Text 0.\n")]);
    let book = desk.at("Book");
    desk.open(&book);
    desk.until("the first pages are there", |desk| shows(desk, "Text 0."));
    (desk, stand_in)
}

fn shows(desk: &Desk, text: &str) -> bool {
    let build = desk.test.session().paper.build.get_untracked();
    build.is_some_and(|build| build.sources[0].text.contains(text))
}

fn write(desk: &Desk, text: &str) {
    let paper = desk.test.session().paper.clone();
    let all = Selection::region(0, paper.text().len(), CursorAffinity::Backward);
    paper.document().edit_single(all, text, EditType::Other);
}

/// Let so much time go by, on the clock of the window and on the wall.
fn pass(desk: &mut Desk, time: Duration) {
    let since = Instant::now();
    while since.elapsed() < time {
        std::thread::sleep(Duration::from_millis(5));
        desk.test.window.settle().unwrap();
        desk.test.window.advance_clock(Duration::from_millis(5));
    }
}

/// What the window says of its pages: that they are of an earlier text, by the sign alone;
/// that they are out of date, in words; and that the paper does not compile, with the reason.
fn said(desk: &Desk) -> (bool, bool, bool) {
    let paper = desk.test.session().paper.clone();
    let has_failed = matches!(paper.build_state.get_untracked(), BuildState::Failed(_));
    (paper.failing_since.get_untracked().is_some(), paper.outdated.get_untracked(), has_failed)
}

/// This takes as long as it says, about 23 seconds.
#[test]
fn a_paper_that_takes_longer_than_ten_seconds_is_done_while_someone_types() {
    let (mut desk, stand_in) = paper();
    *stand_in.takes.lock().unwrap() = Duration::from_secs(12);
    let started = Instant::now();
    let mut letters = 0;
    while !(1..=letters).any(|letter| shows(&desk, &format!("Text {letter}."))) {
        assert!(started.elapsed() < Duration::from_secs(60), "{:?}", stand_in.runs.lock().unwrap());
        letters += 1;
        write(&desk, &format!("Text {letters}.\n"));
        pass(&mut desk, Duration::from_millis(250));
    }
    // The first was given up for a newer text after ten seconds, the second was not.
    let runs: Vec<_> = stand_in.runs.lock().unwrap().iter().skip(1).copied().collect();
    let [(first, false), (second, true)] = runs[..] else { panic!("{runs:?}") };
    assert!(first >= Duration::from_secs(10) && first < Duration::from_secs(12), "{first:?}");
    assert!(second >= Duration::from_secs(12), "{second:?}");
    // What it shows is older than what was typed since, and says so.
    assert!(!shows(&desk, &format!("Text {letters}.")) && said(&desk) == (false, true, false));
    // The next one is not given up early either, and ends with the text as it is.
    *stand_in.takes.lock().unwrap() = Duration::ZERO;
    desk.test.session().paper.stop();
    write(&desk, "The end.\n");
    desk.until("the last text is shown", |desk| shows(desk, "The end.") && said(desk) == (false, false, false));
}

#[test]
fn pages_are_marked_as_older_all_through_a_run_of_mistakes() {
    let (mut desk, _) = paper();
    let started = Instant::now();
    let mut words_since = None;
    for letter in 0..45 {
        write(&desk, &format!("Text #wrong{letter}\n"));
        // Saved in between, as it is by itself while someone types. That once took the mark away.
        if letter % 5 == 4 {
            desk.test.session().paper.save();
        }
        for _ in 0..8 {
            pass(&mut desk, Duration::from_millis(10));
            let (sign, words, reason) = said(&desk);
            let at = started.elapsed();
            // The sign is there with the first build that failed, and stays.
            assert!(sign || at < Duration::from_millis(300), "no sign after {at:?}");
            // So are the words, once it lasts.
            assert!(words || words_since.is_none(), "the words went after {at:?}");
            assert!(!reason, "someone still types, and is told what is wrong after {at:?}");
            words_since = words_since.or(words.then_some(at));
            assert!(shows(&desk, "Text 0."));
        }
    }
    let words_since = words_since.expect("the words came");
    assert!(words_since >= Duration::from_secs(3) && words_since < Duration::from_secs(4), "{words_since:?}");
    // The reason comes when typing rests.
    desk.until("the reason is there", |desk| said(desk).2);
    write(&desk, "Text 1.\n");
    desk.until("all of it is gone", |desk| shows(desk, "Text 1.") && said(desk) == (false, false, false));
}

#[test]
fn a_mistake_that_is_over_at_once_changes_no_words() {
    let (mut desk, _) = paper();
    for round in 1..=5 {
        // Whatever is said on the way, it is never in words.
        let mut soon = |text: &str, is_older: bool| {
            write(&desk, text);
            for _ in 0..60 {
                pass(&mut desk, Duration::from_millis(5));
                let (sign, words, reason) = said(&desk);
                assert!(!words && !reason, "round {round}");
                if sign == is_older && shows(&desk, text) != is_older {
                    return;
                }
            }
            panic!("nothing came of {text}");
        };
        soon("Text #wrong\n", true);
        soon(&format!("Text {round}.\n"), false);
    }
}
