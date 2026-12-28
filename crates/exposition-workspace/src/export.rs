//! What leaves a project: its pages, and an archive of its sources.
//!
//! The archive holds what the paper was made from, as LaTeX, latexmk or
//! Typst recorded it, and nothing else of the folder.

use std::fs;
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::builds::Input;
use crate::fence;
use crate::files::{ContentHash, retry};
use crate::project::{Kind, is_within, relative};

pub struct Archive {
    pub bytes: Vec<u8>,
    /// What is in it, the main document first.
    pub names: Vec<String>,
    /// Files of the paper that lie outside of its project. They are not in it.
    pub outside: Vec<PathBuf>,
}

/// Pack the main document and the files that go with it. Nothing if one of them
/// is not what was compiled any more.
///
/// The folder of the main document is the top, since that is where LaTeX counts
/// from. If a file lies above it, the top is the folder of the project. For Typst
/// it always is, since that is what a path with a slash before it counts from.
pub fn archive(project: &Path, main: (&Path, ContentHash), inputs: &[Input]) -> io::Result<Option<Archive>> {
    let (main, hash) = main;
    let folder = main.parent().unwrap_or(project);
    let (inside, outside): (Vec<&Input>, Vec<&Input>) =
        inputs.iter().partition(|input| is_within(project, input.path()) || is_within(folder, input.path()));
    let is_typst = Kind::of(main) == Kind::Typst && is_within(project, main);
    let is_whole = !is_typst && inside.iter().all(|input| is_within(folder, input.path()));
    let top = if is_whole { folder } else { project };

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).large_file(false);
    let mut names = Vec::new();
    let mut add = |path: &Path, bytes: &[u8]| {
        let name = relative(top, path);
        writer.start_file(name.as_str(), options).map_err(io::Error::other)?;
        writer.write_all(bytes)?;
        names.push(name);
        io::Result::Ok(())
    };
    let bytes = retry(|| fs::read(main))?;
    if ContentHash::of(&bytes) != hash {
        return Ok(None);
    }
    add(main, &bytes)?;
    for input in inside {
        let bytes = retry(|| fs::read(input.path()))?;
        if Input::of(input.path()) != *input {
            return Ok(None);
        }
        add(input.path(), &bytes)?;
    }
    let bytes = writer.finish().map_err(io::Error::other)?.into_inner();
    let outside = outside.into_iter().map(|input| input.path().to_path_buf()).collect();
    Ok(Some(Archive { bytes, names, outside }))
}

/// Write a file that the researcher chose a place for, whole or not at all.
pub fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fence::check(path)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let draft = path.with_file_name(format!(".{name}.{}.saving", std::process::id()));
    let written = fs::write(&draft, bytes).and_then(|()| retry(|| fs::rename(&draft, path)));
    if written.is_err() {
        let _ = fs::remove_file(&draft);
    }
    written
}

/// A copy of the pages for other programs to open. They may keep it open, and
/// then the next one gets another name. Builds never touch these.
pub fn copy_for_others(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    const MOST: u32 = 50;
    fs::create_dir_all(folder)?;
    let mut last = io::Error::other("there are too many copies");
    for number in 1..=MOST {
        let path = folder.join(if number == 1 { format!("{name}.pdf") } else { format!("{name} ({number}).pdf") });
        if fs::read(&path).is_ok_and(|known| known == bytes) {
            return Ok(path);
        }
        match fs::write(&path, bytes) {
            Ok(()) => return Ok(path),
            Err(error) => last = error,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn unpacked(archive: &Archive) -> Vec<(String, String)> {
        let mut zip = zip::ZipArchive::new(Cursor::new(&archive.bytes)).unwrap();
        let read = |index| {
            let mut file = zip.by_index(index).unwrap();
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            (file.name().unwrap().into_owned(), text)
        };
        (0..archive.names.len()).map(read).collect()
    }

    #[test]
    fn an_archive_holds_what_the_paper_is_made_of() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("book");
        for (name, text) in [
            ("book/paper/main.tex", "main"),
            ("book/paper/réfs/a b.bib", "refs"),
            ("book/shared/macros.sty", "macros"),
            ("book/paper/data.csv", "not read"),
            ("elsewhere/figure.tex", "figure"),
        ] {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let main = project.join("paper/main.tex");
        let input = |name: &str| Input::of(&dir.path().join(name));
        let hash = ContentHash::of(b"main");
        let pack = |inputs: &[Input]| archive(&project, (&main, hash), inputs).unwrap();
        let own = pack(&[input("book/paper/réfs/a b.bib")]).unwrap();
        assert_eq!(
            unpacked(&own),
            [("main.tex".into(), "main".into()), ("réfs/a b.bib".to_owned(), "refs".to_owned())]
        );
        assert!(own.outside.is_empty());
        let all = [input("book/paper/réfs/a b.bib"), input("book/shared/macros.sty"), input("elsewhere/figure.tex")];
        #[cfg(windows)]
        {
            // As another program may have written it.
            let loud = Input::of(Path::new(&project.join("PAPER/réfs/a b.bib").to_string_lossy().to_uppercase()));
            assert_eq!(pack(&[loud]).unwrap().names, ["main.tex", "RÉFS/A B.BIB"]);
        }
        let wide = pack(&all).unwrap();
        assert_eq!(wide.names, ["paper/main.tex", "paper/réfs/a b.bib", "shared/macros.sty"]);
        assert_eq!(wide.outside, [dir.path().join("elsewhere/figure.tex")]);
        // Something was saved since.
        fs::write(project.join("shared/macros.sty"), "other").unwrap();
        assert!(pack(&all).is_none());
        assert!(archive(&project, (&main, ContentHash::of(b"old")), &[]).unwrap().is_none());
    }

    #[test]
    fn a_copy_that_is_open_elsewhere_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let copy = |bytes: &[u8]| copy_for_others(dir.path(), "main", bytes).unwrap();
        let first = copy(b"one");
        assert_eq!((copy(b"one"), copy(b"two")), (first.clone(), first.clone()));
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _open = fs::File::options().read(true).share_mode(1).open(&first).unwrap();
            assert_eq!(copy(b"two"), first);
            let second = copy(b"three");
            assert_eq!(second, dir.path().join("main (2).pdf"));
            assert_eq!(fs::read(&first).unwrap(), b"two");
        }
    }

    #[test]
    fn a_file_is_saved_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paper.pdf");
        save(&path, b"one").unwrap();
        save(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _open = fs::File::options().read(true).share_mode(1).open(&path).unwrap();
            assert!(save(&path, b"three").is_err());
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(save(&dir.path().join("none/paper.pdf"), b"x").is_err());
    }
}
