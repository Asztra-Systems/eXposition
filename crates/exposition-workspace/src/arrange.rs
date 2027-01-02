//! Making, renaming, moving and deleting what is in a project.
//!
//! Nothing here replaces a file, leaves the project, follows a link out of it or
//! deletes for good. What cannot be done that way is refused, and then nothing
//! has changed.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use xvc_base::{Kept, Older, move_without_replacing, recycle};

use crate::fence;
use crate::files;
use crate::project::{self, Kind, is_hidden};
use crate::state::{Lock, PaperId, State};

#[derive(Debug, thiserror::Error)]
pub enum ArrangeError {
    #[error("{0}")]
    Name(String),
    #[error("{0} already exists. Nothing was changed.")]
    Taken(String),
    #[error("{0} is not in this project, so it was left alone.")]
    Outside(String),
    #[error("{0} is a link to another place. Use File Explorer to change it.")]
    Link(String),
    #[error("{0} cannot be moved into itself.")]
    IntoItself(String),
    #[error("{0} is open in another eXposition window. Close it there first.")]
    Held(String),
    #[error("{0} is in use by another program. Close it there, then try again.")]
    Busy(String),
    #[error("{0} is no longer there.")]
    Gone(String),
    /// It would be deleted for good, or nobody can tell.
    #[error(
        "{0} was left where it is. Windows may not be able to keep it in the Recycle Bin, and would then delete it \
         for good."
    )]
    NoBin(String),
    #[error("Windows did not delete {0}. It is still there.")]
    Stopped(String),
    #[error("{0} is gone, but Windows did not say that it is in the Recycle Bin. Look there before you go on.")]
    Lost(String),
    #[error("{0}: {1}")]
    Io(String, io::Error),
}

type Result<T> = std::result::Result<T, ArrangeError>;

/// A project folder in which something is changed.
pub struct Project<'a> {
    pub root: &'a Path,
}

