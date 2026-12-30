//! The open documents as tabs: what is said of each in its row, what it shows, and what a click on it does.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use exposition_workspace::project;
use floem::kurbo::Point;
use floem::prelude::*;
use floem::{AnyView, ViewId};
use xvc_core::{Dock, Face, GroupKey, Key, Layout, Mark, TabHost};

use crate::file::SaveState;
use crate::panes::{Kind, OpenDocument, Panes};
use crate::reader::reference::reference_view;
use crate::shell::{Region, Shell};
use crate::widgets::{file_icon, icon, icon_button};
use crate::{finder, lean_editor, source, start, theme};

/// What the work area asks about the tabs. It is copied into every view there, so it holds on to nothing.
#[derive(Clone, Copy)]
pub struct Tabs {
    panes: Panes,
    shell: RwSignal<Weak<Shell>>,
    /// The folders of files that have the same name.
    apart: Memo<HashMap<PathBuf, String>>,
}

impl Tabs {
    pub fn new(shell: &Rc<Shell>) -> Self {
        let panes = shell.panes;
        let (sources, lean, references) = (panes.sources(), panes.lean_files(), panes.references());
        let apart = shell.scope.create_memo(move |_| {
            let mut paths: Vec<PathBuf> = sources.with(|all| all.iter().map(|one| one.file.follow_path()).collect());
            lean.with(|all| paths.extend(all.iter().map(|one| one.file.follow_path())));
            references.with(|all| paths.extend(all.iter().map(|one| one.path.clone())));
            let apart = project::tell_apart(&paths);
            paths.into_iter().zip(apart).filter_map(|(path, place)| Some((path, place?))).collect()
        });
        Self { panes, shell: shell.scope.create_rw_signal(Rc::downgrade(shell)), apart }
    }

    fn shell(self) -> Option<Rc<Shell>> {
        self.shell.try_get_untracked()?.upgrade()
    }

    /// What a tab is of. `Panes` lets none of them come before its document, or stay after it.
    fn document(self, tab: Key) -> OpenDocument {
        self.panes.document(tab).expect("a document that is open")
    }

    /// What has the keyboard, unless that is a tab in the row. During a press it is what had it before.
    fn keyboard(self, shell: &Shell) -> Option<ViewId> {
        shell.keyboard.view.get().filter(|view| view.is_valid() && !self.is_in_row(*view))
    }

    fn is_in_row(self, view: ViewId) -> bool {
        let dock = self.panes.dock;
        let tabs = dock.layout.with_untracked(Layout::tabs);
        let tabs: Vec<ViewId> = tabs.into_iter().filter_map(|tab| dock.tab_view(tab)).collect();
        std::iter::successors(Some(view), ViewId::parent).any(|view| tabs.contains(&view))
    }

    /// A press on a tab leaves the keyboard where it was, as one on any other button does. Floem has moved it to
    /// `pressed` by now, so it is asked for again.
    pub fn hand_back(self, pressed: Option<ViewId>) {
        if pressed.is_some_and(|pressed| self.is_in_row(pressed))
            && let Some(view) = self.shell().and_then(|shell| self.keyboard(&shell))
        {
            view.request_focus();
        }
    }
}

fn shown_while(button: impl IntoView + 'static, is_there: impl Fn() -> bool + 'static) -> impl IntoView {
    Stack::new().children(button).style(move |s| s.apply_if(!is_there(), |s| s.hide()))
}

impl TabHost for Tabs {
    fn dock(self) -> Dock {
        self.panes.dock
    }

    fn face(self, tab: Key) -> Face {
        let (main, apart) = (self.panes.main, self.apart);
        let document = self.document(tab);
        let saving = document.file().map(|file| file.save_state);
        let path = Memo::new(move |_| document.follow_path());
        let name =
            Memo::new(move |_| path.with(|path| path.file_name().unwrap_or_default().to_string_lossy().into_owned()));
        Face {
            // A file that is renamed can become one of another kind.
            sign: Stack::new().children(move || vec![file_icon(&name.get())]).into_any(),
            name,
            hint: Memo::new(move |_| {
                path.with(|path| apart.with(|apart| apart.get(path).cloned())).unwrap_or_default()
            }),
            tip: Memo::new(move |_| path.with(|path| path.display().to_string())),
            mark: Memo::new(move |_| match saving?.get() {
                SaveState::Saved => None,
                SaveState::Unsaved => Some(Mark { color: theme::subtle(), says: "unsaved" }),
                _ => Some(Mark { color: theme::danger().text, says: "not saved" }),
            }),
            can_close: Memo::new(move |_| main.get() != Some(tab)),
        }
    }

