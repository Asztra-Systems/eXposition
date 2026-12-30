//! Text that could not be saved where it belongs, kept in the state folder until
//! it is on disk or nobody wants it any more.
//!
//! There is one file for each document. A crash while it is written leaves the
//! text before or this one, and never half of either.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::files::{ContentHash, retry};
use crate::state::{PaperId, State};

/// The text of a file that was never saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unsaved {
    /// Where it belongs, for whoever looks into the folder.
    pub path: String,
    pub text: String,
    pub bom: bool,
    /// The version on disk that it was made from.
    pub base: ContentHash,
    /// When it was kept, in milliseconds since 1970.
    pub kept: u64,
    /// One from before that nobody has decided about.
    pub earlier: Option<Box<Unsaved>>,
}

impl Unsaved {
    /// Without the texts that are nothing new.
    pub fn unless(mut self, is_known: &impl Fn(&str) -> bool) -> Option<Self> {
        let earlier = self.earlier.take().and_then(|earlier| earlier.unless(is_known));
        if is_known(&self.text) {
            return earlier;
        }
        self.earlier = earlier.map(Box::new);
        Some(self)
    }

    /// With another one after all of these.
    fn before(mut self, other: Self) -> Self {
        let earlier = self.earlier.take().map(|earlier| earlier.before(other.clone()));
        self.earlier = Some(Box::new(earlier.unwrap_or(other)));
        self
    }
}

fn place(state: &State, document: &PaperId) -> PathBuf {
    state.folder().join("unsaved").join(&document.key)
}

/// What is kept of a document, if it can be read.
pub fn find(state: &State, document: &PaperId) -> Option<Unsaved> {
    serde_json::from_slice(&retry(|| fs::read(place(state, document))).ok()?).ok()
}

/// Keep this and nothing else of a document.
pub fn keep(state: &State, document: &PaperId, text: Option<&Unsaved>) -> io::Result<()> {
    let path = place(state, document);
    let Some(text) = text else {
        return match retry(|| fs::remove_file(&path)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    };
    fs::create_dir_all(state.folder().join("unsaved"))?;
    let draft = path.with_extension("new");
    let mut file = File::create(&draft)?;
    file.write_all(&serde_json::to_vec(text)?)?;
    file.sync_all()?;
    drop(file);
    retry(|| fs::rename(&draft, &path))
}

/// The document `from` is at `to` now, and `text` of it is kept there from now on.
/// What was kept there of another one is not lost: it comes after it. Returns all of it.
pub fn carry(state: &State, text: Option<Unsaved>, from: &PaperId, to: &Path) -> io::Result<Option<Unsaved>> {
    let id = PaperId::of(to);
    if id == *from {
        return Ok(text);
    }
    let there = find(state, &id);
    let Some(mut text) = text else { return Ok(there) };
    text.path = to.display().to_string();
    let all = match there {
        Some(there) => text.before(there),
        None => text,
    };
    keep(state, &id, Some(&all))?;
    let _ = keep(state, from, None);
    Ok(Some(all))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str, earlier: Option<Unsaved>) -> Unsaved {
        let base = ContentHash::of(b"on disk");
        Unsaved { path: "a.tex".into(), text: text.into(), bom: true, base, kept: 7, earlier: earlier.map(Box::new) }
    }

    #[test]
    fn a_text_is_there_until_it_is_let_go() {
        let folder = tempfile::tempdir().unwrap();
        let state = State::open(folder.path()).unwrap();
        let document = PaperId::of(&folder.path().join("a.tex"));
        assert_eq!(find(&state, &document), None);
        keep(&state, &document, None).unwrap();
        keep(&state, &document, Some(&text("One\r\n∎", None))).unwrap();
        let both = text("Two", Some(text("One\r\n∎", None)));
        keep(&state, &document, Some(&both)).unwrap();
        assert_eq!(find(&state, &document), Some(both));
        assert_eq!(fs::read_dir(folder.path().join("unsaved")).unwrap().count(), 1, "nothing stays beside it");
        // A crash in the middle of the next one.
        fs::write(folder.path().join("unsaved").join(&document.key).with_extension("new"), "{\"path\":").unwrap();
        assert_eq!(find(&state, &document).unwrap().text, "Two");
        keep(&state, &document, None).unwrap();
        assert_eq!(find(&state, &document), None);
    }

    #[test]
    fn what_is_kept_goes_along_and_what_was_there_comes_after_it() {
        let folder = tempfile::tempdir().unwrap();
        let state = State::open(folder.path()).unwrap();
        let [from, to] = ["a.tex", "b.tex"].map(|name| folder.path().join(name));
        let [first, second] = [&from, &to].map(|path| PaperId::of(path));
        let mine = text("Three", Some(text("Two", None)));
        keep(&state, &first, Some(&mine)).unwrap();
        keep(&state, &second, Some(&text("One", None))).unwrap();
        // It stays where it is.
        assert_eq!(carry(&state, Some(mine.clone()), &first, &from).unwrap(), Some(mine.clone()));
        assert_eq!(find(&state, &first), Some(mine.clone()));
        assert_eq!(carry(&state, None, &first, &to).unwrap(), Some(text("One", None)));

        let all = carry(&state, Some(mine), &first, &to).unwrap().unwrap();
        let (path, expected) = (to.display().to_string(), text("Three", Some(text("Two", Some(text("One", None))))));
        assert_eq!(all, Unsaved { path, ..expected });
        assert_eq!((find(&state, &first), find(&state, &second)), (None, Some(all)));
    }

    #[test]
    fn what_is_known_already_is_not_offered() {
        let all = || text("Three", Some(text("Two", Some(text("One", None)))));
        assert_eq!(all().unless(&|known| known == "Two"), Some(text("Three", Some(text("One", None)))));
        assert_eq!(all().unless(&|known| known == "Three"), Some(text("Two", Some(text("One", None)))));
        assert_eq!(all().unless(&|_| true), None);
    }
}
