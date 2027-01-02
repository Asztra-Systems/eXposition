//! The frame of the window, which the system does not draw: the title bar with
//! its View menu, and the place on the screen. The edges and the three buttons
//! are those of `xvc-core`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use floem::AnyView;
use floem::kurbo::{Point, Rect};
use floem::prelude::*;

use crate::explorer;
use crate::menu::{self, Popup};
use crate::past::Past;
use crate::preferences::{Preferences, WindowPlace, reachable};
use crate::reader::{self, Reader};
use crate::shell::{Region, Shell};
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, icon, icon_button, icon_button_of, icon_of, maybe, press_button, spacer, text, toggle_button,
    with_live_tip, with_tip,
};

/// The place of the window, and what of it is remembered.
pub struct Frame {
    preferences: Rc<Preferences>,
    pub is_maximized: RwSignal<bool>,
    /// The reader that fills the screen.
    stage: RwSignal<Option<Rc<Reader>>>,
    /// Where the window goes back to when it is restored.
    normal: Cell<Option<Rect>>,
    saved: Cell<Option<WindowPlace>>,
    /// Tells a timer whether the window has moved on.
    turn: Cell<u64>,
    /// The open menu.
    pub popup: RwSignal<Option<Popup>>,
    /// The button that opened a menu last.
    pub beside: Cell<Rect>,
}

impl Frame {
    pub fn new(scope: Scope, preferences: Rc<Preferences>, stage: RwSignal<Option<Rc<Reader>>>) -> Rc<Self> {
        Rc::new(Self {
            preferences,
            is_maximized: scope.create_rw_signal(false),
            stage,
            normal: Cell::default(),
            saved: Cell::default(),
            turn: Cell::default(),
            popup: scope.create_rw_signal(None),
            beside: Cell::default(),
        })
    }

    /// Put the window where it was, if that can be reached.
    fn restore(self: &Rc<Self>) {
        let place = self.preferences.window();
        self.normal.set(place.map(|place| place.bounds()));
        self.saved.set(place);
        let window = Window::current();
        let Some(now) = window.outer_bounds() else { return };
        if let Some(screen) = window.monitor_bounds() {
            let bounds = reachable(place.map_or(now, |place| place.bounds()), screen);
            if bounds != now {
                window.set_outer_bounds(bounds);
            }
            self.normal.set(Some(bounds));
        }
        if place.is_some_and(|place| place.is_maximized) {
            window.set_maximized(true);
        }
    }

    /// Remember the place once the window has come to rest.
    fn note_soon(self: &Rc<Self>) {
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let frame = self.clone();
        Timer::after(Duration::from_millis(300), move || {
            if frame.turn.get() == turn {
                frame.note();
            }
        });
    }

    pub fn note(&self) {
        let window = Window::current();
        // Neither is a place to come back to.
        if self.stage.with_untracked(Option::is_some) || window.is_minimized() {
            return;
        }
        let is_maximized = window.is_maximized();
        if !is_maximized {
            self.normal.set(window.outer_bounds());
        }
        let place = self.normal.get().map(|bounds| WindowPlace::new(bounds, is_maximized));
        if let Some(place) = place.filter(|place| self.saved.replace(Some(*place)) != Some(*place)) {
            self.preferences.set_window(place);
        }
    }

    /// The upper left corner of the View menu, whose right edge is that of its
    /// button.
    pub fn below_view(width: f64) -> Point {
        let beside = 2.0 + 28.0 + 6.0 + QUIT + 6.0 + xvc_core::CAPTIONS;
        Point::new(width - beside - menu::WIDTH, theme::TITLE_BAR - 6.0)
    }
}

/// Follow the window: where it is, how large, and with which theme.
pub fn follow(root: impl IntoView + 'static, frame: Rc<Frame>) -> impl IntoView {
    let (moved, resized, maximized, start) = (frame.clone(), frame.clone(), frame.clone(), frame);
    Timer::next_frame(move || start.restore());
    Effect::new(|before| {
        let now = theme::appearance();
        if before.is_some_and(|before| before != now) {
            Window::current().set_theme(Some(system_theme(now)));
        }
        now
    });
    root.on_event_cont(listener::WindowMoved, move |_, _| moved.note_soon())
        .on_event_cont(listener::WindowResized, move |_, _| resized.note_soon())
        .on_event_cont(listener::WindowMaximizeChanged, move |_, is_maximized| {
            maximized.is_maximized.set(*is_maximized);
            maximized.note_soon();
        })
}

