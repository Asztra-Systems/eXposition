//! For development builds only: points where Lemma can be made to wait, and a
//! trace of what both processes did.
//!
//! A hold is a file, so anything can set and release it, also while the desktop
//! is gone. Holds decide when a step happens, never what it does.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Set to `1` to write `trace.jsonl` in the state folder.
pub const TRACE_VARIABLE: &str = "EXPOSITION_TRACE";

const ENABLED: bool = cfg!(debug_assertions);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// The request is recorded; nothing was confirmed or done.
    Accepted,
    /// The edits are prepared; nothing was written.
    Edits,
    /// The file is written; the record does not say so yet.
    Written,
    /// Lean answered a question of Lemma's; the desktop did not pass it on yet.
    Inspection,
    /// The first file of an earlier version is back; the others are not.
    Restore,
}

impl Hold {
    fn file(self, folder: &Path) -> PathBuf {
        folder.join(match self {
            Self::Accepted => "hold-accepted",
            Self::Edits => "hold-edits",
            Self::Written => "hold-written",
            Self::Inspection => "hold-inspection",
            Self::Restore => "hold-restore",
        })
    }

    pub fn is_set(self, folder: &Path) -> bool {
        ENABLED && self.file(folder).exists()
    }

    pub fn set(self, folder: &Path, on: bool) {
        if !ENABLED {
            return;
        }
        let file = self.file(folder);
        let _ = if on { fs::write(file, "") } else { fs::remove_file(file) };
    }

    /// Wait here while the hold is set, unless told to give up.
    pub fn wait(self, folder: &Path, run: &str, give_up: impl Fn() -> bool) {
        if !self.is_set(folder) {
            return;
        }
        trace("held", &format!("{self:?} {run}"));
        while self.is_set(folder) && !give_up() {
            std::thread::sleep(Duration::from_millis(15));
        }
        trace("continued", &format!("{self:?} {run}"));
    }
}

static TRACE: OnceLock<Option<PathBuf>> = OnceLock::new();

pub(crate) fn trace_into(folder: &Path) {
    let wanted = ENABLED && std::env::var(TRACE_VARIABLE).is_ok_and(|value| value == "1");
    TRACE.get_or_init(|| wanted.then(|| folder.join("trace.jsonl")));
}

/// Note something this process just did.
pub fn trace(what: &str, about: &str) {
    let Some(Some(path)) = TRACE.get() else { return };
    let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let program = std::env::current_exe().ok();
    let program = program.as_deref().and_then(Path::file_stem).unwrap_or_default().to_string_lossy();
    let line = serde_json::json!({
        "at": at, "program": program, "process": std::process::id(), "what": what, "about": about,
    });
    if let Ok(mut file) = fs::File::options().create(true).append(true).open(path) {
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}
