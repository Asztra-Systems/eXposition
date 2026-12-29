//! What this user chose, kept in one small file beside the state: the
//! appearance, the window's place, and how the panes of each paper are arranged.
//!
//! Nothing here is needed to open or to save a paper. What cannot be read gets
//! its usual value, and what cannot be written is let go.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use floem::kurbo::Rect;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::layout::Arrangement;
use crate::reader::is_same;
use crate::theme::{Appearance, CODE_SIZE};

/// The papers used longest ago are forgotten beyond this many.
const KEPT: usize = 300;
/// The least size of the window, and that of one that has no place yet.
pub const LEAST: (f64, f64) = (980.0, 620.0);
pub const USUAL: (f64, f64) = (1440.0, 900.0);

/// Whose arrangement it is.
#[derive(Clone, Debug, PartialEq)]
pub enum Owner {
    Paper(PathBuf),
    /// Lean without a paper.
    Lean,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub appearance: Appearance,
    pub code_size: usize,
}

impl Default for Look {
    fn default() -> Self {
        Self { appearance: Appearance::default(), code_size: CODE_SIZE }
    }
}

/// Where the window is when it is neither maximized nor covers the screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub is_maximized: bool,
}

impl WindowPlace {
    pub fn new(bounds: Rect, is_maximized: bool) -> Self {
        Self { x: bounds.x0, y: bounds.y0, width: bounds.width(), height: bounds.height(), is_maximized }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(self.x, self.y, self.x + self.width, self.y + self.height)
    }

    fn is_possible(&self) -> bool {
        self.x.abs() < 1e5 && self.y.abs() < 1e5 && self.width < 1e5 && self.height < 1e5
    }
}

/// The bounds that a window gets on `screen`, the one nearest to it. It stays
/// where it was if its title bar can be reached there.
pub fn reachable(bounds: Rect, screen: Rect) -> Rect {
    /// This much of the title bar can be grasped, and lies above the taskbar.
    const GRASP: (f64, f64) = (200.0, 90.0);
    let size = (bounds.width().min(screen.width()).max(LEAST.0), bounds.height().min(screen.height()).max(LEAST.1));
    let is_small_enough = size == (bounds.width(), bounds.height());
    let seen = bounds.x1.min(screen.x1) - bounds.x0.max(screen.x0);
    if is_small_enough && seen >= GRASP.0 && bounds.y0 >= screen.y0 && bounds.y0 <= screen.y1 - GRASP.1 {
        return bounds;
    }
    let x = bounds.x0.min(screen.x1 - size.0).max(screen.x0);
    let y = bounds.y0.min(screen.y1 - size.1).max(screen.y0);
    Rect::new(x, y, x + size.0, y + size.1)
}

#[derive(Serialize, Deserialize)]
struct PaperLayout {
    paper: PathBuf,
    layout: Arrangement,
}

pub struct Preferences {
    file: PathBuf,
}

impl Preferences {
    pub fn in_folder(folder: &Path) -> Self {
        Self { file: folder.join("preferences.json") }
    }

    /// Everything in the file. `None` if there is one that cannot be read now.
    fn all(&self) -> Option<Map<String, Value>> {
        match fs::read(&self.file) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).unwrap_or_default()),
            Err(error) if error.kind() == ErrorKind::NotFound => Some(Map::new()),
            Err(_) => None,
        }
    }

    fn part<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_value(self.all()?.remove(name)?).ok()
    }

    /// Another window may have written since, so only this part changes.
    fn set(&self, name: &str, part: impl Serialize) {
        let (Some(mut all), Ok(part)) = (self.all(), serde_json::to_value(part)) else { return };
        all.insert(name.to_owned(), part);
        if let Ok(bytes) = serde_json::to_vec_pretty(&all) {
            replace(&self.file, &bytes);
        }
    }

    pub fn look(&self) -> Look {
        self.part("look").unwrap_or_default()
    }

    /// Keep what changed between two looks. The rest stays as another window
    /// may have left it.
    pub fn set_look(&self, before: Look, now: Look) {
        let kept = self.look();
        let appearance = if now.appearance == before.appearance { kept.appearance } else { now.appearance };
        let code_size = if now.code_size == before.code_size { kept.code_size } else { now.code_size };
        self.set("look", Look { appearance, code_size });
    }

    /// Whether papers are looked up when the researcher asks for it.
    pub fn lookups(&self) -> bool {
        self.part("lookups").unwrap_or(true)
    }

    pub fn set_lookups(&self, are_allowed: bool) {
        self.set("lookups", are_allowed);
    }

    pub fn window(&self) -> Option<WindowPlace> {
        let place: WindowPlace = self.part("window")?;
        let (width, height) = (place.width.max(LEAST.0), place.height.max(LEAST.1));
        Some(WindowPlace { width, height, ..place }).filter(WindowPlace::is_possible)
    }

    pub fn set_window(&self, place: WindowPlace) {
        self.set("window", place);
    }

    /// The papers, the latest last. One that cannot be read is left out.
    fn papers(&self) -> Vec<PaperLayout> {
        let papers: Vec<Value> = self.part("papers").unwrap_or_default();
        papers.into_iter().filter_map(|paper| serde_json::from_value(paper).ok()).collect()
    }

    pub fn arrangement(&self, owner: &Owner) -> Option<Arrangement> {
        let known = match owner {
            Owner::Lean => self.part("lean"),
            Owner::Paper(path) => {
                self.papers().into_iter().rev().find(|one| is_same(&one.paper, path)).map(|p| p.layout)
            }
        };
        known.map(Arrangement::within_limits)
    }

    pub fn set_arrangement(&self, owner: &Owner, layout: Arrangement) {
        let Owner::Paper(path) = owner else { return self.set("lean", layout) };
        let mut papers = self.papers();
        papers.retain(|one| !is_same(&one.paper, path));
        papers.push(PaperLayout { paper: path.clone(), layout });
        papers.drain(..papers.len().saturating_sub(KEPT));
        self.set("papers", papers);
    }
}

