use super::*;
use crate::editor::io::Format;
use crate::editor::marks::Style;

const NONE: Mods = Mods {
    ctrl: false,
    shift: false,
    alt: false,
};

/// A picture whose pixel at (x, y) is (x, y, 7): every place reads back as its own address.
fn addressed(w: u32, h: u32) -> Picture {
    let mut data = Vec::new();
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&[x as u8, y as u8, 7]);
        }
    }
    Picture {
        width: w,
        height: h,
        channels: 3,
        data,
        format: Format::Png,
        color_chunks: vec![],
    }
}

fn session() -> Session {
    let mut s = Session::new(
        addressed(200, 100),
        PathBuf::from("/nonexistent/a.png"),
        Text::load(None).expect("font"),
    );
    s.fit_margin = 0.0;
    s.resize(200.0, 100.0);
    s
}

fn drag(s: &mut Session, from: (f32, f32), to: (f32, f32)) {
    s.press(from.0, from.1, Button::Left);
    s.motion((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0, NONE);
    s.release(to.0, to.1, NONE);
}

fn px(p: &Picture, x: u32, y: u32) -> [u8; 3] {
    let at = (y as usize * p.width as usize + x as usize) * 3;
    [p.data[at], p.data[at + 1], p.data[at + 2]]
}

#[test]
fn dragging_with_the_copy_text_tool_asks_for_that_area_and_changes_nothing_else() {
    let mut s = session();
    s.set_tool(Tool::Grab);
    drag(&mut s, (30.0, 20.0), (90.0, 60.0));
    assert_eq!(
        s.take_text_request(),
        Some(Rect {
            x0: 30.0,
            y0: 20.0,
            x1: 90.0,
            y1: 60.0
        })
    );
    assert_eq!(s.take_text_request(), None, "asked for once");
    assert!(s.doc.marks.is_empty() && s.doc.crop.is_none());
    assert!(!s.dirty(), "no unsaved change to ask about when closing");
    assert!(!s.can_undo());
}

#[test]
fn the_area_is_limited_to_the_picture_and_a_stray_click_asks_for_nothing() {
    let mut s = session();
    s.set_tool(Tool::Grab);
    drag(&mut s, (-30.0, 20.0), (250.0, 160.0));
    assert_eq!(
        s.take_text_request(),
        Some(Rect {
            x0: 0.0,
            y0: 20.0,
            x1: 200.0,
            y1: 100.0
        })
    );
    s.press(50.0, 50.0, Button::Left);
    s.release(51.0, 51.0, NONE);
    assert_eq!(s.take_text_request(), None);
    assert_eq!(s.grab, None, "a click leaves no area shown");
}

#[test]
fn the_dragged_area_shows_until_the_tool_changes_or_escape() {
    let mut s = session();
    s.set_tool(Tool::Grab);
    drag(&mut s, (30.0, 20.0), (90.0, 60.0));
    assert!(s.grab.is_some());
    s.set_tool(Tool::Rect);
    assert_eq!(s.grab, None);
    s.set_tool(Tool::Grab);
    drag(&mut s, (30.0, 20.0), (90.0, 60.0));
    s.key(NONE, Key::Escape);
    assert_eq!(s.grab, None);
}

#[test]
fn the_pixels_read_for_an_area_are_that_area_of_the_result() {
    let s = session();
    let area = Rect {
        x0: 30.0,
        y0: 20.0,
        x1: 90.0,
        y1: 60.0,
    };
    let pic = s.render_job().text_picture(Some(area)).unwrap();
    assert_eq!((pic.width, pic.height), (60, 40));
    assert_eq!(px(&pic, 0, 0), [30, 20, 7]);
    assert_eq!(px(&pic, 59, 39), [89, 59, 7]);
    let whole = s.render_job().text_picture(None).unwrap();
    assert_eq!((whole.width, whole.height), (200, 100));
}

#[test]
fn a_crop_moves_the_area_with_it_and_an_area_outside_the_crop_reads_nothing() {
    let mut s = session();
    s.doc.crop = Some(Rect {
        x0: 100.0,
        y0: 10.0,
        x1: 180.0,
        y1: 90.0,
    });
    let area = Rect {
        x0: 120.0,
        y0: 30.0,
        x1: 150.0,
        y1: 50.0,
    };
    let pic = s.render_job().text_picture(Some(area)).unwrap();
    assert_eq!((pic.width, pic.height), (30, 20));
    assert_eq!(px(&pic, 0, 0), [120, 30, 7]);
    let outside = Rect {
        x0: 10.0,
        y0: 30.0,
        x1: 50.0,
        y1: 50.0,
    };
    assert!(s.render_job().text_picture(Some(outside)).is_none());
    let whole = s.render_job().text_picture(None).unwrap();
    assert_eq!((whole.width, whole.height), (80, 80));
    assert_eq!(px(&whole, 0, 0), [100, 10, 7]);
}

#[test]
fn what_is_read_has_the_redactions_blanked_and_nothing_of_what_they_hide() {
    let mut s = session();
    s.doc.add(
        Shape::Redact {
            a: Pt::new(40.0, 30.0),
            b: Pt::new(80.0, 50.0),
        },
        Style {
            color: [1, 2, 3],
            ..Style::default()
        },
    );
    for pic in [
        s.render_job().text_picture(None).unwrap(),
        s.render_job()
            .text_picture(Some(Rect {
                x0: 20.0,
                y0: 20.0,
                x1: 100.0,
                y1: 60.0,
            }))
            .unwrap(),
    ] {
        let (ox, oy) = if pic.width == 200 { (0, 0) } else { (20, 20) };
        for y in 30..50 {
            for x in 40..80 {
                assert_eq!(px(&pic, x - ox, y - oy), [255, 255, 255], "({x}, {y})");
            }
        }
        // Outside it the picture is as it was.
        assert_eq!(px(&pic, 39 - ox, 30 - oy), [39, 30, 7]);
        assert_eq!(px(&pic, 80 - ox, 49 - oy), [80, 49, 7]);
        assert_eq!(px(&pic, 60 - ox, 50 - oy), [60, 50, 7]);
    }
}

#[test]
fn a_redaction_with_fractional_edges_blanks_every_pixel_it_touches_and_follows_the_crop() {
    let mut s = session();
    s.doc.crop = Some(Rect {
        x0: 10.0,
        y0: 10.0,
        x1: 150.0,
        y1: 90.0,
    });
    s.doc.add(
        Shape::Redact {
            a: Pt::new(40.5, 30.5),
            b: Pt::new(60.2, 40.2),
        },
        Style::default(),
    );
    let pic = s.render_job().text_picture(None).unwrap();
    // The box covers picture pixels x 40..61, y 30..41; the crop starts at (10, 10).
    for (x, y, blank) in [
        (40, 30, true),
        (60, 40, true),
        (39, 30, false),
        (61, 35, false),
        (50, 41, false),
        (50, 29, false),
    ] {
        let want = if blank {
            [255, 255, 255]
        } else {
            [x as u8, y as u8, 7]
        };
        assert_eq!(px(&pic, x - 10, y - 10), want, "({x}, {y})");
    }
}