/// What a name must not be, in a sentence.
pub fn check_name(name: &str) -> Result<()> {
    let refuse = |reason: &str| Err(ArrangeError::Name(reason.to_owned()));
    if name.trim().is_empty() {
        return refuse("Type a name.");
    }
    if let Some(sign) = name.chars().find(|c| c.is_control() || r#"<>:"/\|?*"#.contains(*c)) {
        return match sign {
            '/' | '\\' => refuse("A name cannot contain a slash. Create the folder first."),
            sign if sign.is_control() => refuse("A name cannot contain control characters."),
            sign => Err(ArrangeError::Name(format!("Windows does not allow {sign} in a name."))),
        };
    }
    if name.ends_with(['.', ' ']) || name.starts_with(' ') {
        return refuse("A name cannot begin with a space, or end with a space or a dot.");
    }
    // Windows allows 255. A save needs a longer name for a moment.
    if name.encode_utf16().count() > 230 {
        return refuse("This name is too long.");
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let is_port = |prefix: &str| {
        let number = stem.strip_prefix(prefix).unwrap_or_default();
        number.chars().count() == 1 && "0123456789¹²³".contains(number)
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || is_port("COM") || is_port("LPT")
    {
        return Err(ArrangeError::Name(format!("Windows keeps the name {stem} for itself.")));
    }
    Ok(())
}

/// The same for a file, which has to be seen after it was made.
fn check_file_name(name: &str) -> Result<()> {
    check_name(name)?;
    if is_hidden(name) {
        return Err(ArrangeError::Name("Files of this kind are not shown in the project. Choose another name.".into()));
    }
    Ok(())
}

fn check_folder_name(name: &str) -> Result<()> {
    check_name(name)?;
    if name.starts_with('.') {
        return Err(ArrangeError::Name(
            "Folders whose name begins with a dot are not shown. Choose another name.".into(),
        ));
    }
    Ok(())
}

impl Project<'_> {
    fn name(&self, path: &Path) -> String {
        project::relative(self.root, path)
    }

    fn trouble(&self, path: &Path, error: io::Error) -> ArrangeError {
        // Sharing and lock violations, and what a folder in use gives.
        const IN_USE: [i32; 3] = [32, 33, 5];
        let name = self.name(path);
        match error.kind() {
            io::ErrorKind::AlreadyExists => ArrangeError::Taken(name),
            io::ErrorKind::NotFound => ArrangeError::Gone(name),
            _ if cfg!(windows) && error.raw_os_error().is_some_and(|code| IN_USE.contains(&code)) => {
                ArrangeError::Busy(name)
            }
            _ => ArrangeError::Io(name, error),
        }
    }

    /// See that something is in the project and that no link leads to it. The
    /// root itself may be one: the researcher chose it.
    fn check(&self, path: &Path) -> Result<fs::Metadata> {
        let outside = || ArrangeError::Outside(path.display().to_string());
        let below = path.strip_prefix(self.root).map_err(|_| outside())?;
        fence::check(path).map_err(|error| ArrangeError::Io(self.name(path), error))?;
        let mut at = self.root.to_path_buf();
        let mut data = fs::metadata(self.root).map_err(|error| self.trouble(self.root, error))?;
        for part in below.components() {
            let Component::Normal(part) = part else { return Err(outside()) };
            at.push(part);
            data = fs::symlink_metadata(&at).map_err(|error| self.trouble(&at, error))?;
            if data.file_type().is_symlink() {
                return Err(ArrangeError::Link(self.name(&at)));
            }
        }
        Ok(data)
    }

    /// See that something is in the project and can be reached without a link.
    pub fn check_plain(&self, path: &Path) -> Result<()> {
        self.check(path).map(|_| ())
    }

    pub(crate) fn check_folder(&self, folder: &Path) -> Result<()> {
        if self.check(folder)?.is_dir() { Ok(()) } else { Err(ArrangeError::Gone(self.name(folder))) }
    }

    /// Something that can be renamed, moved or deleted: not the project itself.
    fn check_item(&self, path: &Path) -> Result<fs::Metadata> {
        let data = self.check(path)?;
        if path == self.root { Err(ArrangeError::Outside(self.name(path))) } else { Ok(data) }
    }

    pub fn new_file(&self, folder: &Path, name: &str) -> Result<PathBuf> {
        check_file_name(name)?;
        self.check_folder(folder)?;
        let path = folder.join(name);
        File::create_new(&path).map_err(|error| self.trouble(&path, error))?;
        Ok(path)
    }

    pub fn new_folder(&self, folder: &Path, name: &str) -> Result<PathBuf> {
        check_folder_name(name)?;
        self.check_folder(folder)?;
        let path = folder.join(name);
        fs::create_dir(&path).map_err(|error| self.trouble(&path, error))?;
        Ok(path)
    }

    /// The path that something gets, once everything about it was checked.
    pub fn plan(&self, path: &Path, folder: &Path, name: &str) -> Result<PathBuf> {
        let data = self.check_item(path)?;
        if data.is_dir() {
            check_folder_name(name)?
        } else {
            check_file_name(name)?
        }
        self.check_folder(folder)?;
        if data.is_dir() && project::is_within(path, folder) {
            return Err(ArrangeError::IntoItself(self.name(path)));
        }
        let to = folder.join(name);
        // The same name in other letters is the same file.
        let same = cfg!(windows) && to.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase();
        if !same && fs::symlink_metadata(&to).is_ok() {
            return Err(ArrangeError::Taken(self.name(&to)));
        }
        Ok(to)
    }

    /// Give something another name or another folder. An item of that name that
    /// comes there at the last moment is not replaced either.
    pub fn relocate(&self, path: &Path, folder: &Path, name: &str) -> Result<PathBuf> {
        let to = self.plan(path, folder, name)?;
        if to != path {
            // The typesetter may be reading a chapter that was just written.
            files::retry(|| move_without_replacing(path, &to)).map_err(|error| match error.kind() {
                io::ErrorKind::AlreadyExists => ArrangeError::Taken(self.name(&to)),
                _ => self.trouble(path, error),
            })?;
        }
        Ok(to)
    }

    /// Put something in the Recycle Bin of Windows, or leave it. Nothing in there
    /// is lost for it.
    pub fn recycle(&self, path: &Path) -> Result<()> {
        self.check_item(path)?;
        recycle(path, Older::Stay).map_err(|kept| self.not_deleted(path, kept))
    }

    fn not_deleted(&self, path: &Path, kept: Kept) -> ArrangeError {
        match kept {
            Kept::NoBin | Kept::NoRoom | Kept::TooLarge { .. } | Kept::TooLong => ArrangeError::NoBin(self.name(path)),
            Kept::InUse => ArrangeError::Busy(self.name(path)),
            Kept::Stopped => ArrangeError::Stopped(self.name(path)),
            Kept::Lost => ArrangeError::Lost(self.name(path)),
            // Something in it could not be measured, so nobody can tell. What Windows
            // could not get at itself is `InUse`.
            Kept::Io(error)
                if matches!(error.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound)
                    && path.symlink_metadata().is_ok() =>
            {
                ArrangeError::NoBin(self.name(path))
            }
            Kept::Io(error) => self.trouble(path, error),
        }
    }

    /// Keep other windows from opening what is about to be renamed, moved or
    /// deleted, for as long as the result lives. An error if one has a file of
    /// it open. This window looks after its own, which are `except`.
    pub fn reserve(&self, state: &State, path: &Path, except: &[PathBuf]) -> Result<Vec<Lock>> {
        /// More open files than this are not looked for.
        const MOST: usize = 20_000;
        let own: Vec<PaperId> = except.iter().map(|path| PaperId::of(path)).collect();
        let files: Vec<PathBuf> = if self.check_item(path)?.is_dir() {
            let editable = |kind: Kind| kind.is_source() || kind == Kind::Lean;
            project::walk(path, MOST, || false).into_iter().filter(|e| editable(e.kind)).map(|e| e.path).collect()
        } else {
            vec![path.to_path_buf()]
        };
        let mut locks = Vec::new();
        for file in files {
            let id = PaperId::of(&file);
            let lock = state.paper_lock(&id);
            // One that was never open has none.
            if own.contains(&id) || !lock.exists() {
                continue;
            }
            match Lock::try_take(&lock) {
                Ok(Some(lock)) => locks.push(lock),
                _ => return Err(ArrangeError::Held(self.name(&file))),
            }
        }
        Ok(locks)
    }
}

/// The start of every new paper: it compiles, and the caret goes where the text
/// begins.
const PAPER: &str = "\\documentclass{article}

\\title{TITLE}
\\author{}
\\date{}

\\begin{document}
\\maketitle

Begin writing here.

\\end{document}
";
const TYPST_PAPER: &str = "#set document(title: [TITLE])
#set page(numbering: \"1\")
#set par(justify: true)
#set heading(numbering: \"1.1\")
#set math.equation(numbering: \"(1)\")

#title()

Begin writing here.
";
pub const PLACE_TO_WRITE: &str = "Begin writing here.";

/// Where a new folder of this name goes. There is nothing yet.
pub fn new_place(location: &Path, name: &str) -> Result<PathBuf> {
    check_folder_name(name)?;
    let folder = location.join(name);
    let place = Project { root: location };
    fence::check(&folder).map_err(|error| ArrangeError::Io(location.display().to_string(), error))?;
    if !location.is_dir() {
        return Err(ArrangeError::Gone(location.display().to_string()));
    }
    match fs::symlink_metadata(&folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(folder),
        Err(error) => Err(place.trouble(&folder, error)),
        Ok(_) => Err(ArrangeError::Taken(place.name(&folder))),
    }
}

/// Make a folder with a small paper in it, in LaTeX or Typst. Returns the paper. A
/// folder that is there already is left as it is.
pub fn new_paper(location: &Path, name: &str, language: Kind) -> Result<PathBuf> {
    check_folder_name(name)?;
    let place = Project { root: location };
    fence::check(location).map_err(|error| ArrangeError::Io(location.display().to_string(), error))?;
    if !location.is_dir() {
        return Err(ArrangeError::Gone(location.display().to_string()));
    }
    let folder = location.join(name);
    fs::create_dir(&folder).map_err(|error| place.trouble(&folder, error))?;
    let (path, text) = match language {
        Kind::Typst => (folder.join("main.typ"), TYPST_PAPER.replace("TITLE", &in_typst(name))),
        _ => (folder.join("main.tex"), PAPER.replace("TITLE", &in_latex(name))),
    };
    let written = File::create_new(&path).and_then(|mut file| file.write_all(text.as_bytes()));
    if let Err(error) = written {
        // Only what was just made here goes again.
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&folder);
        return Err(place.trouble(&path, error));
    }
    Ok(path)
}

