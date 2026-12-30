//! A small file of this user in JSON, such as the preferences. Nothing in one is
//! needed to open or to save a paper.

use std::cell::RefCell;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use exposition_workspace::export;
use serde::Serialize;
use serde::de::DeserializeOwned;
use xvc_base::move_without_replacing;

/// It is read again for each question, as another window may have written it.
pub struct Kept {
    file: PathBuf,
    /// Where one that made no sense is now.
    aside: RefCell<Option<PathBuf>>,
}

impl Kept {
    pub fn new(file: PathBuf) -> Self {
        Self { file, aside: RefCell::default() }
    }

    /// What is in it: nothing yet if it is not there. `None` if there is one
    /// that cannot be read now, which must not be written over.
    ///
    /// One that makes no sense gets another name, and a new one can begin.
    pub fn read<T: DeserializeOwned + Default>(&self) -> Option<T> {
        let bytes = match fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Some(T::default()),
            Err(_) => return None,
        };
        if let Ok(read) = serde_json::from_slice(&bytes) {
            return Some(read);
        }
        self.set_aside().then(T::default)
    }

    fn set_aside(&self) -> bool {
        const MOST: u32 = 100;
        for number in 1..=MOST {
            let name = self.file.with_extension(format!("damaged-{number}.json"));
            match move_without_replacing(&self.file, &name) {
                Ok(()) => {
                    self.aside.replace(Some(name));
                    return true;
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => (),
                Err(_) => return false,
            }
        }
        false
    }

    /// Where the last damaged one was put. That is told once.
    pub fn take_aside(&self) -> Option<PathBuf> {
        self.aside.take()
    }

    /// Write all of it, or leave the old one. What cannot be written is let go.
    pub fn write(&self, all: &impl Serialize) {
        if let Ok(bytes) = serde_json::to_vec_pretty(all) {
            let _ = export::save(&self.file, &bytes);
        }
    }
}

/// What to say about files that were set aside.
pub fn told(aside: &[PathBuf]) -> Option<String> {
    let name = |path: &PathBuf| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let folder = aside.first()?.parent().unwrap_or(Path::new("")).display();
    let (what, are) = match aside {
        [one] => (format!("{} was", name(one)), "It is"),
        all => (format!("{} were", all.iter().map(name).collect::<Vec<_>>().join(" and ")), "They are"),
    };
    Some(format!(
        "{what} damaged and could not be read, so eXposition starts without what was kept there. {are} still in {folder}."
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value};

    use super::*;

    type All = Map<String, Value>;

    #[test]
    fn a_damaged_file_is_set_aside_and_never_written_over() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("some.json");
        let kept = Kept::new(file.clone());
        assert!(kept.read::<All>().unwrap().is_empty() && kept.take_aside().is_none(), "there is none yet");
        for (number, damaged) in ["{\"look\": {", "[]", "\0\0\0"].into_iter().enumerate() {
            fs::write(&file, damaged).unwrap();
            assert!(kept.read::<All>().unwrap().is_empty());
            kept.write(&serde_json::json!({ "number": number }));
            assert_eq!(kept.read::<All>().unwrap()["number"], number);
            let aside = kept.take_aside().unwrap();
            assert_eq!(aside, folder.path().join(format!("some.damaged-{}.json", number + 1)));
            assert_eq!(fs::read_to_string(&aside).unwrap(), damaged);
            assert!(told(&[aside]).unwrap().starts_with(&format!("some.damaged-{}.json was damaged", number + 1)));
            assert_eq!(kept.take_aside(), None, "it is told once");
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 4, "no draft is left behind");
    }

    #[test]
    fn a_file_that_cannot_be_read_now_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("some.json");
        fs::create_dir(&file).unwrap();
        let kept = Kept::new(file.clone());
        assert!(kept.read::<All>().is_none());
        kept.write(&All::new());
        assert!(file.is_dir() && kept.take_aside().is_none());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1, "nothing is left behind");
    }
}
