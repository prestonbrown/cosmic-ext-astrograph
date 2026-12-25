//! Puts the pictures of several screens into one, arranged as the screens are.
//!
//! The picture uses the largest scale of any screen. A screen with a smaller scale is enlarged to it with a
//! Catmull-Rom filter, so every screen has the size the user sees it at. Areas no screen covers are transparent.

use crate::capture::Image;
use crate::geometry::Rect;

/// One screen's upright 8-bit RGB picture and where it sits.
pub struct Part<'a> {
    pub image: &'a Image,
    /// Position and size in logical coordinates, as the compositor reports them.
    pub logical: Rect,
    /// Picture pixels per logical pixel.
    pub scale: f64,
}

/// A screen's rectangle in the combined picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    /// The largest scale of any screen.
    pub scale: f64,
    pub slots: Vec<Slot>,
    /// Whether the slots leave no pixel of the picture empty.
    pub covered: bool,
}

/// Where each screen goes. `sizes` are the pictures' upright sizes; a screen with the largest scale keeps its
/// own size exactly, the others are enlarged by the ratio of the scales. Positions are the logical offsets from
/// the top left of all screens, times the largest scale, rounded.
pub fn layout(logical: &[Rect], scales: &[f64], sizes: &[(u32, u32)]) -> Option<Layout> {
    if logical.is_empty() || logical.len() != scales.len() || logical.len() != sizes.len() {
        return None;
    }
    let top = scales.iter().copied().fold(f64::MIN, f64::max);
    let left = logical.iter().map(|r| r.x).fold(f64::MAX, f64::min);
    let up = logical.iter().map(|r| r.y).fold(f64::MAX, f64::min);
    let slots: Vec<Slot> = (0..logical.len())
        .map(|i| {
            let grow = top / scales[i];
            let size = |n: u32| {
                if grow == 1.0 {
                    n
                } else {
                    ((n as f64 * grow).round() as u32).max(1)
                }
            };
            Slot {
                x: ((logical[i].x - left) * top).round() as u32,
                y: ((logical[i].y - up) * top).round() as u32,
                w: size(sizes[i].0),
                h: size(sizes[i].1),
            }
        })
        .collect();
    let slots = snap_neighbors(slots);
    let width = slots.iter().map(|s| s.x + s.w).max()?;
    let height = slots.iter().map(|s| s.y + s.h).max()?;
    let covered = covers(&slots, width, height);
    Some(Layout {
        width,
        height,
        scale: top,
        slots,
        covered,
    })
}

/// Moves a slot whose edge is one pixel from the facing edge of a slot beside it onto that edge. Positions come
/// from rounded logical numbers and widths from real pixels, so at a fractional scale neighbors can be a pixel
/// apart (a seam) or a pixel overlapped. A real gap is more than one pixel and stays.
fn snap_neighbors(mut slots: Vec<Slot>) -> Vec<Slot> {
    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by_key(|&i| (slots[i].x, slots[i].y));
    for &i in &order {
        for &j in &order {
            if i == j {
                continue;
            }
            let (a, b) = (slots[i], slots[j]);
            let rows = a.y < b.y + b.h && b.y < a.y + a.h;
            let columns = a.x < b.x + b.w && b.x < a.x + a.w;
            // `a` starts one pixel off where `b` ends.
            let end = b.x + b.w;
            if rows && a.x.abs_diff(end) == 1 {
                slots[i].x = end;
            }
            let end = b.y + b.h;
            if columns && a.y.abs_diff(end) == 1 {
                slots[i].y = end;
            }
        }
    }
    slots
}

