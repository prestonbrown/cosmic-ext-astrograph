//! Upright 8-bit pixels from a picture: the transform undone, the format decoded.

use super::{Error, Picture, PixelFormat, Transform};
use crate::compose::par_rows;
use crate::geometry::PixelRect;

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

/// The upright pixels in `rect`, which must be inside the image, as `[r, g, b, a]` with the colors as stored
/// (premultiplied if the format has alpha).
pub(super) fn premultiplied(picture: &Picture, rect: PixelRect) -> Result<Vec<[u8; 4]>, Error> {
    read(picture, rect, |px| px)
}

fn convert(picture: &Picture, channels: u8) -> Result<Image, Error> {
    let (width, height) = picture.upright_size();
    let rect = PixelRect::new(0, 0, width, height);
    let data = if channels == 3 {
        read(picture, rect, |[r, g, b, _]| [r, g, b])?.into_flattened()
    } else if picture.format().has_alpha() {
        read(picture, rect, |[r, g, b, a]| {
            [straight(r, a), straight(g, a), straight(b, a), a]
        })?
        .into_flattened()
    } else {
        read(picture, rect, |px| px)?.into_flattened()
    };
    Ok(Image {
        width,
        height,
        channels,
        data,
    })
}

/// The upright pixels in `rect`, each decoded to `[r, g, b, a]` as stored and turned into `N` bytes by `each`. Bands
/// of rows are worked on side by side.
fn read<const N: usize>(
    picture: &Picture,
    rect: PixelRect,
    each: impl Fn([u8; 4]) -> [u8; N] + Sync,
) -> Result<Vec<[u8; N]>, Error> {
    let (w, h) = picture.upright_size();
    if !rect.fits_in(w, h) {
        return Err(Error::BadPicture("a part outside the picture".into()));
    }
    let map = picture.map()?;
    let bytes = map.as_slice();
    let stride = picture.stride() as i64;
    let walk = walk(picture.transform(), w as i64, h as i64);
    let decode = decoder(picture.format());
    let step = walk.step_x.1 * stride + walk.step_x.0 * 4;
    let row_bytes = rect.w as usize * N;
    let mut data = vec![[0u8; N]; rect.w as usize * rect.h as usize];
    par_rows(data.as_flattened_mut(), row_bytes, |first, band| {
        for (n, row) in band.chunks_exact_mut(row_bytes).enumerate() {
            let (x, y) = (i64::from(rect.x), i64::from(rect.y) + (first + n) as i64);
            let px = walk.origin.0 + x * walk.step_x.0 + y * walk.step_y.0;
            let py = walk.origin.1 + x * walk.step_x.1 + y * walk.step_y.1;
            let mut at = py * stride + px * 4;
            for out in row.as_chunks_mut::<N>().0 {
                let i = at as usize;
                let word = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
                *out = each(decode(word));
                at += step;
            }
        }
    });
    Ok(data)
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
