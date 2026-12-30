//! How the panes are arranged, and how the room of the window is shared out.
//!
//! An [`Arrangement`] is what the researcher chose. What is drawn is worked out
//! from it and from the room there is, so that a window that was small for a
//! while gets its proportions back.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use floem::kurbo::Size;
use floem::prelude::*;
use serde::{Deserialize, Serialize};

use crate::preferences::{Owner, Preferences};
use crate::theme::GAP;

/// How narrow and how wide the file list may be.
pub const FILES: (f64, f64) = (180.0, 420.0);
pub const MIN_COLUMN: f64 = 360.0;
const MIN_ROW: f64 = 120.0;
/// InfoView beside the code, and the code beside it.
const MIN_INFO: f64 = 284.0;
const MIN_CODE: f64 = 240.0;
const SHARES: (f64, f64) = (0.1, 0.9);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    Below,
    Right,
}

/// Which panes are wanted and how large. Shares are of the room that two panes
/// divide.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrangement {
    pub files: bool,
    pub files_width: f64,
    pub pages: bool,
    pub pages_share: f64,
    /// Lemma has the whole working area.
    pub expanded: bool,
    /// Lemma is below the tabs.
    pub dock: bool,
    pub dock_share: f64,
    pub info: bool,
    /// Where InfoView was put, if it was.
    pub info_placement: Option<Placement>,
    pub info_rows: f64,
    pub info_columns: f64,
}

impl Default for Arrangement {
    fn default() -> Self {
        Self {
            files: true,
            files_width: 228.0,
            pages: true,
            pages_share: 0.5,
            expanded: false,
            dock: false,
            dock_share: 0.46,
            info: true,
            info_placement: None,
            info_rows: 0.44,
            info_columns: 0.42,
        }
    }
}

impl Arrangement {
    /// With every size within what can be shown.
    pub fn within_limits(self) -> Self {
        Self {
            files_width: self.files_width.clamp(FILES.0, FILES.1),
            pages_share: share(self.pages_share),
            dock_share: share(self.dock_share),
            info_rows: share(self.info_rows),
            info_columns: share(self.info_columns),
            ..self
        }
    }
}

/// The arrangement that is shown, whose it is, and the room that there is for it. What the researcher changes in it is
/// remembered for that owner.
pub struct ShownArrangement {
    layout: RwSignal<Arrangement>,
    preferences: Rc<Preferences>,
    owner: RefCell<Option<Owner>>,
    /// How it was when it was saved last.
    kept: Cell<Arrangement>,
    /// Counts the changes, so that a timer knows whether another one came since.
    saving: Cell<u64>,
    /// The size of what lies between the title bar and the status bar.
    pub body: RwSignal<Size>,
}

impl ShownArrangement {
    pub fn new(scope: Scope, preferences: Rc<Preferences>, layout: RwSignal<Arrangement>) -> Rc<Self> {
        Rc::new(Self {
            layout,
            preferences,
            owner: RefCell::default(),
            kept: Cell::default(),
            saving: Cell::default(),
            body: scope.create_rw_signal(Size::new(1440.0, 828.0)),
        })
    }

    /// Save it from now on whenever it was changed.
    pub fn follow(self: &Rc<Self>, scope: Scope) {
        let (this, layout) = (Rc::downgrade(self), self.layout);
        scope.create_effect(move |_| {
            layout.track();
            if let Some(this) = this.upgrade() {
                this.save_soon();
            }
        });
    }

    pub fn owner(&self) -> Option<Owner> {
        self.owner.borrow().clone()
    }

    /// Show the one that is remembered for this owner, or else the `usual` one.
    pub fn show_that_of(&self, owner: Option<Owner>, usual: impl FnOnce(Option<&Owner>) -> Arrangement) {
        self.save();
        let known = owner.as_ref().and_then(|owner| self.preferences.arrangement(owner));
        let layout = known.unwrap_or_else(|| usual(owner.as_ref()));
        self.owner.replace(owner);
        self.show(layout);
    }

    /// Show one that nobody chose here, and that need not be saved for that reason.
    pub fn show(&self, layout: Arrangement) {
        self.kept.set(layout);
        self.layout.set(layout);
    }

    /// Save once nothing has moved for a moment.
    fn save_soon(self: &Rc<Self>) {
        let count = self.saving.get() + 1;
        self.saving.set(count);
        let this = self.clone();
        Timer::after(Duration::from_millis(400), move || {
            if this.saving.get() == count {
                this.save();
            }
        });
    }

    pub fn save(&self) {
        let layout = self.layout.get_untracked();
        if self.kept.replace(layout) != layout
            && let Some(owner) = &*self.owner.borrow()
        {
            self.preferences.set_arrangement(owner, layout);
        }
    }

    /// Change a size, as its divider does. `shown` tells what is drawn of it. Where there is no room for the change, the
    /// size that is remembered stays as it was.
    pub fn resize(&self, shown: impl Fn() -> f64, change: impl Fn(&mut Arrangement)) {
        let layout = self.layout;
        Effect::batch(|| {
            Effect::untrack(|| {
                let (before, size) = (layout.get(), shown());
                layout.update(change);
                if shown() == size {
                    layout.set(before);
                }
            });
        });
    }
}

pub fn share(share: f64) -> f64 {
    share.clamp(SHARES.0, SHARES.1)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    pub files: f64,
    pub work: f64,
    pub pages: f64,
}

