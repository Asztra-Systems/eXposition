//! Where each paper was left: the place, the zoom and the layout.
//!
//! They are kept in one small file of this user, outside the papers. A paper
//! whose content has changed only gets its zoom and layout back.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Place;
use crate::kept::Kept;

/// The papers used longest ago are forgotten beyond this many.
const KEPT: usize = 300;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Left {
    path: PathBuf,
    /// Tells whether the paper is still the same.
    pub fingerprint: String,
    pub place: Place,
}

/// Whether two paths name the same file, however they are written. The files
/// themselves are not asked.
pub fn is_same(one: &Path, other: &Path) -> bool {
    let plain = |path: &Path| {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let path = path.to_string_lossy().into_owned();
        if cfg!(windows) { path.to_lowercase() } else { path }
    };
    one == other || plain(one) == plain(other)
}

pub struct Views {
    /// Nothing for readers whose places are not worth keeping.
    pub kept: Option<Kept>,
}

impl Views {
    pub fn in_folder(folder: &Path) -> Self {
        Self { kept: Some(Kept::new(folder.join("reading.json"))) }
    }

    /// For pages that are only looked at. Nothing is kept of them.
    pub fn nowhere() -> Self {
        Self { kept: None }
    }

    pub fn is_nowhere(&self) -> bool {
        self.kept.is_none()
    }

    /// The last one is the latest. An entry that cannot be read is left out.
    /// `None` if they cannot be read now.
    fn all(&self) -> Option<Vec<Left>> {
        let entries: Vec<serde_json::Value> = self.kept.as_ref()?.read()?;
        Some(entries.into_iter().filter_map(|entry| serde_json::from_value(entry).ok()).collect())
    }

    pub fn find(&self, path: &Path) -> Option<Left> {
        self.all()?.into_iter().rev().find(|left| is_same(&left.path, path))
    }

    /// A file that is at another path now is read on where it was left.
    pub fn moved(&self, from: &Path, to: &Path) {
        if let Some(left) = self.find(from) {
            self.save(to, &left.fingerprint, left.place);
        }
    }

    /// Another window may have written since, so only this entry changes. A
    /// place that cannot be saved is not worth a message.
    pub fn save(&self, path: &Path, fingerprint: &str, place: Place) {
        let (Some(kept), Some(mut all)) = (&self.kept, self.all()) else { return };
        all.retain(|left| !is_same(&left.path, path));
        all.push(Left { path: path.to_path_buf(), fingerprint: fingerprint.to_owned(), place });
        all.drain(..all.len().saturating_sub(KEPT));
        kept.write(&all);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::placement::{Fit, Layout, Spot};
    use super::*;

    fn place(page: usize) -> Place {
        let spot = Spot { page, x: 306.0, y: 211.625 };
        Place { spot, fit: Fit::Zoom(1.37), layout: Layout::Spread, aimed: page, is_full: false }
    }

    #[test]
    fn a_place_is_found_again_and_others_stay() {
        let folder = std::env::temp_dir().join(format!("exposition-views-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (one, two) = (Path::new("C:/papers/one.pdf"), Path::new("C:/papers/two.pdf"));
        Views::in_folder(&folder).save(one, "a", place(83));
        Views::in_folder(&folder).save(two, "b", place(4));
        Views::in_folder(&folder).save(one, "a", place(15));
        let views = Views::in_folder(&folder);
        assert_eq!(views.find(one).map(|left| (left.fingerprint, left.place)), Some(("a".into(), place(15))));
        assert_eq!(views.find(two).map(|left| left.place), Some(place(4)));
        assert_eq!(views.find(Path::new("C:/papers/three.pdf")), None);
        for index in 0..KEPT + 5 {
            views.save(Path::new(&format!("{index}.pdf")), "", place(0));
        }
        assert_eq!(views.all().unwrap().len(), KEPT);
        fs::write(folder.join("reading.json"), "[{\"path\": 3}, 7").unwrap();
        assert_eq!(views.find(one), None);
        views.save(one, "a", place(2));
        assert!(views.find(one).is_some(), "a damaged file is started over");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn a_path_is_the_same_however_it_is_written() {
        let path = Path::new("C:\\Papers\\Knots.pdf");
        assert!(is_same(path, Path::new("c:/papers/more/../KNOTS.pdf")));
        assert!(!is_same(path, Path::new("C:\\Papers\\Knots2.pdf")));
    }
}
