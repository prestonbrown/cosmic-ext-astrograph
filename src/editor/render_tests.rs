use super::*;
use crate::editor::io::Format;
use crate::editor::marks::{Shape, Style};

fn font() -> Text {
    Text::load(None).expect("a font is installed")
}

fn pic(w: u32, h: u32, channels: u8, seed: u32) -> Picture {
    let data = (0..w * h * u32::from(channels))
        .map(|i| ((i * 37 + seed * 11) % 251) as u8)
        .collect();
    Picture {
        width: w,
        height: h,
        channels,
        data,
        format: Format::Png,
        color_chunks: vec![],
    }
}

fn px(p: &Picture, x: u32, y: u32) -> Vec<u8> {
    let c = p.channels as usize;
    let at = (y as usize * p.width as usize + x as usize) * c;
    p.data[at..at + c].to_vec()
}

fn redact(doc: &mut Doc, a: (f32, f32), b: (f32, f32), style: RedactStyle) -> u32 {
    let st = Style {
        color: [10, 20, 30],
        redact: style,
        ..Style::default()
    };
    doc.add(
        Shape::Redact {
            a: Pt::new(a.0, a.1),
            b: Pt::new(b.0, b.1),
        },
        st,
    )
}

/// Copy of `p` with every pixel in the whole-pixel box [x0, x1) x [y0, y1) (clamped) changed.
fn scribble(p: &Picture, x0: i32, y0: i32, x1: i32, y1: i32) -> Picture {
    let mut q = p.clone();
    let c = p.channels as usize;
    for y in y0.max(0)..y1.min(p.height as i32) {
        for x in x0.max(0)..x1.min(p.width as i32) {
            let at = (y as usize * p.width as usize + x as usize) * c;
            for k in 0..c {
                q.data[at + k] = 255 - q.data[at + k];
            }
        }
    }
    q
}

#[test]
fn a_solid_redaction_covers_whole_pixels_and_nothing_else() {
    let p = pic(20, 10, 3, 1);
    let mut doc = Doc::default();
    redact(&mut doc, (2.5, 3.5), (10.5, 6.2), RedactStyle::Solid);
    let out = export(&p, &doc, &font());
    // 2.5 rounds down to 2, 10.5 up to 11, 3.5 down to 3, 6.2 up to 7.
    for y in 0..10 {
        for x in 0..20 {
            let inside = (2..11).contains(&x) && (3..7).contains(&y);
            let want = if inside {
                vec![10, 20, 30]
            } else {
                px(&p, x, y)
            };
            assert_eq!(px(&out, x, y), want, "pixel {x},{y}");
        }
    }
}