/// A name as LaTeX text.
fn in_latex(name: &str) -> String {
    let mut text = String::new();
    for sign in name.chars() {
        match sign {
            '#' | '$' | '%' | '&' | '_' | '{' | '}' => text.extend(['\\', sign]),
            '^' => text.push_str("\\^{}"),
            '~' => text.push_str("\\~{}"),
            // Greek and other scripts need a font that this paper has not got.
            sign if sign > '\u{17f}' => {}
            sign => text.push(sign),
        }
    }
    text.trim().to_owned()
}

/// A name as Typst text.
fn in_typst(name: &str) -> String {
    let mut text = String::new();
    for sign in name.chars() {
        // Letters of any script are in its fonts or in those of the system.
        if sign.is_ascii_punctuation() && !",.;:!?()'\"".contains(sign) {
            text.push('\\');
        }
        text.push(sign);
    }
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Desk {
        dir: tempfile::TempDir,
    }

    impl Desk {
        fn new() -> Self {
            let desk = Self { dir: tempfile::tempdir().unwrap() };
            for (name, text) in
                [("p/main.tex", "main"), ("p/a/proof.tex", "a"), ("p/b/proof.tex", "b"), ("else/x.tex", "x")]
            {
                let path = desk.dir.path().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            desk
        }

        fn root(&self) -> PathBuf {
            self.dir.path().join("p")
        }

        fn at(&self, name: &str) -> PathBuf {
            self.root().join(name)
        }

        fn read(&self, name: &str) -> Option<String> {
            fs::read_to_string(self.at(name)).ok()
        }
    }

    #[test]
    fn names_that_windows_or_the_explorer_cannot_have_are_refused() {
        for name in
            ["", " ", "a/b", "a\\b", "a:b", "what?", "x.", "x ", " x", "CON", "nul.tex", "com1.txt", "LPT³", "a\tb"]
        {
            assert!(check_name(name).is_err(), "{name:?}");
        }
        assert!(check_name(&"x".repeat(256)).is_err());
        for name in ["Étude β.tex", "console.tex", "com10.tex", "a b.tex", "x..tex", "COM"] {
            assert!(check_name(name).is_ok(), "{name:?}");
        }
        assert!(check_file_name("main.aux").is_err() && check_file_name(".notes.md").is_err());
    }

    #[test]
    fn nothing_is_replaced_and_nothing_leaves_the_project() {
        let desk = Desk::new();
        let root = desk.root();
        let project = Project { root: &root };
        assert!(matches!(project.new_file(&root, "main.tex"), Err(ArrangeError::Taken(_))));
        assert!(matches!(project.new_folder(&root, "A"), Err(ArrangeError::Taken(_))) || !cfg!(windows));
        assert!(
            matches!(project.relocate(&desk.at("a/proof.tex"), &desk.at("b"), "proof.tex"), Err(ArrangeError::Taken(name)) if name == "b/proof.tex")
        );
        assert!(matches!(project.relocate(&desk.at("a"), &desk.at("a"), "c"), Err(ArrangeError::IntoItself(_))));
        fs::create_dir(desk.at("a/deep")).unwrap();
        assert!(matches!(project.relocate(&desk.at("a"), &desk.at("a/deep"), "a"), Err(ArrangeError::IntoItself(_))));
        let elsewhere = desk.dir.path().join("else");
        assert!(matches!(project.relocate(&desk.at("a"), &elsewhere, "a"), Err(ArrangeError::Outside(_))));
        assert!(matches!(project.relocate(&elsewhere.join("x.tex"), &root, "x.tex"), Err(ArrangeError::Outside(_))));
        assert!(matches!(
            project.relocate(&desk.at("a/../../else/x.tex"), &root, "x.tex"),
            Err(ArrangeError::Outside(_))
        ));
        assert!(matches!(project.relocate(&root, &root, "q"), Err(ArrangeError::Outside(_))));
        assert!(matches!(project.recycle(&root), Err(ArrangeError::Outside(_))));
        assert_eq!((desk.read("main.tex"), desk.read("a/proof.tex")), (Some("main".into()), Some("a".into())));
        assert_eq!(desk.read("b/proof.tex"), Some("b".into()));
        // The call itself refuses as well, whatever was seen before it.
        let error = move_without_replacing(&desk.at("a/proof.tex"), &desk.at("b/proof.tex")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(desk.read("b/proof.tex"), Some("b".into()));
    }

    #[test]
    fn files_and_folders_get_other_names_and_places() {
        let desk = Desk::new();
        let root = desk.root();
        let project = Project { root: &root };
        let made = project.new_folder(&root, "Étude β").unwrap();
        let note = project.new_file(&made, "a note.md").unwrap();
        assert_eq!(fs::read(&note).unwrap(), b"");
        assert_eq!(project.relocate(&desk.at("a"), &made, "a").unwrap(), made.join("a"));
        assert_eq!(desk.read("Étude β/a/proof.tex"), Some("a".into()));
        // Only the letters change.
        let renamed = project.relocate(&desk.at("b"), &root, "B").unwrap();
        assert!(renamed.ends_with("B"));
        let names: Vec<String> = project::list(&root).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["B", "Étude β", "main.tex"]);
        assert_eq!(desk.read("B/proof.tex"), Some("b".into()));
    }

    #[test]
    fn a_new_paper_never_touches_a_folder_that_is_there() {
        let desk = Desk::new();
        let place = desk.dir.path();
        assert!(matches!(new_paper(place, "else", Kind::Tex), Err(ArrangeError::Taken(_))));
        assert_eq!(fs::read_dir(place.join("else")).unwrap().count(), 1);
        assert!(matches!(new_paper(&place.join("missing"), "x", Kind::Tex), Err(ArrangeError::Gone(_))));
        assert!(!place.join("missing").exists());
        let paper = new_paper(place, "Sums & Séries β", Kind::Tex).unwrap();
        let text = fs::read_to_string(&paper).unwrap();
        assert!(text.contains("\\title{Sums \\& Séries}") && text.contains(PLACE_TO_WRITE));
        assert_eq!(fs::read_dir(paper.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn what_another_window_has_open_is_left_alone() {
        let desk = Desk::new();
        let state = State::open(&desk.dir.path().join("state")).unwrap();
        let root = desk.root();
        let project = Project { root: &root };
        let held = Lock::try_take(&state.paper_lock(&PaperId::of(&desk.at("a/proof.tex")))).unwrap();
        let error = project.reserve(&state, &desk.at("a"), &[]).unwrap_err();
        assert!(matches!(&error, ArrangeError::Held(name) if name == "a/proof.tex"), "{error}");
        assert!(project.reserve(&state, &desk.at("a"), &[desk.at("a/proof.tex")]).is_ok());
        assert!(project.reserve(&state, &desk.at("b"), &[]).is_ok());
        drop(held);
        let locks = project.reserve(&state, &desk.at("a"), &[]).unwrap();
        assert!(Lock::try_take(&state.paper_lock(&PaperId::of(&desk.at("a/proof.tex")))).unwrap().is_none());
        drop(locks);
    }

    #[test]
    #[cfg(windows)]
    fn a_junction_is_shown_and_never_followed() {
        let desk = Desk::new();
        let (root, target) = (desk.root(), desk.dir.path().join("else"));
        let link = desk.at("a").join("away");
        let made =
            std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap();
        assert!(made.status.success());
        let listed = project::list(&desk.at("a")).unwrap();
        assert_eq!(listed[0].kind, Kind::Link);
        assert!(project::walk(&root, 100, || false).iter().all(|entry| !entry.path.ends_with("x.tex")));
        let project = Project { root: &root };
        assert!(matches!(project.new_file(&link, "new.tex"), Err(ArrangeError::Link(_))));
        assert!(matches!(project.recycle(&link), Err(ArrangeError::Link(_))));
        assert!(matches!(project.recycle(&link.join("x.tex")), Err(ArrangeError::Link(_))));
        assert!(matches!(project.relocate(&desk.at("main.tex"), &link, "main.tex"), Err(ArrangeError::Link(_))));
        assert!(matches!(project.relocate(&link.join("x.tex"), &root, "x.tex"), Err(ArrangeError::Link(_))));
        // The folder with the link in it moves as a whole.
        project.relocate(&desk.at("a"), &desk.at("b"), "a").unwrap();
        assert_eq!(fs::read_to_string(target.join("x.tex")).unwrap(), "x");
        fs::remove_dir(desk.at("b/a/away")).unwrap();
    }

    /// To the one of the tests. No test reaches the Recycle Bin of Windows.
    #[test]
    #[cfg(windows)]
    fn what_is_deleted_goes_to_the_recycle_bin() {
        let desk = Desk::new();
        let root = desk.root();
        let project = Project { root: &root };
        project.recycle(&desk.at("a")).unwrap();
        let bin = xvc_base::fence::bin(&desk.at("a")).unwrap();
        assert_eq!(fs::read_to_string(bin.join("0/a/proof.tex")).unwrap(), "a");
        assert_eq!(project::list(&root).unwrap().len(), 2);
        // A file that is held open stays.
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(desk.at("b/proof.tex")).unwrap();
        let error = project.recycle(&desk.at("b/proof.tex")).unwrap_err();
        assert!(matches!(error, ArrangeError::Busy(_)), "{error:?}");
        drop(held);
        // So does everything where there is no bin.
        fs::write(bin.join("refuses"), "").unwrap();
        let error = project.recycle(&desk.at("b/proof.tex")).unwrap_err();
        assert!(matches!(error, ArrangeError::NoBin(_)), "{error:?}");
        assert_eq!(desk.read("b/proof.tex"), Some("b".into()));
    }

    /// The bin of the tests measures nothing. This is what the one of Windows says
    /// about a folder with another in it that may not be listed, or with a file that
    /// goes just then.
    #[test]
    #[cfg(windows)]
    fn a_folder_that_cannot_be_measured_is_neither_in_use_nor_gone() {
        const NOT_FOUND: i32 = 2;
        const ACCESS_DENIED: i32 = 5;
        let desk = Desk::new();
        let root = desk.root();
        let project = Project { root: &root };
        let said = |name, code| project.not_deleted(&desk.at(name), Kept::Io(io::Error::from_raw_os_error(code)));
        for code in [NOT_FOUND, ACCESS_DENIED] {
            let error = said("a", code);
            assert!(matches!(error, ArrangeError::NoBin(_)), "{code}: {error:?}");
        }
        assert!(matches!(said("missing", NOT_FOUND), ArrangeError::Gone(_)));
    }
}
