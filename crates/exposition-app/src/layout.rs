//! How the panes are arranged, and how the room of the window is shared out.
//!
//! An [`Arrangement`] is what the researcher chose. What is drawn is worked out
//! from it and from the room there is, so that a window that was small for a
//! while gets its proportions back.

use serde::{Deserialize, Serialize};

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
    /// Share out `width` between the file list, if it is shown and this wide, the
    /// working area, and the pages, if they are shown and have this share. When
    /// it gets tight the file list gives way first.
    pub fn of(width: f64, files: Option<f64>, pages: Option<f64>) -> Self {
        let gaps = f64::from(u8::from(files.is_some()) + u8::from(pages.is_some()));
        let room = (width - gaps * GAP).max(0.0);
        let needed = if pages.is_some() { 2.0 * MIN_COLUMN } else { MIN_COLUMN };
        let files = files.map_or(0.0, |wanted| wanted.min(room - needed).max(FILES.0).min(room).round());
        let rest = room - files;
        let pages = pages.map_or(0.0, |share| fit(rest * share, MIN_COLUMN, rest));
        Self { files, work: rest - pages, pages }
    }
}

/// The height of Lemma below the tabs. `stacked` tells whether InfoView is
/// between the two.
pub fn dock_height(height: f64, share: f64, stacked: bool) -> f64 {
    let rows = height - GAP;
    let above = if stacked { 2.0 * MIN_ROW + GAP } else { MIN_ROW };
    (rows * share).min(rows - above).max(MIN_ROW).round()
}

/// The height of InfoView below the code. Both are `room` high.
pub fn info_height(room: f64, share: f64) -> f64 {
    fit(room * share, MIN_ROW, room)
}

pub fn info_width(room: f64, share: f64) -> f64 {
    fit(room * share, MIN_INFO, room)
}

/// Whether InfoView has room beside the code in a working area this wide.
pub fn has_room_beside(work: f64) -> bool {
    work >= MIN_CODE + GAP + MIN_INFO
}

/// A size that leaves both sides of a divided space at least `least`, or half
/// when there is not that much.
fn fit(size: f64, least: f64, room: f64) -> f64 {
    size.clamp(least.min(room / 2.0).max(0.0), (room - least).max(room / 2.0).max(0.0)).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window's least width, less its margins.
    const NARROW: f64 = 980.0 - 2.0 * GAP;

    #[test]
    fn a_narrow_window_takes_from_the_files_and_gives_it_back() {
        let of = |width| Columns::of(width, Some(420.0), Some(0.6));
        assert_eq!(of(NARROW), Columns { files: 228.0, work: 360.0, pages: 360.0 });
        let wide = of(1904.0);
        assert_eq!((wide.files, wide.pages), (420.0, 881.0));
        assert_eq!(of(1904.0), wide);
        for files in [None, Some(180.0), Some(300.0), Some(420.0)] {
            for pages in [None, Some(0.1), Some(0.5), Some(0.9)] {
                for width in [NARROW, 1100.0, 1424.0, 2544.0] {
                    let columns = Columns::of(width, files, pages);
                    let gaps = GAP * f64::from(u8::from(files.is_some()) + u8::from(pages.is_some()));
                    assert_eq!(columns.files + columns.work + columns.pages + gaps, width, "nothing sticks out");
                    assert!(columns.work >= MIN_COLUMN && (pages.is_none() || columns.pages >= MIN_COLUMN));
                    assert!(files.is_none() || columns.files >= FILES.0);
                }
            }
        }
    }

    #[test]
    fn a_low_window_leaves_room_for_every_row() {
        let body = 620.0 - 72.0;
        for share in [0.1, 0.46, 0.9] {
            let dock = dock_height(body, share, true);
            let room = body - dock - GAP - GAP;
            let info = info_height(room, share);
            assert!(dock >= MIN_ROW && info >= MIN_ROW - 1.0 && room - info >= MIN_ROW - 1.0, "{dock} {info} {room}");
        }
        assert!(!has_room_beside(MIN_COLUMN) && has_room_beside(590.0));
    }

    #[test]
    fn what_was_remembered_wrongly_is_put_right() {
        let odd = r#"{"files_width": -4e300, "pages_share": 7, "dock": true, "tabs": ["a"]}"#;
        let read = serde_json::from_str::<Arrangement>(odd).unwrap().within_limits();
        assert_eq!(read, Arrangement { files_width: 180.0, pages_share: 0.9, dock: true, ..Default::default() });
    }
}
