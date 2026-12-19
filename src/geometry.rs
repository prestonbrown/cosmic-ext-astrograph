//! Positions and sizes shared by selection, capture and saving.

/// A point in a screen's logical coordinates, as Wayland pointer events give it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// A rectangle in a screen's logical coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A rectangle in a picture's real pixels. Produced by [`Rect::to_pixels`], which never makes one empty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Pixel edges that differ from a whole number by less than this are taken as whole, so `0.3 * 10` is 3.
const EDGE_EPSILON: f64 = 1e-6;

fn snap(v: f64) -> f64 {
    (v / EDGE_EPSILON).round() * EDGE_EPSILON
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// The rectangle with two opposite corners, whichever way round they come.
    pub fn from_points(a: Point, b: Point) -> Self {
        Self {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            w: (a.x - b.x).abs(),
            h: (a.y - b.y).abs(),
        }
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    /// The smallest rectangle holding both.
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect {
            x,
            y,
            w: self.right().max(other.right()) - x,
            h: self.bottom().max(other.bottom()) - y,
        }
    }

    /// Left and top edges belong to the rectangle, right and bottom do not, so neighbors never both hit.
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    /// The part inside `bounds`, empty (zero size at the nearest corner) when they do not overlap.
    pub fn intersect(&self, bounds: &Rect) -> Rect {
        let x0 = self.x.max(bounds.x);
        let y0 = self.y.max(bounds.y);
        let x1 = self.right().min(bounds.right()).max(x0);
        let y1 = self.bottom().min(bounds.bottom()).max(y0);
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    /// Moved by (`dx`, `dy`), but only as far as keeps it inside `bounds`. Its size never changes. A rectangle
    /// wider or taller than `bounds` does not move along that axis.
    pub fn translated_within(&self, bounds: &Rect, dx: f64, dy: f64) -> Rect {
        let clamp_axis = |pos: f64, len: f64, lo: f64, hi: f64, d: f64| {
            let (min, max) = (lo, hi - len);
            if max < min {
                return pos;
            }
            (pos + d).clamp(min, max)
        };
        Rect {
            x: clamp_axis(self.x, self.w, bounds.x, bounds.right(), dx),
            y: clamp_axis(self.y, self.h, bounds.y, bounds.bottom(), dy),
            w: self.w,
            h: self.h,
        }
    }

    /// The pixels of a `picture_w` x `picture_h` picture that this rectangle touches, at `scale` pixels per
    /// logical unit. Left and top round down, right and bottom round up, then everything is clamped to the
    /// picture. The result is at least 1 x 1 inside the picture. A picture with no pixels gives an all-zero
    /// rectangle.
    pub fn to_pixels(&self, scale: f64, picture_w: u32, picture_h: u32) -> PixelRect {
        if picture_w == 0 || picture_h == 0 {
            return PixelRect::default();
        }
        let (x, w) = axis_to_pixels(self.x, self.w, scale, picture_w);
        let (y, h) = axis_to_pixels(self.y, self.h, scale, picture_h);
        PixelRect { x, y, w, h }
    }
}

fn axis_to_pixels(pos: f64, len: f64, scale: f64, picture: u32) -> (u32, u32) {
    let edge = |v: f64| {
        let v = snap(v * scale);
        if v.is_nan() { 0.0 } else { v }
    };
    let max = f64::from(picture);
    let start = edge(pos).floor().clamp(0.0, max - 1.0);
    let end = edge(pos + len).ceil().clamp(start + 1.0, max);
    (start as u32, (end - start) as u32)
}

impl PixelRect {
    pub fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    /// True when the rectangle is non-empty and inside a `picture_w` x `picture_h` picture.
    pub fn fits_in(&self, picture_w: u32, picture_h: u32) -> bool {
        self.w > 0
            && self.h > 0
            && u64::from(self.x) + u64::from(self.w) <= u64::from(picture_w)
            && u64::from(self.y) + u64::from(self.h) <= u64::from(picture_h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(r: Rect, scale: f64, pw: u32, ph: u32) -> (u32, u32, u32, u32) {
        let p = r.to_pixels(scale, pw, ph);
        (p.x, p.y, p.w, p.h)
    }

    #[test]
    fn plan_table_rows() {
        let r = Rect::new;
        assert_eq!(
            px(r(10., 20., 300., 200.), 1.0, 3440, 1440),
            (10, 20, 300, 200)
        );
        assert_eq!(
            px(r(100., 40., 80., 8.), 1.25, 5120, 2160),
            (125, 50, 100, 10)
        );
        assert_eq!(px(r(1., 1., 1., 1.), 1.25, 5120, 2160), (1, 1, 2, 2));
        assert_eq!(px(r(10., 10., 10., 10.), 1.5, 3440, 1440), (15, 15, 15, 15));
        assert_eq!(px(r(0.5, 0.5, 1., 1.), 2.0, 3440, 1440), (1, 1, 2, 2));
        assert_eq!(
            px(r(3430., 1430., 50., 50.), 1.0, 3440, 1440),
            (3430, 1430, 10, 10)
        );
        assert_eq!(px(r(5., 5., 0., 0.), 1.0, 3440, 1440), (5, 5, 1, 1));
    }

    #[test]
    fn the_right_and_bottom_edges_round_up_even_when_the_nearest_pixel_is_below() {
        let r = Rect::new;
        // Right edge 301 x 1.25 = 376.25, up to 377 (nearest would give 376): 377 - 125 = 252 wide.
        // Bottom edge 253 x 1.25 = 316.25, up to 317 (nearest would give 316): 317 - 125 = 192 high.
        assert_eq!(
            px(r(100., 100., 201., 153.), 1.25, 5120, 2160),
            (125, 125, 252, 192)
        );
    }

    #[test]
    fn the_left_and_top_edges_round_down_even_when_the_nearest_pixel_is_above() {
        let r = Rect::new;
        // 101 x 1.25 = 126.25 down to 126; 103 x 1.25 = 128.75 down to 128 (nearest would give 129).
        assert_eq!(
            px(r(101., 103., 10., 10.), 1.25, 5120, 2160),
            (126, 128, 13, 14)
        );
    }

    #[test]
    fn fully_outside_rects_stay_one_pixel_inside() {
        let r = Rect::new;
        assert_eq!(px(r(-50., -50., 10., 10.), 1.0, 100, 80), (0, 0, 1, 1));
        assert_eq!(px(r(500., 500., 10., 10.), 1.0, 100, 80), (99, 79, 1, 1));
    }

    #[test]
    fn negative_origin_is_cut_at_the_edge() {
        assert_eq!(
            px(Rect::new(-10., -5., 30., 20.), 1.0, 100, 80),
            (0, 0, 20, 15)
        );
    }

    #[test]
    fn decimal_fractions_do_not_round_up_a_pixel() {
        // 0.1 + 0.2 is 0.30000000000000004, which times 10 is just over 3
        assert_eq!(
            px(Rect::new(0.1, 0.1, 0.2, 0.2), 10.0, 100, 100),
            (1, 1, 2, 2)
        );
    }

    #[test]
    fn left_and_top_round_down_not_to_nearest() {
        assert_eq!(px(Rect::new(0.6, 0.6, 1.0, 1.0), 1.0, 10, 10), (0, 0, 2, 2));
    }

    #[test]
    fn nan_and_infinite_values_stay_inside() {
        let p = Rect::new(f64::NAN, 0.0, f64::INFINITY, 1.0).to_pixels(1.0, 10, 10);
        assert!(p.fits_in(10, 10));
    }

    #[test]
    fn empty_picture_gives_zero_rect() {
        assert_eq!(
            Rect::new(1., 1., 1., 1.).to_pixels(1.0, 0, 10),
            PixelRect::default()
        );
    }

    #[test]
    fn from_points_orders_corners() {
        let a = Point::new(10., 40.);
        let b = Point::new(4., 5.);
        assert_eq!(Rect::from_points(a, b), Rect::new(4., 5., 6., 35.));
        assert_eq!(Rect::from_points(b, a), Rect::new(4., 5., 6., 35.));
    }

    #[test]
    fn union_covers_both() {
        let u = Rect::new(0., 0., 10., 10.).union(&Rect::new(20., 5., 5., 30.));
        assert_eq!(u, Rect::new(0., 0., 25., 35.));
    }

    #[test]
    fn contains_is_half_open() {
        let r = Rect::new(10., 10., 5., 5.);
        assert!(r.contains(Point::new(10., 10.)));
        assert!(r.contains(Point::new(14.9, 14.9)));
        assert!(!r.contains(Point::new(15., 12.)));
        assert!(!r.contains(Point::new(12., 15.)));
        assert!(!r.contains(Point::new(9.9, 12.)));
        assert!(!r.contains(Point::new(12., 9.9)));
    }

    #[test]
    fn intersect_clips_and_reports_no_overlap_as_empty() {
        let b = Rect::new(0., 0., 100., 50.);
        assert_eq!(
            Rect::new(90., 40., 30., 30.).intersect(&b),
            Rect::new(90., 40., 10., 10.)
        );
        assert!(Rect::new(200., 0., 5., 5.).intersect(&b).is_empty());
    }

    #[test]
    fn translation_stops_at_bounds_and_keeps_size() {
        let b = Rect::new(0., 0., 100., 50.);
        let r = Rect::new(80., 10., 15., 20.);
        assert_eq!(
            r.translated_within(&b, 3., -4.),
            Rect::new(83., 6., 15., 20.)
        );
        assert_eq!(
            r.translated_within(&b, 30., -40.),
            Rect::new(85., 0., 15., 20.)
        );
        assert_eq!(
            r.translated_within(&b, -300., 300.),
            Rect::new(0., 30., 15., 20.)
        );
    }

    #[test]
    fn translation_of_oversize_rect_does_not_move() {
        let b = Rect::new(0., 0., 10., 10.);
        let r = Rect::new(0., 0., 20., 5.);
        assert_eq!(r.translated_within(&b, 3., 2.), Rect::new(0., 2., 20., 5.));
    }

    #[test]
    fn fits_in_rejects_empty_and_overflow() {
        assert!(PixelRect::new(0, 0, 10, 10).fits_in(10, 10));
        assert!(!PixelRect::new(1, 0, 10, 10).fits_in(10, 10));
        assert!(!PixelRect::new(0, 0, 0, 5).fits_in(10, 10));
        assert!(!PixelRect::new(u32::MAX, 0, 5, 5).fits_in(10, 10));
    }
}
