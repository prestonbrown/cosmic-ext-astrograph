//! Where the thumbnail cards sit and how they move, in logical pixels. No Wayland and no drawing.
//!
//! One layer surface per screen holds the whole stack, anchored to the bottom right corner. Card 0 is the oldest
//! and sits lowest; each newer one stands above it.

use crate::geometry::Rect;

/// Most cards on a screen at once.
pub const MAX_CARDS: usize = 3;
/// A card's size. The picture is fitted inside it.
pub const CARD_W: f64 = 220.0;
pub const CARD_H: f64 = 140.0;
/// Space between cards, and between the stack and the screen edges.
pub const GAP: f64 = 10.0;
pub const EDGE: f64 = 16.0;
/// The surface that holds the whole stack.
pub const SURFACE_W: i32 = (CARD_W + 2.0 * EDGE) as i32;
pub const SURFACE_H: i32 = (MAX_CARDS as f64 * (CARD_H + GAP) + EDGE) as i32;
/// Space around a card's picture.
pub const PICTURE_PAD: f64 = 6.0;
/// The action buttons that show on a hovered card.
pub const BUTTON_H: f64 = 28.0;
const BUTTON_PAD: f64 = 8.0;
const BUTTON_GAP: f64 = 6.0;

/// The resting place of card `slot` (0 is the lowest).
pub fn card_rect(slot: usize) -> Rect {
    let bottom = f64::from(SURFACE_H) - EDGE - slot as f64 * (CARD_H + GAP);
    Rect::new(
        f64::from(SURFACE_W) - EDGE - CARD_W,
        bottom - CARD_H,
        CARD_W,
        CARD_H,
    )
}

/// One button per weight in a row along the bottom of `card`; each is as wide as its share of the weights.
pub fn button_rects(card: Rect, weights: &[u32]) -> Vec<Rect> {
    let total = f64::from(weights.iter().sum::<u32>());
    if weights.is_empty() || total == 0.0 {
        return Vec::new();
    }
    let room = card.w - 2.0 * BUTTON_PAD - (weights.len() - 1) as f64 * BUTTON_GAP;
    let y = card.bottom() - BUTTON_PAD - BUTTON_H;
    let mut x = card.x + BUTTON_PAD;
    weights
        .iter()
        .map(|&weight| {
            let w = room * f64::from(weight) / total;
            let r = Rect::new(x, y, w, BUTTON_H);
            x += w + BUTTON_GAP;
            r
        })
        .collect()
}

/// The largest rectangle with a `w` x `h` picture's shape inside `card` less its padding, centered. The picture
/// is shrunk to fit and enlarged at most 2 times, so a tiny capture does not turn into a blur.
pub fn picture_rect(card: Rect, w: f64, h: f64) -> Rect {
    let room = Rect::new(
        card.x + PICTURE_PAD,
        card.y + PICTURE_PAD,
        card.w - 2.0 * PICTURE_PAD,
        card.h - 2.0 * PICTURE_PAD,
    );
    let k = (room.w / w).min(room.h / h).min(2.0);
    let (pw, ph) = ((w * k).round().max(1.0), (h * k).round().max(1.0));
    Rect::new(
        (room.x + (room.w - pw) / 2.0).round(),
        (room.y + (room.h - ph) / 2.0).round(),
        pw,
        ph,
    )
}

/// How long a card takes to slide in or out.
pub const SLIDE_MS: u64 = 220;

/// How far a card is from its resting place `elapsed_ms` into sliding in, in logical pixels to the right. It eases
/// out, so it arrives gently, and never moves back.
pub fn slide_in_offset(elapsed_ms: u64) -> f64 {
    let t = (elapsed_ms as f64 / SLIDE_MS as f64).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    (CARD_W + EDGE) * (1.0 - ease)
}

/// The offset `elapsed_ms` into sliding out from `from`, which is where a swipe left it. It eases in and ends past
/// the surface's right edge.
pub fn slide_out_offset(from: f64, elapsed_ms: u64) -> f64 {
    let t = (elapsed_ms as f64 / SLIDE_MS as f64).clamp(0.0, 1.0);
    let end = CARD_W + EDGE;
    from + (end - from).max(0.0) * t * t
}

