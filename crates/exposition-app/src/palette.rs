//! The list to find something of the project in, by any part of its path: a file
//! to open, a folder to move something to, or the main document.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use exposition_workspace::project::{self, Entry, Kind};
use floem::ViewId;
use floem::prelude::*;
use floem::views::PlaceholderTextClass;

use crate::explorer::kind_icon;
use crate::over::{Over, sheet};
use crate::shell::Shell;
use crate::theme;
use crate::widgets::{Rows, icon, quiet_scroll, spacer, text};

/// Beyond this many files nothing is looked for. The explorer shows them all.
const MOST: usize = 60_000;
/// No list is read further than this.
const SHOWN: usize = 200;
const ROW: f64 = 30.0;

#[derive(Clone)]
pub enum Purpose {
    Open,
    /// Where these go.
    MoveTo(Arc<[PathBuf]>),
    /// Where a copy of these goes.
    CopyTo(Arc<[PathBuf]>),
    Main,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Found {
    path: PathBuf,
    kind: Kind,
    shown: String,
    /// What is searched: the same in small letters.
    low: String,
}

impl Found {
    fn new(root: &Path, entry: Entry) -> Self {
        let shown = project::relative(root, &entry.path);
        Self { low: shown.to_lowercase(), shown, kind: entry.kind, path: entry.path }
    }

    /// How well it fits, the best first. All words have to be in the path.
    fn rank(&self, words: &[String]) -> Option<(u8, usize)> {
        let name = &self.low[self.low.rfind('/').map_or(0, |at| at + 1)..];
        let whole = words.iter().all(|word| self.low.contains(word.as_str()));
        whole.then(|| {
            let class = match words.first() {
                None => 0,
                Some(first) if name.starts_with(first.as_str()) => 0,
                Some(first) if name.contains(first.as_str()) => 1,
                _ => 2,
            };
            (class, self.shown.len())
        })
    }
}

pub struct Palette {
    purpose: Purpose,
    query: RwSignal<String>,
    /// `None` while the folders are being read.
    all: RwSignal<Option<Rc<Vec<Found>>>>,
    results: Memo<Rc<Vec<Found>>>,
    chosen: RwSignal<usize>,
}

fn search(all: &[Found], query: &str) -> Vec<Found> {
    let words: Vec<String> = query.to_lowercase().replace('\\', "/").split_whitespace().map(str::to_owned).collect();
    let mut fits: Vec<_> = all.iter().filter_map(|found| Some((found.rank(&words)?, found))).collect();
    if !words.is_empty() {
        fits.sort_by_key(|(rank, _)| *rank);
    }
    fits.into_iter().take(SHOWN).map(|(_, found)| found.clone()).collect()
}

impl Shell {
    pub fn find_file(self: &Rc<Self>, purpose: Purpose) {
        let Some(root) = self.sources.folder.get_untracked() else { return };
        let scope = self.scope.create_child();
        let query = scope.create_rw_signal(String::new());
        let all = scope.create_rw_signal(None::<Rc<Vec<Found>>>);
        let results = scope.create_memo(move |_| {
            Rc::new(all.with(|all| all.as_ref().map(|all| search(all, &query.get())).unwrap_or_default()))
        });
        let chosen = scope.create_rw_signal(0);
        scope.create_effect(move |_| {
            query.track();
            chosen.set(0);
        });
        let palette = Rc::new(Palette { purpose: purpose.clone(), query, all, results, chosen });
        let found = scope.create_sender(move |found: Vec<Found>| all.set(Some(Rc::new(found))));
        self.show_over(Over::Palette(palette));
        std::thread::spawn(move || {
            let entries = project::walk(&root, MOST, || false).into_iter();
            let entries: Vec<Entry> = match &purpose {
                Purpose::Open => {
                    entries.filter(|entry| !matches!(entry.kind, Kind::Folder | Kind::Link | Kind::Other)).collect()
                }
                Purpose::MoveTo(paths) | Purpose::CopyTo(paths) => {
                    let top = Entry { name: String::new(), path: root.clone(), kind: Kind::Folder };
                    let folders = std::iter::once(top).chain(entries.filter(Entry::is_folder));
                    // Not where it is, nor into itself.
                    let is_here = |folder: &Entry| {
                        matches!(&purpose, Purpose::MoveTo(_))
                            && paths.iter().all(|path| path.parent() == Some(&folder.path))
                    };
                    let is_inside = |folder: &Entry| paths.iter().any(|path| project::is_within(path, &folder.path));
                    folders.filter(|folder| !is_here(folder) && !is_inside(folder)).collect()
                }
                Purpose::Main => {
                    let files: Vec<Entry> = entries.filter(|entry| project::can_be_main(&entry.path)).collect();
                    let documents = project::documents(files.iter().map(|entry| entry.path.clone()).collect());
                    let is_one = |entry: &&Entry| documents.contains(&entry.path);
                    if documents.is_empty() { files } else { files.iter().filter(is_one).cloned().collect() }
                }
            };
            found(entries.into_iter().map(|entry| Found::new(&root, entry)).collect());
        });
    }
}

impl Palette {
    pub fn key(self: &Rc<Self>, shell: &Rc<Shell>, key: NamedKey) -> bool {
        let last = self.results.with_untracked(|results| results.len().saturating_sub(1));
        let at = self.chosen.get_untracked();
        match key {
            NamedKey::ArrowDown => self.chosen.set(if at >= last { 0 } else { at + 1 }),
            NamedKey::ArrowUp => self.chosen.set(if at == 0 { last } else { at - 1 }),
            NamedKey::PageDown => self.chosen.set((at + 10).min(last)),
            NamedKey::PageUp => self.chosen.set(at.saturating_sub(10)),
            NamedKey::Enter => self.choose(shell, at),
            _ => return false,
        }
        true
    }

