//! Taking back what Lemma has changed, and making it again.
//!
//! What the researcher did later is never lost for it. A part that they have changed
//! since stays as it is, and it is said how much that was.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use exposition_workspace::changes::{ChangeSet, ChangeState};
use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::lemma::receipts::{EditedFile, Effect as Made, Receipt};
use floem::prelude::*;

use super::service::take_away;
use super::thread::{Asked, Change};
use super::{Assistant, shown};
use crate::file::OpenFile;
use crate::shell::Shell;

/// Whether a file that was made, moved or deleted is as it was before.
pub fn is_undone(receipt: &Receipt) -> bool {
    match &receipt.effect {
        Some(Made::Create { path, .. }) => !path.exists(),
        Some(Made::Move { from, to }) => from.exists() && !to.exists(),
        Some(Made::Delete { path, .. }) => path.exists(),
        _ => false,
    }
}

impl Change {
    /// Whether any of it still stands.
    pub fn stands(&self) -> bool {
        match self.set.get() {
            Some(set) => set.with(|set| set.count(ChangeState::Applied) > 0),
            None => !self.is_undone.get(),
        }
    }

    /// Whether any of it was taken back and could be made again.
    pub fn can_redo(&self) -> bool {
        match self.set.get() {
            Some(set) => set.with(|set| set.count(ChangeState::Undone) > 0),
            None => self.is_undone.get(),
        }
    }
}

impl Assistant {
    /// Show what was changed for a question, from its receipts.
    pub(super) fn look_at_changes(self: &Rc<Self>, asked: &Rc<Asked>) {
        let engine = Self::namespace(asked.provider);
        let receipts = self.state.receipts_of(&engine, &asked.run()).unwrap_or_default();
        use exposition_workspace::lemma::receipts::Standing;
        for receipt in receipts.into_iter().filter(|one| one.standing == Standing::Completed && one.effect.is_some()) {
            let (set, is_followed) = self.follow_edit(&receipt, asked);
            self.show_change(asked, receipt, set, is_followed);
        }
    }

    /// The changes of an edit in its text, and whether they are followed there, which
    /// takes that it is open. Otherwise they are as the file on the disk has them.
    fn follow_edit(&self, receipt: &Receipt, asked: &Asked) -> (Option<RwSignal<ChangeSet>>, bool) {
        let known = asked.changes.with_untracked(|all| {
            all.iter().any(|one| {
                one.receipt.with_untracked(|one| one.operation == receipt.operation) && one.is_followed.get()
            })
        });
        let Some(text) = receipt.effect.as_ref().and_then(|one| one.text()).filter(|_| !known) else {
            return (None, false);
        };
        if let Some(file) = self.shell().and_then(|shell| shell.open_file(&text.path)) {
            return (Some(follow(&file, text)), true);
        }
        let now = files::load(&text.path).map(|file| file.text).unwrap_or_default();
        (Some(self.scope.create_rw_signal(ChangeSet::restore(text.changes.clone(), &now))), false)
    }

    /// The edits of every question that is shown are followed in a file that was just
    /// opened.
    pub fn follow_in(self: &Rc<Self>, file: &OpenFile) {
        let path = file.path();
        for thread in self.threads.get_untracked() {
            for asked in thread.asked.get_untracked() {
                for change in asked.changes.get_untracked() {
                    let text = change.receipt.with_untracked(|one| one.effect.as_ref()?.text().cloned());
                    if let Some(text) = text.filter(|text| crate::reader::is_same(&text.path, &path)) {
                        change.set.set(Some(follow(file, &text)));
                        change.is_followed.set(true);
                    }
                }
            }
        }
    }

    /// Take back everything that a question has changed, the last change first.
    pub fn undo_all(self: &Rc<Self>, asked: &Rc<Asked>) {
        let changes: Vec<_> = asked.changes.get_untracked().into_iter().rev().collect();
        self.turn_all(asked, changes, true);
    }

    /// Make all of it again, in the order that it was made in.
    pub fn redo_all(self: &Rc<Self>, asked: &Rc<Asked>) {
        let changes = asked.changes.get_untracked();
        self.turn_all(asked, changes, false);
    }

    fn turn_all(self: &Rc<Self>, asked: &Rc<Asked>, changes: Vec<Rc<Change>>, is_undo: bool) {
        asked.trouble.set(None);
        self.turn_each(asked.clone(), changes.into_iter(), is_undo);
    }

    /// One after the other, as a file is taken away only while no other one is.
    fn turn_each(self: &Rc<Self>, asked: Rc<Asked>, mut changes: std::vec::IntoIter<Rc<Change>>, is_undo: bool) {
        let Some(change) = changes.next() else { return };
        let one = asked.clone();
        self.turn_then(&asked, &change, is_undo, move |assistant| assistant.turn_each(one, changes, is_undo));
    }

    /// Take one change back, or make it again.
    pub fn turn(self: &Rc<Self>, asked: &Rc<Asked>, change: &Rc<Change>, is_undo: bool) {
        self.turn_then(asked, change, is_undo, |_| {});
    }

    /// The same, and go on when that has ended, however it went.
    fn turn_then(
        self: &Rc<Self>,
        asked: &Rc<Asked>,
        change: &Rc<Change>,
        is_undo: bool,
        then: impl FnOnce(&Rc<Self>) + 'static,
    ) {
        if let Some(path) = self.turn_now(asked, change, is_undo) {
            return self.take_file_away(asked, change, &path, then);
        }
        then(self);
    }

