//! The window: its title bar, regions and status bar, and which paper is open.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::project;
use exposition_workspace::state::State;
use floem::Application;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::Size;
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use floem::window::ResizeDirection;

use crate::explorer;
use crate::link;
use crate::paper::{BuildState, SaveState};
use crate::session::Session;
use crate::theme::{self, StyleExt};
use crate::widgets::{Axis, Emphasis, button, icon, icon_button, icon_of, spacer, splitter, text, with_tip};
use crate::{lemma, manuscript, source};

const EXPLORER: (f64, f64) = (180.0, 420.0);
const MIN_COLUMN: f64 = 360.0;
const MIN_ROW: f64 = 120.0;

pub struct Shell {
    pub folder: RwSignal<Option<PathBuf>>,
    pub files_changed: Trigger,
    /// Every paper opened so far. One stays loaded, with its undo history and
    /// conversation, while another is shown.
    sessions: RwSignal<Vec<Rc<Session>>>,
    pub active: RwSignal<Option<PathBuf>>,
    pub trouble: RwSignal<Option<String>>,
    scope: Scope,
    /// What this application and Lemma share, generated files included.
    state: Arc<State>,
    /// Whether the researcher was just told that closing loses changes.
    warned: Cell<bool>,
    quitting: RwSignal<bool>,

    explorer_open: RwSignal<bool>,
    source_open: RwSignal<bool>,
    explorer_width: RwSignal<f64>,
    /// The share of the space beside the explorer that the pages take.
    pages_share: RwSignal<f64>,
    /// The share of the working area that Lemma takes below the source.
    lemma_share: RwSignal<f64>,
    body: RwSignal<Size>,
    maximized: RwSignal<bool>,
}

impl Shell {
    pub fn new(state: Arc<State>) -> Rc<Self> {
        let scope = Scope::current();
        Rc::new(Self {
            folder: scope.create_rw_signal(None),
            files_changed: scope.create_trigger(),
            sessions: scope.create_rw_signal(Vec::new()),
            active: scope.create_rw_signal(None),
            trouble: scope.create_rw_signal(None),
            scope,
            state,
            warned: Cell::new(false),
            quitting: scope.create_rw_signal(false),
            explorer_open: scope.create_rw_signal(true),
            source_open: scope.create_rw_signal(true),
            explorer_width: scope.create_rw_signal(228.0),
            pages_share: scope.create_rw_signal(0.5),
            lemma_share: scope.create_rw_signal(0.46),
            body: scope.create_rw_signal(Size::new(1424.0, 828.0)),
            maximized: scope.create_rw_signal(false),
        })
    }

    /// Open a file, or a folder and the paper in it.
    pub fn open(self: &Rc<Self>, path: &Path) {
        if path.is_dir() {
            self.open_folder(path);
        } else {
            self.folder.set(path.parent().map(Path::to_path_buf));
            self.open_paper(path);
        }
    }

