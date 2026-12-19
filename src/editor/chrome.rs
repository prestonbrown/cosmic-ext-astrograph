//! What the window adds on top of the marks and never saves: the selection's outline and handles, and the
//! dimming outside the crop.

use resvg::tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use super::hit::handles;
use super::marks::{Mark, Measure, Rect};
use super::render::View;

const ACCENT: [u8; 3] = [0x4d, 0x9d, 0xff];
const HANDLE: f32 = 4.5;

fn paint(rgb: [u8; 3], alpha: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(rgb[0], rgb[1], rgb[2], alpha));
    p.anti_alias = true;
    p
}

fn ltrb(l: f32, t: f32, r: f32, b: f32) -> Option<resvg::tiny_skia::Rect> {
    resvg::tiny_skia::Rect::from_ltrb(l, t, r.max(l + 0.01), b.max(t + 0.01))
}

/// Outlines `mark` and draws its handles.
pub fn selection(layer: &mut Pixmap, mark: &Mark, view: View, m: &dyn Measure) {
    let b = mark.bounds(m);
    let pad = mark.stroke_width() / 2.0 + 3.0 / view.scale;
    let g = b.grow(pad);
    let (a, c) = (
        view.to_layer(super::marks::Pt::new(g.x0, g.y0)),
        view.to_layer(super::marks::Pt::new(g.x1, g.y1)),
    );
    if let Some(r) = ltrb(a.x, a.y, c.x, c.y) {
        let stroke = Stroke {
            width: 1.5,
            ..Stroke::default()
        };
        layer.stroke_path(
            &PathBuilder::from_rect(r),
            &paint(ACCENT, 255),
            &stroke,
            Transform::identity(),
            None,
        );
    }
    for (_, at) in handles(mark, m) {
        let p = view.to_layer(at);
        if let Some(r) = ltrb(p.x - HANDLE, p.y - HANDLE, p.x + HANDLE, p.y + HANDLE) {
            let path = PathBuilder::from_rect(r);
            layer.fill_path(
                &path,
                &paint([255, 255, 255], 255),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            let stroke = Stroke {
                width: 1.5,
                ..Stroke::default()
            };
            layer.stroke_path(
                &path,
                &paint(ACCENT, 255),
                &stroke,
                Transform::identity(),
                None,
            );
        }
    }
}

/// Dims the picture outside `keep` and outlines `keep`. `pic` is the picture's size.
pub fn crop(layer: &mut Pixmap, keep: Rect, pic: (u32, u32), view: View) {
    let whole = Rect {
        x0: 0.0,
        y0: 0.0,
        x1: pic.0 as f32,
        y1: pic.1 as f32,
    };
    let keep = Rect {
        x0: keep.x0.round(),
        y0: keep.y0.round(),
        x1: keep.x1.round(),
        y1: keep.y1.round(),
    };
    let dim = paint([0, 0, 0], 140);
    let bands = [
        (whole.x0, whole.y0, whole.x1, keep.y0),
        (whole.x0, keep.y1, whole.x1, whole.y1),
        (whole.x0, keep.y0, keep.x0, keep.y1),
        (keep.x1, keep.y0, whole.x1, keep.y1),
    ];
    for (l, t, r, b) in bands {
        if r - l <= 0.0 || b - t <= 0.0 {
            continue;
        }
        let (p, q) = (
            view.to_layer(super::marks::Pt::new(l, t)),
            view.to_layer(super::marks::Pt::new(r, b)),
        );
        if let Some(rect) = ltrb(p.x, p.y, q.x, q.y) {
            layer.fill_rect(rect, &dim, Transform::identity(), None);
        }
    }
    let (p, q) = (
        view.to_layer(super::marks::Pt::new(keep.x0, keep.y0)),
        view.to_layer(super::marks::Pt::new(keep.x1, keep.y1)),
    );
    if let Some(rect) = ltrb(p.x, p.y, q.x, q.y) {
        let stroke = Stroke {
            width: 1.5,
            ..Stroke::default()
        };
        layer.stroke_path(
            &PathBuilder::from_rect(rect),
            &paint([255, 255, 255], 255),
            &stroke,
            Transform::identity(),
            None,
        );
    }
}

/// A caret after the last character of the text being edited: a thin bar at the end of the last line.
pub fn caret(layer: &mut Pixmap, mark: &Mark, view: View, m: &dyn Measure) {
    use super::marks::{LINE_HEIGHT_FACTOR, Shape};
    let Shape::Text { at, text } = &mark.shape else {
        return;
    };
    let size = mark.style.text_size;
    let lines: Vec<&str> = text.split('\n').collect();
    let last = lines.last().copied().unwrap_or("");
    let x = at.x + m.width(last, size) + 1.0;
    let y0 = at.y + (lines.len() - 1) as f32 * size * LINE_HEIGHT_FACTOR;
    let (p, q) = (
        view.to_layer(super::marks::Pt::new(x, y0 + size * 0.1)),
        view.to_layer(super::marks::Pt::new(
            x + 1.5 / view.scale,
            y0 + size * 1.15,
        )),
    );
    if let Some(rect) = ltrb(p.x, p.y, q.x.max(p.x + 1.5), q.y) {
        layer.fill_rect(rect, &paint(ACCENT, 255), Transform::identity(), None);
    }
}
