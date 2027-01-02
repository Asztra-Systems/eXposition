//! From a citation to the paper it stands for, and back to where one was writing.
//!
//! Which PDF an entry of a bibliography stands for is what the researcher said, never a
//! guess from a title or from a printed number. What is asked on a thread is answered
//! only while the same thing is still wanted.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use exposition_workspace::files::ContentHash;
use exposition_workspace::language::session::Place;
use exposition_workspace::lean::positions::{Lines, Span};
use exposition_workspace::project::Kind;
use exposition_workspace::research::library::{About, Cited, LibraryError, Link, Lost, Scope};
use exposition_workspace::research::shelf::{self, Book, Shelf, Work};
use floem::kurbo::Point;
use floem::prelude::*;
use floem::{FileDialog, FileSpec};

use crate::explorer::choose;
use crate::menu::Menu;
use crate::over::Question;
use crate::panes;
use crate::places::Hit;
use crate::reader::reference::Reference;
use crate::reader::{Document, Host, Keep, Pointed};
use crate::session::Session;
use crate::shell::{Region, Shell};
use crate::source::SourceView;
use crate::start::shortened;
use crate::statements::{OLDER, sources_of};

/// How much of a title and of a path a question has room for.
const TITLE: usize = 90;
const PATH: usize = 56;

/// An entry and the bibliography it is in.
#[derive(Clone, Debug)]
pub struct Entry {
    pub book: PathBuf,
    pub work: Work,
}

/// Says something where it was asked.
type Say = Rc<dyn Fn(String)>;

fn short(text: &str) -> String {
    let cut: String = text.chars().take(TITLE).collect();
    if cut.len() < text.len() { format!("{}…", cut.trim_end()) } else { cut }
}

impl Entry {
    /// The work in a few words, for a question.
    pub fn said(&self) -> String {
        let Work { title, people, year, key, .. } = &self.work;
        let title = if title.is_empty() { format!("the entry {key}") } else { format!("“{}”", short(title)) };
        let by = [people.as_str(), year].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
        if by.is_empty() { title } else { format!("{title} ({by})") }
    }

    fn cited(&self) -> Cited<'_> {
        Cited { bibliography: &self.book, key: &self.work.key }
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

impl Shell {
    /// Where notes on papers go: to the project, or to reading by itself.
    pub fn notes_scope(&self) -> Scope {
        self.sources.folder.with_untracked(|folder| folder.as_deref().map(Scope::project).unwrap_or_default())
    }

    pub fn keep(&self) -> Keep {
        Keep { state: self.state.clone(), scope: self.notes_scope() }
    }

    /// The bibliographies of the project as they are now, for a thread to go through.
    pub fn shelf_desk(&self) -> Option<shelf::Desk> {
        let open: HashMap<_, _> = self
            .sources
            .list
            .with_untracked(|list| list.iter().map(|source| (source.file.path(), source.file.text())).collect());
        Some(shelf::Desk {
            root: self.sources.folder.get_untracked()?,
            main: self.session.get_untracked().map(|session| session.paper.path()),
            open: Arc::new(open),
            known: self.works.clone(),
        })
    }

    /// Read all bibliographies that belong to a file. `then` hears of them unless
    /// something else was asked for since, or another project is open.
    pub fn read_shelf(self: &Rc<Self>, own: &Path, then: impl FnOnce(&Rc<Self>, Shelf) + 'static) {
        let turn = self.next_turn();
        let asked = self.clone();
        self.read_shelf_while(own, move || asked.lean.asking.get() == turn, then);
    }