/// The pointer-sensitive part of the surface when cards rest in `slots`: their resting rectangles.
pub fn input_rects(slots: &[usize]) -> Vec<Rect> {
    slots
        .iter()
        .filter(|&&s| s < MAX_CARDS)
        .map(|&s| card_rect(s))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_card_sits_in_the_corner_and_the_next_one_above_it() {
        // 220 + 2 * 16 wide; 3 * (140 + 10) + 16 high.
        assert_eq!((SURFACE_W, SURFACE_H), (252, 466));
        let a = card_rect(0);
        assert_eq!((a.x, a.y, a.w, a.h), (16.0, 310.0, 220.0, 140.0));
        let b = card_rect(1);
        assert_eq!((b.x, b.y), (16.0, 160.0));
        let c = card_rect(2);
        assert_eq!((c.x, c.y), (16.0, 10.0));
        // Nothing leaves the surface.
        assert!(c.y >= 0.0 && a.bottom() + EDGE <= f64::from(SURFACE_H));
    }

    #[test]
    fn buttons_share_the_card_width_by_weight_inside_its_padding() {
        let card = Rect::new(0.0, 0.0, 220.0, 140.0);
        let b = button_rects(card, &[1, 1, 1]);
        // (220 - 16 - 12) / 3 = 64
        assert_eq!(b.len(), 3);
        assert_eq!((b[0].x, b[0].w), (8.0, 64.0));
        assert_eq!(b[1].x, 78.0);
        assert_eq!(b[2].x, 148.0);
        assert_eq!(b[2].right(), 212.0);
        assert_eq!((b[0].y, b[0].h), (104.0, 28.0));
        assert!(button_rects(card, &[]).is_empty());
        // (220 - 16 - 12) = 192 shared 1 : 2 : 3 is 32, 64, 96.
        let w = button_rects(card, &[1, 2, 3]);
        assert_eq!(
            w.iter().map(|r| (r.x, r.w)).collect::<Vec<_>>(),
            [(8.0, 32.0), (46.0, 64.0), (116.0, 96.0)]
        );
        assert_eq!(w[2].right(), 212.0);
    }

    #[test]
    fn a_wide_picture_fills_the_card_width_and_is_centered_vertically() {
        let card = Rect::new(0.0, 0.0, 220.0, 140.0);
        // room 208 x 128; 3440x1440 fits by width: 208 x 87.07
        let p = picture_rect(card, 3440.0, 1440.0);
        assert_eq!((p.x, p.w, p.h), (6.0, 208.0, 87.0));
        assert_eq!(p.y, 27.0); // 6 + (128 - 87) / 2 = 26.5, rounded
    }

    #[test]
    fn a_tall_picture_fits_by_height_and_a_tiny_one_is_enlarged_at_most_twice() {
        let card = Rect::new(0.0, 0.0, 220.0, 140.0);
        let t = picture_rect(card, 100.0, 400.0);
        assert_eq!((t.h, t.w), (128.0, 32.0));
        let tiny = picture_rect(card, 20.0, 10.0);
        assert_eq!((tiny.w, tiny.h), (40.0, 20.0));
    }

    #[test]
    fn sliding_in_starts_off_the_edge_ends_at_rest_and_never_moves_back() {
        assert_eq!(slide_in_offset(0), CARD_W + EDGE);
        assert_eq!(slide_in_offset(SLIDE_MS), 0.0);
        assert_eq!(slide_in_offset(SLIDE_MS * 10), 0.0);
        let mut last = f64::MAX;
        let mut biggest_step: f64 = 0.0;
        // 60 frames per second
        for frame in 0..=14 {
            let o = slide_in_offset(frame * 16);
            assert!(o <= last, "moved back at frame {frame}");
            biggest_step = biggest_step.max(last.min(CARD_W + EDGE) - o);
            last = o;
        }
        // Eases out: the first frame is the largest step, and none jumps more than a third of the way.
        assert!(biggest_step < (CARD_W + EDGE) / 3.0, "step {biggest_step}");
    }

    #[test]
    fn sliding_out_continues_from_where_a_swipe_left_the_card() {
        assert_eq!(slide_out_offset(50.0, 0), 50.0);
        assert_eq!(slide_out_offset(50.0, SLIDE_MS), CARD_W + EDGE);
        // A card already past the edge stays put.
        assert_eq!(slide_out_offset(300.0, SLIDE_MS), 300.0);
        let mut last = 0.0;
        for frame in 0..=14 {
            let o = slide_out_offset(0.0, frame * 16);
            assert!(o >= last);
            last = o;
        }
    }

    #[test]
    fn input_covers_the_cards_on_show_and_no_more_than_the_stack_holds() {
        assert_eq!(input_rects(&[]).len(), 0);
        assert_eq!(input_rects(&[0, 1]), vec![card_rect(0), card_rect(1)]);
        assert_eq!(input_rects(&[2]), vec![card_rect(2)]);
        assert_eq!(input_rects(&[0, 9]), vec![card_rect(0)]);
    }
}
