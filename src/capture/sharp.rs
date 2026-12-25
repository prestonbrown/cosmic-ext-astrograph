//! A window's picture at the screen's real pixels.
//!
//! The compositor draws a window's own picture at one pixel per logical pixel, whatever the scale of its screen.
//! The real pixels exist only in the picture of the screen, which also shows whatever covers the window. So the
//! two are compared, one cell (a pixel of the window's own picture) at a time: where the screen shows the same as
//! the window, its pixels are taken. The rest, which is covered, off the screen or see-through, comes from the
//! window's own picture, enlarged.

use super::convert::premultiplied;
use super::{Error, Picture, PixelFormat, Transform};
use crate::compose::{Resizer, par_rows};
use crate::geometry::{PixelRect, Rect};

/// Two channel values this close count as the same. Rounding and the compositor's scaling filter stay below it on
/// smooth areas.
const TOLERANCE: u8 = 8;

/// Cells this close to one that differs are not taken from the screen either, so the edge of something that
/// covers the window leaves no fringe.
const MARGIN: usize = 2;

type Rgba = [u8; 4];

/// A window's rectangle in a screen's real pixels. The compositor rounds each edge by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Placed {
    pub x: i64,
    pub y: i64,
    pub w: u32,
    pub h: u32,
}

impl Placed {
    /// `rect` in the screen's logical coordinates, at `scale` real pixels per logical pixel.
    pub fn new(rect: &Rect, scale: f64) -> Placed {
        let edge = |v: f64| (v * scale).round() as i64;
        let (x, y) = (edge(rect.x), edge(rect.y));
        Placed {
            x,
            y,
            w: (edge(rect.right()) - x).max(1) as u32,
            h: (edge(rect.bottom()) - y).max(1) as u32,
        }
    }
}

/// A screen's picture and where the window is on it.
pub(super) struct View<'a> {
    /// The screen without the pointer, to compare.
    pub plain: &'a Picture,
    /// The screen as it is to be saved, with the pointer if that is wanted.
    pub shown: &'a Picture,
    pub at: (i64, i64),
}

/// The part of the window that is on a screen, in the pixels of the result.
struct Piece {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    plain: Vec<Rgba>,
    /// `None` when it is the same picture as `plain`.
    shown: Option<Vec<Rgba>>,
}

/// The window at `size` pixels. `plain` is its own picture without the pointer and `shown` the one to save. Also
/// says which share of it came from the screens, 0 to 1.
pub(super) fn sharpen(
    plain: &Picture,
    shown: &Picture,
    size: (u32, u32),
    views: &[View],
) -> Result<(Picture, f64), Error> {
    let (w, h) = plain.upright_size();
    let (w, h) = (w as usize, h as usize);
    let (big_w, big_h) = (size.0 as usize, size.1 as usize);
    let own = premultiplied(plain, whole(plain))?;
    let columns = Cells::new(w, big_w);
    let rows = Cells::new(h, big_h);

    let mut pieces = Vec::new();
    for view in views {
        pieces.extend(piece(view, size)?);
    }
    // For each cell, the piece that shows it, counted from 1. 0 is none.
    let mut from = vec![0u8; w * h];
    for (n, piece) in pieces.iter().enumerate().take(usize::from(u8::MAX)) {
        for (cell, seen) in from
            .iter_mut()
            .zip(visible(&own, (w, h), piece, &columns, &rows))
        {
            if *cell == 0 && seen {
                *cell = n as u8 + 1;
            }
        }
    }

    let taken = from.iter().filter(|p| **p > 0).count();
    let own = if std::ptr::eq(plain, shown) || taken == from.len() {
        own
    } else {
        premultiplied(shown, whole(shown))?
    };
    let enlarged = Resizer::new(own.as_flattened(), (w, h), (big_w, big_h));
    let picture = Picture::filled(
        size.0,
        size.1,
        if plain.format().has_alpha() {
            PixelFormat::Argb8888
        } else {
            PixelFormat::Xrgb8888
        },
        Transform::Normal,
        |bytes| {
            par_rows(bytes, big_w * 4, |first, band| {
                for (i, line) in band.chunks_exact_mut(big_w * 4).enumerate() {
                    let y = first + i;
                    let cells = &from[rows.of[y] * w..(rows.of[y] + 1) * w];
                    for (x, out) in line.chunks_exact_mut(4).enumerate() {
                        let [r, g, b, a] = match cells[columns.of[x]] {
                            0 => {
                                let [r, g, b, a] = enlarged.pixel(x, y);
                                // The filter overshoots at edges; a premultiplied color is never above its alpha.
                                [r.min(a), g.min(a), b.min(a), a]
                            }
                            n => {
                                let p = &pieces[usize::from(n) - 1];
                                let [r, g, b, _] =
                                    p.shown.as_ref().unwrap_or(&p.plain)[(y - p.y) * p.w + x - p.x];
                                [r, g, b, 255]
                            }
                        };
                        out.copy_from_slice(&[b, g, r, a]);
                    }
                }
            });
        },
    )?;
    Ok((picture, taken as f64 / from.len() as f64))
}

fn whole(picture: &Picture) -> PixelRect {
    let (w, h) = picture.upright_size();
    PixelRect::new(0, 0, w, h)
}

