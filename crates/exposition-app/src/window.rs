//! The window as a whole: its frame, the regions with what stands between them, the status bar, and what lies over them.

use std::rc::Rc;

use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::{Point, Size};
use floem::prelude::*;
use xvc_core::{held_tab, work_area};

use crate::file::SaveState;
use crate::layout::{self, Columns, FILES, Placement};
use crate::paper::{BuildState, Paper};
use crate::shell::{Region, Shell};
use crate::tabs::Tabs;
use crate::talks::Talks;
use crate::theme::{self, StyleExt};
use crate::widgets::{icon, icon_button, icon_of, notice, press_button, spacer, text, with_live_tip};
use crate::{
    drag, explorer, frame, history, infoview, lemma, manuscript, menu, motion, over, past_view, settings, start,
};

pub fn view(shell: Rc<Shell>) -> impl IntoView {
    shell.say_what_was_damaged();
    let (closing, keys, focused, unclaimed) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
    let (pressed, gained, lost, left) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
    let (come, gone, dropping, up) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
    let (size, dock) = (shell.lean.window, shell.panes.dock);
    let (tabs, talks) = (Tabs::new(&shell), Talks::new(&shell));
    let window = Stack::vertical()
        .children((frame::title_bar(&shell), body(&shell, tabs, talks), status_bar(&shell)))
        // Laid out against the window itself, which a wrapper of no size would prevent.
        .children(xvc_core::resize_edges(shell.frame.is_maximized))
        .children((
            held_tab(tabs),
            held_tab(talks),
            drag::held(&shell),
            menu::view(&shell),
            frame::stage(&shell.frame),
            over::view(&shell),
        ))
        .children(drag::landing(&shell))
        .on_event_cont(listener::WindowCloseRequested, move |cx, _| {
            if closing.may_close() {
                closing.wind_up();
            } else {
                cx.prevent_default();
            }
        })
        .on_event_cont(listener::LayoutChanged, move |_, e| size.set(e.new_box.size()))
        // On the way down, since a field keeps these to itself.
        .on_event_with_config(
            listener::FocusGained,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |cx, _| {
                gained.keyboard.view.set(cx.window_state.focused_view());
                EventPropagation::Continue
            },
        )
        .on_event_with_config(
            listener::FocusLost,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |cx, _| {
                lost.keyboard.view.set(cx.window_state.focused_view());
                EventPropagation::Continue
            },
        )
        .on_event_cont(listener::WindowGainedFocus, move |_, _| {
            focused.look_again();
            motion::follow_system();
        })
        .on_event_cont(listener::WindowLostFocus, move |_, _| {
            left.keyboard.forget_presses();
            // Files from another program come while that one is in use.
            left.cancel_drag_of(false);
        })
        .on_event_cont(listener::FileDragEnter, move |_, entered| come.receive(entered.paths.clone(), entered.position))
        .on_event_cont(listener::FileDragLeave, move |_, _| gone.cancel_drag_of(true))
        .on_event_cont(listener::FileDragDrop, move |_, dropped| dropping.take_in(dropped.position))
        .on_event_with_config(
            listener::KeyUp,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, released| {
                up.drag_with(&released.event, false);
                EventPropagation::Continue
            },
        )
        // On the way down, since Floem's editor keeps every key it is given.
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |cx, e| {
                let focused = cx.window_state.focused_view();
                if keys.keyboard.is_left_over(&e.event, (focused, keys.is_covered())) {
                    cx.prevent_default();
                    return EventPropagation::Stop;
                }
                keys.withdraw(&e.event);
                if e.event.key == Key::Named(NamedKey::Tab) {
                    theme::set_by_key(true);
                }
                if !keys.shortcut(focused, &e.event) {
                    return EventPropagation::Continue;
                }
                // What was offered for the text is not what is wanted now.
                if let Some(source) = Effect::untrack(|| keys.front_source()) {
                    source.writing.close_menu();
                }
                // Floem moves the focus with some of them, even if they go no further.
                cx.prevent_default();
                EventPropagation::Stop
            },
        )
        // Composed text comes without a key, and is for nothing either while a tab is held.
        .on_event_with_config(
            listener::ImeCommit,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, _| {
                let is_held = Effect::untrack(|| dock.held()).is_some();
                if is_held { EventPropagation::Stop } else { EventPropagation::Continue }
            },
        )
        .on_event_with_config(
            listener::PointerDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, _| {
                theme::set_by_key(false);
                pressed.next_turn();
                pressed.keyboard.unmark();
                // Before the press moves it.
                pressed.keyboard.before_press.set(Some((pressed.keyboard.view.get(), pressed.region())));
                EventPropagation::Continue
            },
        )
        .on_event(listener::KeyDown, move |cx, e| unclaimed.unclaimed(cx, &e.event))
        .style(|s| {
            s.size_full()
                .background(theme::base())
                .color(theme::text())
                .font_family(theme::SANS.to_owned())
                .font_size(13.0)
                .set(floem::style::Selectable, false)
        });
    frame::follow(window, shell.frame.clone())
}

