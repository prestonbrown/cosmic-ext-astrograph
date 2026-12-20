//! Sizes and times of opening, drawing and saving big pictures. Prints, asserts nothing.
//! `cargo test --release --test editor_timing -- --ignored --nocapture`

mod editor_common;

use std::fs;

use cosmic_ext_astrograph::editor::io::{self, Format};
use cosmic_ext_astrograph::editor::keys::Tool;
use editor_common::*;

/// Sizes and times on a big picture; prints, asserts nothing.
#[test]
#[ignore]
fn timing_on_a_5120x2160_picture() {
    use std::time::Instant;
    let rss = || {
        fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let d = tempfile::tempdir().unwrap();
    for (w, h) in [(5120u32, 2160u32), (12000, 9000)] {
        let path = d.path().join("a.png");
        let mut p = picture(w, h, [0; 3], Format::Png);
        for (i, b) in p.data.iter_mut().enumerate() {
            *b = ((i / 7) as u32).wrapping_mul(2654435761).to_le_bytes()[2] & 0x3f;
        }
        fs::write(&path, io::encode(&p).unwrap()).unwrap();
        drop(p);
        let t = Instant::now();
        let mut s = open(&path);
        println!("{w}x{h} open {:?} {}", t.elapsed(), rss());
        s.resize(1200.0, 750.0);
        s.frame();
        println!("  first frame, {}", rss());
        s.set_tool(Tool::Rect);
        drag(&mut s, (100.0, 100.0), (600.0, 300.0));
        let t = Instant::now();
        for _ in 0..20 {
            s.frame();
        }
        println!("  frame with nothing changed {:?}", t.elapsed() / 20);
        let t = Instant::now();
        s.wheel(10.0, 10.0, 1.0);
        s.frame();
        println!("  zoom step {:?}", t.elapsed());
        let t = Instant::now();
        s.save(None).unwrap();
        println!("  save {:?} {}", t.elapsed(), rss());
        let t = Instant::now();
        s.png().unwrap();
        println!(
            "  png for clipboard (on the window's thread) {:?}",
            t.elapsed()
        );
    }
}