    /// How many were found, and which one of them is chosen.
    #[cfg(test)]
    pub fn found(&self) -> (usize, usize) {
        (self.results.with_untracked(|results| results.len()), self.chosen.get_untracked())
    }

    fn choose(&self, shell: &Rc<Shell>, at: usize) {
        let Some(found) = self.results.with_untracked(|results| results.get(at).cloned()) else { return };
        shell.close_over();
        match &self.purpose {
            Purpose::Open => shell.open_entry(&found.path, found.kind),
            Purpose::MoveTo(paths) => shell.move_into(paths.to_vec(), &found.path),
            Purpose::CopyTo(paths) => shell.copy_into(paths.to_vec(), &found.path),
            Purpose::Main => shell.set_main(&found.path),
        }
    }
}

pub fn view(shell: &Rc<Shell>, palette: &Rc<Palette>) -> impl IntoView + use<> {
    let (hint, empty) = match &palette.purpose {
        Purpose::Open => ("Find a file by name or path".to_owned(), "No file is called that."),
        Purpose::MoveTo(paths) | Purpose::CopyTo(paths) => {
            let act = if matches!(&palette.purpose, Purpose::CopyTo(_)) { "Copy" } else { "Move" };
            let what = crate::drag::name_of(paths);
            (format!("{act} {what} to…"), "No folder is called that. Create it in the file list first.")
        }
        Purpose::Main => ("Choose the main document".to_owned(), "There is no LaTeX or Typst document here."),
    };
    let input = TextInput::new_rw(palette.query);
    let id: ViewId = input.id();
    Timer::next_frame(move || id.request_focus());
    let input = input.placeholder(hint.clone()).accessible_label(hint).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .height(30.0)
            .items_center()
            .font_size(14.0)
            .color(theme::text())
            .keyboard_navigable()
            .class(PlaceholderTextClass, |s| s.color(theme::subtle()))
    });
    let field = Stack::horizontal()
        .children((icon(icon::SEARCH, 15.0, theme::subtle), input))
        .style(|s| s.width_full().gap(9.0).padding_horiz(13.0).padding_vert(6.0).items_center());
    let (all, results, chosen) = (palette.all, palette.results, palette.chosen);
    let rows = {
        let (palette, shell) = (palette.clone(), shell.clone());
        VirtualStack::with_view(
            move || Rows(results.get()).enumerate(),
            move |(index, found)| row(&shell, &palette, index, &found),
        )
        .item_size_fixed(|| ROW)
        .scroll_to_item(move || Some(chosen.get()))
        .style(|s| s.width_full())
    };
    let list = quiet_scroll(Scroll::new(rows)).style(move |s| {
        let height = results.with(|results| results.len() as f64 * ROW).min(12.0 * ROW);
        s.width_full().height(height)
    });
    let nothing = text(move || match (all.with(Option::is_some), results.with(|results| results.is_empty())) {
        (false, _) => "Looking…".into(),
        (_, true) => empty.into(),
        _ => String::new(),
    })
    .style(move |s| {
        s.color(theme::muted())
            .padding_horiz(14.0)
            .padding_vert(7.0)
            .text_wrap()
            .max_width_full()
            .apply_if(!results.with(|results| results.is_empty()), |s| s.hide())
    });
    let rule = Empty::new().style(|s| s.width_full().height(1.0).background(theme::border_subtle()));
    let body = Stack::vertical().children((list, nothing)).style(|s| s.width_full().padding(5.0));
    sheet(vec![field.into_any(), rule.into_any(), body.into_any()], 580.0)
}

