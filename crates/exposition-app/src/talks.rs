//! The conversations as tabs in the dock, and beside or below each other.
//!
//! They use what the open documents use for that. With only one of them there is no row of
//! tabs, and the conversation has all of the room.

use std::rc::{Rc, Weak};

use floem::AnyView;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::{Point, Size};
use floem::prelude::*;
use floem::taffy::Overflow;
use xvc_core::{Dock, Face, GroupKey, Key, Mark, Rules, STRIP, Side, TabHost, work_area};

use crate::assistant::Assistant;
use crate::assistant::thread::Thread;
use crate::menu::Menu;
use crate::shell::{Region, Shell};
use crate::tabs::words_of;
use crate::widgets::{icon, icon_of};
use crate::{lemma, theme};

/// A conversation that is smaller cannot be read.
pub const RULES: Rules = Rules { least: Size::new(240.0, 190.0), has_bottom: false };

/// What the dock asks about the conversations. It is copied into every view there.
#[derive(Clone, Copy)]
pub struct Talks {
    dock: Dock,
    shell: RwSignal<Weak<Shell>>,
}

impl Talks {
    pub fn new(shell: &Rc<Shell>) -> Self {
        Self { dock: shell.assistant.dock, shell: shell.scope.create_rw_signal(Rc::downgrade(shell)) }
    }

    fn shell(self) -> Option<Rc<Shell>> {
        self.shell.try_get_untracked()?.upgrade()
    }

    fn assistant(self) -> Option<Rc<Assistant>> {
        self.shell().map(|shell| shell.assistant.clone())
    }

    fn thread(self, tab: Key) -> Option<Rc<Thread>> {
        self.assistant()?.numbered(tab)
    }

    /// This is the one that is worked with now.
    fn use_it(self, tab: Key) {
        if self.dock.layout.with_untracked(|layout| layout.is_in_front_elsewhere(tab)) {
            self.dock.show(tab);
        }
    }
}

/// How a conversation is called in its tab.
fn name_of(thread: &Thread) -> String {
    match thread.title.get() {
        title if !title.trim().is_empty() => title,
        _ => "New conversation".into(),
    }
}

impl TabHost for Talks {
    fn dock(self) -> Dock {
        self.dock
    }

    fn face(self, tab: Key) -> Face {
        let thread = self.thread(tab).expect("a conversation that is in the window");
        let (named, about, state) = (thread.clone(), thread.clone(), thread.clone());
        let is_public = thread.is_public;
        let sign = if is_public { icon::SEARCH } else { icon::CHAT };
        Face {
            sign: icon_of(move || sign, 14.0, theme::muted).into_any(),
            name: Memo::new(move |_| name_of(&named)),
            hint: Memo::new(|_| String::new()),
            tip: Memo::new(move |_| {
                let scope = match &about.project {
                    _ if is_public => "Public search".into(),
                    Some(project) => project.shown(),
                    None => "No project".to_owned(),
                };
                format!("{}\n{scope} · {}", name_of(&about), about.provider.name())
            }),
            mark: Memo::new(move |_| {
                let waits = state.asked.with(|all| all.iter().any(|one| one.said.with(|said| said.wants_answer())));
                match (waits, state.is_busy()) {
                    (true, _) => Some(Mark { color: theme::warning().text, says: "waits for your answer" }),
                    (_, true) => Some(Mark { color: theme::accent(), says: "at work" }),
                    _ => None,
                }
            }),
            can_close: Memo::new(|_| true),
        }
    }

    fn body(self, tab: Key, is_shown: Memo<bool>) -> AnyView {
        let (Some(shell), Some(thread)) = (self.shell(), self.thread(tab)) else { return Empty::new().into_any() };
        let (seen, one) = (shell.clone(), thread.clone());
        Effect::new(move |_| {
            if is_shown.get() && seen.lemma_shows() {
                Effect::untrack(|| seen.assistant.come_into_view(&one));
            }
        });
        lemma::thread_view(&shell, &thread)
            .on_event_with_config(
                listener::FocusGained,
                EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
                move |_, _| {
                    self.use_it(tab);
                    EventPropagation::Continue
                },
            )
            .on_event_with_config(
                listener::PointerDown,
                EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
                move |_, _| {
                    self.use_it(tab);
                    EventPropagation::Continue
                },
            )
            .style(|s| s.background(theme::conversation()).border_radius(11.0))
            .into_any()
    }

