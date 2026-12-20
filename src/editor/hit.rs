//! Which mark is under the pointer, which handle of the selected mark is, and what dragging a handle does.

use super::constrain;
use super::marks::{Doc, Mark, Measure, Pt, Rect, Shape};

/// Distance from `p` to the segment `a`-`b`.
pub fn dist_to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let (vx, vy) = (b.x - a.x, b.y - a.y);
    let len2 = vx * vx + vy * vy;
    if len2 == 0.0 {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * vx + (p.y - a.y) * vy) / len2).clamp(0.0, 1.0);
    p.dist(Pt::new(a.x + t * vx, a.y + t * vy))
}

fn near_polyline(pts: &[Pt], p: Pt, reach: f32) -> bool {
    match pts {
        [] => false,
        [one] => one.dist(p) <= reach,
        _ => pts
            .windows(2)
            .any(|w| dist_to_segment(p, w[0], w[1]) <= reach),
    }
}

/// True when `p` is on `mark`, allowing `tol` pixels around its drawn outline. Outlines (rectangle, ellipse) are
/// hit on the line itself; text, steps and redactions on their whole box.
pub fn hit(mark: &Mark, p: Pt, tol: f32, m: &dyn Measure) -> bool {
    let reach = mark.stroke_width() / 2.0 + tol;
    match &mark.shape {
        Shape::Arrow { from, to } | Shape::Line { from, to } => {
            dist_to_segment(p, *from, *to) <= reach
        }
        Shape::Rect { a, b } => {
            let r = Rect::from_corners(*a, *b);
            let corners = [
                Pt::new(r.x0, r.y0),
                Pt::new(r.x1, r.y0),
                Pt::new(r.x1, r.y1),
                Pt::new(r.x0, r.y1),
            ];
            (0..4).any(|i| dist_to_segment(p, corners[i], corners[(i + 1) % 4]) <= reach)
        }
        Shape::Ellipse { a, b } => {
            let r = Rect::from_corners(*a, *b);
            let (rx, ry) = ((r.width() / 2.0).max(0.5), (r.height() / 2.0).max(0.5));
            let c = r.center();
            let d = ((p.x - c.x) / rx).hypot((p.y - c.y) / ry);
            (d - 1.0).abs() * rx.min(ry) <= reach
        }
        Shape::Pen { pts } | Shape::Highlight { pts } => near_polyline(pts, p, reach),
        Shape::Text { .. } | Shape::Redact { .. } => mark.bounds(m).grow(tol).contains(p),
        Shape::Step { at } => at.dist(p) <= mark.step_radius() + tol,
    }
}