/// Write a whole file at once, or leave the old one.
pub fn replace(file: &Path, bytes: &[u8]) {
    let draft = file.with_extension(format!("{}.tmp", std::process::id()));
    if fs::write(&draft, bytes).is_err() || fs::rename(&draft, file).is_err() {
        let _ = fs::remove_file(&draft);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn papers_of_one_name_keep_their_own_arrangement() {
        let folder = tempfile::tempdir().unwrap();
        let paper = |folder: &str| Owner::Paper(Path::new("C:/papers").join(folder).join("main.tex"));
        let (a, b) = (Arrangement { files: false, ..Default::default() }, Arrangement::default());
        let b = Arrangement { expanded: true, pages_share: 0.4, ..b };
        let first = Preferences::in_folder(folder.path());
        first.set_arrangement(&paper("A"), a);
        // Another window.
        Preferences::in_folder(folder.path()).set_arrangement(&paper("B"), b);
        first.set_look(Look::default(), Look { appearance: Appearance::Light, code_size: 17 });
        first.set_arrangement(&Owner::Lean, Arrangement { info: false, ..Default::default() });
        first.set_arrangement(&paper("B"), Arrangement::default());
        let read = Preferences::in_folder(folder.path());
        assert_eq!(read.arrangement(&paper("A")), Some(a));
        assert_eq!(read.arrangement(&paper("B")), Some(Arrangement::default()));
        assert_eq!(read.arrangement(&paper("C")), None);
        assert_eq!(read.arrangement(&Owner::Lean).map(|lean| lean.info), Some(false));
        assert_eq!(read.look(), Look { appearance: Appearance::Light, code_size: 17 });
        // A window that still has the old theme changes only the size.
        read.set_look(Look::default(), Look { code_size: 15, ..Look::default() });
        assert_eq!(read.look(), Look { appearance: Appearance::Light, code_size: 15 });
    }

    #[test]
    fn damaged_preferences_cost_only_what_is_damaged() {
        let folder = tempfile::tempdir().unwrap();
        let (file, preferences) = (folder.path().join("preferences.json"), Preferences::in_folder(folder.path()));
        let paper = Owner::Paper("C:/a/main.tex".into());
        let some = r#"{"look": {"appearance": "sepia"}, "window": {"x": 1e300, "y": 0, "width": 5, "height": 5},
            "papers": [3, {"paper": "C:/a/main.tex", "layout": {"dock": true, "new": 1}}], "later": [1]}"#;
        fs::write(&file, some).unwrap();
        assert_eq!((preferences.look(), preferences.window()), (Look::default(), None));
        assert_eq!(preferences.arrangement(&paper), Some(Arrangement { dock: true, ..Default::default() }));
        preferences.set_look(Look::default(), Look::default());
        assert!(fs::read_to_string(&file).unwrap().contains("later"), "what a later version wrote stays");
        for damaged in ["", "[]", "{\"look\": {", "\0\0\0"] {
            fs::write(&file, damaged).unwrap();
            assert_eq!((preferences.look(), preferences.arrangement(&paper)), (Look::default(), None));
        }
        preferences.set_arrangement(&paper, Arrangement::default());
        assert!(preferences.arrangement(&paper).is_some(), "a damaged file is started over");
    }

    #[test]
    fn preferences_that_cannot_be_read_or_written_do_no_harm() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("preferences.json")).unwrap();
        let preferences = Preferences::in_folder(folder.path());
        preferences.set_look(Look::default(), Look::default());
        assert_eq!(preferences.look(), Look::default());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1, "nothing is left behind");
    }

    #[test]
    fn a_window_comes_back_where_it_can_be_reached() {
        let screen = Rect::new(0.0, 0.0, 2560.0, 1440.0);
        let at = |x: f64, y: f64, w: f64, h: f64| Rect::new(x, y, x + w, y + h);
        let usual = at(300.0, 200.0, 1440.0, 900.0);
        assert_eq!(reachable(usual, screen), usual);
        // Partly outside, but it can be grasped.
        let aside = at(2300.0, 100.0, 1440.0, 900.0);
        assert_eq!(reachable(aside, screen), aside);
        assert_eq!(reachable(at(2500.0, 100.0, 1440.0, 900.0), screen), at(1120.0, 100.0, 1440.0, 900.0));
        assert_eq!(reachable(at(-4000.0, -900.0, 1440.0, 900.0), screen), at(0.0, 0.0, 1440.0, 900.0));
        assert_eq!(reachable(at(100.0, 1400.0, 1440.0, 900.0), screen), at(100.0, 540.0, 1440.0, 900.0));
        // From a larger screen that is gone, to one left of the first.
        let left = Rect::new(-1920.0, 0.0, 0.0, 1080.0);
        assert_eq!(reachable(at(3000.0, 0.0, 3000.0, 1600.0), left), at(-1920.0, 0.0, 1920.0, 1080.0));
    }
}
