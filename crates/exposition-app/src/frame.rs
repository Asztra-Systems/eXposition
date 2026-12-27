//! The frame of the window, which the system does not draw: the title bar with
//! its View menu, the edges, and the place on the screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use floem::ViewId;
use floem::kurbo::Rect;
use floem::prelude::*;
use floem::window::ResizeDirection;

use crate::explorer;
use crate::preferences::{Preferences, WindowPlace, reachable};
use crate::reader::{self, Reader};
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, icon, icon_button, icon_of, maybe, menu_row, menu_rule, spacer, text, toggle_button,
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
    pub is_menu_open: RwSignal<bool>,
    rows: RefCell<Vec<ViewId>>,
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
            is_menu_open: scope.create_rw_signal(false),
            rows: RefCell::default(),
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

    /// Go to the next row of the open menu, or to the one before.
    pub fn step_in_menu(&self, focused: Option<ViewId>, forward: bool) {
        let rows = self.rows.borrow();
        let count = rows.len().max(1);
        let at = rows.iter().position(|row| Some(*row) == focused);
        let next = at.map_or(0, |at| if forward { at + 1 } else { at + count - 1 } % count);
        if let Some(row) = rows.get(next) {
            row.request_focus();
        }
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
            noted.note_soon();
        }
        is_full
    });
    Stack::new()
        .children(move || maybe(stage.get().map(|reader| reader::full_view(&reader))))
        .style(move |s| s.absolute().inset(0.0).size_full().apply_if(stage.with(Option::is_none), |s| s.hide()))
}

