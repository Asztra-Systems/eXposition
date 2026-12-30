//! The sources that are open in a project: the main document of its paper, the
//! other files the paper is made of, and notes.
//!
//! There is one document for each file, however it was reached, so the tree, a
//! tab and a passage on the page all lead to the same text, caret and history.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::arrange::Project;
use exposition_workspace::changes::Splice;
use exposition_workspace::files::ContentHash;
use exposition_workspace::project::{self, Kind};
use exposition_workspace::state::State;
use exposition_workspace::tex::Source;
use floem::prelude::*;
use floem::reactive::ReadSignal;

use crate::file::{LAST_WRITE, OpenError, OpenFile, Report, Saving};
use crate::panes::{OpenDocument, Panes};
use crate::reader::is_same;
use crate::source::SourceView;

/// What reached the disk: the file, its revision, its text and what that is on
/// disk.
type OnWritten = Rc<dyn Fn(&Rc<OpenFile>, u64, Arc<str>, ContentHash)>;
/// A file that is about to be written, or could not be.
type OnSaving = Rc<dyn Fn(&Path, Saving)>;
/// An edit of a file: what changed, the text after it, and its revision.
type OnEdited = Rc<dyn Fn(&Path, &[Splice], &str, u64)>;
/// What the window has to hear of a file. Returns whether that was seen to.
pub type OnReport = Rc<dyn Fn(&Rc<OpenFile>, Report) -> bool>;

/// No source that a person writes is as large as this.
const LARGEST: u64 = 16 << 20;
/// Something may still move in the views of a closed file.
pub const PARTING: Duration = Duration::from_secs(5);

pub const CHANGED: &str = "This passage changed after these pages were built. Try again once they are up to date.";

pub struct Sources {
    state: Arc<State>,
    /// The folder of the project. Without one there may still be a PDF. Nothing outside it is opened from its pages.
    pub folder: RwSignal<Option<PathBuf>>,
    /// In the order of their tabs, the main document first.
    pub list: ReadSignal<Vec<Rc<SourceView>>>,
    panes: Panes,
    on_saving: RefCell<Option<OnSaving>>,
    on_written: RefCell<Option<OnWritten>>,
    on_edited: RefCell<Vec<OnEdited>>,
    on_report: RefCell<Option<OnReport>>,
}

impl Sources {
    pub fn new(state: Arc<State>, scope: Scope, panes: Panes) -> Rc<Self> {
        Rc::new(Self {
            state,
            folder: scope.create_rw_signal(None),
            list: panes.sources(),
            panes,
            on_saving: RefCell::default(),
            on_written: RefCell::default(),
            on_edited: RefCell::default(),
            on_report: RefCell::default(),
        })
    }

    /// Call `edited` too with each edit of a file that is opened from then on.
    pub fn on_edited(&self, edited: impl Fn(&Path, &[Splice], &str, u64) + 'static) {
        self.on_edited.borrow_mut().push(Rc::new(edited));
    }

    pub fn on_saving(&self, saving: impl Fn(&Path, Saving) + 'static) {
        self.on_saving.replace(Some(Rc::new(saving)));
    }

    pub fn on_written(&self, written: impl Fn(&Rc<OpenFile>, u64, Arc<str>, ContentHash) + 'static) {
        self.on_written.replace(Some(Rc::new(written)));
    }

    pub fn on_report(&self, reported: OnReport) {
        self.on_report.replace(Some(reported));
    }

    /// A path as it is shown here.
    pub fn name(&self, path: &Path) -> String {
        self.folder.with_untracked(|folder| match folder {
            Some(folder) => project::relative(folder, path),
            None => path.display().to_string(),
        })
    }

    pub fn find(&self, path: &Path) -> Option<Rc<SourceView>> {
        self.list.with_untracked(|list| list.iter().find(|source| is_same(&source.file.path(), path)).cloned())
    }

    /// The text of a file as it is on the screen, if it is open.
    pub fn text_of(&self, path: &Path) -> Option<String> {
        self.find(path).map(|source| source.file.text())
    }

    /// Every open file as it is on the screen.
    pub fn on_screen(&self) -> Vec<Source> {
        self.list.with_untracked(|list| list.iter().map(|source| source.file.on_screen()).collect())
    }