/// The part of the window on this view's screen, or nothing when it is not there.
fn piece(view: &View, size: (u32, u32)) -> Result<Option<Piece>, Error> {
    let (screen_w, screen_h) = view.plain.upright_size();
    let span = |at: i64, len: u32, screen: u32| {
        let start = at.clamp(0, i64::from(screen));
        let end = (at + i64::from(len)).clamp(start, i64::from(screen));
        (start as u32, (end - start) as u32)
    };
    let (x, w) = span(view.at.0, size.0, screen_w);
    let (y, h) = span(view.at.1, size.1, screen_h);
    if w == 0 || h == 0 || view.shown.upright_size() != (screen_w, screen_h) {
        return Ok(None);
    }
    let rect = PixelRect::new(x, y, w, h);
    Ok(Some(Piece {
        x: (i64::from(x) - view.at.0) as usize,
        y: (i64::from(y) - view.at.1) as usize,
        w: w as usize,
        h: h as usize,
        plain: premultiplied(view.plain, rect)?,
        shown: if std::ptr::eq(view.plain, view.shown) {
            None
        } else {
            Some(premultiplied(view.shown, rect)?)
        },
    }))
}

/// How the real pixels along one axis fall into cells.
struct Cells {
    /// The cell of each real pixel, by the pixel's center.
    of: Vec<usize>,
    /// For each cell the real pixels it touches, first and end.
    span: Vec<(usize, usize)>,
}

impl Cells {
    fn new(cells: usize, pixels: usize) -> Cells {
        Cells {
            of: (0..pixels)
                .map(|x| ((2 * x + 1) * cells / (2 * pixels)).min(cells - 1))
                .collect(),
            span: (0..cells)
                .map(|i| {
                    let first = i * pixels / cells;
                    (first, ((i + 1) * pixels).div_ceil(cells).max(first + 1))
                })
                .collect(),
        }
    }
}

/// Which cells the piece shows as they are in `own`.
fn visible(
    own: &[Rgba],
    (w, h): (usize, usize),
    piece: &Piece,
    columns: &Cells,
    rows: &Cells,
) -> Vec<bool> {
    /// The cell is not on this screen, or is see-through. Says nothing about its neighbors.
    const AWAY: u8 = 0;
    const SAME: u8 = 1;
    const DIFFERS: u8 = 2;
    let mut state = vec![AWAY; w * h];
    par_rows(&mut state, w, |first, band| {
        for (n, line) in band.chunks_exact_mut(w).enumerate() {
            let j = first + n;
            let (top, end) = rows.span[j];
            if top < piece.y || end > piece.y + piece.h {
                continue;
            }
            for (i, cell) in line.iter_mut().enumerate() {
                let (left, right) = columns.span[i];
                if left < piece.x || right > piece.x + piece.w || own[j * w + i][3] != 255 {
                    continue;
                }
                let area = (
                    left - piece.x,
                    top - piece.y,
                    right - piece.x,
                    end - piece.y,
                );
                *cell = if same(own, (w, h), (i, j), piece, area) {
                    SAME
                } else {
                    DIFFERS
                };
            }
        }
    });
    let mut seen: Vec<bool> = state.iter().map(|s| *s == SAME).collect();
    for (at, _) in state.iter().enumerate().filter(|(_, s)| **s == DIFFERS) {
        let (i, j) = (at % w, at / w);
        for y in j.saturating_sub(MARGIN)..(j + MARGIN + 1).min(h) {
            seen[y * w + i.saturating_sub(MARGIN)..y * w + (i + MARGIN + 1).min(w)].fill(false);
        }
    }
    seen
}

/// Whether the real pixels in `area` (left, top, right, bottom) of the piece can be what cell (i, j) of the
/// window's own picture was drawn from. How exactly the compositor filtered them is not known: the cell must lie
/// within the values of the real pixels around it, and their mean within the values of the cells around it.
fn same(
    own: &[Rgba],
    (w, h): (usize, usize),
    (i, j): (usize, usize),
    piece: &Piece,
    (left, top, right, bottom): (usize, usize, usize, usize),
) -> bool {
    let cell = own[j * w + i];
    let mut sum = [0u32; 3];
    for y in top..bottom {
        for px in &piece.plain[y * piece.w + left..y * piece.w + right] {
            for c in 0..3 {
                sum[c] += u32::from(px[c]);
            }
        }
    }
    let count = ((right - left) * (bottom - top)) as u32;
    let mean = sum.map(|s| ((s + count / 2) / count) as u8);
    if (0..3).all(|c| mean[c].abs_diff(cell[c]) <= TOLERANCE) {
        return true;
    }
    let within =
        |values: &[Rgba], stride: usize, area: (usize, usize, usize, usize), v: [u8; 3]| {
            let (mut low, mut high) = ([255u8; 3], [0u8; 3]);
            for y in area.1..area.3 {
                for px in &values[y * stride + area.0..y * stride + area.2] {
                    for c in 0..3 {
                        low[c] = low[c].min(px[c]);
                        high[c] = high[c].max(px[c]);
                    }
                }
            }
            (0..3).all(|c| {
                v[c] >= low[c].saturating_sub(TOLERANCE)
                    && v[c] <= high[c].saturating_add(TOLERANCE)
            })
        };
    let around = (
        left.saturating_sub(1),
        top.saturating_sub(1),
        (right + 1).min(piece.w),
        (bottom + 1).min(piece.h),
    );
    let cells = (
        i.saturating_sub(1),
        j.saturating_sub(1),
        (i + 2).min(w),
        (j + 2).min(h),
    );
    within(&piece.plain, piece.w, around, [cell[0], cell[1], cell[2]])
        && within(own, w, cells, mean)
}

#[cfg(test)]
#[path = "sharp_tests.rs"]
mod tests;