impl Columns {
    /// Share out `width` between the file list, if it is wanted and this wide, the
    /// working area, where the open documents need at `least` so much, and the
    /// pages, if they are shown and have this share. When it gets tight the file
    /// list gives way first. If that is not enough it goes, and the pages get
    /// narrower.
    pub fn of(width: f64, least: f64, files: Option<f64>, pages: Option<f64>) -> Self {
        let work = least.max(MIN_COLUMN);
        let (room, needed) = if pages.is_some() { (width - GAP, MIN_COLUMN + work) } else { (width, work) };
        let files = files.map_or(0.0, |wanted| wanted.min(room - needed - GAP).round());
        let (files, rest) = if files < FILES.0 { (0.0, room) } else { (files, room - files - GAP) };
        let rest = rest.max(0.0);
        let pages = pages.map_or(0.0, |share| fit(rest * share, MIN_COLUMN, work, rest));
        Self { files, work: rest - pages, pages }
    }
}

/// The height of Lemma below the tabs, where the open documents need at `least`
/// so much. `stacked` tells whether InfoView is between the two.
pub fn dock_height(height: f64, least: f64, share: f64, stacked: bool) -> f64 {
    let rows = height - GAP;
    let above = least.max(MIN_ROW) + if stacked { MIN_ROW + GAP } else { 0.0 };
    (rows * share).min(rows - above).max(MIN_ROW).round()
}

/// The height of InfoView below the code, which needs at `least` so much. Both are
/// `room` high.
pub fn info_height(room: f64, least: f64, share: f64) -> f64 {
    fit(room * share, MIN_ROW, least.max(MIN_ROW), room)
}

pub fn info_width(room: f64, least: f64, share: f64) -> f64 {
    fit(room * share, MIN_INFO, least.max(MIN_INFO), room)
}

/// Whether InfoView has room beside the code, which needs at `least` so much, in a
/// working area this wide.
pub fn has_room_beside(work: f64, least: f64) -> bool {
    work >= least.max(MIN_CODE) + GAP + MIN_INFO
}

/// A size of at least `least` that leaves the `other` side of a divided space what
/// it needs. When there is not enough for both, it gets no more than its least and
/// no more than half.
fn fit(size: f64, least: f64, other: f64, room: f64) -> f64 {
    let least = least.min(room / 2.0).max(0.0);
    size.clamp(least, (room - other).max(least)).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window's least width, less its margins.
    const NARROW: f64 = 980.0 - 2.0 * GAP;

    #[test]
    fn a_narrow_window_takes_from_the_files_and_gives_it_back() {
        let of = |width| Columns::of(width, 240.0, Some(420.0), Some(0.6));
        assert_eq!(of(NARROW), Columns { files: 228.0, work: 360.0, pages: 360.0 });
        let wide = of(1904.0);
        assert_eq!((wide.files, wide.pages), (420.0, 881.0));
        assert_eq!(of(1904.0), wide);
        for files in [None, Some(180.0), Some(300.0), Some(420.0)] {
            for pages in [None, Some(0.1), Some(0.5), Some(0.9)] {
                for width in [NARROW, 1100.0, 1424.0, 2544.0] {
                    let columns = Columns::of(width, 240.0, files, pages);
                    let gaps = GAP * f64::from(u8::from(files.is_some()) + u8::from(pages.is_some()));
                    assert_eq!(columns.files + columns.work + columns.pages + gaps, width, "nothing sticks out");
                    assert!(columns.work >= MIN_COLUMN && (pages.is_none() || columns.pages >= MIN_COLUMN));
                    assert!(files.is_none() || columns.files >= FILES.0);
                }
            }
        }
    }

    #[test]
    fn documents_beside_each_other_keep_what_they_need() {
        const TWO: f64 = 2.0 * 240.0 + GAP;
        // The list gets narrower, and then it goes with its gap.
        let of = |width| Columns::of(width, TWO, Some(420.0), Some(0.6));
        assert_eq!(of(1100.0), Columns { files: 236.0, work: TWO, pages: 360.0 });
        assert_eq!(of(1040.0), Columns { files: 0.0, work: TWO, pages: 544.0 });
        assert_eq!(of(NARROW), Columns { files: 0.0, work: TWO, pages: NARROW - GAP - TWO });
        assert_eq!(Columns::of(NARROW, TWO, Some(180.0), None).files, 180.0);
        // Three have not enough in the least window. They share what the pages leave.
        let three = TWO + GAP + 240.0;
        assert_eq!(Columns::of(NARROW, three, Some(180.0), Some(0.9)).pages, MIN_COLUMN);
        for share in [0.1, 0.5, 0.9] {
            let columns = Columns::of(1424.0, three, Some(300.0), Some(share));
            assert!(columns.work >= three && columns.pages >= MIN_COLUMN && columns.files >= FILES.0, "{columns:?}");
            assert!(900.0 - info_width(900.0, TWO, share) >= TWO);
        }
        assert!(!has_room_beside(TWO + MIN_INFO, TWO) && has_room_beside(TWO + GAP + MIN_INFO, TWO));
    }

    #[test]
    fn a_low_window_leaves_room_for_every_row() {
        let body = 620.0 - 72.0;
        for share in [0.1, 0.46, 0.9] {
            for least in [MIN_ROW, 2.0 * MIN_ROW + GAP] {
                let dock = dock_height(body, least, share, true);
                let room = body - dock - GAP - GAP;
                let info = info_height(room, least, share);
                assert!(dock >= MIN_ROW && info >= MIN_ROW && room - info >= least, "{dock} {info} {room}");
            }
        }
        assert!(!has_room_beside(MIN_COLUMN, 240.0) && has_room_beside(590.0, 240.0));
    }

    #[test]
    fn what_was_remembered_wrongly_is_put_right() {
        let odd = r#"{"files_width": -4e300, "pages_share": 7, "dock": true, "tabs": ["a"]}"#;
        let read = serde_json::from_str::<Arrangement>(odd).unwrap().within_limits();
        assert_eq!(read, Arrangement { files_width: 180.0, pages_share: 0.9, dock: true, ..Default::default() });
    }
}
