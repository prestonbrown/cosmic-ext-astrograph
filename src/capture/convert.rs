//! Upright 8-bit pixels from a picture: the transform undone, the format decoded.

use super::{Error, Picture, PixelFormat, Transform};

/// Upright pixels, `channels` bytes each (3 for RGB, 4 for RGBA), rows packed without padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub data: Vec<u8>,
}

/// Upright RGB. Alpha, if the format has any, is dropped, leaving the colors as stored (premultiplied).
pub fn to_rgb(picture: &Picture) -> Result<Image, Error> {
    convert(picture, 3)
}

/// Upright RGBA with straight (not premultiplied) alpha, as PNG stores it. Formats without alpha get 255.
pub fn to_rgba(picture: &Picture) -> Result<Image, Error> {
    convert(picture, 4)
}

/// Where upright pixel (x, y) sits in the picture: `origin + x * step_x + y * step_y`, in picture pixels.
struct Walk {
    origin: (i64, i64),
    step_x: (i64, i64),
    step_y: (i64, i64),
}

/// `w` and `h` are the upright size. Each row is derived from the transform's definition in `Transform`.
fn walk(transform: Transform, w: i64, h: i64) -> Walk {
    let (origin, step_x, step_y) = match transform {
        Transform::Normal => ((0, 0), (1, 0), (0, 1)),
        Transform::Rotate90 => ((0, w - 1), (0, -1), (1, 0)),
        Transform::Rotate180 => ((w - 1, h - 1), (-1, 0), (0, -1)),
        Transform::Rotate270 => ((h - 1, 0), (0, 1), (-1, 0)),
        Transform::Flipped => ((w - 1, 0), (-1, 0), (0, 1)),
        Transform::Flipped90 => ((0, 0), (0, 1), (1, 0)),
        Transform::Flipped180 => ((0, h - 1), (1, 0), (0, -1)),
        Transform::Flipped270 => ((h - 1, w - 1), (0, -1), (-1, 0)),
    };
    Walk {
        origin,
        step_x,
        step_y,
    }
}

/// The upright pixel (x, y) as straight-ordered `[r, g, b, a]` colors, read from `bytes`, which must be a
/// mapping of `picture` (see [`Picture::map`]). `None` outside the image. Colors are as stored (premultiplied if
/// the format has alpha), the same as [`to_rgb`].
pub fn upright_pixel(picture: &Picture, bytes: &[u8], x: u32, y: u32) -> Option<[u8; 4]> {
    let (w, h) = picture.upright_size();
    if x >= w || y >= h {
        return None;
    }
    let walk = walk(picture.transform(), w as i64, h as i64);
    let px = walk.origin.0 + x as i64 * walk.step_x.0 + y as i64 * walk.step_y.0;
    let py = walk.origin.1 + x as i64 * walk.step_x.1 + y as i64 * walk.step_y.1;
    let at = usize::try_from(py * picture.stride() as i64 + px * 4).ok()?;
    let word = bytes.get(at..at + 4)?;
    let word = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
    Some(decoder(picture.format())(word))
}

fn convert(picture: &Picture, channels: u8) -> Result<Image, Error> {
    let (w, h) = picture.upright_size();
    let map = picture.map()?;
    let bytes = map.as_slice();
    let stride = picture.stride() as i64;
    let walk = walk(picture.transform(), w as i64, h as i64);
    let decode = decoder(picture.format());
    let unpremultiply = channels == 4 && picture.format().has_alpha();

    let mut data = Vec::with_capacity(w as usize * h as usize * channels as usize);
    for y in 0..h as i64 {
        let row = (
            walk.origin.0 + y * walk.step_y.0,
            walk.origin.1 + y * walk.step_y.1,
        );
        for x in 0..w as i64 {
            let px = row.0 + x * walk.step_x.0;
            let py = row.1 + x * walk.step_x.1;
            let at = (py * stride + px * 4) as usize;
            let word = u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
            let [r, g, b, a] = decode(word);
            if channels == 3 {
                data.extend_from_slice(&[r, g, b]);
            } else if unpremultiply {
                data.extend_from_slice(&[straight(r, a), straight(g, a), straight(b, a), a]);
            } else {
                data.extend_from_slice(&[r, g, b, a]);
            }
        }
    }
    Ok(Image {
        width: w,
        height: h,
        channels,
        data,
    })
}

/// A premultiplied channel as straight alpha, rounded.
fn straight(channel: u8, alpha: u8) -> u8 {
    match alpha {
        0 => 0,
        255 => channel,
        a => ((channel as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8,
    }
}

fn decoder(format: PixelFormat) -> fn(u32) -> [u8; 4] {
    match format {
        PixelFormat::Argb8888 => |p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8],
        PixelFormat::Xrgb8888 => |p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255],
        PixelFormat::Abgr8888 => |p| [p as u8, (p >> 8) as u8, (p >> 16) as u8, (p >> 24) as u8],
        PixelFormat::Xbgr8888 => |p| [p as u8, (p >> 8) as u8, (p >> 16) as u8, 255],
        PixelFormat::Argb2101010 => |p| [ten(p >> 20), ten(p >> 10), ten(p), two(p >> 30)],
        PixelFormat::Xrgb2101010 => |p| [ten(p >> 20), ten(p >> 10), ten(p), 255],
        PixelFormat::Abgr2101010 => |p| [ten(p), ten(p >> 10), ten(p >> 20), two(p >> 30)],
        PixelFormat::Xbgr2101010 => |p| [ten(p), ten(p >> 10), ten(p >> 20), 255],
    }
}

/// The low 10 bits as 8, rounded: 1023 maps to 255.
fn ten(bits: u32) -> u8 {
    (((bits & 0x3ff) * 255 + 511) / 1023) as u8
}

/// The low 2 bits as 8: 0, 85, 170, 255.
fn two(bits: u32) -> u8 {
    ((bits & 3) * 85) as u8
}
