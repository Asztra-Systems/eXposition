//! A source in Floem's editor: LaTeX, or plain text. What helps with writing it
//! is in `writing.rs`.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use exposition_workspace::passage::floor_boundary;
use exposition_workspace::project::Kind;
use floem::ViewId;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::file::FileDialog;
use floem::kurbo::{Point, Rect, Size, Vec2};
use floem::prelude::*;
use floem::reactive::Trigger;
use floem::taffy::FlexWrap;
use floem::ui_events::keyboard::Modifiers;
use floem::ui_events::pointer::PointerButton;
use floem::views::editor::Editor;
use floem::views::editor::command::Command;
use floem::views::editor::core::command::EditCommand;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::rope::Transformer;
use floem::views::editor::core::selection::{SelRegion, Selection};
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{Styling, WrapMethod};
use floem::views::editor::text_document::TextDocument;
use floem::views::editor::view::EditorViewClass;
use floem::views::editor::visual_line::VLine;
use floem::views::scroll::{ScrollClass, ScrollCustomStyle, ScrollHandleClass};
use serde::{Deserialize, Serialize};

use crate::differences::Differences;
use crate::file::{OpenFile, SaveState};
use crate::glow::Glow;
use crate::past::moment;
use crate::popup;
use crate::shell::Shell;
use crate::source_style::SourceStyle;
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, icon, keep_caret};
use crate::writing::{self, Writing};

/// A passage in the coordinates of the revision it was found in.
#[derive(Clone)]
struct Mark {
    range: Range<usize>,
    revision: u64,
    /// Only this is meant, and not the lines it is in.
    is_name: bool,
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

impl Left {
    /// The same lines in a text that is another as a whole.
    pub fn in_other(self, before: &str, after: &str) -> Self {
        let differences = Differences::all(before, after);
        let place = |place: usize| differences.place(floor_boundary(before, place));
        Self { caret: place(self.caret), top: place(self.top), ..self }
    }
}

/// An editor goes with its view, and Floem lets go of all that it holds. What
/// waits for a moment has to ask whether it is still there.
pub fn is_there(editor: &Editor) -> bool {
    editor.viewport.try_get_untracked().is_some()
}

/// An open file with its one editor.
pub struct SourceView {
    pub file: Rc<OpenFile>,
    /// Its new name can make a manuscript of a note.
    pub kind: RwSignal<Kind>,
    editor: RefCell<Option<Editor>>,
    /// Whoever follows the editor hears here that there is another one.
    is_shown: Trigger,
    place: Rc<Place>,
    /// What the editor begins with, once there is one.
    start: Cell<Option<Left>>,
    /// Text to be replaced by what is typed first.
    placeholder: RefCell<Option<Range<usize>>>,
    pointed_out: Glow<Mark>,
    pub writing: Rc<Writing>,
}

impl SourceView {
    pub fn new(file: Rc<OpenFile>, kind: Kind) -> Rc<Self> {
        let scope = file.scope;
        let (pointed_out, kind) = (Glow::new(scope), scope.create_rw_signal(kind));
        Rc::new_cyclic(|this| Self {
            writing: Writing::new(this.clone(), scope),
            file,
            kind,
            editor: RefCell::default(),
            is_shown: scope.create_trigger(),
            place: Rc::default(),
            start: Cell::default(),
            placeholder: RefCell::default(),
            pointed_out,
        })
    }

    pub fn editor(&self) -> Option<Editor> {
        self.editor.borrow().clone().filter(is_there)
    }

    pub fn caret(&self) -> usize {
        self.editor().map_or(0, |editor| editor.cursor.with_untracked(Cursor::offset))
    }

    /// What is selected, or the caret.
    pub fn selected(&self) -> Range<usize> {
        let region = |cursor: &Cursor| match &cursor.mode {
            CursorMode::Insert(selection) => selection.last_inserted().map(|region| region.min()..region.max()),
            _ => None,
        };
        let caret = self.caret();
        self.editor().and_then(|editor| editor.cursor.with_untracked(region)).unwrap_or(caret..caret)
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
        self.place.left(editor.cursor.with_untracked(|cursor| cursor.offset()))
    }

