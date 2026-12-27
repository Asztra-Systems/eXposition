//! The files of the project folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use exposition_workspace::project::{self, Entry};
use floem::prelude::*;
use floem::{FileDialog, FileSpec};

use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, file_icon, icon, icon_button, quiet_scroll, spacer, text};

#[derive(Clone, PartialEq, Eq, Hash)]
struct Row {
    entry: Entry,
    depth: usize,
    open: bool,
}

/// The entries of `folder` with those of the open folders below them.
fn rows(folder: &Path, open: &HashSet<PathBuf>, depth: usize, into: &mut Vec<Row>) {
    for entry in project::list(folder) {
        let expanded = entry.is_dir && open.contains(&entry.path);
        let path = entry.path.clone();
        into.push(Row { entry, depth, open: expanded });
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
    let list = Stack::vertical()
        .keyed_children(move || listed.get(), |row| row.clone(), move |row| row_view(rows_shell.clone(), open, row))
        .style(|s| s.width_full().padding_horiz(6.0).gap(1.0));
    Stack::vertical()
        .children((
            header,
            quiet_scroll(Scroll::new(list)).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0)),
            text(move || trouble.get().unwrap_or_default()).style(move |s| {
                s.color(theme::DANGER.text)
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

fn row_view(shell: Rc<Shell>, open: RwSignal<HashSet<PathBuf>>, row: Row) -> impl IntoView {
    let Row { entry, depth, open: expanded } = row;
    let is_paper = entry.path.extension().is_some_and(|extension| extension == "tex");
    let is_lean = entry.path.extension().is_some_and(|extension| extension == "lean");
    let is_reference = is_pdf(&entry.path);
    let path = entry.path.clone();
    let (active, front) = (shell.active, shell.lean.front);
    let is_active = Memo::new(move |_| front.get().or_else(|| active.get()).as_ref() == Some(&path));
    let symbol = if entry.is_dir {
        Stack::horizontal()
            .children((
                icon(if expanded { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT }, 14.0, || theme::SUBTLE),
                icon(if expanded { icon::FOLDER_OPEN } else { icon::FOLDER }, 16.0, || theme::MUTED),
            ))
            .style(|s| s.gap(4.0).items_center())
            .into_any()
    } else {
        Stack::new().children(file_icon(&entry.name)).style(|s| s.padding_left(18.0)).into_any()
    };
    let usable = entry.is_dir || is_paper || is_lean || is_reference;
    let label = entry.name.clone();
    Button::new()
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
                .color(if usable { theme::TEXT } else { theme::SUBTLE })
                .apply_if(is_active.get(), |s| s.background(theme::ACTIVE))
                .apply_if(usable && !is_active.get(), |s| s.hover(|s| s.background(theme::HOVER)))
                .focus_ring()
        })
}
