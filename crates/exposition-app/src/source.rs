//! The LaTeX source in Floem's editor.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use floem::kurbo::{Rect, Size, Vec2};
use floem::prelude::*;
use floem::views::editor::Editor;
use floem::views::editor::command::Command;
use floem::views::editor::core::command::EditCommand;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::selection::Selection;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::WrapMethod;
use floem::views::editor::visual_line::VLine;
use floem::views::scroll::{ScrollClass, ScrollCustomStyle, ScrollHandleClass};

use crate::file::{OpenFile, SaveState};
use crate::glow::Glow;
use crate::latex_style::LatexStyle;
use crate::paper::Paper;
use crate::session::Session;
use crate::theme;
use crate::undo;
use crate::widgets::{Emphasis, button, icon, keep_caret, maybe};

/// A passage in the coordinates of the revision it was found in.
#[derive(Clone)]
struct Mark {
    range: Range<usize>,
    revision: u64,
}

pub struct SourceView {
    paper: Rc<Paper>,
    editor: RefCell<Option<Editor>>,
    place: Rc<Place>,
    pointed_out: Glow<Mark>,
}

impl SourceView {
    pub fn new(paper: Rc<Paper>) -> Rc<Self> {
        let pointed_out = Glow::new(paper.scope);
        Rc::new(Self { paper, editor: RefCell::default(), place: Rc::default(), pointed_out })
    }

    /// Put the caret at an offset, bring the passage around it into view and
    /// point it out.
    pub fn reveal(&self, caret: usize, passage: Range<usize>) {
        let Some(editor) = self.editor.borrow().clone() else { return };
        self.place.leave();
        let caret = Selection::caret(caret, CursorAffinity::Forward);
        editor.cursor.set(Cursor::new(CursorMode::Insert(caret), None, None));
        bring_into_view(editor.clone(), passage.clone(), 4);
        if let Some(view) = editor.editor_view_id.get_untracked() {
            view.request_focus();
        }
        self.point_out(vec![passage]);
    }

    pub fn point_out(&self, ranges: Vec<Range<usize>>) {
        let revision = self.paper.revision.get_untracked();
        self.pointed_out.show(ranges.into_iter().map(|range| Mark { range, revision }).collect());
    }

    /// Bands behind the lines of the passages pointed out.
    fn paint_bands(&self, cx: &mut floem::context::PaintCx, size: Size) {
        let marks = self.pointed_out.marks();
        let strength = self.pointed_out.strength();
        let editor = self.editor.borrow();
        let (Some(editor), false) = (editor.as_ref(), marks.is_empty()) else { return };
        self.paper.revision.track();
        let view = editor.viewport.get();
        for mark in marks {
            let Ok(range) = self.paper.log().translate(mark.range, mark.revision) else { continue };
            let (first, last) = (editor.line_of_offset(range.start), editor.line_of_offset(range.end));
            editor.screen_lines.with(|lines| {
                for line in lines.iter_line_info() {
                    if (first..=last).contains(&line.vline_info.rvline.line) {
                        let y = line.vline_y - view.y0;
                        let row = f64::from(editor.line_height(0));
                        cx.fill(
                            &Rect::new(0.0, y, size.width, y + row),
                            theme::ACCENT_STRONG.with_alpha(strength),
                            0.0,
                        );
                        cx.fill(&Rect::new(0.0, y, 3.0, y + row), theme::ACCENT_LINE.with_alpha(strength), 0.0);
                    }
                }
            });
        }
    }
}

/// Scroll a passage to the upper third unless all of it is in view. The editor
/// learns where lines wrap as it shows them, so the place is checked again in
/// the next frames.
pub fn bring_into_view(editor: Editor, passage: Range<usize>, checks: u32) {
    let row = f64::from(editor.line_height(0));
    let top = |offset: usize| editor.vline_of_offset(offset, CursorAffinity::Forward).get() as f64 * row;
    let (start, end) = (top(passage.start), top(passage.end) + row);
    let view = editor.viewport.get_untracked();
    let above = ((view.height() - (end - start)) / 3.0).max(row).round();
    let target = ((start - above) / row).floor().max(0.0) * row;
    let first = checks == 4;
    if (first && (start < view.y0 || end > view.y1)) || (!first && (view.y0 - target).abs() > row) {
        editor.scroll_to.set(Some(Vec2::new(0.0, target)));
    } else if first {
        return;
    }
    if checks > 1 {
        Timer::next_frame(move || bring_into_view(editor, passage, checks - 1));
    }
}

/// The place an editor is scrolled to, kept while the editor is out of sight.
/// Without a size it wraps its lines anew and would come back elsewhere.
#[derive(Default)]
pub struct Place {
    /// Where the first line in view starts, and how much of it is above.
    top: Cell<Option<(usize, f64)>>,
    returning: Cell<bool>,
}

impl Place {
    pub fn keep(self: &Rc<Self>, editor: Editor, shown: Memo<bool>) {
        let (place, noted) = (self.clone(), editor.clone());
        Effect::new(move |_| {
            let view = noted.viewport.get();
            if shown.get_untracked() && !place.returning.get() && view.width() > NARROW {
                let row = f64::from(noted.line_height(0));
                let line = (view.y0 / row).floor();
                let offset = Effect::untrack(|| noted.offset_of_vline(VLine(line as usize)));
                place.top.set(Some((offset, view.y0 - line * row)));
            }
        });
        let place = self.clone();
        Effect::new(move |before: Option<bool>| {
            let now = shown.get();
            if now && before == Some(false) {
                place.returning.set(true);
                Effect::untrack(|| place.go_back(&editor, 8));
            }
            now
        });
    }

