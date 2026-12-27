//! The files of the project folder.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use exposition_workspace::project::{self, Entry};
use floem::event::EventPropagation;
use floem::prelude::*;
use floem::{FileDialog, FileSpec, ViewId};

use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, file_icon, icon, icon_button, icon_of, quiet_scroll, spacer, text, with_live_tip,
};

#[derive(Clone, PartialEq, Eq, Hash)]
struct Row {
    entry: Entry,
    depth: usize,
}

/// The entries of `folder` with those of the open folders below them.
fn rows(folder: &Path, open: &HashSet<PathBuf>, depth: usize, into: &mut Vec<Row>) {
    for entry in project::list(folder) {
        let path = entry.path.clone();
        let expanded = entry.is_dir && open.contains(&path);
        into.push(Row { entry, depth });
        if expanded {
            rows(&path, open, depth + 1, into);
        }
    }
}

pub fn view(shell: Rc<Shell>) -> impl IntoView {
    let open = RwSignal::new(HashSet::<PathBuf>::new());
    let (folder, files_changed) = (shell.folder, shell.files_changed);
    let listed = Memo::new(move |_| {
        files_changed.track();
        let mut found = Vec::new();
        if let Some(folder) = folder.get() {
            open.with(|open| rows(&folder, open, 0, &mut found));
        }
        found
    });
    let name = text(move || folder.get().map(|f| folder_name(&f)).unwrap_or_else(|| "No folder open".into()));
    let choose = shell.clone();
    let header = Stack::horizontal()
        .children((
            name.style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis()),
            spacer(),
            icon_button(icon::REFRESH, "Refresh", move || files_changed.notify()),
            icon_button(icon::FOLDER_OPEN, "Open a folder", move || choose_folder(&choose)),
        ))
        .style(|s| {
            s.height(theme::PANE_HEADER)
                .width_full()
                .flex_shrink(0.0)
                .padding_left(16.0)
                .padding_right(6.0)
                .items_center()
        });
    let trouble = shell.trouble;
    let (rows_shell, choose) = (shell.clone(), shell.clone());
    let stops: Rc<RefCell<HashMap<PathBuf, ViewId>>> = Rc::default();
    let (found, active, front) = (stops.clone(), shell.active, shell.lean.front);
    let list = Stack::vertical()
        .keyed_children(
            move || listed.get(),
            |row| row.clone(),
            move |row| {
                let path = row.entry.path.clone();
                let (view, id) = row_view(rows_shell.clone(), open, row);
                stops.borrow_mut().insert(path, id);
                view
            },
        )
        .style(|s| s.width_full().padding_horiz(6.0).gap(1.0));
    Stack::vertical()
        .children((
            header,
            quiet_scroll(Scroll::new(list)).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0)),
            text(move || trouble.get().unwrap_or_default()).style(move |s| {
                s.color(theme::danger().text)
                    .font_size(12.0)
                    .padding(16.0)
                    .text_wrap()
                    .apply_if(trouble.get().is_none(), |s| s.hide())
            }),
            Stack::new()
                .children(button(
                    Some(icon::FOLDER_OPEN),
                    || "Open a folder".into(),
                    Emphasis::Plain,
                    || true,
                    move || choose_folder(&choose),
                ))
                .style(move |s| s.padding(16.0).apply_if(folder.get().is_some(), |s| s.hide())),
        ))
        // The arrows go from file to file, first to the one that is open.
        .on_event(listener::KeyDown, move |cx, e| {
            let forward = match e.event.key {
                Key::Named(NamedKey::ArrowDown) if e.event.modifiers.is_empty() => true,
                Key::Named(NamedKey::ArrowUp) if e.event.modifiers.is_empty() => false,
                _ => return EventPropagation::Continue,
            };
            let (found, focused) = (found.borrow(), cx.window_state.focused_view());
            let rows = listed.with_untracked(|rows| {
                rows.iter().filter_map(|row| Some((row.entry.path.clone(), *found.get(&row.entry.path)?))).collect()
            });
            let rows: Vec<(PathBuf, ViewId)> = rows;
            let current = front.get_untracked().or_else(|| active.get_untracked());
            let next = match rows.iter().position(|(_, view)| Some(*view) == focused) {
                Some(at) if forward => at + 1,
                Some(at) => at.wrapping_sub(1),
                None => rows.iter().position(|(path, _)| Some(path) == current.as_ref()).unwrap_or(0),
            };
            if let Some((_, view)) = rows.get(next) {
                view.request_focus();
                view.scroll_to(None);
            }
            EventPropagation::Stop
        })
        .style(|s| s.size_full().min_width(0.0))
}

