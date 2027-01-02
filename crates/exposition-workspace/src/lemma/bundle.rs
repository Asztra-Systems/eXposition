//! The folder that Lemma comes in, and whether it is the one that it should be.
//!
//! What may be in it is part of this program: the hash of its list, and by that of
//! every file. Nothing is looked for anywhere else, so neither another Lemma on this
//! computer nor one in a project is ever started.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::files::ContentHash;

const MANIFEST: &str = "manifest.json";
const PROGRAM: &str = "lemma.exe";
/// Longer than any list of its files.
const LONGEST_MANIFEST: u64 = 4 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Variant {
    /// A ChatGPT plan can pay, if somebody wants that.
    Full,
    KeyOnly,
}

/// A bundle that this program was made to work with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trusted {
    pub variant: Variant,
    pub revision: String,
    pub platform: String,
    pub protocol: u64,
    pub state_formats: Formats,
    /// The hash of its list of files.
    pub manifest: String,
    /// The hash of the program itself.
    pub engine: String,
}

/// The form of what Lemma keeps on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Formats {
    pub conversations: u64,
    pub evidence: u64,
}

#[derive(Deserialize)]
struct Manifest {
    variant: Variant,
    revision: String,
    platform: String,
    protocol: u64,
    state_formats: Formats,
    files: Vec<Listed>,
}

#[derive(Deserialize)]
struct Listed {
    name: String,
    bytes: u64,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bundle {
    /// By its whole path.
    pub program: PathBuf,
    pub trusted: Trusted,
    /// Parts for programs and checks that are missing, changed or strange. Without
    /// them there is a conversation and nothing that runs.
    pub damaged: Vec<String>,
}

impl Bundle {
    /// The damaged parts that programs and checks need. A notice that is gone stops
    /// nobody.
    pub fn hindrances(&self) -> Vec<String> {
        let runs = |name: &&String| ["exec/", "python/", "sat/"].iter().any(|folder| name.starts_with(folder));
        self.damaged.iter().filter(runs).cloned().collect()
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unfit {
    #[error("there is none")]
    Missing,
    #[error("{0}")]
    Changed(String),
}

/// The bundles that go with this program.
pub fn trusted() -> Vec<Trusted> {
    #[cfg(feature = "disposable")]
    if let Some(folder) = for_tests() {
        let list = fs::read(folder.join("trusted.json")).ok();
        return list.and_then(|list| serde_json::from_slice(&list).ok()).unwrap_or_default();
    }
    serde_json::from_str(include_str!("trusted.json")).expect("the list that is part of this program")
}

/// The folder that came with the program in the folder `beside`.
pub fn installed(beside: &Path) -> PathBuf {
    #[cfg(feature = "disposable")]
    if let Some(folder) = for_tests() {
        return folder.join("lemma");
    }
    beside.join("tools").join("lemma")
}

/// A build for tests can be told of a folder with a Lemma for tests, which talks to
/// nobody but the test, and with the list that it is checked against. No ordinary build
/// knows of this.
#[cfg(feature = "disposable")]
fn for_tests() -> Option<PathBuf> {
    let folder = std::env::var_os("EXPOSITION_TEST_LEMMA").map(PathBuf::from)?;
    crate::fence::check(&folder).ok()?;
    Some(folder)
}

/// See that a folder holds one of the trusted bundles, file by file.
pub fn check(folder: &Path, trusted: &[Trusted]) -> Result<Bundle, Unfit> {
    let changed = |what: &str| Unfit::Changed(what.to_owned());
    let list = folder.join(MANIFEST);
    let size = match fs::metadata(&list) {
        Ok(data) => data.len(),
        Err(_) if !folder.join(PROGRAM).exists() => return Err(Unfit::Missing),
        Err(_) => return Err(changed("the list of its files is missing")),
    };
    if size > LONGEST_MANIFEST {
        return Err(changed("the list of its files is another one"));
    }
    let bytes = fs::read(&list).map_err(|_| changed("the list of its files cannot be read"))?;
    let hash = ContentHash::of(&bytes).to_string();
    let known =
        trusted.iter().find(|one| one.manifest == hash).ok_or_else(|| changed("they are of another version"))?;
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|_| changed("the list of its files makes no sense"))?;
    let says = (&manifest.variant, &manifest.revision, &manifest.platform, manifest.protocol, manifest.state_formats);
    if says != (&known.variant, &known.revision, &known.platform, known.protocol, known.state_formats) {
        return Err(changed("the list of its files is another one"));
    }
    if known.protocol != super::PROTOCOL {
        return Err(changed("this Lemma speaks another language"));
    }

    let mut damaged = Vec::new();
    let mut expected = BTreeSet::from([MANIFEST.to_owned()]);
    for file in &manifest.files {
        expected.insert(file.name.to_lowercase());
        let fits = is_plain(&file.name) && is_as_listed(&folder.join(&file.name), file);
        let is_engine = file.name.eq_ignore_ascii_case(PROGRAM);
        if is_engine && (!fits || file.sha256 != known.engine) {
            return Err(changed("lemma.exe was changed or is missing"));
        }
        if !fits {
            damaged.push(file.name.clone());
        }
    }
    if !expected.contains(PROGRAM) {
        return Err(changed("lemma.exe is not among them"));
    }
    // Windows loads libraries from beside a program before it looks elsewhere.
    for name in found(folder, folder).into_iter().filter(|name| !expected.contains(&name.to_lowercase())) {
        if !name.contains('/') {
            return Err(Unfit::Changed(format!("{name} does not belong there")));
        }
        damaged.push(name);
    }
    let program = std::path::absolute(folder.join(PROGRAM)).map_err(|_| changed("its folder cannot be named"))?;
    Ok(Bundle { program, trusted: known.clone(), damaged })
}

/// A name below the folder that leads nowhere else.
fn is_plain(name: &str) -> bool {
    !name.contains(['\\', ':']) && Path::new(name).components().all(|part| matches!(part, Component::Normal(_)))
}

fn is_as_listed(path: &Path, listed: &Listed) -> bool {
    let is_file = fs::symlink_metadata(path).is_ok_and(|data| data.is_file() && data.len() == listed.bytes);
    is_file
        && File::open(path)
            .and_then(|mut file| ContentHash::of_all(&mut file))
            .is_ok_and(|hash| hash.to_string() == listed.sha256)
}

/// Every file below a folder, with slashes. A link counts as a file and is not followed.
fn found(root: &Path, folder: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            names.extend(found(root, &path));
        } else if let Ok(below) = path.strip_prefix(root) {
            names.push(below.to_string_lossy().replace('\\', "/"));
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Made {
        dir: tempfile::TempDir,
        trusted: Vec<Trusted>,
    }

    impl Made {
        /// A bundle in miniature, in a folder with letters of several alphabets.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let made = Self { trusted: Vec::new(), dir };
            let files = [(PROGRAM, "engine"), ("exec/lemma-exec.exe", "helper"), ("python/python.exe", "python")];
            let list = files.map(|(name, text)| {
                let path = made.folder().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, text).unwrap();
                let sha256 = ContentHash::of(text.as_bytes()).to_string();
                serde_json::json!({ "name": name, "bytes": text.len(), "sha256": sha256 })
            });
            let formats = Formats { conversations: 7, evidence: 1 };
            let list = serde_json::json!({
                "variant": "key-only", "revision": "r", "platform": "p", "protocol": 1, "state_formats": formats, "files": list,
            });
            let list = serde_json::to_vec_pretty(&list).unwrap();
            fs::write(made.folder().join(MANIFEST), &list).unwrap();
            let trusted = vec![Trusted {
                variant: Variant::KeyOnly,
                revision: "r".into(),
                platform: "p".into(),
                protocol: 1,
                state_formats: formats,
                manifest: ContentHash::of(&list).to_string(),
                engine: ContentHash::of(b"engine").to_string(),
            }];
            Self { trusted, ..made }
        }

