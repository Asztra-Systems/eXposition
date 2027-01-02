//! The icon that stands for eXposition while no window does.

#![allow(unsafe_code)]

use std::io::Cursor;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::rehearsal::trace;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostThreadMessageW, SetTimer, TranslateMessage, WM_APP,
};

use crate::runtime::{Runtime, Status};

/// Looks at the state this often even when nothing woke the loop, which an
/// open menu can miss.
const TICK: Duration = Duration::from_millis(500);

struct Tray {
    icon: TrayIcon,
    open: MenuItem,
    quit: MenuItem,
}

/// Show the icon when it is needed, until the runtime is done. Windows wants
/// the icon and its messages on one thread, which is this one.
pub fn attend(runtime: &Arc<Runtime>) {
    // SAFETY: these take no pointers. A message to a thread that has gone, or
    // has no queue yet, is lost, which the timer makes up for.
    unsafe {
        let thread = GetCurrentThreadId();
        runtime.wake_with(move || {
            PostThreadMessageW(thread, WM_APP, 0, 0);
        });
        SetTimer(std::ptr::null_mut(), 0, TICK.as_millis() as u32, None);
    }
    let mut tray: Option<Tray> = None;
    let mut shown = None;
    while !runtime.is_done() {
        let status = runtime.status();
        if shown.as_ref() != Some(&status) {
            if status.attended {
                tray = None;
            } else {
                let tray = tray.get_or_insert_with(|| Tray::new().expect("Windows shows an icon"));
                let _ = tray.icon.set_tooltip(Some(describe(&status)));
            }
            shown = Some(status);
        }
        next_message();
        let Some(tray) = &tray else { continue };
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == tray.open.id() {
                open_window(shown.as_ref().and_then(|status| status.paper.as_deref()));
            } else if event.id == tray.quit.id() {
                runtime.quit_everything();
            }
        }
    }
}

fn next_message() {
    // SAFETY: the message is a live local that Windows fills in.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        if GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

impl Tray {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let open = MenuItem::new("Open eXposition", true, None);
        let quit = MenuItem::new("Quit eXposition", true, None);
        let menu = Menu::new();
        menu.append(&open)?;
        menu.append(&quit)?;
        let icon = TrayIconBuilder::new().with_menu(Box::new(menu)).with_icon(mark()?).build()?;
        trace("tray shown", "");
        Ok(Self { icon, open, quit })
    }
}

fn mark() -> Result<Icon, Box<dyn std::error::Error>> {
    let file = Cursor::new(include_bytes!("../../exposition-app/assets/icon.png"));
    let mut reader = png::Decoder::new(file).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("a small image")?];
    let info = reader.next_frame(&mut pixels)?;
    Ok(Icon::from_rgba(pixels, info.width, info.height)?)
}

fn describe(status: &Status) -> String {
    let paper = crate::runtime::name(status.paper.as_deref());
    match (status.working, paper.is_empty()) {
        (true, true) => "eXposition: Lemma is working".into(),
        (true, false) => format!("eXposition: Lemma is working ({paper})"),
        (false, _) => "eXposition: Lemma is not working on anything".into(),
    }
}

/// Start the desktop, which is beside this program, with the paper last worked
/// on.
fn open_window(paper: Option<&Path>) {
    let Ok(program) = std::env::current_exe() else { return };
    let mut desktop = Command::new(program.with_file_name("exposition.exe"));
    desktop.args(paper).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    match desktop.spawn() {
        Ok(child) => trace("window opened", &child.id().to_string()),
        Err(error) => trace("trouble", &format!("the window did not open: {error}")),
    }
}
