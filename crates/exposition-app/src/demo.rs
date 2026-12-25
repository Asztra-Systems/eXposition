//! The working copy of the sample paper that the demo runs on.

use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use exposition_workspace::state::State;

const PAPER: &str = include_str!("../../../examples/first-manuscript/main.tex");
/// Under this name the state remembers the copy in use.
const COPY: &str = "demo";

/// The copy used last, with everything done to it, or a new one if there is
/// none or `fresh` asks for it. Earlier copies stay where they are.
pub fn working_copy(state: &State, fresh: bool) -> io::Result<PathBuf> {
    let known = state.note(COPY).ok().flatten().map(PathBuf::from).filter(|path| path.is_file());
    match known {
        Some(path) if !fresh => Ok(path),
        _ => {
            let path = new_copy()?;
            state.set_note(COPY, &path.to_string_lossy()).map_err(io::Error::other)?;
            Ok(path)
        }
    }
}

fn new_copy() -> io::Result<PathBuf> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let folder = std::env::temp_dir().join("exposition-demo").join(now.to_string()).join("first-manuscript");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join("main.tex");
    std::fs::write(&path, PAPER)?;
    Ok(path)
}
