//! The window: its title bar, regions and status bar, and which paper is open.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::lean::project::root_of;
use exposition_workspace::project;
use exposition_workspace::state::State;
use floem::context::EventCx;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::{Rect, Size};
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use floem::window::ResizeDirection;
use floem::{AnyView, Application};

use crate::explorer;
use crate::file::{OpenFile, SaveState};
use crate::infoview::{self, Placement};
use crate::lean::{Lean, LeanFile};
use crate::link;
use crate::paper::BuildState;
use crate::reader::reference::{Reference, reference_view};
use crate::reader::{self, Desk, Views};
use crate::session::{Panes, Session};
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Axis, Emphasis, button, file_icon, icon, icon_button, icon_of, maybe, press_button, spacer, splitter, text,
    with_tip,
};
use crate::{lean_editor, lemma, manuscript, source};

const EXPLORER: (f64, f64) = (180.0, 420.0);
const MIN_COLUMN: f64 = 360.0;
const MIN_ROW: f64 = 120.0;
const MIN_INFO: f64 = 284.0;

pub struct Shell {
    pub folder: RwSignal<Option<PathBuf>>,
    pub files_changed: Trigger,
    /// Every paper opened so far. One stays loaded, with its undo history and
    /// conversation, while another is shown.
    sessions: RwSignal<Vec<Rc<Session>>>,
    pub active: RwSignal<Option<PathBuf>>,
    pub lean: Rc<Lean>,
    /// The PDFs that are open for reading.
    references: RwSignal<Vec<Rc<Reference>>>,
    desk: Desk,
    pub trouble: RwSignal<Option<String>>,
    scope: Scope,
    /// What this application and Lemma share, generated files included.
    state: Arc<State>,
    /// Whether the researcher was just told that closing loses changes.
    warned: Cell<bool>,
    quitting: RwSignal<bool>,

    explorer_open: RwSignal<bool>,
    panes: Panes,
    explorer_width: RwSignal<f64>,
    /// The share of the space beside the explorer that the pages take.
    pages_share: RwSignal<f64>,
    /// The share of the working area that Lemma takes below the source.
    lemma_share: RwSignal<f64>,
    /// The same below a Lean file, once Lemma is opened there.
    dock_share: RwSignal<f64>,
    /// The share of the source's place that InfoView takes, below and beside.
    info_rows: RwSignal<f64>,
    info_columns: RwSignal<f64>,
    body: RwSignal<Size>,
    maximized: RwSignal<bool>,
}

impl Shell {
    pub fn new(state: Arc<State>) -> Rc<Self> {
        let scope = Scope::current();
        let trouble = scope.create_rw_signal(None);
        let panes = Panes {
            source: scope.create_rw_signal(true),
            dock: scope.create_rw_signal(false),
            front: scope.create_rw_signal(None),
        };
        let desk = Desk { views: Rc::new(Views::in_folder(state.folder())), stage: scope.create_rw_signal(None) };
        let shell = Rc::new(Self {
            lean: Lean::new(state.clone(), scope, panes.front, trouble),
            references: scope.create_rw_signal(Vec::new()),
            desk,
            folder: scope.create_rw_signal(None),
            files_changed: scope.create_trigger(),
            sessions: scope.create_rw_signal(Vec::new()),
            active: scope.create_rw_signal(None),
            trouble,
            scope,
            state,
            warned: Cell::new(false),
            quitting: scope.create_rw_signal(false),
            explorer_open: scope.create_rw_signal(true),
            panes,
            explorer_width: scope.create_rw_signal(228.0),
            pages_share: scope.create_rw_signal(0.5),
            lemma_share: scope.create_rw_signal(0.46),
            dock_share: scope.create_rw_signal(0.4),
            info_rows: scope.create_rw_signal(0.44),
            info_columns: scope.create_rw_signal(0.42),
            body: scope.create_rw_signal(Size::new(1424.0, 828.0)),
            maximized: scope.create_rw_signal(false),
        });
        shell.keep_something_in_front();
        shell
    }

    /// Without a paper to fall back on, closing a file brings up another.
    fn keep_something_in_front(self: &Rc<Self>) {
        let (front, active, files) = (self.panes.front, self.active, self.lean.files);
        let references = self.references;
        self.scope.create_effect(move |_| {
            if front.with(Option::is_some) || active.with(Option::is_some) {
                return;
            }
            let reference = references.with(|all| all.last().map(|reference| reference.path.clone()));
            let next = reference.or_else(|| files.with(|files| files.last().map(|lean| lean.file.path.clone())));
            if next.is_some() {
                front.set(next);
            }
        });
    }

    /// Open a file, or a folder and the paper in it.
    pub fn open(self: &Rc<Self>, path: &Path) {
        if path.is_dir() {
            self.open_folder(path);
        } else if path.extension().is_some_and(|extension| extension == "lean") {
            self.folder.set(root_of(path).or_else(|| path.parent().map(Path::to_path_buf)));
            self.lean.open(path);
        } else if explorer::is_pdf(path) {
            // The folder of the file is none of our business.
            self.explorer_open.set(false);
            self.open_reference(path);
        } else {
            self.folder.set(path.parent().map(Path::to_path_buf));
            self.open_paper(path);
        }
    }

