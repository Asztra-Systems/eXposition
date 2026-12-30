//! eXposition: a paper, its source, what it refers to, Lean and Lemma in one window.

// Equations and code in an answer have only the demonstration to show them yet.
#![cfg_attr(not(debug_assertions), allow(dead_code))]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod arranging;
mod bibliography;
mod bubble;
mod citing;
mod conversation;
mod demo;
mod differences;
mod explorer;
mod file;
mod finder;
mod formulas;
mod frame;
mod glow;
mod hover;
mod infoview;
mod inspect;
mod kept;
mod layout;
mod lean;
mod lean_editor;
mod lean_fixes;
mod lean_style;
mod lean_ways;
mod lemma;
mod link;
mod locating;
mod manuscript;
mod mascot;
mod menu;
mod motion;
mod names;
mod opening;
mod output;
mod over;
mod palette;
mod panes;
mod paper;
mod past;
mod past_view;
mod places;
mod popup;
mod preferences;
mod projects;
mod proofs;
mod prose;
mod publish;
mod reader;
mod reply;
mod restoring;
mod session;
mod settings;
mod sheet;
mod shell;
mod source;
mod source_style;
mod sources;
#[cfg(debug_assertions)]
mod staged;
mod start;
mod statements;
mod tabs;
mod theme;
mod tiles;
mod tracking;
mod wayfinding;
mod widgets;
mod window;
mod writing;

use std::io::Cursor;
use std::path::PathBuf;

use exposition_workspace::fence;
use exposition_workspace::state::{FOLDER_VARIABLE, State};
use floem::kurbo::Point;
use floem::window::{Icon, RgbaIcon, WindowConfig, WindowsCornerPreference};
use xvc_core::Graphics;

const USAGE: &str = "Usage: exposition [FOLDER | PAPER.tex | PAPER.typ | PAPER.pdf | FILE.lean | --demo | --fresh-demo]

Without an argument, the window begins with a new paper, a folder or a file to open, and the projects opened before. A PDF
is opened for reading and nothing else. --demo opens the working copy of the sample paper as it was left, and --fresh-demo
a new copy of it. A build for development also takes --conversation-demo: the working copy with a prepared conversation to
look at, which reaches neither Lemma nor the record.";

fn main() {
    if let Err(why) = fence::start() {
        eprintln!("{why}");
        std::process::exit(2);
    }
    let argument = std::env::args_os().nth(1);
    if argument.as_ref().is_some_and(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return;
    }
    let begun = xvc_core::begin(Graphics::PreferOpenGl);
    let Some(folder) = state_folder(State::named_folder(), cfg!(feature = "automation")) else {
        eprintln!("This build is for automated tests. Set {FOLDER_VARIABLE} to a folder of the test.");
        std::process::exit(2);
    };
    let state = match State::open(&folder) {
        Ok(state) => state,
        Err(error) => {
            eprintln!("The folder {} cannot be used: {error}", folder.display());
            std::process::exit(1);
        }
    };
    let is = |name: &str| argument.as_ref().is_some_and(|argument| argument == name);
    #[cfg(debug_assertions)]
    let is_staged = is("--conversation-demo");
    #[cfg(not(debug_assertions))]
    let is_staged = false;
    #[cfg(debug_assertions)]
    if is_staged {
        staged::turn_on();
    }
    let path = if is_staged || is("--demo") || is("--fresh-demo") {
        match demo::working_copy(&state, is("--fresh-demo")) {
            Ok(path) => Some(path),
            Err(error) => {
                eprintln!("The sample paper could not be copied: {error}");
                std::process::exit(1);
            }
        }
    } else if let Some(path) = argument.map(PathBuf::from) {
        match std::path::absolute(&path) {
            Ok(path) if path.exists() => Some(path),
            _ => {
                eprintln!("{} does not exist.\n\n{USAGE}", path.display());
                std::process::exit(2);
            }
        }
    } else {
        None
    };
    if let Some(path) = &path {
        println!("Opening {}", path.display());
    }

    #[cfg(feature = "automation")]
    let _server = serve_automation();

    xvc_core::register_fonts();
    motion::follow_system();
    let preferences = preferences::Preferences::in_folder(state.folder());
    let look = preferences.look();
    theme::set_appearance(look.appearance);
    theme::set_code_size(look.code_size);
    let place = preferences.window();
    let mut window = WindowConfig::default()
        .size(place.map_or(preferences::USUAL, |place| (place.width, place.height)))
        .min_size(preferences::LEAST)
        .title("eXposition")
        .window_icon(window_icon())
        .show_titlebar(false)
        .undecorated_shadow(true)
        .theme_override(frame::system_theme(look.appearance))
        .apply_default_theme(false)
        .windows_config(|c| c.corner_preference(WindowsCornerPreference::Round));
    if let Some(place) = place {
        window = window.position(Point::new(place.x, place.y));
    }
    xvc_core::run(begun, window, move |_| {
        let shell = shell::Shell::new(state, preferences);
        if let Some(path) = &path {
            shell.open(path);
        }
        window::view(shell)
    });
}

/// The folder that was named, or this user's own. A window that is automated
/// never gets the latter.
fn state_folder(named: Option<PathBuf>, automated: bool) -> Option<PathBuf> {
    if named.is_some() || automated {
        return named;
    }
    let home = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("HOME"));
    Some(home.map_or_else(std::env::temp_dir, PathBuf::from).join("eXposition Native"))
}

/// The mark, for the taskbar and the window switcher.
fn window_icon() -> Icon {
    let mut reader = png::Decoder::new(Cursor::new(include_bytes!("../assets/icon.png"))).read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a small image")];
    let info = reader.next_frame(&mut pixels).expect("a whole image");
    RgbaIcon::new(pixels, info.width, info.height).expect("four bytes a pixel").into()
}

/// Lets a local tool look at the window and use it. The port and the token
/// come from the environment, and only this machine can connect.
#[cfg(feature = "automation")]
fn serve_automation() -> Option<floem_mcp::McpServer> {
    let port = std::env::var("EXPOSITION_AUTOMATION_PORT").ok()?.parse().ok()?;
    let token = std::env::var("EXPOSITION_AUTOMATION_TOKEN").ok();
    floem_mcp::start(floem_mcp::Config { port, token }).inspect_err(|error| eprintln!("{error}")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // The tests would use the folders and the Recycle Bin of whoever runs them.
    const _: () = assert!(fence::IS_ON, "tests need exposition-workspace with its feature `disposable`");

    /// What Windows calls a failure ends the program in the library that draws. The function that keeps it from that
    /// comes from another crate, so only the program itself can tell that it is the one that is called.
    #[cfg(windows)]
    #[test]
    #[allow(unsafe_code)]
    fn a_picture_that_is_not_shown_ends_nothing() {
        use windows_sys::Win32::Graphics::OpenGL::SwapBuffers;
        // SAFETY: without a window there is nothing to do.
        assert_eq!(unsafe { SwapBuffers(std::ptr::null_mut()) }, 1);
    }

    #[test]
    fn an_automated_window_never_falls_back_to_the_folder_of_this_user() {
        let named = Some(PathBuf::from("a folder of the test"));
        assert_eq!(state_folder(None, true), None);
        assert_eq!(state_folder(named.clone(), true), named);
        assert_eq!(state_folder(named.clone(), false), named);
        assert!(state_folder(None, false).unwrap().ends_with("eXposition Native"));
    }
}
