//! A paper by someone else, opened for reading.
//!
//! Only this one file is read, and nothing is written to it or beside it.

use std::cell::Cell;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use exposition_workspace::files::ContentHash;
use floem::ViewId;
use floem::prelude::*;

use super::{Desk, Document, Keep, Reader, controls, view};
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, icon, spacer, text};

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
    /// It could be seen, but enough others draw their pages.
    pub waits: RwSignal<bool>,
    /// What is pressed then to see it.
    show_here: Cell<Option<ViewId>>,
    /// Why there is nothing to read.
    trouble: RwSignal<Option<String>>,
    /// Of the file as it was read.
    stamp: Cell<Option<Stamp>>,
    /// Counts the times it was read. A late one is dropped.
    loads: Cell<u64>,
    /// It is being read just now.
    is_reading: Cell<bool>,
}

impl Reference {
    pub fn open(scope: Scope, desk: Desk, path: &Path, keep: Keep) -> Rc<Self> {
        let reference = Self::unread(scope, desk, path, keep);
        reference.load();
        reference
    }

    /// One whose file is not read before its pages can be seen.
    pub fn unread(scope: Scope, desk: Desk, path: &Path, keep: Keep) -> Rc<Self> {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        let reference = Rc::new(Self {
            number: xvc_core::next_id(),
            path: path.to_path_buf(),
            name,
            reader: Reader::new(scope, desk, path.to_path_buf()),
            waits: scope.create_rw_signal(false),
            show_here: Cell::new(None),
            trouble: scope.create_rw_signal(None),
            stamp: Cell::new(None),
            loads: Cell::new(0),
            is_reading: Cell::new(false),
        });
        reference.reader.keep_marks(keep);
        reference
    }

    /// Its pages can be seen, so read the file unless that was begun before.
    pub fn come_into_view(self: &Rc<Self>) {
        if self.loads.get() == 0 {
            self.load();
        }
    }

    /// Call `gone` if there is no such file any more. That is found out on a thread, since a drive that is not there
    /// can take long to say so.
    pub fn when_gone(&self, gone: impl FnOnce() + 'static) {
        let path = self.path.clone();
        let tell = self.reader.scope.create_sender(move |is_gone| {
            if is_gone {
                gone();
            }
        });
        std::thread::spawn(move || {
            tell(match std::fs::metadata(path) {
                Ok(data) => !data.is_file(),
                Err(error) => error.kind() == ErrorKind::NotFound,
            });
        });
    }

    /// Give the keyboard to the pages, or to what brings them.
    pub fn focus(&self) {
        match self.show_here.get().filter(|_| self.waits.get_untracked()) {
            Some(show_here) => show_here.request_focus(),
            None => self.reader.focus(),
        }
    }

    /// Let go of the file, and of what is still being read.
    pub fn close(&self) {
        self.loads.set(self.loads.get() + 1);
        self.reader.close();
    }

    /// Look whether the file seems to be another one than was read, and read it then. The window does not wait for that
    /// either.
    pub fn look(self: &Rc<Self>) {
        let (load, known, path) = (self.loads.get(), self.stamp.get(), self.path.clone());
        if load == 0 || self.is_reading.get() {
            return;
        }
        let this = self.clone();
        let tell = self.reader.scope.create_sender(move |is_another| {
            if is_another && this.loads.get() == load {
                this.load();
            }
        });
        std::thread::spawn(move || tell(stamp(&path) != known && path.is_file()));
    }

    /// Read the file. All of it is read each time: a file can be replaced by one of the
    /// same size and time, and marks belong to its bytes. If these are still what is
    /// shown, or cannot be read because they are just being written, nothing changes.
    pub fn load(self: &Rc<Self>) {
        self.trouble.set(None);
        let (this, path) = (self.clone(), self.path.clone());
        let load = self.loads.get() + 1;
        self.loads.set(load);
        self.is_reading.set(true);
        let known = self.reader.shown.with_untracked(|shown| Some(shown.as_ref()?.document.fingerprint.clone()));
        let read = self.reader.scope.create_sender(move |(now, result): (_, Result<Option<Arc<Document>>, String>)| {
            if this.loads.get() != load {
                return;
            }
            this.is_reading.set(false);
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

/// The pages with their controls. `show` is what somebody wants who asks for them while they wait.
pub fn reference_view<S: Fn() + 'static>(reference: &Rc<Reference>, show: S) -> impl IntoView + use<S> {
    let (shown, trouble, waits) = (reference.reader.shown, reference.trouble, reference.waits);
    let name = reference.name.clone();
    let message = text(move || match trouble.get() {
        Some(reason) => format!("{name} cannot be read. {reason}"),
        None => format!("Opening {name}…"),
    });
    let again = reference.clone();
    let again = button(Some(icon::REFRESH), || "Try again".into(), Emphasis::Plain, || true, move || again.load());
    let empty = Stack::vertical()
        .children((
            Stack::new()
                .children(message.style(|s| s.color(theme::muted()).wrapped().max_width(420.0).line_height(1.5)))
                .style(|s| s.max_width_full()),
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
    let pages = Stack::new()
        .children((view(&reference.reader), empty))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0).min_height(0.0));
    let pages = Stack::vertical()
        .children((toolbar(&reference.reader), pages))
        .style(move |s| s.size_full().min_width(0.0).min_height(0.0).apply_if(waits.get(), |s| s.hide()));
    let show_here = button(None, || "Show here".into(), Emphasis::Plain, || true, show).into_view();
    reference.show_here.set(Some(show_here.id()));
    let name = Label::new(reference.name.clone()).style(|s| s.semibold().max_width_full().text_ellipsis());
    let instead = Stack::vertical().children((name, show_here)).style(move |s| {
        let s = s.size_full().gap(14.0).padding(24.0).items_center().justify_center();
        s.apply_if(!waits.get(), |s| s.hide())
    });
    Stack::new().children((pages, instead)).style(|s| {
        // Below the tabs, inside of the line around the pane.
        s.size_full()
            .min_width(0.0)
            .min_height(0.0)
            .background(theme::sunken())
            .border_bottom_left_radius(11.0)
            .border_bottom_right_radius(11.0)
    })
}

/// The controls above the pages, as the paper that is written has them. The name is in the tab.
fn toolbar(reader: &Rc<Reader>) -> impl IntoView + use<> {
    let (width, keys) = (RwSignal::new(600.0), reader.clone());
    Stack::horizontal()
        // They count on a name beside them, which leaves that much more here.
        .children((spacer(), controls(reader, move || width.get() + 110.0)))
        .on_event_cont(listener::LayoutChanged, move |_, e| width.set(e.new_box.width()))
        .on_event(listener::KeyDown, move |cx, e| keys.on_key(cx, &e.event))
        .style(|s| {
            s.width_full()
                .height(theme::PANE_HEADER)
                .flex_shrink(0.0)
                .padding_horiz(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(theme::border_subtle())
        })
}
