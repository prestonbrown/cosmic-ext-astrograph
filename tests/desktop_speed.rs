//! Time from two captured screen buffers to the encoded desktop picture, for a 3440x1440 screen at scale 1 beside
//! a 5120x2160 screen at scale 1.25. The pictures are made up (a hash, the worst case for PNG). Run by
//! `tools/speed-gate.sh`; needs no compositor.

use std::time::Instant;

use cosmic_ext_astrograph::capture::{Picture, PixelFormat, Transform, to_rgb};
use cosmic_ext_astrograph::compose::{Part, compose};
use cosmic_ext_astrograph::geometry::{PixelRect, Rect};
use cosmic_ext_astrograph::save::encode_png;

fn noise(w: u32, h: u32, seed: u32) -> Picture {
    let mut bytes = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        for x in 0..w {
            let mut v = seed ^ x.wrapping_mul(0x85EB_CA6B) ^ y.wrapping_mul(0xC2B2_AE35);
            v ^= v >> 15;
            v = v.wrapping_mul(0x2C1B_3C6D);
            v ^= v >> 12;
            bytes.extend_from_slice(&[v as u8, (v >> 8) as u8, (v >> 16) as u8, 255]);
        }
    }
    Picture::from_bytes(
        &bytes,
        w,
        h,
        w * 4,
        PixelFormat::Xrgb8888,
        Transform::Normal,
    )
    .unwrap()
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() as f64 * p).ceil() as usize).clamp(1, sorted.len()) - 1]
}

#[test]
#[ignore = "timing: tools/speed-gate.sh"]
fn timing_desktop_from_two_buffers_to_encoded_picture() {
    let (a, b) = (noise(3440, 1440, 1), noise(5120, 2160, 2));
    let logical = [
        Rect::new(0.0, 0.0, 3440.0, 1440.0),
        Rect::new(3440.0, 0.0, 4096.0, 1728.0),
    ];
    let mut total = Vec::new();
    let (mut convert, mut arrange, mut encode) = (0.0, 0.0, 0.0);
    for _ in 0..20 {
        let t0 = Instant::now();
        let images = std::thread::scope(|s| {
            let jobs = [&a, &b].map(|p| s.spawn(|| to_rgb(p).unwrap()));
            jobs.map(|j| j.join().unwrap())
        });
        let t1 = Instant::now();
        let parts = [
            Part {
                image: &images[0],
                logical: logical[0],
                scale: 1.0,
            },
            Part {
                image: &images[1],
                logical: logical[1],
                scale: 1.25,
            },
        ];
        let out = compose(&parts).unwrap();
        let t2 = Instant::now();
        let png = encode_png(&out, PixelRect::new(0, 0, out.width, out.height)).unwrap();
        let t3 = Instant::now();
        assert_eq!((out.width, out.height, out.channels), (9420, 2160, 4));
        assert!(png.len() > 1 << 20);
        convert = t1.duration_since(t0).as_secs_f64() * 1000.0;
        arrange = t2.duration_since(t1).as_secs_f64() * 1000.0;
        encode = t3.duration_since(t2).as_secs_f64() * 1000.0;
        total.push(t3.duration_since(t0).as_secs_f64() * 1000.0);
    }
    total.sort_by(f64::total_cmp);
    println!(
        "TIMING desktop 3440x1440@1 + 5120x2160@1.25, buffers to PNG, 20 runs: p50 {:.0} ms, p95 {:.0} ms, max {:.0} ms (last run: convert {convert:.0}, arrange {arrange:.0}, encode {encode:.0})",
        percentile(&total, 0.5),
        percentile(&total, 0.95),
        total[total.len() - 1]
    );
}
