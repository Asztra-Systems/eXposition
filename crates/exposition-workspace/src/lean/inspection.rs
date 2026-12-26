//! A question of Lemma's about a proof, from the name in it to Lean's answer.
//!
//! The place is named, never numbered: the last tactic of a declaration, found
//! in the text as it is when Lean is asked. If the text changes before the
//! answer is handed over, the place is found and asked about once more. The
//! caret and the selected file have no part in this.

use std::fs;
use std::path::{Path, PathBuf};

use super::declaration::{self, Declaration, Found};
use super::session::{Asked, Asker, Query, Reply, Session};
use crate::runs;

/// How often a text that keeps changing is asked about.
const TRIES: u32 = 5;
/// More files than this are not searched.
const FILES: usize = 4000;

/// A question on its way.
#[derive(Clone, Debug)]
pub struct Inspection {
    pub run: String,
    pub name: String,
    pub file: PathBuf,
    /// The file as it is called in the answer.
    label: String,
    tries: u32,
    target: Option<Declaration>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Lean was asked.
    Waiting,
    /// This is what Lean said, or why there is no answer.
    Done(Result<runs::Inspection, String>),
}

/// The file of a project that declares `name`. `live` are the texts that are
/// open, which count instead of those on disk.
pub fn search(root: &Path, name: &str, live: &[(PathBuf, String)]) -> Result<PathBuf, String> {
    let mut all: Vec<PathBuf> = live.iter().map(|(path, _)| path.clone()).collect();
    files(root, &mut all);
    let mut found = Vec::new();
    for (index, path) in all.iter().enumerate() {
        let open = live.get(index).map(|(_, text)| text.clone());
        if open.is_none() && live.iter().any(|(open, _)| open == path) {
            continue;
        }
        let Some(text) = open.or_else(|| fs::read_to_string(path).ok()) else { continue };
        // Most files do not have the name at all.
        if text.contains(declared(name)) && !matches!(declaration::find(&text, name), Found::Nothing) {
            found.push(path.clone());
        }
    }
    match &found[..] {
        [] => Err(nothing(name)),
        [path] => Ok(path.clone()),
        several => {
            let names: Vec<_> = several.iter().map(|path| label(path, root)).collect();
            Err(format!("More than one file declares “{name}”: {}. Ask with a longer name.", names.join(", ")))
        }
    }
}

