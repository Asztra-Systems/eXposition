//! eXposition: a paper, its source and Lemma in one window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod conversation;
mod demo;
mod explorer;
mod glow;
mod latex_style;
mod lemma;
mod manuscript;
mod paper;
mod responder;
mod session;
mod shell;
mod source;
mod theme;
mod tiles;
mod widgets;

use std::io::Cursor;
use std::path::PathBuf;

use floem::Application;
use floem::window::{Icon, RgbaIcon, Theme, WindowConfig, WindowsCornerPreference};

const USAGE: &str = "Usage: exposition [PAPER.tex | FOLDER]

Without an argument, a fresh working copy of the sample paper is opened.";

fn main() {
    let argument = std::env::args_os().nth(1);
    if argument.as_ref().is_some_and(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return;
    }
    let path = match argument.map(PathBuf::from) {
        Some(path) => match std::path::absolute(&path) {
            Ok(path) if path.exists() => path,
            _ => {
                eprintln!("{} does not exist.\n\n{USAGE}", path.display());
                std::process::exit(2);
            }
        },
        None => match demo::fresh_copy() {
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
    let window = WindowConfig::default()
        .size((1440.0, 900.0))
        .min_size((980.0, 620.0))
        .title("eXposition")
        .window_icon(window_icon())
        .show_titlebar(false)
        .undecorated_shadow(true)
        .theme_override(Theme::Dark)
        .apply_default_theme(false)
        .windows_config(|c| c.corner_preference(WindowsCornerPreference::Round).border_color(theme::BORDER));
    Application::new()
        .open_window(
            move |_| {
                let shell = shell::Shell::new().expect("a temporary folder can be made");
                shell.open(&path);
                shell::view(shell)
            },
            Some(window),
        )
        .run();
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
