//! The session against a real language server and Mathlib.
//!
//! This needs a Lake project that is ready, which the repository does not
//! have. Name one in `EXPOSITION_LEAN_PROJECT`; without it nothing is checked.
//! The text is only sent to the server, and nothing is written to the project.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use exposition_workspace::changes::Splice;
use exposition_workspace::lean::project;
use exposition_workspace::lean::session::{Asked, Asker, News, Query, Reply, Session, Severity};

/// Reading Mathlib from a cold disk takes its time.
const PATIENCE: Duration = Duration::from_secs(180);

struct Desk {
    session: Session,
    woken: mpsc::Receiver<()>,
    path: PathBuf,
    text: String,
    /// Answers come in the order Lean gets to them.
    answers: HashMap<i64, Result<Reply, Asked>>,
}

impl Desk {
    fn new(text: &str) -> Option<Self> {
        let Some(root) = std::env::var_os("EXPOSITION_LEAN_PROJECT").map(PathBuf::from) else {
            eprintln!("Not checked: EXPOSITION_LEAN_PROJECT names no project.");
            return None;
        };
        let project = project::check(&root, project::elan_home().as_deref()).expect("a project that is ready");
        let (wake, woken) = mpsc::channel();
        let session = Session::start(&project, 1, move || wake.send(()).unwrap_or_default()).unwrap();
        let mut desk = Self {
            session,
            woken,
            path: root.join("Not on disk 𝔽.lean"),
            text: text.to_owned(),
            answers: HashMap::new(),
        };
        desk.session.open(&desk.path, &desk.text, 1);
        Some(desk)
    }

    fn until<T>(&mut self, what: &str, mut found: impl FnMut(&mut Self) -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            if let Some(found) = found(self) {
                return found;
            }
            let left = PATIENCE.saturating_sub(started.elapsed());
            self.woken.recv_timeout(left).unwrap_or_else(|_| panic!("waited in vain for {what}"));
            for news in self.session.news() {
                match news {
                    News::Answer(asked, reply) => drop(self.answers.insert(asked.id, Ok(reply))),
                    News::Outdated(asked) => drop(self.answers.insert(asked.id, Err(asked))),
                    News::Ended(reason) => panic!("the server ended: {reason}"),
                    News::Ready | News::Feedback(_) => {}
                }
            }
        }
    }

    fn ask(&mut self, query: Query, by: Asker, place: &str) -> i64 {
        self.session.ask(query, by, &self.path, self.text.find(place).unwrap()).unwrap()
    }

    fn answer(&mut self, id: i64) -> Result<Reply, Asked> {
        self.until("an answer", |desk| desk.answers.remove(&id))
    }

    fn edit(&mut self, old: &str, new: &str) {
        let start = self.text.find(old).unwrap();
        self.text.replace_range(start..start + old.len(), new);
        self.session.change(&self.path, &[Splice::new(start..start + old.len(), new.len())], &self.text);
    }

    /// Wait until all of the text is checked and give what is wrong with it.
    fn errors(&mut self) -> Vec<String> {
        self.until("the end of the check", |desk| (!desk.session.file(&desk.path)?.is_checking()).then_some(()));
        let messages = &self.session.file(&self.path).unwrap().messages;
        let errors = messages.iter().filter(|message| message.severity == Severity::Error);
        errors.map(|message| format!("{} at {}", message.text, &self.text[message.range.clone()])).collect()
    }
}

/// Windows line endings, and characters that take two units before the places
/// that are asked about.
const PROOF: &str = "import Mathlib.Basic.Real.Basic\r
\r
theorem A (𝔽 : Type) (x y : ℝ) (h : x ≤ y) : 0 ≤ y - x := by /- 𝔽 -/ have k := h; exact sub_nonneg.mpr k\r
\r
theorem B (m n : ℕ) : m + n = n + m := by\r
  apply Eq.symm\r
  exact Nat.add_comm n m\r
";

#[test]
fn a_real_server_answers_about_the_text_it_was_sent() {
    let Some(mut desk) = Desk::new(PROOF) else { return };
    let mine = desk.ask(Query::Goals, Asker::InfoView, "exact sub");
    let term = desk.ask(Query::Term, Asker::InfoView, "k\r\n\r\ntheorem B");
    let hers = desk.ask(Query::Goals, Asker::Lemma("run".into()), "exact Nat");
    let goal = "𝔽 : Type\nx y : ℝ\nh k : x ≤ y\n⊢ 0 ≤ y - x";
    assert_eq!(desk.answer(mine), Ok(Reply::Goals(Some(vec![goal.into()]))));
    assert_eq!(desk.answer(term), Ok(Reply::Term(Some(goal.replace("0 ≤ y - x", "x ≤ y")))));
    assert_eq!(desk.answer(hers), Ok(Reply::Goals(Some(vec!["m n : ℕ\n⊢ n + m = m + n".into()]))));
    assert_eq!(desk.errors(), [""; 0]);

    // An error, at its place behind 𝔽, and gone once it is fixed.
    desk.edit("sub_nonneg.mpr k", "sub_nonneg.mpr oops");
    assert_eq!(desk.errors(), ["Unknown identifier `oops` at oops"]);
    desk.edit("oops", "k");
    assert_eq!(desk.errors(), [""; 0]);

    // Lean still answers a question about the text before an edit, as it was.
    let late = desk.ask(Query::Goals, Asker::Lemma("run".into()), "exact Nat");
    desk.edit("theorem B (m n : ℕ) : m + n = n + m", "theorem B (a n : ℕ) : a + n = n + a");
    assert_eq!(desk.answer(late).expect_err("that was about another text").version, 3);
    desk.edit("exact Nat.add_comm n m", "exact Nat.add_comm n a");
    let again = desk.ask(Query::Goals, Asker::Lemma("run".into()), "exact Nat");
    assert_eq!(desk.answer(again), Ok(Reply::Goals(Some(vec!["a n : ℕ\n⊢ n + a = a + n".into()]))));

    let done = desk.text.find("sub_nonneg.mpr k").unwrap() + "sub_nonneg.mpr k".len();
    let id = desk.session.ask(Query::Goals, Asker::InfoView, &desk.path, done).unwrap();
    assert_eq!(desk.answer(id), Ok(Reply::Goals(Some(vec![]))), "no goals are left");
    let id = desk.session.ask(Query::Goals, Asker::InfoView, &desk.path, 0).unwrap();
    assert_eq!(desk.answer(id), Ok(Reply::Goals(None)), "there is no proof");

    let id = desk.ask(Query::Definition, Asker::Editor, "sub_nonneg");
    let Ok(Reply::Definition(places)) = desk.answer(id) else { panic!("a definition") };
    let source = std::fs::read_to_string(&places[0].file).unwrap();
    let line = source.lines().nth(places[0].position.line as usize).unwrap();
    assert!(line.contains("sub_nonneg"), "{line}");
    desk.edit("exact sub_nonneg.mpr k", "exact sub_nonn");
    let place = desk.text.find("sub_nonn").unwrap() + "sub_nonn".len();
    let query = Query::Completions { typed: "sub_nonn".into() };
    let id = desk.session.ask(query, Asker::Editor, &desk.path, place).unwrap();
    let Ok(Reply::Completions(found)) = desk.answer(id) else { panic!("suggestions") };
    assert_eq!(found[0].label, "sub_nonneg");

    let process = desk.session.process();
    assert_ne!(process, 0);
    let started = Instant::now();
    desk.session.stop(Duration::from_secs(5));
    assert!(started.elapsed() < Duration::from_secs(5), "it ends when it is asked to");
}