    /// Open a PDF for reading, or bring it to the front.
    pub fn open_reference(self: &Rc<Self>, path: &Path) {
        self.trouble.set(None);
        let is_it = |one: &&Rc<Reference>| reader::is_same(&one.path, path);
        let known = self.references.with_untracked(|all| all.iter().find(is_it).cloned());
        if let Some(known) = &known {
            // It may have changed since.
            known.load();
        }
        let reference = known.unwrap_or_else(|| {
            let reference = Reference::open(self.scope, self.desk.clone(), path);
            self.references.update(|all| all.push(reference.clone()));
            reference
        });
        self.panes.source.set(true);
        self.panes.front.set(Some(reference.path.clone()));
        // Its pages may have to be laid out first.
        Timer::next_frame(move || reference.reader.focus());
    }

    fn close_reference(&self, path: &Path) {
        let all = self.references.get_untracked();
        let Some(at) = all.iter().position(|one| one.path == path) else { return };
        all[at].close();
        let next = all.get(at + 1).or_else(|| all.get(at.checked_sub(1)?)).map(|one| one.path.clone());
        Effect::batch(|| {
            if self.panes.front.with_untracked(|front| front.as_deref() == Some(path)) {
                self.panes.front.set(next);
            }
            self.references.update(|all| {
                all.remove(at);
            });
        });
    }

    /// The reference in front.
    fn reference(&self) -> Option<Rc<Reference>> {
        let front = self.panes.front.get()?;
        self.references.with(|all| all.iter().find(|one| one.path == front).cloned())
    }

    pub fn open_folder(self: &Rc<Self>, folder: &Path) {
        self.explorer_open.set(true);
        self.folder.set(Some(folder.to_path_buf()));
        self.trouble.set(None);
        if let Some(paper) = project::main_file(folder) {
            self.open_paper(&paper);
        }
    }

    pub fn open_paper(self: &Rc<Self>, path: &Path) {
        self.trouble.set(None);
        let loaded = self.sessions.with_untracked(|sessions| sessions.iter().any(|s| s.paper.path == path));
        if !loaded {
            match self
                .scope
                .enter(|| Session::open(self.state.clone(), path, self.panes, self.desk.clone(), &self.lean))
            {
                Ok(session) => {
                    let (shell, asked) = (self.clone(), session.conversation.quit_asked);
                    self.scope.create_effect(move |before: Option<()>| {
                        asked.track();
                        if before.is_some() {
                            Effect::untrack(|| shell.quit());
                        }
                    });
                    self.sessions.update(|sessions| sessions.push(session));
                }
                Err(error) => return self.trouble.set(Some(error.to_string())),
            }
        }
        self.active.set(Some(path.to_path_buf()));
        self.panes.front.set(None);
    }

    fn session(&self) -> Option<Rc<Session>> {
        let active = self.active.get();
        self.sessions.with(|sessions| sessions.iter().find(|s| Some(&s.paper.path) == active.as_ref()).cloned())
    }

    /// The file in front.
    fn file(&self) -> Option<Rc<OpenFile>> {
        match self.lean.front_file() {
            Some(lean) => Some(lean.file.clone()),
            None => Some((**self.session()?.paper).clone()),
        }
    }

    /// Act on a key that nothing wanted. What fills the screen gets every one,
    /// so that Escape always leaves it. Otherwise the paper in front is searched
    /// or enlarged, whatever was clicked last.
    fn unclaimed(self: &Rc<Self>, cx: &mut EventCx, pressed: &KeyboardEvent) -> EventPropagation {
        if let Some(reader) = self.desk.stage.get_untracked() {
            return reader.take_key(cx, pressed);
        }
        let is_ours = match &pressed.key {
            Key::Named(NamedKey::F3 | NamedKey::F11) => true,
            Key::Character(key) => pressed.modifiers == Modifiers::CONTROL && key.eq_ignore_ascii_case("f"),
            _ => false,
        };
        let front = || match self.reference().filter(|_| self.panes.source.get()) {
            Some(reference) => Some(reference.reader.clone()),
            None => Some(self.session()?.viewer.reader.clone()),
        };
        match Effect::untrack(front).filter(|_| is_ours) {
            Some(reader) => reader.take_key(cx, pressed),
            None => EventPropagation::Continue,
        }
    }

    /// Act on a key of the whole window. Returns whether it was one.
    fn shortcut(self: &Rc<Self>, pressed: &KeyboardEvent) -> bool {
        let Key::Character(key) = &pressed.key else { return false };
        if pressed.modifiers != Modifiers::CONTROL {
            return false;
        }
        let key = key.to_lowercase();
        // What fills the screen covers the panes.
        if self.desk.stage.with_untracked(Option::is_some) && !matches!(key.as_str(), "q" | "s") {
            return matches!(key.as_str(), "b" | "e" | "i" | "j" | "o");
        }
        match key.as_str() {
            "o" => explorer::choose_pdf(self),
            "b" => self.explorer_open.update(|open| *open = !*open),
            "e" => self.panes.source.update(|open| *open = !*open),
            "i" => self.lean.info.open.update(|open| *open = !*open),
            "j" => self.panes.dock.update(|open| *open = !*open),
            "q" => self.quit(),
            "s" => {
                if let Some(file) = Effect::untrack(|| self.file()) {
                    file.save();
                }
            }
            _ => return false,
        }
        true
    }

