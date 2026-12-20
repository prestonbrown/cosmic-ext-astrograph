//! The one renderer: it draws the marks for the window and for the saved file.
//!
//! Marks are drawn on a transparent layer, never onto the picture. [`composite`] then lays the layer over the
//! picture's own bytes and touches only pixels the layer covers, so the rest of a saved picture is exactly what
//! was opened. A redaction writes opaque pixels without blending, so nothing from the picture beneath reaches the
//! result.

use resvg::tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

use super::io::Picture;
use super::marks::{Doc, LINE_HEIGHT_FACTOR, Mark, Measure, Pt, Rect, RedactStyle, Shape};
use crate::overlay::canvas::Canvas;
use crate::overlay::text::Text;

impl Measure for Text {
    fn width(&self, line: &str, size: f32) -> f32 {
        self.advance(line, size)
    }
}

/// How picture pixels map onto a layer: `layer = picture * scale - offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale: f32,
    pub ox: f32,
    pub oy: f32,
}

impl View {
    /// One layer pixel per picture pixel, with the layer's top left at picture pixel (`x`, `y`).
    pub fn actual(x: i32, y: i32) -> View {
        View {
            scale: 1.0,
            ox: x as f32,
            oy: y as f32,
        }
    }

    pub fn to_layer(&self, p: Pt) -> Pt {
        Pt::new(p.x * self.scale - self.ox, p.y * self.scale - self.oy)
    }

    pub fn to_picture(&self, p: Pt) -> Pt {
        Pt::new((p.x + self.ox) / self.scale, (p.y + self.oy) / self.scale)
    }

    fn transform(&self) -> Transform {
        Transform::from_row(self.scale, 0.0, 0.0, self.scale, -self.ox, -self.oy)
    }
}

/// Side of one block of a block redaction, in picture pixels.
pub const BLOCK: i32 = 8;
const HEAD_ANGLE: f32 = 0.5;
/// The arrow head's length in line widths.
const ARROW_HEAD_FACTOR: f32 = 6.0;
const HIGHLIGHT_ALPHA: u8 = 100;

fn paint(color: [u8; 3], alpha: u8, aa: bool) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(color[0], color[1], color[2], alpha));
    p.anti_alias = aa;
    p
}

/// Draws every mark of `doc` onto a new transparent layer of `w` x `h` pixels.
pub fn render_layer(doc: &Doc, view: View, w: u32, h: u32, text: &Text) -> Pixmap {
    let mut layer = Pixmap::new(w.max(1), h.max(1)).expect("layer size");
    for mark in &doc.marks {
        draw_mark(&mut layer, doc, mark, view, text);
    }
    layer
}

fn draw_mark(layer: &mut Pixmap, doc: &Doc, mark: &Mark, view: View, text: &Text) {
    let tf = view.transform();
    let color = mark.style.color;
    let stroke = |cap, join| Stroke {
        width: mark.stroke_width(),
        line_cap: cap,
        line_join: join,
        ..Stroke::default()
    };
    let round = stroke(LineCap::Round, LineJoin::Round);
    match &mark.shape {
        Shape::Line { from, to } => {
            if let Some(path) = line_path(&[*from, *to]) {
                layer.stroke_path(&path, &paint(color, 255, true), &round, tf, None);
            }
        }
        Shape::Arrow { from, to } => draw_arrow(layer, mark, *from, *to, tf),
        Shape::Rect { a, b } => {
            let r = Rect::from_corners(*a, *b);
            if let Some(rect) = resvg::tiny_skia::Rect::from_ltrb(
                r.x0,
                r.y0,
                r.x1.max(r.x0 + 0.01),
                r.y1.max(r.y0 + 0.01),
            ) {
                let path = PathBuilder::from_rect(rect);
                layer.stroke_path(
                    &path,
                    &paint(color, 255, true),
                    &stroke(LineCap::Butt, LineJoin::Miter),
                    tf,
                    None,
                );
            }
        }
        Shape::Ellipse { a, b } => {
            let r = Rect::from_corners(*a, *b);
            if let Some(rect) = resvg::tiny_skia::Rect::from_ltrb(
                r.x0,
                r.y0,
                r.x1.max(r.x0 + 0.01),
                r.y1.max(r.y0 + 0.01),
            ) && let Some(path) = PathBuilder::from_oval(rect)
            {
                layer.stroke_path(&path, &paint(color, 255, true), &round, tf, None);
            }
        }
        Shape::Pen { pts } => {
            let smooth = super::constrain::smooth(pts);
            if let Some(path) = line_path(&smooth) {
                layer.stroke_path(&path, &paint(color, 255, true), &round, tf, None);
            } else if let [p] = pts.as_slice() {
                dot(layer, *p, mark.stroke_width() / 2.0, color, 255, tf);
            }
        }
        Shape::Highlight { pts } => {
            let smooth = super::constrain::smooth(pts);
            let s = stroke(LineCap::Butt, LineJoin::Round);
            if let Some(path) = line_path(&smooth) {
                layer.stroke_path(&path, &paint(color, HIGHLIGHT_ALPHA, true), &s, tf, None);
            }
        }
        Shape::Text { at, text: body } => {
            let size = mark.style.text_size;
            for (i, line) in body.split('\n').enumerate() {
                let top = Pt::new(at.x, at.y + i as f32 * size * LINE_HEIGHT_FACTOR);
                let (ascent, descent) = text.vertical(size * view.scale);
                let pad = (size * LINE_HEIGHT_FACTOR * view.scale - (ascent - descent)) / 2.0;
                let p = view.to_layer(top);
                paint_text(
                    layer,
                    text,
                    p.x,
                    p.y + pad.max(0.0) + ascent,
                    line,
                    size * view.scale,
                    color,
                );
            }
        }
        Shape::Step { at } => {
            dot(layer, *at, mark.step_radius(), color, 255, tf);
            if let Some(n) = doc.step_number(mark.id) {
                let label = n.to_string();
                let px = mark.style.text_size * view.scale;
                let width = text.advance(&label, px);
                let c = view.to_layer(*at);
                let ink = if luma(color) > 150.0 {
                    [0, 0, 0]
                } else {
                    [255, 255, 255]
                };
                paint_text(
                    layer,
                    text,
                    c.x - width / 2.0,
                    c.y + px * 0.35,
                    &label,
                    px,
                    ink,
                );
            }
        }
        Shape::Redact { a, b } => redact(layer, mark, Rect::from_corners(*a, *b), view),
    }
}

