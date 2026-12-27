//! eXposition: a paper, its source, what it refers to, Lean and Lemma in one window.

// Equations and code in an answer have only the demonstration to show them yet.
#![cfg_attr(not(debug_assertions), allow(dead_code))]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bubble;
mod conversation;
mod demo;
mod explorer;
mod file;
mod frame;
mod glow;
mod hover;
mod infoview;
mod latex_style;
mod layout;
mod lean;
mod lean_editor;
mod lean_style;
mod lemma;
mod link;
mod manuscript;
mod mascot;
mod motion;
mod paper;
mod preferences;
mod prose;
mod reader;
mod reply;
mod session;
mod settings;
mod shell;
mod source;
#[cfg(debug_assertions)]
mod staged;
mod theme;
mod tiles;
mod undo;
mod widgets;

use std::io::Cursor;
use std::path::PathBuf;

use exposition_workspace::state::{FOLDER_VARIABLE, State};
use floem::Application;
use floem::kurbo::Point;
use floem::window::{Icon, RgbaIcon, WindowConfig, WindowsCornerPreference};

const USAGE: &str = "Usage: exposition [PAPER.tex | PAPER.pdf | FILE.lean | FOLDER | --fresh-demo]

A PDF is opened for reading and nothing else. Without an argument, the working copy of the sample paper is opened as it was
left. --fresh-demo starts over with a new copy. A build for development also takes --conversation-demo: the working copy
with a prepared conversation to look at, which reaches neither Lemma nor the record.";

fn main() {
    let argument = std::env::args_os().nth(1);
    if argument.as_ref().is_some_and(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return;
    }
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
    #[cfg(debug_assertions)]
    let argument = argument.filter(|a| {
        let is_staged = a == "--conversation-demo";
        if is_staged {
            staged::turn_on();
        }
        !is_staged
    });
    let fresh = argument.as_ref().is_some_and(|a| a == "--fresh-demo");
    let path = match argument.filter(|_| !fresh).map(PathBuf::from) {
        Some(path) => match std::path::absolute(&path) {
            Ok(path) if path.exists() => path,
            _ => {
                eprintln!("{} does not exist.\n\n{USAGE}", path.display());
                std::process::exit(2);
            }
        },
        None => match demo::working_copy(&state, fresh) {
            Ok(path) => path,
            Err(error) => {
                eprintln!("The sample paper could not be copied: {error}");
                std::process::exit(1);
            }
        },
    };
    println!("Opening {}", path.display());

    #[cfg(feature = "automation")]
    let _server = serve_automation();

    theme::register_fonts();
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
    Application::new()
        .open_window(
            move |_| {
                let shell = shell::Shell::new(state, preferences);
                shell.open(&path);
                shell::view(shell)
            },
            Some(window),
        )
        .run();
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

    #[test]
    fn an_automated_window_never_falls_back_to_the_folder_of_this_user() {
        let named = Some(PathBuf::from("a folder of the test"));
        assert_eq!(state_folder(None, true), None);
        assert_eq!(state_folder(named.clone(), true), named);
        assert_eq!(state_folder(named.clone(), false), named);
        assert!(state_folder(None, false).unwrap().ends_with("eXposition Native"));
    }
}
