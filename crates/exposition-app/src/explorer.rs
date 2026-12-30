//! The files of the project folder, as a tree that is used with the mouse or
//! with the keyboard.
//!
//! What a folder holds is read when it is opened, and again when the window gets
//! the keyboard, on a thread of its own. Only the rows in view have views.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use exposition_workspace::project::{self, Entry, Kind};
use floem::context::EventCx;
use floem::event::EventPropagation;
use floem::kurbo::Point;
use floem::prelude::*;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use floem::ui_events::pointer::PointerButton;
use floem::views::editor::command::CommandExecuted;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::selection::Selection;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{SimpleStyling, WrapMethod};
use floem::views::scroll::{ScrollClass, ScrollCustomStyle};
use floem::{AnyView, FileDialog, FileSpec, ViewId};

use crate::menu::Menu;
use crate::palette::Purpose;
use crate::shell::{Region, Shell};
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Rows, file_icon, icon, icon_button, icon_of, keep_caret, maybe, quiet_scroll, spacer, text, with_live_tip,
};

const ROW: f64 = 28.0;

/// A name that is being typed in the tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Naming {
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Row {
    entry: Entry,
    depth: usize,
    /// Its name is being typed.
    naming: Option<Naming>,
}

type Listed = HashMap<PathBuf, Rc<Vec<Entry>>>;

pub struct Tree {
    folder: RwSignal<Option<PathBuf>>,
    /// The folders that are open.
    pub open: RwSignal<BTreeSet<PathBuf>>,
    listed: RwSignal<Listed>,
    rows: Memo<Rc<Vec<Row>>>,
    /// The row that the keys act on.
    pub cursor: RwSignal<Option<PathBuf>>,
    pub naming: RwSignal<Option<Naming>>,
    /// Why a folder could not be read.
    trouble: RwSignal<Option<String>>,
    /// Counts the times the folders were read. A late one is dropped.
    reading: Cell<u64>,
    has_keyboard: RwSignal<bool>,
}

/// The entries of `folder` with those of the open folders below them.
fn rows(
    folder: &Path,
    listed: &Listed,
    open: &BTreeSet<PathBuf>,
    naming: Option<&Naming>,
    depth: usize,
    into: &mut Vec<Row>,
) {
    let kind = match naming {
        Some(Naming::NewFile(place)) if place == folder => Some(Kind::Tex),
        Some(Naming::NewFolder(place)) if place == folder => Some(Kind::Folder),
        _ => None,
    };
    if let Some(kind) = kind {
        let entry = Entry { name: String::new(), path: folder.join("?"), kind };
        into.push(Row { entry, depth, naming: naming.cloned() });
    }
    for entry in listed.get(folder).into_iter().flat_map(|entries| entries.iter()) {
        let own = naming.filter(|naming| matches!(naming, Naming::Rename(path) if *path == entry.path));
        into.push(Row { entry: entry.clone(), depth, naming: own.cloned() });
        if entry.is_folder() && open.contains(&entry.path) {
            rows(&entry.path, listed, open, naming, depth + 1, into);
        }
    }
}

impl Tree {
    pub fn new(scope: Scope, folder: RwSignal<Option<PathBuf>>) -> Rc<Self> {
        let open = scope.create_rw_signal(BTreeSet::new());
        let listed = scope.create_rw_signal(Listed::new());
        let naming = scope.create_rw_signal(None::<Naming>);
        let rows = scope.create_memo(move |_| {
            let mut found = Vec::new();
            if let Some(folder) = folder.get() {
                listed.with(|listed| {
                    open.with(|open| {
                        naming.with(|naming| rows(&folder, listed, open, naming.as_ref(), 0, &mut found));
                    })
                });
            }
            Rc::new(found)
        });
        Rc::new(Self {
            folder,
            open,
            listed,
            rows,
            cursor: scope.create_rw_signal(None),
            naming,
            trouble: scope.create_rw_signal(None),
            reading: Cell::new(0),
            has_keyboard: scope.create_rw_signal(false),
        })
    }

