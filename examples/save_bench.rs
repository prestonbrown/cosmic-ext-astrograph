//! Times `save_png` on full-screen RGB and RGBA pictures: `cargo run --release --example save_bench`.
//! Writes into a scratch folder under the system temp dir and removes it afterwards.

use std::time::Instant;

use chrono::NaiveDate;
use cosmic_ext_astrograph::geometry::PixelRect;
use cosmic_ext_astrograph::save::{Pixels, save_png};

fn noise(w: usize, h: usize) -> Vec<u8> {
    let mut x: u64 = 0x2545F4914F6CDD1D;
    (0..w * h * 3)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// Flat panels, a gradient strip, window borders and text-like stripes.
fn desktop(w: usize, h: usize) -> Vec<u8> {
    let mut d = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let mut c = [32u8, 34, 40];
            if y < h / 30 {
                c = [24, 24, 28];
            } else if x > w / 8 && x < w * 7 / 8 && y > h / 8 && y < h * 7 / 8 {
                c = [245, 245, 247];
                let (lx, ly) = (x - w / 8, y - h / 8);
                if ly % 40 < 14 && lx % 90 < 70 && lx > 60 && ly > 60 {
                    c = [60, 60, 70];
                }
                if x == w / 8 + 1 || y == h / 8 + 1 {
                    c = [200, 200, 205];
                }
            } else if y > h * 7 / 8 {
                let g = (x * 255 / w) as u8;
                c = [g, 90, 255 - g];
            }
            d[(y * w + x) * 3..][..3].copy_from_slice(&c);
        }
    }
    d
}

fn main() {
    let dir = std::env::temp_dir().join(format!("astrograph-save-bench-{}", std::process::id()));
    let time = NaiveDate::from_ymd_opt(2026, 12, 18)
        .unwrap()
        .and_hms_opt(20, 42, 10)
        .unwrap();
    for (w, h) in [(3440usize, 1440usize), (5120, 2160)] {
        for (name, data) in [("noise", noise(w, h)), ("desktop", desktop(w, h))] {
            let rgba: Vec<u8> = data
                .chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect();
            let rect = PixelRect::new(0, 0, w as u32, h as u32);
            for (label, pixels) in [
                (
                    "rgb ",
                    Pixels {
                        width: w as u32,
                        height: h as u32,
                        channels: 3,
                        data: &data,
                    },
                ),
                (
                    "rgba",
                    Pixels {
                        width: w as u32,
                        height: h as u32,
                        channels: 4,
                        data: &rgba,
                    },
                ),
            ] {
                let mut ms = Vec::new();
                let mut bytes = 0;
                for _ in 0..8 {
                    let t = Instant::now();
                    let saved = save_png(pixels, rect, &dir, &time).unwrap();
                    ms.push(t.elapsed().as_secs_f64() * 1000.0);
                    bytes = saved.png.len();
                }
                ms.sort_by(f64::total_cmp);
                println!(
                    "{w}x{h} {name} {label}: median {:.0} ms, worst {:.0} ms, {} KiB",
                    ms[ms.len() / 2],
                    ms[ms.len() - 1],
                    bytes / 1024
                );
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
