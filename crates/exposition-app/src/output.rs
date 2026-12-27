//! What the programs of the last build said, for the researcher who asks. It
//! begins at the first error.

use std::cell::Cell;
use std::rc::Rc;

use floem::Clipboard;
use floem::kurbo::{Point, Rect};
use floem::prelude::*;

use crate::over::{Over, sheet, stop_button};
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, Rows, quiet_scroll, spacer};

const ROW: f64 = 18.0;
const WIDTH: f64 = 900.0;
/// Of one letter.
const LETTER: f64 = 7.3;

pub struct Output {
    text: String,
    lines: Rc<Vec<String>>,
    /// Where the view is, and where it is to go.
    seen: Cell<Rect>,
    target: RwSignal<Option<Point>>,
}

impl Output {
    /// Go through it with the keyboard. Returns whether that was a key for it.
    pub fn key(&self, key: NamedKey) -> bool {
        let seen = self.seen.get();
        let end = self.lines.len() as f64 * ROW;
        let y = match key {
            NamedKey::ArrowUp => seen.y0 - 3.0 * ROW,
            NamedKey::ArrowDown => seen.y0 + 3.0 * ROW,
            NamedKey::PageUp => seen.y0 - seen.height() + ROW,
            NamedKey::PageDown => seen.y0 + seen.height() - ROW,
            NamedKey::Home => 0.0,
            NamedKey::End => end,
            _ => return false,
        };
        self.target.set(Some(Point::new(seen.x0, y.min(end - seen.height()).max(0.0))));
        true
    }
}

/// The line with the first error, as LaTeX writes them: "! …" or "main.tex:3: …".
fn first_error(lines: &[String]) -> Option<usize> {
    let has_place = |line: &str| {
        line.split_once(": ").and_then(|(place, _)| place.rsplit_once(':')).is_some_and(|(file, number)| {
            file.contains('.') && !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
    };
    lines.iter().position(|line| line.starts_with("! ") || has_place(line))
}

impl Shell {
    pub fn show_output(self: &Rc<Self>) {
        let Some(session) = self.session.get_untracked() else { return };
        let (shell, asked) = (Rc::downgrade(self), session.clone());
        session.paper.read_output(move |text| {
            let Some(shell) = shell.upgrade() else { return };
            if text.is_empty() {
                return asked.tell("Nothing has been compiled yet.");
            }
            let lines: Vec<String> = text.lines().map(str::to_owned).collect();
            let start = first_error(&lines).map(|line| Point::new(0.0, line.saturating_sub(2) as f64 * ROW));
            let target = shell.scope.create_rw_signal(start);
            let output = Output { text, lines: Rc::new(lines), seen: Cell::default(), target };
            shell.show_over(Over::Output(Rc::new(output)));
        });
    }
}

pub fn view(shell: &Rc<Shell>, output: &Rc<Output>) -> impl IntoView + use<> {
    let (copied, closed) = (output.clone(), shell.clone());
    let is_copied = RwSignal::new(false);
    let copy = {
        let act = move || is_copied.set(Clipboard::set_contents(copied.text.clone()).is_ok());
        stop_button("Copy".into(), Emphasis::Quiet, act)
    };
    let close = stop_button("Close".into(), Emphasis::Plain, move || closed.close_over());
    shell.stops_over.replace(vec![close.1, copy.1]);
    let first = close.1;
    Timer::next_frame(move || first.request_focus());
    let done = Label::new("Copied")
        .style(move |s| s.color(theme::muted()).font_size(12.5).apply_if(!is_copied.get(), |s| s.hide()));
    let header = Stack::horizontal()
        .children((
            Label::new("Compiler output").style(|s| s.semibold().font_size(13.5)),
            spacer(),
            done,
            copy.0,
            close.0,
        ))
        .style(|s| s.width_full().gap(8.0).items_center().padding_left(14.0).padding_right(8.0).padding_vert(8.0));
    let lines = output.lines.clone();
    let widest = lines.iter().map(|line| line.chars().count()).max().unwrap_or(0) as f64 * LETTER + 28.0;
    let rows = VirtualStack::with_view(
        // Many lines are alike.
        move || Rows(lines.clone()).enumerate(),
        |(_, line)| {
            Label::new(line).style(|s| {
                s.height(ROW)
                    .items_center()
                    .padding_horiz(14.0)
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.0)
                    .color(theme::text())
            })
        },
    )
    .item_size_fixed(|| ROW)
    .style(move |s| s.min_width(widest.max(WIDTH)).flex_col());
    let (seen, target) = (output.clone(), output.target);
    let list = Scroll::new(rows).on_scroll(move |view| seen.seen.set(view)).scroll_to(move || target.get());
    let window = shell.lean.window;
    let list =
        quiet_scroll(list).style(move |s| s.width_full().height((window.get().height - 230.0).clamp(160.0, 640.0)));
    let rule = Empty::new().style(|s| s.width_full().height(1.0).background(theme::border_subtle()));
    sheet(vec![header.into_any(), rule.into_any(), list.into_any()], WIDTH)
        .accessible_role(floem::accesskit::Role::Dialog)
        .accessible_label("Compiler output")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_begins_at_the_first_error() {
        let find = |text: &str| first_error(&text.lines().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(find("This is pdfTeX\n(./main.tex\n./main.tex:3: Undefined control sequence."), Some(2));
        assert_eq!(find("a\n! Emergency stop."), Some(1));
        assert_eq!(find("This is pdfTeX, Version 3.14 27 DEC 2026 15:50"), None);
        assert_eq!(find("Package: x 2020/01/01\nOverfull \\hbox (3.0pt) at lines 3--4\nl.3: x"), None);
    }
}
