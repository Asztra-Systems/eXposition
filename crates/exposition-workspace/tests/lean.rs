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
use exposition_workspace::lean::code::{self, Masked};
use exposition_workspace::lean::positions::{Lines, Span};
use exposition_workspace::lean::project;
use exposition_workspace::lean::rich::{Goal, Rich};
use exposition_workspace::lean::session::{Asked, Asker, News, Query, Reply, Session, Severity};
use exposition_workspace::lean::tokens::{Gap, unfinished};

/// Reading Mathlib from a cold disk takes its time.
const PATIENCE: Duration = Duration::from_secs(180);

struct Desk {
    session: Session,
    woken: mpsc::Receiver<()>,
    path: PathBuf,
    text: String,
    /// Answers come in the order Lean gets to them.
    answers: HashMap<i64, Result<Reply, Box<Asked>>>,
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
                    News::Outdated(asked) => drop(self.answers.insert(asked.id, Err(Box::new(asked)))),
                    News::Ended(reason) => panic!("the server ended: {reason}"),
                    News::Ready | News::Refresh | News::Feedback(_) => {}
                }
            }
        }
    }

    fn ask(&mut self, query: Query, by: Asker, place: &str) -> i64 {
        self.session.ask(query, by, &self.path, self.text.find(place).unwrap()).unwrap()
    }

    fn answer(&mut self, id: i64) -> Result<Reply, Box<Asked>> {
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

    // What is said about a name comes when it is asked for.
    let id = desk.session.ask(Query::Describe { item: found[0].item.clone() }, Asker::Editor, &desk.path, 0).unwrap();
    let Ok(Reply::Described { kind: Some(kind), .. }) = desk.answer(id) else { panic!("what it is") };
    assert!(kind.contains('↔') && kind.contains('≤'), "{kind}");

    let process = desk.session.process();
    assert_ne!(process, 0);
    let started = Instant::now();
    desk.session.stop(Duration::from_secs(5));
    assert!(started.elapsed() < Duration::from_secs(5), "it ends when it is asked to");
}

/// Two goals, a term, a definition of its own, two suggestions on one line, and
/// everything that can be left out.
const STUDY: &str = "namespace Paper\r
def shift (n : Nat) : Nat := n + 1\r
theorem pivot (n : Nat) : shift n = n + 1 := rfl\r
\r
theorem pair (n : Nat) (h : 0 < n) : shift n = n + 1 ∧ 0 < n + 0 := by /- 𝔽 -/\r
  constructor\r
  · exact pivot n\r
  · simp? [h]\r
section Of.Names\r
theorem twice (𝔽 : Prop) (h : 𝔽) : 𝔽 ∧ 𝔽 := by\r
  exact ⟨by exact?, by exact?⟩\r
end Of.Names\r
theorem left : 1 = 1 := sorry\r
theorem out : 2 = 2 := by\r
  admit\r
theorem stopped : 3 = 3 := by\r
  stop\r
  rfl\r
end Paper\r
";

/// The parts around the first place of `within` in a text, the innermost first.
fn parts_of<'a>(rich: &'a Rich, within: &str) -> Vec<&'a str> {
    rich.parts_at(rich.text.find(within).unwrap()).iter().map(|part| &rich.text[part.range.clone()]).collect()
}

#[test]
fn a_real_server_lets_goals_be_looked_into() {
    let Some(mut desk) = Desk::new(STUDY) else { return };
    let after = |desk: &Desk, place: &str| desk.text.find(place).unwrap() + place.len();
    let at = after(&desk, "constructor");
    let id = desk.session.ask(Query::Parts, Asker::InfoView, &desk.path, at).unwrap();
    let plain = desk.session.ask(Query::Goals, Asker::Lemma("run".into()), &desk.path, at).unwrap();
    let Ok(Reply::Parts(Some(goals))) = desk.answer(id) else { panic!("goals with parts") };
    let Ok(Reply::Goals(Some(written))) = desk.answer(plain) else { panic!("goals") };
    let sheets: Vec<Rich> = goals.iter().map(Goal::laid_out).collect();
    assert_eq!(sheets.iter().map(|sheet| sheet.text.as_str()).collect::<Vec<_>>(), written, "both ways say the same");
    assert_eq!(goals.iter().map(|goal| goal.case.as_deref()).collect::<Vec<_>>(), [Some("left"), Some("right")]);

    // The whole and the part in it are two things.
    let target = &goals[0].target;
    assert_eq!(parts_of(target, "n ="), ["n", "shift n", "shift n = n + 1"]);
    let ask = |desk: &mut Desk, query: Query| {
        let id = desk.session.ask(query, Asker::Card, &desk.path, at).unwrap();
        desk.answer(id)
    };
    let part = |offset: usize, level: usize| target.parts_at(offset)[level].handle.clone();
    let inner = target.text.find("n =").unwrap();
    let Ok(Reply::Details(whole)) = ask(&mut desk, Query::Inspect(part(inner, 1))) else { panic!("details") };
    assert_eq!(whole.signature().text, "shift n : Nat");
    let Ok(Reply::Details(own)) = ask(&mut desk, Query::Inspect(part(inner, 0))) else { panic!("details") };
    assert_eq!(own.signature().text, "n : Nat");
    let Ok(Reply::Definition(places)) = ask(&mut desk, Query::Jump(part(0, 0))) else { panic!("a place") };
    assert_eq!((places[0].file.clone(), places[0].position.line), (desk.path.clone(), 1));

    let term = after(&desk, "exact pivot ");
    let id = desk.session.ask(Query::TermParts, Asker::InfoView, &desk.path, term).unwrap();
    let Ok(Reply::TermParts(Some(expected))) = desk.answer(id) else { panic!("a type") };
    assert_eq!(expected.laid_out().text, "n : Nat\nh : 0 < n\n⊢ Nat");

    // Lean would still answer about the old goal. It is not asked.
    let old = part(inner, 1);
    desk.edit("shift n = n + 1 ∧", "shift n = 1 + n ∧");
    assert!(!desk.session.is_current(&old, &desk.path));
    assert_eq!(desk.session.ask(Query::Inspect(old), Asker::Card, &desk.path, at), None);
    desk.edit("shift n = 1 + n ∧", "shift n = n + 1 ∧");
    assert_eq!(desk.errors(), [""; 0]);

    // Everything goes back, once each.
    let held = desk.session.held().0;
    assert!(held > 20, "{held}");
    drop((goals, sheets, whole, own, expected));
    desk.session.news();
    assert_eq!(desk.session.held().0, 0);
    for _ in 0..300 {
        let id = desk.session.ask(Query::Parts, Asker::InfoView, &desk.path, at).unwrap();
        assert!(matches!(desk.answer(id), Ok(Reply::Parts(Some(goals))) if goals.len() == 2));
    }
    desk.session.news();
    assert_eq!(desk.session.held(), (0, 0));
}

