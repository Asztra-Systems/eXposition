//! Following a page that an answer names to the paper that it was read in.
//!
//! What opens is the file that the question could read, and no other one with the same
//! name. If its bytes are others by now, that is said, and nothing is pointed at that is not
//! on the page.

use std::path::PathBuf;
use std::rc::Rc;

use exposition_workspace::lemma::papers::{Form, Reach};
use exposition_workspace::lemma::said::{Exchange, Part};

use floem::prelude::*;

use super::Assistant;
use super::thread::{Asked, Origin, Passage};
use crate::prose::PageLink;
use crate::reader::Shown;

/// What was found out about a page before anything opens.
struct Place {
    path: PathBuf,
    /// The pages that are shown beside the source.
    is_typeset: bool,
    /// The file is another one than the answer was made from.
    is_other: bool,
    /// Its bytes as they are now.
    hash: Option<String>,
    form: Form,
}

/// The state in which an answer has read a document last.
fn read_as(said: &Exchange, document: &str) -> Option<String> {
    said.parts.iter().rev().find_map(|part| match part {
        Part::Did(did) if did.document.as_deref() == Some(document) => did.revision.clone(),
        _ => None,
    })
}

impl Assistant {
    /// Show where a passage of a PDF was selected.
    pub fn show_in_paper(self: &Rc<Self>, passage: &Passage) {
        let Origin::Paper { hash, pages, .. } = &passage.origin else { return };
        let (hash, path) = (hash.to_string(), passage.path.clone());
        let first = passage.text.lines().next().unwrap_or_default();
        let (document, words) = (String::new(), Some(first.trim_end_matches('…').to_owned()));
        let (this, link) = (Rc::downgrade(self), PageLink { document, page: pages.0 + 1, words });
        let papers = self.papers.clone();
        let found = self.scope.create_sender(move |place: Place| {
            if let Some(assistant) = this.upgrade() {
                assistant.open_page(&place, &link);
            }
        });
        std::thread::spawn(move || {
            let now = papers.hash(&path).ok().map(|now| now.to_string());
            let is_other = now.as_ref() != Some(&hash);
            found(Place { form: Form::of(&path), is_typeset: false, is_other, hash: now, path });
        });
    }

    /// Show the page that an answer names, with the words that it says are there.
    pub fn follow_page(self: &Rc<Self>, asked: &Rc<Asked>, link: &PageLink) {
        let Some(shell) = self.shell() else { return };
        let Some(turn) = asked.turn.borrow().clone() else {
            return shell.say("Nobody knows any more which file that was.".into());
        };
        let root = self.project_asked_about(asked).map(|project| project.root);
        let read = read_as(&asked.now.borrow(), &link.document);
        let (state, papers) = (self.state.clone(), self.papers.clone());
        let (this, link) = (Rc::downgrade(self), link.clone());
        let document = link.document.clone();
        let found = self.scope.create_sender(move |place: Option<Place>| {
            let (Some(assistant), Some(place)) = (this.upgrade(), place) else {
                return shell.say("That file is no longer there.".into());
            };
            assistant.open_page(&place, &link);
        });
        // Whether the file is the same one takes reading all of it.
        std::thread::spawn(move || {
            let reach = Reach::of_turn(&state, &turn, root);
            found(reach.path(&state, &document).filter(|path| path.is_file()).map(|path| {
                let given = reach.given.iter().find(|one| one.document == document).map(|one| one.hash.to_string());
                let known = read.or(given);
                let now = papers.hash(&path).ok().map(|hash| hash.to_string());
                Place {
                    is_typeset: reach.is_typeset(&state, &document),
                    is_other: known.is_some() && known != now,
                    hash: now,
                    form: Form::of(&path),
                    path,
                }
            }));
        });
    }

    fn open_page(self: &Rc<Self>, place: &Place, link: &PageLink) {
        let Some(shell) = self.shell() else { return };
        let name = place.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let name = if place.is_typeset { "The manuscript".to_owned() } else { name };
        if place.form != Form::Pdf {
            shell.open(&place.path);
            if place.is_other {
                shell.say(format!("{name} has changed since this answer."));
            }
            return;
        }
        let session = shell.session.get_untracked().filter(|_| place.is_typeset);
        let reader = match session {
            Some(session) => {
                shell.show_pages();
                session.viewer.reader.clone()
            }
            None => {
                shell.open_reference(&place.path);
                let is_it =
                    |one: &&Rc<crate::reader::reference::Reference>| crate::reader::is_same(&one.path, &place.path);
                let Some(opened) = shell.references.with_untracked(|all| all.iter().find(is_it).cloned()) else {
                    return;
                };
                let is_outdated = |shown: &Option<Rc<Shown>>| {
                    shown.as_ref().is_some_and(|shown| Some(&shown.document.fingerprint) != place.hash.as_ref())
                };
                if opened.reader.shown.with_untracked(is_outdated) {
                    opened.load();
                }
                opened.reader.clone()
            }
        };
        // The typeset pages are no file that is read again.
        let now = place.hash.as_deref().filter(|_| !place.is_typeset);
        let (is_other, page) = (place.is_other, link.page);
        reader.promise(page - 1, link.words.clone(), now, move |is_found| {
            let words = match (is_other, is_found) {
                (true, true) => format!("{name} was replaced since this answer. The words are still on page {page}."),
                (true, false) => format!(
                    "{name} was replaced since this answer. Page {page} is shown as it is now, and the words that were \
                     cited are not on it."
                ),
                (false, false) => format!("Page {page} of {name} is open. The words could not be pointed out on it."),
                (false, true) => return,
            };
            shell.say(words);
        });
    }
}
