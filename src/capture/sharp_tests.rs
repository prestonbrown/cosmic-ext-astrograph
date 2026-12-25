//! The window under test is 8x8 logical pixels of plain gray, and its screens are at scale 2. What the screen really
//! shows is a fine pattern: columns of 60 and 140 in turn, which are 100 on average. So a 60 or 140 in the result is
//! a real pixel, and a 100 comes from the window's own picture.

use super::*;

const OPAQUE_GRAY: Rgba = [100, 100, 100, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];

fn picture(w: u32, h: u32, at: impl Fn(u32, u32) -> Rgba) -> Picture {
    let bytes: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let [r, g, b, a] = at(i % w, i / w);
            [b, g, r, a]
        })
        .collect();
    Picture::from_bytes(
        &bytes,
        w,
        h,
        w * 4,
        PixelFormat::Argb8888,
        Transform::Normal,
    )
    .unwrap()
}

fn gray() -> Picture {
    picture(8, 8, |_, _| OPAQUE_GRAY)
}

/// The fine pattern, starting with 60 at even columns.
fn fine(x: u32) -> Rgba {
    let v = if x.is_multiple_of(2) { 60 } else { 140 };
    [v, v, v, 255]
}

/// Row `y` of a 16 pixels wide result, red channel.
fn row(picture: &Picture, y: u32) -> Vec<u8> {
    let rect = PixelRect::new(0, y, 16, 1);
    let line = premultiplied(picture, rect).unwrap();
    line.iter().map(|px| px[0]).collect()
}

fn pixel(picture: &Picture, x: u32, y: u32) -> Rgba {
    premultiplied(picture, PixelRect::new(x, y, 1, 1)).unwrap()[0]
}

fn view(screen: &Picture, at: (i64, i64)) -> View<'_> {
    View {
        plain: screen,
        shown: screen,
        at,
    }
}

fn result(own: &Picture, views: &[View]) -> (Picture, f64) {
    sharpen(own, own, (16, 16), views).unwrap()
}

const REAL: [u8; 16] = [
    60, 140, 60, 140, 60, 140, 60, 140, 60, 140, 60, 140, 60, 140, 60, 140,
];

#[test]
fn a_window_in_plain_sight_gets_every_pixel_from_its_screen() {
    let screen = picture(24, 24, |x, _| fine(x));
    let (sharp, share) = result(&gray(), &[view(&screen, (2, 4))]);
    assert_eq!(sharp.upright_size(), (16, 16));
    assert_eq!(share, 1.0);
    for y in 0..16 {
        assert_eq!(row(&sharp, y), REAL, "row {y}");
    }
}

#[test]
fn a_screen_stored_upside_down_gives_the_same_pixels() {
    // Stored rows run from the bottom up. The pattern is on the first upright row only.
    let bytes: Vec<u8> = (0..16 * 16)
        .flat_map(|i| {
            let [r, g, b, a] = if i / 16 == 15 {
                fine(i % 16)
            } else {
                OPAQUE_GRAY
            };
            [b, g, r, a]
        })
        .collect();
    let screen = Picture::from_bytes(
        &bytes,
        16,
        16,
        64,
        PixelFormat::Argb8888,
        Transform::Flipped180,
    )
    .unwrap();
    let (sharp, _) = result(&gray(), &[view(&screen, (0, 0))]);
    assert_eq!(row(&sharp, 0), REAL);
    assert_eq!(row(&sharp, 1), [100; 16]);
}

#[test]
fn what_covers_the_window_is_not_in_the_picture() {
    // Red covers the right half, columns 8 to 15. Two logical pixels beside it are left out as well.
    let screen = picture(16, 16, |x, _| if x < 8 { fine(x) } else { RED });
    let (sharp, share) = result(&gray(), &[view(&screen, (0, 0))]);
    for y in 0..16 {
        assert_eq!(
            row(&sharp, y),
            [
                60, 140, 60, 140, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100
            ],
            "row {y}"
        );
    }
    assert_eq!(share, 0.25);
}