pub fn folder_name(folder: &Path) -> String {
    folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| folder.display().to_string())
}

pub fn is_pdf(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
}

/// Ask for a PDF to read.
pub fn choose_pdf(shell: &Rc<Shell>) {
    let shell = shell.clone();
    let kind = FileSpec { name: "PDF", extensions: &["pdf"] };
    FileDialog::new().title("Open a PDF to read").allowed_types(vec![kind]).open(move |chosen| {
        if let Some(path) = chosen.and_then(|chosen| chosen.paths().first().cloned()) {
            shell.open_reference(&path);
        }
    });
}

pub fn choose_folder(shell: &Rc<Shell>) {
    let shell = shell.clone();
    FileDialog::new().select_directories().title("Open a paper's folder").open(move |chosen| {
        if let Some(folder) = chosen.and_then(|chosen| chosen.paths().first().cloned()) {
            shell.open_folder(&folder);
        }
    });
}

fn row_view(shell: Rc<Shell>, open: RwSignal<HashSet<PathBuf>>, row: Row) -> (impl IntoView, ViewId) {
    let Row { entry, depth } = row;
    let is_paper = entry.path.extension().is_some_and(|extension| extension == "tex");
    let is_lean = entry.path.extension().is_some_and(|extension| extension == "lean");
    let is_reference = is_pdf(&entry.path);
    let path = entry.path.clone();
    let (active, front) = (shell.active, shell.lean.front);
    let is_active = Memo::new(move |_| front.get().or_else(|| active.get()).as_ref() == Some(&path));
    let symbol = if entry.is_dir {
        let folder = entry.path.clone();
        let expanded = Memo::new(move |_| open.with(|open| open.contains(&folder)));
        let either = move |shown, folded| move || if expanded.get() { shown } else { folded };
        Stack::horizontal()
            .children((
                icon_of(either(icon::CHEVRON_DOWN, icon::CHEVRON_RIGHT), 14.0, theme::subtle),
                icon_of(either(icon::FOLDER_OPEN, icon::FOLDER), 16.0, theme::muted),
            ))
            .style(|s| s.gap(4.0).items_center())
            .into_any()
    } else {
        Stack::new().children(file_icon(&entry.name)).style(|s| s.padding_left(18.0)).into_any()
    };
    let usable = entry.is_dir || is_paper || is_lean || is_reference;
    let label = entry.name.clone();
    // About as many letters as the usual width has room for.
    let tip = if label.chars().count() > 24 { label.clone() } else { String::new() };
    let row = Button::new()
        .children((symbol, Label::new(entry.name.clone()).style(|s| s.min_width(0.0).text_ellipsis())))
        .on_click(move |_| {
            if entry.is_dir {
                open.update(|open| {
                    if !open.remove(&entry.path) {
                        open.insert(entry.path.clone());
                    }
                });
            } else if is_paper {
                shell.open_paper(&entry.path);
            } else if is_lean {
                shell.lean.open(&entry.path);
            } else if is_reference {
                shell.open_reference(&entry.path);
            }
        })
        .accessible_label(label)
        .style(move |s| {
            s.width_full()
                .height(28.0)
                .gap(6.0)
                .padding_left(4.0 + 14.0 * depth as f64)
                .padding_right(8.0)
                .items_center()
                .justify_start()
                .border_radius(7.0)
                .color(if usable { theme::text() } else { theme::subtle() })
                .apply_if(is_active.get(), |s| s.background(theme::active()))
                .apply_if(usable && !is_active.get(), |s| s.hover(|s| s.background(theme::hover())))
                .focus_ring()
        });
    let id = row.id();
    (with_live_tip(row, move || tip.clone()).style(|s| s.width_full()), id)
}
