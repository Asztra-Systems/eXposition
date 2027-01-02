//! An answer as it is shown: text, lists, tables, code and mathematics, each part set
//! in its own way, and all of it to be selected.
//!
//! An answer grows while it is read. A part that has not changed stays the view that it
//! was, so nothing flickers and a selection stays.

use std::hash::{DefaultHasher, Hash, Hasher};

use floem::AnyView;
use floem::kurbo::{BezPath, Line, Point, Size, Stroke};
use floem::prelude::*;
use floem_renderer::Renderer;

use crate::markup::{self, Block, Piece, spoken};
use crate::prose::{self, Ink, Level, Look, Span};
use crate::reply::{Code, Room, code, framed};
use crate::theme;
use crate::widgets::quiet_scroll;

/// A part with its place, by which it is known again.
#[derive(Clone)]
struct Placed {
    block: Block,
    is_first: bool,
    /// Whether the part before it is text as well, which needs less room.
    follows_text: bool,
    key: (usize, u64),
}

fn placed(text: &str) -> Vec<Placed> {
    let mut placed: Vec<Placed> = Vec::new();
    for (at, block) in markup::read(text).into_iter().enumerate() {
        let follows_text =
            placed.last().is_some_and(|before| !matches!(before.block, Block::Code { .. } | Block::Math { .. }));
        let mut hasher = DefaultHasher::new();
        format!("{block:?}").hash(&mut hasher);
        let key = (at, hasher.finish());
        placed.push(Placed { block, is_first: at == 0, follows_text, key });
    }
    placed
}

/// Whether an answer is nothing but short text, and its bubble as small as that.
pub fn is_plain(text: &str) -> bool {
    text.len() < 400 && markup::read(text).iter().all(|block| matches!(block, Block::Text(_)))
}

/// A whole text with its marks. It has the margins that it needs in a bubble.
pub fn written(text: impl Fn() -> String + 'static, room: Room) -> Stack {
    let parts = Memo::new(move |_| PartsOf(placed(&text())));
    Stack::vertical()
        .keyed_children(move || parts.get().0, |one| one.key, move |one| part(one, room))
        .style(|s| s.width_full().min_width(0.0))
}

#[derive(Clone)]
struct PartsOf(Vec<Placed>);

impl PartialEq for PartsOf {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| a.key == b.key)
    }
}

fn part(one: Placed, room: Room) -> AnyView {
    let above = match (&one.block, one.is_first, one.follows_text) {
        (Block::Heading(_), false, _) => 14.0,
        (Block::Item { .. }, false, true) => 5.0,
        (_, true, _) => 2.0,
        (_, _, true) => 9.0,
        _ => 11.0,
    };
    let inset = move |s: floem::style::Style| s.margin_horiz(room.inset()).margin_top(above);
    match one.block {
        Block::Text(spans) => {
            prose::spans(spans, theme::chat_size, theme::reply_text).on_page(room.on_page()).style(inset).into_any()
        }
        Block::Heading(spans) => {
            let spans = spans.into_iter().map(|span| match span.look {
                Look::Plain | Look::Slanted => Span { look: Look::Strong, ..span },
                _ => span,
            });
            prose::spans(spans.collect(), || theme::chat_size() + 1.0, theme::reply_text)
                .on_page(room.on_page())
                .style(inset)
                .into_any()
        }
        Block::Item { depth, mark, text } => Stack::horizontal()
            .children((
                Label::new(mark).style(|s| {
                    s.min_width(18.0 * theme::chat_scale())
                        .flex_shrink(0.0)
                        .font_size(theme::chat_size())
                        .line_height(20.0 / 14.5)
                        .color(theme::reply_faint())
                }),
                prose::spans(text, theme::chat_size, theme::reply_text)
                    .on_page(room.on_page())
                    .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0)),
            ))
            .style(move |s| inset(s).gap(4.0).items_start().padding_left(16.0 * depth as f64))
            .into_any(),
        Block::Quote(spans) => Stack::vertical()
            .children(prose::spans(spans, theme::chat_size, theme::reply_faint).on_page(room.on_page()))
            .style(move |s| inset(s).padding_left(10.0).border_left(2.0).border_color(theme::reply_line()))
            .into_any(),
        Block::Code { language, text } => {
            let spans = vec![Span { text, look: Look::Code(Ink::Text), level: Level::Line, to: None }];
            let code = code(Code { language: named(&language), spans, output: None }, room);
            Stack::vertical().children(code).style(move |s| s.width_full().min_width(0.0).margin_top(above)).into_any()
        }
        Block::Math { source, pieces } => {
            let heard = spoken(&pieces);
            let picture = Stack::horizontal().children(formula(&pieces, 1.0)).style(|s| s.items_center());
            Stack::new()
                .children(framed(picture.into_any(), heard, source, true))
                .style(move |s| s.width_full().min_width(0.0).padding_horiz(room.inset()).margin_top(above - 4.0))
                .into_any()
        }
        Block::Table(rows) => {
            Stack::new().children(table(rows, room)).style(move |s| inset(s).min_width(0.0)).into_any()
        }
        Block::Rule => Empty::new().style(move |s| inset(s).height(1.0).background(theme::reply_line())).into_any(),
    }
}

