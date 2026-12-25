//! Draws a screen's stack of cards into a pixel buffer, in the COSMIC theme's colors.

use std::collections::HashMap;

use super::image::Image;
use super::layout::{PAD, TIP_PAD, picture_rect, tip_rect};
use super::state::View;
use crate::geometry::Rect;
use crate::overlay::bar_paint::{Painter, SMALL_PX, on_color};
use crate::overlay::canvas::{Canvas, FRect, Rgba};
use crate::overlay::icons::Icons;
use crate::overlay::text::Text;
use crate::overlay::theme::{PANEL_ALPHA, Rgb, Theme};

/// A card's picture: its natural size in logical pixels, and the pixels at the screen's resolution.
pub struct Picture {
    pub logical: (f64, f64),
    pub pixels: Image,
}

fn rgba(c: Rgb, a: u8) -> Rgba {
    [c[0], c[1], c[2], a]
}

/// Width and height of a button's icon, in logical pixels.
const ICON: f64 = 20.0;
/// How strong the icons are on a card the pointer is not over.
const RESTING: f32 = 0.72;

fn card_radius(theme: &Theme) -> f32 {
    theme.radius + 2.0
}

/// The corner radius of a card's picture, `w` x `h` real pixels, in the same pixels. Its curve runs inside the card's
/// own, and a tiny or thin picture keeps its shape.
pub fn picture_radius(theme: &Theme, w: usize, h: usize, scale: f64) -> f32 {
    let radius = (card_radius(theme) - PAD as f32).clamp(2.0, 12.0) * scale as f32;
    radius.min(w.min(h) as f32 / 8.0)
}

/// `a` with `share` of the way back from `b`.
fn mix(a: Rgb, b: Rgb, share: f32) -> Rgb {
    std::array::from_fn(|i| {
        (f32::from(a[i]) * share + f32::from(b[i]) * (1.0 - share)).round() as u8
    })
}

/// `label` if it is at most `room` wide, else as much of its start as fits with "…" after it.
fn shortened(label: &str, room: f32, width: impl Fn(&str) -> f32) -> String {
    if width(label) <= room {
        return label.to_owned();
    }
    let mut kept: Vec<char> = label.chars().collect();
    while !kept.is_empty() {
        kept.pop();
        let text = kept.iter().collect::<String>().trim_end().to_owned() + "…";
        if width(&text) <= room {
            return text;
        }
    }
    String::new()
}

/// Where the picture of `card` goes in device pixels, and its size.
pub fn picture_pixels(card: Rect, logical: (f64, f64), scale: f64) -> (i32, i32, usize, usize) {
    let r = picture_rect(card, logical.0, logical.1);
    (
        (r.x * scale).round() as i32,
        (r.y * scale).round() as i32,
        (r.w * scale).round().max(1.0) as usize,
        (r.h * scale).round().max(1.0) as usize,
    )
}

