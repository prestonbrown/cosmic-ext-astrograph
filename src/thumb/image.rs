//! Reading a saved PNG into premultiplied ARGB pixels, resizing them and rounding their corners, for the thumbnail
//! and the pin.

use std::io::Cursor;

use crate::overlay::canvas::{FRect, rrect_cover};

/// A picture as the compositor wants it: premultiplied ARGB8888, bytes blue, green, red, alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub bgra: Vec<u8>,
}

impl Image {
    /// Makes the corners transparent outside a curve of `radius` pixels.
    pub fn round_corners(&mut self, radius: f32) {
        let whole = FRect::new(0.0, 0.0, self.w as f32, self.h as f32);
        for (i, px) in self.bgra.chunks_exact_mut(4).enumerate() {
            let (x, y) = ((i % self.w) as f32 + 0.5, (i / self.w) as f32 + 0.5);
            let cover = rrect_cover(x, y, whole, radius);
            if cover < 1.0 {
                px.iter_mut()
                    .for_each(|c| *c = (f32::from(*c) * cover).round() as u8);
            }
        }
    }
}

/// Reads an 8 or 16 bit PNG of any color type.
pub fn decode_png(bytes: &[u8]) -> Result<Image, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("picture too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Indexed => return Err("indexed picture".into()),
    };
    if w == 0 || h == 0 || buf.len() < w * h * channels {
        return Err("empty picture".into());
    }
    let mut bgra = Vec::with_capacity(w * h * 4);
    for px in buf[..w * h * channels].chunks_exact(channels) {
        let (r, g, b, a) = match channels {
            1 => (px[0], px[0], px[0], 255),
            2 => (px[0], px[0], px[0], px[1]),
            3 => (px[0], px[1], px[2], 255),
            _ => (px[0], px[1], px[2], px[3]),
        };
        let m = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        bgra.extend_from_slice(&[m(b), m(g), m(r), a]);
    }
    Ok(Image { w, h, bgra })
}

/// For each of `dst` output positions, the first input position and the weights of the inputs from there on.
fn taps(src: usize, dst: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = src as f32 / dst as f32;
    let support = scale.max(1.0);
    (0..dst)
        .map(|i| {
            let center = (i as f32 + 0.5) * scale;
            let first = ((center - support).floor().max(0.0)) as usize;
            let last = (((center + support).ceil()) as usize).min(src);
            let mut weights: Vec<f32> = (first..last)
                .map(|j| (1.0 - ((j as f32 + 0.5 - center) / support).abs()).max(0.0))
                .collect();
            let total: f32 = weights.iter().sum();
            if total > 0.0 {
                weights.iter_mut().for_each(|w| *w /= total);
            } else {
                // Cannot happen with a triangle this wide, but never divide by nothing.
                weights = vec![1.0];
            }
            (first.min(src - 1), weights)
        })
        .collect()
}

