//! The bubbles of the conversation: the researcher's on the right, Lemma's on
//! the left, each with a tail at its lower outer corner.

use floem::kurbo::{Affine, BezPath, ParamCurve, PathEl, PathSeg, Point, Rect, Size};
use floem::paint::PaintCx;
use floem::prelude::*;
use floem_renderer::Renderer;

use crate::theme;

const RADIUS: f64 = 19.0;
/// The least height, with one line of text.
pub const LEAST: f64 = 2.0 * RADIUS;

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Lemma,
    Researcher,
}

/// `content` in a bubble that is as large as it needs.
pub fn bubble(side: Side, content: impl IntoView + 'static) -> Stack {
    let shape = Canvas::new(move |cx, size| paint(cx, size, side))
        .style(|s| s.absolute().inset(0.0).size_full().pointer_events_none());
    Stack::vertical()
        .children((shape, content))
        // Side and colour say who speaks. A screen reader needs words for it.
        .semantics(move |node| {
            node.set_role(floem::accesskit::Role::Group);
            node.set_label(match side {
                Side::Lemma => "Lemma says",
                Side::Researcher => "You said",
            });
        })
        .style(move |s| {
            s.min_width(LEAST).min_height(LEAST).justify_center().color(match side {
                Side::Lemma => theme::reply_text(),
                Side::Researcher => Color::WHITE,
            })
        })
}

fn paint(cx: &mut PaintCx, size: Size, side: Side) {
    if size.width < 1.0 {
        return;
    }
    let color = match side {
        Side::Lemma => theme::reply(),
        Side::Researcher => theme::request(),
    };
    cx.fill(&Rect::from_origin_size(Point::ZERO, size).to_rounded_rect(RADIUS), color, 0.0);
    // The renderer turns a cubic into one quadratic, so it gets quadratics.
    let tail = tail(size.height);
    let mirror = Affine::new([-1.0, 0.0, 0.0, 1.0, size.width, 0.0]);
    let tail = if side == Side::Researcher { mirror * tail } else { tail };
    cx.fill(&tail, color, 0.0);
}

/// The lower left corner with the tail, for a bubble of this height. It covers
/// the round corner that lies below it.
fn tail(height: f64) -> BezPath {
    let at = |x: f64, y: f64| Point::new(x, height + y);
    let mut outline = BezPath::new();
    outline.move_to(at(19.0, 0.0));
    outline.curve_to(at(16.38, 0.0), at(13.94, -0.46), at(11.58, -1.49));
    outline.curve_to(at(7.4, 0.95), at(1.9, 1.35), at(-4.6, 0.15));
    outline.curve_to(at(-5.42, 0.0), at(-5.43, -0.72), at(-4.75, -1.06));
    outline.curve_to(at(-0.1, -3.54), at(2.25, -7.68), at(0.81, -13.15));
    outline.curve_to(at(0.29, -15.22), at(0.0, -17.11), at(0.0, -19.0));
    outline.line_to(at(19.0, -19.0));
    outline.close_path();
    let mut path = BezPath::new();
    for segment in outline.segments() {
        if path.is_empty() {
            path.move_to(segment.start());
        }
        match segment {
            PathSeg::Cubic(cubic) => cubic.to_quads(0.02).for_each(|(_, _, quad)| path.quad_to(quad.p1, quad.p2)),
            other => path.push(match other.as_path_el() {
                PathEl::MoveTo(to) => PathEl::LineTo(to),
                element => element,
            }),
        }
    }
    path.close_path();
    path
}

#[cfg(test)]
mod tests {
    use floem::kurbo::Shape;

    use super::*;

    #[test]
    fn the_tail_reaches_out_below_the_corner_and_no_farther() {
        let bounds = tail(60.0).bounding_box();
        assert!((-5.5..-5.0).contains(&bounds.x0), "{bounds:?}");
        assert!((60.5..61.0).contains(&bounds.y1), "{bounds:?}");
        assert_eq!((bounds.x1, bounds.y0), (19.0, 41.0));
    }
}