    /// The same for a list or a form, which want it for as long as they are there, whatever
    /// is typed or clicked in them.
    pub fn read_shelf_while(
        self: &Rc<Self>,
        own: &Path,
        is_wanted: impl Fn() -> bool + 'static,
        then: impl FnOnce(&Rc<Self>, Shelf) + 'static,
    ) {
        // Without a project there are none.
        let Some(desk) = self.shelf_desk() else { return then(self, Shelf::default()) };
        let (shell, root, own) = (self.clone(), desk.root.clone(), own.to_path_buf());
        let then = Cell::new(Some(then));
        let read = self.scope.create_sender(move |shelf: Shelf| {
            let is_wanted = is_wanted() && shell.sources.folder.get_untracked().as_ref() == Some(&root);
            if let Some(then) = then.take().filter(|_| is_wanted) {
                then(&shell, shelf);
            }
        });
        std::thread::spawn(move || read(desk.shelf(Some(&own))));
    }

    /// Whether there is a citation or an entry at an offset.
    pub fn cites(&self, source: &Rc<SourceView>, offset: usize) -> bool {
        self.sources.folder.with_untracked(Option::is_some) && !keys_at(source, offset).is_empty()
    }

    /// Open the paper that is cited at an offset, or whose entry is there.
    pub fn open_cited(self: &Rc<Self>, source: &Rc<SourceView>, offset: usize) {
        self.with_cited(source, offset, Self::open_entry_of);
    }

    /// Have another PDF stand for what is cited there.
    pub fn relink_cited(self: &Rc<Self>, source: &Rc<SourceView>, offset: usize) {
        self.with_cited(source, offset, |shell, entry| shell.offer_pdf(&entry));
    }

    fn with_cited(self: &Rc<Self>, source: &Rc<SourceView>, offset: usize, act: fn(&Rc<Self>, Entry)) {
        let keys = keys_at(source, offset);
        let (asked, path) = (source.clone(), source.file.path());
        let say: Say = Rc::new(move |said| asked.writing.say(offset..offset, said));
        if keys.is_empty() {
            return say("There is no citation here.".into());
        }
        if shelf::is_bib(&path) || shelf::is_yaml(&path) {
            // The entry itself, of which there may be another with its key.
            let works = shelf::works(&path, &source.file.text());
            let work = works.into_iter().find(|work| (work.range.start..=work.range.end).contains(&offset));
            return match work {
                Some(work) => act(self, Entry { book: path, work }),
                None => say("There is no citation here.".into()),
            };
        }
        self.find_entry(keys, &path, say, act);
    }

    /// What is cited at a place of the pages: the keys as they are in the typeset text.
    pub fn cites_at(&self, document: &Document, pointed: &Pointed) -> Option<(usize, Vec<std::ops::Range<usize>>)> {
        let build = document.build()?;
        // The number in a link is not looked at. Its place in the source is what counts.
        let at = match pointed {
            Pointed::Link { page, x, y, .. } => Pointed::Text { page: *page, x: *x, y: *y },
            pointed => *pointed,
        };
        sources_of(document, build, &at).into_iter().take(50).find_map(|span| {
            let source = &build.sources[span.file];
            let cited = shelf::cited_at(Kind::of(&source.path), &source.text, span.range.start)?;
            let one = cited.key_at(span.range.start).filter(|_| span.range.len() < cited.range.len());
            Some((span.file, one.map_or(cited.keys, |one| vec![one])))
        })
    }

    /// Open the paper that is cited at a place of the pages.
    pub fn open_cited_on_page(self: &Rc<Self>, session: &Rc<Session>, document: &Document, pointed: &Pointed) {
        session.viewer.reader.leave_full();
        let Some(build) = document.build() else { return };
        let telling = session.clone();
        let say: Say = Rc::new(move |said| telling.tell(said));
        if build.detached {
            return say(OLDER.into());
        }
        let Some((file, keys)) = self.cites_at(document, pointed) else {
            return say("There is no citation here that its source tells of.".into());
        };
        let typeset = &build.sources[file];
        // The source may say something else by now.
        let now: Result<Vec<_>, _> = keys.into_iter().map(|key| self.label_now(typeset, key)).collect();
        match now {
            Ok(now) => {
                let keys = now.iter().map(|label| label.key().to_owned()).collect();
                self.find_entry(keys, &typeset.path, say, Self::open_entry_of);
            }
            Err(reason) => say(reason),
        }
    }