pub fn system_theme(appearance: theme::Appearance) -> floem::window::Theme {
    match appearance {
        theme::Appearance::Dark => floem::window::Theme::Dark,
        theme::Appearance::Light => floem::window::Theme::Light,
    }
}

/// Where a window has to be to cover this screen.
///
/// A driver for OpenGL can give a window that is exactly as large as its screen a way of its own to the monitor, and
/// then goes on showing the picture from before it grew. So this one is a little larger, by a line below the screen.
fn covering(screen: Rect) -> Rect {
    let line = if cfg!(windows) { 1.0 } else { 0.0 };
    Rect::new(screen.x0, screen.y0, screen.x1, screen.y1 + line)
}

/// The paper that fills the screen, over everything else.
pub fn stage(frame: &Rc<Frame>) -> impl IntoView + use<> {
    let stage = frame.stage;
    let before = Rc::new(Cell::new(None::<(bool, Option<Rect>)>));
    let noted = frame.clone();
    Effect::new(move |was: Option<bool>| {
        let is_full = stage.with(Option::is_some);
        if is_full == was.unwrap_or(false) {
            return is_full;
        }
        let window = Window::current();
        if is_full {
            // Floem cannot ask the system for it.
            let Some(screen) = window.monitor_bounds().map(covering) else { return is_full };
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
            noted.note_soon();
        }
        is_full
    });
    Stack::new()
        .children(move || maybe(stage.get().map(|reader| reader::full_view(&reader))))
        .style(move |s| s.absolute().inset(0.0).size_full().apply_if(stage.with(Option::is_none), |s| s.hide()))
}

