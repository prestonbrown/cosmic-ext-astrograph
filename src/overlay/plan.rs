//! What one screen shows for a given selection state: the lit rectangle and its border, the magnifier and the
//! size label. Pure, so the choices are tested without a compositor.

use super::layout::{self, Frame, IRect};
use super::loupe::LOGICAL_SIDE;
use crate::geometry::Rect;
use crate::select::{Mode, View};

/// Everything to draw on one screen besides its picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub frame: Frame,
    /// Where the magnifier goes and the real pixel at its middle.
    pub loupe: Option<(IRect, (i64, i64))>,
    /// Where the size label goes and its text.
    pub label: Option<(IRect, String)>,
}

/// The size label's text: width and height in real pixels, with a multiplication sign.
pub fn label_text(w: u32, h: u32) -> String {
    format!("{w} \u{d7} {h}")
}

/// What is wanted beside the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Show {
    /// Whether the magnifier is wanted at all; without it the size label takes its place beside the pointer.
    pub magnifier: bool,
    /// False while the pointer is over another surface (a toolbar, say).
    pub pointer_inside: bool,
}

/// The plan for screen `screen`. `logical` is the screen's size in logical pixels, `pixels` the size of its
/// picture in real pixels.
/// `label_size` gives the logical size of a label with that text.
pub fn plan(
    view: &View,
    screen: usize,
    logical: (i32, i32),
    scale: f64,
    pixels: (u32, u32),
    show: Show,
    label_size: impl Fn(&str) -> (i32, i32),
) -> Plan {
    let shown: Option<Rect> = match (&view.region, &view.window) {
        (Some((s, r)), _) if *s == screen => Some(*r),
        (None, Some(w)) if w.screen == screen => Some(w.rect),
        _ => None,
    };
    let lit = shown.and_then(|r| layout::lit_rect(&r, logical));
    let frame = layout::frame(logical, lit);

    let here = view.pointer_screen == screen && show.pointer_inside;
    let loupe_center =
        (show.magnifier && here && view.mode == Mode::Region && pixels.0 > 0 && pixels.1 > 0).then(
            || {
                let cell =
                    |v: f64, size: u32| ((v * scale).floor() as i64).clamp(0, i64::from(size) - 1);
                (
                    cell(view.pointer.x, pixels.0),
                    cell(view.pointer.y, pixels.1),
                )
            },
        );
    let text = (here && shown.is_some())
        .then(|| view.size_px.map(|(w, h)| label_text(w, h)))
        .flatten();
    let label_logical = text.as_deref().map(&label_size);
    let placed = layout::place(
        view.pointer,
        logical,
        loupe_center.map(|_| (LOGICAL_SIDE, LOGICAL_SIDE)),
        label_logical,
    );
    Plan {
        frame,
        loupe: placed.loupe.zip(loupe_center),
        label: placed.label.zip(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Point;
    use crate::select::Window;

    fn view(
        mode: Mode,
        pointer: Point,
        region: Option<(usize, Rect)>,
        size: Option<(u32, u32)>,
    ) -> View {
        View {
            mode,
            pointer_screen: 0,
            pointer,
            region,
            window: None,
            size_px: size,
            dragging: region.is_some(),
        }
    }

    const FIXED: fn(&str) -> (i32, i32) = |_| (90, 24);

    #[test]
    fn idle_region_mode_dims_everything_and_shows_only_the_magnifier() {
        let v = view(Mode::Region, Point::new(300.0, 200.0), None, None);
        let p = plan(
            &v,
            0,
            (1000, 600),
            1.0,
            (1000, 600),
            Show {
                magnifier: true,
                pointer_inside: true,
            },
            FIXED,
        );
        assert_eq!(p.frame.dim[0], Some(IRect::new(0, 0, 1000, 600)));
        assert_eq!(p.loupe, Some((IRect::new(318, 218, 120, 120), (300, 200))));
        assert_eq!(p.label, None);
    }

    fn dragging_view() -> View {
        view(
            Mode::Region,
            Point::new(300.0, 200.0),
            Some((0, Rect::new(100.0, 100.0, 200.0, 100.0))),
            Some((200, 100)),
        )
    }

    #[test]
    fn without_the_magnifier_the_label_sits_where_the_magnifier_would() {
        let p = plan(
            &dragging_view(),
            0,
            (1000, 600),
            1.0,
            (1000, 600),
            Show {
                magnifier: false,
                pointer_inside: true,
            },
            FIXED,
        );
        assert_eq!(p.loupe, None);
        assert_eq!(p.label.map(|l| l.0), Some(IRect::new(318, 218, 90, 24)));
    }

    #[test]
    fn with_the_magnifier_the_label_goes_under_it() {
        let p = plan(
            &dragging_view(),
            0,
            (1000, 600),
            1.0,
            (1000, 600),
            Show {
                magnifier: true,
                pointer_inside: true,
            },
            FIXED,
        );
        assert_eq!(p.loupe.map(|l| l.0), Some(IRect::new(318, 218, 120, 120)));
        assert_eq!(p.label.map(|l| l.0), Some(IRect::new(318, 342, 90, 24)));
    }

    #[test]
    fn idle_without_the_magnifier_shows_nothing_beside_the_pointer() {
        let v = view(Mode::Region, Point::new(300.0, 200.0), None, None);
        let p = plan(
            &v,
            0,
            (1000, 600),
            1.0,
            (1000, 600),
            Show {
                magnifier: false,
                pointer_inside: true,
            },
            FIXED,
        );
        assert_eq!((p.loupe, p.label), (None, None));
    }

    #[test]
    fn dragging_shows_label_in_real_pixels_and_the_border() {
        let region = Rect::new(100.0, 100.0, 200.0, 100.0);
        let v = view(
            Mode::Region,
            Point::new(300.0, 200.0),
            Some((0, region)),
            Some((250, 125)),
        );
        let p = plan(
            &v,
            0,
            (1000, 600),
            1.25,
            (1250, 750),
            Show {
                magnifier: true,
                pointer_inside: true,
            },
            FIXED,
        );
        assert_eq!(
            p.label.as_ref().map(|l| l.1.as_str()),
            Some("250 \u{d7} 125")
        );
        assert_eq!(p.frame.accent[0], Some(IRect::new(98, 98, 204, 2)));
        // magnifier center: pointer 300, 200 at 1.25 is real pixel 375, 250
        assert_eq!(p.loupe.map(|l| l.1), Some((375, 250)));
    }

    #[test]
    fn magnifier_center_is_clamped_to_the_picture() {
        let v = view(Mode::Region, Point::new(999.9, 599.9), None, None);
        let p = plan(
            &v,
            0,
            (1000, 600),
            2.0,
            (2000, 1200),
            Show {
                magnifier: true,
                pointer_inside: true,
            },
            FIXED,
        );
        assert_eq!(p.loupe.map(|l| l.1), Some((1999, 1199)));
        let v = view(Mode::Region, Point::new(-3.0, 0.0), None, None);
        let p = plan(
            &v,
            0,
            (1000, 600),
            1.0,
            (1000, 600),
            Show {
                magnifier: true,
                pointer_inside: true,
            },
            FIXED,
        );
        assert_eq!(p.loupe.map(|l| l.1), Some((0, 0)));
    }

    #[test]
    fn window_mode_has_no_magnifier_and_highlights_the_window_clipped_to_the_screen() {
        let mut v = view(
            Mode::Window,
            Point::new(500.0, 300.0),
            None,
            Some((900, 700)),
        );
        v.window = Some(Window {
            id: 1,
            screen: 0,
            rect: Rect::new(-20.0, 50.0, 400.0, 300.0),
        });
        let p = plan(
            &v,
            0,
            (1000, 600),
            1.0,
            (1000, 600),
            Show {
                magnifier: true,
                pointer_inside: true,
            },
            FIXED,
        );
        assert_eq!(p.loupe, None);
        // clipped at the left edge: lit (0, 50, 380, 300), so the left dim strip is empty
        assert_eq!(p.frame.dim[2], None);
        assert_eq!(p.frame.dim[3], Some(IRect::new(380, 50, 620, 300)));
        assert_eq!(p.label.map(|l| l.1), Some("900 \u{d7} 700".to_string()));
    }

    #[test]
    fn a_screen_without_the_pointer_shows_the_region_but_no_label_or_magnifier() {
        let region = Rect::new(10.0, 10.0, 100.0, 100.0);
        let mut v = view(
            Mode::Region,
            Point::new(500.0, 300.0),
            Some((1, region)),
            Some((100, 100)),
        );
        v.pointer_screen = 1;
        let p = plan(
            &v,
            0,
            (1000, 600),
            1.0,
            (1000, 600),
            Show {
                magnifier: true,
                pointer_inside: true,
            },
            FIXED,
        );
        assert_eq!(p.frame.dim[0], Some(IRect::new(0, 0, 1000, 600)));
        assert_eq!((p.loupe, p.label), (None, None));
        let p = plan(
            &v,
            1,
            (1000, 600),
            1.0,
            (1000, 600),
            Show {
                magnifier: true,
                pointer_inside: true,
            },
            FIXED,
        );
        assert!(p.loupe.is_some() && p.label.is_some());
    }

    #[test]
    fn pointer_over_another_surface_hides_label_and_magnifier_but_keeps_the_region() {
        let region = Rect::new(10.0, 10.0, 100.0, 100.0);
        let v = view(
            Mode::Region,
            Point::new(500.0, 300.0),
            Some((0, region)),
            Some((100, 100)),
        );
        let p = plan(
            &v,
            0,
            (1000, 600),
            1.0,
            (1000, 600),
            Show {
                magnifier: true,
                pointer_inside: false,
            },
            FIXED,
        );
        assert_eq!((p.loupe, p.label), (None, None));
        assert_eq!(p.frame.dim[2], Some(IRect::new(0, 10, 10, 100)));
    }

    #[test]
    fn label_text_uses_a_multiplication_sign() {
        assert_eq!(label_text(1280, 720), "1280 \u{d7} 720");
    }
}