    /// Show another folder, with these of its folders open.
    pub fn show(&self, folder: Option<&Path>, open: BTreeSet<PathBuf>) {
        self.reading.set(self.reading.get() + 1);
        self.listed.set(
            folder.map(|folder| read(std::iter::once(folder.to_path_buf()).chain(open.clone()))).unwrap_or_default(),
        );
        self.open.set(open);
        self.cursor.set(None);
        self.naming.set(None);
        self.trouble.set(None);
    }

    /// Read everything that is open again, without keeping anyone waiting.
    pub fn refresh(self: &Rc<Self>, scope: Scope) {
        let Some(folder) = self.folder.get_untracked() else { return };
        let folders: Vec<PathBuf> = std::iter::once(folder.clone()).chain(self.open.get_untracked()).collect();
        let turn = self.reading.get() + 1;
        self.reading.set(turn);
        let tree = self.clone();
        let seen = scope.create_sender(move |found: Vec<(PathBuf, Vec<Entry>)>| {
            if tree.reading.get() != turn {
                return;
            }
            let is_there = found.iter().any(|(path, _)| *path == folder);
            tree.trouble.set((!is_there).then(|| format!("{} cannot be read.", folder.display())));
            let found: Listed = found.into_iter().map(|(path, entries)| (path, Rc::new(entries))).collect();
            if tree.listed.with_untracked(|listed| *listed != found) {
                tree.listed.set(found);
            }
        });
        std::thread::spawn(move || {
            seen(
                folders
                    .into_iter()
                    .filter_map(|path| Some((project::list(&path).ok()?, path)))
                    .map(|(e, p)| (p, e))
                    .collect(),
            );
        });
    }

    /// Read one folder now, after something in it was changed from here.
    fn read_now(&self, folder: &Path) {
        // What is being read may be from before the change.
        self.reading.set(self.reading.get() + 1);
        match project::list(folder) {
            Ok(entries) => self.listed.update(|listed| _ = listed.insert(folder.to_path_buf(), Rc::new(entries))),
            Err(_) => self.listed.update(|listed| _ = listed.remove(folder)),
        }
    }

    /// Something was made in these folders, or taken from them.
    pub fn changed(&self, folders: &[&Path]) {
        Effect::batch(|| {
            for folder in folders {
                if self.listed.with_untracked(|listed| listed.contains_key(*folder)) {
                    self.read_now(folder);
                }
            }
        });
    }

    /// Whether a file belongs into the list and is not in it yet.
    pub fn misses(&self, path: &Path) -> bool {
        let Some(folder) = path.parent() else { return false };
        let lacks = |entries: &Rc<Vec<Entry>>| entries.iter().all(|entry| entry.path != path);
        self.listed.with_untracked(|listed| listed.get(folder).is_some_and(lacks))
    }

    /// Something has another path. Its folders stay open.
    pub fn moved(&self, from: &Path, to: &Path) {
        self.open.update(|open| {
            let inside: Vec<PathBuf> = open.iter().filter(|path| path.starts_with(from)).cloned().collect();
            for path in inside {
                open.remove(&path);
                let new = moved_path(&path, from, to);
                self.read_now(&new);
                open.insert(new);
            }
        });
        self.changed(&[from.parent().unwrap_or(from), to.parent().unwrap_or(to)]);
        self.reveal(to);
    }

    pub fn set_open(&self, folder: &Path, is_open: bool) {
        if is_open {
            self.read_now(folder);
        }
        self.open.update(|open| {
            if is_open {
                open.insert(folder.to_path_buf())
            } else {
                open.remove(folder)
            };
        });
    }

    /// Open the folders around something and go to it.
    pub fn reveal(&self, path: &Path) {
        let Some(folder) = self.folder.get_untracked().filter(|folder| path.starts_with(folder)) else { return };
        Effect::batch(|| {
            for around in path.ancestors().skip(1).take_while(|around| *around != folder) {
                if !self.open.with_untracked(|open| open.contains(around)) {
                    self.set_open(around, true);
                }
            }
            self.cursor.set(Some(path.to_path_buf()));
        });
    }