pub fn title_bar(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let folder = shell.sources.folder;
    let (named, placed) = (shell.clone(), shell.clone());
    let name = text(move || match folder.get() {
        Some(folder) => explorer::folder_name(&folder),
        None => named.reference().map_or_else(|| "eXposition".into(), |reference| reference.name.clone()),
    });
    let sign = icon_of(
        move || if folder.with(Option::is_some) { icon::FOLDER_OPEN } else { icon::BOOK_OPEN },
        15.0,
        theme::muted,
    );
    let (starts, menu_of, no_folder) = (shell.clone(), shell.clone(), shell.clone());
    let name = press_button()
        .children((
            sign,
            name.style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis()),
            icon(icon::CHEVRON_DOWN, 13.0, theme::subtle),
        ))
        .accessible_label("Project");
    let place = name.id();
    let name = name
        .on_click(move |_| {
            let below = place.visual_rect();
            menu_of.project_menu(Point::new(below.x0, below.y1 + 4.0));
        })
        .style(|s| {
            s.height(30.0)
                .gap(7.0)
                .padding_horiz(8.0)
                .items_center()
                .border_radius(7.0)
                .min_width(0.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    let name = with_live_tip(name, move || match folder.get() {
        Some(folder) => folder.display().to_string(),
        None => placed.reference().map_or_else(String::new, |reference| reference.path.display().to_string()),
    })
    .style(move |s| s.min_width(0.0).apply_if(starts.is_start(), |s| s.hide()));
    // There is nothing to name yet.
    let title = Label::new("eXposition").style(move |s| {
        s.semibold().font_size(13.0).flex_shrink(0.0).padding_left(8.0).apply_if(!no_folder.is_start(), |s| s.hide())
    });
    let layout = shell.panes.layout;
    let [choose, files, lemma, lemma_on, pages, papers, papers_too, settings, settings_on, menu, quit_shell, history] =
        std::array::from_fn(|_| shell.clone());
    let files_on = shell.clone();
    // What changes the workspace is of no use while the history lies over it.
    let past = shell.past;
    let uncovered = move |view: AnyView| {
        Stack::new()
            .children(view)
            .style(move |s| s.flex_shrink(0.0).apply_if(past.with(Option::is_some), |s| s.hide()))
    };
    let quitting = shell.quitting;
    let quit = {
        let label = move || if quitting.get() { "Quitting…" } else { "Quit eXposition" }.into();
        button(None, label, Emphasis::Quiet, move || !quitting.get(), move || quit_shell.quit())
    };
    let panes = Stack::horizontal()
        .children((
            Stack::new()
                .children(toggle_button(
                    icon::PANEL_LEFT,
                    "the files",
                    "Ctrl+B",
                    move || files_on.shows(Region::Files),
                    move || files.toggle_files(),
                ))
                .style(move |s| s.apply_if(folder.with(Option::is_none), |s| s.hide())),
            Stack::new()
                .children(toggle_button(
                    icon::PANEL_BOTTOM,
                    "Lemma",
                    "Ctrl+J",
                    move || lemma_on.lemma_shows(),
                    move || lemma.toggle_dock(),
                ))
                // A paper by somebody else can be asked about as well.
                .style(move |s| s.apply_if(papers.is_start(), |s| s.hide())),
            Stack::new()
                .children(toggle_button(
                    icon::PANEL_RIGHT,
                    "the manuscript",
                    "Ctrl+M",
                    move || layout.with(|layout| layout.pages),
                    move || pages.toggle_pages(),
                ))
                .style(move |s| s.apply_if(!papers_too.has_paper(), |s| s.hide())),
        ))
        .style(|s| s.flex_shrink(0.0).items_center());
    let history = Stack::new()
        .children(live_history(past, move || history.toggle_history()))
        .style(move |s| s.flex_shrink(0.0).apply_if(folder.with(Option::is_none), |s| s.hide()));
    let view = button(None, || "View".into(), Emphasis::Quiet, || true, move || menu.toggle_menu());
    let gear = toggle_button(
        icon::SETTINGS,
        "Settings",
        "Ctrl+,",
        move || settings_on.panes.settings.get(),
        move || settings.toggle_settings(),
    );
    let gap = |width: f64| Empty::new().style(move |s| s.width(width).flex_shrink(0.0));
    DragWindowArea::new()
        .children(
            Stack::horizontal()
                .children((
                    Svg::new(include_str!("../assets/mark.svg"))
                        .style(|s| s.size(23.0, 21.0).color(theme::subtle()).margin_right(6.0).flex_shrink(0.0)),
                    name,
                    title,
                    spacer(),
                    history,
                    uncovered(
                        icon_button(icon::BOOK_OPEN, "Open a PDF to read (Ctrl+O)", move || {
                            explorer::choose_pdf(&choose);
                        })
                        .into_any(),
                    ),
                    uncovered(panes.into_any()),
                ))
                .style(|s| s.gap(7.0).items_center().flex_grow(1.0).min_width(0.0).height_full().padding_left(15.0)),
        )
        .children((
            gap(4.0),
            uncovered(view.style(|s| s.width(VIEW)).into_any()),
            gap(2.0),
            uncovered(gear.into_any()),
            gap(6.0),
            with_tip(quit, "Stop Lemma and close the window (Ctrl+Q)").style(|s| s.width(QUIT)),
            gap(6.0),
            xvc_core::caption_buttons(shell.frame.is_maximized),
        ))
        .style(|s| s.flex_row().width_full().height(theme::TITLE_BAR).flex_shrink(0.0).items_center())
}

/// Opens the history, or closes it.
fn live_history(past: RwSignal<Option<Rc<Past>>>, action: impl Fn() + 'static) -> impl IntoView {
    let is_open = Memo::new(move |_| past.with(Option::is_some));
    let name = move || if is_open.get() { "Close History (Esc)" } else { "History (Ctrl+Shift+H)" };
    icon_button_of(|| icon::HISTORY, name, action)
}

/// The widths of what stands right of the menu, which opens below its button.
const VIEW: f64 = 48.0;
const QUIT: f64 = 112.0;
