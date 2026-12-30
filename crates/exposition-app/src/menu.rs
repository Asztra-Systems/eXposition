//! The menus of the window: View, the project, and those of the files.

use std::rc::Rc;

use floem::kurbo::Point;
use floem::prelude::*;
use xvc_core::{Key, Layout, MENU_PADDING, MENU_RULE, menu_rule};

use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{maybe, menu_row};

pub const WIDTH: f64 = 248.0;
const ROW: f64 = 28.0;

const LINE: f64 = 17.0;
/// So many letters of a note fit in a line.
const LETTERS: usize = 34;

/// What choosing something does.
pub type Act = Rc<dyn Fn(&Rc<Shell>)>;

pub struct Item {
    label: String,
    /// The shortcut, or whatever else stands at the end of the row.
    keys: String,
    /// Whether it is chosen, for a menu of things that can be.
    chosen: Option<bool>,
    action: Act,
}

enum Part {
    Item(Item),
    /// Something to know, and nothing to choose.
    Note(String),
    Rule,
}

/// Rows below each other.
#[derive(Default)]
pub struct Menu {
    parts: Vec<Part>,
    /// The tab that it is about, if it is about one.
    tab: Option<Key>,
}

impl Menu {
    pub fn of_tab(tab: Key) -> Self {
        Self { tab: Some(tab), ..Self::default() }
    }

    pub fn row(
        mut self,
        label: impl Into<String>,
        keys: impl Into<String>,
        action: impl Fn(&Rc<Shell>) + 'static,
    ) -> Self {
        self.parts.push(Part::Item(Item {
            label: label.into(),
            keys: keys.into(),
            chosen: None,
            action: Rc::new(action),
        }));
        self
    }

    pub fn choice(
        mut self,
        label: impl Into<String>,
        keys: impl Into<String>,
        chosen: bool,
        action: impl Fn(&Rc<Shell>) + 'static,
    ) -> Self {
        let (label, keys, action) = (label.into(), keys.into(), Rc::new(action));
        self.parts.push(Part::Item(Item { label, keys, chosen: Some(chosen), action }));
        self
    }

    pub fn note(mut self, text: String) -> Self {
        self.parts.push(Part::Note(text));
        self
    }

    pub fn rule(mut self) -> Self {
        if self.parts.last().is_some_and(|part| !matches!(part, Part::Rule)) {
            self.parts.push(Part::Rule);
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    fn height(&self) -> f64 {
        let height = |part: &Part| match part {
            Part::Item(_) => ROW,
            Part::Note(text) => (text.chars().count() / LETTERS + 1) as f64 * LINE + 8.0,
            Part::Rule => MENU_RULE,
        };
        self.parts.iter().map(height).sum::<f64>() + 2.0 * MENU_PADDING + 2.0
    }
}

/// An open menu with its upper left corner.
#[derive(Clone)]
pub struct Popup {
    menu: Rc<Menu>,
    at: Point,
}

impl Shell {
    /// Open a menu there, or as near as the window has room for it.
    pub fn show_menu(self: &Rc<Self>, menu: Menu, at: Point) {
        let window = self.lean.window.get_untracked();
        let fit = |at: f64, size: f64, room: f64| at.min(room - size - 6.0).max(6.0);
        let at = Point::new(fit(at.x, WIDTH, window.width), fit(at.y, menu.height(), window.height));
        self.keyboard.before_menu.take();
        self.frame.popup.set(Some(Popup { menu: Rc::new(menu), at }));
    }

    /// The menu of a tab goes away with it. The document can close by itself, or be read anew with another tab.
    pub fn follow_tabs(self: &Rc<Self>) {
        let (shell, popup, dock) = (Rc::downgrade(self), self.frame.popup, self.panes.dock);
        self.scope.create_effect(move |_| {
            let tab = popup.with(|popup| popup.as_ref()?.menu.tab);
            let is_gone = tab.is_some_and(|tab| !dock.layout.with(Layout::tabs).contains(&tab));
            if let Some(shell) = shell.upgrade().filter(|_| is_gone) {
                Effect::untrack(|| shell.close_menu());
            }
        });
    }

    /// Close the menu and give the keyboard back. Returns whether one was open.
    pub fn close_menu(self: &Rc<Self>) -> bool {
        let was_open = self.frame.popup.with_untracked(Option::is_some);
        if was_open {
            self.frame.popup.set(None);
            match self.keyboard.before_menu.take().filter(|view| view.is_valid()) {
                Some(view) => view.request_focus(),
                None => self.give_keyboard_back(),
            }
        }
        was_open
    }
}

/// The open menu, and the ground around it that a click closes it on.
pub fn view(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let popup = shell.frame.popup;
    let (shell, around) = (shell.clone(), shell.clone());
    Stack::new()
        .children(move || maybe(popup.get().map(|popup| Effect::untrack(|| rows(&shell, &popup)))))
        .on_event_stop(listener::PointerDown, move |_, _| _ = around.close_menu())
        .style(move |s| s.absolute().inset(0.0).size_full().apply_if(popup.with(Option::is_none), |s| s.hide()))
}

fn rows(shell: &Rc<Shell>, popup: &Popup) -> impl IntoView + use<> {
    let is_choice = |part: &Part| matches!(part, Part::Item(Item { chosen: Some(_), .. }));
    let has_choices = popup.menu.parts.iter().any(is_choice);
    let (mut views, mut rows) = (Vec::new(), Vec::new());
    for part in &popup.menu.parts {
        let item = match part {
            Part::Item(item) => item,
            Part::Note(text) => {
                let note = Label::new(text.clone()).style(|s| {
                    s.width_full()
                        .padding_horiz(8.0)
                        .padding_vert(4.0)
                        .font_size(12.0)
                        .line_height(1.4)
                        .color(theme::muted())
                        .text_wrap()
                });
                views.push(note.into_any());
                continue;
            }
            Part::Rule => {
                views.push(menu_rule().into_any());
                continue;
            }
        };
        let (shell, action, chosen) = (shell.clone(), item.action.clone(), item.chosen);
        let act = move || {
            shell.close_menu();
            action(&shell);
        };
        let chosen = has_choices.then_some(move || chosen == Some(true));
        let row = menu_row(item.label.clone(), item.keys.clone(), chosen, act).into_view();
        rows.push(row.id());
        views.push(row.into_any());
    }
    let shell = shell.clone();
    xvc_core::menu(popup.at, WIDTH, views, rows, 0, move || _ = shell.close_menu()).style(|s| s.floating())
}
