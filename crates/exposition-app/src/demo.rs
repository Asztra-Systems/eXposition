//! A fresh working copy of the sample paper for every rehearsal.

use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const PAPER: &str = include_str!("../../../examples/first-manuscript/main.tex");

/// Write a new copy and return its path. Earlier copies stay where they are,
/// so one can be opened again.
pub fn fresh_copy() -> io::Result<PathBuf> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let folder = std::env::temp_dir().join("exposition-demo").join(now.to_string()).join("first-manuscript");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join("main.tex");
    std::fs::write(&path, PAPER)?;
    Ok(path)
}
