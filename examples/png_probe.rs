//! Reads PNG files for the end-to-end scripts.
//!
//! `png_probe size FILE` prints `W H`.
//! `png_probe diff OLD NEW` prints `differs N bbox X0 Y0 X1 Y1 colors C` for the pixels that differ, X1 and Y1 being
//! exclusive, and `colors` how many different colors the new file has among them (up to 8). Files of different
//! sizes print `sizes differ`.
//! `png_probe at FILE X Y` prints the pixel's `R G B`.
//! `png_probe find FILE R G B TOL X0 Y0 X1 Y1` prints `at X Y count N` for the center of the pixels within TOL of the
//! color inside the rectangle, or `none`.
//! `png_probe content FILE X Y W H` prints `colors C` for the distinct colors in the rectangle (up to 64).

use std::collections::BTreeSet;

struct Image {
    w: usize,
    h: usize,
    rgb: Vec<[u8; 3]>,
}

fn load(path: &str) -> Image {
    let file = std::fs::File::open(path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder
        .read_info()
        .unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader
        .next_frame(&mut buf)
        .unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => fail(&format!("{path}: unsupported {other:?}")),
    };
    let rgb = buf[..info.buffer_size()]
        .chunks(channels)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    Image {
        w: info.width as usize,
        h: info.height as usize,
        rgb,
    }
}

fn fail(what: &str) -> ! {
    eprintln!("png_probe: {what}");
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let num = |i: usize| {
        arg(i)
            .parse::<usize>()
            .unwrap_or_else(|_| fail("a number is missing"))
    };
    match arg(0) {
        "size" => {
            let i = load(arg(1));
            println!("{} {}", i.w, i.h);
        }
        "diff" => {
            let (a, b) = (load(arg(1)), load(arg(2)));
            if (a.w, a.h) != (b.w, b.h) {
                println!("sizes differ");
                return;
            }
            let (mut n, mut bbox) = (0usize, (usize::MAX, usize::MAX, 0usize, 0usize));
            let mut colors = BTreeSet::new();
            for y in 0..a.h {
                for x in 0..a.w {
                    let i = y * a.w + x;
                    if a.rgb[i] != b.rgb[i] {
                        n += 1;
                        bbox = (
                            bbox.0.min(x),
                            bbox.1.min(y),
                            bbox.2.max(x + 1),
                            bbox.3.max(y + 1),
                        );
                        if colors.len() < 8 {
                            colors.insert(b.rgb[i]);
                        }
                    }
                }
            }
            if n == 0 {
                println!("differs 0 bbox 0 0 0 0 colors 0");
            } else {
                println!(
                    "differs {n} bbox {} {} {} {} colors {}",
                    bbox.0,
                    bbox.1,
                    bbox.2,
                    bbox.3,
                    colors.len()
                );
            }
        }
        "content" => {
            let i = load(arg(1));
            let (x, y, w, h) = (num(2), num(3), num(4), num(5));
            let mut colors = BTreeSet::new();
            for yy in y..(y + h).min(i.h) {
                for xx in x..(x + w).min(i.w) {
                    if colors.len() < 64 {
                        colors.insert(i.rgb[yy * i.w + xx]);
                    }
                }
            }
            println!("colors {}", colors.len());
        }
        "at" => {
            let i = load(arg(1));
            let p = i.rgb[num(3) * i.w + num(2)];
            println!("{} {} {}", p[0], p[1], p[2]);
        }
        "find" => {
            let i = load(arg(1));
            let want = [num(2) as i32, num(3) as i32, num(4) as i32];
            let tol = num(5) as i32;
            let (x0, y0, x1, y1) = (num(6), num(7), num(8).min(i.w), num(9).min(i.h));
            let (mut n, mut sx, mut sy) = (0usize, 0usize, 0usize);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = i.rgb[y * i.w + x];
                    if (0..3).all(|c| (i32::from(p[c]) - want[c]).abs() <= tol) {
                        n += 1;
                        sx += x;
                        sy += y;
                    }
                }
            }
            match (sx.checked_div(n), sy.checked_div(n)) {
                (Some(x), Some(y)) => println!("at {x} {y} count {n}"),
                _ => println!("none"),
            }
        }
        _ => fail(
            "usage: png_probe size FILE | diff OLD NEW | content FILE X Y W H | find FILE R G B TOL X0 Y0 X1 Y1",
        ),
    }
}
