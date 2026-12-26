//! The Lake project a Lean file belongs to, and whether it is ready.
//!
//! Lake fetches what a project lacks: a missing toolchain, a missing package,
//! one at another revision. None of that may happen because a file was opened,
//! so everything is looked at first, and the toolchain's own `lake` is started
//! rather than elan's, which would install a toolchain.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

const LAKEFILES: [&str; 2] = ["lakefile.toml", "lakefile.lean"];

/// A project whose toolchain and packages are all there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub root: PathBuf,
    /// Such as `leanprover/lean4:v4.35.0`.
    pub toolchain: String,
    pub lake: PathBuf,
}

/// The folder of the nearest Lake project around a file.
pub fn root_of(file: &Path) -> Option<PathBuf> {
    file.ancestors()
        .skip(1)
        .find(|folder| LAKEFILES.iter().any(|name| folder.join(name).is_file()))
        .map(Path::to_path_buf)
}

/// elan's folder.
pub fn elan_home() -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    set("ELAN_HOME").or_else(|| Some(set(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?.join(".elan")))
}

/// Look at everything Lake needs. An error says what is missing and how the
/// researcher can provide it.
pub fn check(root: &Path, elan: Option<&Path>) -> Result<Project, String> {
    let (toolchain, lake) = toolchain(root, elan)?;
    let manifest = root.join("lake-manifest.json");
    let text = fs::read_to_string(&manifest).map_err(|_| {
        format!(
            "{} has no lake-manifest.json, so Lake would have to choose and fetch its packages. Run “lake update” in \
             the project yourself, then try again.",
            root.display()
        )
    })?;
    let manifest: Manifest =
        serde_json::from_str(&text).map_err(|error| format!("{} could not be read: {error}.", manifest.display()))?;
    let packages = root.join(manifest.packages_dir.unwrap_or_else(|| ".lake/packages".into()));
    for package in manifest.packages.iter().filter(|package| package.kind == "git") {
        let folder = packages.join(&package.name);
        let name = &package.name;
        if !folder.is_dir() {
            return Err(format!(
                "The package {name} is not there yet, and Lake would fetch it. Run “lake exe cache get” in the project \
                 yourself, then try again."
            ));
        }
        // Lake checks a package out at its commit. It would fetch one that has
        // no commit it can tell.
        if revision(&folder).is_none_or(|now| now != package.rev) {
            return Err(format!(
                "The package {name} is not at the revision that lake-manifest.json asks for, and Lake would change it. \
                 Run “lake build” in the project yourself, then try again."
            ));
        }
        if name == "mathlib" && !folder.join(".lake/build/lib/lean/Mathlib.olean").is_file() {
            return Err(
                "Mathlib is there but was not built. Run “lake exe cache get” in the project yourself, then try again."
                    .into(),
            );
        }
    }
    Ok(Project { root: root.to_path_buf(), toolchain, lake })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    packages_dir: Option<PathBuf>,
    #[serde(default)]
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    #[serde(rename = "type")]
    kind: String,
    name: String,
    #[serde(default)]
    rev: String,
}

/// The pinned toolchain and its `lake`, if elan has installed it.
fn toolchain(root: &Path, elan: Option<&Path>) -> Result<(String, PathBuf), String> {
    let pin = fs::read_to_string(root.join("lean-toolchain")).unwrap_or_default();
    let pin =
        pin.lines().map(str::trim).find(|line| !line.is_empty()).ok_or_else(|| {
            format!("{} has no lean-toolchain file, which names its version of Lean.", root.display())
        })?;
    // The name becomes that of a folder.
    let plain = pin.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:+".contains(c));
    if !plain || pin.contains("..") || pin.starts_with(['-', '/']) {
        return Err(format!("The lean-toolchain file of {} does not name a version of Lean.", root.display()));
    }
    let elan = elan.ok_or("elan, which manages versions of Lean, was not found.")?;
    let release = pin.rsplit(':').next().unwrap_or(pin);
    let full = if pin.contains(':') || !release.starts_with(|c: char| c == 'v' || c.is_ascii_digit()) {
        pin.to_owned()
    } else {
        format!("leanprover/lean4:v{}", release.trim_start_matches('v'))
    };
    let folder = full.replace('/', "--").replace(':', "---");
    let lake = elan.join("toolchains").join(folder).join("bin").join(if cfg!(windows) { "lake.exe" } else { "lake" });
    if !lake.is_file() {
        return Err(format!(
            "The project asks for Lean “{pin}”, which is not installed. Run “elan toolchain install {pin}” yourself, \
             then try again."
        ));
    }
    Ok((full, lake))
}

/// The commit a package is at. `None` when git keeps it in another way.
fn revision(package: &Path) -> Option<String> {
    let git = package.join(".git");
    let head = fs::read_to_string(git.join("HEAD")).ok()?;
    let commit = match head.trim().strip_prefix("ref: ") {
        Some(name) => fs::read_to_string(git.join(name)).ok()?,
        None => head,
    };
    Some(commit.trim().to_owned())
}