    /// Save everything. If something cannot be saved, show it and keep the
    /// window open, unless this was said a moment ago.
    fn may_close(self: &Rc<Self>) -> bool {
        const PATIENCE: Duration = Duration::from_secs(6);
        const WARNING: &str = "Your last changes are not saved. Close the window again to discard them.";
        let sessions = self.sessions.get_untracked();
        sessions.iter().for_each(|session| session.viewer.reader.save_place());
        self.references.with_untracked(|all| all.iter().for_each(|reference| reference.reader.save_place()));
        let papers: Vec<_> = sessions.iter().filter(|session| !session.paper.save_before_closing()).collect();
        let files = self.lean.files.get_untracked();
        let files: Vec<_> = files.iter().filter(|lean| !lean.file.save_before_closing()).collect();
        if (papers.is_empty() && files.is_empty()) || self.warned.replace(true) {
            return true;
        }
        self.panes.source.set(true);
        // Bring up what stands in the way.
        if let Some(session) = papers.first() {
            self.active.set(Some(session.paper.path.clone()));
            self.panes.front.set(None);
            session.paper.save();
        } else if let Some(lean) = files.first() {
            self.panes.front.set(Some(lean.file.path.clone()));
            lean.file.save();
        }
        match Effect::untrack(|| self.session()) {
            Some(session) => session.tell(WARNING),
            None => self.trouble.set(Some(WARNING.into())),
        }
        let shell = self.clone();
        Timer::after(PATIENCE, move || shell.warned.set(false));
        false
    }

    /// End this application and Lemma with it. Closing the window leaves Lemma
    /// to finish what it is doing; this does not.
    fn quit(self: &Rc<Self>) {
        if self.quitting.get_untracked() || !self.may_close() {
            return;
        }
        let set = |shell: &Self, quitting: bool| {
            shell.quitting.set(quitting);
            for session in shell.sessions.get_untracked().iter() {
                session.conversation.set_quitting(quitting);
                session.paper.set_quitting(quitting);
            }
        };
        set(self, true);
        let shell = self.clone();
        let ended = self.scope.create_sender(move |()| {
            // Something may have been typed while Lemma ended.
            if shell.may_close() {
                shell.lean.stop();
                Application::quit();
            } else {
                set(&shell, false);
            }
        });
        link::quit_lemma(self.state.clone(), ended);
    }

    /// The width beside the explorer, less the gap between its two columns.
    fn columns(&self) -> f64 {
        let explorer = if self.explorer_open.get() { self.explorer_width.get() + theme::GAP } else { 0.0 };
        (self.body.get().width - explorer - 3.0 * theme::GAP).max(2.0 * MIN_COLUMN)
    }

    fn pages_width(&self) -> f64 {
        let columns = self.columns();
        (columns * self.pages_share.get()).clamp(MIN_COLUMN, columns - MIN_COLUMN).round()
    }

    /// The width of the working area.
    fn work_width(&self) -> f64 {
        if self.has_paper() {
            return self.columns() - self.pages_width();
        }
        let explorer = if self.explorer_open.get() { self.explorer_width.get() + theme::GAP } else { 0.0 };
        self.body.get().width - explorer - 2.0 * theme::GAP
    }

    fn lemma_height(&self) -> f64 {
        let rows = self.body.get().height - theme::GAP;
        if !self.is_beside_paper() {
            return fit(rows * self.lemma_share.get(), MIN_ROW, rows);
        }
        if !self.panes.dock.get() {
            return theme::PANE_HEADER + 2.0;
        }
        let below = self.info_shows() && self.placement() == Placement::Below;
        let above = if below { 2.0 * MIN_ROW + theme::GAP } else { MIN_ROW };
        (rows * self.dock_share.get()).min(rows - above).max(MIN_ROW).round()
    }

    /// The height that source and InfoView share when one is below the other.
    fn rows_beside_lemma(&self) -> f64 {
        let lemma = if self.has_paper() { self.lemma_height() + theme::GAP } else { 0.0 };
        self.body.get().height - lemma - theme::GAP
    }

    fn info_height(&self) -> f64 {
        let room = self.rows_beside_lemma();
        fit(room * self.info_rows.get(), MIN_ROW, room)
    }

    fn info_width(&self) -> f64 {
        let room = self.work_width() - theme::GAP;
        fit(room * self.info_columns.get(), MIN_INFO, room)
    }

    // What is shown

    fn has_paper(&self) -> bool {
        self.active.with(Option::is_some)
    }

    /// Whether a Lean file or a reference is in front of the paper's source.
    fn is_beside_paper(&self) -> bool {
        self.panes.front.with(Option::is_some)
    }

    fn is_lean(&self) -> bool {
        self.is_beside_paper() && self.reference().is_none()
    }

    fn source_shows(&self) -> bool {
        // Without a paper there would be nothing else.
        self.is_beside_paper() && !self.has_paper() || self.has_paper() && self.panes.source.get()
    }

    fn is_empty(&self) -> bool {
        !self.has_paper() && !self.is_beside_paper()
    }

    fn info_shows(&self) -> bool {
        self.is_lean() && self.source_shows() && self.lean.info.open.get()
    }

    /// Where InfoView is: below the source while a paper takes the right side.
    fn placement(&self) -> Placement {
        let default = if self.has_paper() { Placement::Below } else { Placement::Right };
        self.lean.info.placement.get().unwrap_or(default)
    }
}

/// A size that leaves both sides of a divided space at least `least`, or half
/// when there is not that much.
fn fit(size: f64, least: f64, room: f64) -> f64 {
    size.clamp(least.min(room / 2.0).max(0.0), (room - least).max(room / 2.0).max(0.0)).round()
}

