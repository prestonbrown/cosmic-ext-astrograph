//! Prints where the toolbar's buttons are: `toolbar_rects WIDTH HEIGHT SCALE [panel] [offer]`, one
//! `Name x y w h` line each in logical pixels. For scripts that click on them.

use cosmic_ext_astrograph::overlay::toolbar_rects;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize| args.get(i).and_then(|a| a.parse::<f64>().ok());
    let (Some(w), Some(h), Some(scale)) = (num(0), num(1), num(2)) else {
        eprintln!("usage: toolbar_rects WIDTH HEIGHT SCALE [panel] [offer]");
        std::process::exit(2);
    };
    let flag = |name: &str| args.iter().skip(3).any(|a| a == name);
    for (item, r) in toolbar_rects((w as i32, h as i32), scale, flag("panel"), flag("offer")) {
        println!("{item:?} {} {} {} {}", r.x, r.y, r.w, r.h);
    }
}