    /// Find the entries for these keys, and act on the one that is meant.
    fn find_entry(self: &Rc<Self>, keys: Vec<String>, own: &Path, say: Say, act: fn(&Rc<Self>, Entry)) {
        self.read_shelf(own, move |shell, shelf| {
            if shell.over.with_untracked(Option::is_some) {
                return;
            }
            let mut found = Vec::new();
            for key in &keys {
                for (book, work) in shelf.find(key) {
                    found.push((book.clone(), work.clone()));
                }
            }
            if let [(book, work)] = found.as_slice() {
                return act(shell, Entry { book: book.path.clone(), work: work.clone() });
            }
            if found.is_empty() {
                let names = keys.iter().map(|key| format!("“{key}”")).collect::<Vec<_>>().join(" or ");
                let lost = shelf.missing.first().map(|path| format!(" {} is missing.", name_of(path)));
                return say(format!("No bibliography of this paper has {names}.{}", lost.unwrap_or_default()));
            }
            let hits = found.iter().map(|(book, work)| {
                let lines = Lines::of(&book.text);
                let span = Span { start: lines.position(work.place.start), end: lines.position(work.place.end) };
                let place = Place { file: book.path.clone(), span };
                let hit = Hit::new(
                    place,
                    &book.text,
                    work.place.clone(),
                    shell.sources.name(&book.path),
                    work.people.clone(),
                );
                hit.reading(short(&work.said()))
            });
            let hits = Rc::new(hits.collect::<Vec<_>>());
            shell.show_choices("Which of these is meant?".into(), hits, move |shell, at| {
                let (book, work) = &found[at];
                act(shell, Entry { book: book.path.clone(), work: work.clone() });
            });
        });
    }

    /// Show an entry in its bibliography.
    pub fn go_to_entry(self: &Rc<Self>, entry: &Entry) {
        let (entry, own) = (entry.clone(), entry.book.clone());
        self.read_shelf(&own, move |shell, shelf| {
            let is_it = |(book, work): &(&Book, &Work)| book.path == entry.book && work.about() == entry.work.about();
            match shelf.find(&entry.work.key).into_iter().find(is_it) {
                Some((book, work)) => {
                    let lines = Lines::of(&book.text);
                    let span = Span { start: lines.position(work.place.start), end: lines.position(work.place.end) };
                    shell.go_to(&Place { file: book.path.clone(), span });
                }
                None => shell.say(format!("{} has changed since. Look again to find it.", name_of(&entry.book))),
            }
        });
    }

    /// Open the PDF of an entry, or ask for it.
    pub fn open_entry_of(self: &Rc<Self>, entry: Entry) {
        let linked = self.state.library().and_then(|library| library.linked(&self.notes_scope(), entry.cited()));
        let link = match linked {
            Ok(Some(link)) => link,
            Ok(None) => return self.offer_pdf(&entry),
            Err(error) => return self.trouble.set(Some(error.to_string())),
        };
        if !link.about.is_same_work(&entry.work.about()) {
            return self.ask_whether_same(entry, link);
        }
        if !self.is_open(&link.paper.path) && !link.paper.path.is_file() {
            return self.ask_where(entry, link);
        }
        self.open_reference(&link.paper.path);
    }

    /// The key was given to another work since the PDF was linked.
    fn ask_whether_same(self: &Rc<Self>, entry: Entry, link: Link) {
        let was = if link.about.title.is_empty() {
            "another work".into()
        } else {
            format!("“{}”", short(&link.about.title))
        };
        let text = format!(
            "When {} was linked, {} stood for {was}. Now it stands for {}.",
            name_of(&link.paper.path),
            entry.work.key,
            entry.said()
        );
        let (kept, other) = (entry.clone(), entry);
        let question = Question::new("Is this still the right paper?", text, "Cancel")
            .also("Link another PDF…", move |shell| shell.choose_pdf_for(&other))
            .or("Keep and open", move |shell| {
                let Link { paper, .. } = &link;
                let about = kept.work.about();
                let scope = shell.notes_scope();
                let linked = shell
                    .state
                    .library()
                    .and_then(|library| library.link(&scope, kept.cited(), &paper.path, paper.hash, &about));
                match linked {
                    Ok(_) => shell.open_entry_of(kept.clone()),
                    Err(error) => shell.trouble.set(Some(error.to_string())),
                }
            });
        self.ask(question);
    }