fn body(shell: &Rc<Shell>, tabs: Tabs, talks: Talks) -> impl IntoView + use<> {
    let explorer = {
        let (shown, sized) = (shell.clone(), shell.clone());
        let edge = edge(shell, Region::Files);
        Stack::horizontal()
            .children((
                region(shell, Region::Files, explorer::view(shell.clone())).style(move |s| {
                    let s = s.sheet(theme::plane()).border_color(edge());
                    s.height_full().width(sized.columns().files).flex_shrink(0.0)
                }),
                divider(shell, true, "Resize the file list", |shell, by| {
                    let width = (shell.columns().files + by).clamp(FILES.0, FILES.1);
                    shell.arrangement.resize(|| shell.columns().files, |layout| layout.files_width = width);
                }),
            ))
            .style(move |s| s.height_full().flex_shrink(0.0).apply_if(!shown.shows(Region::Files), |s| s.hide()))
    };
    let session = shell.session;
    let shows = {
        let shell = shell.clone();
        move || shell.pages_show()
    };
    let columns = {
        let shows = shows.clone();
        let columns = divider(shell, true, "Resize the pages", |shell, by| {
            let columns = shell.columns();
            let share = layout::share((columns.pages - by) / (columns.pages + columns.work));
            shell.arrangement.resize(|| shell.columns().pages, |layout| layout.pages_share = share);
        });
        columns.style(move |s| s.apply_if(!shows(), |s| s.hide()))
    };
    let pages = {
        let sized = shell.clone();
        let edge = edge(shell, Region::Pages);
        let shown = Memo::new({
            let shell = shell.clone();
            move |_| shell.pages_show()
        });
        let made = shell.clone();
        let pages = Stack::new()
            .keyed_children(
                move || session.get(),
                |session| session.number,
                move |session| {
                    let visible = session.viewer.reader.visible;
                    Effect::new(move |_| visible.set(shown.get()));
                    manuscript::view(&made, session)
                },
            )
            .style(|s| s.size_full().min_width(0.0).min_height(0.0));
        region(shell, Region::Pages, pages).style(move |s| {
            let s = s.sheet(theme::sunken()).border_color(edge());
            s.height_full().width(sized.columns().pages).flex_shrink(0.0).apply_if(!shows(), |s| s.hide())
        })
    };
    let (size, begins, begun) = (shell.arrangement.body, shell.clone(), shell.clone());
    let project = Stack::horizontal()
        .children((explorer, work(shell, tabs, talks), columns, pages))
        .style(move |s| s.size_full().padding_horiz(theme::GAP).apply_if(begins.is_start(), |s| s.hide()));
    let start = Stack::new()
        .children(start::view(shell))
        .style(move |s| s.size_full().padding_horiz(theme::GAP).apply_if(!begun.is_start(), |s| s.hide()));
    Stack::vertical()
        .children((project, start, past_view::view(shell)))
        .on_event_cont(listener::LayoutChanged, move |_, e| {
            // A window that is minimized has no size, and nothing gives way for that.
            if !e.new_box.is_zero_area() {
                size.set(e.new_box.size());
            }
        })
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0))
}