    /// The source of a file, opened if it was not.
    pub fn open(&self, path: &Path) -> Result<Rc<SourceView>, OpenError> {
        if let Some(source) = self.find(path) {
            return Ok(source);
        }
        let source = self.load(path, false)?;
        self.panes.open(OpenDocument::Source(source.clone()));
        Ok(source)
    }

    /// The same for a file that something else led to. It is opened only if it is one of this project.
    pub fn open_own(&self, path: &Path) -> Result<Rc<SourceView>, String> {
        if self.find(path).is_none() {
            self.check_place(path)?;
        }
        self.open(path).map_err(|error| error.to_string())
    }

    /// The same for a file that pages were made from. It is opened only if it is what they were made from.
    pub fn open_unchanged(&self, path: &Path, hash: ContentHash) -> Result<Rc<SourceView>, String> {
        if let Some(source) = self.find(path) {
            return Ok(source);
        }
        self.check_place(path)?;
        let source = self.load(path, false).map_err(|error| error.to_string())?;
        if source.file.hash() != hash {
            source.file.let_go();
            return Err(CHANGED.into());
        }
        self.panes.open(OpenDocument::Source(source.clone()));
        Ok(source)
    }

    /// Read a file that is not open yet. The main document may be waited for,
    /// since Lemma can be about to finish a write.
    pub fn load(&self, path: &Path, is_main: bool) -> Result<Rc<SourceView>, OpenError> {
        self.check_size(path)?;
        let patience = if is_main { LAST_WRITE } else { Duration::ZERO };
        Ok(self.host(OpenFile::open(self.state.clone(), path, patience)?))
    }

    /// Read a file again for a source that takes the place of this one, with its caret where it was.
    pub fn read_anew(&self, old: &SourceView) -> Result<Rc<SourceView>, OpenError> {
        self.check_size(&old.file.path())?;
        let new = self.host(old.file.read_anew()?);
        new.start_at(old.left().in_other(&old.file.text(), &new.file.text()));
        Ok(new)
    }

    fn check_size(&self, path: &Path) -> Result<(), OpenError> {
        match std::fs::metadata(path) {
            Ok(data) if data.len() > LARGEST => Err(OpenError::TooLarge(self.name(path))),
            _ => Ok(()),
        }
    }

    /// Give a file its editor, and have those hear of it who want to.
    fn host(&self, file: Rc<OpenFile>) -> Rc<SourceView> {
        let kind = Kind::of(&file.path());
        let (this, saving) = (Rc::downgrade(&file), self.on_saving.borrow().clone());
        file.on_saving(move |step| {
            if let (Some(file), Some(saving)) = (this.upgrade(), &saving) {
                saving(&file.path(), step);
            }
        });
        let (this, written) = (Rc::downgrade(&file), self.on_written.borrow().clone());
        file.on_written(move |revision, text, hash| {
            if let (Some(file), Some(written)) = (this.upgrade(), &written) {
                written(&file, revision, text, hash);
            }
        });
        if let Some(reported) = self.on_report.borrow().clone() {
            file.on_report(move |file, report| reported(file, report));
        }
        let source = SourceView::new(file, kind);
        let (this, edited) = (Rc::downgrade(&source), self.on_edited.borrow().clone());
        source.file.on_edit(move |splices, after| {
            let Some(source) = this.upgrade() else { return };
            source.writing.note_edit(splices);
            for edited in &edited {
                edited(&source.file.path(), splices, after, source.file.log().revision());
            }
        });
        source
    }

    /// Whether a file that LaTeX named may be opened from here.
    pub fn check_place(&self, path: &Path) -> Result<(), String> {
        let folder = self.folder.get_untracked();
        let is_inside = folder.as_ref().is_some_and(|folder| project::is_within(folder, path));
        match folder.filter(|_| is_inside) {
            Some(folder) => Project { root: &folder }.check_plain(path).map_err(|error| error.to_string()),
            None => Err(format!("This text comes from {}, which is outside this project.", path.display())),
        }
    }

    /// Close everything but `kept`, which goes on in what is opened next.
    pub fn close_all_but(&self, kept: Option<&Rc<SourceView>>) {
        let all = self.list.get_untracked().into_iter();
        for source in all.filter(|one| kept.is_none_or(|kept| !Rc::ptr_eq(kept, one))) {
            self.panes.give_up(&OpenDocument::Source(source));
        }
    }
}
