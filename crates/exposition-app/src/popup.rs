//! Where things go that lie over or under the text of an editor: lists, cards
//! and marks.

use std::ops::Range;

use floem::kurbo::{BezPath, Point, Rect, Size};
use floem::prelude::*;
use floem::views::editor::Editor;
use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::core::mode::Mode;

/// Where in the pane a popup of this size goes for a part of the text: below it,
/// or above when there is no room in the window. `origin` is the corner of the
/// pane, from which Floem places it.
pub fn beside(editor: &Editor, about: usize, origin: Point, window: Size, size: Size) -> Point {
    let (above, below) = editor.points_of_offset(about, CursorAffinity::Forward);
    let to_window = editor.window_origin.get() - editor.viewport.get().origin();
    let (above, below) = (above + to_window, below + to_window);
    let y = if below.y + size.height + 8.0 > window.height { above.y - size.height - 2.0 } else { below.y + 2.0 };
    Point::new(above.x.min(window.width - size.width - 12.0).max(8.0), y.max(8.0)) - origin.to_vec2()
}

/// The offset at a point of the pane, if there is text.
pub fn offset_at(editor: &Editor, origin: Point, point: Point) -> Option<usize> {
    let text = editor.window_origin.get_untracked() - origin.to_vec2();
    let view = editor.viewport.get_untracked();
    let point = point - text.to_vec2();
    let below = f64::from(editor.last_vline().get() as u32 + 1) * f64::from(editor.line_height(0));
    let point = Point::new(point.x + view.x0, point.y + view.y0);
    if point.x < 0.0 || point.y > below {
        return None;
    }
    let (offset, inside, _) = editor.offset_of_point(Mode::Insert, point);
    inside.then_some(offset)
}

/// One row of the text in view. A line that wraps has several.
pub struct Row<'a> {
    editor: &'a Editor,
    pub line: usize,
    pub y: f64,
    pub height: f64,
    /// The part of the text in it.
    pub interval: Range<usize>,
    /// Up to the last character of the row, not the line's ending.
    last: usize,
    left: f64,
}

impl Row<'_> {
    /// From where to where a range is in this row, if it is.
    pub fn span(&self, range: &Range<usize>) -> Option<(f64, f64)> {
        let (start, end) = (range.start.max(self.interval.start), range.end.min(self.last));
        // Where a line wraps, what starts at the end of a row is in the next one.
        let is_below = start == self.last && self.last == self.interval.end && range.end > start;
        let touches = start <= self.last && range.end >= self.interval.start && start <= end && !is_below;
        let whole = range.start >= self.interval.start || end > start;
        (touches && whole).then(|| {
            let from = self.editor.line_point_of_offset(start, CursorAffinity::Forward).x;
            let to = self.editor.line_point_of_offset(end, CursorAffinity::Backward).x;
            (self.left + from, self.left + to.max(from + 7.0))
        })
    }

    pub fn rect(&self, from: f64, to: f64) -> Rect {
        Rect::new(from, self.y, to, self.y + self.height)
    }
}

/// Call `paint` for each row in view.
pub fn each_row(editor: &Editor, origin: Point, mut paint: impl FnMut(Row)) {
    let view = editor.viewport.get();
    let left = editor.window_origin.get().x - origin.x - view.x0;
    let height = f64::from(editor.line_height(0));
    editor.screen_lines.with(|lines| {
        for info in lines.iter_line_info() {
            let (line, interval) = (info.vline_info.rvline.line, info.vline_info.interval);
            let last = interval.end.min(editor.offset_of_line_col(line, editor.line_end_col(line, true)));
            let interval = interval.start..interval.end;
            paint(Row { editor, line, y: info.vline_y - view.y0, height, interval, last, left });
        }
    });
}

/// A wavy line from one place to another.
pub fn wave(from: f64, to: f64, y: f64) -> BezPath {
    const HALF: f64 = 2.5;
    let mut path = BezPath::new();
    path.move_to((from, y));
    let mut x = from;
    let mut up = true;
    while x < to {
        let next = x + HALF;
        path.quad_to((x + HALF / 2.0, if up { y - 2.4 } else { y + 2.4 }), (next, y));
        (x, up) = (next, !up);
    }
    path
}