/// The name of a language as it is usually written.
fn named(language: &str) -> String {
    match language.to_lowercase().as_str() {
        "" => "Text",
        "python" | "py" => "Python",
        "lean" | "lean4" => "Lean",
        "latex" | "tex" => "LaTeX",
        "typst" | "typ" => "Typst",
        "cpp" | "c++" | "cc" => "C++",
        "bibtex" | "bib" => "BibTeX",
        "json" => "JSON",
        "bash" | "sh" | "shell" => "Shell",
        _ => return language.to_owned(),
    }
    .to_owned()
}

/// Columns beside each other. A table that is wider than the answer is scrolled.
fn table(rows: Vec<Vec<Vec<Span>>>, room: Room) -> impl IntoView {
    let count = rows.iter().map(Vec::len).max().unwrap_or(0);
    let columns = (0..count).map(|column| {
        let cells = rows.iter().enumerate().map(|(row, cells)| {
            let spans = cells.get(column).cloned().unwrap_or_default();
            let spans = match row {
                0 => spans.into_iter().map(|span| match span.look {
                    Look::Plain => Span { look: Look::Strong, ..span },
                    _ => span,
                }),
                _ => return cell(spans, false, room),
            };
            cell(spans.collect(), true, room)
        });
        Stack::vertical().children(cells.collect::<Vec<_>>()).style(|s| s.flex_shrink(0.0)).into_any()
    });
    quiet_scroll(Scroll::new(Stack::horizontal().children(columns.collect::<Vec<_>>())))
        .style(|s| s.max_width_full().min_width(0.0))
}

fn cell(spans: Vec<Span>, is_head: bool, room: Room) -> AnyView {
    Stack::horizontal()
        .children(prose::formula(spans, || theme::chat_size() - 1.0, theme::reply_text).on_page(room.on_page()))
        .style(move |s| {
            s.height(29.0 * theme::chat_scale())
                .width_full()
                .items_center()
                .padding_right(20.0)
                .border_bottom(if is_head { 1.5 } else { 1.0 })
                .border_color(theme::reply_line())
        })
        .into_any()
}

// Displayed formulas

/// The parts of a formula beside each other. `scale` is their size beside that of text.
fn formula(pieces: &[Piece], scale: f32) -> Vec<AnyView> {
    pieces.iter().map(|piece| set(piece, scale)).collect()
}

fn line(pieces: &[Piece], scale: f32) -> Stack {
    Stack::horizontal().children(formula(pieces, scale)).style(|s| s.items_center().flex_shrink(0.0))
}

fn sign(sign: String, scale: f32) -> AnyView {
    let spans = vec![Span { text: sign, look: Look::Sign, level: Level::Line, to: None }];
    prose::formula(spans, move || theme::chat_size() * 1.12 * scale, theme::reply_text).into_any()
}

fn set(piece: &Piece, scale: f32) -> AnyView {
    let space = move |part: f32| f64::from(theme::chat_size() * scale * part);
    match piece {
        Piece::Run(spans) => {
            prose::formula(spans.clone(), move || theme::chat_size() * 1.12 * scale, theme::reply_text)
                .style(|s| s.flex_shrink(0.0))
                .into_any()
        }
        Piece::Fraction(above, below) => {
            let inner = (scale * 0.92).max(0.72);
            let bar = Empty::new().style(|s| s.width_full().height(1.2).background(theme::reply_text()));
            Stack::vertical()
                .children((line(above, inner), bar, line(below, inner)))
                .style(move |s| {
                    s.items_center().flex_shrink(0.0).gap(space(0.04)).margin_horiz(space(0.14)).padding_horiz(1.0)
                })
                .into_any()
        }
        Piece::Big { sign: name, below, above } => {
            let is_word = name.chars().all(|one| one.is_alphabetic() || one == ' ') || name.chars().count() > 1;
            let size = if is_word { scale } else { scale * 1.65 };
            let small = (scale * 0.72).max(0.62);
            Stack::vertical()
                .children((line(above, small), sign(name.clone(), size), line(below, small)))
                .style(move |s| s.items_center().flex_shrink(0.0).margin_right(space(0.22)))
                .into_any()
        }
        Piece::Rows { open, close, rows } => {
            let count = rows.iter().map(Vec::len).max().unwrap_or(0);
            let (is_bare, lines) = (open.is_empty() && close.is_empty(), rows.len());
            // What stands in one row has to be level, whatever is in it.
            let tall: Vec<bool> = rows.iter().map(|row| row.iter().any(|cell| is_tall(cell))).collect();
            let columns = (0..count).map(|column| {
                let cells = rows.iter().zip(&tall).map(|(row, tall)| {
                    let height = if *tall { 3.3 } else { 1.75 };
                    Stack::horizontal()
                        .children(row.get(column).map(|cell| formula(cell, scale)).unwrap_or_default())
                        .style(move |s| s.height(space(height)).items_center().flex_shrink(0.0))
                        .into_any()
                });
                // A line that is aligned at a sign has what is before it on the right.
                let to_right = is_bare && column % 2 == 0 && count > 1;
                Stack::vertical()
                    .children(cells.collect::<Vec<_>>())
                    .style(move |s| {
                        let s = s.flex_shrink(0.0);
                        if to_right { s.items_end() } else { s.items_start() }
                    })
                    .into_any()
            });
            let inner = Stack::horizontal().children(columns.collect::<Vec<_>>()).style(move |s| {
                s.flex_shrink(0.0).gap(if is_bare { 0.0 } else { space(0.9) }).padding_horiz(space(0.2))
            });
            let parts = bracket(open, lines).into_iter().chain([inner.into_any()]).chain(bracket(close, lines));
            Stack::horizontal()
                .children(parts.collect::<Vec<_>>())
                .style(|s| s.items_stretch().flex_shrink(0.0))
                .into_any()
        }
    }
}