/// The last part of a name, which is there wherever it is declared.
fn declared(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

fn nothing(name: &str) -> String {
    format!("There is no declaration named “{name}” in this project.")
}

fn label(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// The Lean files of a project without those of its packages.
fn files(folder: &Path, into: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        let Ok(kind) = entry.file_type() else { continue };
        // A link may lead anywhere, also back here.
        if hidden || kind.is_symlink() || into.len() >= FILES {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            files(&path, into);
        } else if path.extension().is_some_and(|extension| extension == "lean") {
            into.push(path);
        }
    }
}

impl Inspection {
    pub fn new(run: &str, name: &str, file: &Path, root: &Path) -> Self {
        let label = label(file, root);
        Self { run: run.to_owned(), name: name.to_owned(), file: file.to_path_buf(), label, tries: 0, target: None }
    }

    /// Ask about the text as the session has it now.
    pub fn ask(&mut self, session: &mut Session) -> Step {
        let failed = |reason: String| Step::Done(Err(reason));
        let Some(file) = session.file(&self.file) else {
            return failed(format!("{} was closed before Lean could answer.", self.label));
        };
        if self.tries == TRIES {
            return failed(format!("{} kept changing, so no answer would still be right. Ask again.", self.label));
        }
        self.tries += 1;
        let target = match declaration::find(&file.text, &self.name) {
            Found::One(target) => target,
            Found::Nothing => return failed(nothing(&self.name)),
            Found::Several(count) => {
                return failed(format!("{count} declarations in {} are named “{}”.", self.label, self.name));
            }
            Found::NoTactic => return failed(format!("“{}” has no proof by tactics to look into.", self.name)),
        };
        let at = target.closing.start;
        self.target = Some(target);
        session.ask(Query::Goals, Asker::Lemma(self.run.clone()), &self.file.clone(), at);
        Step::Waiting
    }

    /// Hand an answer over, unless the text has changed since Lean was asked.
    pub fn answer(&mut self, session: &mut Session, asked: &Asked, reply: Reply) -> Step {
        let current = session.file(&self.file).filter(|file| file.version == asked.version);
        let (Some(file), Some(target)) = (current, &self.target) else { return self.ask(session) };
        Step::Done(match reply {
            Reply::Goals(goals) => Ok(runs::Inspection {
                declaration: self.name.clone(),
                place: format!("{} · line {}", self.label, asked.position.line + 1),
                tactic: file.text[target.closing.clone()].to_owned(),
                goals,
            }),
            Reply::Refused(reason) => Err(format!("Lean could not answer: {reason}")),
            _ => Err("Lean answered something else.".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::session::testing::Desk;
    use super::*;

    const PROOFS: &str = "theorem A (p : Prop) (h : p) : p := by\n  exact h\n
theorem B (m n : Nat) : m + n = n + m := by\n  apply Eq.symm\n  exact Nat.add_comm n m\n";

    fn goal(names: &str) -> Reply {
        Reply::Goals(Some(vec![format!("{names} : Nat\n⊢ goal")]))
    }

    fn done(step: Step) -> runs::Inspection {
        match step {
            Step::Done(Ok(found)) => found,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_last_tactic_of_the_named_proof_is_asked_about() {
        let mut desk = Desk::with(PROOFS);
        let mut question = Inspection::new("run", "B", &desk.path, desk.path.parent().unwrap());
        assert_eq!(question.ask(&mut desk.session), Step::Waiting);
        let asked = desk.asked();
        assert_eq!((asked.position.line, asked.position.character), (5, 2));
        assert_eq!(asked.by, Asker::Lemma("run".into()));
        let found = done(question.answer(&mut desk.session, &asked, goal("m n")));
        assert_eq!(found.goals, Some(vec!["m n : Nat\n⊢ goal".into()]));
        assert_eq!((found.declaration.as_str(), found.tactic.as_str()), ("B", "exact Nat.add_comm n m"));
        assert!(found.place.ends_with(".lean · line 6"), "{}", found.place);
    }

    #[test]
    fn a_text_that_changed_before_the_delivery_is_asked_about_again() {
        let mut desk = Desk::with(PROOFS);
        let mut question = Inspection::new("run", "B", &desk.path, desk.path.parent().unwrap());
        question.ask(&mut desk.session);
        let asked = desk.asked();
        // Its answer is here and waits to be delivered.
        desk.edit("theorem A", "-- A line more.\ntheorem A");
        desk.edit("exact Nat.add_comm n m", "exact Nat.add_comm n a");
        assert_eq!(question.answer(&mut desk.session, &asked, goal("m n")), Step::Waiting);
        let again = desk.asked();
        assert_eq!((again.position.line, again.version), (6, 3));
        let found = done(question.answer(&mut desk.session, &again, goal("a n")));
        assert_eq!(found.tactic, "exact Nat.add_comm n a");
        assert_eq!(found.goals, Some(vec!["a n : Nat\n⊢ goal".into()]));
    }

    #[test]
    fn it_gives_up_on_a_text_that_never_rests() {
        let mut desk = Desk::with(PROOFS);
        let mut question = Inspection::new("run", "B", &desk.path, desk.path.parent().unwrap());
        let mut step = question.ask(&mut desk.session);
        for _ in 0..TRIES {
            assert_eq!(step, Step::Waiting);
            let asked = desk.asked();
            desk.edit("theorem A", "theorem A");
            step = question.answer(&mut desk.session, &asked, goal("m n"));
        }
        assert!(matches!(&step, Step::Done(Err(reason)) if reason.contains("kept changing")), "{step:?}");
    }

    #[test]
    fn a_name_that_is_gone_or_not_unique_gets_no_goal() {
        let mut desk = Desk::with(PROOFS);
        let mut question = Inspection::new("run", "B", &desk.path, desk.path.parent().unwrap());
        question.ask(&mut desk.session);
        let asked = desk.asked();
        desk.edit("theorem A", "theorem B");
        let step = question.answer(&mut desk.session, &asked, goal("m n"));
        assert!(matches!(&step, Step::Done(Err(reason)) if reason.contains("2 declarations")), "{step:?}");
        desk.edit("theorem B (p", "theorem A (p");
        desk.edit("theorem B (m", "theorem C (m");
        let step = question.ask(&mut desk.session);
        assert!(matches!(&step, Step::Done(Err(reason)) if reason.contains("no declaration")), "{step:?}");
    }

    #[test]
    fn the_open_text_counts_and_packages_are_not_searched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |name: &str, text: &str| {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        };
        let order = write("Demo/Order.lean", PROOFS);
        let sets = write("Demo/Sets.lean", "theorem C : True := by\n  trivial\n");
        write(".lake/packages/mathlib/Mathlib/C.lean", "theorem C : True := by\n  trivial\n");
        assert_eq!(search(root, "C", &[]), Ok(sets.clone()));
        assert_eq!(search(root, "B", &[]), Ok(order.clone()));
        // Renamed, and not saved yet.
        let live = [(order.clone(), PROOFS.replace("theorem B", "theorem D"))];
        assert_eq!(search(root, "D", &live), Ok(order.clone()));
        assert!(search(root, "B", &live).unwrap_err().contains("no declaration"));
        let live = [(order, PROOFS.replace("theorem B", "theorem C"))];
        let reason = search(root, "C", &live).unwrap_err();
        assert!(reason.contains("Demo/Order.lean") && reason.contains("Demo/Sets.lean"), "{reason}");
    }
}
