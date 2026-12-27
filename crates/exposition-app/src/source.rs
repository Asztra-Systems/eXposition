//! A source in Floem's editor: LaTeX, or plain text.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use exposition_workspace::passage::floor_boundary;
use exposition_workspace::project::Kind;
use floem::kurbo::{Rect, Size, Vec2};
use floem::prelude::*;
use floem::views::editor::Editor;
use floem::views::editor::command::Command;
use floem::views::editor::core::command::EditCommand;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::selection::Selection;
use floem::views::editor::core::xi_rope::Transformer;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{Styling, WrapMethod};
use floem::views::editor::text_document::TextDocument;
use floem::views::editor::visual_line::VLine;
use floem::views::scroll::{ScrollClass, ScrollCustomStyle, ScrollHandleClass};
use serde::{Deserialize, Serialize};

use crate::file::{OpenFile, SaveState};
use crate::glow::Glow;
use crate::latex_style::LatexStyle;
use crate::theme;
use crate::undo;
use crate::widgets::{Emphasis, button, icon, keep_caret, maybe};

/// A passage in the coordinates of the revision it was found in.
#[derive(Clone)]
struct Mark {
    range: Range<usize>,
    revision: u64,
}

/// Where an editor was left: its caret, where the first line in view starts, and
/// how much of that line is above.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Left {
    pub caret: usize,
    pub top: usize,
    pub above: f64,
}

/// An editor goes with its view, and Floem lets go of all that it holds. What
/// waits for a moment has to ask whether it is still there.
pub fn is_there(editor: &Editor) -> bool {
    editor.viewport.try_get_untracked().is_some()
}

/// An open file with its one editor.
pub struct SourceView {
    pub file: Rc<OpenFile>,
    /// Its new name can make LaTeX of a note.
    pub kind: RwSignal<Kind>,
    editor: RefCell<Option<Editor>>,
    place: Rc<Place>,
    /// What the editor begins with, once there is one.
    start: Cell<Option<Left>>,
    /// Text to be replaced by what is typed first.
    placeholder: RefCell<Option<Range<usize>>>,
    pointed_out: Glow<Mark>,
}

impl SourceView {
    pub fn new(file: Rc<OpenFile>, kind: Kind) -> Rc<Self> {
        let (pointed_out, kind) = (Glow::new(file.scope), file.scope.create_rw_signal(kind));
        Rc::new(Self {
            file,
            kind,
            editor: RefCell::default(),
            place: Rc::default(),
            start: Cell::default(),
            placeholder: RefCell::default(),
            pointed_out,
        })
    }

    fn editor(&self) -> Option<Editor> {
        self.editor.borrow().clone().filter(is_there)
    }

    /// Begin where the file was left. The text may be another by now.
    pub fn start_at(&self, left: Left) {
        self.start.set(Some(left));
    }

    /// Begin with a stretch of text selected.
    pub fn start_with(&self, selected: Range<usize>) {
        self.placeholder.replace(Some(selected));
    }

    pub fn left(&self) -> Left {
        let Some(editor) = self.editor() else { return self.start.get().unwrap_or_default() };
        let (top, above) = self.place.top.get().unwrap_or_default();
        Left { caret: editor.cursor.with_untracked(|cursor| cursor.offset()), top, above }
    }

    /// Put the caret and the view where they start.
    fn begin(&self, editor: &Editor) {
        let text = self.file.text();
        let caret = |selection| Cursor::new(CursorMode::Insert(selection), None, None);
        if let Some(range) = self.placeholder.take().filter(|range| range.end <= text.len()) {
            editor.cursor.set(caret(Selection::region(range.start, range.end, CursorAffinity::Backward)));
        } else if let Some(left) = self.start.take() {
            editor.cursor.set(caret(Selection::caret(floor_boundary(&text, left.caret), CursorAffinity::Forward)));
            self.place.start_at(floor_boundary(&text, left.top), left.above.max(0.0));
        }
    }

    /// Put the caret at an offset, bring the passage around it into view and
    /// point it out.
    pub fn reveal(&self, caret: usize, passage: Range<usize>) {
        let Some(editor) = self.editor() else { return };
        self.place.leave();
        let caret = Selection::caret(caret, CursorAffinity::Forward);
        editor.cursor.set(Cursor::new(CursorMode::Insert(caret), None, None));
        bring_into_view(editor.clone(), passage.clone(), 4);
        self.focus();
        self.point_out(vec![passage]);
    }

    /// The text offset of the first line in view, and how much of it is above.
    #[cfg(test)]
    pub fn first_in_view(&self) -> (usize, f64) {
        let editor = self.editor.borrow().clone().unwrap();
        let (view, row) = (editor.viewport.get_untracked(), f64::from(editor.line_height(0)));
        let line = (view.y0 / row).floor();
        (editor.offset_of_vline(VLine(line as usize)), view.y0 - line * row)
    }