    /// Something else decides where to scroll now.
    pub fn leave(&self) {
        self.returning.set(false);
    }

    /// The size comes back within a few frames, and the wrapping with it.
    fn go_back(self: &Rc<Self>, editor: &Editor, frames: u32) {
        let (Some((offset, above)), true) = (self.top.get(), self.returning.get()) else { return self.leave() };
        let view = editor.viewport.get_untracked();
        if view.width() > NARROW {
            let offset = offset.min(editor.text().len());
            let line = editor.vline_of_offset(offset, CursorAffinity::Forward).get();
            let target = line as f64 * f64::from(editor.line_height(0)) + above;
            if (view.y0 - target).abs() > 0.5 {
                editor.scroll_to.set(Some(Vec2::new(0.0, target)));
            }
        }
        if frames == 0 {
            return self.leave();
        }
        let (place, editor) = (self.clone(), editor.clone());
        Timer::next_frame(move || place.go_back(&editor, frames - 1));
    }
}

/// No editor in view is as narrow as this.
const NARROW: f64 = 40.0;

/// `shown` tells whether the source is in sight.
pub fn view(session: Rc<Session>, shown: Memo<bool>) -> impl IntoView {
    let source = session.source.clone();
    Stack::vertical()
        .children((
            conflict(&session.paper),
            Stack::new()
                .children((
                    Canvas::new(move |cx, size| source.paint_bands(cx, size)).style(|s| s.absolute().size_full()),
                    editor(&session, shown),
                ))
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_height(0.0).width_full()),
        ))
        .style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

fn editor(session: &Rc<Session>, shown: Memo<bool>) -> impl IntoView + use<> {
    let paper = session.paper.clone();
    let keys = KeypressMap::default();
    let editor = TextEditor::with_key_handler("", move |editor, pressed: &KeypressKey| {
        let control = pressed.modifiers.ctrl();
        // Ctrl+Shift+Z as well as Ctrl+Y.
        match &pressed.key {
            Key::Character(c) if control && pressed.modifiers.shift() && c.eq_ignore_ascii_case("z") => {
                let editor = editor.get_untracked();
                editor.doc().run_command(&editor, &Command::Edit(EditCommand::Redo), None, pressed.modifiers)
            }
            _ => keys.handle_keypress(editor, pressed),
        }
    })
    .use_doc(paper.document())
    .styling(LatexStyle::new(paper.document()))
    .editor_style(|s| {
        s.gutter_dim_color(theme::DISABLED)
            .gutter_accent_color(theme::TEXT)
            .gutter_left_padding(12.0)
            .gutter_right_padding(16.0)
            .cursor_color(theme::TEXT)
            .selection_color(theme::SELECTION)
            .current_line_color(Color::from_rgba8(255, 255, 255, 8))
            .gutter_current_color(Color::from_rgba8(255, 255, 255, 8))
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_surrounding_lines(1)
            .scroll_beyond_last_line(true)
            .smart_tab(true)
    });
    session.source.editor.replace(Some(editor.editor().clone()));
    session.source.place.keep(editor.editor().clone(), shown);
    undo::by_place(editor.editor(), &paper.document());
    keep_caret(editor).accessible_label("LaTeX source").style(|s| {
        s.absolute()
            .size_full()
            .color(theme::TEXT)
            // Lines wrap, but the space at the end of one can stick out. Floem's
            // own style keeps that axis scrolling, so its bar goes out of sight.
            .class(ScrollClass, |s| s.scrollbar_width(6.0).custom(|s: ScrollCustomStyle| s.horizontal_bar_inset(-24.0)))
            .class(ScrollHandleClass, |s| s.background(theme::SCROLLBAR).border_radius(3.0))
    })
}

/// Something else wrote the file, or it could not be written.
pub fn conflict(file: &Rc<OpenFile>) -> impl IntoView + use<> {
    let state = file.save_state;
    let paper = file.clone();
    let trouble = Memo::new(move |_| match state.get() {
        SaveState::Saved | SaveState::Unsaved => None,
        other => Some(other),
    });
    Stack::new()
        .children(move || {
            let Some(trouble) = trouble.get() else { return Vec::new() };
            let changed = trouble == SaveState::ChangedOnDisk;
            let message = match trouble {
                SaveState::Failed(reason) => format!("Not saved. {reason}"),
                _ => format!("{} changed on disk. Autosave is paused.", paper.name),
            };
            let (theirs, mine, again) = (paper.clone(), paper.clone(), paper.clone());
            vec![
                Stack::horizontal()
                    .children((
                        icon(icon::WARNING, 16.0, || theme::WARNING.text),
                        Label::new(message).style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).text_wrap()),
                    ))
                    .children(maybe(changed.then(|| {
                        button(
                            None,
                            || "Use theirs".into(),
                            Emphasis::Quiet,
                            || true,
                            move || theirs.resolve_disk_change(true),
                        )
                    })))
                    .children(maybe(changed.then(|| {
                        button(
                            None,
                            || "Keep mine".into(),
                            Emphasis::Quiet,
                            || true,
                            move || mine.resolve_disk_change(false),
                        )
                    })))
                    .children(maybe(
                        (!changed).then(|| {
                            button(None, || "Try again".into(), Emphasis::Quiet, || true, move || again.save())
                        }),
                    ))
                    .style(|s| {
                        s.width_full()
                            .gap(10.0)
                            .padding_horiz(14.0)
                            .padding_vert(6.0)
                            .items_center()
                            .background(theme::WARNING.plane)
                            .border_bottom(1.0)
                            .border_color(theme::WARNING.border)
                    }),
            ]
        })
        .style(|s| s.width_full().flex_shrink(0.0))
}
