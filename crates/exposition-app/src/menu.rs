//! The menus of the window: View, the project, and those of the files.

use std::rc::Rc;

use floem::kurbo::Point;
use floem::prelude::*;

use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{maybe, menu_row, menu_rule};

pub const WIDTH: f64 = 248.0;
const ROW: f64 = 28.0;
const RULE: f64 = 11.0;
const PADDING: f64 = 5.0;

/// What choosing something does.
pub type Act = Rc<dyn Fn(&Rc<Shell>)>;

pub struct Item {
    label: String,
    keys: &'static str,
    /// Whether it is chosen, for a menu of things that can be.
    chosen: Option<bool>,
    action: Act,
}

/// Rows below each other, with a rule where there is none.
#[derive(Default)]
pub struct Menu {
    items: Vec<Option<Item>>,
}

impl Menu {
    pub fn row(mut self, label: impl Into<String>, keys: &'static str, action: impl Fn(&Rc<Shell>) + 'static) -> Self {
        self.items.push(Some(Item { label: label.into(), keys, chosen: None, action: Rc::new(action) }));
        self
    }

    pub fn choice(mut self, label: &str, keys: &'static str, chosen: bool, action: fn(&Rc<Shell>)) -> Self {
        self.items.push(Some(Item { label: label.into(), keys, chosen: Some(chosen), action: Rc::new(action) }));
        self
    }

    pub fn rule(mut self) -> Self {
        if self.items.last().is_some_and(Option::is_some) {
            self.items.push(None);
        }
        self
    }

    fn height(&self) -> f64 {
        self.items.iter().map(|item| if item.is_some() { ROW } else { RULE }).sum::<f64>() + 2.0 * PADDING + 2.0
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
        self.frame.popup.set(Some(Popup { menu: Rc::new(menu), at }));
    }

    /// Close the menu and give the keyboard back. Returns whether one was open.
    pub fn close_menu(self: &Rc<Self>) -> bool {
        let was_open = self.frame.popup.with_untracked(Option::is_some);
        if was_open {
            self.frame.popup.set(None);
            self.give_keyboard_back();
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
    let has_choices = popup.menu.items.iter().flatten().any(|item| item.chosen.is_some());
    let mut stops = Vec::new();
    let mut views = Vec::new();
    for item in &popup.menu.items {
        let Some(item) = item else {
            views.push(menu_rule().into_any());
            continue;
        };
        let (shell, action, chosen) = (shell.clone(), item.action.clone(), item.chosen);
        let act = move || {
            shell.close_menu();
            action(&shell);
        };
        let chosen = has_choices.then_some(move || chosen == Some(true));
        let row = menu_row(item.label.clone(), item.keys, chosen, act).into_view();
        stops.push(row.id());
        views.push(row.into_any());
    }
    let first = stops.first().copied();
    shell.frame.rows.replace(stops);
    Timer::next_frame(move || {
        if let Some(first) = first {
            first.request_focus();
        }
    });
    let at = popup.at;
    Stack::vertical().children(views).on_event_stop(listener::PointerDown, |_, _| {}).style(move |s| {
        s.absolute()
            .inset_top(at.y)
            .inset_left(at.x)
            .width(WIDTH)
            .padding(PADDING)
            .background(theme::raised())
            .border_radius(10.0)
            .ring(theme::border())
            .floating()
    })
}