    fn ask_where(self: &Rc<Self>, entry: Entry, link: Link) {
        let text = format!(
            "{} was linked to {}. It may have been moved or renamed.",
            shortened(&link.paper.path, PATH),
            entry.said()
        );
        let title = format!("{} is not there any more", name_of(&link.paper.path));
        let other = entry.clone();
        let question = Question::new(title, text, "Cancel")
            .also("Link another PDF…", move |shell| shell.choose_pdf_for(&other))
            .or("Find it…", move |shell| {
                let (entry, link) = (entry.clone(), link.clone());
                let title = format!("Where is {} now?", name_of(&link.paper.path));
                shell.choose_reference(title, move |shell, path| shell.found_again(&entry, &link, path));
            });
        self.ask(question);
    }

    /// The researcher says where a PDF that was moved is now.
    pub fn found_again(self: &Rc<Self>, entry: &Entry, link: &Link, path: &Path) {
        let (entry, link, path) = (entry.clone(), link.clone(), path.to_path_buf());
        self.hash_file(&path.clone(), move |shell, hash| {
            let scope = shell.notes_scope();
            let found = shell.state.library().and_then(|library| library.reconnect(&scope, link.paper.number, &path, hash));
            match found {
                Ok(_) => {
                    // It may be open already, without its notes.
                    shell.reread_notes();
                    shell.open_reference(&path);
                }
                Err(LibraryError::Differs) => {
                    let text = format!(
                        "{} does not have the same contents as the PDF that was linked. If it is another version of {}, its marks are listed until you say where they belong.",
                        name_of(&path),
                        entry.said()
                    );
                    let (from, to) = (link.paper.path.clone(), path.clone());
                    shell.ask(Question::new("This is not the same file", text, "Cancel").or("It is another version", move |shell| {
                        let scope = shell.notes_scope();
                        match shell.state.library().and_then(|library| library.moved(&scope, &from, &to)) {
                            Ok(()) => {
                                shell.reread_notes();
                                shell.open_reference(&to);
                            }
                            Err(error) => shell.trouble.set(Some(error.to_string())),
                        }
                    }));
                }
                Err(error) => shell.trouble.set(Some(error.to_string())),
            }
        });
    }

    /// Ask which PDF an entry stands for.
    fn offer_pdf(self: &Rc<Self>, entry: &Entry) {
        let text = format!(
            "Choose the PDF for {}. The file stays where it is and is not changed. From then on, {} opens it.",
            entry.said(),
            entry.work.key
        );
        let mut question = Question::new("Link a PDF to this citation", text, "Cancel");
        // One that is being read is likely the one that is meant, but only the
        // researcher knows.
        let seen = Effect::untrack(|| self.panes.seen(panes::Kind::Reference));
        let open = self.references.with_untracked(|all| {
            let seen = all.iter().find(|one| Some(one.number) == seen);
            seen.or(all.last()).cloned()
        });
        if let Some(open) = open {
            let (entry, path) = (entry.clone(), open.path.clone());
            let label = format!("Use {}", short_name(&open.name));
            question = question.also(&label, move |shell| shell.link_pdf(&entry, &path));
        }
        let entry = entry.clone();
        self.ask(question.or("Choose a PDF…", move |shell| shell.choose_pdf_for(&entry)));
    }

    fn choose_pdf_for(self: &Rc<Self>, entry: &Entry) {
        let entry = entry.clone();
        let title = format!("Choose the PDF for {}", entry.work.key);
        self.choose_reference(title, move |shell, path| shell.link_pdf(&entry, path));
    }