/// Whether every pixel of a `width` x `height` picture is inside a slot. The slot edges cut the picture into
/// cells that are each inside a slot or not at all.
fn covers(slots: &[Slot], width: u32, height: u32) -> bool {
    let mut xs = vec![0, width];
    let mut ys = vec![0, height];
    for s in slots {
        xs.extend([s.x, s.x + s.w]);
        ys.extend([s.y, s.y + s.h]);
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    xs.windows(2).all(|x| {
        ys.windows(2).all(|y| {
            slots
                .iter()
                .any(|s| s.x <= x[0] && x[1] <= s.x + s.w && s.y <= y[0] && y[1] <= s.y + s.h)
        })
    })
}

/// The screens as one RGB picture, or RGBA when some area is not covered. `None` for no screens or pictures that
/// are not RGB.
pub fn compose(parts: &[Part]) -> Option<Image> {
    if parts.iter().any(|p| p.image.channels != 3) {
        return None;
    }
    let logical: Vec<Rect> = parts.iter().map(|p| p.logical).collect();
    let scales: Vec<f64> = parts.iter().map(|p| p.scale).collect();
    let sizes: Vec<(u32, u32)> = parts
        .iter()
        .map(|p| (p.image.width, p.image.height))
        .collect();
    let laid = layout(&logical, &scales, &sizes)?;
    let enlarged: Vec<Option<Vec<u8>>> = parts
        .iter()
        .zip(&laid.slots)
        .map(|(p, slot)| {
            let same = (p.image.width, p.image.height) == (slot.w, slot.h);
            (!same).then(|| {
                resize(
                    &p.image.data,
                    (p.image.width as usize, p.image.height as usize),
                    3,
                    (slot.w as usize, slot.h as usize),
                )
            })
        })
        .collect();
    let channels = if laid.covered { 3 } else { 4 };
    let (w, h) = (laid.width as usize, laid.height as usize);
    let mut data = vec![0u8; w * h * channels];
    par_rows(&mut data, w * channels, |first, band| {
        for (i, row) in band.chunks_exact_mut(w * channels).enumerate() {
            let y = first + i;
            for (slot, (part, big)) in laid.slots.iter().zip(parts.iter().zip(&enlarged)) {
                let (top, sw) = (slot.y as usize, slot.w as usize);
                if y < top || y >= top + slot.h as usize {
                    continue;
                }
                let pixels: &[u8] = big.as_deref().unwrap_or(&part.image.data);
                let from = &pixels[(y - top) * sw * 3..(y - top + 1) * sw * 3];
                let to = &mut row[slot.x as usize * channels..(slot.x as usize + sw) * channels];
                if channels == 3 {
                    to.copy_from_slice(from);
                } else {
                    for (dst, src) in to.chunks_exact_mut(4).zip(from.chunks_exact(3)) {
                        dst[..3].copy_from_slice(src);
                        dst[3] = 255;
                    }
                }
            }
        }
    });
    Some(Image {
        width: laid.width,
        height: laid.height,
        channels: channels as u8,
        data,
    })
}

/// Runs `work(first_row, rows)` on bands of whole rows of `data`, side by side.
pub(crate) fn par_rows(data: &mut [u8], row_bytes: usize, work: impl Fn(usize, &mut [u8]) + Sync) {
    let rows = data.len() / row_bytes.max(1);
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(8)
        .min(rows.max(1));
    let per = rows.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (n, band) in data.chunks_mut(per * row_bytes.max(1)).enumerate() {
            let work = &work;
            scope.spawn(move || work(n * per, band));
        }
    });
}

/// Catmull-Rom, the cubic that passes through the samples.
fn kernel(x: f32) -> f32 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

/// The inputs and weights of every output position, `per` of each in a row. Inputs outside the picture are
/// replaced by the nearest edge sample; the weights of one output add up to one.
struct Taps {
    per: usize,
    inputs: Vec<u32>,
    weights: Vec<f32>,
}

fn taps(src: usize, dst: usize) -> Taps {
    let step = src as f32 / dst as f32;
    let reach = step.max(1.0);
    let per = (4.0 * reach).ceil() as usize + 1;
    let mut inputs = Vec::with_capacity(dst * per);
    let mut weights = Vec::with_capacity(dst * per);
    for i in 0..dst {
        let center = (i as f32 + 0.5) * step;
        let first = (center - 2.0 * reach - 0.5).ceil() as i64;
        let row: Vec<f32> = (0..per as i64)
            .map(|k| kernel(((first + k) as f32 + 0.5 - center) / reach))
            .collect();
        let total: f32 = row.iter().sum();
        for (k, w) in row.iter().enumerate() {
            inputs.push((first + k as i64).clamp(0, src as i64 - 1) as u32);
            weights.push(w / total);
        }
    }
    Taps {
        per,
        inputs,
        weights,
    }
}

