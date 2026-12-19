//! The magnifier: a square showing `CELLS` x `CELLS` real pixels around the pointer, each enlarged to a block of
//! one flat color (no smoothing), with the middle pixel marked. Drawn straight from the captured picture.

/// Pixels shown across and down. Odd, so one pixel is in the middle.
pub const CELLS: i32 = 15;
/// Side of the magnifier on screen, in logical pixels. A whole number of real pixels at every 1/120 scale.
pub const LOGICAL_SIDE: i32 = 120;

const FRAME: [u8; 3] = [24, 24, 24];
const RIM: [u8; 3] = [255, 255, 255];
const MARK_OUTER: [u8; 3] = [0, 0, 0];
const MARK_INNER: [u8; 3] = [255, 255, 255];

/// Sizes of the magnifier in real pixels at one scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// Width and height of the whole buffer.
    pub side: i32,
    /// Thickness of the rim and of the center mark's lines.
    pub line: i32,
    /// Side of one enlarged pixel.
    pub cell: i32,
    /// Where the grid of cells starts, from the left and top.
    pub margin: i32,
}

impl Geometry {
    pub fn new(scale: f64) -> Geometry {
        let side = (f64::from(LOGICAL_SIDE) * scale).round() as i32;
        let line = (scale.round() as i32).max(1);
        let cell = ((side - 2 * line) / CELLS).max(1);
        let margin = (side - cell * CELLS) / 2;
        Geometry {
            side,
            line,
            cell,
            margin,
        }
    }
}

