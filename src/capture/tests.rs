//! Conversion of small hand-written pictures. The upright image in most tests is
//!
//! ```text
//! A B C
//! D E F
//! ```
//!
//! and each transform's picture is written out by hand from the definition on `Transform`.

use super::*;

/// Colors of the letters A to F: (10,11,12), (20,21,22) and so on.
fn rgb_of(letter: char) -> [u8; 3] {
    let n = (letter as u8 - b'A' + 1) * 10;
    [n, n + 1, n + 2]
}

/// A picture of `rows` (letters, one string per row) in Xrgb8888, which stores blue, green, red, padding.
fn letters(rows: &[&str], transform: Transform) -> Picture {
    let width = rows[0].len() as u32;
    let mut bytes = Vec::new();
    for row in rows {
        for letter in row.chars() {
            let [r, g, b] = rgb_of(letter);
            bytes.extend_from_slice(&[b, g, r, 0]);
        }
    }
    Picture::from_bytes(
        &bytes,
        width,
        rows.len() as u32,
        width * 4,
        PixelFormat::Xrgb8888,
        transform,
    )
    .unwrap()
}

fn expect_upright(rows: &[&str], transform: Transform) {
    let image = to_rgb(&letters(rows, transform)).unwrap();
    let expected: Vec<u8> = "ABCDEF".chars().flat_map(rgb_of).collect();
    assert_eq!(
        (image.width, image.height, image.channels),
        (3, 2, 3),
        "{transform:?}"
    );
    assert_eq!(image.data, expected, "{transform:?}");
}

#[test]
fn normal_is_unchanged() {
    expect_upright(&["ABC", "DEF"], Transform::Normal);
}

#[test]
fn rotate90_picture_is_the_image_turned_counter_clockwise() {
    expect_upright(&["CF", "BE", "AD"], Transform::Rotate90);
}

#[test]
fn rotate180_picture_is_the_image_upside_down_and_reversed() {
    expect_upright(&["FED", "CBA"], Transform::Rotate180);
}

#[test]
fn rotate270_picture_is_the_image_turned_clockwise() {
    expect_upright(&["DA", "EB", "FC"], Transform::Rotate270);
}

#[test]
fn flipped_picture_is_mirrored_left_to_right() {
    expect_upright(&["CBA", "FED"], Transform::Flipped);
}

#[test]
fn flipped90_picture_is_the_transpose() {
    expect_upright(&["AD", "BE", "CF"], Transform::Flipped90);
}

#[test]
fn flipped180_picture_is_mirrored_top_to_bottom() {
    expect_upright(&["DEF", "ABC"], Transform::Flipped180);
}

#[test]
fn flipped270_picture_is_the_transpose_turned_half_a_turn() {
    expect_upright(&["FC", "EB", "DA"], Transform::Flipped270);
}

#[test]
fn a_picture_with_row_padding_skips_the_padding() {
    // 2x2, stride 12 (4 spare bytes per row filled with 0xEE that must never show up).
    let [a, b, c, d] = ['A', 'B', 'C', 'D'].map(rgb_of);
    let px = |p: [u8; 3]| [p[2], p[1], p[0], 0];
    let mut bytes = Vec::new();
    for (l, r) in [(a, b), (c, d)] {
        bytes.extend_from_slice(&px(l));
        bytes.extend_from_slice(&px(r));
        bytes.extend_from_slice(&[0xEE; 4]);
    }
    let picture =
        Picture::from_bytes(&bytes, 2, 2, 12, PixelFormat::Xrgb8888, Transform::Normal).unwrap();
    let image = to_rgb(&picture).unwrap();
    assert_eq!(image.data, [a, b, c, d].concat());
}

fn one_pixel(format: PixelFormat, word: u32) -> Picture {
    Picture::from_bytes(&word.to_le_bytes(), 1, 1, 4, format, Transform::Normal).unwrap()
}

#[test]
fn eight_bit_formats_put_the_channels_in_order() {
    // Memory bytes of Argb8888 and Xrgb8888 run blue, green, red, then alpha or padding; Abgr8888 and
    // Xbgr8888 run red, green, blue, then alpha or padding.
    let argb = Picture::from_bytes(
        &[30, 20, 10, 255],
        1,
        1,
        4,
        PixelFormat::Argb8888,
        Transform::Normal,
    )
    .unwrap();
    let xrgb = Picture::from_bytes(
        &[30, 20, 10, 7],
        1,
        1,
        4,
        PixelFormat::Xrgb8888,
        Transform::Normal,
    )
    .unwrap();
    let abgr = Picture::from_bytes(
        &[10, 20, 30, 255],
        1,
        1,
        4,
        PixelFormat::Abgr8888,
        Transform::Normal,
    )
    .unwrap();
    let xbgr = Picture::from_bytes(
        &[10, 20, 30, 7],
        1,
        1,
        4,
        PixelFormat::Xbgr8888,
        Transform::Normal,
    )
    .unwrap();
    for picture in [argb, xrgb, abgr, xbgr] {
        assert_eq!(
            to_rgb(&picture).unwrap().data,
            [10, 20, 30],
            "{:?}",
            picture.format()
        );
    }
}

