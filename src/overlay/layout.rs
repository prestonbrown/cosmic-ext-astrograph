//! Where the overlay's small surfaces go: the dimmed areas, the border, the label and the magnifier. Pure
//! arithmetic on whole logical pixels, which is what a subsurface can sit on.

use crate::geometry::{Point, Rect};

/// A rectangle on whole logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    /// The part inside `bounds`, `None` when nothing is left.
    pub fn clip(&self, bounds: &IRect) -> Option<IRect> {
        let x0 = self.x.max(bounds.x);
        let y0 = self.y.max(bounds.y);
        let x1 = self.right().min(bounds.right());
        let y1 = self.bottom().min(bounds.bottom());
        (x1 > x0 && y1 > y0).then(|| IRect::new(x0, y0, x1 - x0, y1 - y0))
    }

    pub fn inside(&self, bounds: &IRect) -> bool {
        self.x >= bounds.x
            && self.y >= bounds.y
            && self.right() <= bounds.right()
            && self.bottom() <= bounds.bottom()
    }

    #[cfg(test)]
    pub fn overlaps(&self, other: &IRect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

/// Thickness in logical pixels of the accent line around the lit area, and of the dark line outside it.
pub const ACCENT_WIDTH: i32 = 2;
pub const OUTLINE_WIDTH: i32 = 1;

/// The lit rectangle on whole logical pixels: each edge rounds to the nearest pixel, and it is at least one
/// pixel in each direction. `None` when it lies wholly outside the screen.
pub fn lit_rect(rect: &Rect, screen: (i32, i32)) -> Option<IRect> {
    let x0 = rect.x.round() as i32;
    let y0 = rect.y.round() as i32;
    let x1 = (rect.right().round() as i32).max(x0 + 1);
    let y1 = (rect.bottom().round() as i32).max(y0 + 1);
    IRect::new(x0, y0, x1 - x0, y1 - y0).clip(&IRect::new(0, 0, screen.0, screen.1))
}

/// Four rectangles that together cover a ring, in the order top, bottom, left, right.
pub type Ring = [Option<IRect>; 4];

/// Everything drawn on one screen besides the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The dimmed area: the screen minus the lit rectangle.
    pub dim: Ring,
    /// A line of `ACCENT_WIDTH` just outside the lit rectangle.
    pub accent: Ring,
    /// A line of `OUTLINE_WIDTH` outside the accent line, dark so the border reads on light content too.
    pub outline: Ring,
}

/// The dimmed area and the border for a screen of `screen` logical pixels. Without a lit rectangle the whole
/// screen is dimmed and there is no border.
pub fn frame(screen: (i32, i32), lit: Option<IRect>) -> Frame {
    let bounds = IRect::new(0, 0, screen.0, screen.1);
    let Some(lit) = lit else {
        return Frame {
            dim: [bounds.clip(&bounds), None, None, None],
            accent: [None; 4],
            outline: [None; 4],
        };
    };
    let (w, h) = screen;
    let side = |r: IRect| r.clip(&bounds);
    let dim = [
        side(IRect::new(0, 0, w, lit.y)),
        side(IRect::new(0, lit.bottom(), w, h - lit.bottom())),
        side(IRect::new(0, lit.y, lit.x, lit.h)),
        side(IRect::new(lit.right(), lit.y, w - lit.right(), lit.h)),
    ];
    let ring = |inner: IRect, width: i32| -> Ring {
        let outer = IRect::new(
            inner.x - width,
            inner.y - width,
            inner.w + 2 * width,
            inner.h + 2 * width,
        );
        [
            side(IRect::new(outer.x, outer.y, outer.w, width)),
            side(IRect::new(outer.x, inner.bottom(), outer.w, width)),
            side(IRect::new(outer.x, inner.y, width, inner.h)),
            side(IRect::new(inner.right(), inner.y, width, inner.h)),
        ]
    };
    let accent_outer = IRect::new(
        lit.x - ACCENT_WIDTH,
        lit.y - ACCENT_WIDTH,
        lit.w + 2 * ACCENT_WIDTH,
        lit.h + 2 * ACCENT_WIDTH,
    );
    Frame {
        dim,
        accent: ring(lit, ACCENT_WIDTH),
        outline: ring(accent_outer, OUTLINE_WIDTH),
    }
}