/// The id of the topmost mark under `p`.
pub fn topmost(doc: &Doc, p: Pt, tol: f32, m: &dyn Measure) -> Option<u32> {
    doc.marks
        .iter()
        .rev()
        .find(|mark| hit(mark, p, tol, m))
        .map(|mark| mark.id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Start,
    End,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// The handles a selected mark shows: its two ends for a line or arrow, else the corners of its box.
pub fn handles(mark: &Mark, m: &dyn Measure) -> Vec<(Handle, Pt)> {
    if let Shape::Arrow { from, to } | Shape::Line { from, to } = &mark.shape {
        return vec![(Handle::Start, *from), (Handle::End, *to)];
    }
    let b = mark.bounds(m);
    vec![
        (Handle::TopLeft, Pt::new(b.x0, b.y0)),
        (Handle::TopRight, Pt::new(b.x1, b.y0)),
        (Handle::BottomLeft, Pt::new(b.x0, b.y1)),
        (Handle::BottomRight, Pt::new(b.x1, b.y1)),
    ]
}

pub fn handle_at(mark: &Mark, p: Pt, tol: f32, m: &dyn Measure) -> Option<Handle> {
    handles(mark, m)
        .into_iter()
        .find(|(_, at)| at.dist(p) <= tol)
        .map(|(h, _)| h)
}

const MIN_SIZE: f32 = 1.0;
const MIN_TEXT: f32 = 6.0;

/// Moves `handle` of `mark` to `to`. With `shift` a line keeps to 45 degree angles and a box stays square.
pub fn drag_handle(mark: &mut Mark, handle: Handle, to: Pt, shift: bool, m: &dyn Measure) {
    if let Shape::Arrow { from, to: end } | Shape::Line { from, to: end } = &mut mark.shape {
        match handle {
            Handle::Start => {
                *from = if shift {
                    constrain::straight(*end, to)
                } else {
                    to
                }
            }
            _ => {
                *end = if shift {
                    constrain::straight(*from, to)
                } else {
                    to
                }
            }
        }
        return;
    }
    let old = mark.bounds(m);
    let fixed = match handle {
        Handle::TopLeft => Pt::new(old.x1, old.y1),
        Handle::TopRight => Pt::new(old.x0, old.y1),
        Handle::BottomLeft => Pt::new(old.x1, old.y0),
        _ => Pt::new(old.x0, old.y0),
    };
    let to = if shift {
        constrain::square(fixed, to)
    } else {
        to
    };
    let mut new = Rect::from_corners(fixed, to);
    new.x1 = new.x1.max(new.x0 + MIN_SIZE);
    new.y1 = new.y1.max(new.y0 + MIN_SIZE);
    fit_to(mark, &old, &new);
}

/// Stretches `mark` from the box `old` to the box `new`.
fn fit_to(mark: &mut Mark, old: &Rect, new: &Rect) {
    let (corner_a, corner_b) = (Pt::new(new.x0, new.y0), Pt::new(new.x1, new.y1));
    match &mut mark.shape {
        Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Redact { a, b } => {
            *a = corner_a;
            *b = corner_b;
        }
        Shape::Pen { pts } | Shape::Highlight { pts } => {
            let map = |v: f32, o0: f32, o1: f32, n0: f32, n1: f32| {
                if o1 - o0 <= 0.0 {
                    (n0 + n1) / 2.0
                } else {
                    n0 + (v - o0) / (o1 - o0) * (n1 - n0)
                }
            };
            for p in pts.iter_mut() {
                *p = Pt::new(
                    map(p.x, old.x0, old.x1, new.x0, new.x1),
                    map(p.y, old.y0, old.y1, new.y0, new.y1),
                );
            }
        }
        Shape::Text { at, .. } => {
            let ratio = new.height() / old.height().max(MIN_SIZE);
            mark.style.text_size = (mark.style.text_size * ratio).max(MIN_TEXT);
            *at = corner_a;
        }
        Shape::Step { at } => {
            let ratio = new.width() / old.width().max(MIN_SIZE);
            mark.style.text_size = (mark.style.text_size * ratio).max(MIN_TEXT);
            *at = new.center();
        }
        Shape::Arrow { .. } | Shape::Line { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::marks::{Fixed, Style};

    fn mark(shape: Shape) -> Mark {
        Mark {
            id: 1,
            shape,
            style: Style {
                thickness: 4.0,
                text_size: 20.0,
                ..Style::default()
            },
        }
    }

    fn p(x: f32, y: f32) -> Pt {
        Pt::new(x, y)
    }

    #[test]
    fn a_line_is_hit_within_half_its_width_plus_tolerance() {
        let m = mark(Shape::Line {
            from: p(0.0, 0.0),
            to: p(100.0, 0.0),
        });
        // reach = 4/2 + 3 = 5
        assert!(hit(&m, p(50.0, 5.0), 3.0, &Fixed));
        assert!(!hit(&m, p(50.0, 5.5), 3.0, &Fixed));
        assert!(!hit(&m, p(105.5, 0.0), 3.0, &Fixed));
    }

    #[test]
    fn a_rectangle_is_hit_on_its_outline_not_inside() {
        let m = mark(Shape::Rect {
            a: p(10.0, 10.0),
            b: p(110.0, 60.0),
        });
        assert!(hit(&m, p(60.0, 10.0), 0.0, &Fixed));
        assert!(hit(&m, p(110.0, 40.0), 0.0, &Fixed));
        assert!(!hit(&m, p(60.0, 35.0), 0.0, &Fixed));
    }

    #[test]
    fn an_ellipse_is_hit_on_its_outline_not_inside() {
        let m = mark(Shape::Ellipse {
            a: p(0.0, 0.0),
            b: p(100.0, 100.0),
        });
        assert!(hit(&m, p(100.0, 50.0), 0.0, &Fixed));
        assert!(hit(&m, p(50.0, 0.0), 0.0, &Fixed));
        assert!(!hit(&m, p(50.0, 50.0), 0.0, &Fixed));
        assert!(!hit(&m, p(5.0, 5.0), 0.0, &Fixed));
    }

    #[test]
    fn a_pen_stroke_is_hit_along_every_segment() {
        let m = mark(Shape::Pen {
            pts: vec![p(0.0, 0.0), p(50.0, 0.0), p(50.0, 50.0)],
        });
        assert!(hit(&m, p(50.0, 25.0), 1.0, &Fixed));
        assert!(!hit(&m, p(25.0, 25.0), 1.0, &Fixed));
    }

    #[test]
    fn text_step_and_redaction_are_hit_anywhere_inside() {
        let t = mark(Shape::Text {
            at: p(0.0, 0.0),
            text: "ab".into(),
        });
        assert!(hit(&t, p(19.0, 24.0), 0.0, &Fixed));
        assert!(!hit(&t, p(21.0, 10.0), 0.0, &Fixed));
        let s = mark(Shape::Step { at: p(50.0, 50.0) });
        assert!(hit(&s, p(50.0, 64.0), 0.0, &Fixed)); // radius 15
        assert!(!hit(&s, p(50.0, 66.0), 0.0, &Fixed));
        let r = mark(Shape::Redact {
            a: p(0.0, 0.0),
            b: p(10.0, 10.0),
        });
        assert!(hit(&r, p(5.0, 5.0), 0.0, &Fixed));
    }

    #[test]
    fn the_topmost_mark_wins() {
        let mut d = Doc::default();
        let below = d.add(
            Shape::Redact {
                a: p(0.0, 0.0),
                b: p(50.0, 50.0),
            },
            Style::default(),
        );
        let above = d.add(
            Shape::Redact {
                a: p(20.0, 20.0),
                b: p(80.0, 80.0),
            },
            Style::default(),
        );
        assert_eq!(topmost(&d, p(30.0, 30.0), 0.0, &Fixed), Some(above));
        assert_eq!(topmost(&d, p(10.0, 10.0), 0.0, &Fixed), Some(below));
        assert_eq!(topmost(&d, p(90.0, 90.0), 0.0, &Fixed), None);
    }

    #[test]
    fn dragging_a_corner_keeps_the_opposite_corner() {
        let mut m = mark(Shape::Rect {
            a: p(10.0, 10.0),
            b: p(50.0, 40.0),
        });
        drag_handle(&mut m, Handle::TopLeft, p(0.0, 20.0), false, &Fixed);
        assert_eq!(
            m.shape,
            Shape::Rect {
                a: p(0.0, 20.0),
                b: p(50.0, 40.0)
            }
        );
        // Dragging past the fixed corner flips the box instead of inverting it.
        drag_handle(&mut m, Handle::BottomRight, p(-30.0, 5.0), false, &Fixed);
        assert_eq!(
            m.shape,
            Shape::Rect {
                a: p(-30.0, 5.0),
                b: p(0.0, 20.0)
            }
        );
    }

    #[test]
    fn shift_keeps_a_dragged_box_square() {
        let mut m = mark(Shape::Ellipse {
            a: p(0.0, 0.0),
            b: p(10.0, 10.0),
        });
        drag_handle(&mut m, Handle::BottomRight, p(40.0, 25.0), true, &Fixed);
        assert_eq!(
            m.shape,
            Shape::Ellipse {
                a: p(0.0, 0.0),
                b: p(40.0, 40.0)
            }
        );
    }

    #[test]
    fn dragging_a_line_end_moves_only_that_end() {
        let mut m = mark(Shape::Arrow {
            from: p(0.0, 0.0),
            to: p(10.0, 0.0),
        });
        drag_handle(&mut m, Handle::End, p(30.0, 40.0), false, &Fixed);
        assert_eq!(
            m.shape,
            Shape::Arrow {
                from: p(0.0, 0.0),
                to: p(30.0, 40.0)
            }
        );
    }

    #[test]
    fn resizing_a_pen_stroke_scales_its_points() {
        let mut m = mark(Shape::Pen {
            pts: vec![p(0.0, 0.0), p(10.0, 5.0), p(20.0, 10.0)],
        });
        drag_handle(&mut m, Handle::BottomRight, p(40.0, 30.0), false, &Fixed);
        assert_eq!(
            m.shape,
            Shape::Pen {
                pts: vec![p(0.0, 0.0), p(20.0, 15.0), p(40.0, 30.0)]
            }
        );
    }

    #[test]
    fn resizing_text_scales_its_size_by_the_height_change() {
        // One line at 20 px is 25 tall; stretching to 50 tall doubles the size.
        let mut m = mark(Shape::Text {
            at: p(0.0, 0.0),
            text: "ab".into(),
        });
        drag_handle(&mut m, Handle::BottomRight, p(40.0, 50.0), false, &Fixed);
        assert_eq!(m.style.text_size, 40.0);
    }

    #[test]
    fn handles_are_the_ends_of_a_line_and_the_corners_of_a_box() {
        let l = mark(Shape::Line {
            from: p(1.0, 2.0),
            to: p(3.0, 4.0),
        });
        assert_eq!(handles(&l, &Fixed).len(), 2);
        let r = mark(Shape::Redact {
            a: p(0.0, 0.0),
            b: p(8.0, 6.0),
        });
        assert_eq!(
            handle_at(&r, p(8.5, 6.0), 1.0, &Fixed),
            Some(Handle::BottomRight)
        );
        assert_eq!(handle_at(&r, p(4.0, 3.0), 1.0, &Fixed), None);
    }
}