    fn bar(self, _group: GroupKey) -> Option<AnyView> {
        None
    }

    fn nothing(self) -> AnyView {
        Empty::new().into_any()
    }

    /// With several of them one sees which gets what is selected in the text.
    fn outline(self, group: GroupKey) -> Option<Color> {
        let is_it = self.dock.layout.with(|layout| layout.groups().len() > 1 && layout.in_use().key == group);
        is_it.then(theme::accent)
    }

    fn choose(self, tab: Key) {
        self.dock.show(tab);
        self.focus(tab);
    }

    fn focus(self, tab: Key) {
        Timer::next_frame(move || {
            if let (Some(shell), Some(thread)) = (self.shell(), self.thread(tab))
                && !shell.is_covered()
            {
                thread.focus_composer();
            }
        });
    }

    fn return_keyboard(self) {
        if let Some(shell) = self.shell() {
            shell.return_keyboard();
        }
    }

    fn close(self, tab: Key) {
        // The press on the tab goes on its way first.
        Timer::next_frame(move || {
            let Some(shell) = self.shell() else { return };
            if let Some(words) = shell.assistant.put_away(tab) {
                shell.say(words.into());
            }
        });
    }

    fn menu(self, at: Point, tab: Key) {
        Timer::next_frame(move || {
            let Some(shell) = self.shell().filter(|_| self.thread(tab).is_some()) else { return };
            let (mut menu, mut part) = (Menu::default(), 0);
            for (step, target) in self.dock.moves(tab) {
                let (own, label) = words_of(step);
                if part != own {
                    (menu, part) = (menu.rule(), own);
                }
                menu = menu.row(label, "", move |_| {
                    self.dock.put(tab, target);
                    self.focus(tab);
                });
            }
            menu = menu.rule().row("Close", "", move |_| self.close(tab));
            shell.show_menu(menu, at);
        });
    }
}

/// All of them, below the head of the dock.
pub fn view(talks: Talks) -> impl IntoView {
    let dock = talks.dock;
    let (has_row, is_divided) = (
        Memo::new(move |_| dock.layout.with(|layout| layout.tabs().len() > 1)),
        Memo::new(move |_| dock.layout.with(|layout| layout.groups().len() > 1)),
    );
    // The dock has a line around it already, so that of the only part lies outside of it.
    let work = Stack::new().children(work_area(talks)).style(move |s| match (is_divided.get(), has_row.get()) {
        (true, _) => s.absolute().inset(6.0).inset_top(0.0),
        (_, true) => s.absolute().inset(-1.0),
        _ => s.absolute().inset(-1.0).inset_top(-1.0 - STRIP),
    });
    Stack::new().children(work).style(|s| {
        s.width_full()
            .flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .min_height(0.0)
            .overflow_x(Overflow::Hidden)
            .overflow_y(Overflow::Hidden)
            .border_bottom_left_radius(11.0)
            .border_bottom_right_radius(11.0)
    })
}

impl Shell {
    /// Begin a conversation beside the one that is used, if there is room for both.
    pub fn split_lemma(self: &Rc<Self>, side: Side) {
        if !self.assistant.has_room_for(side) {
            let where_to = if matches!(side, Side::Left | Side::Right) { "beside" } else { "below" };
            return self.say(format!(
                "There is no room for a conversation {where_to} this one. Make Lemma larger or expand it (Ctrl+E)."
            ));
        }
        let thread = self.assistant.begin_beside(side);
        Timer::next_frame(move || thread.focus_composer());
    }

    /// Go to another conversation with a key that does the same among the documents. Returns
    /// whether there is one to go to, from a conversation.
    pub fn step_talks(self: &Rc<Self>, to: impl Fn(Dock) -> Option<Key>) -> bool {
        let dock = self.assistant.dock;
        if self.region() != Some(Region::Lemma) || dock.layout.with_untracked(|layout| layout.tabs().len() < 2) {
            return false;
        }
        if let Some(tab) = to(dock) {
            Talks::new(self).choose(tab);
        }
        true
    }

    /// Put the conversations into one row again.
    pub fn reset_talks(self: &Rc<Self>) {
        if self.assistant.dock.layout.with_untracked(|layout| layout.groups().len() > 1) {
            self.assistant.dock.reset(|_| false);
        }
    }
}