fn row(shell: &Rc<Shell>, palette: &Rc<Palette>, index: usize, found: &Found) -> impl IntoView + use<> {
    let chosen = palette.chosen;
    let (folder, name) = match found.shown.rsplit_once('/') {
        Some((folder, name)) => (folder.to_owned(), name.to_owned()),
        None => (String::new(), found.shown.clone()),
    };
    // The project itself, among folders to move something to.
    let is_top = found.kind == Kind::Folder && found.shown == found.path.to_string_lossy().replace('\\', "/");
    let (folder, name) =
        if is_top { ("Top of the project".into(), crate::explorer::folder_name(&found.path)) } else { (folder, name) };
    let (shell, palette) = (shell.clone(), palette.clone());
    Stack::horizontal()
        .children((
            kind_icon(&name, found.kind),
            Label::new(name.clone()).style(|s| s.flex_shrink(0.0).max_width(300.0).text_ellipsis()),
            Label::new(folder).style(|s| s.color(theme::subtle()).font_size(12.0).min_width(0.0).text_ellipsis()),
            spacer(),
        ))
        .on_event_stop(listener::Click, move |_, _| palette.choose(&shell, index))
        .accessible_label(found.shown.clone())
        .style(move |s| {
            s.width_full()
                .height(ROW)
                .gap(8.0)
                .padding_horiz(8.0)
                .items_center()
                .border_radius(7.0)
                .apply_if(chosen.get() == index, |s| s.background(theme::active()))
                .hover(|s| s.background(theme::hover()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(paths: &[&str]) -> Vec<Found> {
        let entry = |path: &&str| Entry { name: String::new(), path: Path::new("/p").join(path), kind: Kind::Tex };
        paths.iter().map(|path| Found::new(Path::new("/p"), entry(path))).collect()
    }

    #[test]
    fn any_part_of_a_path_finds_a_file_and_names_come_first() {
        let all = found(&["proofs/lemma.tex", "a/deep/proof.tex", "b/proof.tex", "notes/on proof.md", "main.tex"]);
        let hits = |query: &str| search(&all, query).into_iter().map(|found| found.shown).collect::<Vec<_>>();
        assert_eq!(hits("PROOF"), ["b/proof.tex", "a/deep/proof.tex", "notes/on proof.md", "proofs/lemma.tex"]);
        assert_eq!(hits("proof a/"), ["a/deep/proof.tex"]);
        assert_eq!(hits("a\\deep"), ["a/deep/proof.tex"]);
        assert_eq!(hits("nothing"), Vec::<String>::new());
        assert_eq!(hits("").len(), 5);
    }
}