pub fn title_bar(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let folder = shell.folder;
    let (named, placed) = (shell.clone(), shell.clone());
    let name = text(move || match folder.get() {
        Some(folder) => explorer::folder_name(&folder),
        None => named.reference().map_or_else(|| "eXposition".into(), |reference| reference.name.clone()),
    });
    let name = name.style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis());
    let name = with_live_tip(name, move || match folder.get() {
        Some(folder) => folder.display().to_string(),
        None => placed.reference().map_or_else(String::new, |reference| reference.path.display().to_string()),
    });
    let sign = icon_of(
        move || if folder.with(Option::is_some) { icon::FOLDER_OPEN } else { icon::BOOK_OPEN },
        15.0,
        theme::muted,
    );
    let layout = shell.panes.layout;
    let [choose, files, lemma, lemma_on, pages, papers, papers_too, settings, settings_on, menu, quit_shell] =
        std::array::from_fn(|_| shell.clone());
    let quitting = shell.quitting;
    let quit = {
        let label = move || if quitting.get() { "Quitting…" } else { "Quit eXposition" }.into();
        button(None, label, Emphasis::Quiet, move || !quitting.get(), move || quit_shell.quit())
    };
    let panes = Stack::horizontal()
        .children((
            toggle_button(
                icon::PANEL_LEFT,
                "the files",
                "Ctrl+B",
                move || layout.with(|layout| layout.files),
                move || files.toggle_files(),
            ),
            Stack::new()
                .children(toggle_button(
                    icon::PANEL_BOTTOM,
                    "Lemma",
                    "Ctrl+J",
                    move || lemma_on.lemma_shows(),
                    move || lemma.toggle_dock(),
                ))
                .style(move |s| s.apply_if(!papers.has_paper(), |s| s.hide())),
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
    let view = button(None, || "View".into(), Emphasis::Quiet, || true, move || menu.toggle_menu());
    let gear = toggle_button(
        icon::SETTINGS,
        "Settings",
        "Ctrl+,",
        move || settings_on.panes.settings.get(),
        move || settings.toggle_settings(),
    );
    let is_maximized = shell.frame.is_maximized;
    let gap = |width: f64| Empty::new().style(move |s| s.width(width).flex_shrink(0.0));
    DragWindowArea::new()
        .children(
            Stack::horizontal()
                .children((
                    Svg::new(include_str!("../assets/mark.svg"))
                        .style(|s| s.size(23.0, 21.0).color(theme::subtle()).margin_right(14.0).flex_shrink(0.0)),
                    sign,
                    name.style(|s| s.min_width(0.0)),
                    spacer(),
                    icon_button(icon::BOOK_OPEN, "Open a PDF to read (Ctrl+O)", move || explorer::choose_pdf(&choose)),
                    panes,
                ))
                .style(|s| s.gap(7.0).items_center().flex_grow(1.0).min_width(0.0).height_full().padding_left(15.0)),
        )
        .children((
            gap(4.0),
            view.style(|s| s.width(VIEW)),
            gap(2.0),
            gear,
            gap(6.0),
            with_tip(quit, "Stop Lemma and close the window (Ctrl+Q)").style(|s| s.width(QUIT)),
            gap(6.0),
            caption_button(|| icon::MINUS, "Minimize", false, || Window::current().set_minimized(true)),
            caption_button(
                move || if is_maximized.get() { icon::COPY } else { icon::SQUARE },
                "Maximize or restore",
                false,
                || Window::current().toggle_maximized(),
            ),
            caption_button(|| icon::X, "Close", true, || Window::current().request_close()),
        ))
        .style(|s| s.flex_row().width_full().height(theme::TITLE_BAR).flex_shrink(0.0).items_center())
}

/// The widths of what stands right of the menu, which opens below its button.
const VIEW: f64 = 48.0;
const QUIT: f64 = 112.0;
const CAPTION: f64 = 46.0;

fn caption_button(
    svg: impl Fn() -> &'static str + 'static,
    name: &'static str,
    closes: bool,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let hovered = RwSignal::new(false);
    // On its red ground the cross is white in both themes.
    let color = move || if closes && hovered.get() { Color::WHITE } else { theme::muted() };
    Button::new()
        .children(icon_of(svg, 15.0, color))
        .on_click(move |_| action())
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
        .accessible_label(name)
        .style(move |s| {
            s.width(CAPTION)
                .height_full()
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .hover(|s| s.background(if closes { theme::danger_solid() } else { theme::hover() }))
        })
}

/// The View menu, and the ground around it that a click closes it on.
pub fn view_menu(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let open = shell.frame.is_menu_open;
    let (shell, around) = (shell.clone(), shell.clone());
    Stack::new()
        .children(move || maybe(open.get().then(|| Effect::untrack(|| rows(&shell)))))
        .on_event_stop(listener::PointerDown, move |_, _| _ = around.close_menu())
        .style(move |s| s.absolute().inset(0.0).size_full().apply_if(!open.get(), |s| s.hide()))
}

fn rows(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let layout = shell.panes.layout.get();
    let mut views = Vec::new();
    let mut stops = Vec::new();
    let mut row = |label: &'static str, keys: &'static str, chosen: bool, action: fn(&Rc<Shell>)| {
        let shell = shell.clone();
        let row = menu_row(
            label,
            keys,
            move || chosen,
            move || {
                shell.close_menu();
                action(&shell);
            },
        )
        .into_view();
        stops.push(row.id());
        views.push(row.into_any());
    };
    row("Files", "Ctrl+B", layout.files, Shell::toggle_files);
    if shell.has_paper() {
        row("Manuscript", "Ctrl+M", layout.pages, Shell::toggle_pages);
        row("Lemma", "Ctrl+J", shell.lemma_shows(), Shell::toggle_dock);
    }
    if shell.is_lean() && shell.tabs_show() {
        row("InfoView", "Ctrl+I", layout.info, Shell::toggle_info);
    }
    let above = if shell.has_paper() {
        row("Expand Lemma", "Ctrl+E", shell.panes.is_lemma_expanded(), Shell::toggle_lemma_expanded);
        2
    } else {
        1
    };
    row("Reset Layout", "", false, Shell::reset_layout);
    let last = views.len();
    views.insert(last - above, menu_rule().into_any());
    let first = stops.first().copied();
    shell.frame.rows.replace(stops);
    Timer::next_frame(move || {
        if let Some(first) = first {
            first.request_focus();
        }
    });
    Stack::vertical().children(views).on_event_stop(listener::PointerDown, |_, _| {}).style(|s| {
        s.absolute()
            .inset_top(theme::TITLE_BAR - 6.0)
            .inset_right(2.0 + 28.0 + 6.0 + QUIT + 6.0 + 3.0 * CAPTION)
            .width(232.0)
            .padding(5.0)
            .background(theme::raised())
            .border_radius(10.0)
            .ring(theme::border())
            .floating()
    })
}

/// A window without the system's frame is resized by its own edges.
pub fn resize_edges(is_maximized: RwSignal<bool>) -> Vec<DragResizeWindowArea> {
    use ResizeDirection::*;
    const EDGE: f64 = 4.0;
    const CORNER: f64 = 8.0;
    // The corners come last and so lie over the ends of the edges.
    let edges = [North, South, West, East, NorthWest, NorthEast, SouthWest, SouthEast].map(|direction| {
        DragResizeWindowArea::new(direction).style(move |s| {
            let s = s.absolute().apply_if(is_maximized.get(), |s| s.hide());
            match direction {
                North => s.inset_top(0.0).inset_left(0.0).inset_right(0.0).height(EDGE),
                South => s.inset_bottom(0.0).inset_left(0.0).inset_right(0.0).height(EDGE),
                West => s.inset_left(0.0).inset_top(0.0).inset_bottom(0.0).width(EDGE),
                East => s.inset_right(0.0).inset_top(0.0).inset_bottom(0.0).width(EDGE),
                NorthWest => s.inset_left(0.0).inset_top(0.0).size(CORNER, CORNER),
                NorthEast => s.inset_right(0.0).inset_top(0.0).size(CORNER, CORNER),
                SouthWest => s.inset_left(0.0).inset_bottom(0.0).size(CORNER, CORNER),
                SouthEast => s.inset_right(0.0).inset_bottom(0.0).size(CORNER, CORNER),
            }
        })
    });
    edges.into()
}