/// How far the label and magnifier sit from the pointer, so the pointer is never under them.
pub const POINTER_GAP: i32 = 18;
/// Space between the magnifier and the label.
pub const STACK_GAP: i32 = 4;

/// Where the magnifier and the size label go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    pub loupe: Option<IRect>,
    pub label: Option<IRect>,
}

/// Puts the magnifier and the label next to the pointer, in one column on the first side of the pointer where
/// both fit on the screen: below and right, below and left, above and right, above and left. Below the pointer
/// the magnifier comes first and the label under it; above, the label comes first and the magnifier is the
/// nearer to the pointer. On a screen too small for the column it is pushed inside as far as it goes.
pub fn place(
    pointer: Point,
    screen: (i32, i32),
    loupe: Option<(i32, i32)>,
    label: Option<(i32, i32)>,
) -> Placement {
    let sizes: Vec<(bool, (i32, i32))> = [loupe.map(|s| (true, s)), label.map(|s| (false, s))]
        .into_iter()
        .flatten()
        .collect();
    if sizes.is_empty() {
        return Placement::default();
    }
    let column_w = sizes.iter().map(|(_, s)| s.0).max().unwrap_or(0);
    let column_h =
        sizes.iter().map(|(_, s)| s.1).sum::<i32>() + STACK_GAP * (sizes.len() as i32 - 1);
    let (px, py) = (pointer.x.round() as i32, pointer.y.round() as i32);
    let bounds = IRect::new(0, 0, screen.0, screen.1);

    let mut column = None;
    for (below, right) in [(true, true), (true, false), (false, true), (false, false)] {
        let x = if right {
            px + POINTER_GAP
        } else {
            px - POINTER_GAP - column_w
        };
        let y = if below {
            py + POINTER_GAP
        } else {
            py - POINTER_GAP - column_h
        };
        let candidate = IRect::new(x, y, column_w, column_h);
        if candidate.inside(&bounds) {
            column = Some((candidate, below, right));
            break;
        }
    }
    let (column, below, right) = column.unwrap_or_else(|| {
        let x = (px + POINTER_GAP).clamp(0, (screen.0 - column_w).max(0));
        let y = (py + POINTER_GAP).clamp(0, (screen.1 - column_h).max(0));
        (IRect::new(x, y, column_w, column_h), true, true)
    });

    // Items from the top of the column down: loupe then label below the pointer, label then loupe above it.
    let mut order = sizes;
    if !below {
        order.reverse();
    }
    let mut placement = Placement::default();
    let mut y = column.y;
    for (is_loupe, (w, h)) in order {
        let x = if right { column.x } else { column.right() - w };
        let rect = IRect::new(x, y, w, h);
        if is_loupe {
            placement.loupe = Some(rect);
        } else {
            placement.label = Some(rect);
        }
        y += h + STACK_GAP;
    }
    placement
}

