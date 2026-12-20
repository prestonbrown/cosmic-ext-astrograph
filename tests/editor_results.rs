//! What the editor shows and writes: drawing order, translucency, the window after a save, colors, and who
//! owns the clipboard picture.

mod editor_common;

use std::fs;

use cosmic_ext_astrograph::editor::io::{self, Format};
use cosmic_ext_astrograph::editor::keys::{Cmd, Tool};
use cosmic_ext_astrograph::editor::session::Button;
use editor_common::*;

fn at(s: &mut cosmic_ext_astrograph::editor::session::Session, x: usize, y: usize) -> [u8; 3] {
    let (w, _, frame) = s.frame();
    let i = (y * w as usize + x) * 4;
    [frame[i], frame[i + 1], frame[i + 2]]
}

#[test]
fn a_mark_added_later_is_drawn_over_an_earlier_one() {
    let mut s = session(picture(100, 50, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Redact);
    s.style.color = [255, 0, 0];
    drag(&mut s, (10.0, 10.0), (60.0, 40.0));
    s.style.color = [0, 0, 255];
    drag(&mut s, (30.0, 10.0), (90.0, 40.0));
    let out = s.export();
    let px = |x: usize, y: usize| out.data[(y * 100 + x) * 3..][..3].to_vec();
    assert_eq!(px(15, 25), [255, 0, 0]);
    assert_eq!(px(45, 25), [0, 0, 255], "the later mark is underneath");
    assert_eq!(px(80, 25), [0, 0, 255]);
}

#[test]
fn a_highlighter_lets_the_picture_show_through() {
    let mut s = session(picture(100, 50, [100; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Highlighter);
    s.style.color = [255, 255, 0];
    s.style.thickness = 12.0;
    s.press(10.0, 25.0, Button::Left);
    for x in [30.0, 50.0, 70.0, 90.0] {
        s.motion(x, 25.0, NONE);
    }
    s.release(90.0, 25.0, NONE);
    let out = s.export();
    let [r, g, b] = [0, 1, 2].map(|c| out.data[(25 * 100 + 50) * 3 + c]);
    assert!(
        r > 100 && g > 100 && b < 100,
        "tinted, not painted over: {r} {g} {b}"
    );
    assert!(r < 255 && g < 255 && b > 0, "not opaque: {r} {g} {b}");
}

#[test]
fn an_arrow_has_a_head_wider_than_its_shaft() {
    let mut s = session(picture(200, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Arrow);
    s.style.color = [255, 0, 0];
    s.style.thickness = 6.0;
    drag(&mut s, (20.0, 50.0), (180.0, 50.0));
    let out = s.export();
    let red = |x: usize, y: usize| {
        let p = &out.data[(y * 200 + x) * 3..][..3];
        p[0] > 200 && p[1] < 80
    };
    assert!(red(100, 50), "the shaft");
    assert!(!red(100, 45), "the shaft is 6 pixels thick");
    assert!(red(168, 45), "the head reaches 5 pixels off the line");
}

#[test]
fn the_crop_dims_what_it_leaves_out() {
    let mut s = session(picture(100, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Crop);
    drag(&mut s, (20.0, 20.0), (80.0, 80.0));
    assert_eq!(at(&mut s, 50, 50), [255; 3]);
    let outside = at(&mut s, 5, 5);
    assert!(outside[0] < 200, "outside the crop is dimmed: {outside:?}");
}

#[test]
fn a_caret_shows_while_text_is_typed_and_is_gone_afterward() {
    let mut s = session(picture(200, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Text);
    s.press(10.0, 10.0, Button::Left);
    s.release(10.0, 10.0, NONE);
    s.apply(Cmd::Type("a".into()));
    let (_, _, typing) = s.frame();
    s.finish_text();
    let (_, _, done) = s.frame();
    assert_ne!(typing, done, "nothing marks where typing continues");
}

#[test]
fn undo_clears_a_selection_of_a_mark_that_is_gone() {
    let mut s = session(picture(200, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Rect);
    drag(&mut s, (10.0, 10.0), (100.0, 80.0));
    s.set_tool(Tool::Select);
    s.press(10.0, 40.0, Button::Left);
    s.release(10.0, 40.0, NONE);
    assert!(s.selected.is_some());
    s.undo();
    assert_eq!(s.selected, None);
}

#[test]
fn after_a_save_the_window_shows_the_saved_pixels() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    write_png(&path, 100, 50, [255; 3]);
    let mut s = open(&path);
    s.set_tool(Tool::Redact);
    s.style.color = [0, 0, 0];
    drag(&mut s, (20.0, 10.0), (60.0, 40.0));
    assert_eq!(at(&mut s, 40, 25), [0, 0, 0]);
    s.save(None).unwrap();
    assert_eq!(at(&mut s, 40, 25), [0, 0, 0], "the old pixels are back");
    assert_eq!(at(&mut s, 80, 25), [255; 3]);
}

#[test]
fn saving_under_a_new_name_continues_with_that_file() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (d.path().join("a.png"), d.path().join("b.png"));
    write_png(&a, 40, 20, [255; 3]);
    let before = fs::read(&a).unwrap();
    let mut s = open(&a);
    redact_all(&mut s);
    assert_eq!(s.save(Some(b.clone())).unwrap(), b);
    assert_eq!(s.path, b);
    s.set_tool(Tool::Line);
    drag(&mut s, (5.0, 5.0), (30.0, 5.0));
    assert_eq!(
        s.save(None).unwrap(),
        b,
        "the next save goes to the new file"
    );
    assert_eq!(fs::read(&a).unwrap(), before, "the original is untouched");
}

#[test]
fn a_png_keeps_its_color_chunks_when_saved() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, 8, 8);
        e.set_color(png::ColorType::Rgb);
        e.set_source_gamma(png::ScaledFloat::new(0.45455));
        let mut w = e.write_header().unwrap();
        w.write_image_data(&[200; 192]).unwrap();
        w.finish().unwrap();
    }
    fs::write(&path, out).unwrap();
    let mut s = open(&path);
    redact_all(&mut s);
    s.save(None).unwrap();
    let now = fs::read(&path).unwrap();
    assert!(
        now.windows(4).any(|w| w == b"gAMA"),
        "the gamma chunk was dropped"
    );
}

#[test]
fn the_clipboard_picture_is_a_png_even_when_the_file_is_a_jpeg() {
    let s = session(picture(40, 20, [90; 3], Format::Jpeg), "/x/a.jpg".into());
    assert_eq!(&s.png().unwrap()[..4], b"\x89PNG");
    assert_eq!(&s.encoded().unwrap()[..2], b"\xff\xd8");
}

#[test]
fn a_save_hands_back_the_png_for_the_clipboard_from_the_same_drawing() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    write_png(&path, 40, 20, [255; 3]);
    let mut s = open(&path);
    redact_all(&mut s);
    let job = s.begin_save(None, false, true).unwrap();
    let done = job.run();
    let written = fs::read(&path).unwrap();
    let mut done = done;
    let png = done.0.as_mut().unwrap().png.take().unwrap();
    assert_eq!(png, written, "the clipboard gets the bytes of the file");
    s.finish_save(done).unwrap();

    // A JPEG file still gives the clipboard a PNG, of the same pixels.
    let jpg = d.path().join("a.jpg");
    fs::write(
        &jpg,
        io::encode(&picture(40, 20, [255; 3], Format::Jpeg)).unwrap(),
    )
    .unwrap();
    let mut s = open(&jpg);
    redact_all(&mut s);
    let mut done = s.begin_save(None, false, true).unwrap().run();
    let png = done.0.as_mut().unwrap().png.take().unwrap();
    assert_eq!(&png[..4], b"\x89PNG");
    assert_eq!(&fs::read(&jpg).unwrap()[..2], b"\xff\xd8");
    s.finish_save(done).unwrap();
}

#[test]
fn typing_character_by_character_never_breaks_drawing_the_caret() {
    let mut s = session(picture(200, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Text);
    s.press(10.0, 10.0, Button::Left);
    s.release(10.0, 10.0, NONE);
    for c in "illegal wiggly mm".chars() {
        s.apply(Cmd::Type(c.to_string()));
        s.frame();
    }
    s.apply(Cmd::SelectAll);
    s.frame();
}