    fn choose_reference(self: &Rc<Self>, title: String, then: impl Fn(&Rc<Self>, &Path) + 'static) {
        let root = self.sources.folder.get_untracked();
        let mut dialog =
            FileDialog::new().title(title).allowed_types(vec![FileSpec { name: "PDF", extensions: &["pdf"] }]);
        if let Some(root) = &root {
            dialog = dialog.force_starting_directory(root.clone());
        }
        choose(dialog, self, move |shell, path| {
            // The dialog may be answered when another project is open.
            if shell.sources.folder.get_untracked() == root {
                then(shell, path);
            }
        });
    }

    /// Let an entry stand for a PDF from now on, and open it.
    pub fn link_pdf(self: &Rc<Self>, entry: &Entry, path: &Path) {
        let (entry, path) = (entry.clone(), path.to_path_buf());
        self.hash_file(&path.clone(), move |shell, hash| {
            let scope = shell.notes_scope();
            let linked = shell
                .state
                .library()
                .and_then(|library| library.link(&scope, entry.cited(), &path, hash, &entry.work.about()));
            match linked {
                Ok(_) => {
                    shell.reread_notes();
                    shell.open_reference(&path);
                }
                Err(error) => shell.trouble.set(Some(error.to_string())),
            }
        });
    }

    /// Read the bytes of a PDF to know it by. `then` is not called when another project
    /// is open by the time it was read, or another PDF was chosen.
    fn hash_file(self: &Rc<Self>, path: &Path, then: impl Fn(&Rc<Self>, ContentHash) + 'static) {
        let (shell, root, name, path) =
            (self.clone(), self.sources.folder.get_untracked(), name_of(path), path.to_path_buf());
        let turn = self.choosing.get() + 1;
        self.choosing.set(turn);
        let read = self.scope.create_sender(move |hash: std::io::Result<ContentHash>| {
            if shell.sources.folder.get_untracked() != root || shell.choosing.get() != turn {
                return;
            }
            match hash {
                Ok(hash) => then(&shell, hash),
                Err(error) => shell.trouble.set(Some(format!("{name} cannot be read: {error}."))),
            }
        });
        std::thread::spawn(move || read(std::fs::read(path).map(|bytes| ContentHash::of(&bytes))));
    }
}

impl Shell {
    /// The folder of a project is another one now, and its notes go along.
    pub fn notes_move_with_project(&self, from: &Path, to: &Path) -> Result<(), String> {
        let moved = self.state.library().and_then(|library| library.project_moved(from, to));
        let moved = moved.and(self.state.proofs().and_then(|proofs| proofs.project_moved(from, to)));
        moved.map_err(|error| format!("The notes from {} did not come along: {error}", name_of(from)))
    }

    /// A file or folder of the project was moved or renamed here.
    pub fn notes_follow(&self, from: &Path, to: &Path) {
        let moved = self.state.library().and_then(|library| library.moved(&self.notes_scope(), from, to));
        if let Err(error) = moved {
            self.trouble.set(Some(format!("Notes on what was moved could not follow it: {error}")));
        }
        self.links_follow(from, to);
    }

    /// The papers that are open show what is kept about them now.
    fn reread_notes(&self) {
        let scope = self.notes_scope();
        for paper in self.references.get_untracked() {
            paper.reader.keep_marks_in(scope.clone());
        }
    }