fn is_tall(cell: &[Piece]) -> bool {
    cell.iter().any(|piece| !matches!(piece, Piece::Run(_)))
}

/// A bracket as high as what it is beside.
fn bracket(sign: &'static str, lines: usize) -> Option<AnyView> {
    if sign.is_empty() {
        return None;
    }
    let width = if sign == "{" || sign == "}" { 9.0 } else { 6.0 };
    let _ = lines;
    let drawn = Canvas::new(move |cx, size: Size| {
        let (w, h) = (size.width, size.height);
        let pen = Stroke::new(1.25);
        let color = theme::reply_text();
        let mut path = BezPath::new();
        match sign {
            "(" => {
                path.move_to((w - 1.0, 1.0));
                path.quad_to((-w * 0.55 + 1.0, h / 2.0), (w - 1.0, h - 1.0));
            }
            ")" => {
                path.move_to((1.0, 1.0));
                path.quad_to((w * 1.55 - 1.0, h / 2.0), (1.0, h - 1.0));
            }
            "[" => {
                path.move_to((w - 1.0, 1.0));
                path.line_to((1.0, 1.0));
                path.line_to((1.0, h - 1.0));
                path.line_to((w - 1.0, h - 1.0));
            }
            "]" => {
                path.move_to((1.0, 1.0));
                path.line_to((w - 1.0, 1.0));
                path.line_to((w - 1.0, h - 1.0));
                path.line_to((1.0, h - 1.0));
            }
            "{" | "}" => {
                let at = |x: f64, y: f64| Point::new(if sign == "{" { x } else { w - x }, y);
                let (middle, turn) = (w / 2.0, (h / 8.0).min(7.0));
                path.move_to(at(w - 1.0, 1.0));
                path.quad_to(at(middle, 1.0), at(middle, 1.0 + turn));
                path.line_to(at(middle, h / 2.0 - turn));
                path.quad_to(at(middle, h / 2.0), at(1.0, h / 2.0));
                path.quad_to(at(middle, h / 2.0), at(middle, h / 2.0 + turn));
                path.line_to(at(middle, h - 1.0 - turn));
                path.quad_to(at(middle, h - 1.0), at(w - 1.0, h - 1.0));
            }
            "‖" => {
                for x in [w / 2.0 - 1.5, w / 2.0 + 1.5] {
                    cx.stroke(&Line::new((x, 0.0), (x, h)), color, &pen);
                }
            }
            _ => cx.stroke(&Line::new((w / 2.0, 0.0), (w / 2.0, h)), color, &pen),
        }
        cx.stroke(&path, color, &pen);
    });
    Some(drawn.style(move |s| s.width(width).height_full().flex_shrink(0.0)).into_any())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_did_not_change_keeps_its_place_while_an_answer_grows() {
        let (before, after) = (placed("One.\n\nTwo"), placed("One.\n\nTwo and more.\n\nThree."));
        assert_eq!(before[0].key, after[0].key);
        assert_ne!(before[1].key, after[1].key);
        assert_eq!(after.len(), 3);
    }

    #[test]
    fn only_short_text_has_a_small_bubble() {
        assert!(is_plain("Yes. Here $x > 0$."));
        assert!(!is_plain("# Title\n\nText."));
        assert!(!is_plain("$$x$$"));
        assert!(!is_plain(&"long ".repeat(100)));
    }
}