pub fn view(shell: Rc<Shell>) -> impl IntoView {
    let (closing, keys, resized, focused) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
    let unclaimed = shell.clone();
    let size = shell.lean.window;
    Stack::vertical()
        .children((title_bar(&shell), body(&shell), status_bar(&shell), resize_edges(&shell), stage(&shell)))
        .on_event_cont(listener::WindowCloseRequested, move |cx, _| {
            if closing.may_close() {
                closing.lean.stop();
            } else {
                cx.prevent_default();
            }
        })
        .on_event_cont(listener::LayoutChanged, move |_, e| size.set(e.new_box.size()))
        .on_event_cont(listener::WindowMaximizeChanged, move |_, maximized| resized.maximized.set(*maximized))
        .on_event_cont(listener::WindowGainedFocus, move |_, _| focused.files_changed.notify())
        // On the way down, since Floem's editor keeps every key it is given.
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, e| if keys.shortcut(&e.event) { EventPropagation::Stop } else { EventPropagation::Continue },
        )
        .on_event(listener::KeyDown, move |cx, e| unclaimed.unclaimed(cx, &e.event))
        .style(|s| {
            s.size_full()
                .background(theme::BASE)
                .color(theme::TEXT)
                .font_family(theme::SANS.to_owned())
                .font_size(13.0)
                .set(floem::style::Selectable, false)
        })
}

/// The paper that fills the screen, over everything else.
fn stage(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let stage = shell.desk.stage;
    let before = Rc::new(Cell::new(None::<(bool, Option<Rect>)>));
    Effect::new(move |was: Option<bool>| {
        let is_full = stage.with(Option::is_some);
        if is_full == was.unwrap_or(false) {
            return is_full;
        }
        let window = Window::current();
        if is_full {
            // Cover the screen. Floem cannot ask the system for it.
            let Some(screen) = window.monitor_bounds() else { return is_full };
            let is_maximized = window.is_maximized();
            before.set(Some((is_maximized, window.outer_bounds().filter(|_| !is_maximized))));
            if !is_maximized {
                window.set_outer_bounds(screen);
                return is_full;
            }
            // A maximized window too has a size to go back to. It shows once
            // the system has put the window back.
            window.set_maximized(false);
            let before = before.clone();
            Timer::after(Duration::from_millis(40), move || {
                if stage.with_untracked(Option::is_some) {
                    before.set(Some((true, window.outer_bounds())));
                    window.set_outer_bounds(screen);
                }
            });
        } else if let Some((maximized, bounds)) = before.take() {
            if let Some(bounds) = bounds {
                window.set_outer_bounds(bounds);
            }
            if maximized {
                window.set_maximized(true);
            }
        }
        is_full
    });
    Stack::new()
        .children(move || maybe(stage.get().map(|reader| reader::full_view(&reader))))
        .style(move |s| s.absolute().inset(0.0).size_full().apply_if(stage.with(Option::is_none), |s| s.hide()))
}

fn title_bar(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let folder = shell.folder;
    let explorer = shell.explorer_open;
    let maximized = shell.maximized;
    let titled = shell.clone();
    let name = text(move || match folder.get() {
        Some(folder) => explorer::folder_name(&folder),
        None => titled.reference().map_or_else(|| "eXposition".into(), |reference| reference.name.clone()),
    });
    let sign = icon_of(
        move || if folder.with(Option::is_some) { icon::FOLDER_OPEN } else { icon::BOOK_OPEN },
        15.0,
        || theme::MUTED,
    );
    let choose = shell.clone();
    let quitting = shell.quitting;
    let quit = {
        let shell = shell.clone();
        let label = move || if quitting.get() { "Quitting…" } else { "Quit eXposition" }.into();
        button(None, label, Emphasis::Quiet, move || !quitting.get(), move || shell.quit())
    };
    DragWindowArea::new()
        .children(
            Stack::horizontal()
                .children((
                    Svg::new(include_str!("../assets/mark.svg"))
                        .style(|s| s.size(23.0, 21.0).color(theme::SUBTLE).margin_right(14.0).flex_shrink(0.0)),
                    sign,
                    name.style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis()),
                    spacer(),
                    icon_button(icon::BOOK_OPEN, "Open a PDF to read (Ctrl+O)", move || explorer::choose_pdf(&choose)),
                    icon_button(icon::PANEL_LEFT, "Show or hide the files (Ctrl+B)", move || {
                        explorer.update(|open| *open = !*open)
                    }),
                    Empty::new().style(|s| s.width(4.0)),
                ))
                .style(|s| s.gap(7.0).items_center().flex_grow(1.0).min_width(0.0).height_full().padding_left(15.0)),
        )
        .children((
            with_tip(quit, "Stop Lemma and close the window (Ctrl+Q)"),
            Empty::new().style(|s| s.width(6.0).flex_shrink(0.0)),
            caption_button(|| icon::MINUS, "Minimize", false, || Window::current().set_minimized(true)),
            caption_button(
                move || if maximized.get() { icon::COPY } else { icon::SQUARE },
                "Maximize or restore",
                false,
                || Window::current().toggle_maximized(),
            ),
            caption_button(|| icon::X, "Close", true, || Window::current().request_close()),
        ))
        .style(|s| s.flex_row().width_full().height(theme::TITLE_BAR).flex_shrink(0.0).items_center())
}

fn caption_button(
    svg: impl Fn() -> &'static str + 'static,
    name: &'static str,
    closes: bool,
    action: impl Fn() + 'static,
) -> impl IntoView {
    Button::new()
        .children(icon_of(svg, 15.0, || theme::MUTED))
        .on_click(move |_| action())
        .accessible_label(name)
        .style(move |s| {
            s.width(46.0)
                .height_full()
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .hover(|s| s.background(if closes { theme::DANGER_SOLID } else { theme::HOVER }))
        })
}

