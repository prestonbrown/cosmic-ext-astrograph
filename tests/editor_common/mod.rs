//! Helpers shared by the editor's integration tests.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use cosmic_ext_astrograph::editor::io::{self, Format, Picture};
use cosmic_ext_astrograph::editor::keys::{Mods, Tool};
use cosmic_ext_astrograph::editor::session::{Button, Session};
use cosmic_ext_astrograph::overlay::text::Text;

pub const NONE: Mods = Mods {
    ctrl: false,
    shift: false,
    alt: false,
};

pub fn picture(w: u32, h: u32, rgb: [u8; 3], format: Format) -> Picture {
    Picture {
        width: w,
        height: h,
        channels: 3,
        data: rgb.repeat((w * h) as usize),
        format,
        color_chunks: vec![],
    }
}

pub fn session(pic: Picture, path: PathBuf) -> Session {
    let (w, h) = (pic.width as f32, pic.height as f32);
    let mut s = Session::new(pic, path, Text::load(None).expect("font"));
    // No margin: window pixels are picture pixels while the window is as big as the picture.
    s.fit_margin = 0.0;
    s.resize(w, h);
    s
}

pub fn open(path: &Path) -> Session {
    session(io::open(path).unwrap(), path.to_path_buf())
}

pub fn drag(s: &mut Session, from: (f32, f32), to: (f32, f32)) {
    s.press(from.0, from.1, Button::Left);
    s.motion((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0, NONE);
    s.release(to.0, to.1, NONE);
}

pub fn redact_all(s: &mut Session) {
    s.set_tool(Tool::Redact);
    s.style.color = [0, 0, 0];
    let (w, h) = (s.picture().width as f32, s.picture().height as f32);
    drag(s, (0.0, 0.0), (w, h));
}

pub fn write_png(path: &Path, w: u32, h: u32, rgb: [u8; 3]) {
    fs::write(path, io::encode(&picture(w, h, rgb, Format::Png)).unwrap()).unwrap();
}
