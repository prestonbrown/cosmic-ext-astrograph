//! A pixel buffer to draw the toolbar on: premultiplied BGRA (wl_shm `Argb8888` on little-endian machines), with
//! anti-aliased rounded rectangles, outlines and pictures drawn over what is there. Coordinates are real pixels.

/// Straight (not premultiplied) red, green, blue, alpha.
pub type Rgba = [u8; 4];

/// A rectangle in real pixels. Callers snap it to whole pixels where an edge must be sharp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl FRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> FRect {
        FRect { x, y, w, h }
    }

    /// Shrinks every side by `d` (grows when negative).
    pub fn inset(self, d: f32) -> FRect {
        FRect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
}

pub struct Canvas<'a> {
    data: &'a mut [u8],
    pub w: usize,
    pub h: usize,
}

/// How much of the pixel centered at (`px`, `py`) a rounded rectangle covers, from its signed distance.
pub fn rrect_cover(px: f32, py: f32, r: FRect, radius: f32) -> f32 {
    let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let qx = (px - cx).abs() - (r.w / 2.0 - radius);
    let qy = (py - cy).abs() - (r.h / 2.0 - radius);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    let d = outside + inside - radius;
    (0.5 - d).clamp(0.0, 1.0)
}

impl<'a> Canvas<'a> {
    pub fn new(data: &'a mut [u8], w: usize, h: usize) -> Canvas<'a> {
        assert!(data.len() >= w * h * 4, "buffer too small");
        Canvas { data, w, h }
    }

    pub fn clear(&mut self) {
        self.data[..self.w * self.h * 4].fill(0);
    }

    /// Blends `color` with coverage `cover` over the pixel.
    fn blend(&mut self, x: usize, y: usize, color: Rgba, cover: f32) {
        let a = f32::from(color[3]) / 255.0 * cover;
        if a <= 0.0 {
            return;
        }
        let at = (y * self.w + x) * 4;
        let keep = 1.0 - a;
        for (i, c) in [color[2], color[1], color[0]].into_iter().enumerate() {
            let v = f32::from(c) * a + f32::from(self.data[at + i]) * keep;
            self.data[at + i] = v.round().min(255.0) as u8;
        }
        let v = 255.0 * a + f32::from(self.data[at + 3]) * keep;
        self.data[at + 3] = v.round().min(255.0) as u8;
    }

    fn bounds(&self, r: FRect) -> (usize, usize, usize, usize) {
        let x0 = (r.x.floor() as i64 - 1).clamp(0, self.w as i64) as usize;
        let y0 = (r.y.floor() as i64 - 1).clamp(0, self.h as i64) as usize;
        let x1 = ((r.x + r.w).ceil() as i64 + 1).clamp(0, self.w as i64) as usize;
        let y1 = ((r.y + r.h).ceil() as i64 + 1).clamp(0, self.h as i64) as usize;
        (x0, y0, x1, y1)
    }

    pub fn fill_rrect(&mut self, r: FRect, radius: f32, color: Rgba) {
        let (x0, y0, x1, y1) = self.bounds(r);
        for y in y0..y1 {
            for x in x0..x1 {
                let c = rrect_cover(x as f32 + 0.5, y as f32 + 0.5, r, radius);
                self.blend(x, y, color, c);
            }
        }
    }

    /// An outline `width` thick, drawn inside `r`.
    pub fn stroke_rrect(&mut self, r: FRect, radius: f32, width: f32, color: Rgba) {
        let inner = r.inset(width);
        let (x0, y0, x1, y1) = self.bounds(r);
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let outer = rrect_cover(px, py, r, radius);
                let hole = rrect_cover(px, py, inner, (radius - width).max(0.0));
                self.blend(x, y, color, (outer - hole).max(0.0));
            }
        }
    }

    /// Draws a premultiplied RGBA picture with its top left at (`x`, `y`).
    pub fn blit_premultiplied_rgba(&mut self, x: i32, y: i32, pic: &[u8], pw: usize, ph: usize) {
        self.blit(x, y, pic, pw, ph, [2, 1, 0]);
    }

    /// Draws a premultiplied BGRA picture (the buffer's own order) with its top left at (`x`, `y`).
    pub fn blit_premultiplied_bgra(&mut self, x: i32, y: i32, pic: &[u8], pw: usize, ph: usize) {
        self.blit(x, y, pic, pw, ph, [0, 1, 2]);
    }

    /// `order` names, for the buffer's blue, green and red, the byte of a picture pixel that holds it.
    fn blit(&mut self, x: i32, y: i32, pic: &[u8], pw: usize, ph: usize, order: [usize; 3]) {
        for row in 0..ph {
            let dy = y + row as i32;
            if dy < 0 || dy as usize >= self.h {
                continue;
            }
            for col in 0..pw {
                let dx = x + col as i32;
                if dx < 0 || dx as usize >= self.w {
                    continue;
                }
                let s = (row * pw + col) * 4;
                let a = u32::from(pic[s + 3]);
                if a == 0 {
                    continue;
                }
                let at = (dy as usize * self.w + dx as usize) * 4;
                let keep = 255 - a;
                for (i, c) in order.into_iter().enumerate() {
                    let v =
                        u32::from(pic[s + c]) + (u32::from(self.data[at + i]) * keep + 127) / 255;
                    self.data[at + i] = v.min(255) as u8;
                }
                let v = a + (u32::from(self.data[at + 3]) * keep + 127) / 255;
                self.data[at + 3] = v.min(255) as u8;
            }
        }
    }

    /// Adds `cover` of `color` at one pixel; for glyph rasterizers. Pixels outside are ignored.
    pub fn plot(&mut self, x: i32, y: i32, color: Rgba, cover: f32) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            self.blend(x as usize, y as usize, color, cover);
        }
    }

    /// The pixel as straight-alpha RGBA, for tests.
    pub fn pixel(&self, x: usize, y: usize) -> Rgba {
        let at = (y * self.w + x) * 4;
        let a = u32::from(self.data[at + 3]);
        let un = |v: u8| {
            (u32::from(v) * 255 + a / 2)
                .checked_div(a)
                .map_or(0, |x| x.min(255) as u8)
        };
        [
            un(self.data[at + 2]),
            un(self.data[at + 1]),
            un(self.data[at]),
            a as u8,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(buf: &mut Vec<u8>, w: usize, h: usize) -> Canvas<'_> {
        buf.resize(w * h * 4, 0);
        Canvas::new(buf, w, h)
    }

    #[test]
    fn a_filled_rectangle_is_exact_on_whole_pixels_and_blends_at_the_edge() {
        let mut buf = Vec::new();
        let mut c = canvas(&mut buf, 8, 8);
        c.fill_rrect(FRect::new(2.0, 2.0, 4.0, 4.0), 0.0, [255, 0, 0, 255]);
        assert_eq!(c.pixel(2, 2), [255, 0, 0, 255]);
        assert_eq!(c.pixel(5, 5), [255, 0, 0, 255]);
        assert_eq!(c.pixel(1, 2)[3], 0);
        assert_eq!(c.pixel(6, 5)[3], 0);
        // A half-pixel edge covers half of the pixel.
        let mut buf2 = Vec::new();
        let mut c2 = canvas(&mut buf2, 8, 8);
        c2.fill_rrect(FRect::new(2.5, 2.0, 3.0, 4.0), 0.0, [0, 0, 255, 255]);
        assert_eq!(c2.pixel(2, 3)[3], 128);
        assert_eq!(c2.pixel(3, 3)[3], 255);
    }

    #[test]
    fn rounded_corners_leave_the_corner_pixel_clear_and_the_middle_of_an_edge_full() {
        let mut buf = Vec::new();
        let mut c = canvas(&mut buf, 20, 20);
        c.fill_rrect(FRect::new(0.0, 0.0, 20.0, 20.0), 8.0, [0, 255, 0, 255]);
        assert_eq!(c.pixel(0, 0)[3], 0);
        assert_eq!(c.pixel(10, 0)[3], 255);
        assert_eq!(c.pixel(10, 10), [0, 255, 0, 255]);
    }

    #[test]
    fn a_stroke_covers_only_its_ring() {
        let mut buf = Vec::new();
        let mut c = canvas(&mut buf, 10, 10);
        c.stroke_rrect(
            FRect::new(0.0, 0.0, 10.0, 10.0),
            0.0,
            1.0,
            [255, 255, 255, 255],
        );
        assert_eq!(c.pixel(0, 5)[3], 255);
        assert_eq!(c.pixel(9, 5)[3], 255);
        assert_eq!(c.pixel(5, 0)[3], 255);
        assert_eq!(c.pixel(1, 5)[3], 0);
        assert_eq!(c.pixel(5, 5)[3], 0);
    }

    #[test]
    fn a_half_transparent_color_over_another_mixes_them() {
        let mut buf = Vec::new();
        let mut c = canvas(&mut buf, 2, 2);
        c.fill_rrect(FRect::new(0.0, 0.0, 2.0, 2.0), 0.0, [0, 0, 0, 255]);
        c.fill_rrect(FRect::new(0.0, 0.0, 2.0, 2.0), 0.0, [200, 100, 50, 128]);
        // 200 * 128/255 = 100.4, 100 * 128/255 = 50.2, 50 * 128/255 = 25.1
        assert_eq!(c.pixel(0, 0), [100, 50, 25, 255]);
    }

    #[test]
    fn a_premultiplied_picture_is_laid_over_and_clipped() {
        let mut buf = Vec::new();
        let mut c = canvas(&mut buf, 3, 1);
        // two pixels: opaque red, then fully clear
        let pic = [255u8, 0, 0, 255, 0, 0, 0, 0];
        c.blit_premultiplied_rgba(2, 0, &pic, 2, 1);
        assert_eq!(c.pixel(2, 0), [255, 0, 0, 255]);
        assert_eq!(c.pixel(1, 0)[3], 0);
    }
}
