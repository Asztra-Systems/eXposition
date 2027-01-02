//! Making, renaming, moving and deleting files of the project from its list.
//!
//! What is open is saved before its file moves, and nothing is written until it
//! has arrived, so nothing that is late can bring the old path back. What cannot
//! be done leaves everything as it was, with the reason.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use exposition_workspace::arrange::{ArrangeError, Project};
use exposition_workspace::incoming;
use exposition_workspace::os;
use exposition_workspace::project::{self, Entry, Kind};
use exposition_workspace::unsaved;
use floem::prelude::*;

use crate::explorer::{Naming, moved_path};
use crate::file::OpenFile;
use crate::lean::LeanFile;
use crate::over::Question;
use crate::palette::Purpose;
use crate::panes::OpenDocument;
use crate::reader::is_same;
use crate::reader::reference::Reference;
use crate::shell::{Region, Shell};
use crate::source::SourceView;

/// More than this many are not counted.
const MANY: usize = 2000;

/// What is open below a path.
struct Open {
    sources: Vec<Rc<SourceView>>,
    lean: Vec<Rc<LeanFile>>,
    references: Vec<Rc<Reference>>,
}

impl Open {
    fn files(&self) -> impl Iterator<Item = &Rc<OpenFile>> {
        self.sources.iter().map(|one| &one.file).chain(self.lean.iter().map(|one| &one.file))
    }

    fn documents(&self) -> impl Iterator<Item = OpenDocument> {
        let sources = self.sources.iter().cloned().map(OpenDocument::Source);
        let lean = self.lean.iter().cloned().map(OpenDocument::Lean);
        sources.chain(lean).chain(self.references.iter().cloned().map(OpenDocument::Reference))
    }
}

/// Why something keeps its path.
enum Stays {
    Because(String),
    /// What was done in this file could no longer be undone.
    History(String),
    /// It is where it should go already.
    There,
}

impl<T: ToString> From<T> for Stays {
    fn from(reason: T) -> Self {
        Self::Because(reason.to_string())
    }
}

/// Why a paper with a note that cannot be saved has to stay as it is.
fn unsaved_note(open: &Open) -> Option<String> {
    let paper = open.references.iter().find(|one| !one.reader.settle_notes())?;
    Some(format!("A note on {} could not be saved, so nothing was changed.", paper.name))
}

impl Shell {
    pub fn new_file(self: &Rc<Self>) {
        let Some(place) = self.tree.target() else { return };
        let has_list = || Effect::untrack(|| self.shows(Region::Files));
        if !has_list() {
            self.toggle_files();
        }
        // It says so itself if there is no room for it.
        if has_list() {
            self.tree.name(Naming::NewFile(place));
        }
    }