    /// Put the caret and the view where they start.
    fn begin(&self, editor: &Editor) {
        let text = self.file.text();
        let caret = |selection| Cursor::new(CursorMode::Insert(selection), None, None);
        if let Some(left) = self.start.take() {
            editor.cursor.set(caret(Selection::caret(floor_boundary(&text, left.caret), CursorAffinity::Forward)));
            self.place.start_at(Left { top: floor_boundary(&text, left.top), above: left.above.max(0.0), ..left });
        }
        if let Some(range) = self.placeholder.take().filter(|range| range.end <= text.len()) {
            editor.cursor.set(caret(Selection::region(range.start, range.end, CursorAffinity::Backward)));
        }
    }

    /// Select what was selected, and scroll to where that was seen.
    pub fn return_to(&self, selected: Range<usize>, left: Left) {
        let text = self.file.text();
        let selected = floor_boundary(&text, selected.start)..floor_boundary(&text, selected.end);
        self.start_at(left);
        self.start_with(selected);
        if let Some(editor) = self.editor() {
            self.begin(&editor);
            self.place.go_back(&editor, 8);
            self.focus();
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

    /// Select a stretch and bring it into view. The keyboard stays where it is.
    pub fn select(&self, range: Range<usize>) {
        let Some(editor) = self.editor() else { return };
        self.place.leave();
        let selection = Selection::region(range.start, range.end, CursorAffinity::Backward);
        editor.cursor.set(Cursor::new(CursorMode::Insert(selection), None, None));
        bring_into_view(editor, range, 4);
    }

    /// Follow the caret and what is selected.
    pub fn moves(&self) {
        self.is_shown.track();
        if let Some(editor) = self.editor() {
            editor.cursor.track();
        }
    }

    pub fn has_keyboard(&self, focused: Option<ViewId>) -> bool {
        let view = self.editor().and_then(|editor| editor.editor_view_id.get_untracked());
        view.is_some() && view == focused
    }

    /// Put the caret at a name and point out the name alone.
    pub fn reveal_name(&self, name: Range<usize>) {
        self.reveal(name.start, name.clone());
        let revision = self.file.revision.get_untracked();
        self.pointed_out.show(vec![Mark { range: name, revision, is_name: true }]);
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
        self.pointed_out.show(ranges.into_iter().map(|range| Mark { range, revision, is_name: false }).collect());
    }

    /// Bands behind the lines of the passages pointed out.
    fn paint_bands(&self, cx: &mut floem::context::PaintCx, size: Size) {
        let marks = self.pointed_out.marks();
        let strength = self.pointed_out.strength();
        let Some(editor) = self.editor() else { return };
        self.file.revision.track();
        self.writing.paint_matches(cx, &editor);
        self.writing.paint(cx, &editor);
        let view = editor.viewport.get();
        for mark in marks {
            let Ok(range) = self.file.log().translate(mark.range, mark.revision) else { continue };
            if mark.is_name {
                popup::each_row(&editor, self.writing.origin(), |row| {
                    if let Some((from, to)) = row.span(&range) {
                        let band = row.rect(from - 2.0, to + 2.0);
                        cx.fill(&band.to_rounded_rect(4.0), theme::accent_strong().with_alpha(strength), 0.0);
                    }
                });
                continue;
            }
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

/// The place an editor is scrolled to, kept while the editor is out of sight, while its text
/// changes and while it gets another size. An edit and another width make it forget the wrapping
/// of every line, and without a size it wraps them all anew, so the text would move under the
/// eyes of who writes.
#[derive(Default)]
pub struct Place {
    /// Where the first line in view starts, and how much of it is above. Another size leaves this
    /// as it is, so the view is where it was once the size is, too.
    top: Cell<Option<(usize, f64)>>,
    /// The same for what is in view instead, where the view had to give way to the caret at another size. Whoever
    /// clicks or writes there goes on there, and then it is the `top`.
    gave_way: Cell<Option<(usize, f64)>>,
    /// The size when somebody last scrolled or moved the caret, and how much of the caret's row was out of view.
    seen: Cell<Option<(Size, f64)>>,
    returning: Cell<bool>,
    /// Its room went while it was in sight, as in a window that is minimized.
    is_squeezed: Cell<bool>,
    /// The place is from before there was an editor.
    is_given: Cell<bool>,
    /// Text comes from elsewhere just now.
    is_carried: Cell<bool>,
}

impl Place {
    /// Where the view is, with this caret.
    pub fn left(&self, caret: usize) -> Left {
        let (top, above) = self.gave_way.get().or(self.top.get()).unwrap_or_default();
        Left { caret, top, above }
    }

    pub fn start_at(&self, left: Left) {
        self.top.set(Some((left.top, left.above)));
        self.gave_way.set(None);
        self.seen.set(None);
        self.is_given.set(true);
        // Until then nothing else is noted.
        self.returning.set(true);
    }

    pub fn keep(self: &Rc<Self>, editor: Editor, document: &TextDocument, shown: Memo<bool>) {
        // Floem says so once it has scrolled to the caret, and before it paints.
        let (place, edited) = (self.clone(), editor.clone());
        document.add_on_update(move |update| {
            if place.is_carried.get() {
                return;
            }
            let Some((offset, above)) = place.gave_way.take().or(place.top.get()) else { return };
            let follow = |at, delta| Transformer::new(delta).transform(at, false);
            place.top.set(Some((update.deltas().fold(offset, follow), above)));
            if shown.try_get_untracked() == Some(true) {
                place.returning.set(true);
                Effect::untrack(|| place.stay(&edited, 1));
            }
        });
        // For how many frames to go back.
        let resized = RwSignal::new(0);
        let (place, moved) = (self.clone(), editor.clone());
        Effect::new(move |before: Option<Size>| {
            let (view, is_shown) = (moved.viewport.get(), shown.get_untracked());
            let had_room = before.is_some_and(|before| before.width > NARROW);
            if view.width() <= NARROW {
                place.is_squeezed.set(place.is_squeezed.get() || (had_room && is_shown));
            } else if is_shown {
                let returns = place.is_squeezed.take() || had_room || place.returning.get();
                if returns && before != Some(view.size()) {
                    place.returning.set(true);
                    resized.set(if had_room { 1 } else { 8 });
                } else if !place.returning.get() {
                    Effect::untrack(|| place.note(&moved));
                }
            }
            view.size()
        });
        // On its own, since Floem may hear of the size after the one before, and wraps the lines when it does.
        let (place, wrapped) = (self.clone(), editor.clone());
        Effect::new(move |_| {
            let frames = resized.get();
            if frames > 0 {
                Effect::untrack(|| place.go_back(&wrapped, frames));
            }
        });
        let (place, followed) = (self.clone(), editor.clone());
        Effect::new(move |_| {
            followed.cursor.track();
            if shown.get_untracked() && !place.returning.get() {
                place.top.set(place.gave_way.take().or(place.top.get()));
                place.seen.set(None);
                Effect::untrack(|| place.look(&followed));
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

    /// Note what is in view.
    fn note(&self, editor: &Editor) {
        self.top.set(Some(row_at(editor, editor.viewport.with_untracked(|view| view.y0))));
        self.gave_way.set(None);
        self.seen.set(None);
        self.look(editor);
    }

    /// Note how the caret can be seen, unless what is known of it is about another size.
    fn look(&self, editor: &Editor) {
        let (view, caret) = (editor.viewport.get_untracked(), editor.cursor.get_untracked());
        if self.seen.get().is_none_or(|(size, _)| size == view.size()) {
            let row = f64::from(editor.line_height(0));
            let at = editor.vline_of_offset(caret.offset(), caret.affinity()).get() as f64 * row;
            self.seen.set(Some((view.size(), (view.y0 - at).max(at + row - view.y1).max(0.0))));
        }
    }

    /// Something else decides where to scroll now.
    pub fn leave(&self) {
        self.returning.set(false);
        self.is_squeezed.set(false);
    }

    /// Lines get another height or other places to wrap. The first one in view
    /// stays the first.
    pub fn hold(self: &Rc<Self>, editor: &Editor, change: impl FnOnce()) {
        self.returning.set(true);
        change();
        self.go_back(editor, 8);
    }

    /// Text comes from elsewhere, and `after` tells where each place of it is then.
    /// The caret, what is selected and the first line in view stay with their text.
    pub fn carry(self: &Rc<Self>, editor: &Editor, change: &dyn Fn(), after: &dyn Fn(usize) -> usize) {
        if !is_there(editor) {
            return change();
        }
        let mut cursor = editor.cursor.get_untracked();
        // Until it has gone back, nothing else is noted.
        self.returning.set(true);
        self.is_carried.set(true);
        change();
        self.is_carried.set(false);
        for place in [&self.top, &self.gave_way] {
            place.set(place.get().map(|(offset, above)| (after(offset), above)));
        }
        if let CursorMode::Insert(selection) = &mut cursor.mode {
            let mut moved = Selection::new();
            for region in selection.regions() {
                moved.add_region(SelRegion::new(after(region.start), after(region.end), region.affinity, None));
            }
            *selection = moved;
            if editor.cursor.with_untracked(|now| now.mode != cursor.mode) {
                editor.cursor.set(cursor);
            }
        }
        self.go_back(editor, 8);
    }

    /// Keep the first line in view where it is after an edit, or move only as
    /// far as the caret needs.
    fn stay(self: &Rc<Self>, editor: &Editor, frames: u32) {
        let returning = self.returning.get() && is_there(editor);
        let (Some((offset, above)), true) = (self.top.get(), returning) else { return self.returning.set(false) };
        let (view, caret) = (editor.viewport.get_untracked(), editor.cursor.get_untracked());
        let offset = offset.min(editor.text().len());
        let (first, last) = (editor.line_of_offset(offset), editor.line_of_offset(caret.offset()));
        if view.width() <= NARROW || first.abs_diff(last) > FAR {
            // The caret went elsewhere, as undo may do, and Floem goes along.
            return self.returning.set(false);
        }
        // The lines between the two have to be wrapped to know where they are.
        for line in first.min(last)..=first.max(last) {
            editor.text_layout(line);
        }
        let row = f64::from(editor.line_height(0));
        let top = |offset, affinity| editor.vline_of_offset(offset, affinity).get() as f64 * row;
        let at = top(caret.offset(), caret.affinity());
        let wanted = top(offset, CursorAffinity::Forward) + above;
        // One line around the caret stays in view, as while it moves.
        let target = wanted.max(at + 2.0 * row - view.height()).min(at - row).max(0.0);
        editor.scroll_to.set(Some(Vec2::new(0.0, target)));
        if frames == 0 {
            self.returning.set(false);
            // What is in view now stays there after the next edit.
            if target != wanted {
                self.top.set(Some(row_at(editor, target)));
            }
            self.gave_way.set(None);
            self.seen.set(None);
            return self.look(editor);
        }
        let (place, editor) = (self.clone(), editor.clone());
        Timer::next_frame(move || place.stay(&editor, frames - 1));
    }

    /// The size comes back within a few frames, and the wrapping with it.
    pub fn go_back(self: &Rc<Self>, editor: &Editor, frames: u32) {
        let returning = self.returning.get() && is_there(editor);
        let (Some(top), true) = (self.top.get(), returning) else { return self.returning.set(false) };
        if editor.viewport.with_untracked(Rect::width) > NARROW {
            let (wanted, target) = self.now_at(editor, top);
            self.gave_way.set(((target - wanted).abs() > 0.5).then(|| row_at(editor, target)));
            editor.scroll_to.set(Some(Vec2::new(0.0, target)));
        }
        if frames == 0 {
            self.returning.set(false);
            return self.look(editor);
        }
        let (place, editor) = (self.clone(), editor.clone());
        Timer::next_frame(move || place.go_back(&editor, frames - 1));
    }

    /// How far down the first line in view is now, and where to scroll to. At another size a caret that was in view
    /// stays there.
    fn now_at(&self, editor: &Editor, (offset, above): (usize, f64)) -> (f64, f64) {
        let (view, caret) = (editor.viewport.get_untracked(), editor.cursor.get_untracked());
        let row = f64::from(editor.line_height(0));
        let offset = offset.min(editor.text().len());
        let (first, last) = (editor.line_of_offset(offset), editor.line_of_offset(caret.offset()));
        let wrap = |from: usize, to: usize| {
            if from.abs_diff(to) <= FAR {
                (from.min(to)..=from.max(to)).for_each(|line| _ = editor.text_layout(line));
            }
        };
        // Floem still wraps the lines where it is scrolled to now, and the line of a caret when it paints that. As
        // far as they are above the view, they would move the text later, or away from its numbers.
        caret.regions_iter().map(|(_, end, _)| editor.line_of_offset(end)).for_each(|line| wrap(line, line));
        wrap(first, first);
        let now = editor.line_of_offset(editor.offset_of_vline(VLine((view.y0 / row) as usize)));
        wrap(now.min(first), first);
        let cut = self.seen.get().filter(|(size, cut)| *size != view.size() && *cut < row / 2.0);
        let cut = cut.filter(|_| first.abs_diff(last) <= FAR);
        if cut.is_some() {
            wrap(first, last);
        }
        let top = |offset, affinity| editor.vline_of_offset(offset, affinity).get() as f64 * row;
        let (top, at) = (top(offset, CursorAffinity::Forward) + above, top(caret.offset(), caret.affinity()));
        // No more of its row goes out of view than was out of it before.
        (top, cut.map_or(top, |(_, cut)| top.max(at + row - cut - view.height()).min(at + cut)))
    }
}

/// Where the row starts that is so far down, and how much of it is above that.
fn row_at(editor: &Editor, down: f64) -> (usize, f64) {
    let row = f64::from(editor.line_height(0));
    let line = (down / row).floor();
    (editor.offset_of_vline(VLine(line as usize)), down - line * row)
}

/// A turn of the wheel counts, also in the frames after another size, in which the text goes back to its place.
pub fn heed_wheel(editor: TextEditor, place: &Rc<Place>) -> TextEditor {
    let place = place.clone();
    let config = EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET };
    editor.on_event_with_config(listener::PointerWheel, config, move |_, _| {
        place.returning.set(false);
        EventPropagation::Continue
    })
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

/// Between lines so many apart, nothing is wrapped to know where they are.
const FAR: usize = 200;

/// `shown` tells whether the source is in sight.
pub fn view(shell: &Rc<Shell>, source: Rc<SourceView>, shown: Memo<bool>) -> impl IntoView + use<> {
    let painted = source.clone();
    let writing = source.writing.clone();
    writing.work_for(shell);
    let (keys, placed) = (writing.clone(), writing.clone());
    Stack::vertical()
        .children((
            conflict(&source.file),
            Stack::new()
                .children((
                    Canvas::new(move |cx, size| painted.paint_bands(cx, size)).style(|s| s.absolute().size_full()),
                    editor(shell, &source, shown),
                    writing::menu(&writing),
                    writing::card(&writing),
                ))
                .on_event_cont(listener::VisualChanged, move |_, change| placed.moved_to(change.visual_window_origin()))
                // Floem's editor keeps every key it is given, so these come first.
                .on_event_with_config(
                    listener::KeyDown,
                    EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
                    move |cx, e| {
                        if !keys.key(&e.event) {
                            return EventPropagation::Continue;
                        }
                        cx.prevent_default();
                        EventPropagation::Stop
                    },
                )
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_height(0.0).width_full()),
        ))
        .style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

fn editor(shell: &Rc<Shell>, source: &Rc<SourceView>, shown: Memo<bool>) -> impl IntoView + use<> {
    let (file, kind) = (source.file.clone(), source.kind);
    let language = kind.get_untracked();
    let keys = KeypressMap::default();
    let undone = source.writing.clone();
    let editor = TextEditor::with_key_handler("", move |editor, pressed: &KeypressKey| {
        let (control, shift) = (pressed.modifiers.ctrl(), pressed.modifiers.shift());
        // Ctrl+Shift+Z as well as Ctrl+Y.
        let is_redo = match &pressed.key {
            Key::Character(c) if control && c.eq_ignore_ascii_case("z") => shift,
            Key::Character(c) if control && !shift && c.eq_ignore_ascii_case("y") => true,
            _ => return keys.handle_keypress(editor, pressed),
        };
        let editor = editor.get_untracked();
        let command = if is_redo { EditCommand::Redo } else { EditCommand::Undo };
        let before = String::from(&editor.doc().text());
        let executed = editor.doc().run_command(&editor, &Command::Edit(command), None, pressed.modifiers);
        undone.undone(&editor, is_redo, &before);
        executed
    })
    .use_doc(file.document())
    .styling(SourceStyle::new(file.document(), language))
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
    source.is_shown.notify();
    source.begin(editor.editor());
    let document = file.document();
    source.place.keep(editor.editor().clone(), &document, shown);
    let (carried, place) = (editor.editor().clone(), source.place.clone());
    file.on_replace(move |change, after| place.carry(&carried, change, after));
    let styling = move || Rc::new(SourceStyle::new(document.clone(), kind.get_untracked()));
    let (named, place, again) = (editor.editor().clone(), source.place.clone(), styling.clone());
    Effect::new(move |before| {
        let now = kind.get();
        if before.is_some_and(|before| before != now) {
            Effect::untrack(|| place.hold(&named, || named.update_styling(again())));
        }
        now
    });
    follow_settings(editor.editor(), &source.place, move || styling());
    xvc_core::undo_by_place(editor.editor());
    let (text, revision, settled) = (editor.editor().clone(), file.revision, source.writing.clone());
    Effect::new(move |_| {
        text.cursor.track();
        revision.track();
        Effect::untrack(|| settled.settle());
    });
    let (viewport, scrolled) = (editor.editor().viewport, source.writing.clone());
    Effect::new(move |before: Option<Point>| {
        let top = viewport.get().origin();
        if before.is_some_and(|before| before != top) {
            Effect::untrack(|| scrolled.put_away());
        }
        top
    });
    let (front, hidden) = (shell.clone(), source.clone());
    Effect::new(move |was_in_front| {
        let is_in_front = front.front_source().is_some_and(|front| Rc::ptr_eq(&front, &hidden));
        if was_in_front == Some(true) && !is_in_front {
            Effect::untrack(|| hidden.writing.put_away());
        }
        is_in_front
    });
    let (moved, left) = (source.writing.clone(), source.writing.clone());
    let (shell, clicked) = (shell.clone(), source.clone());
    let editor = heed_wheel(keep_caret(editor), &source.place)
        .accessible_label(match language {
            Kind::Tex => "LaTeX source",
            Kind::Typst => "Typst source",
            _ => "Text",
        })
        .on_event_cont(listener::PointerMove, move |_, e| {
            moved.pointer_moved(e.current.logical_point(), !e.current.buttons.is_empty());
        })
        .on_event_cont(listener::PointerLeave, move |_, _| left.pointer_moved(Point::new(-1.0, -1.0), false))
        .on_event_cont(listener::PointerDown, move |_, e| {
            clicked.writing.dismiss_card();
            let point = e.state.logical_point();
            if e.button == Some(PointerButton::Secondary) {
                let at = clicked.writing.origin_now() + point.to_vec2();
                let (shell, clicked) = (shell.clone(), clicked.clone());
                // The caret goes there first.
                Timer::next_frame(move || shell.source_menu(&clicked, at));
            } else if e.state.modifiers == Modifiers::CONTROL
                && clicked.kind.get_untracked().is_manuscript()
                && let Some(offset) = clicked.writing.offset_at(point)
            {
                shell.follow_name(&clicked, offset);
            }
        });
    editor.style(|s| {
        s.absolute()
            .size_full()
            .color(theme::text())
            // Lines wrap, but the space at the end of one can stick out. Floem's
            // own style keeps that axis scrolling, so its bar goes out of sight. The
            // other one has a strip of its own, which that space does not widen.
            .class(ScrollClass, |s| {
                s.scrollbar_width(6.0)
                    .border_right(6.0)
                    .border_color(Color::TRANSPARENT)
                    .custom(|s: ScrollCustomStyle| s.vertical_bar_inset(-6.0).horizontal_bar_inset(-24.0))
            })
            .class(EditorViewClass, |s| s.max_width_full())
            .class(ScrollHandleClass, |s| s.background(theme::scrollbar()).border_radius(3.0))
    })
}

type Choice = (&'static str, fn(&Rc<OpenFile>));

/// Something else wrote the file, it could not be written, or there is text of it
/// that never was.
pub fn conflict(file: &Rc<OpenFile>) -> impl IntoView + use<> {
    let (state, never_saved) = (file.save_state, file.never_saved);
    let trouble = Memo::new(move |_| match state.get() {
        SaveState::Saved | SaveState::Unsaved => None,
        other => Some(other),
    });
    let (paper, before) = (file.clone(), file.clone());
    let now = Stack::new()
        .children(move || {
            let name = paper.follow_name();
            let (message, choices): (_, &[Choice]) = match trouble.get() {
                None | Some(SaveState::Saved | SaveState::Unsaved) => return Vec::new(),
                Some(SaveState::ChangedOnDisk) => (
                    format!("{name} changed on disk. Autosave is paused."),
                    &[
                        ("Use theirs", |file| file.resolve_disk_change(true)),
                        ("Keep mine", |file| file.resolve_disk_change(false)),
                    ],
                ),
                Some(SaveState::Missing) => (
                    format!("{name} is no longer on disk. Autosave is paused."),
                    &[("Write it again", OpenFile::write_again), ("Save a copy…", choose_copy)],
                ),
                Some(SaveState::Failed(reason)) => (format!("Not saved. {reason}"), &[("Try again", OpenFile::save)]),
            };
            vec![notice(&paper, message, choices)]
        })
        .style(|s| s.width_full());
    let earlier = Stack::new()
        .children(move || {
            let Some(kept) = never_saved.with(|text| text.as_ref().map(|text| text.kept)) else { return Vec::new() };
            let message = format!("{} has text of {} that was never saved.", before.follow_name(), moment(kept));
            vec![notice(
                &before,
                message,
                &[("Bring it back", OpenFile::bring_back), ("Discard", OpenFile::discard_never_saved)],
            )]
        })
        .style(|s| s.width_full());
    Stack::vertical().children((now, earlier)).style(|s| s.width_full().flex_shrink(0.0))
}

/// A sentence that is narrower cannot be read.
const SENTENCE: f64 = 160.0;

/// A sentence across the pane, and what can be done. That goes below it where they have no room beside each other.
fn notice(file: &Rc<OpenFile>, message: String, choices: &[Choice]) -> impl IntoView + use<> {
    let choices = choices.iter().map(|(name, choose)| {
        let (name, choose, file) = (*name, *choose, file.clone());
        button(None, move || name.into(), Emphasis::Quiet, || true, move || choose(&file)).into_any()
    });
    let choices = Stack::horizontal()
        .children(choices.collect::<Vec<_>>())
        .style(|s| s.max_width_full().gap(10.0).flex_wrap(FlexWrap::Wrap).justify_end());
    Stack::horizontal()
        .children((
            icon(icon::WARNING, 16.0, || theme::warning().text),
            Label::new(message).style(|s| s.wrapped().flex_grow(1.0).flex_basis(0.0).min_width(SENTENCE)),
            choices,
        ))
        .style(|s| {
            s.width_full()
                .flex_wrap(FlexWrap::Wrap)
                .justify_end()
                .gap(10.0)
                .padding_horiz(14.0)
                .padding_vert(6.0)
                .items_center()
                .background(theme::warning().plane)
                .border_bottom(1.0)
                .border_color(theme::warning().border)
        })
}

/// Ask where a copy of the text goes.
fn choose_copy(file: &Rc<OpenFile>) {
    let (path, file) = (file.path(), file.clone());
    let mut dialog = FileDialog::new().title("Save a copy").default_name(file.name());
    if let Some(folder) = path.parent().filter(|folder| folder.is_dir()) {
        dialog = dialog.force_starting_directory(folder);
    }
    dialog.save(move |chosen| {
        if let Some(path) = chosen.and_then(|chosen| chosen.paths().first().cloned()) {
            file.save_copy(path);
        }
    });
}