    /// Do what can be done at once. What comes back is a file that has to go.
    fn turn_now(self: &Rc<Self>, asked: &Rc<Asked>, change: &Rc<Change>, is_undo: bool) -> Option<PathBuf> {
        let shell = self.shell()?;
        let is_due = Effect::untrack(|| if is_undo { change.stands() } else { change.can_redo() });
        let receipt = change.receipt.get_untracked();
        let effect = receipt.effect.clone().filter(|_| is_due)?;
        let project = asked.turn.borrow().as_ref().and_then(|turn| turn.project.clone());
        let Some(project) = self.project.get_untracked().filter(|open| Some(&open.name) == project.as_ref()) else {
            asked.trouble.set(Some("Open the project that this was changed in first.".into()));
            return None;
        };
        // Only what nobody has changed since goes.
        let is_as_left = |path: &Path, hash: ContentHash| {
            shell.open_file(path).is_none_or(|file| file.settle()) && is_same_file(path, hash) == Some(true)
        };
        let root = project.root.clone();
        let result = match &effect {
            Made::Edit(text) => self.turn_text(&shell, change, text, is_undo),
            Made::Figure { picture, hash, text } if is_undo => {
                // First the text that shows it, then the picture.
                self.turn_text(&shell, change, text, true).and_then(|()| match Effect::untrack(|| change.stands()) {
                    true => Err("The text that shows the picture was changed since, so the picture stays.".into()),
                    false => take_away(&root, picture, *hash),
                })
            }
            Made::Figure { picture, text, .. } => match picture.exists() {
                true => self.turn_text(&shell, change, text, false),
                false => Err("The picture is in the Recycle Bin. Restore it from there, then try again.".into()),
            },
            Made::Create { path, hash } if is_undo => match is_as_left(path, *hash) {
                true => return Some(path.clone()),
                false => Err(format!("{} was changed since, so it stays.", shown(&root, path))),
            },
            Made::Create { path, .. } => {
                Err(format!("{} is in the Recycle Bin. You can restore it from there.", shown(&root, path)))
            }
            Made::Move { from, to } => {
                let (from, to) = if is_undo { (to, from) } else { (from, to) };
                let folder = to.parent().unwrap_or(&root).to_path_buf();
                let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
                shell.relocate_for(from, &folder, &name).map(|_| change.is_undone.set(is_undo))
            }
            Made::Delete { path, kept, .. } if is_undo => {
                self.bring_back(&shell, &project.name, &receipt, path, kept).map(|()| change.is_undone.set(true))
            }
            Made::Delete { path, hash, .. } => match is_as_left(path, *hash) {
                true => return Some(path.clone()),
                false => Err(format!("{} was changed since, so it stays.", shown(&root, path))),
            },
        };
        if let Err(reason) = result {
            asked.trouble.set(Some(reason));
        }
        None
    }

    fn turn_text(&self, shell: &Rc<Shell>, change: &Change, text: &EditedFile, is_undo: bool) -> Result<(), String> {
        let source = shell.sources.open_own(&text.path)?;
        let set = match change.set.get_untracked().filter(|_| change.is_followed.get()) {
            Some(set) => set,
            None => {
                let set = follow(&source.file, text);
                change.set.set(Some(set));
                change.is_followed.set(true);
                set
            }
        };
        let count = if is_undo { source.file.undo_remaining(set) } else { source.file.redo_undone(set) };
        source.file.save();
        let touched = set.with_untracked(|set| set.count(ChangeState::Edited));
        match (count, touched) {
            (_, 0) => Ok(()),
            (0, _) => Err("You have changed this text since, so it stays as it is.".into()),
            (_, 1) => Err("One place stays as it is, because you have changed it since.".into()),
            (_, touched) => Err(format!("{touched} places stay as they are, because you have changed them since.")),
        }
    }

    fn take_file_away(
        self: &Rc<Self>,
        asked: &Rc<Asked>,
        change: &Rc<Change>,
        path: &Path,
        then: impl FnOnce(&Rc<Self>) + 'static,
    ) {
        let Some(shell) = self.shell() else { return };
        let is_deletion = change.receipt.with_untracked(|one| matches!(one.effect, Some(Made::Delete { .. })));
        let (one, change) = (asked.clone(), change.clone());
        let then = Rc::new(Cell::new(Some(then)));
        let (this, later) = (Rc::downgrade(self), then.clone());
        let begun = shell.remove(path, move |_, result| {
            match result {
                Ok(()) => change.is_undone.set(!is_deletion),
                Err(error) => one.trouble.set(Some(error.to_string())),
            }
            if let (Some(assistant), Some(then)) = (this.upgrade(), later.take()) {
                then(&assistant);
            }
        });
        if let Err(reason) = begun {
            asked.trouble.set(Some(reason));
            if let Some(then) = then.take() {
                then(self);
            }
        }
    }

    /// Put a file back that was deleted, where there is none by now.
    fn bring_back(
        &self,
        shell: &Rc<Shell>,
        project: &str,
        receipt: &Receipt,
        path: &Path,
        kept: &Path,
    ) -> Result<(), String> {
        let bytes = std::fs::read(kept).map_err(|error| format!("The copy of it cannot be read. {error}"))?;
        let root = self.project.get_untracked().map(|one| one.root).unwrap_or_default();
        self.put(&root, path, &bytes)?;
        if let Some(document) = &receipt.document {
            let _ = self.state.document_back(project, document);
        }
        shell.tree.changed(&[path.parent().unwrap_or(&root)]);
        shell.look_at_pages();
        Ok(())
    }
}

fn follow(file: &OpenFile, text: &EditedFile) -> RwSignal<ChangeSet> {
    let set = file.scope.create_rw_signal(ChangeSet::restore(text.changes.clone(), &file.text()));
    file.follow(set);
    set
}

/// Whether a file has this content. `None` if that cannot be told.
fn is_same_file(path: &Path, hash: ContentHash) -> Option<bool> {
    std::fs::read(path).ok().map(|bytes| ContentHash::of(&bytes) == hash)
}
