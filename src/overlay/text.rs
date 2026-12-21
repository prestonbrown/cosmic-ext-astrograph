//! The size label: text drawn into a premultiplied ARGB buffer at the screen's real resolution, so it is sharp at
//! any scale. The font is found once, through fontconfig.

use super::canvas::{Canvas, Rgba};
use super::layout::snap_logical;
use super::theme::{PANEL_ALPHA, Rgb};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use std::process::Command;

/// The label's text size (em, like libcosmic's body text) and the space between the text and the label's edge, in
/// logical pixels.
const FONT_SIZE: f32 = 14.0;
const PAD_X: f32 = 8.0;
const PAD_Y: f32 = 4.0;
const RADIUS: f32 = 5.0;

/// Fonts to try when fontconfig is not installed or names nothing usable.
const FALLBACK_FILES: [&str; 3] = [
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
];

#[derive(Clone)]
pub struct Text {
    font: FontArc,
}

/// How big a label is, in logical pixels (the surface) and real pixels (the buffer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LabelSize {
    pub logical: (i32, i32),
    pub real: (i32, i32),
}

impl Text {
    /// Finds the font for a fontconfig pattern, such as `Open Sans` or `Inter:weight=bold` (the default sans when `None`), and loads it.
    pub fn load(pattern: Option<&str>) -> Result<Text, String> {
        let pattern = pattern.unwrap_or("sans");
        let from_fontconfig = Command::new("fc-match")
            .args(["-f", "%{file}\n%{index}", pattern])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok());
        let matched = from_fontconfig.map(|out| {
            let (file, index) = out.split_once('\n').unwrap_or((out.as_str(), "0"));
            (file.to_owned(), index.trim().parse::<u32>().unwrap_or(0))
        });
        let candidates = matched
            .into_iter()
            .chain(FALLBACK_FILES.iter().map(|s| (s.to_string(), 0)));
        let mut last = "no font file found".to_string();
        for (path, index) in candidates {
            match std::fs::read(&path) {
                Ok(bytes) => match Text::from_bytes_at(bytes, index) {
                    Ok(text) => return Ok(text),
                    Err(e) => last = format!("{path}: {e}"),
                },
                Err(e) => last = format!("{path}: {e}"),
            }
        }
        Err(last)
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Text, String> {
        Text::from_bytes_at(bytes, 0)
    }

    /// Loads face `index` of a font file, which is not 0 for the faces of a font collection.
    pub fn from_bytes_at(bytes: Vec<u8>, index: u32) -> Result<Text, String> {
        ab_glyph::FontVec::try_from_vec_and_index(bytes, index)
            .map(|font| Text {
                font: FontArc::new(font),
            })
            .map_err(|e| e.to_string())
    }

    fn scaled(&self, scale: f64) -> ab_glyph::PxScaleFont<&FontArc> {
        self.font
            .as_scaled(em_scale(&self.font, FONT_SIZE * scale as f32))
    }

    /// Width of `text` in real pixels at `scale`.
    /// Width of `text` in real pixels at `size_px` pixels per em.
    pub fn advance(&self, text: &str, size_px: f32) -> f32 {
        self.width_at(text, self.font.as_scaled(em_scale(&self.font, size_px)))
    }

    /// Ascent and descent (descent is negative) in real pixels at `size_px`.
    pub fn vertical(&self, size_px: f32) -> (f32, f32) {
        let f = self.font.as_scaled(em_scale(&self.font, size_px));
        (f.ascent(), f.descent())
    }