    /// How far down the view the caret is, from 0 to 1 where it can be seen.
    #[cfg(test)]
    pub fn caret_in_view(&self) -> f64 {
        let editor = self.editor.borrow().clone().unwrap();
        let (view, caret) = (editor.viewport.get_untracked(), editor.cursor.get_untracked());
        let line = editor.vline_of_offset(caret.offset(), caret.affinity()).get() as f64;
        (line * f64::from(editor.line_height(0)) - view.y0) / view.height()
    }

    pub fn focus(&self) {
        if let Some(view) = self.editor().and_then(|editor| editor.editor_view_id.get_untracked()) {
            view.request_focus();
        }
    }

    pub fn point_out(&self, ranges: Vec<Range<usize>>) {
        let revision = self.file.revision.get_untracked();
        self.pointed_out.show(ranges.into_iter().map(|range| Mark { range, revision }).collect());
    }

    /// Bands behind the lines of the passages pointed out.
    fn paint_bands(&self, cx: &mut floem::context::PaintCx, size: Size) {
        let marks = self.pointed_out.marks();
        let strength = self.pointed_out.strength();
        let (Some(editor), false) = (self.editor(), marks.is_empty()) else { return };
        self.file.revision.track();
        let view = editor.viewport.get();
        for mark in marks {
            let Ok(range) = self.file.log().translate(mark.range, mark.revision) else { continue };
            let (first, last) = (editor.line_of_offset(range.start), editor.line_of_offset(range.end));
            editor.screen_lines.with(|lines| {
                for line in lines.iter_line_info() {
                    if (first..=last).contains(&line.vline_info.rvline.line) {
                        let y = line.vline_y - view.y0;
                        let row = f64::from(editor.line_height(0));
                        cx.fill(
                            &Rect::new(0.0, y, size.width, y + row),
                            theme::accent_strong().with_alpha(strength),
                            0.0,
                        );
                        cx.fill(&Rect::new(0.0, y, 3.0, y + row), theme::accent_line().with_alpha(strength), 0.0);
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
    bring_soon(editor, passage, checks, 20);
}

fn bring_soon(editor: Editor, passage: Range<usize>, checks: u32, patience: u32) {
    if !is_there(&editor) {
        return;
    }
    let row = f64::from(editor.line_height(0));
    let top = |offset: usize| editor.vline_of_offset(offset, CursorAffinity::Forward).get() as f64 * row;
    let (start, end) = (top(passage.start), top(passage.end) + row);
    let view = editor.viewport.get_untracked();
    if view.is_zero_area() && patience > 0 {
        // It was opened just now and has no size yet.
        Timer::next_frame(move || bring_soon(editor, passage, checks, patience - 1));
        return;
    }
    let above = ((view.height() - (end - start)) / 3.0).max(row).round();
    let target = ((start - above) / row).floor().max(0.0) * row;
    let first = checks == 4;
    if (first && (start < view.y0 || end > view.y1)) || (!first && (view.y0 - target).abs() > row) {
        editor.scroll_to.set(Some(Vec2::new(0.0, target)));
    } else if first {
        return;
    }
    if checks > 1 {
        Timer::next_frame(move || bring_soon(editor, passage, checks - 1, 0));
    }
}

/// The place an editor is scrolled to, kept while the editor is out of sight and
/// while its text changes. Without a size it wraps its lines anew, and an edit
/// makes it forget the wrapping of every line, so the text would move under the
/// eyes of who writes.
#[derive(Default)]
pub struct Place {
    /// Where the first line in view starts, and how much of it is above.
    top: Cell<Option<(usize, f64)>>,
    returning: Cell<bool>,
    /// The place is from before there was an editor.
    is_given: Cell<bool>,
}

impl Place {
    fn start_at(&self, top: usize, above: f64) {
        self.top.set(Some((top, above)));
        self.is_given.set(true);
        // Until then nothing else is noted.
        self.returning.set(true);
    }

    pub fn keep(self: &Rc<Self>, editor: Editor, document: &TextDocument, shown: Memo<bool>) {
        // Floem says so once it has scrolled to the caret, and before it paints.
        let (place, edited) = (self.clone(), editor.clone());
        document.add_on_update(move |update| {
            let Some((offset, above)) = place.top.get() else { return };
            let follow = |at, delta| Transformer::new(delta).transform(at, false);
            place.top.set(Some((update.deltas().fold(offset, follow), above)));
            if shown.try_get_untracked() == Some(true) {
                place.returning.set(true);
                Effect::untrack(|| place.stay(&edited, 1));
            }
        });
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
            if now && (before == Some(false) || place.is_given.get()) {
                place.is_given.set(false);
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

    /// Lines get another height or other places to wrap. The first one in view
    /// stays the first.
    fn hold(self: &Rc<Self>, editor: &Editor, change: impl FnOnce()) {
        self.returning.set(true);
        change();
        self.go_back(editor, 8);
    }

    /// Keep the first line in view where it is after an edit, or move only as
    /// far as the caret needs.
    fn stay(self: &Rc<Self>, editor: &Editor, frames: u32) {
        const FAR: usize = 200;
        let returning = self.returning.get() && is_there(editor);
        let (Some((offset, above)), true) = (self.top.get(), returning) else { return self.leave() };
        let (view, caret) = (editor.viewport.get_untracked(), editor.cursor.get_untracked());
        let offset = offset.min(editor.text().len());
        let (first, last) = (editor.line_of_offset(offset), editor.line_of_offset(caret.offset()));
        if view.width() <= NARROW || first.abs_diff(last) > FAR {
            // The caret went elsewhere, as undo may do, and Floem goes along.
            return self.leave();
        }
        // The lines between the two have to be wrapped to know where they are.
        for line in first.min(last)..=first.max(last) {
            editor.text_layout(line);
        }
        let row = f64::from(editor.line_height(0));
        let top = |offset, affinity| editor.vline_of_offset(offset, affinity).get() as f64 * row;
        let at = top(caret.offset(), caret.affinity());
        let target = top(offset, CursorAffinity::Forward) + above;
        // One line around the caret stays in view, as while it moves.
        let target = target.max(at + 2.0 * row - view.height()).min(at - row).max(0.0);
        editor.scroll_to.set(Some(Vec2::new(0.0, target)));
        if frames == 0 {
            return self.leave();
        }
        let (place, editor) = (self.clone(), editor.clone());
        Timer::next_frame(move || place.stay(&editor, frames - 1));
    }

    /// The size comes back within a few frames, and the wrapping with it.
    fn go_back(self: &Rc<Self>, editor: &Editor, frames: u32) {
        let returning = self.returning.get() && is_there(editor);
        let (Some((offset, above)), true) = (self.top.get(), returning) else { return self.leave() };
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

/// Set the text anew when its size or the theme changes. The document, its
/// history and the caret stay as they are.
pub fn follow_settings(editor: &Editor, place: &Rc<Place>, style: impl Fn() -> Rc<dyn Styling> + 'static) {
    let (editor, place) = (editor.clone(), place.clone());
    Effect::new(move |before| {
        let now = (theme::appearance(), theme::code_size());
        if before.is_some_and(|before| before != now) {
            Effect::untrack(|| place.hold(&editor, || editor.update_styling(style())));
        }
        now
    });
}

/// No editor in view is as narrow as this.
const NARROW: f64 = 40.0;

/// `shown` tells whether the source is in sight.
pub fn view(source: Rc<SourceView>, shown: Memo<bool>) -> impl IntoView {
    let painted = source.clone();
    Stack::vertical()
        .children((
            conflict(&source.file),
            Stack::new()
                .children((
                    Canvas::new(move |cx, size| painted.paint_bands(cx, size)).style(|s| s.absolute().size_full()),
                    editor(&source, shown),
                ))
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_height(0.0).width_full()),
        ))
        .style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

fn editor(source: &Rc<SourceView>, shown: Memo<bool>) -> impl IntoView + use<> {
    let (file, kind) = (source.file.clone(), source.kind);
    let is_tex = kind.get_untracked() == Kind::Tex;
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
    .use_doc(file.document())
    .styling(LatexStyle::new(file.document(), is_tex))
    .editor_style(|s| {
        s.gutter_dim_color(theme::subtle())
            .gutter_accent_color(theme::text())
            .gutter_left_padding(12.0)
            .gutter_right_padding(16.0)
            .cursor_color(theme::text())
            .selection_color(theme::selection())
            .current_line_color(theme::line())
            .gutter_current_color(theme::line())
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_surrounding_lines(1)
            .scroll_beyond_last_line(true)
            .smart_tab(true)
    });
    source.editor.replace(Some(editor.editor().clone()));
    source.begin(editor.editor());
    let document = file.document();
    source.place.keep(editor.editor().clone(), &document, shown);
    let styling = move || Rc::new(LatexStyle::new(document.clone(), kind.get_untracked() == Kind::Tex));
    let (named, place, again) = (editor.editor().clone(), source.place.clone(), styling.clone());
    Effect::new(move |before| {
        let now = kind.get();
        if before.is_some_and(|before| before != now) {
            Effect::untrack(|| place.hold(&named, || named.update_styling(again())));
        }
        now
    });
    follow_settings(editor.editor(), &source.place, move || styling());
    undo::by_place(editor.editor(), &file.document());
    keep_caret(editor).accessible_label(if is_tex { "LaTeX source" } else { "Text" }).style(|s| {
        s.absolute()
            .size_full()
            .color(theme::text())
            // Lines wrap, but the space at the end of one can stick out. Floem's
            // own style keeps that axis scrolling, so its bar goes out of sight.
            .class(ScrollClass, |s| s.scrollbar_width(6.0).custom(|s: ScrollCustomStyle| s.horizontal_bar_inset(-24.0)))
            .class(ScrollHandleClass, |s| s.background(theme::scrollbar()).border_radius(3.0))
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
                _ => format!("{} changed on disk. Autosave is paused.", paper.name()),
            };
            let (theirs, mine, again) = (paper.clone(), paper.clone(), paper.clone());
            vec![
                Stack::horizontal()
                    .children((
                        icon(icon::WARNING, 16.0, || theme::warning().text),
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
                            .background(theme::warning().plane)
                            .border_bottom(1.0)
                            .border_color(theme::warning().border)
                    }),
            ]
        })
        .style(|s| s.width_full().flex_shrink(0.0))
}
