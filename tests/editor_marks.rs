//! Where marks land: what the window shows is what the file gets, and handles never uncover.

mod editor_common;

use cosmic_ext_astrograph::editor::io::Format;
use cosmic_ext_astrograph::editor::keys::Tool;
use cosmic_ext_astrograph::editor::marks::{Rect, RedactStyle};
use cosmic_ext_astrograph::editor::session::Button;
use editor_common::*;

/// 1000x500 shown at a quarter of its size: what looks covered on screen must be covered in the file.
#[test]
fn the_window_never_shows_more_covered_than_the_file_has() {
    let mut s = session(picture(1000, 500, [255; 3], Format::Png), "/x/a.png".into());
    s.resize(250.0, 125.0);
    s.set_tool(Tool::Redact);
    s.style.color = [0, 0, 0];
    drag(&mut s, (50.1, 50.1), (100.1, 80.1));
    let out = s.export();
    let (w, _, frame) = s.frame();
    let shown = |x: usize, y: usize| frame[(y * w as usize + x) * 4] == 0;
    let saved = |x: usize, y: usize| out.data[(y * 1000 + x) * 3] == 0;
    let mut bare = 0;
    for x in 0..1000 {
        if shown(x / 4, 60) && !saved(x, 240) {
            bare += 1;
        }
    }
    assert_eq!(
        bare, 0,
        "picture columns shown as covered but saved uncovered"
    );
}

#[test]
fn clicking_near_a_corner_handle_does_not_shrink_a_redaction() {
    let mut s = session(picture(1000, 500, [255; 3], Format::Png), "/x/a.png".into());
    s.resize(250.0, 125.0);
    s.set_tool(Tool::Redact);
    drag(&mut s, (50.0, 50.0), (100.0, 80.0));
    s.set_tool(Tool::Select);
    s.press(75.0, 65.0, Button::Left);
    s.release(75.0, 65.0, NONE);
    let before = s.doc.marks[0].shape.clone();
    s.press(94.0, 75.0, Button::Left);
    s.release(94.0, 75.0, NONE);
    assert_eq!(
        s.doc.marks[0].shape, before,
        "a click without a move changed it"
    );
}

#[test]
fn marks_beyond_eight_thousand_pixels_are_saved() {
    let mut s = session(picture(9000, 40, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Line);
    drag(&mut s, (100.0, 20.0), (8900.0, 20.0));
    s.set_tool(Tool::Redact);
    s.set_redact_style(RedactStyle::Solid);
    s.style.color = [0, 0, 0];
    drag(&mut s, (8950.0, 5.0), (8990.0, 30.0));
    let o = s.export();
    let at = |x: usize, y: usize| o.data[(y * 9000 + x) * 3..][..3].to_vec();
    for x in [200, 5000, 8180, 8191, 8192, 8200, 8800] {
        assert_eq!(at(x, 20), [0xe5, 0x39, 0x35], "{x}");
    }
    assert_eq!(at(8970, 20), [0, 0, 0]);
}

#[test]
fn saved_pixels_under_a_redaction_do_not_depend_on_the_picture_after_a_crop() {
    for format in [Format::Png, Format::Jpeg] {
        let run = |secret: u8| {
            let mut p = picture(64, 64, [255; 3], format);
            for y in 20..40 {
                for x in 20..40 {
                    p.data[(y * 64 + x) * 3] = secret;
                }
            }
            let mut s = session(p, "/x/a".into());
            s.set_tool(Tool::Redact);
            drag(&mut s, (20.0, 20.0), (40.0, 40.0));
            s.set_crop(Some(Rect {
                x0: 10.0,
                y0: 10.0,
                x1: 50.0,
                y1: 50.0,
            }));
            (s.encoded().unwrap(), s.png().unwrap())
        };
        assert!(run(0) == run(200));
    }
}