/// `src` scaled to `dw` x `dh`, smoothly when shrinking and when enlarging.
pub fn resize(src: &Image, dw: usize, dh: usize) -> Image {
    let (dw, dh) = (dw.max(1), dh.max(1));
    if (dw, dh) == (src.w, src.h) {
        return src.clone();
    }
    let xs = taps(src.w, dw);
    let mut across = vec![0f32; dw * src.h * 4];
    for y in 0..src.h {
        let row = &src.bgra[y * src.w * 4..(y + 1) * src.w * 4];
        for (x, (first, weights)) in xs.iter().enumerate() {
            let mut acc = [0f32; 4];
            for (k, w) in weights.iter().enumerate() {
                let at = (first + k) * 4;
                for c in 0..4 {
                    acc[c] += f32::from(row[at + c]) * w;
                }
            }
            across[(y * dw + x) * 4..][..4].copy_from_slice(&acc);
        }
    }
    let mut out = vec![0u8; dw * dh * 4];
    for (y, (first, weights)) in taps(src.h, dh).iter().enumerate() {
        for x in 0..dw {
            let mut acc = [0f32; 4];
            for (k, w) in weights.iter().enumerate() {
                let at = ((first + k) * dw + x) * 4;
                for c in 0..4 {
                    acc[c] += across[at + c] * w;
                }
            }
            for c in 0..4 {
                out[(y * dw + x) * 4 + c] = acc[c].round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    // Rounding can leave a color channel one above alpha, which a premultiplied buffer must not have.
    for px in out.chunks_exact_mut(4) {
        let a = px[3];
        px[..3].iter_mut().for_each(|c| *c = (*c).min(a));
    }
    Image {
        w: dw,
        h: dh,
        bgra: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    fn gray_row(values: &[u8]) -> Image {
        Image {
            w: values.len(),
            h: 1,
            bgra: values.iter().flat_map(|v| [*v, *v, *v, 255]).collect(),
        }
    }

    #[test]
    fn an_rgb_png_becomes_opaque_bgra() {
        let bytes = png_bytes(2, 1, png::ColorType::Rgb, &[10, 20, 30, 40, 50, 60]);
        let img = decode_png(&bytes).unwrap();
        assert_eq!((img.w, img.h), (2, 1));
        assert_eq!(img.bgra, vec![30, 20, 10, 255, 60, 50, 40, 255]);
    }

    #[test]
    fn an_rgba_png_is_premultiplied() {
        // Half-transparent red: 255 * 128 / 255 = 128.
        let bytes = png_bytes(1, 1, png::ColorType::Rgba, &[255, 0, 0, 128]);
        assert_eq!(decode_png(&bytes).unwrap().bgra, vec![0, 0, 128, 128]);
        let clear = png_bytes(1, 1, png::ColorType::Rgba, &[255, 255, 255, 0]);
        assert_eq!(decode_png(&clear).unwrap().bgra, vec![0, 0, 0, 0]);
    }

    #[test]
    fn a_gray_png_fills_all_three_channels() {
        let bytes = png_bytes(1, 1, png::ColorType::Grayscale, &[77]);
        assert_eq!(decode_png(&bytes).unwrap().bgra, vec![77, 77, 77, 255]);
    }

    #[test]
    fn text_that_is_not_a_png_is_an_error() {
        assert!(decode_png(b"not a picture").is_err());
    }

    #[test]
    fn shrinking_two_pixels_to_one_averages_them() {
        let out = resize(&gray_row(&[0, 255]), 1, 1);
        // (0 + 255) / 2 = 127.5, rounded up.
        assert_eq!(out.bgra, vec![128, 128, 128, 255]);
    }

    #[test]
    fn enlarging_blends_neighbors_smoothly() {
        let out = resize(&gray_row(&[0, 255]), 4, 1);
        let v: Vec<u8> = out.bgra.chunks(4).map(|p| p[0]).collect();
        // Weights 0.75/0.25 and 0.25/0.75 of 255, rounded.
        assert_eq!(v, vec![0, 64, 191, 255]);
    }

    #[test]
    fn a_flat_color_stays_that_color_at_any_size() {
        let flat = Image {
            w: 7,
            h: 5,
            bgra: [9, 99, 199, 255].repeat(35),
        };
        for (w, h) in [(1, 1), (3, 2), (20, 13), (7, 5)] {
            let out = resize(&flat, w, h);
            assert_eq!((out.w, out.h), (w, h));
            assert!(
                out.bgra.chunks(4).all(|p| p == [9, 99, 199, 255]),
                "{w}x{h}"
            );
        }
    }

    #[test]
    fn rows_are_resized_too() {
        // One column, top black, bottom white.
        let col = Image {
            w: 1,
            h: 2,
            bgra: vec![0, 0, 0, 255, 255, 255, 255, 255],
        };
        assert_eq!(resize(&col, 1, 1).bgra, vec![128, 128, 128, 255]);
    }

    #[test]
    fn rounding_clears_the_corners_and_leaves_the_edges_and_the_middle() {
        let mut img = Image {
            w: 20,
            h: 12,
            bgra: [10, 20, 30, 255].repeat(20 * 12),
        };
        img.round_corners(5.0);
        let at = |x: usize, y: usize| img.bgra[(y * 20 + x) * 4..][..4].to_vec();
        for (x, y) in [(0, 0), (19, 0), (0, 11), (19, 11)] {
            assert_eq!(at(x, y), [0, 0, 0, 0], "{x},{y}");
        }
        for (x, y) in [(10, 0), (0, 6), (19, 6), (10, 11), (10, 6)] {
            assert_eq!(at(x, y), [10, 20, 30, 255], "{x},{y}");
        }
    }

    #[test]
    fn a_transparent_half_does_not_bleed_color_into_the_mean() {
        // Opaque white next to nothing: premultiplied averaging gives half alpha with white color at that alpha.
        let img = Image {
            w: 2,
            h: 1,
            bgra: vec![255, 255, 255, 255, 0, 0, 0, 0],
        };
        let out = resize(&img, 1, 1);
        assert_eq!(out.bgra, vec![128, 128, 128, 128]);
    }
}