#[test]
fn ten_bit_formats_scale_to_eight_bits() {
    // Abgr2101010: red in the low 10 bits, then green, blue, and alpha in the top 2.
    let (r, g, b) = (1023u32, 512u32, 3u32);
    let word = 3 << 30 | b << 20 | g << 10 | r;
    assert_eq!(
        to_rgb(&one_pixel(PixelFormat::Abgr2101010, word))
            .unwrap()
            .data,
        [255, 128, 1]
    );
    assert_eq!(
        to_rgb(&one_pixel(PixelFormat::Xbgr2101010, word))
            .unwrap()
            .data,
        [255, 128, 1]
    );
    // Argb2101010: blue in the low 10 bits, green, red, alpha on top.
    let word = 3 << 30 | r << 20 | g << 10 | b;
    assert_eq!(
        to_rgb(&one_pixel(PixelFormat::Argb2101010, word))
            .unwrap()
            .data,
        [255, 128, 1]
    );
    assert_eq!(
        to_rgb(&one_pixel(PixelFormat::Xrgb2101010, word))
            .unwrap()
            .data,
        [255, 128, 1]
    );
}

#[test]
fn ten_bit_levels_round_to_the_nearest_eight_bit_level() {
    // 2 / 1023 * 255 = 0.50 stays 0 (0.4985), 3 gives 0.75 and rounds to 1; 1020 gives 254.25 and 1021 gives
    // 254.50 (a hair over), which rounds to 255.
    let red = |r: u32| {
        to_rgb(&one_pixel(PixelFormat::Abgr2101010, 3 << 30 | r))
            .unwrap()
            .data[0]
    };
    assert_eq!(
        [0, 1, 2, 3, 1020, 1021, 1023].map(red),
        [0, 0, 0, 1, 254, 255, 255]
    );
}

#[test]
fn rgba_alpha_comes_from_the_format() {
    let two_bit = |a: u32| {
        to_rgba(&one_pixel(PixelFormat::Abgr2101010, a << 30 | 1023))
            .unwrap()
            .data[3]
    };
    assert_eq!(
        (two_bit(0), two_bit(1), two_bit(2), two_bit(3)),
        (0, 85, 170, 255)
    );
    // Formats with only padding are opaque whatever the padding holds.
    let xrgb = Picture::from_bytes(
        &[1, 2, 3, 0],
        1,
        1,
        4,
        PixelFormat::Xrgb8888,
        Transform::Normal,
    )
    .unwrap();
    assert_eq!(to_rgba(&xrgb).unwrap().data, [3, 2, 1, 255]);
}

#[test]
fn rgba_turns_premultiplied_colors_into_straight_ones() {
    // Half-transparent red stored premultiplied: red 64 at alpha 128 is red 127.5, rounded to 128.
    let argb = Picture::from_bytes(
        &[0, 0, 64, 128],
        1,
        1,
        4,
        PixelFormat::Argb8888,
        Transform::Normal,
    )
    .unwrap();
    assert_eq!(to_rgba(&argb).unwrap().data, [128, 0, 0, 128]);
    // Fully transparent pixels carry no color.
    let clear = Picture::from_bytes(
        &[9, 9, 9, 0],
        1,
        1,
        4,
        PixelFormat::Argb8888,
        Transform::Normal,
    )
    .unwrap();
    assert_eq!(to_rgba(&clear).unwrap().data, [0, 0, 0, 0]);
    // Opaque pixels are untouched.
    let opaque = Picture::from_bytes(
        &[3, 2, 1, 255],
        1,
        1,
        4,
        PixelFormat::Argb8888,
        Transform::Normal,
    )
    .unwrap();
    assert_eq!(to_rgba(&opaque).unwrap().data, [1, 2, 3, 255]);
    // to_rgb keeps the stored colors.
    assert_eq!(to_rgb(&argb).unwrap().data, [64, 0, 0]);
}

#[test]
fn rgba_follows_the_transform_too() {
    let mut bytes = Vec::new();
    for letter in "CBAFED".chars() {
        let [r, g, b] = rgb_of(letter);
        bytes.extend_from_slice(&[b, g, r, 255]);
    }
    let picture =
        Picture::from_bytes(&bytes, 3, 2, 12, PixelFormat::Argb8888, Transform::Flipped).unwrap();
    let image = to_rgba(&picture).unwrap();
    let expected: Vec<u8> = "ABCDEF"
        .chars()
        .flat_map(|l| [rgb_of(l)[0], rgb_of(l)[1], rgb_of(l)[2], 255])
        .collect();
    assert_eq!(image.data, expected);
}

