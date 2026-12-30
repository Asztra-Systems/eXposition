//! The regions of the window, and which of them has the keyboard.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use floem::ViewId;
use floem::prelude::*;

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
        }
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