/// The tabs, InfoView and Lemma.
fn work(shell: &Rc<Shell>, tabs: Tabs, talks: Talks) -> impl IntoView + use<> {
    let source = {
        let (shown, in_settings) = (shell.clone(), shell.panes.settings);
        let message = {
            // Over the pages, if they are there.
            let shell = shell.clone();
            notice(move || {
                let session = shell.session().filter(|_| !shell.pages_show())?;
                session.notice.get()
            })
        };
        // What lies under Settings is not there for the keyboard either.
        let open = Stack::new()
            .children(work_area(tabs))
            // Before the tab hears of it, which may close then.
            .on_event_with_config(
                listener::PointerDown,
                EventCallbackConfig { phases: Phases::CAPTURE },
                move |cx, _| {
                    tabs.keep_keyboard(cx);
                    EventPropagation::Continue
                },
            )
            .style(move |s| s.size_full().apply_if(in_settings.get(), |s| s.hide()));
        let views = Stack::new()
            .children((open, settings_pane(shell), message))
            .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
        let column = Stack::vertical()
            .children((start::no_main_strip(shell), views))
            .style(|s| s.size_full().min_width(0.0).gap(theme::GAP));
        region(shell, Region::Tabs, column).style(move |s| {
            let s = s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).min_height(0.0);
            s.apply_if(!shown.tabs_show(), |s| s.hide())
        })
    };
    let between = |place: Placement| {
        let shown = shell.clone();
        let divider = divider(shell, place == Placement::Right, "Resize InfoView", move |shell, by| match place {
            Placement::Below => {
                let share = layout::share((shell.info_height() - by) / shell.rows_above_dock().max(1.0));
                shell.arrangement.resize(|| shell.info_height(), |layout| layout.info_rows = share);
            }
            Placement::Right => {
                let share = layout::share((shell.info_width() - by) / (shell.columns().work - theme::GAP).max(1.0));
                shell.arrangement.resize(|| shell.info_width(), |layout| layout.info_columns = share);
            }
        });
        divider.style(move |s| s.apply_if(!shown.info_shows() || shown.placement() != place, |s| s.hide()))
    };
    let info = {
        let (shell, placed, roomy, hidden) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
        let placement = Memo::new(move |_| placed.placement());
        let has_choice = Memo::new(move |_| roomy.has_room_beside());
        let menus = Rc::downgrade(&shell);
        let open_menu: infoview::OpenMenu = Rc::new(move |menu, at| {
            // The press that opened it would close it again.
            let menus = menus.clone();
            Timer::next_frame(move || {
                if let Some(shell) = menus.upgrade() {
                    shell.show_menu(menu, at);
                }
            });
        });
        let hide = move || hidden.toggle_info();
        let info = infoview::view(shell.lean.clone(), placement, has_choice, open_menu, hide);
        let edge = edge(&shell, Region::InfoView);
        region(&shell, Region::InfoView, info).style(move |s| {
            let s = s.sheet(theme::plane()).border_color(edge()).flex_shrink(0.0);
            let s = match shell.placement() {
                Placement::Below => s.width_full().height(shell.info_height()),
                Placement::Right => s.height_full().width(shell.info_width()),
            };
            s.apply_if(!shell.info_shows(), |s| s.hide())
        })
    };
    let source = {
        let shell = shell.clone();
        Stack::new().children((source, between(Placement::Below), between(Placement::Right), info)).style(move |s| {
            let s = s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0);
            let s = if shell.placement() == Placement::Right { s.flex_row() } else { s.flex_col() };
            s.apply_if(!shell.tabs_show(), |s| s.hide())
        })
    };
    let rows = {
        let shown = shell.clone();
        let rows = divider(shell, false, "Resize Lemma", |shell, by| {
            let height = (shell.arrangement.body.get_untracked().height - theme::GAP).max(1.0);
            let share = layout::share((shell.dock_height() - by) / height);
            shell.arrangement.resize(|| shell.dock_height(), |layout| layout.dock_share = share);
        });
        rows.style(move |s| s.apply_if(!shown.lemma_shows() || !shown.tabs_show(), |s| s.hide()))
    };
    let lemma = {
        let shell = shell.clone();
        let edge = edge(&shell, Region::Lemma);
        region(&shell, Region::Lemma, lemma::view(&shell, talks)).style(move |s| {
            let s = s.sheet(theme::conversation()).border_color(edge()).width_full();
            let s = s.apply_if(!shell.lemma_shows(), |s| s.hide());
            if shell.tabs_show() {
                s.height(shell.dock_height()).flex_shrink(0.0)
            } else {
                s.flex_grow(1.0).flex_basis(0.0)
            }
        })
    };
    Stack::vertical()
        .children((source, rows, lemma))
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full())
}