    /// If a project with notes is gone, and its papers are in this folder or its
    /// bibliography cites the same ones, it was likely renamed. Only the researcher can
    /// tell, so they are asked until they do.
    pub fn look_for_lost_notes(self: &Rc<Self>, folder: &Path) {
        let (shell, state, root) = (self.clone(), self.state.clone(), folder.to_path_buf());
        let found = {
            let root = root.clone();
            self.scope.create_sender(move |before: PathBuf| {
                if shell.sources.folder.get_untracked().as_ref() == Some(&root)
                    && shell.over.with_untracked(Option::is_none)
                {
                    shell.ask_about_notes(&before, &root);
                }
            })
        };
        std::thread::spawn(move || {
            let Ok(library) = state.library() else { return };
            if !matches!(library.is_settled(&Scope::project(&root)), Ok(false)) {
                return;
            }
            let is_here = |(path, hash): &(PathBuf, ContentHash)| {
                std::fs::read(root.join(path)).is_ok_and(|bytes| ContentHash::of(&bytes) == *hash)
            };
            // Its papers may all be elsewhere. Then the same key for the same work tells.
            let is_cited = |(book, key, about): &(PathBuf, String, About)| {
                let book = root.join(book);
                let works = std::fs::read_to_string(&book).map(|text| shelf::works(&book, &text)).unwrap_or_default();
                works.iter().any(|work| work.key == *key && work.about().is_surely(about))
            };
            let is_same = |lost: &Lost| lost.papers.iter().any(is_here) || lost.cited.iter().any(is_cited);
            let lost = library.lost_projects().unwrap_or_default();
            if let Some(before) = lost.into_iter().find(is_same) {
                found(before.root);
            }
        });
    }

    fn ask_about_notes(self: &Rc<Self>, before: &Path, now: &Path) {
        let text = format!(
            "Papers that this project has or cites have notes from {}, which is not there any more. If you renamed or \
             moved that folder, its notes and linked PDFs can come along.",
            shortened(before, PATH)
        );
        let kept = now.to_path_buf();
        let (before, now) = (before.to_path_buf(), now.to_path_buf());
        let question = Question::new("Was this project somewhere else before?", text, "Not now")
            .also("It is another project", move |shell| {
                let settled = shell.state.library().and_then(|library| library.settle(&Scope::project(&kept)));
                if let Err(error) = settled {
                    shell.trouble.set(Some(error.to_string()));
                }
            })
            .or("Bring the notes along", move |shell| {
                let moved = shell.state.library().and_then(|library| library.project_moved(&before, &now));
                let moved = moved.and(shell.state.proofs().and_then(|proofs| proofs.project_moved(&before, &now)));
                match moved {
                    Ok(()) => shell.reread_notes(),
                    Err(error) => shell.trouble.set(Some(error.to_string())),
                }
            });
        self.ask(question);
    }
}

fn short_name(name: &str) -> String {
    let count = name.chars().count();
    if count <= 28 { name.to_owned() } else { format!("{}…", name.chars().take(26).collect::<String>()) }
}

/// The keys that are cited at an offset: the one there, or all of its citation.
fn keys_at(source: &SourceView, offset: usize) -> Vec<String> {
    let (path, text) = (source.file.path(), source.file.text());
    if shelf::is_bib(&path) || shelf::is_yaml(&path) {
        let works = shelf::works(&path, &text);
        let here = works.into_iter().find(|work| (work.range.start..=work.range.end).contains(&offset));
        return here.map(|work| work.key).into_iter().collect();
    }
    let kind = source.kind.get_untracked();
    let Some(cited) =
        Some(kind).filter(|kind| kind.is_manuscript()).and_then(|kind| shelf::cited_at(kind, &text, offset))
    else {
        return Vec::new();
    };
    let keys = cited.key_at(offset).map_or(cited.keys, |key| vec![key]);
    keys.into_iter().map(|key| text[key].to_owned()).collect()
}

/// What the window adds to a paper by someone else.
struct Reading {
    shell: Weak<Shell>,
    paper: Weak<Reference>,
}

impl Host for Reading {
    fn can_leave(&self, forward: bool) -> bool {
        let ways = self.shell.upgrade().map(|shell| shell.ways.get()).unwrap_or_default();
        if forward { ways.forward } else { ways.back }
    }

    fn leave(&self, forward: bool) {
        if let Some(shell) = self.shell.upgrade() {
            self.settle();
            shell.step_trail(forward);
        }
    }

