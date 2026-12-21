//! Draws a screen's stack of cards into a pixel buffer, in the COSMIC theme's colors.

use std::collections::HashMap;

use super::image::Image;
use super::layout::picture_rect;
use super::state::View;
use crate::geometry::Rect;
use crate::overlay::bar_paint::{BODY_PX, Painter, on_color};
use crate::overlay::canvas::{Canvas, FRect, Rgba};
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
    let radius = (theme.radius + 2.0) * s;
    let line = scale.round().max(1.0) as f32;
    for v in views {
        let card = fr(v.card);
        canvas.fill_rrect(card, radius, rgba(theme.panel, PANEL_ALPHA));
        if let Some(pic) = pictures.get(&v.id) {
            let (x, y, _, _) = picture_pixels(v.card, pic.logical, scale);
            canvas.blit_premultiplied_bgra(x, y, &pic.pixels.bgra, pic.pixels.w, pic.pixels.h);
        }
        if v.hovered {
            canvas.stroke_rrect(card, radius, 2.0 * line, rgba(theme.accent, 255));
        } else {
            canvas.stroke_rrect(card, radius, line, rgba(theme.text, 46));
        }
        for (button, rect, under_pointer) in &v.buttons {
            let b = fr(*rect);
            let (fill, ink) = if *under_pointer {
                (rgba(theme.accent, 255), on_color(theme.accent))
            } else {
                (rgba(theme.panel, 245), theme.text)
            };
            canvas.fill_rrect(b, (theme.radius - 2.0).max(2.0) * s, fill);
            canvas.stroke_rrect(
                b,
                (theme.radius - 2.0).max(2.0) * s,
                line,
                rgba(theme.text, 46),
            );
            painter.put_text(canvas, button.label(), b, None, BODY_PX, rgba(ink, 255));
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
        let (w, h) = (252usize, 466usize);
        let mut buf = buffer(w, h);
        // A picture that fits the card exactly by width: 208 x 128 room, so 2:1 wide is 208 x 104.
        let logical = (416.0, 208.0);
        let (px, py, pw, ph) = picture_pixels(card, logical, 1.0);
        assert_eq!((px, py, pw, ph), (22, 328, 208, 104));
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
            buttons: vec![],
        };
        paint(
            &mut Canvas::new(&mut buf, w, h),
            &[view],
            &pictures,
            &theme,
            &text,
            1.0,
        );
        // The middle of the picture is its red; far from the card nothing is drawn.
        assert_eq!(pixel(&buf, w, 126, 380), [255, 0, 0, 255]);
        assert_eq!(pixel(&buf, w, 5, 5), [0, 0, 0, 0]);
        assert_eq!(pixel(&buf, w, 126, 100), [0, 0, 0, 0]);
    }

    #[test]
    fn hover_draws_buttons_and_the_one_under_the_pointer_is_accent_colored() {
        let theme = Theme::default();
        let text = Text::load(None).expect("a font");
        let card = card_rect(0);
        let (w, h) = (252usize, 466usize);
        let rects = button_rects(card, &[1, 1, 1]);
        let mk = |over: usize| View {
            id: 1,
            slot: 0,
            card,
            hovered: true,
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
            1.0,
        );
        // A spot inside the middle button but away from its text, then the same in the first.
        let (mx, my) = ((rects[1].x + 4.0) as usize, (rects[1].y + 4.0) as usize);
        assert_eq!(
            pixel(&buf, w, mx, my),
            [theme.accent[0], theme.accent[1], theme.accent[2], 255]
        );
        let (fx, fy) = ((rects[0].x + 4.0) as usize, (rects[0].y + 4.0) as usize);
        let first = pixel(&buf, w, fx, fy);
        assert_ne!(first, pixel(&buf, w, mx, my));
        // The button is the panel's color, almost opaque over the card.
        assert!(first[3] >= 250);
        assert_ne!(first[..3], theme.accent);
    }

    #[test]
    fn at_a_larger_scale_everything_is_drawn_at_the_real_resolution() {
        let (x, y, w, h) = picture_pixels(card_rect(0), (416.0, 208.0), 1.5);
        assert_eq!((x, y, w, h), (33, 492, 312, 156));
    }
}
