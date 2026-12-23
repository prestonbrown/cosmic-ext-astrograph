use super::*;
use crate::overlay::toolbar::{Nav, Options};
use crate::settings::Timer;

fn text() -> Text {
    Text::load(None).expect("a system font")
}

fn theme() -> Theme {
    Theme::default()
}

/// A toolbar laid out for 1000 x 700 at `scale`, and its pixels.
fn drawn(scale: f64, setup: impl FnOnce(&mut Toolbar)) -> (Toolbar, Vec<u8>, usize, usize) {
    let text = text();
    let mut tb = Toolbar::new(
        Options {
            save_to: SaveTo::Screenshots,
            timer: Timer::None,
            show_pointer: false,
            remember: false,
            show_thumbnail: true,
            show_magnifier: false,
            copy_to_clipboard: true,
            shutter_sound: true,
        },
        Mode::Region,
        false,
        false,
    );
    setup(&mut tb);
    let w = Widths::new(&text, scale);
    tb.relayout((1000, 700), &|s| w.body(s), &|s| w.small(s));
    let b = tb.layout().bounds;
    let (pw, ph) = (
        (f64::from(b.w) * scale).round() as usize,
        (f64::from(b.h) * scale).round() as usize,
    );
    let mut buf = vec![0u8; pw * ph * 4];
    let th = theme();
    let mut icons = Icons::default();
    Painter {
        theme: &th,
        text: &text,
        scale,
    }
    .paint(&mut Canvas::new(&mut buf, pw, ph), &tb, &mut icons);
    (tb, buf, pw, ph)
}

fn at(buf: &[u8], pw: usize, x: usize, y: usize) -> [u8; 4] {
    let i = (y * pw + x) * 4;
    let a = u32::from(buf[i + 3]);
    let un = |v: u8| {
        (u32::from(v) * 255 + a / 2)
            .checked_div(a)
            .map_or(0, |x| x.min(255) as u8)
    };
    [un(buf[i + 2]), un(buf[i + 1]), un(buf[i]), a as u8]
}

/// Window coordinates of a logical point on the toolbar's surface.
fn local(tb: &Toolbar, scale: f64, x: i32, y: i32) -> (usize, usize) {
    let b = tb.layout().bounds;
    (
        (f64::from(x - b.x) * scale) as usize,
        (f64::from(y - b.y) * scale) as usize,
    )
}

#[test]
fn contrast_color_is_black_on_light_and_white_on_dark_backgrounds() {
    assert_eq!(on_color([255, 255, 255]), [0, 0, 0]);
    assert_eq!(on_color([0, 0, 0]), [255, 255, 255]);
    // The default accent is a light blue.
    assert_eq!(on_color([0xa1, 0xc0, 0xeb]), [0, 0, 0]);
    assert_eq!(on_color([0x20, 0x40, 0x90]), [255, 255, 255]);
}

#[test]
fn the_current_mode_is_filled_with_the_accent_and_the_others_are_not() {
    let (tb, buf, pw, _) = drawn(1.0, |_| {});
    let r = tb.layout().rect_of(Item::Region).unwrap();
    // Two pixels inside the left edge, halfway down: away from the icon.
    let (x, y) = local(&tb, 1.0, r.x + 2, r.y + r.h / 2);
    assert_eq!(at(&buf, pw, x, y), [0xa1, 0xc0, 0xeb, 255]);
    let w = tb.layout().rect_of(Item::Window).unwrap();
    let (x, y) = local(&tb, 1.0, w.x + 2, w.y + w.h / 2);
    assert_ne!(at(&buf, pw, x, y)[..3], [0xa1, 0xc0, 0xeb]);
}

#[test]
fn switching_the_mode_moves_the_accent_fill() {
    let (tb, buf, pw, _) = drawn(1.0, |t| {
        t.set_mode(Mode::Window);
    });
    let w = tb.layout().rect_of(Item::Window).unwrap();
    let (x, y) = local(&tb, 1.0, w.x + 2, w.y + w.h / 2);
    assert_eq!(at(&buf, pw, x, y)[..3], [0xa1, 0xc0, 0xeb]);
    let r = tb.layout().rect_of(Item::Region).unwrap();
    let (x, y) = local(&tb, 1.0, r.x + 2, r.y + r.h / 2);
    assert_ne!(at(&buf, pw, x, y)[..3], [0xa1, 0xc0, 0xeb]);
}

#[test]
fn the_bar_has_a_panel_colored_body_and_a_clear_surround() {
    let (tb, buf, pw, _) = drawn(1.0, |_| {});
    let bar = tb.layout().bar;
    // Inside the padding at the left, away from the corner curve.
    let (x, y) = local(&tb, 1.0, bar.x + 3, bar.y + bar.h / 2);
    let px = at(&buf, pw, x, y);
    assert_eq!(px[3], 235, "the bar is the theme's panel at 235/255");
    assert_eq!(px[..3], [0x25, 0x21, 0x21]);
    // Above the bar nothing is drawn while the panel is closed.
    let (x, y) = local(&tb, 1.0, bar.x + bar.w / 2, bar.y - 4);
    assert_eq!(at(&buf, pw, x, y)[3], 0);
}

