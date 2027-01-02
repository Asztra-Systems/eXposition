//! What Lemma is told about a project while no window has it.
//!
//! The researcher can let a question go on after closing the window. Then it reads the
//! files as they are saved. One that somebody else has open, or that has something
//! unsaved, is out of reach. Nothing is changed from here: a change that Lemma wants
//! now is turned down for good, and one that a window had begun is looked up.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use exposition_workspace::changes::ChangeLog;
use exposition_workspace::lemma::desk::{Desk, Held, Owner, Request, Step};
use exposition_workspace::lemma::papers::{self, Papers, Reach};
use exposition_workspace::lemma::receipts::{self, Answer, Code, Effect, Turn, arguments_hash, fresh};
use exposition_workspace::lemma::{Line, Provider};
use exposition_workspace::project;
use exposition_workspace::state::{Lock, PaperId, State};
use serde::Deserialize;
use serde_json::Value;

pub struct Alone {
    state: Arc<State>,
    desks: HashMap<PathBuf, Desk>,
    papers: Papers,
}

/// Nothing is open here.
struct Nobody(Option<PathBuf>);

impl Owner for Nobody {
    fn held(&self, _: &Path) -> Held {
        Held::Closed
    }

    fn with_log(&self, _: &Path, _: &mut dyn FnMut(&ChangeLog)) {}

    fn active(&self) -> Option<PathBuf> {
        None
    }

    fn main(&self) -> Option<PathBuf> {
        self.0.clone()
    }
}

#[derive(Deserialize)]
struct Asked {
    event: String,
    run: String,
    operation: String,
    #[serde(default)]
    tool: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    arguments: Value,
}

impl Alone {
    pub fn new(state: Arc<State>) -> Self {
        Self { state, desks: HashMap::new(), papers: Papers::default() }
    }

    /// The command that answers a request, a reconcile or a withdraw.
    pub fn answer(&mut self, provider: Provider, line: &Line) -> Option<String> {
        let asked: Asked = serde_json::from_str(line.text()).ok()?;
        let engine = receipts::namespace(provider);
        let is_change = exposition_workspace::lemma::desk::is_change(&asked.tool);
        let answer = match asked.event.as_str() {
            "request" if !is_change => {
                let turn = self.state.turn(&engine, &asked.run).ok().flatten();
                let request = serde_json::from_str::<Request>(line.text()).ok();
                request.zip(turn).and_then(|(request, turn)| self.read(&request, &turn))
            }
            // What was withdrawn is only a name. Of one like `q1` nothing is kept.
            "withdraw" if !asked.operation.contains('.') => Some(Answer::refused(Code::Cancelled)),
            _ => {
                // Whoever was at it is gone, so the files tell how far it came.
                let _ = self.state.settle_receipt(&engine, &asked.operation, |effect| is_free(&self.state, effect));
                let hash = arguments_hash(&asked.tool, &asked.project, &asked.arguments);
                let hash = (asked.event != "withdraw").then_some(hash.as_str());
                Some(
                    self.state
                        .look_up(&engine, &asked.run, &asked.operation, hash)
                        .unwrap_or_else(|_| Answer::unknown()),
                )
            }
        };
        let answer = answer.unwrap_or_else(|| Answer::refused(Code::Unavailable));
        Some(answer.command(&fresh("n"), &asked.run, &asked.operation))
    }

    fn read(&mut self, request: &Request, turn: &Turn) -> Option<Answer> {
        if papers::is_asked(&request.tool) {
            let reach = Reach::of_turn(&self.state, turn, turn.root.clone());
            if reach.project != request.project {
                return None;
            }
            return Some(self.papers.answer(&self.state, &reach, &request.tool, &request.arguments, &|| false));
        }
        let root = turn.root.clone().or_else(|| self.state.apart().ok().map(|(_, root)| root))?;
        if !self.desks.contains_key(&root) {
            self.desks.insert(root.clone(), Desk::new(self.state.clone(), &root).ok()?);
        }
        let desk = self.desks.get_mut(&root)?;
        let owner = Nobody(turn.main.as_ref().map(|main| root.join(main)));
        match desk.ask(&owner, request) {
            Step::Answer(answer) => Some(answer),
            Step::List => {
                let entries = project::walk(&root, 20_000, || false);
                Some(desk.listed(&owner, request, entries))
            }
            _ => None,
        }
    }
}

/// Whether nobody has the files of a change open. Every open file has its own lock.
fn is_free(state: &State, effect: &Effect) -> bool {
    let paths: Vec<&Path> = match effect {
        Effect::Edit(text) => vec![&text.path],
        Effect::Create { path, .. } | Effect::Delete { path, .. } => vec![path],
        Effect::Move { from, to } => vec![from, to],
        Effect::Figure { picture, text, .. } => vec![picture, &text.path],
    };
    paths.into_iter().all(|path| Lock::try_take(&state.paper_lock(&PaperId::of(path))).is_ok_and(|lock| lock.is_some()))
}