fn body(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let explorer = {
        let open = shell.explorer_open;
        let width = shell.explorer_width;
        Stack::horizontal()
            .children((
                Stack::new()
                    .children(explorer::view(shell.clone()))
                    .style(move |s| s.sheet(theme::PLANE).height_full().width(width.get()).flex_shrink(0.0)),
                splitter(Axis::Horizontal, "Resize the file list", move |by| {
                    width.update(|width| *width = (*width + by).clamp(EXPLORER.0, EXPLORER.1));
                }),
            ))
            .style(move |s| s.height_full().flex_shrink(0.0).apply_if(!open.get(), |s| s.hide()))
    };
    let sessions = shell.sessions;
    let shows = {
        let shell = shell.clone();
        move || shell.has_paper()
    };
    let columns = {
        let (shell, shows) = (shell.clone(), shows.clone());
        let columns = splitter(Axis::Horizontal, "Resize the pages", move |by| {
            shell.pages_share.set(((shell.pages_width() - by) / shell.columns()).clamp(0.1, 0.9));
        });
        Stack::new().children(columns).style(move |s| s.height_full().flex_shrink(0.0).apply_if(!shows(), |s| s.hide()))
    };
    let pages = {
        let (shell, active) = (shell.clone(), shell.active);
        Stack::new()
            .keyed_children(
                move || sessions.get(),
                |session| session.paper.path.clone(),
                move |session| {
                    let path = session.paper.path.clone();
                    let (visible, own) = (session.viewer.reader.visible, path.clone());
                    Effect::new(move |_| visible.set(active.with(|active| active.as_ref() == Some(&own))));
                    Stack::new().children(manuscript::view(session)).style(move |s| {
                        s.size_full().apply_if(active.with(|active| active.as_ref() != Some(&path)), |s| s.hide())
                    })
                },
            )
            .style(move |s| {
                let s = s.sheet(theme::SUNKEN).height_full().width(shell.pages_width()).flex_shrink(0.0);
                s.apply_if(!shows(), |s| s.hide())
            })
    };
    let size = shell.body;
    Stack::horizontal()
        .children((explorer, work(shell), columns, pages))
        .on_event_cont(listener::LayoutChanged, move |_, e| size.set(e.new_box.size()))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(theme::GAP))
}

/// Source, InfoView and Lemma. Each file and each paper keeps its own views,
/// so that going from one to another changes nothing in them.
fn work(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let sessions = shell.sessions;
    let (active, front) = (shell.active, shell.panes.front);
    let open = {
        let shell = shell.clone();
        Memo::new(move |_| shell.source_shows())
    };
    let papers = Stack::new()
        .keyed_children(
            move || sessions.get(),
            |session| session.paper.path.clone(),
            move |session| {
                let path = session.paper.path.clone();
                let shown = Memo::new(move |_| {
                    open.get() && front.with(Option::is_none) && active.with(|active| active.as_ref() == Some(&path))
                });
                Stack::new()
                    .children(source::view(session, shown))
                    .style(move |s| s.size_full().apply_if(!shown.get(), |s| s.hide()))
            },
        )
        .style(move |s| s.size_full().apply_if(front.with(Option::is_some), |s| s.hide()));
    let files = shell.lean.files;
    let files = Stack::new()
        .keyed_children(
            move || files.get(),
            |lean| lean.file.path.clone(),
            move |lean| {
                let path = lean.file.path.clone();
                let shown = Memo::new(move |_| open.get() && front.with(|front| front.as_ref() == Some(&path)));
                Stack::new()
                    .children(lean_editor::view(lean, shown))
                    .style(move |s| s.size_full().apply_if(!shown.get(), |s| s.hide()))
            },
        )
        .style({
            let shell = shell.clone();
            move |s| s.size_full().apply_if(!shell.is_lean(), |s| s.hide())
        });
    let all = shell.references;
    let references = Stack::new()
        .keyed_children(
            move || all.get(),
            Rc::as_ptr,
            move |reference| {
                let path = reference.path.clone();
                let shown = Memo::new(move |_| open.get() && front.with(|front| front.as_ref() == Some(&path)));
                let visible = reference.reader.visible;
                Effect::new(move |_| visible.set(shown.get()));
                Stack::new()
                    .children(reference_view(&reference))
                    .style(move |s| s.size_full().apply_if(!shown.get(), |s| s.hide()))
            },
        )
        .style({
            let shell = shell.clone();
            move |s| s.size_full().apply_if(shell.reference().is_none(), |s| s.hide())
        });
    let source = {
        let shell = shell.clone();
        let views = Stack::new()
            .children((papers, files, references))
            .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
        Stack::vertical().children((tabs(&shell), views)).style(move |s| {
            let s = s.sheet(theme::SURFACE).flex_grow(1.0).flex_basis(0.0);
            s.apply_if(!shell.source_shows(), |s| s.hide())
        })
    };
    let between = |axis: Axis| {
        let (shell, shown) = (shell.clone(), shell.clone());
        let moved = move |by: f64| match axis {
            Axis::Vertical => shell.info_rows.set((shell.info_height() - by) / shell.rows_beside_lemma().max(1.0)),
            Axis::Horizontal => shell.info_columns.set((shell.info_width() - by) / shell.work_width().max(1.0)),
        };
        let place = if axis == Axis::Vertical { Placement::Below } else { Placement::Right };
        Stack::new().children(splitter(axis, "Resize InfoView", moved)).style(move |s| {
            let s = if axis == Axis::Vertical { s.width_full() } else { s.height_full() };
            s.flex_shrink(0.0).apply_if(!shown.info_shows() || shown.placement() != place, |s| s.hide())
        })
    };
    let info = {
        let (shell, placed) = (shell.clone(), shell.clone());
        let placement = Memo::new(move |_| placed.placement());
        Stack::new().children(infoview::view(shell.lean.clone(), placement)).style(move |s| {
            let s = s.sheet(theme::PLANE).flex_shrink(0.0);
            let s = match shell.placement() {
                Placement::Below => s.width_full().height(shell.info_height()),
                Placement::Right => s.height_full().width(shell.info_width()),
            };
            s.apply_if(!shell.info_shows(), |s| s.hide())
        })
    };
    let source = {
        let shell = shell.clone();
        Stack::new().children((source, between(Axis::Vertical), between(Axis::Horizontal), info)).style(move |s| {
            let s = s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0);
            let s = if shell.placement() == Placement::Right { s.flex_row() } else { s.flex_col() };
            s.apply_if(!shell.source_shows(), |s| s.hide())
        })
    };
    let rows = {
        let (shell, shown) = (shell.clone(), shell.clone());
        let rows = splitter(Axis::Vertical, "Resize Lemma", move |by| {
            let height = (shell.body.get_untracked().height - theme::GAP).max(1.0);
            let share = if shell.is_beside_paper() { shell.dock_share } else { shell.lemma_share };
            if !lemma::is_folded(shell.panes) {
                share.set(((shell.lemma_height() - by) / height).clamp(0.1, 0.9));
            }
        });
        Stack::new().children(rows).style(move |s| {
            s.width_full().flex_shrink(0.0).apply_if(!shown.has_paper() || !shown.source_shows(), |s| s.hide())
        })
    };
    let lemma = {
        let shell = shell.clone();
        Stack::new()
            .keyed_children(
                move || sessions.get(),
                |session| session.paper.path.clone(),
                move |session| {
                    let path = session.paper.path.clone();
                    Stack::new().children(lemma::view(session)).style(move |s| {
                        s.size_full().apply_if(active.with(|active| active.as_ref() != Some(&path)), |s| s.hide())
                    })
                },
            )
            .style(move |s| {
                let s = s.sheet(theme::PLANE).width_full().apply_if(!shell.has_paper(), |s| s.hide());
                if shell.source_shows() {
                    s.height(shell.lemma_height()).flex_shrink(0.0)
                } else {
                    s.flex_grow(1.0).flex_basis(0.0)
                }
            })
    };
    Stack::vertical()
        .children((source, rows, lemma, nothing_open(shell)))
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full())
}

