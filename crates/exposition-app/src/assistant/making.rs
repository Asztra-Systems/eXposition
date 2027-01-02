//! Building the paper for Lemma, with the typesetter of the window and nothing else.
//!
//! A build that the researcher sees is the one that Lemma hears of. It has a name, and
//! what was said about it never changes under that name. Whether it is still current is
//! found out each time.

use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::lemma::desk::shortened;
use exposition_workspace::lemma::receipts::{Answer, Code, fresh};
use exposition_workspace::passage::floor_boundary;
use exposition_workspace::tex::{Build, Diagnostic, Effort, PagePoint, PageSpan, Severity};
use floem::prelude::*;
use serde_json::{Value, json};

use super::Assistant;
use super::service::{Later, cut, without_paths};
use super::subject::Files;
use crate::paper::{BuildState, Paper};
use crate::reader::is_same;
use crate::shell::Shell;

/// How often it is looked whether a build is over.
const LOOK: Duration = Duration::from_millis(50);
/// Nobody waits longer than this for one.
const PATIENCE: Duration = Duration::from_secs(600);
const MOST_BUILDS: usize = 12;
const MOST_SAID: usize = 100;

/// How a build ended, to know it again.
#[derive(Clone)]
enum Ended {
    Well(Arc<Build>),
    Badly(Rc<Vec<Diagnostic>>),
}

impl Ended {
    fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Well(one), Self::Well(other)) => Arc::ptr_eq(one, other),
            (Self::Badly(one), Self::Badly(other)) => Rc::ptr_eq(one, other),
            _ => false,
        }
    }
}

/// A build that Lemma has heard of.
pub struct Made {
    name: String,
    /// What there is to read about it.
    artifact: String,
    paper: PathBuf,
    /// The text of the main document that it was made of.
    hash: ContentHash,
    ended: Ended,
    said: Arc<str>,
}

impl Assistant {
    /// Build the paper as it is now.
    pub(super) fn build(self: &Rc<Self>, shell: &Rc<Shell>, later: Later, path: &Path) {
        let Some(session) = shell.session.get_untracked().filter(|one| is_same(&one.paper.path(), path)) else {
            // Only the main document makes pages.
            return self.end(&later, Answer::refused(Code::Unsupported));
        };
        let paper = &session.paper;
        if paper.typesetting.get_untracked().by_hand {
            return self.end(&later, Answer::refused(Code::Manual));
        }
        let all_saved = shell.sources.list.get_untracked().iter().all(|source| source.file.settle());
        if !all_saved || !paper.can_compile() {
            return self.end(&later, Answer::refused(Code::Unavailable));
        }
        // The same text is the same build. One that failed is tried again, since nobody knows what it looked for.
        let is_at_it = paper.building.get_untracked() || Effect::untrack(|| paper.is_behind());
        let stands = match how_it_ended(paper) {
            Some(ended @ Ended::Well(_)) => !is_at_it && is_current(shell, paper, &ended),
            _ => false,
        };
        if !stands {
            session.compile(Effort::Known);
        }
        self.when_built(Rc::downgrade(paper), later, Instant::now());
    }

    /// Say how the last build ended, and whether it is still about the text as it is.
    pub(super) fn read_build(self: &Rc<Self>, shell: &Rc<Shell>, later: Later, path: &Path) {
        match shell.session.get_untracked().filter(|one| is_same(&one.paper.path(), path)) {
            Some(session) => self.when_built(Rc::downgrade(&session.paper), later, Instant::now()),
            None => self.end(&later, Answer::refused(Code::NotFound)),
        }
    }

    fn end(self: &Rc<Self>, later: &Later, answer: Answer) {
        if !self.is_waited_for(later.flight) {
            return;
        }
        self.respond(later.provider, &later.run, &later.operation, Some(&later.project), answer);
    }

    fn when_built(self: &Rc<Self>, paper: Weak<Paper>, later: Later, since: Instant) {
        let Some(paper) = paper.upgrade().filter(|paper| paper.building.try_get_untracked().is_some()) else {
            // It was closed meanwhile.
            return self.end(&later, Answer::refused(Code::Unavailable));
        };
        let is_at_it = paper.building.get_untracked() || Effect::untrack(|| paper.is_behind());
        if is_at_it && since.elapsed() < PATIENCE {
            let (this, paper) = (Rc::downgrade(self), Rc::downgrade(&paper));
            Timer::after(LOOK, move || {
                if let Some(assistant) = this.upgrade() {
                    assistant.when_built(paper, later, since);
                }
            });
            return;
        }
        let Some(ended) = how_it_ended(&paper).filter(|_| !is_at_it) else {
            return self.end(&later, Answer::refused(Code::NotFound));
        };
        let known = self.builds.borrow().iter().any(|one| one.ended.is(&ended) && is_same(&one.paper, &paper.path()));
        if known {
            return self.tell_build(&paper, &later, &ended);
        }
        // What the typesetter said is read once, and kept under the name of this build.
        let (this, again) = (Rc::downgrade(self), Rc::downgrade(&paper));
        let hash = match &ended {
            Ended::Well(build) => build.sources.first().map(|source| source.hash),
            Ended::Badly(_) => paper.tried(),
        };
        let root = later.project.root.clone();
        let hash = hash.unwrap_or_else(|| paper.hash());
        let waiting = std::cell::RefCell::new(Some(later));
        paper.read_output(move |said| {
            let (Some(assistant), Some(later)) = (this.upgrade(), waiting.take()) else { return };
            let Some(paper) = again.upgrade() else {
                return assistant.end(&later, Answer::refused(Code::Unavailable));
            };
            let pages = match &ended {
                Ended::Well(build) => text_of_pages(build),
                Ended::Badly(_) => String::new(),
            };
            let mut builds = assistant.builds.borrow_mut();
            builds.push(Made {
                name: fresh("b"),
                artifact: fresh("out"),
                paper: paper.path(),
                hash,
                ended: ended.clone(),
                said: format!("{pages}[What the typesetter said]\n{}", without_paths(&said, &root)).into(),
            });
            let extra = builds.len().saturating_sub(MOST_BUILDS);
            builds.drain(..extra);
            drop(builds);
            assistant.tell_build(&paper, &later, &ended);
        });
    }

