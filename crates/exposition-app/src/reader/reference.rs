//! A paper by someone else, opened for reading.
//!
//! Only this one file is read, and nothing is written to it or beside it.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use exposition_workspace::files::ContentHash;
use floem::prelude::*;

use super::{Desk, Document, Keep, Reader, view};
use crate::file::next_number;
use crate::theme;
use crate::widgets::{Emphasis, button, icon, text};

/// The size of a file and when it was last changed.
type Stamp = (u64, SystemTime);

fn stamp(path: &Path) -> Option<Stamp> {
    let file = std::fs::metadata(path).ok()?;
    Some((file.len(), file.modified().ok()?))
}

pub struct Reference {
    /// Names it as long as it is open. Opened again it has another one.
    pub number: u64,
    pub path: PathBuf,
    pub name: String,
    pub reader: Rc<Reader>,
    /// Why there is nothing to read.
    trouble: RwSignal<Option<String>>,
    /// Of the file as it was read.
    stamp: Cell<Option<Stamp>>,
    /// Counts the times it was read. A late one is dropped.
    loads: Cell<u64>,
}

impl Reference {
    pub fn open(scope: Scope, desk: Desk, path: &Path, keep: Keep) -> Rc<Self> {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        let reference = Rc::new(Self {
            number: next_number(),
            path: path.to_path_buf(),
            name,
            reader: Reader::new(scope, desk, path.to_path_buf()),
            trouble: scope.create_rw_signal(None),
            stamp: Cell::new(None),
            loads: Cell::new(0),
        });
        reference.reader.keep_marks(keep);
        reference.load();
        reference
    }

    /// Let go of the file, and of what is still being read.
    pub fn close(&self) {
        self.loads.set(self.loads.get() + 1);
        self.reader.close();
    }

    /// Look whether the file seems to be another one than was read, and read it then.
    pub fn look(self: &Rc<Self>) {
        if self.stamp.get() != stamp(&self.path) && self.path.is_file() {
            self.load();
        }
    }

    /// Read the file. All of it is read each time: a file can be replaced by one of the
    /// same size and time, and marks belong to its bytes. If these are still what is
    /// shown, or cannot be read because they are just being written, nothing changes.
    pub fn load(self: &Rc<Self>) {
        self.trouble.set(None);
        let (this, path) = (self.clone(), self.path.clone());
        let load = self.loads.get() + 1;
        self.loads.set(load);
        let known = self.reader.shown.with_untracked(|shown| Some(shown.as_ref()?.document.fingerprint.clone()));
        let read = self.reader.scope.create_sender(move |(now, result): (_, Result<Option<Arc<Document>>, String>)| {
            if this.loads.get() != load {
                return;
            }
            match result {
                Ok(document) => {
                    this.stamp.set(now);
                    if let Some(document) = document {
                        this.reader.bring(document);
                    }
                }
                Err(reason) => this.trouble.set(Some(reason)),
            }
        });
        std::thread::spawn(move || {
            let now = stamp(&path);
            let bytes = std::fs::read(path).map_err(|error| format!("{error}."));
            let opened = bytes.and_then(|bytes| {
                let is_same = known.is_some_and(|known| known == ContentHash::of(&bytes).to_string());
                if is_same { Ok(None) } else { Document::open(bytes).map(|document| Some(Arc::new(document))) }
            });
            read((now, opened));
        });
    }
}

pub fn reference_view(reference: &Rc<Reference>) -> impl IntoView + use<> {
    let (shown, trouble) = (reference.reader.shown, reference.trouble);
    let name = reference.name.clone();
    let message = text(move || match trouble.get() {
        Some(reason) => format!("{name} cannot be read. {reason}"),
        None => format!("Opening {name}…"),
    });
    let again = reference.clone();
    let again = button(Some(icon::REFRESH), || "Try again".into(), Emphasis::Plain, || true, move || again.load());
    let empty = Stack::vertical()
        .children((
            message.style(|s| s.color(theme::muted()).max_width(420.0).line_height(1.5).text_wrap()),
            Stack::new().children(again).style(move |s| s.apply_if(trouble.with(Option::is_none), |s| s.hide())),
        ))
        .style(move |s| {
            s.absolute()
                .size_full()
                .gap(14.0)
                .items_center()
                .justify_center()
                .padding(24.0)
                .apply_if(shown.with(Option::is_some), |s| s.hide())
        });
    Stack::new()
        .children((view(&reference.reader), empty))
        .style(|s| s.size_full().min_width(0.0).min_height(0.0).background(theme::sunken()).border_radius(12.0))
}