/// What to begin with, when nothing is open.
fn nothing_open(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (shown, pdf, folder) = (shell.clone(), shell.clone(), shell.clone());
    Stack::vertical()
        .children((
            Label::new("Open a PDF to read, or a folder to write in.").style(|s| s.color(theme::MUTED)),
            Stack::horizontal()
                .children((
                    button(
                        Some(icon::BOOK_OPEN),
                        || "Open a PDF".into(),
                        Emphasis::Plain,
                        || true,
                        move || explorer::choose_pdf(&pdf),
                    ),
                    button(
                        Some(icon::FOLDER_OPEN),
                        || "Open a folder".into(),
                        Emphasis::Plain,
                        || true,
                        move || explorer::choose_folder(&folder),
                    ),
                ))
                .style(|s| s.gap(8.0)),
        ))
        .style(move |s| {
            s.sheet(theme::SURFACE)
                .width_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .gap(14.0)
                .items_center()
                .justify_center()
                .apply_if(!shown.is_empty(), |s| s.hide())
        })
}

/// The open files: the paper, and the Lean files and references beside it.
fn tabs(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (sessions, active, front) = (shell.sessions, shell.active, shell.panes.front);
    // How wide the row is, the names in it, and the part of them that is seen.
    let (width, room) = (RwSignal::new(600.0), RwSignal::new(0.0));
    let names = [RwSignal::new(0.0), RwSignal::new(0.0)];
    let papers = Stack::horizontal()
        .keyed_children(
            move || sessions.get(),
            |session| session.paper.path.clone(),
            move |session| {
                let path = session.paper.path.clone();
                let is_front = move || front.with(Option::is_none);
                let dot = Some(saved_dot(&session.paper));
                let tab = tab(&session.paper.name, dot, is_front, room, move || front.set(None), None::<fn()>);
                Stack::new().children(tab).style(move |s| {
                    let s = s.height_full().flex_shrink(0.0);
                    s.apply_if(active.with(|active| active.as_ref() != Some(&path)), |s| s.hide())
                })
            },
        )
        .on_event_cont(listener::LayoutChanged, move |_, e| names[0].set(e.new_box.width()))
        .style(|s| s.height_full().flex_shrink(0.0));
    let lean = shell.lean.clone();
    let files = lean.files;
    let files = Stack::horizontal()
        .keyed_children(
            move || files.get(),
            |lean| lean.file.path.clone(),
            move |file: Rc<LeanFile>| {
                let path = file.file.path.clone();
                let (shown, chosen, closed) = (path.clone(), path.clone(), path);
                let lean = lean.clone();
                let view = file.view.clone();
                let choose = move || {
                    front.set(Some(chosen.clone()));
                    view.focus();
                };
                let is_front = move || front.with(|front| front.as_ref() == Some(&shown));
                let dot = Some(saved_dot(&file.file));
                tab(&file.file.name, dot, is_front, room, choose, Some(move || lean.close(&closed)))
            },
        )
        .style(|s| s.height_full().flex_shrink(0.0));
    let all = shell.references;
    let closing = shell.clone();
    let references = Stack::horizontal()
        .keyed_children(
            move || all.get(),
            Rc::as_ptr,
            move |reference: Rc<Reference>| {
                let (path, shell) = (reference.path.clone(), closing.clone());
                let (shown, chosen) = (path.clone(), path.clone());
                let reader = reference.reader.clone();
                let choose = move || {
                    front.set(Some(chosen.clone()));
                    let reader = reader.clone();
                    Timer::next_frame(move || reader.focus());
                };
                let is_front = move || front.with(|front| front.as_ref() == Some(&shown));
                tab(&reference.name, None, is_front, room, choose, Some(move || shell.close_reference(&path)))
            },
        )
        .style(|s| s.height_full().flex_shrink(0.0));
    let files = Stack::horizontal()
        .children((files, references))
        .on_event_cont(listener::LayoutChanged, move |_, e| names[1].set(e.new_box.width()))
        .style(|s| s.height_full().flex_shrink(0.0));
    // More names than fit are scrolled, and the one in front comes into view.
    let files = Scroll::new(files)
        .scroll_style(|s| s.hide_bars(true).vertical_scroll_as_horizontal(true))
        .on_event_cont(listener::LayoutChanged, move |_, e| room.set(e.new_box.width()))
        .style(|s| s.height_full().min_width(0.0).flex_shrink(1.0));
    let (open, info, trail) = (shell.panes.source, shell.lean.info.open, shell.lean.trail);
    let (paper, lean) = (shell.clone(), shell.lean.clone());
    let (with_trail, with_info) = (shell.clone(), shell.clone());
    // The controls of the reference in front. A paper by someone else needs no
    // header of its own. What is in its menu too makes way for the names.
    let left = move || width.get() - names[0].get() - names[1].get() + 130.0;
    let controls = Stack::horizontal()
        .keyed_children(
            move || all.get(),
            Rc::as_ptr,
            move |reference: Rc<Reference>| {
                let path = reference.path.clone();
                let keys = reference.reader.clone();
                Stack::new()
                    .children(reader::controls(&reference.reader, left))
                    .on_event(listener::KeyDown, move |cx, e| keys.on_key(cx, &e.event))
                    .style(move |s| s.apply_if(front.with(|front| front.as_ref() != Some(&path)), |s| s.hide()))
            },
        )
        .style(|s| s.flex_shrink(0.0));
    let back = icon_button(icon::ARROW_LEFT, "Back to where you came from (Alt+Left)", move || lean.go_back());
    let back = Stack::new()
        .children(back)
        .style(move |s| s.apply_if(!with_trail.is_lean() || trail.with(Vec::is_empty), |s| s.hide()));
    let show_info = icon_button(icon::INFO, "Show InfoView (Ctrl+I)", move || info.set(true));
    let show_info =
        Stack::new().children(show_info).style(move |s| s.apply_if(!with_info.is_lean() || info.get(), |s| s.hide()));
    let hide = icon_button(icon::X, "Hide the source (Ctrl+E)", move || open.set(false));
    let hide = Stack::new().children(hide).style(move |s| s.apply_if(!paper.has_paper(), |s| s.hide()));
    let row = Stack::horizontal().children((papers, files, spacer(), back, show_info, controls, hide));
    row.on_event_cont(listener::LayoutChanged, move |_, e| width.set(e.new_box.width())).style(|s| {
        s.height(theme::PANE_HEADER)
            .width_full()
            .flex_shrink(0.0)
            .padding_left(6.0)
            .padding_right(6.0)
            .items_center()
            .border_bottom(1.0)
            .border_color(theme::BORDER_SUBTLE)
    })
}

