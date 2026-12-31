//! The regions of the window, and which of them has the keyboard.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use floem::ViewId;
use floem::prelude::*;
use floem::ui_events::keyboard::{Code, KeyboardEvent};

/// The parts of the window that can have the keyboard, in reading order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Region {
    Files,
    /// The tabs with what is in front, or Settings.
    Tabs,
    InfoView,
    Lemma,
    Pages,
}

const REGIONS: [Region; 5] = [Region::Files, Region::Tabs, Region::InfoView, Region::Lemma, Region::Pages];

/// The region after `from`, or before it, of those that are `shown`.
fn next_region(from: Option<Region>, forward: bool, shown: impl Fn(Region) -> bool) -> Option<Region> {
    let count = REGIONS.len();
    let at = from.and_then(|from| REGIONS.iter().position(|region| *region == from));
    let step = |by: usize| match (at, forward) {
        (Some(at), true) => (at + by) % count,
        (Some(at), false) => (at + count - by) % count,
        (None, true) => by - 1,
        (None, false) => count - by,
    };
    (1..=count).map(|by| REGIONS[step(by)]).find(|region| shown(*region))
}

/// The view that has the keyboard, and whether something lies over the window. That gets the keys as soon as it is there,
/// and the keyboard a moment later.
pub type Holder = (Option<ViewId>, bool);

/// Where the keyboard is, and what gets it in a region that has no text of its own.
pub struct Keyboard {
    /// The region that has it, or had it last.
    pub region: RwSignal<Option<Region>>,
    /// The view that has it. While a press is on its way, this is still the one that had it before.
    pub view: Cell<Option<ViewId>>,
    /// The region was reached with a key, so it is marked.
    is_marked: RwSignal<bool>,
    stops: RefCell<HashMap<Region, ViewId>>,
    pub first_setting: Cell<Option<ViewId>>,
    /// Where it was before Settings.
    pub(super) before_settings: Cell<Option<Region>>,
    /// Where it was before the last press.
    pub before_press: Cell<Option<(Option<ViewId>, Option<Region>)>>,
    /// What had it before the menu of a tab.
    pub before_menu: Cell<Option<ViewId>>,
    /// Where it was when each Enter, or Escape, went down last.
    pressed_in: RefCell<HashMap<Code, Holder>>,
}

thread_local! {
    /// The key that went down last has done what it was for, in a list that lies in a text and leaves it the keyboard.
    static IS_SPENT: Cell<bool> = const { Cell::new(false) };
}

/// Such a list has used this key. If that chose something or put the list away, the repeats are not for the text.
pub fn spend(key: &Key) {
    if matches!(key, Key::Named(NamedKey::Enter | NamedKey::Tab | NamedKey::Escape)) {
        IS_SPENT.set(true);
    }
}

impl Keyboard {
    pub fn new(scope: Scope) -> Self {
        Self {
            region: scope.create_rw_signal(None),
            view: Cell::default(),
            is_marked: scope.create_rw_signal(false),
            stops: RefCell::default(),
            first_setting: Cell::default(),
            before_settings: Cell::default(),
            before_press: Cell::default(),
            before_menu: Cell::default(),
            pressed_in: RefCell::default(),
        }
    }

    /// Whether this is the repeat of an Enter, or an Escape, that went down where the keyboard was before, or in another
    /// window. That one has chosen something or put it away, and is not for the text that has the keyboard since. Nothing
    /// has to be heard of its release, which another window may get: the next press counts by itself. Every other key
    /// goes on, unless it was spent, since some of them lead from one view to the next for as long as they are held.
    pub fn is_left_over(&self, pressed: &KeyboardEvent, holder: Holder) -> bool {
        if !pressed.repeat {
            IS_SPENT.set(false);
            // While text is composed, the same key has another name, and that press is for nothing here.
            self.pressed_in.borrow_mut().remove(&pressed.code);
        } else if IS_SPENT.get() || pressed.key == Key::Named(NamedKey::Escape) {
            // Escape puts away one thing for each press.
            return true;
        }
        if !matches!(pressed.key, Key::Named(NamedKey::Enter | NamedKey::Escape)) {
            return false;
        }
        let mut pressed_in = self.pressed_in.borrow_mut();
        if pressed.repeat {
            return pressed_in.get(&pressed.code).is_none_or(|before| *before != holder);
        }
        pressed_in.insert(pressed.code, holder);
        false
    }

    /// Another window gets the keys now. One that goes down there may still be held when this one has them again.
    pub fn forget_presses(&self) {
        self.pressed_in.borrow_mut().clear();
        IS_SPENT.set(false);
    }

    /// Whether a key led to this region.
    pub fn is_marked_at(&self, region: Region) -> bool {
        self.is_marked.get() && self.region.get() == Some(region)
    }

    pub fn unmark(&self) {
        self.is_marked.set(false);
    }

    /// Go on to the next region of those that are `shown`, or back to the one before, and mark it.
    pub fn step(&self, forward: bool, shown: impl Fn(Region) -> bool) -> Option<Region> {
        let next = next_region(self.region.get_untracked(), forward, shown)?;
        self.is_marked.set(true);
        self.region.set(Some(next));
        Some(next)
    }

    /// Have this view get it in a region that has no text of its own.
    pub fn set_stop(&self, region: Region, view: ViewId) {
        self.stops.borrow_mut().insert(region, view);
    }

    pub fn stop(&self, region: Region) -> Option<ViewId> {
        self.stops.borrow().get(&region).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_through_the_regions_skips_the_hidden_ones() {
        use Region::*;
        let shown = |region| !matches!(region, InfoView | Lemma);
        let walk = |from, forward| next_region(from, forward, shown);
        assert_eq!([walk(None, true), walk(None, false)], [Some(Files), Some(Pages)]);
        assert_eq!([walk(Some(Tabs), true), walk(Some(Pages), true)], [Some(Pages), Some(Files)]);
        assert_eq!([walk(Some(Pages), false), walk(Some(Files), false)], [Some(Tabs), Some(Pages)]);
        // From a region that was hidden meanwhile, and with nothing to go to.
        assert_eq!(walk(Some(Lemma), true), Some(Pages));
        assert_eq!(next_region(Some(Tabs), true, |_| false), None);
    }
}