    /// Draws `text` with its left end at `x` and its baseline at `baseline`, in real pixels.
    pub fn paint(
        &self,
        canvas: &mut Canvas,
        x: f32,
        baseline: f32,
        text: &str,
        size_px: f32,
        color: Rgba,
    ) {
        let font = self.font.as_scaled(em_scale(&self.font, size_px));
        let mut x = x;
        let mut previous = None;
        for c in text.chars() {
            let id = font.glyph_id(c);
            if let Some(p) = previous {
                x += font.kern(p, id);
            }
            let glyph = id.with_scale_and_position(font.scale(), point(x, baseline));
            x += font.h_advance(id);
            previous = Some(id);
            let Some(outline) = self.font.outline_glyph(glyph) else {
                continue;
            };
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, coverage| {
                canvas.plot(
                    bounds.min.x as i32 + gx as i32,
                    bounds.min.y as i32 + gy as i32,
                    color,
                    coverage,
                );
            });
        }
    }

    fn width(&self, text: &str, scale: f64) -> f32 {
        self.width_at(text, self.scaled(scale))
    }

    fn width_at<F: Font, SF: ScaleFont<F>>(&self, text: &str, font: SF) -> f32 {
        let mut x = 0.0;
        let mut previous = None;
        for c in text.chars() {
            let id = font.glyph_id(c);
            if let Some(p) = previous {
                x += font.kern(p, id);
            }
            x += font.h_advance(id);
            previous = Some(id);
        }
        x
    }

    /// The label's size for `text`: whole logical pixels that are also whole real pixels where the scale allows.
    pub fn label_size(&self, text: &str, scale: f64) -> LabelSize {
        let font = self.scaled(scale);
        let w = (self.width(text, scale) as f64 / scale).ceil() as i32 + (2.0 * PAD_X) as i32;
        let h =
            ((font.ascent() - font.descent()) as f64 / scale).ceil() as i32 + (2.0 * PAD_Y) as i32;
        let logical = (snap_logical(w, scale), snap_logical(h, scale));
        let real = (
            (f64::from(logical.0) * scale).round() as i32,
            (f64::from(logical.1) * scale).round() as i32,
        );
        LabelSize { logical, real }
    }

    /// Draws `text` centered on a rounded panel into `out`: `size.real` pixels of premultiplied ARGB8888 (bytes
    /// blue, green, red, alpha), no padding between rows.
    pub fn draw(
        &self,
        out: &mut [u8],
        size: &LabelSize,
        text: &str,
        scale: f64,
        panel: Rgb,
        ink: Rgb,
    ) {
        let (w, h) = (size.real.0 as usize, size.real.1 as usize);
        assert!(out.len() >= w * h * 4, "buffer too small");
        let radius = RADIUS * scale as f32;
        let alpha = f32::from(PANEL_ALPHA) / 255.0;
        for y in 0..h {
            for x in 0..w {
                let cover =
                    corner_cover(x as f32 + 0.5, y as f32 + 0.5, w as f32, h as f32, radius)
                        * alpha;
                let at = (y * w + x) * 4;
                // A one pixel outline in the text color keeps the label's edge visible on a window that has
                // the panel's own color.
                let line = outline_cover(
                    x as f32 + 0.5,
                    y as f32 + 0.5,
                    (w as f32, h as f32),
                    radius,
                    scale as f32,
                ) * OUTLINE_ALPHA;
                let under = |channel: u8| f32::from(channel) * cover;
                let mix = |ink: u8, under: f32| f32::from(ink) * line + under * (1.0 - line);
                out[at] = mix(ink[2], under(panel[2])).round() as u8;
                out[at + 1] = mix(ink[1], under(panel[1])).round() as u8;
                out[at + 2] = mix(ink[0], under(panel[0])).round() as u8;
                out[at + 3] = (255.0 * line + 255.0 * cover * (1.0 - line)).round() as u8;
            }
        }
        let font = self.scaled(scale);
        let ink_w = self.width(text, scale);
        let mut x = (w as f32 - ink_w) / 2.0;
        let baseline = (h as f32 + font.ascent() + font.descent()) / 2.0;
        let mut previous = None;
        for c in text.chars() {
            let id = font.glyph_id(c);
            if let Some(p) = previous {
                x += font.kern(p, id);
            }
            let glyph = id.with_scale_and_position(font.scale(), point(x, baseline));
            x += font.h_advance(id);
            previous = Some(id);
            let Some(outline) = self.font.outline_glyph(glyph) else {
                continue;
            };
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, coverage| {
                let (px, py) = (
                    bounds.min.x as i32 + gx as i32,
                    bounds.min.y as i32 + gy as i32,
                );
                if px < 0 || py < 0 || px as usize >= w || py as usize >= h {
                    return;
                }
                let at = (py as usize * w + px as usize) * 4;
                let keep = 1.0 - coverage;
                for (i, channel) in [ink[2], ink[1], ink[0]].into_iter().enumerate() {
                    out[at + i] = (f32::from(channel) * coverage + f32::from(out[at + i]) * keep)
                        .round() as u8;
                }
                out[at + 3] = (255.0 * coverage + f32::from(out[at + 3]) * keep).round() as u8;
            });
        }
    }
}