/// The dot that tells what is not on disk yet.
fn saved_dot(file: &Rc<OpenFile>) -> AnyView {
    let state = file.save_state;
    let dot = Empty::new().style(move |s| {
        let color = match state.get() {
            SaveState::Saved => Color::TRANSPARENT,
            SaveState::Unsaved => theme::SUBTLE,
            _ => theme::DANGER.text,
        };
        s.size(8.0, 8.0).border_radius(4.0).flex_shrink(0.0).background(color)
    });
    dot.into_any()
}

/// One open file.
fn tab<F: Fn() -> bool + 'static, G: Fn() + 'static, H: Fn() + 'static>(
    name: &str,
    dot: Option<AnyView>,
    is_front: F,
    room: RwSignal<f64>,
    choose: G,
    close: Option<H>,
) -> impl IntoView + use<F, G, H> {
    let is_front = Memo::new(move |_| is_front());
    let name = name.to_owned();
    let label = press_button()
        .children((
            file_icon(&name),
            Label::new(name.clone())
                .style(|s| s.semibold().font_size(13.0).min_width(0.0).max_width(220.0).text_ellipsis()),
        ))
        .children(maybe(dot))
        .on_click(move |_| choose())
        .accessible_label(name.clone())
        .style(move |s| {
            s.height_full()
                .min_width(0.0)
                .gap(8.0)
                .items_center()
                .color(if is_front.get() { theme::TEXT } else { theme::MUTED })
                .hover(|s| s.color(theme::TEXT))
                .focus_ring()
        });
    let close = close.map(|close| {
        press_button()
            .children(icon(icon::X, 13.0, || theme::SUBTLE))
            .on_click(move |_| close())
            .accessible_label(format!("Close {name}"))
            .style(|s| {
                s.size(20.0, 20.0)
                    .flex_shrink(0.0)
                    .items_center()
                    .justify_center()
                    .border_radius(5.0)
                    .hover(|s| s.background(theme::HOVER))
                    .focus_ring()
            })
    });
    let closes = close.is_some();
    let tab = Stack::horizontal().children(label).children(maybe(close));
    let id = tab.id();
    Effect::new(move |_| {
        room.track();
        if is_front.get() {
            Timer::next_frame(move || id.scroll_to(None));
        }
    });
    tab.style(move |s| {
        let line = if is_front.get() { theme::ACCENT_LINE.with_alpha(0.75) } else { Color::TRANSPARENT };
        s.height_full()
            .flex_shrink(0.0)
            .gap(2.0)
            .padding_left(12.0)
            .padding_right(if closes { 4.0 } else { 12.0 })
            .items_center()
            .border_bottom(2.0)
            .border_color(line)
    })
}