/// Settings, over the whole of the work area.
fn settings_pane(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (choices, first) = settings::view(shell);
    shell.keyboard.first_setting.set(Some(first));
    let (is_open, closing, edge) = (shell.panes.settings, shell.clone(), edge(shell, Region::Tabs));
    let header = Stack::horizontal()
        .children((
            icon(icon::SETTINGS, 15.0, theme::muted),
            Label::new("Settings").style(|s| s.semibold()),
            spacer(),
            icon_button(icon::X, "Close Settings", move || closing.toggle_settings()),
        ))
        .style(|s| {
            s.width_full()
                .height(theme::PANE_HEADER)
                .flex_shrink(0.0)
                .gap(8.0)
                .padding_left(14.0)
                .padding_right(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(theme::border_subtle())
        });
    let choices =
        Stack::new().children(choices).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
    Stack::vertical().children((header, choices)).style(move |s| {
        let s = s.absolute().inset(0.0).sheet(theme::surface()).border_color(edge());
        s.apply_if(!is_open.get(), |s| s.hide())
    })
}

fn status_bar(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let [state, saved, format, open, lean, pages, missing, silent] = std::array::from_fn(|_| shell.clone());
    let slow = {
        let shell = shell.clone();
        manuscript::runs_long(move || Some(shell.session()?.paper.building))
    };
    let is_older = |paper: &Paper| paper.outdated.get() || paper.is_behind();
    let tone = {
        let shell = shell.clone();
        move || match shell.session().map(|s| (s.paper.build_state.get(), is_older(&s.paper))) {
            _ if slow.get() => theme::muted(),
            Some((BuildState::Failed(_), _)) => theme::warning().text,
            Some((BuildState::Built, false)) => theme::success().text,
            _ => theme::muted(),
        }
    };
    let build = text(move || {
        let Some(session) = state.session() else { return String::new() };
        let paper = &session.paper;
        match paper.build_state.get() {
            _ if slow.get() => format!("Compiling {}", paper.name()),
            BuildState::NotBuilt | BuildState::Built if paper.outdated.get() => {
                format!("{}: pages out of date", paper.name())
            }
            BuildState::Built => format!("Built {}", paper.name()),
            BuildState::Failed(errors) => {
                let count = errors.len();
                let pages = if paper.build.with(Option::is_some) { "pages stale" } else { "no pages" };
                format!("{}: {pages} · {count} {}", paper.name(), if count == 1 { "error" } else { "errors" })
            }
            BuildState::NotBuilt => format!("Compiling {}", paper.name()),
            BuildState::NoToolchain => match paper.is_typst {
                true => "No Typst compiler".into(),
                false => "No LaTeX toolchain".into(),
            },
        }
    });
    let took = {
        let shell = shell.clone();
        text(move || {
            let paper = shell.session().map(|s| s.paper.clone());
            let is_built = |paper: &Rc<Paper>| paper.build_state.get() == BuildState::Built && !paper.outdated.get();
            let built = paper.filter(is_built).filter(|_| !slow.get());
            built
                .and_then(|paper| paper.build.get())
                .map_or_else(String::new, |build| format!("· {} ms", build.elapsed.as_millis()))
        })
    };
    let sign = {
        let shell = shell.clone();
        icon_of(
            move || match shell.session().map(|s| (s.paper.build_state.get(), is_older(&s.paper))) {
                _ if slow.get() => icon::LOADER,
                Some((BuildState::NotBuilt | BuildState::Built, true)) => icon::HISTORY,
                Some((BuildState::Built, _)) => icon::CIRCLE_CHECK,
                Some((BuildState::NotBuilt, _)) | None => icon::LOADER,
                Some((BuildState::Failed(_) | BuildState::NoToolchain, _)) => icon::CIRCLE_X,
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
            None => {
                let path = file.follow_path();
                match path.extension().map(|end| end.to_ascii_lowercase()).as_deref().and_then(|e| e.to_str()) {
                    Some("bib") => "BibTeX".into(),
                    Some("typ") => "Typst".into(),
                    Some("md") => "Markdown".into(),
                    Some("txt") => "Text".into(),
                    _ => "LaTeX".into(),
                }
            }
        };
        format!("UTF-8 · {ending} · {}", language.trim_end())
    });
    // What is hidden says so here when there is something to see, and comes back
    // from here too.
    let build = press_button()
        .children((sign, build.style(move |s| s.color(tone()).medium()), took))
        .on_click(move |_| {
            if !Effect::untrack(|| pages.pages_show()) {
                pages.toggle_pages();
            }
        })
        .style(move |s| s.gap(4.0).items_center().border_radius(4.0).focus_ring());
    let build =
        with_live_tip(
            build,
            move || {
                if missing.pages_show() { String::new() } else { "Show the manuscript (Ctrl+M)".into() }
            },
        );
    let lemma = history::working(shell);
    let (trouble, starts) = (shell.trouble, shell.clone());
    let trouble = text(move || trouble.get().unwrap_or_default()).style(move |s| {
        let is_said = trouble.with(Option::is_none) || silent.shows(Region::Files) || starts.is_start();
        s.color(theme::danger().text).min_width(0.0).text_ellipsis().apply_if(is_said, |s| s.hide())
    });
    Stack::horizontal()
        .children((
            Stack::new().children(build).style(move |s| s.apply_if(open.session().is_none(), |s| s.hide())),
            Stack::new()
                .children(infoview::summary(&shell.lean))
                .style(move |s| s.apply_if(lean.lean.front_file().is_none(), |s| s.hide())),
            saved.style(|s| s.color(theme::subtle())),
            lemma,
            trouble,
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
                .color(theme::muted())
        })
}

// The regions and what is between them

/// Follow whether the keyboard is in this region.
fn region(shell: &Rc<Shell>, region: Region, view: impl IntoView + 'static) -> Stack {
    let now = shell.keyboard.region;
    // It has no text of its own that could have the keyboard.
    let view = if region == Region::InfoView {
        let view = view.accessible_label("InfoView").style(|s| s.keyboard_navigable()).into_view();
        shell.set_stop(region, view.id());
        view.into_any()
    } else {
        view.into_any()
    };
    Stack::new()
        .children(view)
        // On the way down, since a field keeps it to itself.
        .on_event_with_config(
            listener::FocusGained,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, _| {
                now.set(Some(region));
                EventPropagation::Continue
            },
        )
        // One that leaves the keyboard where it is does not bring it here either.
        .on_event_cont(listener::PointerDown, move |cx, _| {
            if !cx.is_default_prevented() {
                now.set(Some(region));
            }
        })
}

/// The gap between two regions. `moved` is told how far it was brought from where it is. What had
/// the keyboard keeps it, also while the divider is held.
fn divider(shell: &Rc<Shell>, is_row: bool, name: &'static str, moved: impl Fn(&Shell, f64) + 'static) -> Stack {
    let (dragged, pressed, let_go) = (shell.clone(), shell.clone(), shell.clone());
    let place = Stack::new();
    let id = place.view_id();
    let drag = move |to: Point| {
        let by = to - id.visual_rect_no_clip().center();
        moved(&dragged, if is_row { by.x } else { by.y });
    };
    let let_go = move || {
        if let_go.keyboard.view.get().is_none() {
            let_go.give_keyboard_back();
        }
    };
    let grip = xvc_core::grip(is_row, name, drag, let_go)
        .on_event_cont(listener::PointerDown, move |_, _| pressed.return_keyboard());
    place.children(grip).style(move |s| if is_row { s.height_full() } else { s.width_full() }.flex_shrink(0.0))
}

/// The edge of a region, which shows where a key led to.
fn edge(shell: &Rc<Shell>, region: Region) -> impl Fn() -> Color + use<> {
    let shell = shell.clone();
    let is_here = Memo::new(move |_| shell.keyboard.is_marked_at(region));
    move || if is_here.get() { theme::focus() } else { theme::ring() }
}

// Sizes

impl Shell {
    /// The room that the open documents need with what is said above them, if they are not hidden.
    fn least(&self) -> Size {
        if !self.tabs_show() {
            return Size::ZERO;
        }
        let above = if self.misses_main() { theme::PANE_HEADER + theme::GAP } else { 0.0 };
        self.panes.least.get() + Size::new(0.0, above)
    }

    pub fn columns(&self) -> Columns {
        let layout = self.panes.layout.get();
        let width = self.arrangement.body.get().width - 2.0 * theme::GAP;
        let (files, pages) = (layout.files.then_some(layout.files_width), layout.pages_share);
        Columns::of(width, self.least().width, files, self.pages_show().then_some(pages))
    }

    fn dock_height(&self) -> f64 {
        let stacked = self.info_shows() && self.placement() == Placement::Below;
        layout::dock_height(
            self.arrangement.body.get().height,
            self.least().height,
            self.panes.layout.with(|layout| layout.dock_share),
            stacked,
        )
    }

    /// The height that a file and InfoView share when one is below the other.
    fn rows_above_dock(&self) -> f64 {
        let dock = if self.lemma_shows() { self.dock_height() + theme::GAP } else { 0.0 };
        self.arrangement.body.get().height - dock - theme::GAP
    }

    fn info_height(&self) -> f64 {
        let share = self.panes.layout.with(|layout| layout.info_rows);
        layout::info_height(self.rows_above_dock(), self.least().height, share)
    }

    fn info_width(&self) -> f64 {
        let share = self.panes.layout.with(|layout| layout.info_columns);
        layout::info_width(self.columns().work - theme::GAP, self.least().width, share)
    }

    /// Where InfoView is: below the code while a paper takes the right side, and
    /// wherever there is no room beside it.
    fn placement(&self) -> Placement {
        let default = if self.has_paper() { Placement::Below } else { Placement::Right };
        let wanted = self.panes.layout.with(|layout| layout.info_placement).unwrap_or(default);
        if self.has_room_beside() { wanted } else { Placement::Below }
    }

    fn has_room_beside(&self) -> bool {
        layout::has_room_beside(self.columns().work, self.least().width)
    }
}