        fn folder(&self) -> PathBuf {
            self.dir.path().join("Програма é").join("tools").join("lemma")
        }

        fn check(&self) -> Result<Bundle, Unfit> {
            check(&self.folder(), &self.trusted)
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.folder().join(name), text).unwrap();
        }
    }

    #[test]
    fn the_list_in_this_program_can_be_read() {
        let list: Vec<Trusted> = serde_json::from_str(include_str!("trusted.json")).unwrap();
        assert_eq!(list.iter().map(|one| one.variant).collect::<Vec<_>>(), [Variant::Full, Variant::KeyOnly]);
        assert!(list.iter().all(|one| one.manifest.len() == 64 && one.engine.len() == 64 && one.protocol == 1));
    }

    #[test]
    fn a_whole_bundle_is_taken_by_its_whole_path() {
        let made = Made::new();
        let bundle = made.check().unwrap();
        assert!(bundle.program.is_absolute() && bundle.program.ends_with("tools/lemma/lemma.exe"));
        assert_eq!(bundle.damaged, Vec::<String>::new());
    }

    #[test]
    fn nothing_is_started_that_is_not_what_came_with_this_program() {
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(check(&empty.path().join("lemma"), &trusted()), Err(Unfit::Missing));
        let made = Made::new();
        // Of the same length.
        made.write(PROGRAM, "enginf");
        assert!(matches!(made.check(), Err(Unfit::Changed(why)) if why.contains("lemma.exe")));
        let made = Made::new();
        made.write("version.dll", "planted");
        assert!(matches!(made.check(), Err(Unfit::Changed(why)) if why.contains("version.dll")));
        let made = Made::new();
        let list = fs::read_to_string(made.folder().join(MANIFEST)).unwrap();
        made.write(MANIFEST, &list.replace("key-only", "full"));
        assert!(matches!(made.check(), Err(Unfit::Changed(_))));
        assert!(matches!(check(&Made::new().folder(), &[]), Err(Unfit::Changed(_))), "another version");
    }

    #[test]
    fn a_damaged_part_for_programs_is_named_and_the_rest_works() {
        let made = Made::new();
        made.write("exec/lemma-exec.exe", "helpeR");
        fs::remove_file(made.folder().join("python/python.exe")).unwrap();
        made.write("python/strange.dll", "x");
        let damaged = made.check().unwrap().damaged;
        assert_eq!(damaged, ["exec/lemma-exec.exe", "python/python.exe", "python/strange.dll"]);
    }
}