fn status_bar(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (state, saved, format, open, lean) =
        (shell.clone(), shell.clone(), shell.clone(), shell.clone(), shell.clone());
    let tone = {
        let shell = shell.clone();
        move || match shell.session().map(|s| s.paper.build_state.get()) {
            Some(BuildState::Failed(_)) => theme::WARNING.text,
            Some(BuildState::Built) => theme::SUCCESS.text,
            _ => theme::MUTED,
        }
    };
    let build = text(move || {
        let Some(session) = state.session() else { return String::new() };
        let paper = &session.paper;
        match paper.build_state.get() {
            BuildState::Built => format!("Built {}", paper.name),
            BuildState::Failed(errors) => {
                let count = errors.len();
                let pages = if paper.build.with(Option::is_some) { "pages stale" } else { "no pages" };
                format!("{}: {pages} · {count} {}", paper.name, if count == 1 { "error" } else { "errors" })
            }
            BuildState::NotBuilt => format!("Building {}", paper.name),
            BuildState::NoToolchain => "No LaTeX toolchain".into(),
        }
    });
    let took = {
        let shell = shell.clone();
        text(move || {
            let paper = shell.session().map(|s| s.paper.clone());
            let built = paper.filter(|paper| paper.build_state.get() == BuildState::Built);
            built
                .and_then(|paper| paper.build.get())
                .map_or_else(String::new, |build| format!("· {} ms", build.elapsed.as_millis()))
        })
    };
    let sign = {
        let shell = shell.clone();
        icon_of(
            move || match shell.session().map(|s| s.paper.build_state.get()) {
                Some(BuildState::Built) => icon::CIRCLE_CHECK,
                Some(BuildState::NotBuilt) | None => icon::LOADER,
                Some(BuildState::Failed(_) | BuildState::NoToolchain) => icon::CIRCLE_X,
            },
            14.0,
            tone.clone(),
        )
    };
    let saved = text(move || {
        match saved
            .file()
            .filter(|_| saved.reference().is_none())
            .filter(|file| !file.is_read_only())
            .map(|file| file.save_state.get())
        {
            None => "",
            Some(SaveState::Saved) => "Saved",
            Some(SaveState::Unsaved) => "Saving…",
            Some(_) => "Not saved",
        }
        .into()
    });
    let format = text(move || {
        if format.reference().is_some() {
            return "PDF · read-only".into();
        }
        let Some(file) = format.file() else { return String::new() };
        let ending = if file.line_ending == "\r\n" { "CRLF" } else { "LF" };
        let language = match format.lean.front_file() {
            Some(lean) => format!("Lean {}", lean.workspace.version.get()),
            None => "LaTeX".into(),
        };
        format!("UTF-8 · {ending} · {}", language.trim_end())
    });
    Stack::horizontal()
        .children((
            Stack::horizontal()
                .children((sign, build.style(move |s| s.color(tone()).medium()), took))
                .style(move |s| s.gap(4.0).items_center().apply_if(open.session().is_none(), |s| s.hide())),
            Stack::new()
                .children(infoview::summary(&shell.lean))
                .style(move |s| s.apply_if(!lean.is_lean(), |s| s.hide())),
            saved.style(|s| s.color(theme::SUBTLE)),
            spacer(),
            format,
            Label::new(concat!("eXposition Native ", env!("CARGO_PKG_VERSION"))),
        ))
        .style(|s| {
            s.width_full()
                .height(theme::STATUS_BAR)
                .flex_shrink(0.0)
                .gap(12.0)
                .padding_horiz(14.0)
                .items_center()
                .font_size(12.0)
                .color(theme::MUTED)
        })
}

/// A window without the system's frame is resized by its own edges.
fn resize_edges(shell: &Rc<Shell>) -> impl IntoView + use<> {
    use ResizeDirection::*;
    let maximized = shell.maximized;
    let edges = [North, South, West, East, NorthWest, NorthEast, SouthWest, SouthEast].map(|direction| {
        DragResizeWindowArea::new(direction).style(move |s| {
            const EDGE: f64 = 4.0;
            const CORNER: f64 = 10.0;
            let s = s.absolute().apply_if(maximized.get(), |s| s.hide());
            match direction {
                North => s.inset_top(0.0).inset_left(CORNER).inset_right(CORNER).height(EDGE),
                South => s.inset_bottom(0.0).inset_left(CORNER).inset_right(CORNER).height(EDGE),
                West => s.inset_left(0.0).inset_top(CORNER).inset_bottom(CORNER).width(EDGE),
                East => s.inset_right(0.0).inset_top(CORNER).inset_bottom(CORNER).width(EDGE),
                NorthWest => s.inset_left(0.0).inset_top(0.0).size(EDGE, EDGE),
                NorthEast => s.inset_right(0.0).inset_top(0.0).size(EDGE, EDGE),
                SouthWest => s.inset_left(0.0).inset_bottom(0.0).size(EDGE, EDGE),
                SouthEast => s.inset_right(0.0).inset_bottom(0.0).size(EDGE, EDGE),
            }
        })
    });
    Stack::new().children(edges.into_iter().collect::<Vec<_>>()).style(|s| s.absolute().size(0.0, 0.0))
}