    /// The folder that something new goes to.
    pub fn place(&self) -> Option<PathBuf> {
        let folder = self.folder.get_untracked()?;
        let cursor = self.cursor.get_untracked();
        let row = cursor.and_then(|cursor| self.row(&cursor));
        Some(match row {
            Some(row) if row.entry.is_folder() => row.entry.path,
            Some(row) => row.entry.path.parent()?.to_path_buf(),
            None => folder,
        })
    }

    fn row(&self, path: &Path) -> Option<Row> {
        self.rows.with_untracked(|rows| rows.iter().find(|row| row.entry.path == path).cloned())
    }

    /// The folders that are open and still there, for the record.
    pub fn open_folders(&self) -> Vec<PathBuf> {
        let is_there = |path: &&PathBuf| self.listed.with_untracked(|listed| listed.contains_key(*path));
        self.open.with_untracked(|open| open.iter().filter(is_there).cloned().collect())
    }

    /// Type a name for something new, or another for something that is there.
    pub fn name(&self, naming: Naming) {
        Effect::batch(|| {
            if let Naming::NewFile(folder) | Naming::NewFolder(folder) = &naming
                && self.folder.get_untracked().as_ref() != Some(folder)
            {
                self.reveal(folder);
                self.set_open(folder, true);
            }
            self.naming.set(Some(naming));
        });
    }
}

fn read(folders: impl Iterator<Item = PathBuf>) -> Listed {
    folders.filter_map(|path| Some((path.clone(), Rc::new(project::list(&path).ok()?)))).collect()
}

/// `path`, which is `from` or in it, after that went to `to`.
pub fn moved_path(path: &Path, from: &Path, to: &Path) -> PathBuf {
    // LaTeX may have named it with other capitals.
    if !project::is_within(from, path) {
        return path.to_path_buf();
    }
    let below: PathBuf = path.components().skip(from.components().count()).collect();
    if below.as_os_str().is_empty() { to.to_path_buf() } else { to.join(below) }
}

// What can be done