type Case = (&'static str, (f32, f32), (f32, f32), Option<Rect>);

/// Redactions in awkward places. Each is checked with both styles on pictures that differ only under it.
fn cases() -> Vec<Case> {
    let crop = Rect {
        x0: 3.0,
        y0: 2.0,
        x1: 15.0,
        y1: 8.0,
    };
    vec![
        ("inside, fractional", (2.5, 3.5), (10.5, 6.2), None),
        ("tiny", (4.4, 4.4), (4.6, 4.6), None),
        ("at the top left edge", (0.0, 0.0), (5.0, 5.0), None),
        ("at the bottom right edge", (15.0, 5.0), (20.0, 10.0), None),
        ("partly outside", (-5.0, -4.0), (6.3, 3.1), None),
        (
            "partly outside the far side",
            (17.2, 7.5),
            (30.0, 40.0),
            None,
        ),
        ("crossing the crop edge", (1.0, 1.0), (6.0, 5.0), Some(crop)),
        ("inside the crop", (5.0, 3.0), (12.5, 7.0), Some(crop)),
        ("outside the crop", (16.0, 0.0), (19.0, 3.0), Some(crop)),
    ]
}

#[test]
fn pictures_that_differ_only_under_a_redaction_save_the_same_pixels() {
    for channels in [3u8, 4] {
        for style in [RedactStyle::Solid, RedactStyle::Blocks] {
            for (name, a, b, crop) in cases() {
                let p = pic(20, 10, channels, 3);
                let mut doc = Doc::default();
                redact(&mut doc, a, b, style);
                // A mark drawn over the redaction must not bring the picture back either.
                doc.add(
                    Shape::Line {
                        from: Pt::new(0.0, 4.0),
                        to: Pt::new(19.0, 5.0),
                    },
                    Style::default(),
                );
                doc.crop = crop;
                let r = Rect::from_corners(Pt::new(a.0, a.1), Pt::new(b.0, b.1));
                let (x0, y0, x1, y1) = r.pixels_covering();
                let other = scribble(&p, x0, y0, x1, y1);
                assert_ne!(p.data, other.data, "{name}: the scribble changes something");
                let (one, two) = (export(&p, &doc, &font()), export(&other, &doc, &font()));
                assert_eq!(one.data, two.data, "{name}, {style:?}, {channels} channels");
            }
        }
    }
}

#[test]
fn a_redaction_that_misses_the_crop_still_leaves_the_crop_untouched() {
    let p = pic(20, 10, 3, 5);
    let mut doc = Doc::default();
    redact(&mut doc, (16.0, 0.0), (19.0, 3.0), RedactStyle::Solid);
    doc.crop = Some(Rect {
        x0: 3.0,
        y0: 2.0,
        x1: 15.0,
        y1: 8.0,
    });
    let out = export(&p, &doc, &font());
    assert_eq!((out.width, out.height), (12, 6));
    assert_eq!(px(&out, 0, 0), px(&p, 3, 2));
    assert_eq!(px(&out, 11, 5), px(&p, 14, 7));
}

#[test]
fn a_redaction_after_a_crop_lands_on_the_right_pixels() {
    let p = pic(20, 10, 3, 5);
    let mut doc = Doc::default();
    redact(&mut doc, (1.0, 1.0), (6.0, 5.0), RedactStyle::Solid);
    doc.crop = Some(Rect {
        x0: 3.0,
        y0: 2.0,
        x1: 15.0,
        y1: 8.0,
    });
    let out = export(&p, &doc, &font());
    // Picture pixels x 3..6, y 2..5 are covered: output x 0..3, y 0..3.
    assert_eq!(px(&out, 2, 2), vec![10, 20, 30]);
    assert_eq!(px(&out, 0, 0), vec![10, 20, 30]);
    assert_eq!(px(&out, 3, 2), px(&p, 6, 4));
    assert_eq!(px(&out, 2, 3), px(&p, 5, 5));
}

#[test]
fn blocks_are_gray_cells_that_do_not_depend_on_the_picture() {
    let mut doc = Doc::default();
    redact(&mut doc, (0.0, 0.0), (40.0, 40.0), RedactStyle::Blocks);
    let on_white = Picture {
        data: vec![255; 40 * 40 * 3],
        ..pic(40, 40, 3, 0)
    };
    let on_black = Picture {
        data: vec![0; 40 * 40 * 3],
        ..pic(40, 40, 3, 0)
    };
    let (a, b) = (
        export(&on_white, &doc, &font()),
        export(&on_black, &doc, &font()),
    );
    assert_eq!(a.data, b.data);
    let mut seen = std::collections::BTreeSet::new();
    for cy in 0..5 {
        for cx in 0..5 {
            let first = px(&a, cx * 8, cy * 8);
            assert_eq!(first[0], first[1]);
            assert_eq!(first[1], first[2]);
            assert!((48..208).contains(&first[0]), "gray {}", first[0]);
            for (dx, dy) in [(7, 0), (0, 7), (7, 7), (3, 4)] {
                assert_eq!(
                    px(&a, cx * 8 + dx, cy * 8 + dy),
                    first,
                    "cell {cx},{cy} is one gray"
                );
            }
            seen.insert(first[0]);
        }
    }
    assert!(seen.len() >= 10, "25 cells use {} grays", seen.len());
}

#[test]
fn moving_a_block_redaction_moves_its_pattern_with_it() {
    let font = font();
    let p = pic(80, 40, 3, 9);
    let mut doc = Doc::default();
    let id = redact(&mut doc, (3.0, 5.0), (27.0, 29.0), RedactStyle::Blocks);
    let before = export(&p, &doc, &font);
    doc.get_mut(id).unwrap().translate(40.0, 0.0);
    let after = export(&p, &doc, &font);
    for y in 5..29 {
        for x in 3..27 {
            assert_eq!(px(&before, x, y), px(&after, x + 40, y), "{x},{y}");
        }
    }
}

#[test]
fn pixels_no_mark_touches_stay_byte_identical_even_when_semi_transparent() {
    let mut p = pic(10, 10, 4, 2);
    p.data[(10 + 1) * 4..(10 + 1) * 4 + 4].copy_from_slice(&[200, 100, 50, 128]);
    let mut doc = Doc::default();
    doc.add(
        Shape::Line {
            from: Pt::new(5.0, 8.0),
            to: Pt::new(9.0, 8.0),
        },
        Style {
            thickness: 2.0,
            ..Style::default()
        },
    );
    let out = export(&p, &doc, &font());
    assert_eq!(px(&out, 1, 1), vec![200, 100, 50, 128]);
    assert_ne!(px(&out, 7, 8), px(&p, 7, 8));
}

#[test]
fn compositing_half_covered_pixels_follows_the_over_operator() {
    // Layer: red at alpha 128, premultiplied (128, 0, 0, 128), over opaque gray 100.
    let mut layer = Pixmap::new(1, 1).unwrap();
    layer.data_mut().copy_from_slice(&[128, 0, 0, 128]);
    let mut base = [100u8, 100, 100];
    composite(&mut base, 3, &layer);
    // red: 128 + 100 * 127 / 255 = 177.8; green and blue: 49.8
    assert_eq!(base, [178, 50, 50]);
    // Over a half-transparent pixel the alpha adds up: 128 + 128 * 127 / 255 = 191.7.
    let mut under = [100u8, 100, 100, 128];
    composite(&mut under, 4, &layer);
    assert_eq!(under[3], 192);
}

#[test]
fn a_fully_opaque_layer_pixel_replaces_the_picture_exactly() {
    let mut layer = Pixmap::new(1, 1).unwrap();
    layer.data_mut().copy_from_slice(&[7, 8, 9, 255]);
    let mut base = [200u8, 201, 202, 33];
    composite(&mut base, 4, &layer);
    assert_eq!(base, [7, 8, 9, 255]);
}

#[test]
fn the_crop_is_rounded_to_pixels_and_limited_to_the_picture() {
    let at = |c: Option<Rect>| {
        let mut d = Doc::default();
        d.crop = c;
        crop_pixels(&d, 20, 10)
    };
    assert_eq!(
        at(Some(Rect {
            x0: 2.4,
            y0: 1.6,
            x1: 7.5,
            y1: 5.4
        })),
        (2, 2, 6, 3)
    );
    assert_eq!(
        at(Some(Rect {
            x0: -5.0,
            y0: -5.0,
            x1: 100.0,
            y1: 100.0
        })),
        (0, 0, 20, 10)
    );
    assert_eq!(
        at(Some(Rect {
            x0: 30.0,
            y0: 30.0,
            x1: 40.0,
            y1: 40.0
        })),
        (0, 0, 20, 10)
    );
    assert_eq!(
        at(Some(Rect {
            x0: 5.2,
            y0: 5.0,
            x1: 5.4,
            y1: 9.0
        })),
        (0, 0, 20, 10)
    );
    assert_eq!(at(None), (0, 0, 20, 10));
}

#[test]
fn a_step_fills_its_circle_and_each_number_looks_different() {
    let st = Style {
        color: [200, 30, 30],
        text_size: 20.0,
        ..Style::default()
    };
    let p = Picture {
        data: vec![255; 60 * 60 * 3],
        ..pic(60, 60, 3, 0)
    };
    let mut doc = Doc::default();
    doc.add(
        Shape::Step {
            at: Pt::new(30.0, 30.0),
        },
        st,
    );
    let one = export(&p, &doc, &font());
    doc.add(
        Shape::Step {
            at: Pt::new(30.0, 30.0),
        },
        st,
    );
    let two = export(&p, &doc, &font());
    // Radius is 15: the pixel 13 above the center is in the circle, 17 above is not.
    assert_eq!(px(&one, 30, 17), vec![200, 30, 30]);
    assert_eq!(px(&one, 30, 13), vec![255, 255, 255]);
    // The second step covers the first with its own number.
    assert_ne!(one.data, two.data);
}

#[test]
fn text_is_drawn_inside_its_box() {
    let st = Style {
        color: [0, 0, 0],
        text_size: 24.0,
        ..Style::default()
    };
    let p = Picture {
        data: vec![255; 100 * 60 * 3],
        ..pic(100, 60, 3, 0)
    };
    let mut doc = Doc::default();
    doc.add(
        Shape::Text {
            at: Pt::new(10.0, 10.0),
            text: "Hi".into(),
        },
        st,
    );
    let out = export(&p, &doc, &font());
    let dark = |x0: u32, y0: u32, x1: u32, y1: u32| {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| px(&out, x, y)[0] < 128)
            .count()
    };
    assert!(dark(10, 10, 50, 40) > 20, "ink in the box");
    assert_eq!(dark(0, 0, 100, 9), 0, "nothing above the box");
    assert_eq!(dark(60, 0, 100, 60), 0, "nothing far to the right");
}

#[test]
fn view_maps_picture_and_layer_both_ways() {
    let v = View {
        scale: 0.5,
        ox: 10.0,
        oy: 4.0,
    };
    assert_eq!(v.to_layer(Pt::new(100.0, 40.0)), Pt::new(40.0, 16.0));
    assert_eq!(v.to_picture(Pt::new(40.0, 16.0)), Pt::new(100.0, 40.0));
}

#[test]
fn block_grays_stay_in_range_and_differ_between_marks_and_places() {
    let grays: Vec<u8> = (1..=40).map(|id| block_gray(id, 0, 0)).collect();
    assert!(grays.iter().all(|g| (48..=207).contains(g)));
    assert!(
        grays.iter().any(|g| *g != grays[0]),
        "the same gray for every mark"
    );
    let places: Vec<u8> = (0..40).map(|i| block_gray(1, i, 3)).collect();
    assert!(
        places.iter().any(|g| *g != places[0]),
        "the same gray for every block"
    );
}