/// Paints every view into `canvas`, whose pixels are `scale` times the logical ones.
pub fn paint(
    canvas: &mut Canvas,
    views: &[View],
    pictures: &HashMap<u32, &Picture>,
    theme: &Theme,
    text: &Text,
    icons: &mut Icons,
    scale: f64,
) {
    canvas.clear();
    let painter = Painter { theme, text, scale };
    let s = scale as f32;
    let fr = |r: Rect| {
        FRect::new(
            r.x as f32 * s,
            r.y as f32 * s,
            r.w as f32 * s,
            r.h as f32 * s,
        )
    };
    let radius = card_radius(theme) * s;
    let line = scale.round().max(1.0) as f32;
    for v in views {
        let card = fr(v.card);
        canvas.fill_rrect(card, radius, rgba(theme.panel, PANEL_ALPHA));
        if v.deleted {
            let edge = if v.hovered {
                rgba(theme.accent, 255)
            } else {
                rgba(theme.text, 46)
            };
            canvas.stroke_rrect(card, radius, line, edge);
            for (button, rect, under_pointer) in &v.buttons {
                let b = fr(*rect);
                let round = theme.radius.min(6.0) * s;
                let ink = if *under_pointer {
                    canvas.fill_rrect(b, round, rgba(theme.accent, 255));
                    on_color(theme.accent)
                } else {
                    canvas.stroke_rrect(b, round, line, rgba(theme.text, 90));
                    theme.text
                };
                painter.put_text(canvas, button.label(), b, None, SMALL_PX, rgba(ink, 255));
                let left = fr(Rect::new(v.card.x, v.card.y, rect.x - v.card.x, v.card.h));
                painter.put_text(
                    canvas,
                    "Deleted",
                    left,
                    None,
                    SMALL_PX,
                    rgba(theme.text, 255),
                );
            }
            continue;
        }
        if let Some(pic) = pictures.get(&v.id) {
            let (x, y, _, _) = picture_pixels(v.card, pic.logical, scale);
            let (w, h) = (pic.pixels.w, pic.pixels.h);
            canvas.blit_premultiplied_bgra(x, y, &pic.pixels.bgra, w, h);
            // Shows where the picture ends when it has the card's color.
            canvas.stroke_rrect(
                FRect::new(x as f32, y as f32, w as f32, h as f32),
                picture_radius(theme, w, h, scale),
                line,
                rgba(theme.text, 46),
            );
        }
        if v.hovered {
            canvas.stroke_rrect(card, radius, 2.0 * line, rgba(theme.accent, 255));
        } else {
            canvas.stroke_rrect(card, radius, line, rgba(theme.text, 46));
        }
        for (button, rect, under_pointer) in &v.buttons {
            let b = fr(*rect);
            let ink = if *under_pointer {
                canvas.fill_rrect(b, theme.radius.max(2.0) * s, rgba(theme.accent, 255));
                on_color(theme.accent)
            } else if v.hovered {
                theme.text
            } else {
                mix(theme.text, theme.panel, RESTING)
            };
            let px = (ICON * scale).round() as u32;
            let left = |at: f32, room: f32| (at + (room - px as f32) / 2.0).round() as i32;
            if let Some(icon) = button.icon() {
                canvas.blit_premultiplied_rgba(
                    left(b.x, b.w),
                    left(b.y, b.h),
                    icons.get(icon, ink, px),
                    px as usize,
                    px as usize,
                );
            }
        }
        if let Some((button, rect, _)) = v.buttons.iter().find(|b| b.2) {
            let width = |t: &str| text.advance(t, SMALL_PX * s) / s;
            let tip = tip_rect(v.card, *rect, f64::from(width(button.label())));
            let label = shortened(button.label(), (tip.w - 2.0 * TIP_PAD) as f32, width);
            let t = fr(tip);
            let round = theme.radius.min(6.0) * s;
            canvas.fill_rrect(t, round, rgba(theme.panel, 250));
            canvas.stroke_rrect(t, round, line, rgba(theme.text, 60));
            painter.put_text(canvas, &label, t, None, SMALL_PX, rgba(theme.text, 255));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumb::layout::{button_rects, card_rect};
    use crate::thumb::state::Button;

    fn buffer(w: usize, h: usize) -> Vec<u8> {
        vec![0; w * h * 4]
    }

    fn pixel(buf: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
        let a = (y * w + x) * 4;
        [buf[a + 2], buf[a + 1], buf[a], buf[a + 3]]
    }

    fn solid(w: usize, h: usize, bgra: [u8; 4]) -> Image {
        Image {
            w,
            h,
            bgra: bgra.repeat(w * h),
        }
    }

    #[test]
    fn the_picture_lands_where_the_layout_puts_it_and_the_surroundings_stay_clear() {
        let theme = Theme::default();
        let text = Text::load(None).expect("a font");
        let card = card_rect(0);
        let (w, h) = (306usize, 502usize);
        let mut buf = buffer(w, h);
        // The room is 224 x 140 from (22, 340), so a 2:1 picture is 224 x 112, 14 down.
        let logical = (448.0, 224.0);
        let (px, py, pw, ph) = picture_pixels(card, logical, 1.0);
        assert_eq!((px, py, pw, ph), (22, 354, 224, 112));
        let mut pictures = HashMap::new();
        let picture = Picture {
            logical,
            pixels: solid(pw, ph, [0, 0, 255, 255]),
        };
        pictures.insert(7, &picture);
        let view = View {
            id: 7,
            slot: 0,
            card,
            hovered: false,
            deleted: false,
            buttons: vec![],
        };
        paint(
            &mut Canvas::new(&mut buf, w, h),
            &[view],
            &pictures,
            &theme,
            &text,
            &mut Icons::default(),
            1.0,
        );
        // The middle of the picture is its red; far from the card nothing is drawn.
        assert_eq!(pixel(&buf, w, 126, 380), [255, 0, 0, 255]);
        assert_eq!(pixel(&buf, w, 5, 5), [0, 0, 0, 0]);
        assert_eq!(pixel(&buf, w, 126, 100), [0, 0, 0, 0]);
    }

    #[test]
    fn the_button_under_the_pointer_is_accent_colored_and_named_beside_it() {
        let theme = Theme::default();
        let text = Text::load(None).expect("a font");
        let card = card_rect(0);
        let (w, h) = (306usize, 502usize);
        let rects = button_rects(card, 3);
        let mk = |over: usize| View {
            id: 1,
            slot: 0,
            card,
            hovered: true,
            deleted: false,
            buttons: [Button::Copy, Button::Pin, Button::Delete]
                .iter()
                .zip(&rects)
                .enumerate()
                .map(|(i, (b, r))| (*b, *r, i == over))
                .collect(),
        };
        let mut buf = buffer(w, h);
        paint(
            &mut Canvas::new(&mut buf, w, h),
            &[mk(1)],
            &HashMap::new(),
            &theme,
            &text,
            &mut Icons::default(),
            1.0,
        );
        // The left edge of the middle button is filled, that of the first is the card.
        let left = |r: Rect| pixel(&buf, w, r.x as usize + 2, (r.y + r.h / 2.0) as usize);
        assert_eq!(left(rects[1])[..3], theme.accent);
        // The card is nearly opaque: 235 of 255 of each of the panel's channels, 37 33 33.
        assert_eq!(left(rects[0]), [34, 30, 30, 235]);
        // Its name is written left of it, and no other row has one.
        let written = |r: Rect| {
            let row = FRect::new(card.x as f32 + 8.0, r.y as f32, 214.0, r.h as f32);
            ink_box(&buf, w, row, theme.text, theme.panel)
        };
        let name = written(rects[1]).expect("a name");
        // The name ends the text padding short of the label's right edge, 6 from the button.
        let end = rects[1].x as f32 - 16.0;
        assert!(
            (end - 2.0..=end + 1.0).contains(&(name.x + name.w)),
            "{name:?}"
        );
        assert!(written(rects[0]).is_none() && written(rects[2]).is_none());
    }

    #[test]
    fn a_name_too_long_for_its_label_ends_in_dots() {
        // Every character is 1 wide.
        let wide = |t: &str| t.chars().count() as f32;
        assert_eq!(shortened("Copy text", 9.0, wide), "Copy text");
        assert_eq!(shortened("Copy text", 8.0, wide), "Copy te…");
        // No space before the dots.
        assert_eq!(shortened("Copy text", 6.0, wide), "Copy…");
        assert_eq!(shortened("Copy text", 0.5, wide), "");
    }

    #[test]
    fn a_picture_is_rounded_with_its_card_unless_it_is_small() {
        // The card's radius is 8 + 2, less the padding of 6.
        let theme = Theme::default();
        assert_eq!(picture_radius(&theme, 224, 140, 1.0), 4.0);
        assert_eq!(picture_radius(&theme, 448, 280, 2.0), 8.0);
        assert_eq!(picture_radius(&theme, 224, 16, 1.0), 2.0);
        assert_eq!(picture_radius(&theme, 8, 140, 1.0), 1.0);
    }

    #[test]
    fn at_a_larger_scale_everything_is_drawn_at_the_real_resolution() {
        let (x, y, w, h) = picture_pixels(card_rect(0), (448.0, 224.0), 1.5);
        assert_eq!((x, y, w, h), (33, 531, 336, 168));
    }

    /// The box around the pixels of `rect` (device pixels) that are nearer to `ink` than to `ground`.
    fn ink_box(buf: &[u8], w: usize, rect: FRect, ink: Rgb, ground: Rgb) -> Option<FRect> {
        let far = |p: [u8; 4], c: Rgb| -> i32 {
            (0..3)
                .map(|i| (i32::from(p[i]) - i32::from(c[i])).abs())
                .sum()
        };
        let mut found: Option<(usize, usize, usize, usize)> = None;
        for y in rect.y.ceil() as usize..(rect.y + rect.h).floor() as usize {
            for x in rect.x.ceil() as usize..(rect.x + rect.w).floor() as usize {
                let p = pixel(buf, w, x, y);
                if far(p, ink) < far(p, ground) {
                    let b = found.unwrap_or((x, y, x, y));
                    found = Some((b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y)));
                }
            }
        }
        found.map(|(x0, y0, x1, y1)| {
            FRect::new(
                x0 as f32,
                y0 as f32,
                (x1 - x0 + 1) as f32,
                (y1 - y0 + 1) as f32,
            )
        })
    }

    /// What is drawn in a button keeps this far from the button's edge, in logical pixels.
    const ROOM: f32 = 4.0;

    #[test]
    fn every_button_stays_on_the_card_beside_the_picture_and_its_content_has_room() {
        let dark = Theme::default();
        let light = Theme {
            panel: [0xf4, 0xf4, 0xf4],
            text: [0x1b, 0x1b, 0x1b],
            dark: false,
            ..Theme::default()
        };
        let text = Text::load(None).expect("a font");
        for (name, theme) in [("dark", &dark), ("light", &light)] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let mut stack = crate::thumb::state::Stack::new();
                stack.add(0);
                let corner = card_rect(0);
                // On the picture, away from every button.
                stack.pointer_move(
                    1000,
                    1000,
                    crate::geometry::Point::new(corner.x + 20.0, corner.y + 20.0),
                );
                let views = stack.views(1000);
                let v = &views[0];
                assert!(v.hovered);
                assert_eq!(v.buttons.len(), 4);
                let (w, h) = (
                    (f64::from(crate::thumb::layout::SURFACE_W) * scale).round() as usize,
                    (f64::from(crate::thumb::layout::SURFACE_H) * scale).round() as usize,
                );
                let mut buf = buffer(w, h);
                paint(
                    &mut Canvas::new(&mut buf, w, h),
                    &views,
                    &HashMap::new(),
                    theme,
                    &text,
                    &mut Icons::default(),
                    scale,
                );
                let widest = picture_rect(v.card, 1600.0, 1000.0);
                let mut before: Option<Rect> = None;
                for (button, r, _) in &v.buttons {
                    let at = format!("{} at {scale} in {name}", button.label());
                    assert!(
                        r.x >= v.card.x
                            && r.y >= v.card.y
                            && r.right() <= v.card.right()
                            && r.bottom() <= v.card.bottom(),
                        "{at}: outside the card"
                    );
                    let s = scale as f32;
                    let real = FRect::new(
                        r.x as f32 * s,
                        r.y as f32 * s,
                        r.w as f32 * s,
                        r.h as f32 * s,
                    );
                    let ink = ink_box(&buf, w, real, theme.text, theme.panel)
                        .unwrap_or_else(|| panic!("{at}: nothing drawn"));
                    let room = [
                        ink.x - real.x,
                        ink.y - real.y,
                        real.x + real.w - ink.x - ink.w,
                        real.y + real.h - ink.y - ink.h,
                    ]
                    .map(|d| d / s);
                    assert!(
                        room.iter().all(|d| *d >= ROOM),
                        "{at}: room left, top, right, bottom {room:?}"
                    );
                    assert!(
                        r.x >= widest.right()
                            || r.right() <= widest.x
                            || r.y >= widest.bottom()
                            || r.bottom() <= widest.y,
                        "{at}: covers the picture"
                    );
                    if let Some(b) = before {
                        assert!(
                            r.x >= b.right() + 4.0 || r.y >= b.bottom() + 4.0,
                            "{at}: too close to the one before"
                        );
                    }
                    before = Some(*r);
                }
            }
        }
    }
}