    pub fn open_folder(self: &Rc<Self>, folder: &Path) {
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
            match self.scope.enter(|| Session::open(self.state.clone(), path, self.source_open)) {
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
    }

    fn session(&self) -> Option<Rc<Session>> {
        let active = self.active.get();
        self.sessions.with(|sessions| sessions.iter().find(|s| Some(&s.paper.path) == active.as_ref()).cloned())
    }

    /// Act on a key of the whole window. Returns whether it was one.
    fn shortcut(self: &Rc<Self>, pressed: &KeyboardEvent) -> bool {
        let Key::Character(key) = &pressed.key else { return false };
        if pressed.modifiers != Modifiers::CONTROL {
            return false;
        }
        match key.to_lowercase().as_str() {
            "b" => self.explorer_open.update(|open| *open = !*open),
            "e" => self.source_open.update(|open| *open = !*open),
            "q" => self.quit(),
            "s" => {
                if let Some(session) = Effect::untrack(|| self.session()) {
                    session.paper.save();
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
        let sessions = self.sessions.get_untracked();
        let unsaved: Vec<_> = sessions.iter().filter(|session| !session.paper.save_before_closing()).collect();
        let Some(session) = unsaved.first() else { return true };
        if self.warned.replace(true) {
            return true;
        }
        self.active.set(Some(session.paper.path.clone()));
        self.source_open.set(true);
        // Brings up what stands in the way.
        session.paper.save();
        session.tell("Your last changes are not saved. Close the window again to discard them.");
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

    fn lemma_height(&self) -> f64 {
        let rows = (self.body.get().height - theme::GAP).max(2.0 * MIN_ROW);
        (rows * self.lemma_share.get()).clamp(MIN_ROW, rows - MIN_ROW).round()
    }
}

pub fn view(shell: Rc<Shell>) -> impl IntoView {
    let (closing, keys, resized, focused) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
    Stack::vertical()
        .children((title_bar(&shell), body(&shell), status_bar(&shell), resize_edges(&shell)))
        .on_event_cont(listener::WindowCloseRequested, move |cx, _| {
            if !closing.may_close() {
                cx.prevent_default();
            }
        })
        .on_event_cont(listener::WindowMaximizeChanged, move |_, maximized| resized.maximized.set(*maximized))
        .on_event_cont(listener::WindowGainedFocus, move |_, _| focused.files_changed.notify())
        // On the way down, since Floem's editor keeps every key it is given.
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, e| if keys.shortcut(&e.event) { EventPropagation::Stop } else { EventPropagation::Continue },
        )
        .style(|s| {
            s.size_full()
                .background(theme::BASE)
                .color(theme::TEXT)
                .font_family(theme::SANS.to_owned())
                .font_size(13.0)
                .set(floem::style::Selectable, false)
        })
}

fn title_bar(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let folder = shell.folder;
    let explorer = shell.explorer_open;
    let maximized = shell.maximized;
    let name = text(move || folder.get().map(|f| explorer::folder_name(&f)).unwrap_or_else(|| "eXposition".into()));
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
                    icon(icon::FOLDER_OPEN, 15.0, || theme::MUTED),
                    name.style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis()),
                    spacer(),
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
    let views = {
        let shell = shell.clone();
        Stack::horizontal()
            .keyed_children(
                move || sessions.get(),
                |session| session.paper.path.clone(),
                move |session| session_view(&shell, session),
            )
            .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full())
    };
    let size = shell.body;
    Stack::horizontal()
        .children((explorer, views))
        .on_event_cont(listener::LayoutChanged, move |_, e| size.set(e.new_box.size()))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(theme::GAP))
}

fn session_view(shell: &Rc<Shell>, session: Rc<Session>) -> impl IntoView + use<> {
    let open = shell.source_open;
    let active = shell.active;
    let path = session.paper.path.clone();
    let source = Stack::new().children(source::view(session.clone())).style(move |s| {
        s.sheet(theme::SURFACE).width_full().flex_grow(1.0).flex_basis(0.0).apply_if(!open.get(), |s| s.hide())
    });
    let rows = {
        let shell = shell.clone();
        splitter(Axis::Vertical, "Resize Lemma", move |by| {
            let height = shell.body.get_untracked().height.max(1.0);
            shell.lemma_share.set(((shell.lemma_height() - by) / (height - theme::GAP)).clamp(0.1, 0.9));
        })
    };
    let rows =
        Stack::new().children(rows).style(move |s| s.width_full().flex_shrink(0.0).apply_if(!open.get(), |s| s.hide()));
    let lemma = {
        let shell = shell.clone();
        Stack::new().children(lemma::view(session.clone())).style(move |s| {
            let s = s.sheet(theme::PLANE).width_full();
            if open.get() { s.height(shell.lemma_height()).flex_shrink(0.0) } else { s.flex_grow(1.0).flex_basis(0.0) }
        })
    };
    let work = Stack::vertical()
        .children((source, rows, lemma))
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full());
    let columns = {
        let shell = shell.clone();
        splitter(Axis::Horizontal, "Resize the pages", move |by| {
            shell.pages_share.set(((shell.pages_width() - by) / shell.columns()).clamp(0.1, 0.9));
        })
    };
    let pages = {
        let shell = shell.clone();
        Stack::new()
            .children(manuscript::view(session))
            .style(move |s| s.sheet(theme::SUNKEN).height_full().width(shell.pages_width()).flex_shrink(0.0))
    };
    Stack::horizontal().children((work, columns, pages)).style(move |s| {
        s.size_full().min_width(0.0).apply_if(active.with(|active| active.as_ref() != Some(&path)), |s| s.hide())
    })
}

fn status_bar(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (state, saved, format, open) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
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
        match saved.session().map(|s| s.paper.save_state.get()) {
            None => "",
            Some(SaveState::Saved) => "Saved",
            Some(SaveState::Unsaved) => "Saving…",
            Some(_) => "Not saved",
        }
        .into()
    });
    let format = text(move || {
        let Some(session) = format.session() else { return String::new() };
        format!("UTF-8 · {} · LaTeX", if session.paper.line_ending == "\r\n" { "CRLF" } else { "LF" })
    });
    Stack::horizontal()
        .children((
            Stack::horizontal()
                .children((sign, build.style(move |s| s.color(tone()).medium()), took))
                .style(move |s| s.gap(4.0).items_center().apply_if(open.session().is_none(), |s| s.hide())),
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