#[test]
fn the_upright_size_swaps_for_quarter_turns_only() {
    let size = |t| letters(&["AB", "CD", "EF"], t).upright_size();
    assert_eq!(size(Transform::Normal), (2, 3));
    assert_eq!(size(Transform::Rotate180), (2, 3));
    assert_eq!(size(Transform::Flipped), (2, 3));
    assert_eq!(size(Transform::Flipped180), (2, 3));
    for t in [
        Transform::Rotate90,
        Transform::Rotate270,
        Transform::Flipped90,
        Transform::Flipped270,
    ] {
        assert_eq!(size(t), (3, 2), "{t:?}");
    }
}

#[test]
fn memory_too_small_for_the_picture_is_an_error() {
    let short = Picture::from_bytes(&[0; 15], 2, 2, 8, PixelFormat::Xrgb8888, Transform::Normal);
    assert!(matches!(short, Err(Error::BadPicture(_))), "{short:?}");
    let narrow_stride =
        Picture::from_bytes(&[0; 64], 4, 2, 8, PixelFormat::Xrgb8888, Transform::Normal);
    assert!(matches!(narrow_stride, Err(Error::BadPicture(_))));
    let empty = Picture::from_bytes(&[0; 4], 0, 1, 4, PixelFormat::Xrgb8888, Transform::Normal);
    assert!(matches!(empty, Err(Error::BadPicture(_))));
}

#[test]
fn transforms_outside_the_eight_are_errors() {
    assert_eq!(Transform::from_wl(6), Ok(Transform::Flipped180));
    assert_eq!(Transform::from_wl(8), Err(Error::BadTransform(8)));
}

#[test]
fn eight_bit_formats_rank_before_ten_bit_and_alpha_follows_the_request() {
    let formats = [
        PixelFormat::Abgr2101010,
        PixelFormat::Xbgr2101010,
        PixelFormat::Abgr8888,
        PixelFormat::Xbgr8888,
        PixelFormat::Argb8888,
        PixelFormat::Xrgb8888,
    ];
    let best = |alpha| *formats.iter().min_by_key(|f| f.rank(alpha)).unwrap();
    assert_eq!(best(true), PixelFormat::Argb8888);
    assert_eq!(best(false), PixelFormat::Xrgb8888);
    let without_bgra: Vec<_> = formats
        .iter()
        .copied()
        .filter(|f| {
            matches!(
                f,
                PixelFormat::Abgr8888
                    | PixelFormat::Xbgr8888
                    | PixelFormat::Abgr2101010
                    | PixelFormat::Xbgr2101010
            )
        })
        .collect();
    let best_of = |alpha| *without_bgra.iter().min_by_key(|f| f.rank(alpha)).unwrap();
    assert_eq!(best_of(true), PixelFormat::Abgr8888);
    assert_eq!(best_of(false), PixelFormat::Xbgr8888);
    let only_ten_bit = [PixelFormat::Xbgr2101010, PixelFormat::Abgr2101010];
    assert_eq!(
        *only_ten_bit.iter().min_by_key(|f| f.rank(true)).unwrap(),
        PixelFormat::Abgr2101010
    );
}

#[test]
fn a_screen_has_the_same_scale_when_it_is_turned() {
    let mode = (2560, 1600);
    assert_eq!(screen_scale(mode, Rect::new(0.0, 0.0, 1280.0, 800.0)), 2.0);
    assert_eq!(screen_scale(mode, Rect::new(0.0, 0.0, 800.0, 1280.0)), 2.0);
    assert_eq!(
        screen_scale(mode, Rect::new(0.0, 0.0, 2048.0, 1280.0)),
        1.25
    );
}

#[test]
fn scale_is_the_pixel_to_logical_ratio_to_the_nearest_120th() {
    assert_eq!(scale_of(1920, 1920.0), 1.0);
    assert_eq!(scale_of(5120, 4096.0), 1.25);
    // 3440 / 1.5 = 2293.33 is reported as 2293; the ratio 1.50022 is still 1.5.
    assert_eq!(scale_of(3440, 2293.0), 1.5);
    assert_eq!(scale_of(3840, 1920.0), 2.0);
    // 4/3 is 160 steps of 1/120, not 133 steps of 1/100.
    assert_eq!(scale_of(1920, 1440.0), 160.0 / 120.0);
    assert_eq!(scale_of(100, 0.0), 1.0);
}