impl Shell {
    /// The keys of the tree.
    fn tree_key(self: &Rc<Self>, list: ViewId, pressed: &KeyboardEvent) -> bool {
        let tree = &self.tree;
        let rows = tree.rows.get_untracked();
        let cursor = tree.cursor.get_untracked();
        let at = rows.iter().position(|row| Some(&row.entry.path) == cursor.as_ref());
        let current = at.map(|at| rows[at].clone());
        let go = |to: usize| {
            if let Some(row) = rows.get(to.min(rows.len().saturating_sub(1))) {
                tree.cursor.set(Some(row.entry.path.clone()));
            }
        };
        let Key::Named(key) = pressed.key else { return false };
        match (key, pressed.modifiers) {
            (NamedKey::F10, Modifiers::SHIFT) | (NamedKey::ContextMenu, _) => {
                let area = list.visual_rect();
                let below = (at.unwrap_or(0) as f64 + 1.0) * ROW + list.visual_rect_no_clip().y0;
                let at = Point::new(area.x0 + 40.0, below.clamp(area.y0 + ROW, area.y1));
                self.entry_menu(current.map(|row| row.entry).as_ref(), at);
                return true;
            }
            (_, modifiers) if !modifiers.is_empty() => return false,
            _ => {}
        }
        match key {
            NamedKey::ArrowDown => go(at.map_or(0, |at| at + 1)),
            NamedKey::ArrowUp => go(at.map_or(0, |at| at.saturating_sub(1))),
            NamedKey::PageDown => go(at.unwrap_or(0) + 12),
            NamedKey::PageUp => go(at.unwrap_or(0).saturating_sub(12)),
            NamedKey::Home => go(0),
            NamedKey::End => go(usize::MAX),
            NamedKey::ArrowRight => match (&current, at) {
                (Some(row), Some(at)) if row.entry.is_folder() => {
                    let is_open = tree.open.with_untracked(|open| open.contains(&row.entry.path));
                    if !is_open {
                        tree.set_open(&row.entry.path, true);
                    } else if rows.get(at + 1).is_some_and(|next| next.depth > row.depth) {
                        go(at + 1);
                    }
                }
                _ => {}
            },
            NamedKey::ArrowLeft => {
                if let (Some(row), Some(at)) = (&current, at) {
                    let is_open = tree.open.with_untracked(|open| open.contains(&row.entry.path));
                    if row.entry.is_folder() && is_open {
                        tree.set_open(&row.entry.path, false);
                    } else if let Some(around) = rows[..at].iter().rposition(|other| other.depth < row.depth) {
                        go(around);
                    }
                }
            }
            NamedKey::Enter => {
                if let Some(row) = &current {
                    self.choose_entry(&row.entry);
                }
            }
            NamedKey::F2 => match &current {
                Some(row) if row.entry.kind != Kind::Link => self.begin_rename(&row.entry.path),
                _ => return false,
            },
            NamedKey::Delete => match &current {
                Some(row) if row.entry.kind != Kind::Link => self.ask_to_delete(&row.entry),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// Open a file, or open or close a folder.
    fn choose_entry(self: &Rc<Self>, entry: &Entry) {
        self.tree.cursor.set(Some(entry.path.clone()));
        if entry.is_folder() {
            let is_open = self.tree.open.with_untracked(|open| open.contains(&entry.path));
            self.tree.set_open(&entry.path, !is_open);
        } else {
            self.open_entry(&entry.path, entry.kind);
        }
    }

    /// The menu of an entry, or that of the project folder.
    fn entry_menu(self: &Rc<Self>, entry: Option<&Entry>, at: Point) {
        let Some(root) = self.sources.folder.get_untracked() else { return };
        // The keyboard comes back here from the menu, and from what it asks.
        if let Some(area) = self.tree_area.get() {
            area.request_focus();
        }
        self.tree.cursor.set(entry.map(|entry| entry.path.clone()));
        let path = entry.map_or(root, |entry| entry.path.clone());
        let on = |act: fn(&Rc<Shell>, &Path)| {
            let path = path.clone();
            move |shell: &Rc<Shell>| act(shell, &path)
        };
        let reveal = "Reveal in File Explorer";
        let mut menu = Menu::default();
        let kind = entry.map_or(Kind::Folder, |entry| entry.kind);
        if kind == Kind::Folder {
            menu = menu.row("New file", "", on(|shell, path| shell.tree.name(Naming::NewFile(path.to_path_buf()))));
            menu = menu.row("New folder", "", on(|shell, path| shell.tree.name(Naming::NewFolder(path.to_path_buf()))));
            menu = menu.rule();
        } else if kind != Kind::Link && kind != Kind::Other {
            let path = path.clone();
            menu = menu.row("Open", "Enter", move |shell| shell.open_entry(&path, kind));
            if self.can_be_main(&on_path(entry)) {
                menu = menu.row("Set as main document", "", on(|shell, path| shell.set_main(path)));
            }
            menu = menu.rule();
        }
        if let Some(entry) = entry.filter(|entry| entry.kind != Kind::Link).cloned() {
            menu = menu.row("Rename", "F2", on(|shell, path| shell.begin_rename(path)));
            menu = menu.row("Move to…", "", on(|shell, path| shell.begin_move(path)));
            menu = menu.row("Delete", "Del", move |shell| shell.ask_to_delete(&entry)).rule();
        }
        menu = menu.row(reveal, "", on(|_, path| _ = exposition_workspace::os::reveal(path)));
        self.show_menu(menu, at);
    }
}

fn on_path(entry: Option<&Entry>) -> PathBuf {
    entry.map(|entry| entry.path.clone()).unwrap_or_default()
}

pub fn folder_name(folder: &Path) -> String {
    folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| folder.display().to_string())
}

/// Ask for a PDF to read.
pub fn choose_pdf(shell: &Rc<Shell>) {
    let kind = FileSpec { name: "PDF", extensions: &["pdf"] };
    choose(FileDialog::new().title("Open a PDF to read").allowed_types(vec![kind]), shell, |shell, path| {
        shell.open(path);
    });
}

/// Ask the system for a file or a folder. Nothing happens if there is none.
pub fn choose(dialog: FileDialog, shell: &Rc<Shell>, then: impl Fn(&Rc<Shell>, &Path) + 'static) {
    let shell = shell.clone();
    dialog.open(move |chosen| {
        if let Some(path) = chosen.and_then(|chosen| chosen.paths().first().cloned()) {
            then(&shell, &path);
        }
    });
}

// Views

pub fn kind_icon(name: &str, kind: Kind) -> AnyView {
    match kind {
        Kind::Folder => icon(icon::FOLDER, 16.0, theme::muted).into_any(),
        Kind::Link => icon(icon::LINK, 16.0, theme::subtle).into_any(),
        _ => file_icon(name).into_any(),
    }
}

pub fn view(shell: Rc<Shell>) -> impl IntoView {
    let folder = shell.sources.folder;
    let name = text(move || folder.get().map(|f| folder_name(&f)).unwrap_or_default());
    let [new_file, new_folder, find, refresh] = std::array::from_fn(|_| shell.clone());
    let header = Stack::horizontal()
        .children((
            name.style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis()),
            spacer(),
            icon_button(icon::FILE_PLUS, "New file", move || new_file.new_file()),
            icon_button(icon::FOLDER_PLUS, "New folder", move || {
                if let Some(place) = new_folder.tree.place() {
                    new_folder.tree.name(Naming::NewFolder(place));
                }
            }),
            icon_button(icon::SEARCH, "Find a file (Ctrl+P)", move || find.find_file(Purpose::Open)),
            icon_button(icon::REFRESH, "Refresh", move || refresh.look_again()),
        ))
        .style(|s| {
            s.height(theme::PANE_HEADER)
                .width_full()
                .flex_shrink(0.0)
                .padding_left(16.0)
                .padding_right(6.0)
                .items_center()
        });
    let tree = shell.tree.clone();
    let (listed, cursor, has_keyboard) = (tree.rows, tree.cursor, tree.has_keyboard);
    let list = {
        let shell = shell.clone();
        VirtualStack::with_view(move || Rows(listed.get()), move |row| row_view(&shell, row))
            .item_size_fixed(|| ROW)
            .scroll_to_item(move || {
                let cursor = cursor.get()?;
                listed.with_untracked(|rows| rows.iter().position(|row| row.entry.path == cursor))
            })
            .style(|s| s.width_full())
    };
    let list_id = list.id();
    let (keys, around) = (shell.clone(), shell.clone());
    let scroll = quiet_scroll(Scroll::new(list)).style(|s| s.size_full());
    let area = Stack::new();
    let area_id = area.id();
    // A press goes to what is inside first, and Floem tells what gained the
    // keyboard before what lost it. So neither is taken at its word.
    let follow = move |cx: &EventCx| has_keyboard.set(cx.window_state.is_focus_within(area_id));
    let area = area
        .children(scroll)
        .on_event(listener::KeyDown, move |_, e| {
            // A name that is being typed gets its own keys.
            let is_ours = has_keyboard.get_untracked() && keys.tree_key(list_id, &e.event);
            if is_ours { EventPropagation::Stop } else { EventPropagation::Continue }
        })
        .on_event_cont(listener::PointerDown, move |_, e| {
            if e.button == Some(PointerButton::Secondary) {
                let at = around.tree_area.get().map(|area: ViewId| area.visual_rect().origin()).unwrap_or_default();
                around.entry_menu(None, at + e.state.logical_point().to_vec2());
            }
        })
        .on_event_cont(listener::FocusGained, move |cx, _| follow(cx))
        .on_event_cont(listener::FocusLost, move |cx, _| follow(cx))
        .accessible_role(floem::accesskit::Role::Tree)
        .accessible_label("Files")
        .style(|s| {
            s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(6.0).keyboard_navigable()
        });
    shell.tree_area.set(Some(area_id));
    shell.set_stop(Region::Files, area_id);
    let empty = Label::new("This folder is empty.").style(move |s| {
        let is_empty = listed.with(|rows| rows.is_empty()) && folder.with(Option::is_some);
        s.color(theme::subtle()).padding_horiz(16.0).padding_vert(4.0).apply_if(!is_empty, |s| s.hide())
    });
    let (trouble, unread, note) = (shell.trouble, tree.trouble, shell.note);
    let message = move || trouble.get().or_else(|| unread.get()).or_else(|| note.get());
    let says = text(move || message().unwrap_or_default()).style(move |s| {
        let is_trouble = trouble.with(Option::is_some) || unread.with(Option::is_some);
        s.color(if is_trouble { theme::danger().text } else { theme::muted() })
            .font_size(12.0)
            .line_height(1.45)
            .max_width_full()
            .padding_horiz(16.0)
            .padding_vert(12.0)
            .text_wrap()
            .apply_if(message().is_none(), |s| s.hide())
    });
    Stack::vertical().children((header, empty, area, says)).style(|s| s.size_full().min_width(0.0))
}

fn row_view(shell: &Rc<Shell>, row: Row) -> AnyView {
    let Row { entry, depth, naming } = row;
    let indent = 4.0 + 14.0 * depth as f64;
    let symbol = if entry.is_folder() {
        let (open, folder) = (shell.tree.open, entry.path.clone());
        let is_open = Memo::new(move |_| open.with(|open| open.contains(&folder)));
        let either = move |shown, folded| move || if is_open.get() { shown } else { folded };
        Stack::horizontal()
            .children((
                icon_of(either(icon::CHEVRON_DOWN, icon::CHEVRON_RIGHT), 14.0, theme::subtle),
                icon_of(either(icon::FOLDER_OPEN, icon::FOLDER), 16.0, theme::muted),
            ))
            .style(|s| s.gap(4.0).items_center().flex_shrink(0.0))
            .into_any()
    } else {
        Stack::new()
            .children(kind_icon(&entry.name, entry.kind))
            .style(|s| s.padding_left(18.0).flex_shrink(0.0))
            .into_any()
    };
    if let Some(naming) = naming {
        return Stack::horizontal()
            .children((symbol, name_field(shell, &entry.name, naming)))
            .style(move |s| s.width_full().height(ROW).gap(6.0).padding_left(indent).padding_right(4.0).items_center())
            .into_any();
    }
    let tree = &shell.tree;
    let (cursor, has_keyboard) = (tree.cursor, tree.has_keyboard);
    let (shown, path) = (shell.clone(), entry.path.clone());
    let is_front = Memo::new(move |_| shown.front_path().as_ref() == Some(&path));
    let path = entry.path.clone();
    let is_here = Memo::new(move |_| cursor.with(|cursor| cursor.as_ref() == Some(&path)));
    let (built, path) = (shell.clone(), entry.path.clone());
    let is_main = Memo::new(move |_| built.is_main(&path));
    let usable = !matches!(entry.kind, Kind::Other | Kind::Link);
    let main = Label::new("main").style(move |s| {
        s.color(theme::accent_text()).font_size(11.0).medium().flex_shrink(0.0).apply_if(!is_main.get(), |s| s.hide())
    });
    let main = with_live_tip(main, || "The paper is built from this file".into());
    let away = maybe(
        (entry.kind == Kind::Link)
            .then(|| Label::new("link").style(|s| s.color(theme::subtle()).font_size(11.0).flex_shrink(0.0))),
    );
    let tip = {
        let (folder, path) = (shell.sources.folder, entry.path.clone());
        // About as many letters as the usual width has room for.
        let is_long = entry.name.chars().count() + 2 * depth > 24;
        move || {
            folder.with(|folder| match folder {
                Some(folder) if is_long => project::relative(folder, &path),
                _ => String::new(),
            })
        }
    };
    let (chooses, menu, at_area) = (shell.clone(), shell.clone(), shell.clone());
    let (chosen, asked) = (entry.clone(), entry.clone());
    let row = Stack::horizontal()
        .children((symbol, Label::new(entry.name.clone()).style(|s| s.min_width(0.0).text_ellipsis()), spacer(), main))
        .children(away);
    let id = row.id();
    let row = row
        .on_event_stop(listener::Click, move |_, _| {
            if let Some(area) = at_area.tree_area.get() {
                area.request_focus();
            }
            chooses.choose_entry(&chosen);
        })
        .on_event(listener::PointerDown, move |_, e| {
            if e.button != Some(PointerButton::Secondary) {
                return EventPropagation::Continue;
            }
            menu.entry_menu(Some(&asked), id.visual_rect_no_clip().origin() + e.state.logical_point().to_vec2());
            EventPropagation::Stop
        })
        .accessible_role(floem::accesskit::Role::TreeItem)
        .semantics({
            let name = entry.name.clone();
            move |node| {
                node.set_label(if is_main.get() { format!("{name}, main document") } else { name.clone() });
                node.set_selected(is_front.get());
            }
        })
        .style(move |s| {
            let is_marked = is_here.get() && has_keyboard.get();
            s.width_full()
                .height(ROW)
                .gap(6.0)
                .padding_left(indent)
                .padding_right(8.0)
                .items_center()
                .border_radius(7.0)
                .border(1.0)
                .border_color(if is_marked { theme::focus() } else { Color::TRANSPARENT })
                .color(if usable { theme::text() } else { theme::subtle() })
                .apply_if(is_front.get(), |s| s.background(theme::active()))
                .apply_if(!is_front.get(), |s| s.hover(|s| s.background(theme::hover())))
        });
    with_live_tip(row, tip).style(|s| s.width_full()).into_any()
}

/// A field in the tree for a name. The part before the ending is selected.
fn name_field(shell: &Rc<Shell>, name: &str, naming: Naming) -> impl IntoView + use<> {
    let keys = KeypressMap::default();
    let (done, given_up, left) = (shell.clone(), shell.clone(), shell.clone());
    let editor = TextEditor::with_key_handler(name, move |editor, pressed: &KeypressKey| {
        match &pressed.key {
            Key::Named(NamedKey::Enter) => done.finish_naming(&String::from(&editor.get_untracked().doc().text())),
            Key::Named(NamedKey::Escape) => given_up.stop_naming(true),
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::Tab) => {}
            _ => return keys.handle_keypress(editor, pressed),
        }
        CommandExecuted::Yes
    });
    let mut styling = SimpleStyling::builder();
    styling.font_family(theme::families(theme::SANS)).font_size(13).line_height(1.4);
    let placeholder = match naming {
        Naming::NewFolder(_) => "Folder name".to_owned(),
        _ => format!("name.{}", shell.written_in()),
    };
    let editor = editor.styling(styling.build()).placeholder(placeholder).editor_style(|s| {
        s.hide_gutter(true)
            .wrap_method(WrapMethod::None)
            .cursor_color(theme::text())
            .selection_color(theme::selection())
            .placeholder_color(theme::subtle())
            .current_line_color(Color::TRANSPARENT)
            .scroll_beyond_last_line(false)
    });
    let is_folder = matches!(&naming, Naming::Rename(path) if path.is_dir());
    let stem = if is_folder { name.len() } else { name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len()) };
    let field = editor.editor().clone();
    let selected = Selection::region(0, stem, CursorAffinity::Backward);
    field.cursor.set(Cursor::new(CursorMode::Insert(selected), None, None));
    let had_focus = Rc::new(Cell::new(false));
    let gained = had_focus.clone();
    Timer::next_frame(move || {
        if let Some(view) = field.editor_view_id.try_get_untracked().flatten() {
            view.request_focus();
        }
    });
    Stack::new()
        .children(
            keep_caret(editor)
                .accessible_label("Name")
                .on_event_cont(listener::FocusGained, move |_, _| gained.set(true))
                .on_event_cont(listener::FocusLost, move |_, _| {
                    if had_focus.replace(false) {
                        left.stop_naming(false);
                    }
                })
                .style(|s| {
                    s.width_full().height(19.0).color(theme::text()).class(ScrollClass, |s| {
                        s.scrollbar_width(0.0)
                            .custom(|s: ScrollCustomStyle| s.horizontal_bar_inset(-24.0).vertical_bar_inset(-24.0))
                    })
                }),
        )
        .style(|s| {
            s.flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .height(24.0)
                .padding_horiz(5.0)
                .items_center()
                .border_radius(5.0)
                .background(theme::base())
                .ring(theme::focus())
        })
}