#[test]
fn the_part_off_the_screen_is_filled_from_the_windows_own_picture() {
    // Six real pixels stick out on the left and four at the bottom.
    let screen = picture(40, 12, |x, _| fine(x));
    let (sharp, share) = result(&gray(), &[view(&screen, (-6, 0))]);
    assert_eq!(
        row(&sharp, 11),
        [
            100, 100, 100, 100, 100, 100, 60, 140, 60, 140, 60, 140, 60, 140, 60, 140
        ]
    );
    assert_eq!(row(&sharp, 12), [100; 16]);
    // 5 of 8 columns and 6 of 8 rows.
    assert_eq!(share, 0.46875);
}

#[test]
fn a_window_over_two_screens_takes_from_both() {
    let left = picture(20, 16, |x, _| fine(x));
    let right = picture(20, 16, |x, _| fine(x));
    let (sharp, share) = result(&gray(), &[view(&left, (12, 0)), view(&right, (-8, 0))]);
    assert_eq!(share, 1.0);
    assert_eq!(row(&sharp, 7), REAL);
}

#[test]
fn a_see_through_corner_stays_see_through() {
    // The screen shows the red desktop through the corner.
    let own = picture(
        8,
        8,
        |x, y| {
            if x < 2 && y < 2 { [0; 4] } else { OPAQUE_GRAY }
        },
    );
    let screen = picture(16, 16, |x, y| if x < 4 && y < 4 { RED } else { fine(x) });
    let (sharp, share) = result(&own, &[view(&screen, (0, 0))]);
    assert_eq!(pixel(&sharp, 0, 0), [0; 4]);
    assert_eq!(row(&sharp, 4), REAL, "the row below the corner");
    // 60 of 64 cells.
    assert_eq!(share, 0.9375);
}

#[test]
fn with_no_screen_to_take_from_the_picture_still_has_the_full_size() {
    let elsewhere = picture(16, 16, |x, _| fine(x));
    for views in [vec![], vec![view(&elsewhere, (16, 0))]] {
        let (sharp, share) = result(&gray(), &views);
        assert_eq!(sharp.upright_size(), (16, 16));
        assert_eq!(share, 0.0);
        assert_eq!(row(&sharp, 8), [100; 16]);
    }
}

#[test]
fn the_pointer_is_in_the_picture_but_not_in_the_comparison() {
    // The pointer is one green pixel at (3, 0) on the screen, and lies in the covered part of the window's own
    // picture as well.
    let covered = |x: u32| if x < 12 { fine(x) } else { RED };
    let plain = picture(16, 16, |x, _| covered(x));
    let shown = picture(
        16,
        16,
        |x, y| {
            if (x, y) == (3, 0) { GREEN } else { covered(x) }
        },
    );
    let own_shown = picture(8, 8, |x, _| if x > 5 { GREEN } else { OPAQUE_GRAY });
    let views = [View {
        plain: &plain,
        shown: &shown,
        at: (0, 0),
    }];
    let (sharp, _) = sharpen(&gray(), &own_shown, (16, 16), &views).unwrap();
    assert_eq!(pixel(&sharp, 3, 0), GREEN);
    assert_eq!(pixel(&sharp, 2, 0), [60, 60, 60, 255]);
    assert_eq!(pixel(&sharp, 5, 0), [140, 140, 140, 255]);
    assert_eq!(pixel(&sharp, 15, 0), GREEN);
}

#[test]
fn each_edge_of_the_window_is_rounded_to_a_real_pixel() {
    // At 1.25: 12.5 to 138.75 across, 25 to 101.25 down.
    let at = Placed::new(&Rect::new(10.0, 20.0, 101.0, 61.0), 1.25);
    assert_eq!((at.x, at.y, at.w, at.h), (13, 25, 126, 76));
    // Partly off the screen at 1.5: -15 to 135, -4.5 to 145.5.
    let at = Placed::new(&Rect::new(-10.0, -3.0, 100.0, 100.0), 1.5);
    assert_eq!((at.x, at.y, at.w, at.h), (-15, -5, 150, 151));
}