#[test]
fn text_and_icon_are_drawn_in_the_text_color_on_the_unselected_buttons() {
    let (tb, buf, pw, _) = drawn(1.0, |_| {});
    let w = tb.layout().rect_of(Item::Window).unwrap();
    let (x0, y0) = local(&tb, 1.0, w.x, w.y);
    let mut ink = 0;
    for y in y0..y0 + w.h as usize {
        for x in x0..x0 + w.w as usize {
            let p = at(&buf, pw, x, y);
            if p[3] == 255 && p[..3] == [0xf1, 0xf1, 0xf1] {
                ink += 1;
            }
        }
    }
    assert!(ink > 40, "{ink} pixels of text color on the Window button");
}

#[test]
fn hover_lightens_a_button_and_a_hint_appears_under_it() {
    let (tb, buf, pw, _) = drawn(1.0, |t| {
        t.relayout((1000, 700), &|s| 8 * s.len() as i32, &|s| {
            6 * s.len() as i32
        });
        let c = t.layout().rect_of(Item::Options).unwrap();
        t.pointer(Some(crate::geometry::Point::new(
            f64::from(c.x + 2),
            f64::from(c.y + 2),
        )));
    });
    let o = tb.layout().rect_of(Item::Options).unwrap();
    // The hover tint is the text color at 30/255 over the button's own well.
    let (x, y) = local(&tb, 1.0, o.x + 3, o.y + o.h / 2);
    let hovered = at(&buf, pw, x, y);
    let (plain_tb, plain, ppw, _) = drawn(1.0, |_| {});
    let po = plain_tb.layout().rect_of(Item::Options).unwrap();
    let (x, y) = local(&plain_tb, 1.0, po.x + 3, po.y + po.h / 2);
    assert!(hovered[0] > at(&plain, ppw, x, y)[0]);
    // The hint box is drawn right under the bar.
    let bar = tb.layout().bar;
    let (x, y) = local(&tb, 1.0, o.x + o.w / 2, bar.bottom() + 4 + 14);
    assert!(
        at(&buf, pw, x, y)[3] > 200,
        "a hint is under the hovered button"
    );
    let (px, py) = local(
        &plain_tb,
        1.0,
        po.x + po.w / 2,
        plain_tb.layout().bar.bottom() + 4 + 14,
    );
    assert_eq!(at(&plain, ppw, px, py)[3], 0, "no hint without hover");
}

#[test]
fn the_focused_button_has_an_accent_ring_outside_its_edge() {
    let (tb, buf, pw, _) = drawn(1.0, |t| {
        t.relayout((1000, 700), &|s| 8 * s.len() as i32, &|s| {
            6 * s.len() as i32
        });
        t.key(Nav::Focus);
        t.key(Nav::Tab); // Options
    });
    let o = tb.layout().rect_of(Item::Options).unwrap();
    // The ring is two pixels thick, one inside and one outside the button's edge, at the middle of its left side.
    let (x, y) = local(&tb, 1.0, o.x - 1, o.y + o.h / 2);
    assert_eq!(at(&buf, pw, x, y), [0xa1, 0xc0, 0xeb, 255]);
    let (x, y) = local(&tb, 1.0, o.x, o.y + o.h / 2);
    assert_eq!(at(&buf, pw, x, y), [0xa1, 0xc0, 0xeb, 255]);
}

#[test]
fn at_scale_two_the_same_layout_is_drawn_twice_as_large() {
    let (tb, buf, pw, ph) = drawn(2.0, |_| {});
    let b = tb.layout().bounds;
    assert_eq!((pw, ph), ((b.w * 2) as usize, (b.h * 2) as usize));
    let r = tb.layout().rect_of(Item::Region).unwrap();
    let (x, y) = local(&tb, 2.0, r.x + 2, r.y + r.h / 2);
    assert_eq!(at(&buf, pw, x, y), [0xa1, 0xc0, 0xeb, 255]);
}

#[test]
fn the_options_panel_marks_the_current_choices() {
    let (tb, buf, pw, _) = drawn(1.0, |t| {
        t.options.show_pointer = true;
        t.key(Nav::Options);
    });
    let panel_row = |tb: &Toolbar, item: Item| {
        let r = tb.layout().rect_of(item).unwrap();
        // The mark's middle: 2 + 8 pixels from the row's left edge, halfway down.
        local(tb, 1.0, r.x + 2 + 8, r.y + r.h / 2)
    };
    // Show pointer is on: the check box is filled with the accent (the mark's middle is on the tick, so look at
    // its left edge instead).
    let r = tb.layout().rect_of(Item::ShowPointer).unwrap();
    let (x, y) = local(&tb, 1.0, r.x + 2 + 1, r.y + r.h / 2 + 5);
    assert_eq!(at(&buf, pw, x, y)[..3], [0xa1, 0xc0, 0xeb]);
    // Remember is off: that spot is empty (panel color).
    let r = tb.layout().rect_of(Item::Remember).unwrap();
    let (x, y) = local(&tb, 1.0, r.x + 2 + 1, r.y + r.h / 2 + 5);
    assert_ne!(at(&buf, pw, x, y)[..3], [0xa1, 0xc0, 0xeb]);
    let _ = panel_row(&tb, Item::Remember);
}