    fn body(self, tab: Key, is_shown: Memo<bool>) -> AnyView {
        let panes = self.panes;
        // Settings or the conversation can have the place of all of them.
        let shown = Memo::new(move |_| is_shown.get() && panes.tabs_show() && !panes.settings.get());
        let Some(shell) = self.shell() else { return Empty::new().into_any() };
        match self.document(tab) {
            OpenDocument::Source(source) => {
                let is_searched = {
                    let is_open = shell.finder.is_open;
                    Memo::new(move |_| is_open.get() && panes.in_use() == Some(tab))
                };
                // There is one bar, above the text that is worked on.
                let bar = move || {
                    let shell = self.shell().filter(|_| is_searched.get());
                    shell.iter().map(|shell| Effect::untrack(|| finder::view(shell).into_any())).collect::<Vec<_>>()
                };
                let text = Stack::new()
                    .children(source::view(&shell, source, shown))
                    .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
                Stack::vertical()
                    .children((Stack::new().children(bar).style(|s| s.width_full().flex_shrink(0.0)), text))
                    .style(|s| s.size_full().min_width(0.0))
                    .into_any()
            }
            OpenDocument::Lean(lean) => {
                let open_menu: lean_editor::OpenMenu = Rc::new(move |file, at| {
                    if let Some(shell) = self.shell() {
                        shell.lean_menu(file, at);
                    }
                });
                Stack::new().children(lean_editor::view(lean, shown, open_menu)).style(|s| s.size_full()).into_any()
            }
            OpenDocument::Reference(reference) => {
                let visible = reference.reader.visible;
                Effect::new(move |_| visible.set(shown.get()));
                reference_view(&reference).into_any()
            }
        }
    }

    /// The ways from what is in front to something that is not in this row.
    fn bar(self, group: GroupKey) -> Option<AnyView> {
        let (panes, shell) = (self.panes, self.shell()?);
        let (ways, trail) = (shell.ways, shell.lean.trail);
        let front = Memo::new(move |_| panes.front_of(group).map(|front| front.kind()));
        let writing = icon_button(icon::UNDO, "Return to writing (Ctrl+F12)", move || {
            let paper = Effect::untrack(|| panes.front_of(group));
            if let (Some(shell), Some(OpenDocument::Reference(paper))) = (self.shell(), paper) {
                shell.return_from(&paper);
            }
        });
        let back = icon_button(icon::ARROW_LEFT, "Back to where you came from (Alt+Left)", move || {
            if let Some(shell) = self.shell() {
                shell.lean.go_back();
            }
        });
        let info = icon_button(icon::INFO, "Show InfoView (Ctrl+I)", move || {
            if let Some(shell) = self.shell() {
                shell.toggle_info();
            }
        });
        let is_lean = move || front.get() == Some(Kind::Lean);
        let buttons = Stack::horizontal().children((
            shown_while(writing, move || front.get() == Some(Kind::Reference) && ways.get().writing),
            shown_while(back, move || is_lean() && !trail.with(Vec::is_empty)),
            shown_while(info, move || is_lean() && !panes.layout.with(|layout| layout.info)),
        ));
        Some(buttons.style(|s| s.height_full().items_center().flex_shrink(0.0)).into_any())
    }

    fn nothing(self) -> AnyView {
        self.shell().map_or_else(|| Empty::new().into_any(), |shell| start::no_main(&shell).into_any())
    }

    fn outline(self, group: GroupKey) -> Option<Color> {
        let is_marked = self.shell()?.keyboard.is_marked_at(Region::Tabs);
        (is_marked && self.panes.dock.layout.with(|layout| layout.in_use().key == group)).then(theme::focus)
    }

    fn choose(self, tab: Key) {
        self.leave_for(tab);
        self.panes.show(Some(tab));
        self.focus(tab);
    }

    /// A paper is left for the place in the text that it was opened from.
    fn leave_for(self, tab: Key) {
        if let (Some(shell), Some(OpenDocument::Reference(paper))) = (self.shell(), self.panes.document(tab)) {
            shell.leave_for(&paper.path);
        }
    }

    fn focus(self, tab: Key) {
        let Some(document) = self.panes.document(tab) else { return };
        // It may have to be laid out first.
        Timer::next_frame(move || match self.shell() {
            // Something can have come up while the tab was held. The keyboard goes there once that is gone.
            Some(shell) if shell.is_covered() => shell.keyboard.region.set(Some(Region::Tabs)),
            Some(_) => document.focus(),
            None => {}
        });
    }

    fn return_keyboard(self) {
        let Some(shell) = self.shell().filter(|shell| !shell.is_covered()) else { return };
        // The press handed it back, unless there was nothing that had it, or that is gone since.
        if self.keyboard(&shell).is_none() {
            shell.give_keyboard_back();
        }
    }

    fn close(self, tab: Key) {
        if let (Some(shell), Some(document)) = (self.shell(), self.panes.document(tab)) {
            shell.close_document(&document);
        }
    }

    /// There is nothing to choose yet.
    fn menu(self, _: Point, _: Key) {}
}