    /// The ending of the files that this project is written in.
    pub fn written_in(&self) -> &'static str {
        let is_typst = |path: &Path| Kind::of(path) == Kind::Typst;
        let main = self.session.with_untracked(|session| session.as_ref().map(|session| session.paper.path()));
        let main = main.or_else(|| self.last_source.borrow().clone());
        if main.is_some_and(|main| is_typst(&main)) { "typ" } else { "tex" }
    }

    /// Take the name that was typed. A name that cannot be used stays there to be
    /// corrected.
    pub fn finish_naming(self: &Rc<Self>, name: &str) {
        let (Some(root), Some(naming)) = (self.sources.folder.get_untracked(), self.tree.naming.get_untracked()) else {
            return;
        };
        self.trouble.set(None);
        self.note.set(None);
        let name = name.trim_matches(['\r', '\n']);
        let project = Project { root: &root };
        let made = match &naming {
            Naming::Rename(path) => {
                let folder = path.parent().unwrap_or(&root).to_path_buf();
                return self.relocate(path, &folder, name);
            }
            // It is written in what the paper is, unless the name says otherwise.
            Naming::NewFile(folder) if !name.contains('.') && !name.trim().is_empty() => {
                project.new_file(folder, &format!("{name}.{}", self.written_in()))
            }
            Naming::NewFile(folder) => project.new_file(folder, name),
            Naming::NewFolder(folder) => project.new_folder(folder, name),
        };
        if let (Ok(path), Naming::NewFile(_), Some(timeline)) = (&made, &naming, self.state.tracked()) {
            self.state.note_gap(timeline.made(path));
        }
        let path = match made {
            Ok(path) => path,
            Err(error) => return self.trouble.set(Some(error.to_string())),
        };
        self.tree.naming.set(None);
        self.tree.changed(&[path.parent().unwrap_or(&root)]);
        self.tree.reveal(&path);
        // A page may have been waiting for a file of this name.
        self.look_at_pages();
        match naming {
            Naming::NewFile(_) => self.open_entry(&path, Kind::of(&path)),
            _ => self.focus(Region::Files),
        }
    }

    /// Leave the name as it was. `by_key` tells that the list keeps the keyboard.
    pub fn stop_naming(self: &Rc<Self>, by_key: bool) {
        if self.tree.naming.with_untracked(Option::is_none) {
            return;
        }
        self.tree.naming.set(None);
        self.trouble.set(None);
        if by_key {
            self.focus(Region::Files);
        }
    }

    pub fn look_at_pages(&self) {
        if let Some(session) = self.session.get_untracked() {
            session.paper.see_whether_current();
        }
    }

    /// Why the paper cannot do without this now.
    fn is_needed(&self, path: &Path, act: &str) -> Option<String> {
        let session = self.session.get_untracked()?;
        let main = &session.paper.path();
        if !is_same(main, path) && !project::is_within(path, main) {
            return None;
        }
        let name = self.sources.name(main);
        let what = if is_same(main, path) { "This is" } else { "This folder holds" };
        Some(format!(
            "{what} the main document, {name}. Choose another main document before you {act} it, or close the project and \
             use File Explorer."
        ))
    }

    /// Say why the paper cannot do without this, if it cannot.
    fn is_refused(&self, path: &Path, act: &str) -> bool {
        self.note.set(None);
        self.trouble.set(self.is_needed(path, act));
        self.trouble.with_untracked(Option::is_some)
    }

    /// Ask for another name.
    pub fn begin_rename(&self, path: &Path) {
        if !self.is_refused(path, "rename") {
            self.tree.name(Naming::Rename(path.to_path_buf()));
        }
    }

    /// Ask for another folder.
    pub fn begin_move(self: &Rc<Self>, paths: &[PathBuf]) {
        if !paths.iter().any(|path| self.is_refused(path, "move")) {
            self.find_file(Purpose::MoveTo(paths.into()));
        }
    }

    /// Give something another name or another folder. What is open and is text
    /// stays open, with its history.
    pub fn relocate(self: &Rc<Self>, path: &Path, folder: &Path, name: &str) {
        self.relocate_knowing(path, folder, name, false);
    }

    /// `is_known` tells that the researcher agreed to lose what can be undone.
    fn relocate_knowing(self: &Rc<Self>, path: &Path, folder: &Path, name: &str, is_known: bool) {
        self.trouble.set(None);
        self.note.set(None);
        match self.carry(path, folder, name, is_known) {
            Ok(to) => {
                let old = self.sources.name(path);
                self.say(match to.is_dir() {
                    true => {
                        format!(
                            "Files that refer to something in {old} still use the old path. Update them where needed."
                        )
                    }
                    false => format!("Files that refer to {old} still use the old path. Update them where needed."),
                });
                self.focus(Region::Files);
            }
            Err(Stays::There) => self.stop_naming(true),
            Err(Stays::Because(reason)) => self.trouble.set(Some(reason)),
            Err(Stays::History(file)) => {
                let act = if path.parent() == Some(folder) { "rename" } else { "move" };
                self.warn_of_history(&file, act, path, folder, name);
            }
        }
    }

    /// Move something that is one of several. Nothing if what can be undone in it would be lost,
    /// which has to be asked about.
    pub fn try_to_move(
        self: &Rc<Self>,
        path: &Path,
        folder: &Path,
        name: &str,
        is_known: bool,
    ) -> Result<Option<PathBuf>, String> {
        match self.carry(path, folder, name, is_known) {
            Ok(to) => Ok(Some(to)),
            Err(Stays::There) => Ok(Some(path.to_path_buf())),
            Err(Stays::History(_)) => Ok(None),
            Err(Stays::Because(reason)) => Err(reason),
        }
    }

    /// Give something another path for Lemma, or to take that back. Nothing is asked, so
    /// it stays if anything speaks against it.
    pub fn relocate_for(self: &Rc<Self>, path: &Path, folder: &Path, name: &str) -> Result<PathBuf, String> {
        self.carry(path, folder, name, false).map_err(|stays| match stays {
            Stays::Because(reason) => reason,
            Stays::There => "It is there already.".into(),
            Stays::History(file) => format!("What was done in {file} could no longer be undone. Close it first."),
        })
    }

    fn carry(self: &Rc<Self>, path: &Path, folder: &Path, name: &str, is_known: bool) -> Result<PathBuf, Stays> {
        let Some(root) = self.sources.folder.get_untracked() else { return Err("No project is open.".into()) };
        let project = Project { root: &root };
        let to = project.plan(path, folder, name)?;
        if to == path {
            return Err(Stays::There);
        }
        let act = if path.parent() == Some(folder) { "rename" } else { "move" };
        if let Some(reason) = self.is_needed(path, act) {
            return Err(reason.into());
        }
        let open = self.open_below(path);
        // Lean knows a file by its path, and what is no text any more has no
        // editor. These keep their tabs until the file has arrived, and are
        // closed and opened again then.
        let becomes = |one: &SourceView| Kind::of(&moved_path(&one.file.path(), path, &to));
        let (kept, others): (Vec<_>, Vec<_>) = open.sources.into_iter().partition(|one| becomes(one).is_source());
        let open = Open { sources: others, ..open };
        if let (Some(file), false) = (open.files().find(|file| file.has_history()), is_known) {
            return Err(Stays::History(file.name()));
        }
        self.settle(kept.iter().map(|one| &one.file).chain(open.files()))?;
        if let Some(reason) = unsaved_note(&open) {
            return Err(reason.into());
        }
        // Their new paths, as they will be known once they are there.
        let real = std::fs::canonicalize(folder).map_or_else(|_| to.clone(), |folder| folder.join(name));
        let reserved: Result<Vec<_>, _> =
            kept.iter().map(|one| one.file.reserve(&moved_path(&one.file.path(), path, &real))).collect();
        let reserved = reserved?;
        let files: Vec<_> = kept.iter().map(|one| &one.file).chain(open.files()).collect();
        let own: Vec<PathBuf> = files.iter().map(|file| file.path()).collect();
        files.iter().for_each(|file| file.leave());
        self.retire_servers();
        let timeline = self.state.tracked();
        let done = project.reserve(&self.state, path, &own).and_then(|locks| {
            let _alone = timeline.as_ref().map(|timeline| timeline.arrange());
            let done = project.relocate(path, folder, name);
            if let (Ok(to), Some(timeline)) = (&done, &timeline) {
                self.state.note_gap(timeline.moved(path, to));
            }
            drop(locks);
            done
        });
        let to = match done {
            Ok(to) => to,
            Err(error) => {
                files.iter().for_each(|file| file.stay());
                return Err(error.into());
            }
        };
        self.notes_follow(path, &to);
        self.assistant.moved(&root, path, &to);
        Effect::batch(|| {
            self.tree.naming.set(None);
            for (one, reserved) in kept.iter().zip(reserved) {
                let new = moved_path(&one.file.path(), path, &to);
                one.file.arrived(&new, reserved);
                one.kind.set(Kind::of(&new));
            }
            for one in open.documents() {
                let old = Effect::untrack(|| one.follow_path());
                self.open_again(&one, &moved_path(&old, path, &to));
            }
            self.tree.moved(path, &to);
        });
        self.record();
        self.look_at_pages();
        Ok(to)
    }

    fn warn_of_history(self: &Rc<Self>, file: &str, act: &'static str, path: &Path, folder: &Path, name: &str) {
        self.tree.naming.set(None);
        let title = format!("Undo history of {file}");
        let text = format!(
            "To {act} this, {file} has to be closed and opened again. Its text is saved, but what you did in it so far \
             can no longer be undone."
        );
        let (path, folder, name) = (path.to_path_buf(), folder.to_path_buf(), name.to_owned());
        let go_on = if act == "rename" { "Rename" } else { "Move" };
        self.ask(
            Question::new(title, text, "Cancel")
                .or(go_on, move |shell| shell.relocate_knowing(&path, &folder, &name, true)),
        );
    }

    /// Everything that is open at this path or below it.
    fn open_below(&self, path: &Path) -> Open {
        let is_below = |one: &Path| is_same(one, path) || project::is_within(path, one);
        let mut open = Open {
            sources: self.sources.list.get_untracked(),
            lean: self.lean.files.get_untracked(),
            references: self.references.get_untracked(),
        };
        open.sources.retain(|one| is_below(&one.file.path()));
        open.lean.retain(|one| is_below(&one.file.path()));
        open.references.retain(|one| is_below(&one.path));
        open
    }

    /// Save these. The reason if one of them cannot be.
    pub fn settle<'a>(&self, mut files: impl Iterator<Item = &'a Rc<OpenFile>>) -> Result<(), String> {
        let Some(file) = files.find(|file| !file.settle()) else { return Ok(()) };
        file.save();
        Err(format!("{} could not be saved, so nothing was changed.", self.sources.name(&file.path())))
    }

    /// Close these. What cannot be saved stays open, with the reason.
    fn close(self: &Rc<Self>, open: &Open) {
        Effect::batch(|| {
            for document in open.documents() {
                if let Err(reason) = self.panes.close(&document) {
                    self.trouble.set(Some(reason));
                }
            }
        });
        self.catch_keyboard();
    }

    /// Have a document opened anew, now that its file is at `to`, in the place that its tab has.
    fn open_again(self: &Rc<Self>, old: &OpenDocument, to: &Path) {
        let kind = Kind::of(to);
        if let Some(file) = old.file() {
            // In other capitals it is the same file for the system, and only one can have it.
            file.close();
            // What is no text any more is not opened. What was offered in it is found where it is
            // now once the file has its name again.
            if kind == Kind::Lean || kind.is_source() {
                let _ = unsaved::carry(&self.state, file.never_saved.get_untracked(), &file.id(), to);
            }
        }
        let is_there = self.document_at(to).is_some_and(|there| there.number() != old.number());
        let new = match (old, kind) {
            _ if is_there => None,
            (_, Kind::Lean) => Some(self.lean.load_moved(to).map(OpenDocument::Lean)),
            (_, Kind::Pdf) => {
                if let OpenDocument::Reference(paper) = old {
                    paper.reader.save_place();
                    self.desk.views.moved(&paper.path, to);
                }
                Some(Ok(OpenDocument::Reference(self.read_reference(to))))
            }
            (OpenDocument::Source(_), kind) if kind.is_source() => {
                Some(self.sources.load(to, false).map(OpenDocument::Source))
            }
            _ => None,
        };
        let new = match new.transpose() {
            Ok(Some(new)) => new,
            Ok(None) => return self.panes.give_up(old),
            Err(error) => {
                self.trouble.set(Some(error.to_string()));
                return self.panes.give_up(old);
            }
        };
        match (old, &new) {
            (OpenDocument::Source(old), OpenDocument::Source(new)) => new.start_at(old.left()),
            (OpenDocument::Lean(old), OpenDocument::Lean(new)) => new.view.start_at(old.view.left()),
            _ => {}
        }
        self.panes.replace(old, new.clone());
        if let OpenDocument::Lean(lean) = &new
            && !lean.is_foreign()
        {
            self.lean.introduce(lean);
        }
    }

    pub fn ask_to_delete(self: &Rc<Self>, entry: &Entry) {
        if self.is_refused(&entry.path, "delete") {
            return;
        }
        let name = self.sources.name(&entry.path);
        let bin = "to the Recycle Bin. You can restore it from there.";
        let text = if entry.is_folder() {
            let count = project::walk(&entry.path, MANY, || false).len();
            match count {
                0 => format!("The folder goes {bin}"),
                1 => format!("The folder and the item in it go {bin}"),
                count if count >= MANY => format!("The folder and everything in it, over {MANY} items, go {bin}"),
                count => format!("The folder and the {count} items in it go {bin}"),
            }
        } else {
            format!("The file goes {bin}")
        };
        let path = entry.path.clone();
        self.ask(
            Question::new(format!("Delete {name}?"), text, "Cancel").or("Delete", move |shell| shell.delete(&path)),
        );
    }

    /// Delete several, one after the other. It ends with the first that cannot be deleted.
    pub fn ask_to_delete_all(self: &Rc<Self>, entries: &[Entry]) {
        let paths = incoming::outermost(entries.iter().map(|entry| entry.path.clone()).collect());
        if paths.iter().any(|path| self.is_refused(path, "delete")) {
            return;
        }
        let names: Vec<String> = paths.iter().take(6).map(|path| self.sources.name(path)).collect();
        let more = if paths.len() > 6 { format!(" and {} more", paths.len() - 6) } else { String::new() };
        let text = format!(
            "{}{more} go to the Recycle Bin. A folder goes with everything in it. You can restore them from there.",
            names.join(", ")
        );
        let title = format!("Delete {} items?", paths.len());
        self.ask(Question::new(title, text, "Cancel").or("Delete", move |shell| shell.delete_all(paths.clone())));
    }

    fn delete_all(self: &Rc<Self>, mut paths: Vec<PathBuf>) {
        if paths.len() < 2 {
            paths.iter().for_each(|path| self.delete(path));
            return;
        }
        let (gone, root) = (paths.remove(0), self.sources.folder.get_untracked());
        let path = gone.clone();
        let begun = self.remove(&path, move |shell, result| match (result, root) {
            (Ok(()), Some(root)) if shell.is_here(&root) => shell.delete_all(paths),
            (result, Some(root)) => shell.tell_deleted(&root, &gone, result),
            _ => {}
        });
        if let Err(reason) = begun {
            self.trouble.set(Some(reason));
        }
    }

    fn delete(self: &Rc<Self>, path: &Path) {
        let gone = path.to_path_buf();
        let root = self.sources.folder.get_untracked();
        let begun = self.remove(path, move |shell, result| {
            if let Some(root) = root {
                shell.tell_deleted(&root, &gone, result);
            }
        });
        match begun {
            Ok(()) => self.focus(Region::Files),
            Err(reason) => self.trouble.set(Some(reason)),
        }
    }

    /// Put something in the Recycle Bin. `then` hears how that went, unless it says right
    /// away why it cannot be.
    pub fn remove(
        self: &Rc<Self>,
        path: &Path,
        then: impl FnOnce(&Rc<Self>, Result<(), ArrangeError>) + 'static,
    ) -> Result<(), String> {
        let Some(root) = self.sources.folder.get_untracked() else { return Err("No project is open.".into()) };
        if let Some(reason) = self.is_needed(path, "delete") {
            return Err(reason);
        }
        if self.is_deleting.get() {
            return Err("Something else is still being deleted.".into());
        }
        // All of it stays open until the file is gone, with its history.
        let open = self.open_below(path);
        self.settle(open.files())?;
        if let Some(reason) = unsaved_note(&open) {
            return Err(reason);
        }
        let own: Vec<PathBuf> = open.files().map(|file| file.path()).collect();
        let locks = (Project { root: &root }).reserve(&self.state, path, &own).map_err(|error| error.to_string())?;
        open.files().for_each(|file| file.leave());
        [&self.texlab, &self.tinymist].into_iter().for_each(|names| names.hold());
        self.is_deleting.set(true);
        let (shell, home, gone) = (self.clone(), root.clone(), path.to_path_buf());
        let done = self.scope.create_sender(move |result: Result<(), ArrangeError>| {
            shell.is_deleting.set(false);
            [&shell.texlab, &shell.tinymist].into_iter().for_each(|names| names.release());
            shell.deleted(&home, &gone, &open, &result);
            then(&shell, result);
        });
        let path = path.to_path_buf();
        let (state, paper) = (self.state.clone(), self.paper_id());
        std::thread::spawn(move || {
            let timeline = state.tracked();
            // What goes is kept first, as it is now.
            if let Some(timeline) = &timeline {
                let inputs = paper.map(|paper| state.inputs_of(&paper)).unwrap_or_default();
                state.note_gap(timeline.observe(&inputs, || false));
            }
            let alone = timeline.as_ref().map(|timeline| timeline.arrange());
            let result = Project { root: &root }.recycle(&path);
            if let Some(timeline) = timeline.as_ref().filter(|_| path.symlink_metadata().is_err()) {
                state.note_gap(timeline.removed(&path));
            }
            drop(alone);
            drop(locks);
            done(result);
        });
        Ok(())
    }

    fn is_here(&self, root: &Path) -> bool {
        self.sources.folder.with_untracked(|folder| folder.as_deref() == Some(root))
    }

    /// See to what was open below something that is gone, or is not.
    fn deleted(self: &Rc<Self>, root: &Path, path: &Path, open: &Open, result: &Result<(), ArrangeError>) {
        let is_here = self.is_here(root);
        let is_gone = matches!(result, Ok(()) | Err(ArrangeError::Lost(_)));
        if is_here && is_gone {
            // Some of it may have been closed meanwhile. What was typed meanwhile is nowhere else, so it stays open.
            let mut open = self.open_below(path);
            open.files().for_each(|file| file.stay());
            // The paper may be built from one of them by now, and cannot go on without it. So that stays open too, as
            // a file that is gone.
            if let Some(session) = self.session.get_untracked() {
                open.sources.retain(|one| !Rc::ptr_eq(one, &session.source));
                session.source.file.look_at_disk();
            }
            self.close(&open);
        } else {
            open.files().for_each(|file| file.stay());
        }
        if is_gone {
            self.assistant.gone(root, path);
        }
        if !is_here {
            return;
        }
        // A folder can be left in part.
        self.tree.changed(&[path.parent().unwrap_or(root)]);
        if result.is_ok() {
            self.look_at_pages();
            self.record();
        }
    }

    fn tell_deleted(self: &Rc<Self>, root: &Path, path: &Path, result: Result<(), ArrangeError>) {
        let name = project::relative(root, path);
        let Err(error) = result else {
            if self.is_here(root) {
                self.tree.cursor.set(path.parent().filter(|parent| *parent != root).map(Path::to_path_buf));
                self.say(format!("{name} is in the Recycle Bin."));
            }
            return;
        };
        if !matches!(error, ArrangeError::NoBin(_) | ArrangeError::Stopped(_)) {
            return self.trouble.set(Some(error.to_string()));
        }
        let path = path.to_path_buf();
        let question = Question::new(format!("{name} was not deleted"), error.to_string(), "Leave it");
        self.ask(question.or("Reveal in File Explorer", move |_| _ = os::reveal(&path)));
    }
}
