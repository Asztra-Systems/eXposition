//! Text that could not be saved where it belongs, kept in the state folder until
//! it is on disk or nobody wants it any more.
//!
//! There is one file for each document. A crash while it is written leaves the
//! text before or this one, and never half of either.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;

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
    fn what_is_known_already_is_not_offered() {
        let all = || text("Three", Some(text("Two", Some(text("One", None)))));
        assert_eq!(all().unless(&|known| known == "Two"), Some(text("Three", Some(text("One", None)))));
        assert_eq!(all().unless(&|known| known == "Three"), Some(text("Two", Some(text("One", None)))));
        assert_eq!(all().unless(&|_| true), None);
    }
}