    fn selected(&self) {
        if let (Some(shell), Some(paper)) = (self.shell.upgrade(), self.paper.upgrade()) {
            shell.assistant.select_in_paper(&paper);
        }
    }

    fn open_menu(&self, pointed: Option<Pointed>, at: Point) {
        if let (Some(shell), Some(paper)) = (self.shell.upgrade(), self.paper.upgrade()) {
            shell.reading_menu(&paper, pointed, at);
        }
    }
}

impl Reading {
    fn settle(&self) {
        if let Some(paper) = self.paper.upgrade() {
            paper.reader.leave_full();
            // It says so itself if that fails, and the text stays.
            let _ = paper.reader.settle_notes();
        }
    }
}

impl Shell {
    /// Return from the paper that has the keyboard, in its pages or in a note, to where
    /// something was being written. Returns whether one has it.
    pub fn leave_paper(self: &Rc<Self>) -> bool {
        let Some(paper) = Effect::untrack(|| self.reference().filter(|_| !self.panes.settings.get())) else {
            return false;
        };
        let is_full =
            self.desk.stage.with_untracked(|stage| stage.as_ref().is_some_and(|one| Rc::ptr_eq(one, &paper.reader)));
        if !is_full && self.region() != Some(Region::Tabs) {
            return false;
        }
        self.return_from(&paper);
        true
    }

    /// Return to where something was being written, in one step.
    pub fn return_from(self: &Rc<Self>, paper: &Reference) {
        paper.reader.leave_full();
        // It says so itself if a note cannot be saved, and keeps the text.
        let _ = paper.reader.settle_notes();
        self.return_to_writing();
    }

    /// Let a paper be left for where one was writing, and be marked.
    pub fn host_reference(self: &Rc<Self>, paper: &Rc<Reference>) {
        paper.reader.set_host(Rc::new(Reading { shell: Rc::downgrade(self), paper: Rc::downgrade(paper) }));
    }

    /// What can be done with what is under the pointer in a paper by someone else.
    fn reading_menu(self: &Rc<Self>, paper: &Rc<Reference>, pointed: Option<Pointed>, at: Point) {
        let on = |act: fn(&Rc<crate::reader::Reader>)| {
            let reader = paper.reader.clone();
            move |_: &Rc<Self>| act(&reader)
        };
        let mut menu = Menu::default();
        if paper.reader.selected().is_some() {
            menu = menu.row("Highlight", "Ctrl+H", on(|reader| reader.highlight(false)));
            menu = menu.row("Highlight and write a note", "Ctrl+Shift+N", on(|reader| reader.highlight(true)));
            menu = menu.row("Copy", "Ctrl+C", on(|reader| reader.copy())).rule();
        }
        match pointed {
            Some(Pointed::Mark(number)) => {
                let (noted, removed) = (paper.reader.clone(), paper.reader.clone());
                menu = menu.row("Open its note", "", move |_| noted.open_note(number, true));
                menu = menu.row("Remove this mark", "", move |_| {
                    if let Some(marks) = removed.marks() {
                        marks.remove(number);
                    }
                });
                menu = menu.rule();
            }
            Some(Pointed::Link { target, .. }) => {
                let followed = paper.reader.clone();
                menu = menu
                    .row(format!("Go to page {}", target.page + 1), "", move |_| _ = followed.follow(target))
                    .rule();
            }
            _ => {}
        }
        menu = menu.row("Bookmark this page", "Ctrl+D", on(|reader| reader.bookmark()));
        menu = menu.row("Write a note on this page", "", on(|reader| reader.note_page_in_view()));
        menu = menu.row("Marks", "Ctrl+Shift+B", on(|reader| reader.open_marks()));
        if self.ways.get_untracked().writing {
            let left = paper.clone();
            menu = menu.rule().row("Return to writing", "Ctrl+F12", move |shell| shell.return_from(&left));
        }
        self.show_menu(menu, at);
    }
}