/// The path of a file of the project itself, below its root as it was opened.
/// `None` for one of a package or of Lean. Lean names files by where they
/// really are, whatever links lead there.
pub fn own(root: &Path, path: &Path) -> Option<PathBuf> {
    let below = path.strip_prefix(root).map(Path::to_path_buf).ok().or_else(|| {
        let (real, root) = (fs::canonicalize(path).ok()?, fs::canonicalize(root).ok()?);
        real.strip_prefix(root).map(Path::to_path_buf).ok()
    })?;
    (!below.starts_with(".lake")).then(|| root.join(below))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REV: &str = "56a005855ea17e0b0958f73ec801ae140b0a1679";

    struct Desk {
        _dir: tempfile::TempDir,
        root: PathBuf,
        elan: PathBuf,
    }

    impl Desk {
        /// A project that has everything.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let (root, elan) = (dir.path().join("proofs"), dir.path().join("elan"));
            let desk = Self { _dir: dir, root, elan };
            desk.put("lakefile.toml", "name = \"proofs\"\n");
            desk.put("lean-toolchain", "leanprover/lean4:v4.35.0\n");
            let packages = format!(
                r#"{{"version": "1.1.0", "packagesDir": ".lake/packages", "packages": [{{"type": "git", "name": "mathlib", "rev": "{REV}"}}, {{"type": "path", "name": "near", "dir": "near"}}]}}"#
            );
            desk.put("lake-manifest.json", &packages);
            desk.put(".lake/packages/mathlib/.git/HEAD", &format!("{REV}\n"));
            desk.put(".lake/packages/mathlib/.lake/build/lib/lean/Mathlib.olean", "");
            let bin = desk.elan.join("toolchains/leanprover--lean4---v4.35.0/bin");
            fs::create_dir_all(&bin).unwrap();
            fs::write(bin.join(if cfg!(windows) { "lake.exe" } else { "lake" }), "").unwrap();
            desk
        }

        fn put(&self, name: &str, text: &str) {
            let path = self.root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn check(&self) -> Result<Project, String> {
            check(&self.root, Some(&self.elan))
        }
    }

    #[test]
    fn a_file_belongs_to_the_nearest_project() {
        let desk = Desk::new();
        desk.put("Deep/Er/File.lean", "");
        assert_eq!(root_of(&desk.root.join("Deep/Er/File.lean")), Some(desk.root.clone()));
        assert_eq!(root_of(&desk.elan.join("File.lean")), None);
    }

    #[test]
    fn a_complete_project_is_ready() {
        let desk = Desk::new();
        let project = desk.check().unwrap();
        assert_eq!(project.toolchain, "leanprover/lean4:v4.35.0");
        assert!(project.lake.starts_with(desk.elan.join("toolchains")), "never elan's own lake, which installs");
    }

    #[test]
    fn whatever_lake_would_fetch_is_reported_instead() {
        let missing = |name: &str, change: &dyn Fn(&Desk)| {
            let desk = Desk::new();
            change(&desk);
            let said = desk.check().expect_err(name);
            assert!(said.contains(name), "{said}");
        };
        missing("lean-toolchain", &|desk| fs::remove_file(desk.root.join("lean-toolchain")).unwrap());
        missing("v4.36.0", &|desk| desk.put("lean-toolchain", "leanprover/lean4:v4.36.0"));
        missing("stable", &|desk| desk.put("lean-toolchain", "stable"));
        missing("lean-toolchain", &|desk| desk.put("lean-toolchain", "../../somewhere"));
        missing("lake-manifest.json", &|desk| fs::remove_file(desk.root.join("lake-manifest.json")).unwrap());
        missing("mathlib", &|desk| fs::remove_dir_all(desk.root.join(".lake/packages/mathlib")).unwrap());
        missing("mathlib", &|desk| desk.put(".lake/packages/mathlib/.git/HEAD", &REV.replace("56", "65")));
        missing("mathlib", &|desk| fs::remove_file(desk.root.join(".lake/packages/mathlib/.git/HEAD")).unwrap());
        missing("cache get", &|desk| {
            fs::remove_file(desk.root.join(".lake/packages/mathlib/.lake/build/lib/lean/Mathlib.olean")).unwrap();
        });
        let desk = Desk::new();
        assert!(check(&desk.root, None).unwrap_err().contains("elan"));
    }

    #[test]
    fn files_of_packages_do_not_belong_to_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        for folder in ["project/Demo", "project/.lake/packages/mathlib", "elsewhere"] {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        let write = |path: &str| {
            let path = dir.path().join(path);
            fs::write(&path, "").unwrap();
            path
        };
        let mine = write("project/Demo/Order.lean");
        assert_eq!(own(&root, &mine), Some(mine.clone()));
        // The same file by its real name.
        assert_eq!(own(&root, &fs::canonicalize(&mine).unwrap()), Some(mine));
        assert_eq!(own(&root, &write("project/.lake/packages/mathlib/Order.lean")), None);
        assert_eq!(own(&root, &write("elsewhere/Order.lean")), None);
    }
}
