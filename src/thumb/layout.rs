//! Where the thumbnail cards sit and how they move, in logical pixels. No Wayland and no drawing.
//!
//! One layer surface per screen holds the whole stack, anchored to the bottom right corner. Card 0 is the oldest
//! and sits lowest; each newer one stands above it.

use crate::geometry::Rect;

/// Most cards on a screen at once.
pub const MAX_CARDS: usize = 3;
/// A card's size: the picture on the left, the column of buttons on the right.
pub const CARD_W: f64 = 274.0;
pub const CARD_H: f64 = 152.0;
/// Space between cards, and between the stack and the screen edges.
pub const GAP: f64 = 10.0;
pub const EDGE: f64 = 16.0;
/// The surface that holds the whole stack.
pub const SURFACE_W: i32 = (CARD_W + 2.0 * EDGE) as i32;
pub const SURFACE_H: i32 = (MAX_CARDS as f64 * (CARD_H + GAP) + EDGE) as i32;
/// Space between a card's edge, its picture and its buttons.
pub const PAD: f64 = 6.0;
/// A button's width and height.
pub const BUTTON: f64 = 32.0;
/// The label beside the button under the pointer: its height, and the space at each end of its text.
const TIP_H: f64 = 26.0;
/// The box that says a picture was deleted, and its Undo button's width.
const DELETED_W: f64 = 160.0;
const DELETED_H: f64 = 40.0;
const UNDO_W: f64 = 64.0;
pub const TIP_PAD: f64 = 10.0;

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

/// `n` buttons in a column down the right side of `card`, spread over its height.
pub fn button_rects(card: Rect, n: usize) -> Vec<Rect> {
    let room = card.h - 2.0 * PAD - BUTTON;
    let step = if n > 1 { room / (n - 1) as f64 } else { 0.0 };
    (0..n)
        .map(|i| {
            Rect::new(
                card.right() - PAD - BUTTON,
                card.y + PAD + i as f64 * step,
                BUTTON,
                BUTTON,
            )
        })
        .collect()
}

/// The part of `card` left of the buttons, where the picture and a button's label go.
fn picture_room(card: Rect) -> Rect {
    Rect::new(
        card.x + PAD,
        card.y + PAD,
        card.w - 3.0 * PAD - BUTTON,
        card.h - 2.0 * PAD,
    )
}

/// The box of the label for `button`, left of it and level with it, for text `text_w` wide. A long text gets the
/// width of the picture's part of the card and no more.
pub fn tip_rect(card: Rect, button: Rect, text_w: f64) -> Rect {
    let room = picture_room(card);
    let w = (text_w + 2.0 * TIP_PAD).ceil().min(room.w);
    Rect::new(
        room.right() - w,
        button.y + (button.h - TIP_H) / 2.0,
        w,
        TIP_H,
    )
}

/// Where a picture `w` x `h` goes on `card`: as large as fits left of the buttons, centered there, and enlarged at
/// most twice.
pub fn picture_rect(card: Rect, w: f64, h: f64) -> Rect {
    let room = picture_room(card);
    let k = (room.w / w).min(room.h / h).min(2.0);
    let (pw, ph) = ((w * k).round().max(1.0), (h * k).round().max(1.0));
    Rect::new(
        (room.x + (room.w - pw) / 2.0).round(),
        (room.y + (room.h - ph) / 2.0).round(),
        pw,
        ph,
    )
}

/// What stands in a deleted card's place: "Deleted" and an Undo button. It is level with the middle of the card,
/// so Undo is nowhere near where Delete was pressed.
pub fn deleted_rect(card: Rect) -> Rect {
    Rect::new(
        card.right() - DELETED_W,
        card.y + (card.h - DELETED_H) / 2.0,
        DELETED_W,
        DELETED_H,
    )
}

