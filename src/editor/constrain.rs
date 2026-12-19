//! What Shift does while drawing, and how a pen stroke is smoothed.

use super::marks::Pt;

/// `to` moved to the nearest multiple of 45 degrees around `from`, keeping the length.
pub fn straight(from: Pt, to: Pt) -> Pt {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let len = dx.hypot(dy);
    if len == 0.0 {
        return to;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    Pt::new(from.x + len * angle.cos(), from.y + len * angle.sin())
}

/// `to` moved so the box from `corner` to it is square, growing to the longer side and keeping the drag's direction.
pub fn square(corner: Pt, to: Pt) -> Pt {
    let (dx, dy) = (to.x - corner.x, to.y - corner.y);
    let side = dx.abs().max(dy.abs());
    let sign = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
    Pt::new(corner.x + sign(dx) * side, corner.y + sign(dy) * side)
}

/// Whether `p` is far enough from the last kept point to be worth keeping.
pub fn far_enough(last: Pt, p: Pt, min: f32) -> bool {
    last.dist(p) >= min
}

/// Rounds the corners of a stroke: two passes of cutting each corner at a quarter and three quarters of
/// its segments. The first and last points stay where they are.
pub fn smooth(pts: &[Pt]) -> Vec<Pt> {
    let mut cur = pts.to_vec();
    for _ in 0..2 {
        if cur.len() < 3 {
            break;
        }
        let mut next = Vec::with_capacity(cur.len() * 2);
        next.push(cur[0]);
        for w in cur.windows(2) {
            let (a, b) = (w[0], w[1]);
            next.push(Pt::new(0.75 * a.x + 0.25 * b.x, 0.75 * a.y + 0.25 * b.y));
            next.push(Pt::new(0.25 * a.x + 0.75 * b.x, 0.25 * a.y + 0.75 * b.y));
        }
        next.push(cur[cur.len() - 1]);
        cur = next;
    }
    cur
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Pt, x: f32, y: f32) -> bool {
        (a.x - x).abs() < 0.01 && (a.y - y).abs() < 0.01
    }

    #[test]
    fn a_nearly_flat_line_becomes_flat_with_its_length() {
        // length sqrt(10^2 + 3^2) = 10.4403
        assert!(near(
            straight(Pt::new(0.0, 0.0), Pt::new(10.0, 3.0)),
            10.4403,
            0.0
        ));
        assert!(near(
            straight(Pt::new(5.0, 5.0), Pt::new(5.0, 20.0)),
            5.0,
            20.0
        ));
    }

    #[test]
    fn a_diagonal_stays_diagonal_in_either_direction() {
        // length sqrt(10^2 + 9^2) = 13.4536; each side 9.5131
        assert!(near(
            straight(Pt::new(0.0, 0.0), Pt::new(10.0, 9.0)),
            9.5131,
            9.5131
        ));
        assert!(near(
            straight(Pt::new(0.0, 0.0), Pt::new(-10.0, 9.0)),
            -9.5131,
            9.5131
        ));
    }

    #[test]
    fn a_zero_length_line_is_left_alone() {
        assert_eq!(
            straight(Pt::new(2.0, 2.0), Pt::new(2.0, 2.0)),
            Pt::new(2.0, 2.0)
        );
    }

    #[test]
    fn a_box_grows_to_its_longer_side_in_the_drag_direction() {
        assert_eq!(
            square(Pt::new(10.0, 10.0), Pt::new(40.0, 25.0)),
            Pt::new(40.0, 40.0)
        );
        assert_eq!(
            square(Pt::new(10.0, 10.0), Pt::new(0.0, -30.0)),
            Pt::new(-30.0, -30.0)
        );
    }

    #[test]
    fn smoothing_keeps_the_ends_and_cuts_the_corner() {
        let out = smooth(&[Pt::new(0.0, 0.0), Pt::new(10.0, 0.0), Pt::new(10.0, 10.0)]);
        assert_eq!(out[0], Pt::new(0.0, 0.0));
        assert_eq!(*out.last().unwrap(), Pt::new(10.0, 10.0));
        // No point is left on the sharp corner (10, 0).
        assert!(out.iter().all(|p| p.dist(Pt::new(10.0, 0.0)) > 0.5));
        assert!(out.len() > 3);
    }

    #[test]
    fn short_strokes_are_not_changed() {
        let two = [Pt::new(0.0, 0.0), Pt::new(4.0, 4.0)];
        assert_eq!(smooth(&two), two.to_vec());
    }
}