/// The scale that draws `font` with an em of `em_px` pixels. ab_glyph's `PxScale` is the pixel height of the font's
/// ascent plus descent, not of its em, so the em size is converted through the font's own units. A font that does
/// not say its units per em is taken as if its ascent plus descent were its em.
pub fn em_scale(font: &impl Font, em_px: f32) -> PxScale {
    let height = font.height_unscaled();
    let units_per_em = font.units_per_em().filter(|u| *u > 0.0).unwrap_or(height);
    PxScale::from(em_px * height / units_per_em)
}

/// How opaque the outline is where it is fully covered.
const OUTLINE_ALPHA: f32 = 0.55;

/// How much of the pixel centered at (x, y) lies in the one logical pixel wide band just inside the edge of a
/// rounded rectangle of `size`, with corners of `radius`.
fn outline_cover(x: f32, y: f32, size: (f32, f32), radius: f32, width: f32) -> f32 {
    let (w, h) = size;
    let outer = corner_cover(x, y, w, h, radius);
    let inner = corner_cover(
        x - width,
        y - width,
        w - 2.0 * width,
        h - 2.0 * width,
        (radius - width).max(0.0),
    );
    (outer - inner).clamp(0.0, 1.0)
}

/// How much of the pixel centered at (x, y) is inside a `w` x `h` rectangle with rounded corners of `radius`.
fn corner_cover(x: f32, y: f32, w: f32, h: f32, radius: f32) -> f32 {
    let dx = (radius - x).max(x - (w - radius)).max(0.0);
    let dy = (radius - y).max(y - (h - radius)).max(0.0);
    (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> Text {
        Text::load(None).expect("a system font (fontconfig or DejaVu or Noto)")
    }

    fn alpha(buf: &[u8], w: usize, x: usize, y: usize) -> u8 {
        buf[(y * w + x) * 4 + 3]
    }

    #[test]
    fn corner_cover_is_full_inside_and_clear_outside_the_curve() {
        // 20 x 10 rectangle, radius 4
        assert_eq!(corner_cover(10.0, 5.0, 20.0, 10.0, 4.0), 1.0);
        assert_eq!(corner_cover(0.5, 0.5, 20.0, 10.0, 4.0), 0.0);
        assert_eq!(corner_cover(4.0, 0.5, 20.0, 10.0, 4.0), 1.0);
        // on the curve exactly: dx = dy = 4 * (1 - 1/sqrt 2) away from the corner point
        let half = 4.0 - 4.0 * std::f32::consts::FRAC_1_SQRT_2;
        let on_curve = corner_cover(half, half, 20.0, 10.0, 4.0);
        assert!((on_curve - 0.5).abs() < 1e-5, "{on_curve}");
    }

    fn unpremultiplied(buf: &[u8], w: usize, x: usize, y: usize) -> f32 {
        let at = (y * w + x) * 4;
        f32::from(buf[at]) / f32::from(buf[at + 3]) * 255.0
    }

    #[test]
    fn the_label_has_a_dark_outline_one_logical_pixel_wide_on_a_light_panel() {
        let t = font();
        for scale in [1.0, 2.0] {
            let size = t.label_size("5 × 5", scale);
            let (w, h) = (size.real.0 as usize, size.real.1 as usize);
            let mut buf = vec![0u8; w * h * 4];
            t.draw(&mut buf, &size, "5 × 5", scale, [0xf0; 3], [0x1c; 3]);
            let inside = unpremultiplied(&buf, w, 3 * scale as usize, h / 2);
            assert!((inside - 240.0).abs() < 2.0, "panel color inside: {inside}");
            let width = scale as usize;
            for row in 0..width {
                let edge = unpremultiplied(&buf, w, w / 2, row);
                assert!(edge < 150.0, "row {row} at scale {scale}: {edge}");
            }
            let below = unpremultiplied(&buf, w, w / 2, width);
            assert!(
                (below - 240.0).abs() < 25.0 && below > 200.0,
                "row {width} at scale {scale} is not outline: {below}"
            );
        }
    }

    #[test]
    fn longer_text_is_a_wider_label() {
        let t = font();
        let short = t.label_size("5 × 5", 1.0);
        let long = t.label_size("5120 × 2160", 1.0);
        assert!(long.logical.0 > short.logical.0 + 20, "{short:?} {long:?}");
        assert_eq!(short.logical.1, long.logical.1);
        assert_eq!(short.real, short.logical);
    }

    #[test]
    fn label_pixels_are_whole_at_a_fractional_scale() {
        let t = font();
        for scale in [1.25, 1.5, 2.0] {
            let s = t.label_size("1280 × 720", scale);
            for (l, r) in [(s.logical.0, s.real.0), (s.logical.1, s.real.1)] {
                assert_eq!(f64::from(l) * scale, f64::from(r), "scale {scale}: {s:?}");
            }
        }
    }

    #[test]
    fn the_panel_is_rounded_and_the_text_is_inked_inside_it() {
        let t = font();
        let size = t.label_size("1280 × 720", 1.0);
        let (w, h) = (size.real.0 as usize, size.real.1 as usize);
        let mut buf = vec![0u8; w * h * 4];
        t.draw(
            &mut buf,
            &size,
            "1280 × 720",
            1.0,
            [0x20, 0x20, 0x20],
            [255, 255, 255],
        );
        // corner clear; the outline pixel is 0.55 of full opacity over the panel's: 255 * 0.55 + 235 * 0.45
        assert_eq!(alpha(&buf, w, 0, 0), 0);
        assert_eq!(alpha(&buf, w, 0, h / 2), 246);
        // just inside the outline, the panel opacity
        assert_eq!(alpha(&buf, w, 1, h / 2), 235);
        // some pixel is much brighter than the panel, and none is outside premultiplied range
        let mut inked = 0;
        for px in buf.chunks_exact(4) {
            assert!(px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3], "{px:?}");
            if px[1] > 0x80 {
                inked += 1;
            }
        }
        assert!(inked > 40, "only {inked} inked pixels");
        // the columns just inside the outline are free of ink
        for y in h / 3..h - h / 3 {
            assert!(buf[(y * w + 1) * 4 + 1] < 0x40);
            assert!(buf[(y * w + w - 2) * 4 + 1] < 0x40);
        }
    }

    #[test]
    fn an_em_of_14_pixels_is_a_pixel_scale_of_the_font_height_over_its_em() {
        // Fira Sans: 1000 units per em, ascent 935 and descent -265, so 1200 units from ascent to descent.
        let fira = FontArc::try_from_slice(include_bytes!(
            "../../vendor/iced_graphics/fonts/FiraSans-Regular.ttf"
        ))
        .unwrap();
        assert_eq!(em_scale(&fira, 14.0).y, 16.8);
        assert_eq!(em_scale(&fira, 10.0).y, 12.0);
        let scaled = fira.as_scaled(em_scale(&fira, 14.0));
        assert_eq!(scaled.ascent() - scaled.descent(), 16.8);
        assert!((scaled.ascent() - 13.09).abs() < 1e-4);
    }

    #[test]
    fn a_missing_font_family_still_loads_a_font() {
        assert!(Text::load(Some("No Such Family Anywhere")).is_ok());
        assert!(Text::from_bytes(vec![1, 2, 3]).is_err());
    }
}
