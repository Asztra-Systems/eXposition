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

use crate::file::{LAST_WRITE, OpenError, OpenFile, Report, Saving};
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
    /// The project folder. Nothing outside it is opened from its pages.
    pub folder: RwSignal<Option<PathBuf>>,
    /// In the order of their tabs, the main document first.
    pub list: RwSignal<Vec<Rc<SourceView>>>,
    on_saving: RefCell<Option<OnSaving>>,
    on_written: RefCell<Option<OnWritten>>,
    on_edited: RefCell<Vec<OnEdited>>,
    on_report: RefCell<Option<OnReport>>,
}

impl Sources {
    pub fn new(state: Arc<State>, scope: Scope) -> Rc<Self> {
        Rc::new(Self {
            state,
            folder: scope.create_rw_signal(None),
            list: scope.create_rw_signal(Vec::new()),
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

    /// Open a file that is not in the list yet. The main document may be waited
    /// for, since Lemma can be about to finish a write.
    pub fn load(&self, path: &Path, is_main: bool) -> Result<Rc<SourceView>, OpenError> {
        if std::fs::metadata(path).is_ok_and(|data| data.len() > LARGEST) {
            return Err(OpenError::TooLarge(self.name(path)));
        }
        let patience = if is_main { LAST_WRITE } else { Duration::ZERO };
        let file = OpenFile::open(self.state.clone(), path, patience)?;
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
        let source = SourceView::new(file, Kind::of(path));
        let (this, edited) = (Rc::downgrade(&source), self.on_edited.borrow().clone());
        source.file.on_edit(move |splices, after| {
            let Some(source) = this.upgrade() else { return };
            source.writing.note_edit(splices);
            for edited in &edited {
                edited(&source.file.path(), splices, after, source.file.log().revision());
            }
        });
        Ok(source)
    }

    pub fn add(&self, source: &Rc<SourceView>) {
        self.list.update(|list| list.push(source.clone()));
    }

    /// Open a file that pages were made from, if it is what they were made from.
    /// Otherwise the reason why not.
    pub fn open_unchanged(&self, path: &Path, hash: ContentHash) -> Result<Rc<SourceView>, String> {
        self.check_place(path)?;
        let source = self.load(path, false).map_err(|error| error.to_string())?;
        if source.file.hash() != hash {
            let_go(&source);
            return Err(CHANGED.into());
        }
        self.add(&source);
        Ok(source)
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

    /// Close a file, all of which is saved, and take it from the list.
    pub fn close(&self, source: &Rc<SourceView>) {
        let_go(source);
        self.list.update(|list| list.retain(|one| !Rc::ptr_eq(one, source)));
    }

    /// Close everything but `kept`, which goes on in what is opened next.
    pub fn close_all_but(&self, kept: Option<&Rc<SourceView>>) {
        let list = self.list.try_update(std::mem::take).unwrap_or_default();
        list.iter().filter(|one| kept.is_none_or(|kept| !Rc::ptr_eq(kept, one))).for_each(let_go);
    }
}

/// Close a file, and free what it owned once nothing moves in its views any
/// more.
fn let_go(source: &Rc<SourceView>) {
    source.file.close();
    let scope = source.file.scope;
    Timer::after(PARTING, move || scope.dispose());
}