#[test]
fn the_screen_with_most_of_the_window_wins() {
    let rect = Rect {
        x: 1800.0,
        y: 100.0,
        w: 400.0,
        h: 300.0,
    };
    // On a 1920x1080 screen 120 of its 400 columns are visible; the other screen holds the rest.
    assert_eq!(overlap(&rect, 1920.0, 1080.0), 120.0 * 300.0);
    let on_right = Rect {
        x: -280.0,
        y: 100.0,
        w: 400.0,
        h: 300.0,
    };
    assert_eq!(overlap(&on_right, 1920.0, 1080.0), 120.0 * 300.0);
    // Fully off the screen: nothing.
    assert_eq!(
        overlap(
            &Rect {
                x: 2000.0,
                y: 0.0,
                w: 10.0,
                h: 10.0
            },
            1920.0,
            1080.0
        ),
        0.0
    );
}

#[test]
fn the_largest_weight_wins_and_the_first_of_equals() {
    assert_eq!(
        largest([("a", 1.0), ("b", 3.0), ("c", 2.0)].into_iter()),
        Some("b")
    );
    assert_eq!(largest([("a", 2.0), ("b", 2.0)].into_iter()), Some("a"));
    assert_eq!(largest(std::iter::empty::<(&str, f64)>()), None);
    // A window with nothing visible on any screen still has a screen: the first.
    assert_eq!(largest([("a", 0.0), ("b", 0.0)].into_iter()), Some("a"));
}

#[test]
fn a_window_is_visible_when_not_minimized_and_on_a_showing_workspace() {
    assert!(is_visible(false, &[true]));
    assert!(is_visible(false, &[false, true]));
    assert!(!is_visible(true, &[true]));
    assert!(!is_visible(false, &[false, false]));
    assert!(!is_visible(false, &[]));
}

#[test]
fn upright_pixel_reads_each_letter_through_every_transform() {
    let cases: [(&[&str], Transform); 8] = [
        (&["ABC", "DEF"], Transform::Normal),
        (&["CF", "BE", "AD"], Transform::Rotate90),
        (&["FED", "CBA"], Transform::Rotate180),
        (&["DA", "EB", "FC"], Transform::Rotate270),
        (&["CBA", "FED"], Transform::Flipped),
        (&["DEF", "ABC"], Transform::Flipped180),
        (&["AD", "BE", "CF"], Transform::Flipped90),
        (&["FC", "EB", "DA"], Transform::Flipped270),
    ];
    for (rows, transform) in cases {
        let picture = letters(rows, transform);
        let map = picture.map().unwrap();
        for (i, letter) in "ABCDEF".chars().enumerate() {
            let (x, y) = (i as u32 % 3, i as u32 / 3);
            let [r, g, b] = rgb_of(letter);
            assert_eq!(
                upright_pixel(&picture, map.as_slice(), x, y),
                Some([r, g, b, 255]),
                "{transform:?} ({x}, {y})"
            );
        }
        assert_eq!(upright_pixel(&picture, map.as_slice(), 3, 0), None);
        assert_eq!(upright_pixel(&picture, map.as_slice(), 0, 2), None);
    }
}

#[test]
fn a_new_window_is_waited_for_until_it_is_described_and_has_the_focus() {
    use state::needs_wait;
    let ms = Duration::from_millis;
    // new, nothing known yet
    assert!(needs_wait(false, false, ms(5)));
    // described but the focus has not moved to it yet
    assert!(needs_wait(true, false, ms(100)));
    // described and focused
    assert!(!needs_wait(true, true, ms(100)));
    // described a while ago, focus elsewhere (a window that never takes focus)
    assert!(!needs_wait(true, false, ms(300)));
    // never described, but long enough ago to give up
    assert!(needs_wait(false, true, ms(1999)));
    assert!(!needs_wait(false, true, ms(2000)));
}

#[test]
fn a_window_takes_its_scale_and_its_pixels_from_the_screens_like_the_one_showing_most_of_it() {
    let (big, small) = (
        Rect::new(100.0, 0.0, 800.0, 600.0),
        Rect::new(-700.0, 0.0, 800.0, 600.0),
    );
    let on = |screens: &[(&'static str, Rect, f64, f64)]| on_scaled(screens.iter().copied());
    // Mostly on a screen at 2, with a strip on one at 1: only the first has its real pixels.
    assert_eq!(
        on(&[("a", small, 1.0, 1.0), ("b", big, 9.0, 2.0)]),
        Some(OnScaled {
            rect: big,
            scale: 2.0,
            screens: vec![("b", big)],
        })
    );
    // Two screens of one scale.
    assert_eq!(
        on(&[("a", small, 1.0, 1.5), ("b", big, 9.0, 1.5)]),
        Some(OnScaled {
            rect: big,
            scale: 1.5,
            screens: vec![("a", small), ("b", big)],
        })
    );
    // Mostly on a screen at 1: the window's own picture is right as it is.
    assert_eq!(on(&[("a", big, 9.0, 1.0), ("b", small, 1.0, 2.0)]), None);
    assert_eq!(on(&[]), None);
}