fn luma(c: [u8; 3]) -> f32 {
    0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2])
}

fn line_path(pts: &[Pt]) -> Option<resvg::tiny_skia::Path> {
    let (first, rest) = pts.split_first()?;
    if rest.is_empty() {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(first.x, first.y);
    for p in rest {
        pb.line_to(p.x, p.y);
    }
    pb.finish()
}

fn dot(layer: &mut Pixmap, at: Pt, r: f32, color: [u8; 3], alpha: u8, tf: Transform) {
    if let Some(path) = PathBuilder::from_circle(at.x, at.y, r.max(0.1)) {
        layer.fill_path(
            &path,
            &paint(color, alpha, true),
            FillRule::Winding,
            tf,
            None,
        );
    }
}

fn draw_arrow(layer: &mut Pixmap, mark: &Mark, from: Pt, to: Pt, tf: Transform) {
    let len = from.dist(to);
    if len < 0.5 {
        return;
    }
    let (ux, uy) = ((to.x - from.x) / len, (to.y - from.y) / len);
    let head = (mark.stroke_width() * ARROW_HEAD_FACTOR).min(len * 0.8);
    let base = Pt::new(to.x - ux * head * 0.9, to.y - uy * head * 0.9);
    let color = mark.style.color;
    let shaft = Stroke {
        width: mark.stroke_width(),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    if let Some(path) = line_path(&[from, base]) {
        layer.stroke_path(&path, &paint(color, 255, true), &shaft, tf, None);
    }
    let wing = head * HEAD_ANGLE.tan();
    let (nx, ny) = (-uy, ux);
    let mut pb = PathBuilder::new();
    pb.move_to(to.x, to.y);
    pb.line_to(to.x - ux * head + nx * wing, to.y - uy * head + ny * wing);
    pb.line_to(to.x - ux * head - nx * wing, to.y - uy * head - ny * wing);
    pb.close();
    if let Some(path) = pb.finish() {
        layer.fill_path(&path, &paint(color, 255, true), FillRule::Winding, tf, None);
    }
}

/// Draws text with its left end at `x` and baseline at `baseline`, in layer pixels.
fn paint_text(
    layer: &mut Pixmap,
    text: &Text,
    x: f32,
    baseline: f32,
    s: &str,
    px: f32,
    color: [u8; 3],
) {
    let (w, h) = (layer.width() as usize, layer.height() as usize);
    let mut canvas = Canvas::new(layer.data_mut(), w, h);
    // The canvas stores blue first; handing it red and blue swapped writes this layer's RGBA order.
    text.paint(
        &mut canvas,
        x,
        baseline,
        s,
        px,
        [color[2], color[1], color[0], 255],
    );
}

/// A gray from 48 to 207 for one block, from the mark's id and the block's place alone.
fn block_gray(id: u32, i: i32, j: i32) -> u8 {
    let mut h = id.wrapping_mul(0x9E37_79B1)
        ^ (i as u32).wrapping_mul(0x85EB_CA6B)
        ^ (j as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^= h >> 16;
    48 + (h % 160) as u8
}

/// Float noise allowed when snapping a picture pixel edge to a layer pixel edge.
const EPS: f32 = 1e-3;

/// Writes opaque pixels over every layer pixel the redaction touches. Nothing is blended, so nothing of what
/// lies beneath it survives, and a partly covered picture pixel at the edge is covered whole.
fn redact(layer: &mut Pixmap, mark: &Mark, r: Rect, view: View) {
    let (w, h) = (layer.width() as i32, layer.height() as i32);
    // The file covers whole picture pixels. A layer pixel shows covered only when every picture pixel under it is
    // covered, so what the window shows is never more than what is saved.
    let a = view.to_layer(Pt::new(r.x0.floor(), r.y0.floor()));
    let b = view.to_layer(Pt::new(r.x1.ceil(), r.y1.ceil()));
    let (x0, y0) = (
        ((a.x - EPS).ceil() as i32).max(0),
        ((a.y - EPS).ceil() as i32).max(0),
    );
    let (x1, y1) = (
        ((b.x + EPS).floor() as i32).min(w),
        ((b.y + EPS).floor() as i32).min(h),
    );
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let solid = mark.style.color;
    let origin = (r.x0.floor() as i32, r.y0.floor() as i32);
    let stride = layer.width() as usize * 4;
    let data = layer.data_mut();
    let cell = |v: i32, o: i32| (v - o).div_euclid(BLOCK);
    for y in y0..y1 {
        let py = ((y as f32 + 0.5 + view.oy) / view.scale).floor() as i32;
        let row = &mut data[y as usize * stride..(y as usize + 1) * stride];
        for x in x0..x1 {
            let rgb = match mark.style.redact {
                RedactStyle::Solid => solid,
                RedactStyle::Blocks => {
                    let px = ((x as f32 + 0.5 + view.ox) / view.scale).floor() as i32;
                    let g = block_gray(mark.id, cell(px, origin.0), cell(py, origin.1));
                    [g, g, g]
                }
            };
            row[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
}

/// Lays `layer` over `base` (straight-alpha pixels, `channels` bytes each, the same size). Pixels the layer does
/// not cover are left exactly as they were.
pub fn composite(base: &mut [u8], channels: u8, layer: &Pixmap) {
    let ch = channels as usize;
    for (dst, src) in base.chunks_exact_mut(ch).zip(layer.data().chunks_exact(4)) {
        let a = u32::from(src[3]);
        if a == 0 {
            continue;
        }
        let under_a = if ch == 4 { u32::from(dst[3]) } else { 255 };
        // Premultiplied result: layer color + what shows through of the base.
        let keep = under_a * (255 - a);
        let out_a255 = a * 255 + keep; // alpha scaled by 255
        for c in 0..3 {
            let top = u32::from(src[c]) * 255;
            let below = u32::from(dst[c]) * keep / 255;
            let premul = top + below; // scaled by 255
            dst[c] = ((premul * 255 + out_a255 / 2) / out_a255).min(255) as u8;
        }
        if ch == 4 {
            dst[3] = ((out_a255 + 127) / 255).min(255) as u8;
        }
    }
}

/// The part of the picture the crop keeps, in whole pixels: x, y, width, height. The crop is rounded to the
/// nearest pixel and limited to the picture; no crop, or one with nothing inside, keeps it all.
pub fn crop_pixels(doc: &Doc, w: u32, h: u32) -> (u32, u32, u32, u32) {
    let kept = doc.crop.and_then(|c| {
        let r = Rect {
            x0: c.x0.round(),
            y0: c.y0.round(),
            x1: c.x1.round(),
            y1: c.y1.round(),
        };
        r.clamp_to(w as f32, h as f32)
    });
    match kept {
        Some(r) => (
            r.x0 as u32,
            r.y0 as u32,
            (r.x1 - r.x0) as u32,
            (r.y1 - r.y0) as u32,
        ),
        None => (0, 0, w, h),
    }
}

/// The picture with every mark drawn into it and the crop applied: the pixels that are saved and copied.
pub fn export(pic: &Picture, doc: &Doc, text: &Text) -> Picture {
    let (cx, cy, cw, ch) = crop_pixels(doc, pic.width, pic.height);
    let c = pic.channels as usize;
    let mut data = Vec::with_capacity(cw as usize * ch as usize * c);
    for row in cy..cy + ch {
        let start = (row as usize * pic.width as usize + cx as usize) * c;
        data.extend_from_slice(&pic.data[start..start + cw as usize * c]);
    }
    if !doc.marks.is_empty() {
        let layer = render_layer(doc, View::actual(cx as i32, cy as i32), cw, ch, text);
        composite(&mut data, pic.channels, &layer);
    }
    Picture {
        width: cw,
        height: ch,
        channels: pic.channels,
        data,
        format: pic.format,
        color_chunks: pic.color_chunks.clone(),
    }
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
