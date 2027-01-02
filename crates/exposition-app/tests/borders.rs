//! What may use what. Nothing else would notice when one of these is crossed.

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: impl AsRef<Path>) -> String {
    let path = root().join(path);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Every source below a folder, with its path in it.
fn sources(folder: &str) -> Vec<(String, String)> {
    let (top, mut found) = (root().join(folder), Vec::new());
    let mut folders = vec![top.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let name = path.strip_prefix(&top).unwrap().to_string_lossy().replace('\\', "/");
                found.push((name, fs::read_to_string(&path).unwrap()));
            }
        }
    }
    found
}

#[test]
fn no_terminal_and_no_git_come_with_what_is_shared() {
    let lock = read("Cargo.lock");
    let has = |name: &str| lock.contains(&format!("\nname = \"{name}\"\n"));
    let lock_is_read = has("floem") && has("xvc-core") && has("xvc-base");
    assert!(lock_is_read, "otherwise this finds nothing, whatever is there");
    for name in ["alacritty_terminal", "portable-pty", "vte", "winpty-rs", "git2", "libgit2-sys", "gix"] {
        assert!(!has(name), "{name}");
    }
}

#[test]
fn only_the_desktop_has_an_interface() {
    for package in ["exposition-workspace", "exposition-lemma", "exposition-typst"] {
        let manifest = read(format!("crates/{package}/Cargo.toml"));
        assert!(manifest.contains("[dependencies]"));
        assert!(!manifest.contains("floem") && !manifest.contains("xvc-core"), "{package}");
    }
}

/// Whatever stands behind these messages can then be replaced without the desktop.
#[test]
fn only_these_places_of_the_desktop_talk_to_the_runtime() {
    let mut users: Vec<_> = sources("crates/exposition-app/src")
        .into_iter()
        .filter(|(_, text)| text.contains("wire::") || text.contains("workspace::wire"))
        .map(|(name, _)| name)
        .filter(|name| !name.contains("tests"))
        .collect();
    users.sort();
    assert_eq!(users, ["assistant.rs", "assistant/engines.rs", "link.rs"]);
}

/// Questions are answered by the Lemma that comes along, and by nothing here.
#[test]
fn nothing_here_talks_to_a_model_or_is_called_lemma() {
    for package in ["exposition-app", "exposition-workspace", "exposition-lemma", "exposition-typst"] {
        let manifest = read(format!("crates/{package}/Cargo.toml"));
        assert!(!manifest.contains("name = \"lemma\""), "{package}");
        for (name, text) in sources(&format!("crates/{package}/src")) {
            for host in ["api.openai.com", "api.anthropic.com", "chatgpt.com", "auth.openai.com"] {
                assert!(!text.contains(host), "{package}/{name}: {host}");
            }
        }
    }
}