    fn tell_build(self: &Rc<Self>, paper: &Rc<Paper>, later: &Later, ended: &Ended) {
        let Some(shell) = self.shell() else { return };
        let owner = Files { shell: &shell, root: &later.project.root };
        let builds = self.builds.borrow();
        let Some(made) = builds.iter().find(|one| one.ended.is(ended) && is_same(&one.paper, &paper.path())) else {
            drop(builds);
            return self.end(later, Answer::refused(Code::NotFound));
        };
        let last_good = builds
            .iter()
            .rev()
            .find(|one| matches!(one.ended, Ended::Well(_)) && is_same(&one.paper, &paper.path()))
            .map(|one| one.name.clone());
        let revision = paper.revision_of(made.hash).and_then(|revision| {
            self.with_desk(&later.project, |desk| desk.revision_of(&owner, &paper.path(), revision)).flatten()
        });
        let Some(revision) = revision else {
            drop(builds);
            // It is of a text that nobody here has seen.
            return self.end(later, Answer::refused(Code::NotFound));
        };
        let (is_good, found) = match ended {
            Ended::Well(build) => (true, build.warnings.clone()),
            Ended::Badly(errors) => (false, errors.to_vec()),
        };
        let root = &later.project.root;
        let diagnostics: Vec<Value> = self
            .with_desk(&later.project, |desk| {
                let of = |one: &Diagnostic| {
                    let severity = match one.severity {
                        Severity::Error => "error",
                        Severity::Warning => "warning",
                        Severity::Info => "information",
                    };
                    let message = cut(&without_paths(&one.message, root), 4_000);
                    let mut said = json!({ "severity": severity, "message": message });
                    let file = one.file.clone().unwrap_or_else(|| paper.path());
                    if let (Some(line), Some(document)) = (one.line, desk.document(&file)) {
                        said["document"] = document.into();
                        said["line"] = line.into();
                    }
                    said
                };
                found.iter().take(MOST_SAID).map(of).collect()
            })
            .unwrap_or_default();
        let mut result = json!({
            "document": later.document, "revision": revision, "build": made.name,
            "state": if is_good { "succeeded" } else { "failed" },
            "current": is_current(&shell, paper, ended), "diagnostics": diagnostics, "artifact": made.artifact,
        });
        if found.len() > MOST_SAID {
            result["more"] = true.into();
        }
        if let Some(last_good) = last_good {
            result["last_good"] = last_good.into();
        }
        drop(builds);
        self.end(later, Answer::completed(shortened(result, &["diagnostics"])));
    }

    /// A piece of what there is to read about a build.
    pub(super) fn artifact(&self, name: &str, start: usize, most: usize) -> Answer {
        let builds = self.builds.borrow();
        let Some(made) = builds.iter().find(|one| one.artifact == name) else {
            return Answer::refused(Code::NotFound);
        };
        let text = &made.said;
        if !text.is_char_boundary(start) {
            return Answer::refused(Code::Invalid);
        }
        let end = floor_boundary(text, start.saturating_add(most)).max(start);
        Answer::completed(json!({
            "artifact": name, "media": "text/plain", "from": made.name, "start": start, "end": end,
            "total": text.len(), "text": text[start..end],
        }))
    }
}

/// How the last build of a paper ended, if there was one.
fn how_it_ended(paper: &Paper) -> Option<Ended> {
    match paper.build_state.get_untracked() {
        BuildState::Built => paper.build.get_untracked().filter(|build| !build.detached).map(Ended::Well),
        BuildState::Failed(errors) => Some(Ended::Badly(errors)),
        BuildState::NotBuilt | BuildState::NoToolchain => None,
    }
}

/// Whether everything that a build has read is as it was.
fn is_current(shell: &Shell, paper: &Paper, ended: &Ended) -> bool {
    if paper.outdated.get_untracked() {
        return false;
    }
    let on_screen = shell.sources.list.get_untracked();
    match ended {
        Ended::Well(build) => build.sources.iter().all(|source| {
            let open = on_screen.iter().find(|one| is_same(&one.file.path(), &source.path));
            match open {
                Some(open) => open.file.on_screen().hash == source.hash,
                None => files::load(&source.path).is_ok_and(|file| file.hash == source.hash),
            }
        }),
        // It says nothing about what it read, so nothing at all may have changed.
        Ended::Badly(_) => {
            paper.tried() == Some(paper.on_screen().hash) && on_screen.iter().all(|one| one.file.is_saved())
        }
    }
}

/// The words on the pages, with the numbers that only the typesetter knows.
fn text_of_pages(build: &Build) -> String {
    let mut text = String::new();
    for (page, view) in build.pages.iter().enumerate() {
        let start = PagePoint { page, slot: 0 };
        let span = PageSpan { start, end: PagePoint { page, slot: view.glyphs().len() } };
        text.push_str(&format!("[Page {}]\n{}\n\n", page + 1, build.span_text(&span)));
    }
    text
}
