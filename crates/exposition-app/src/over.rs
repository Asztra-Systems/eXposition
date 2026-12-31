//! What lies over the window and has to be answered or put away first: a
//! question, the form of a new paper, the list to find a file in, and what the
//! compiler said.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use floem::prelude::*;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use floem::{AnyView, ViewId};

use crate::bibliography::{self, Adding, Cite};
use crate::menu::Act;
use crate::output::{self, Output};
use crate::palette::{self, Palette};
use crate::places::{self, Places};
use crate::restoring::{self, NameForm, RecoverForm, Restoring};
use crate::shell::Shell;
use crate::start::{self, NewPaper};
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, quiet_scroll};

#[derive(Clone)]
pub enum Over {
    Question(Rc<Question>),
    NewPaper(Rc<NewPaper>),
    Palette(Rc<Palette>),
    Places(Rc<Places>),
    Cite(Rc<Cite>),
    Adding(Rc<Adding>),
    Output(Rc<Output>),
    Restore(Rc<Restoring>),
    Name(Rc<NameForm>),
    Recover(Rc<RecoverForm>),
}

impl Over {
    /// Files that are being written are not left alone. That is over in a moment.
    pub fn is_writing(&self) -> bool {
        matches!(self, Self::Restore(restoring) if restoring.is_writing())
    }

    /// Whether something can be typed into it that is gone once it is put away.
    pub fn is_form(&self) -> bool {
        matches!(self, Self::NewPaper(_) | Self::Adding(_) | Self::Name(_) | Self::Recover(_))
    }
}

pub struct Choice {
    pub label: String,
    pub emphasis: Emphasis,
    pub action: Act,
}

/// The first choice is the safe one. It has the keyboard, and Escape means it.
pub struct Question {
    pub title: String,
    pub text: String,
    /// What it is about, word for word: what that is, and the text.
    pub quotes: Vec<(String, String)>,
    pub choices: Vec<Choice>,
    /// Whether the window goes with the answer. Another request to close it changes nothing then.
    pub is_about_closing: bool,
    /// Whether an answer gives up what is saved nowhere. No click counts before there was time to read it.
    pub is_about_loss: bool,
}

impl Question {
    pub fn new(title: impl Into<String>, text: impl Into<String>, safe: &str) -> Self {
        let safe = Choice { label: safe.into(), emphasis: Emphasis::Plain, action: Rc::new(|_| {}) };
        let (title, text) = (title.into(), text.into());
        Self { title, text, quotes: Vec::new(), choices: vec![safe], is_about_closing: false, is_about_loss: false }
    }

    /// One where any other answer gives up what is saved nowhere. So to stay is what stands out.
    pub fn about_loss(title: impl Into<String>, text: impl Into<String>) -> Self {
        let mut question = Self { is_about_loss: true, ..Self::new(title, text, "Stay") };
        question.choices[0].emphasis = Emphasis::Primary;
        question
    }

    /// Show a text as it is written.
    pub fn quoting(mut self, name: impl Into<String>, text: impl Into<String>) -> Self {
        self.quotes.push((name.into(), text.into()));
        self
    }

    pub fn or(mut self, label: &str, action: impl Fn(&Rc<Shell>) + 'static) -> Self {
        let emphasis = if self.is_about_loss { Emphasis::Plain } else { Emphasis::Primary };
        self.choices.push(Choice { label: label.into(), emphasis, action: Rc::new(action) });
        self
    }

    /// One of several other choices.
    pub fn also(mut self, label: &str, action: impl Fn(&Rc<Shell>) + 'static) -> Self {
        self.choices.push(Choice { label: label.into(), emphasis: Emphasis::Plain, action: Rc::new(action) });
        self
    }
}

/// The controls of what is shown, in the order of the Tab key.
pub type Stops = Rc<RefCell<Vec<ViewId>>>;

impl Shell {
    pub fn ask(self: &Rc<Self>, question: Question) {
        self.show_over(Over::Question(Rc::new(question)));
    }

    pub fn show_over(self: &Rc<Self>, over: Over) {
        self.close_menu();
        if let Some(source) = Effect::untrack(|| self.front_source()) {
            source.writing.put_away();
        }
        self.stops_over.take();
        self.end_list();
        self.over.set(Some(over));
    }

    /// Put it away and give the keyboard back.
    pub fn close_over(self: &Rc<Self>) {
        if self.over.with_untracked(Option::is_some) {
            self.end_list();
            self.over.set(None);
            self.give_keyboard_back();
        }
    }