/// Draws the magnifier into `out`, `side` x `side` pixels of ARGB8888 (bytes blue, green, red, alpha) with no
/// padding between rows. `pixel(x, y)` gives the color of the real pixel at (x, y) in the picture, `None`
/// outside it; `center` is the pixel in the middle.
pub fn render(
    out: &mut [u8],
    geometry: &Geometry,
    center: (i64, i64),
    pixel: impl Fn(i64, i64) -> Option<[u8; 3]>,
) {
    let Geometry {
        side,
        line,
        cell,
        margin,
    } = *geometry;
    let side_u = side as usize;
    assert!(out.len() >= side_u * side_u * 4, "buffer too small");
    let mut put = |x: i32, y: i32, c: [u8; 3]| {
        let at = (y as usize * side_u + x as usize) * 4;
        out[at..at + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
    };
    for y in 0..side {
        for x in 0..side {
            let rim = x < line || y < line || x >= side - line || y >= side - line;
            put(x, y, if rim { RIM } else { FRAME });
        }
    }
    let half = CELLS / 2;
    for j in 0..CELLS {
        for i in 0..CELLS {
            let Some(color) = pixel(
                center.0 + i64::from(i - half),
                center.1 + i64::from(j - half),
            ) else {
                continue;
            };
            let (x0, y0) = (margin + i * cell, margin + j * cell);
            for y in y0..(y0 + cell).min(side) {
                for x in x0..(x0 + cell).min(side) {
                    let edge = i == half
                        && j == half
                        && [(x - x0, y - y0), (x0 + cell - 1 - x, y0 + cell - 1 - y)]
                            .iter()
                            .any(|(a, b)| *a < 2 * line || *b < 2 * line);
                    let c = if edge {
                        let depth = (x - x0)
                            .min(y - y0)
                            .min(x0 + cell - 1 - x)
                            .min(y0 + cell - 1 - y);
                        if depth < line { MARK_OUTER } else { MARK_INNER }
                    } else {
                        color
                    };
                    put(x, y, c);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixel's color: red is x, green is y, blue is 7.
    fn gradient(x: i64, y: i64) -> Option<[u8; 3]> {
        (0..256).contains(&x).then_some(())?;
        (0..256).contains(&y).then_some(())?;
        Some([x as u8, y as u8, 7])
    }

    fn at(buf: &[u8], side: i32, x: i32, y: i32) -> [u8; 3] {
        let i = (y * side + x) as usize * 4;
        assert_eq!(buf[i + 3], 255, "opaque at {x},{y}");
        [buf[i + 2], buf[i + 1], buf[i]]
    }

    #[test]
    fn geometry_at_scale_1_1_25_and_2() {
        // side 120, line 1, cell (120-2)/15 = 7, grid 105, margin 7
        assert_eq!(
            Geometry::new(1.0),
            Geometry {
                side: 120,
                line: 1,
                cell: 7,
                margin: 7
            }
        );
        // side 150, line 1, cell (150-2)/15 = 9, grid 135, margin 7
        assert_eq!(
            Geometry::new(1.25),
            Geometry {
                side: 150,
                line: 1,
                cell: 9,
                margin: 7
            }
        );
        // side 240, line 2, cell (240-4)/15 = 15, grid 225, margin 7
        assert_eq!(
            Geometry::new(2.0),
            Geometry {
                side: 240,
                line: 2,
                cell: 15,
                margin: 7
            }
        );
    }

    #[test]
    fn each_enlarged_pixel_is_one_flat_block_of_the_right_source_pixel() {
        let g = Geometry::new(1.0);
        let mut buf = vec![0u8; 120 * 120 * 4];
        render(&mut buf, &g, (100, 50), gradient);
        // cell (0, 0) shows pixel (93, 43): x 7..13, y 7..13
        for (x, y) in [(7, 7), (13, 13), (10, 9)] {
            assert_eq!(at(&buf, 120, x, y), [93, 43, 7]);
        }
        // cell (14, 14) shows (107, 57): x 105..111
        assert_eq!(at(&buf, 120, 105, 105), [107, 57, 7]);
        assert_eq!(at(&buf, 120, 111, 111), [107, 57, 7]);
        // the next cell over to the right of cell (0, 0) shows (94, 43)
        assert_eq!(at(&buf, 120, 14, 7), [94, 43, 7]);
    }

    #[test]
    fn the_middle_pixel_is_marked_with_a_black_then_a_white_line() {
        let g = Geometry::new(1.0);
        let mut buf = vec![0u8; 120 * 120 * 4];
        render(&mut buf, &g, (100, 50), gradient);
        // middle cell: i = j = 7, x and y from 56 to 62
        assert_eq!(at(&buf, 120, 56, 56), [0, 0, 0]);
        assert_eq!(at(&buf, 120, 62, 59), [0, 0, 0]);
        assert_eq!(at(&buf, 120, 57, 57), [255, 255, 255]);
        assert_eq!(at(&buf, 120, 61, 58), [255, 255, 255]);
        assert_eq!(at(&buf, 120, 59, 59), [100, 50, 7]);
        assert_eq!(at(&buf, 120, 58, 60), [100, 50, 7]);
        // the neighbor is not marked
        assert_eq!(at(&buf, 120, 63, 59), [101, 50, 7]);
    }

    #[test]
    fn marks_and_rim_double_at_scale_2() {
        let g = Geometry::new(2.0);
        let mut buf = vec![0u8; 240 * 240 * 4];
        render(&mut buf, &g, (100, 50), gradient);
        // middle cell starts at 7 + 7 * 15 = 112; two black pixels, then two white, then the pixel
        assert_eq!(at(&buf, 240, 112, 112), [0, 0, 0]);
        assert_eq!(at(&buf, 240, 113, 120), [0, 0, 0]);
        assert_eq!(at(&buf, 240, 114, 120), [255, 255, 255]);
        assert_eq!(at(&buf, 240, 115, 120), [255, 255, 255]);
        assert_eq!(at(&buf, 240, 116, 120), [100, 50, 7]);
        // rim: two white pixels, then the dark frame
        assert_eq!(at(&buf, 240, 0, 100), [255, 255, 255]);
        assert_eq!(at(&buf, 240, 1, 100), [255, 255, 255]);
        assert_eq!(at(&buf, 240, 2, 100), FRAME);
    }

    #[test]
    fn pixels_off_the_picture_stay_frame_colored() {
        let g = Geometry::new(1.0);
        let mut buf = vec![0u8; 120 * 120 * 4];
        render(&mut buf, &g, (2, 2), gradient);
        // cell (0, 0) would be pixel (-5, -5)
        assert_eq!(at(&buf, 120, 8, 8), FRAME);
        // cell (5, 5) is pixel (0, 0)
        let x = 7 + 5 * 7 + 3;
        assert_eq!(at(&buf, 120, x, x), [0, 0, 7]);
        // cell (4, 5) is pixel (-1, 0)
        assert_eq!(at(&buf, 120, 7 + 4 * 7 + 3, x), FRAME);
    }
}