/// The smallest length of at least `len` logical pixels that is a whole number of real pixels at `scale`, so a
/// buffer drawn in real pixels fills the surface exactly. A scale with no such length within a few pixels
/// (an odd fraction) falls back to `len` itself.
pub fn snap_logical(len: i32, scale: f64) -> i32 {
    for extra in 0..=8 {
        let l = len + extra;
        let real = f64::from(l) * scale;
        if (real - real.round()).abs() < 1e-6 {
            return l;
        }
    }
    len
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: fn(i32, i32, i32, i32) -> IRect = IRect::new;

    #[test]
    fn lit_rect_rounds_each_edge_to_the_nearest_pixel() {
        let rect = Rect::new(10.4, 20.6, 100.2, 50.0);
        // edges: 10.4 -> 10, 110.6 -> 111, 20.6 -> 21, 70.6 -> 71
        assert_eq!(lit_rect(&rect, (500, 500)), Some(R(10, 21, 101, 50)));
    }

    #[test]
    fn lit_rect_is_at_least_one_pixel_and_clipped() {
        assert_eq!(
            lit_rect(&Rect::new(5.0, 5.0, 0.0, 0.0), (100, 100)),
            Some(R(5, 5, 1, 1))
        );
        assert_eq!(
            lit_rect(&Rect::new(90.0, 90.0, 30.0, 30.0), (100, 100)),
            Some(R(90, 90, 10, 10))
        );
        assert_eq!(lit_rect(&Rect::new(200.0, 0.0, 5.0, 5.0), (100, 100)), None);
    }

    #[test]
    fn no_lit_rect_dims_the_whole_screen_and_draws_no_border() {
        let f = frame((100, 60), None);
        assert_eq!(f.dim, [Some(R(0, 0, 100, 60)), None, None, None]);
        assert_eq!(f.accent, [None; 4]);
        assert_eq!(f.outline, [None; 4]);
    }

    #[test]
    fn dim_areas_surround_the_lit_rect_without_overlap() {
        let f = frame((100, 60), Some(R(20, 10, 30, 20)));
        assert_eq!(
            f.dim,
            [
                Some(R(0, 0, 100, 10)),
                Some(R(0, 30, 100, 30)),
                Some(R(0, 10, 20, 20)),
                Some(R(50, 10, 50, 20)),
            ]
        );
    }

    #[test]
    fn lit_rect_touching_an_edge_leaves_no_dim_strip_there() {
        let f = frame((100, 60), Some(R(0, 0, 100, 20)));
        assert_eq!(f.dim, [None, Some(R(0, 20, 100, 40)), None, None]);
    }

    #[test]
    fn accent_and_outline_rings_sit_outside_the_lit_rect() {
        let f = frame((100, 60), Some(R(20, 10, 30, 20)));
        // accent: 2 px, outer box (18, 8)-(52, 32)
        assert_eq!(
            f.accent,
            [
                Some(R(18, 8, 34, 2)),
                Some(R(18, 30, 34, 2)),
                Some(R(18, 10, 2, 20)),
                Some(R(50, 10, 2, 20)),
            ]
        );
        // outline: 1 px around the accent box
        assert_eq!(
            f.outline,
            [
                Some(R(17, 7, 36, 1)),
                Some(R(17, 32, 36, 1)),
                Some(R(17, 8, 1, 24)),
                Some(R(52, 8, 1, 24)),
            ]
        );
    }

    #[test]
    fn border_parts_off_the_screen_are_dropped_and_the_rest_clipped() {
        let f = frame((100, 60), Some(R(0, 0, 100, 60)));
        assert_eq!(f.dim, [None; 4]);
        assert_eq!(f.accent, [None; 4]);
        let f = frame((100, 60), Some(R(1, 0, 40, 20)));
        // the accent ring's top row is above the screen; its left column is 1 px wide on screen
        assert_eq!(f.accent[0], None);
        assert_eq!(f.accent[2], Some(R(0, 0, 1, 20)));
        assert_eq!(f.accent[1], Some(R(0, 20, 43, 2)));
    }

    const SCREEN: (i32, i32) = (1000, 600);
    const LOUPE: (i32, i32) = (120, 120);
    const LABEL: (i32, i32) = (90, 24);

    #[test]
    fn column_goes_below_and_right_of_the_pointer_by_default() {
        let p = place(Point::new(300.0, 200.0), SCREEN, Some(LOUPE), Some(LABEL));
        assert_eq!(p.loupe, Some(R(318, 218, 120, 120)));
        assert_eq!(p.label, Some(R(318, 342, 90, 24)));
    }

    #[test]
    fn column_flips_left_near_the_right_edge() {
        let p = place(Point::new(950.0, 200.0), SCREEN, Some(LOUPE), Some(LABEL));
        // column x = 950 - 18 - 120 = 812; the label is right-aligned with the loupe
        assert_eq!(p.loupe, Some(R(812, 218, 120, 120)));
        assert_eq!(p.label, Some(R(842, 342, 90, 24)));
    }

    #[test]
    fn column_goes_above_near_the_bottom_with_the_loupe_nearer_the_pointer() {
        let p = place(Point::new(300.0, 560.0), SCREEN, Some(LOUPE), Some(LABEL));
        // column height 120 + 4 + 24 = 148; y = 560 - 18 - 148 = 394; label first, loupe below it
        assert_eq!(p.label, Some(R(318, 394, 90, 24)));
        assert_eq!(p.loupe, Some(R(318, 422, 120, 120)));
    }

    #[test]
    fn bottom_right_corner_puts_the_column_above_and_left() {
        let p = place(Point::new(990.0, 595.0), SCREEN, Some(LOUPE), Some(LABEL));
        // x = 990 - 18 - 120 = 852, y = 595 - 18 - 148 = 429
        assert_eq!(p.label, Some(R(852 + 30, 429, 90, 24)));
        assert_eq!(p.loupe, Some(R(852, 457, 120, 120)));
        let b = IRect::new(0, 0, 1000, 600);
        assert!(p.loupe.unwrap().inside(&b) && p.label.unwrap().inside(&b));
    }

    #[test]
    fn top_left_corner_keeps_the_default_side() {
        let p = place(Point::new(0.0, 0.0), SCREEN, Some(LOUPE), Some(LABEL));
        assert_eq!(p.loupe, Some(R(18, 18, 120, 120)));
    }

    #[test]
    fn label_alone_sits_below_right_and_flips_like_the_column() {
        let p = place(Point::new(100.0, 100.0), SCREEN, None, Some(LABEL));
        assert_eq!((p.loupe, p.label), (None, Some(R(118, 118, 90, 24))));
        let p = place(Point::new(990.0, 100.0), SCREEN, None, Some(LABEL));
        assert_eq!(p.label, Some(R(990 - 18 - 90, 118, 90, 24)));
    }

    #[test]
    fn a_screen_too_small_for_the_column_pushes_it_inside() {
        let p = place(Point::new(50.0, 50.0), (100, 100), Some(LOUPE), Some(LABEL));
        // column 120 x 148 does not fit anywhere: x clamps to 0, y clamps to 0
        assert_eq!(p.loupe, Some(R(0, 0, 120, 120)));
        assert_eq!(p.label, Some(R(0, 124, 90, 24)));
    }

    #[test]
    fn nothing_to_place_gives_nothing() {
        assert_eq!(
            place(Point::new(5.0, 5.0), SCREEN, None, None),
            Placement::default()
        );
    }

    #[test]
    fn the_column_never_covers_the_pointer() {
        for (x, y) in [
            (0.0, 0.0),
            (999.0, 0.0),
            (0.0, 599.0),
            (999.0, 599.0),
            (500.0, 300.0),
        ] {
            let p = place(Point::new(x, y), SCREEN, Some(LOUPE), Some(LABEL));
            let at = IRect::new(x as i32, y as i32, 1, 1);
            assert!(!p.loupe.unwrap().overlaps(&at), "{x},{y}");
            assert!(!p.label.unwrap().overlaps(&at), "{x},{y}");
            assert!(!p.loupe.unwrap().overlaps(&p.label.unwrap()), "{x},{y}");
        }
    }

    #[test]
    fn snap_logical_finds_whole_real_pixels() {
        assert_eq!(snap_logical(101, 1.0), 101);
        assert_eq!(snap_logical(101, 1.25), 104); // 104 * 1.25 = 130
        assert_eq!(snap_logical(101, 1.5), 102); // 153
        assert_eq!(snap_logical(101, 2.0), 101);
        // 121/120 has no whole result within 8 pixels: the length stays
        assert_eq!(snap_logical(101, 121.0 / 120.0), 101);
    }
}