/// The Undo button at the right end of `deleted`.
pub fn undo_rect(deleted: Rect) -> Rect {
    Rect::new(
        deleted.right() - PAD - UNDO_W,
        deleted.y + PAD,
        UNDO_W,
        deleted.h - 2.0 * PAD,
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

/// The pointer-sensitive part of the surface when cards rest in `slots`, each with whether it is deleted: the
/// resting rectangles of what is drawn there.
pub fn input_rects(slots: &[(usize, bool)]) -> Vec<Rect> {
    slots
        .iter()
        .filter(|&&(s, _)| s < MAX_CARDS)
        .map(|&(s, deleted)| {
            if deleted {
                deleted_rect(card_rect(s))
            } else {
                card_rect(s)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_card_sits_in_the_corner_and_the_next_one_above_it() {
        // 274 + 2 * 16 wide; 3 * (152 + 10) + 16 high.
        assert_eq!((SURFACE_W, SURFACE_H), (306, 502));
        let a = card_rect(0);
        assert_eq!((a.x, a.y, a.w, a.h), (16.0, 334.0, 274.0, 152.0));
        let b = card_rect(1);
        assert_eq!((b.x, b.y), (16.0, 172.0));
        let c = card_rect(2);
        assert_eq!((c.x, c.y), (16.0, 10.0));
        // Nothing leaves the surface.
        assert!(c.y >= 0.0 && a.bottom() + EDGE <= f64::from(SURFACE_H));
    }

    #[test]
    fn buttons_stand_in_a_column_on_the_right_from_the_top_padding_to_the_bottom_one() {
        let card = Rect::new(100.0, 50.0, 274.0, 152.0);
        // x: 100 + 274 - 6 - 32 = 336. y: 56, then every (152 - 12 - 32) / 3 = 36, the last ending at 196.
        let b = button_rects(card, 4);
        assert_eq!(
            b.iter().map(|r| (r.x, r.y, r.w, r.h)).collect::<Vec<_>>(),
            [
                (336.0, 56.0, 32.0, 32.0),
                (336.0, 92.0, 32.0, 32.0),
                (336.0, 128.0, 32.0, 32.0),
                (336.0, 164.0, 32.0, 32.0)
            ]
        );
        assert!(button_rects(card, 0).is_empty());
        assert_eq!(button_rects(card, 1)[0].y, 56.0);
    }

    #[test]
    fn a_label_stands_left_of_its_button_and_never_leaves_the_card() {
        let card = Rect::new(0.0, 0.0, 274.0, 152.0);
        let last = button_rects(card, 4)[3];
        // The room for the picture is 6 to 230 across. The button is 114 to 146 down, the label 26 high.
        let short = tip_rect(card, last, 40.0);
        assert_eq!((short.x, short.y, short.w), (170.0, 117.0, 60.0));
        let long = tip_rect(card, last, 500.0);
        assert_eq!((long.x, long.w, long.right()), (6.0, 224.0, 230.0));
    }

    #[test]
    fn a_wide_picture_fills_the_width_beside_the_buttons_and_is_centered_vertically() {
        let card = Rect::new(0.0, 0.0, 274.0, 152.0);
        // room 224 x 140; 3440x1440 fits by width: 224 x 93.77
        let p = picture_rect(card, 3440.0, 1440.0);
        assert_eq!((p.x, p.w, p.h), (6.0, 224.0, 94.0));
        assert_eq!(p.y, 29.0); // 6 + (140 - 94) / 2
    }

    #[test]
    fn a_tall_picture_fits_by_height_and_a_tiny_one_is_enlarged_at_most_twice() {
        let card = Rect::new(0.0, 0.0, 274.0, 152.0);
        let t = picture_rect(card, 100.0, 400.0);
        assert_eq!((t.h, t.w), (140.0, 35.0));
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
        assert_eq!(
            input_rects(&[(0, false), (1, false)]),
            vec![card_rect(0), card_rect(1)]
        );
        assert_eq!(input_rects(&[(2, false)]), vec![card_rect(2)]);
        assert_eq!(input_rects(&[(0, false), (9, false)]), vec![card_rect(0)]);
    }
}