    /// The same, but files that are being written are let finish.
    pub fn close_over_unless_writing(self: &Rc<Self>) {
        if !self.over.with_untracked(|over| over.as_ref().is_some_and(Over::is_writing)) {
            self.close_over();
        }
    }

    fn end_list(&self) {
        match self.over.get_untracked() {
            Some(Over::Places(places)) => places.end(),
            Some(Over::Cite(list)) => list.end(),
            Some(Over::Adding(form)) => form.end(),
            _ => {}
        }
    }

    /// Keys while something lies over the window. Nothing below hears of any.
    pub fn over_key(self: &Rc<Self>, over: &Over, focused: Option<ViewId>, pressed: &KeyboardEvent) -> bool {
        match &pressed.key {
            _ if over.is_writing() => {}
            Key::Named(NamedKey::Escape) => self.close_over(),
            Key::Named(NamedKey::Tab) => {
                let stops = self.stops_over.borrow();
                let count = stops.len().max(1);
                let back = pressed.modifiers == Modifiers::SHIFT;
                let at = stops.iter().position(|stop| Some(*stop) == focused);
                let next = at.map_or(0, |at| if back { at + count - 1 } else { at + 1 } % count);
                if let Some(stop) = stops.get(next) {
                    stop.request_focus();
                }
            }
            Key::Named(key) => {
                let is_used = match over {
                    Over::Palette(palette) => palette.key(self, *key),
                    Over::Places(places) => {
                        // The first stop is the field, the others are buttons.
                        let is_on_button = self.stops_over.borrow().iter().skip(1).any(|stop| Some(*stop) == focused);
                        places.key(self, *key, pressed.modifiers, is_on_button)
                    }
                    Over::Cite(list) => {
                        let is_on_button = self.stops_over.borrow().iter().skip(1).any(|stop| Some(*stop) == focused);
                        list.key(self, *key, pressed.modifiers, is_on_button)
                    }
                    Over::Adding(form) => form.key(self, *key, pressed.modifiers),
                    Over::Output(output) => output.key(*key),
                    _ => false,
                };
                return is_used || matches!(key, NamedKey::F6 | NamedKey::F2 | NamedKey::F3 | NamedKey::F11);
            }
            Key::Character(key) if pressed.modifiers == Modifiers::CONTROL => {
                if key.eq_ignore_ascii_case("q") {
                    self.quit();
                }
                // What a text field does with these is all they do.
                return !matches!(key.to_lowercase().as_str(), "a" | "c" | "v" | "x" | "z" | "y");
            }
            Key::Character(key) if pressed.modifiers == Modifiers::CONTROL.union(Modifiers::SHIFT) => {
                let Over::Places(places) = over else { return false };
                match key.to_lowercase().as_str() {
                    "f" => places.look_for(self, false),
                    "m" => places.look_for(self, true),
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }
}

pub fn view(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let over = shell.over;
    let (made, around) = (shell.clone(), shell.clone());
    let is_light = Memo::new(move |_| {
        over.with(|over| matches!(over, Some(Over::Palette(_) | Over::Places(_) | Over::Cite(_) | Over::Output(_))))
    });
    Stack::new()
        .children(move || {
            let Some(over) = over.get() else { return Vec::new() };
            let shell = made.clone();
            vec![Effect::untrack(move || match over {
                Over::Question(asked) => question(&shell, &asked).into_any(),
                Over::NewPaper(form) => start::form(&shell, &form).into_any(),
                Over::Palette(found) => palette::view(&shell, &found).into_any(),
                Over::Places(found) => places::view(&shell, &found).into_any(),
                Over::Cite(list) => bibliography::view(&shell, &list).into_any(),
                Over::Adding(form) => bibliography::adding_view(&shell, &form).into_any(),
                Over::Output(said) => output::view(&shell, &said).into_any(),
                Over::Restore(asked) => restoring::restore_view(&shell, &asked).into_any(),
                Over::Name(form) => restoring::name_view(&shell, &form).into_any(),
                Over::Recover(form) => restoring::recover_view(&shell, &form).into_any(),
            })]
        })
        // A click beside a list puts it away. A question waits for its answer, and keeps the keyboard.
        .on_event_stop(listener::PointerDown, move |_, _| {
            if is_light.get_untracked() {
                around.close_over();
            } else if around.over.with_untracked(|over| matches!(over, Some(Over::Question(_))))
                && let Some(safe) = around.stops_over.borrow().first()
            {
                safe.request_focus();
            }
        })
        .style(move |s| {
            let shade = if is_light.get() { Color::TRANSPARENT } else { Color::BLACK.with_alpha(0.38) };
            s.absolute()
                .inset(0.0)
                .size_full()
                .justify_center()
                .items_start()
                .padding_top(if is_light.get() { 58.0 } else { 132.0 })
                .background(shade)
                .apply_if(over.with(Option::is_none), |s| s.hide())
        })
}

/// The plane of something over the window.
pub fn sheet(content: Vec<AnyView>, width: f64) -> impl IntoView {
    Stack::vertical().children(content).on_event_stop(listener::PointerDown, |_, _| {}).style(move |s| {
        s.width(width)
            .max_width(92.pct())
            .background(theme::raised())
            .border_radius(12.0)
            .ring(theme::border())
            .floating()
    })
}

fn question(shell: &Rc<Shell>, asked: &Rc<Question>) -> impl IntoView + use<> {
    // A click that comes at once is the second one of a double click, and was meant for what was there before.
    const UNREAD: Duration = Duration::from_millis(500);
    let (is_new, is_early) = (Rc::new(Cell::new(asked.is_about_loss)), Rc::new(Cell::new(false)));
    let read = is_new.clone();
    Timer::after(UNREAD, move || read.set(false));
    let mut stops = Vec::new();
    let mut buttons = Vec::new();
    for choice in &asked.choices {
        let (shell, action, is_early) = (shell.clone(), choice.action.clone(), is_early.clone());
        let label = choice.label.clone();
        let act = move || {
            if !is_early.take() {
                shell.close_over();
                action(&shell);
            }
        };
        let (view, id) = stop_button(label, choice.emphasis, act);
        stops.push(id);
        buttons.push(view);
    }
    let first = stops.first().copied();
    shell.stops_over.replace(stops.clone());
    Timer::next_frame(move || {
        if let Some(first) = first {
            first.request_focus();
        }
    });
    let title = Label::new(asked.title.clone()).style(|s| s.semibold().font_size(15.0).line_height(1.35).text_wrap());
    let text = Label::new(asked.text.clone())
        .style(|s| s.color(theme::muted()).font_size(13.0).line_height(1.5).text_wrap().max_width_full());
    let width = match (asked.quotes.is_empty(), buttons.len()) {
        (false, _) => 640.0,
        (true, 3..) => 540.0,
        _ => 440.0,
    };
    let mut parts = vec![title.into_any(), text.into_any()];
    parts.extend(asked.quotes.iter().map(|(name, text)| quote(name, text).into_any()));
    let row = Stack::horizontal()
        .children(buttons)
        // The click follows at once, if there is one. What comes after it counts.
        .on_event_cont(listener::PointerUp, move |_, _| {
            is_early.set(is_new.get());
            let is_early = is_early.clone();
            Timer::next_frame(move || is_early.set(false));
        })
        .style(|s| s.width_full().justify_end().gap(8.0).padding_top(8.0));
    parts.push(row.into_any());
    sheet(parts, width)
        // A press that hits no control leaves none of them the keyboard. Floem moves it after this.
        .on_event_cont(listener::PointerDown, move |cx, _| {
            let hit = cx.hit_path.iter().flat_map(|path| path.iter());
            let is_on_one = hit.map(|part| part.owning_id()).any(|view| stops.contains(&view));
            if let Some(safe) = first.filter(|_| !is_on_one) {
                safe.request_focus();
            }
        })
        .accessible_role(floem::accesskit::Role::AlertDialog)
        .accessible_label(asked.title.clone())
        .style(|s| s.padding(20.0).gap(8.0))
}

/// A text as it is written, below its name.
fn quote(name: &str, text: &str) -> impl IntoView + use<> {
    let name = Label::new(name.to_owned()).style(|s| s.font_size(12.0).medium().color(theme::muted()));
    let text = Label::new(text.to_owned()).style(|s| {
        s.width_full()
            .text_wrap()
            .selectable(true)
            .font_family(theme::MONO.to_owned())
            .font_size(12.0)
            .line_height(1.5)
            .padding_horiz(10.0)
            .padding_vert(7.0)
    });
    let text = quiet_scroll(Scroll::new(text)).style(|s| {
        s.width_full().max_height(104.0).border_radius(6.0).background(theme::sunken()).ring(theme::border_subtle())
    });
    Stack::vertical().children((name, text)).style(|s| s.width_full().gap(4.0).padding_top(4.0))
}

/// A button with the view that gets the keyboard.
pub fn stop_button(label: String, emphasis: Emphasis, action: impl Fn() + 'static) -> (AnyView, ViewId) {
    let view = button(None, move || label.clone(), emphasis, || true, action).into_view();
    let id = view.id();
    (view.into_any(), id)
}