#[test]
fn a_real_server_offers_changes_and_knows_the_file() {
    let Some(mut desk) = Desk::new(STUDY) else { return };
    assert_eq!(desk.errors(), [""; 0]);
    let actions = |desk: &mut Desk, place: &str| {
        let at = desk.text.find(place).unwrap();
        let start = Lines::of(&desk.text).position(at);
        let id = desk.session.ask(Query::Actions(Span { start, end: start }), Asker::Editor, &desk.path, at).unwrap();
        let Ok(Reply::Actions(actions)) = desk.answer(id) else { panic!("offers") };
        let edits = actions.iter().map(|action| desk.session.may_change(action.change.as_ref().unwrap(), &desk.path));
        edits.collect::<Result<Vec<_>, _>>().unwrap()
    };
    let found = actions(&mut desk, "simp?");
    let [edits] = &found[..] else { panic!("{found:?}") };
    let (range, new) = &edits[0];
    assert_eq!((&desk.text[range.clone()], new.as_str()), ("simp? [h]", "simp only [Nat.add_zero, h]"));
    // Two on one line, each for its own place.
    let found = actions(&mut desk, "exact?");
    let mut places: Vec<_> = found.iter().map(|edits| edits[0].0.start).collect();
    places.sort_unstable();
    places.dedup();
    let expected: Vec<_> = desk.text.match_indices("exact?").map(|(at, _)| at).collect();
    assert_eq!(places, expected, "{found:?}");
    assert_eq!(&desk.text[found[0][0].0.clone()], "exact?");

    let id = desk.ask(Query::Symbols, Asker::Editor, "namespace");
    let Ok(Reply::Symbols(symbols)) = desk.answer(id) else { panic!("symbols") };
    let names: Vec<_> = symbols.iter().filter(|symbol| !symbol.is_namespace).map(|s| s.full.as_str()).collect();
    let expected = ["shift", "pivot", "pair", "twice", "left", "out", "stopped"].map(|name| format!("Paper.{name}"));
    assert_eq!(names, expected, "{symbols:?}");
    // They are the same as those that are read without Lean.
    let read = code::declarations(&Masked::of(&desk.text));
    assert_eq!(read.iter().map(|found| found.name.as_str()).collect::<Vec<_>>(), expected);

    let id = desk.ask(Query::Uses, Asker::Editor, "pivot");
    let Ok(Reply::Uses(uses)) = desk.answer(id) else { panic!("uses") };
    assert_eq!(uses.iter().map(|place| place.span.start.line).collect::<Vec<_>>(), [2, 6]);

    let id = desk.ask(Query::Tokens, Asker::Editor, "namespace");
    let Ok(Reply::Tokens(answer)) = desk.answer(id) else { panic!("tokens") };
    let tokens = desk.session.tokens(&answer).unwrap();
    let found = unfinished(&desk.text, Some(&tokens), &desk.session.file(&desk.path).unwrap().messages);
    let expected = [(Gap::Sorry, "sorry"), (Gap::Admit, "admit"), (Gap::Stop, "stop")];
    assert_eq!(found.iter().map(|found| (found.gap, &desk.text[found.range.clone()])).collect::<Vec<_>>(), expected);

    // The index of all packages takes a while. Nothing else waits for it.
    let started = Instant::now();
    let id = desk.session.find("sub_nonneg", Asker::Editor);
    let Ok(Reply::Found(found)) = desk.answer(id) else { panic!("names") };
    eprintln!("the search answered after {:.1} s with {} names", started.elapsed().as_secs_f64(), found.len());
    desk.session.stop(Duration::from_secs(5));
}