/// `src`, `size.0` x `size.1` pixels of `channels` bytes, as `to.0` x `to.1` pixels. Across first, then down; the
/// bands of rows are worked on side by side.
pub fn resize(src: &[u8], size: (usize, usize), channels: usize, to: (usize, usize)) -> Vec<u8> {
    let ((sw, sh), (dw, dh)) = (size, to);
    let xs = taps(sw, dw);
    let ys = taps(sh, dh);
    let mut across = vec![0u8; dw * sh * channels];
    par_rows(&mut across, dw * channels, |first, band| {
        for (i, out) in band.chunks_exact_mut(dw * channels).enumerate() {
            let row = &src[(first + i) * sw * channels..(first + i + 1) * sw * channels];
            for (x, px) in out.chunks_exact_mut(channels).enumerate() {
                let at = x * xs.per;
                let (inputs, weights) = (&xs.inputs[at..at + xs.per], &xs.weights[at..at + xs.per]);
                for (c, byte) in px.iter_mut().enumerate() {
                    let acc: f32 = inputs
                        .iter()
                        .zip(weights)
                        .map(|(j, w)| f32::from(row[*j as usize * channels + c]) * w)
                        .sum();
                    *byte = acc.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    });
    let row_bytes = dw * channels;
    let mut data = vec![0u8; row_bytes * dh];
    par_rows(&mut data, row_bytes, |first, band| {
        let mut acc = vec![0f32; row_bytes];
        for (i, out) in band.chunks_exact_mut(row_bytes).enumerate() {
            let at = (first + i) * ys.per;
            acc.iter_mut().for_each(|a| *a = 0.0);
            for (j, w) in ys.inputs[at..at + ys.per]
                .iter()
                .zip(&ys.weights[at..at + ys.per])
            {
                let row = &across[*j as usize * row_bytes..(*j as usize + 1) * row_bytes];
                for (a, v) in acc.iter_mut().zip(row) {
                    *a += f32::from(*v) * w;
                }
            }
            for (byte, a) in out.iter_mut().zip(&acc) {
                *byte = a.round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    data
}

/// Single pixels of a 4-channel picture at another size, for when few are needed. The same filter as [`resize`].
pub(crate) struct Resizer<'a> {
    src: &'a [u8],
    row_bytes: usize,
    xs: Taps,
    ys: Taps,
}

impl<'a> Resizer<'a> {
    pub fn new(src: &'a [u8], size: (usize, usize), to: (usize, usize)) -> Resizer<'a> {
        Resizer {
            src,
            row_bytes: size.0 * 4,
            xs: taps(size.0, to.0),
            ys: taps(size.1, to.1),
        }
    }

    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let (x, y) = (x * self.xs.per, y * self.ys.per);
        let mut acc = [0f32; 4];
        for (j, down) in self.ys.inputs[y..y + self.ys.per]
            .iter()
            .zip(&self.ys.weights[y..y + self.ys.per])
        {
            let row = &self.src[*j as usize * self.row_bytes..][..self.row_bytes];
            for (i, across) in self.xs.inputs[x..x + self.xs.per]
                .iter()
                .zip(&self.xs.weights[x..x + self.xs.per])
            {
                let px = &row[*i as usize * 4..][..4];
                for (a, v) in acc.iter_mut().zip(px) {
                    *a += f32::from(*v) * down * across;
                }
            }
        }
        acc.map(|a| a.round().clamp(0.0, 255.0) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn slot(x: u32, y: u32, w: u32, h: u32) -> Slot {
        Slot { x, y, w, h }
    }

    #[test]
    fn neighbors_at_a_fractional_scale_meet_exactly_whichever_way_the_compositor_rounds() {
        // Two 2560 x 1440 screens at 150%: 1706.67 logical pixels wide, reported as 1707 or as 1706.
        for reported in [1707.0, 1706.0] {
            let l = layout(
                &[
                    r(0.0, 0.0, reported, 960.0),
                    r(reported, 0.0, reported, 960.0),
                ],
                &[1.5, 1.5],
                &[(2560, 1440), (2560, 1440)],
            )
            .unwrap();
            assert_eq!(
                l.slots,
                [slot(0, 0, 2560, 1440), slot(2560, 0, 2560, 1440)],
                "{reported}"
            );
            assert_eq!((l.width, l.height), (5120, 1440));
            assert!(l.covered, "no seam at {reported}");
        }
    }

    #[test]
    fn a_real_gap_between_screens_is_kept() {
        let l = layout(
            &[r(0.0, 0.0, 1000.0, 500.0), r(1010.0, 0.0, 1000.0, 500.0)],
            &[1.0, 1.0],
            &[(1000, 500), (1000, 500)],
        )
        .unwrap();
        assert_eq!(l.slots[1], slot(1010, 0, 1000, 500));
        assert!(!l.covered);
    }

    #[test]
    fn two_screens_side_by_side_leave_the_gap_under_the_shorter_one() {
        let l = layout(
            &[r(0.0, 0.0, 3440.0, 1440.0), r(3440.0, 0.0, 1920.0, 1080.0)],
            &[1.0, 1.0],
            &[(3440, 1440), (1920, 1080)],
        )
        .unwrap();
        assert_eq!((l.width, l.height), (5360, 1440));
        assert_eq!(l.slots, [slot(0, 0, 3440, 1440), slot(3440, 0, 1920, 1080)]);
        assert!(!l.covered);
    }

    #[test]
    fn screens_stacked_with_the_same_width_cover_everything() {
        let l = layout(
            &[r(0.0, 0.0, 2560.0, 1440.0), r(0.0, 1440.0, 2560.0, 1440.0)],
            &[1.0, 1.0],
            &[(2560, 1440), (2560, 1440)],
        )
        .unwrap();
        assert_eq!((l.width, l.height), (2560, 2880));
        assert_eq!(l.slots[1], slot(0, 1440, 2560, 1440));
        assert!(l.covered);
    }

    #[test]
    fn an_offset_screen_leaves_a_gap_above_and_below() {
        let l = layout(
            &[
                r(0.0, 0.0, 1920.0, 1080.0),
                r(1920.0, 200.0, 1920.0, 1080.0),
            ],
            &[1.0, 1.0],
            &[(1920, 1080), (1920, 1080)],
        )
        .unwrap();
        assert_eq!((l.width, l.height), (3840, 1280));
        assert_eq!(l.slots[1], slot(1920, 200, 1920, 1080));
        assert!(!l.covered);
    }

    #[test]
    fn negative_positions_move_so_the_top_left_screen_starts_at_zero() {
        let l = layout(
            &[
                r(-1920.0, 0.0, 1920.0, 1080.0),
                r(0.0, -300.0, 2560.0, 1440.0),
            ],
            &[1.0, 1.0],
            &[(1920, 1080), (2560, 1440)],
        )
        .unwrap();
        assert_eq!(
            l.slots,
            [slot(0, 300, 1920, 1080), slot(1920, 0, 2560, 1440)]
        );
        assert_eq!((l.width, l.height), (4480, 1440));
    }

    #[test]
    fn a_screen_with_a_smaller_scale_is_enlarged_to_the_largest_scale() {
        // 3440x1440 at scale 1 beside 5120x2160 at scale 1.25 (4096x1728 logical).
        let l = layout(
            &[r(0.0, 0.0, 3440.0, 1440.0), r(3440.0, 0.0, 4096.0, 1728.0)],
            &[1.0, 1.25],
            &[(3440, 1440), (5120, 2160)],
        )
        .unwrap();
        assert_eq!(l.scale, 1.25);
        assert_eq!(l.slots, [slot(0, 0, 4300, 1800), slot(4300, 0, 5120, 2160)]);
        assert_eq!((l.width, l.height), (9420, 2160));
        assert!(!l.covered);
    }

    #[test]
    fn a_rotated_screen_is_laid_out_by_its_upright_size() {
        // A 1920x1080 screen and a portrait one whose upright picture is 1440x2560.
        let l = layout(
            &[r(0.0, 0.0, 1920.0, 1080.0), r(1920.0, 0.0, 1440.0, 2560.0)],
            &[1.0, 1.0],
            &[(1920, 1080), (1440, 2560)],
        )
        .unwrap();
        assert_eq!(l.slots, [slot(0, 0, 1920, 1080), slot(1920, 0, 1440, 2560)]);
        assert_eq!((l.width, l.height), (3360, 2560));
    }

    #[test]
    fn a_fractional_position_rounds_after_the_scale_is_applied() {
        // 101 * 1.25 = 126.25 -> 126.
        let l = layout(
            &[r(0.0, 0.0, 101.0, 10.0), r(101.0, 0.0, 10.0, 10.0)],
            &[1.25, 1.25],
            &[(126, 13), (13, 13)],
        )
        .unwrap();
        assert_eq!(l.slots[1].x, 126);
    }

    #[test]
    fn one_screen_is_its_own_picture() {
        let l = layout(&[r(0.0, 0.0, 6.0, 4.0)], &[1.0], &[(6, 4)]).unwrap();
        assert_eq!((l.width, l.height, l.covered), (6, 4, true));
        assert_eq!(layout(&[], &[], &[]), None);
    }

    #[test]
    fn four_screens_around_a_hole_are_not_covered() {
        // Cells touch only at the corner of the middle: a 2x2 grid with the lower right missing.
        let l = layout(
            &[
                r(0.0, 0.0, 4.0, 4.0),
                r(4.0, 0.0, 4.0, 4.0),
                r(0.0, 4.0, 4.0, 4.0),
            ],
            &[1.0; 3],
            &[(4, 4); 3],
        )
        .unwrap();
        assert!(!l.covered);
    }

    #[test]
    fn enlarging_follows_catmull_rom_with_the_edges_held() {
        // Hand-worked: output 1 is 100 * (0.2265625 - 0.0234375) = 20.3; the weights outside the picture land on
        // the edge samples. The left end overshoots below 0 and is clamped; the right end is 100 + 7.03 = 107.
        let out = resize(&[0, 100], (2, 1), 1, (4, 1));
        assert_eq!(out, [0, 20, 80, 107]);
    }

    #[test]
    fn enlarging_keeps_a_flat_color_and_every_channel_apart() {
        let src: Vec<u8> = (0..6).flat_map(|_| [10, 130, 250]).collect();
        let out = resize(&src, (3, 2), 3, (5, 4));
        assert_eq!(out.len(), 5 * 4 * 3);
        assert!(out.chunks_exact(3).all(|p| p == [10, 130, 250]));
    }

    fn rgb(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Image {
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&f(x, y));
            }
        }
        Image {
            width: w,
            height: h,
            channels: 3,
            data,
        }
    }

    #[test]
    fn a_gap_is_transparent_and_the_screens_keep_their_pixels() {
        let a = rgb(2, 2, |x, y| [10 + x as u8, 20 + y as u8, 30]);
        let b = rgb(2, 1, |x, _| [100 + x as u8, 0, 0]);
        let out = compose(&[
            Part {
                image: &a,
                logical: r(0.0, 0.0, 2.0, 2.0),
                scale: 1.0,
            },
            Part {
                image: &b,
                logical: r(2.0, 0.0, 2.0, 1.0),
                scale: 1.0,
            },
        ])
        .unwrap();
        assert_eq!((out.width, out.height, out.channels), (4, 2, 4));
        #[rustfmt::skip]
        let want = [
            10, 20, 30, 255,  11, 20, 30, 255,  100, 0, 0, 255,  101, 0, 0, 255,
            10, 21, 30, 255,  11, 21, 30, 255,    0, 0, 0,   0,    0, 0, 0,   0,
        ];
        assert_eq!(out.data, want);
    }

    #[test]
    fn screens_that_cover_everything_stay_rgb() {
        let a = rgb(2, 1, |_, _| [1, 2, 3]);
        let b = rgb(2, 1, |_, _| [4, 5, 6]);
        let out = compose(&[
            Part {
                image: &a,
                logical: r(0.0, 0.0, 2.0, 1.0),
                scale: 1.0,
            },
            Part {
                image: &b,
                logical: r(0.0, 1.0, 2.0, 1.0),
                scale: 1.0,
            },
        ])
        .unwrap();
        assert_eq!((out.width, out.height, out.channels), (2, 2, 3));
        assert_eq!(out.data, [1, 2, 3, 1, 2, 3, 4, 5, 6, 4, 5, 6]);
    }

    #[test]
    fn a_screen_of_a_smaller_scale_is_enlarged_in_place() {
        // A flat 2x2 at scale 1 beside a flat 5x2 at scale 2.5: the first grows to 5x5... the picture is as wide
        // as both and the first screen's flat color fills its slot.
        let a = rgb(2, 2, |_, _| [50, 60, 70]);
        let b = rgb(5, 5, |_, _| [200, 0, 0]);
        let out = compose(&[
            Part {
                image: &a,
                logical: r(0.0, 0.0, 2.0, 2.0),
                scale: 1.0,
            },
            Part {
                image: &b,
                logical: r(2.0, 0.0, 2.0, 2.0),
                scale: 2.5,
            },
        ])
        .unwrap();
        // 2 * 2.5 = 5 wide and 5 high: the two slots tile 10 x 5.
        assert_eq!((out.width, out.height, out.channels), (10, 5, 3));
        let px = |x: usize, y: usize| out.data[(y * 10 + x) * 3..][..3].to_vec();
        assert_eq!(px(0, 0), [50, 60, 70]);
        assert_eq!(px(4, 4), [50, 60, 70]);
        assert_eq!(px(5, 0), [200, 0, 0]);
        assert_eq!(px(9, 4), [200, 0, 0]);
    }

    #[test]
    fn pictures_with_alpha_are_refused() {
        let a = Image {
            width: 1,
            height: 1,
            channels: 4,
            data: vec![0; 4],
        };
        assert!(
            compose(&[Part {
                image: &a,
                logical: r(0.0, 0.0, 1.0, 1.0),
                scale: 1.0,
            }])
            .is_none()
        );
    }
}
