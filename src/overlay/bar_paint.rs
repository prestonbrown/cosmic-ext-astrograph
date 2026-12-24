//! Draws the toolbar into a pixel buffer from its layout and state, in the theme's colors.

use super::bar_layout::{
    Dest, Item, KEYS_BUTTON, Label, Layout, SHUTTER_LABEL, TextKind, bar_label, save_label,
    timer_label, tooltip, tooltip_rect,
};
use super::canvas::{Canvas, FRect, Rgba};
use super::icons::{Icon, Icons};
use super::layout::IRect;
use super::text::Text;
use super::theme::{PANEL_ALPHA, Rgb, Theme};
use super::toolbar::Toolbar;
use crate::select::Mode;
use crate::settings::SaveTo;

/// Body text in logical pixels; hints and headings are a little smaller.
pub const BODY_PX: f32 = 14.0;
pub const SMALL_PX: f32 = 12.0;

/// Widths of body and small text in whole logical pixels, for the layout.
pub struct Widths<'a> {
    text: &'a Text,
    scale: f64,
}

impl<'a> Widths<'a> {
    pub fn new(text: &'a Text, scale: f64) -> Widths<'a> {
        Widths { text, scale }
    }

    fn of(&self, s: &str, px: f32) -> i32 {
        (f64::from(self.text.advance(s, px * self.scale as f32)) / self.scale).ceil() as i32
    }

    pub fn body(&self, s: &str) -> i32 {
        self.of(s, BODY_PX)
    }

    pub fn small(&self, s: &str) -> i32 {
        self.of(s, SMALL_PX)
    }
}

fn alpha(c: Rgb, a: u8) -> Rgba {
    [c[0], c[1], c[2], a]
}

/// Black or white, whichever reads better on `bg`.
pub fn on_color(bg: Rgb) -> Rgb {
    let lin = |v: u8| {
        let c = f64::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let l = 0.2126 * lin(bg[0]) + 0.7152 * lin(bg[1]) + 0.0722 * lin(bg[2]);
    // Contrast against white is 1.05 / (l + 0.05), against black (l + 0.05) / 0.05.
    if (l + 0.05) / 0.05 >= 1.05 / (l + 0.05) {
        [0, 0, 0]
    } else {
        [255, 255, 255]
    }
}

pub struct Painter<'a> {
    pub theme: &'a Theme,
    pub text: &'a Text,
    pub scale: f64,
}

impl Painter<'_> {
    fn px(&self, v: i32) -> f32 {
        v as f32 * self.scale as f32
    }

    /// `r` relative to the surface's top left, in real pixels.
    fn rect(&self, r: IRect, origin: IRect) -> FRect {
        FRect::new(
            self.px(r.x - origin.x),
            self.px(r.y - origin.y),
            self.px(r.w),
            self.px(r.h),
        )
    }

    pub(crate) fn put_text(
        &self,
        c: &mut Canvas,
        text: &str,
        r: FRect,
        left: Option<f32>,
        size: f32,
        color: Rgba,
    ) {
        let px = size * self.scale as f32;
        let (asc, desc) = self.text.vertical(px);
        let x = left.unwrap_or_else(|| r.x + (r.w - self.text.advance(text, px)) / 2.0);
        let baseline = r.y + (r.h + asc + desc) / 2.0;
        self.text.paint(c, x, baseline, text, px, color);
    }

    fn put_label(&self, c: &mut Canvas, l: &Label, origin: IRect) {
        let r = self.rect(l.rect, origin);
        let (size, color) = match l.kind {
            TextKind::Heading => (SMALL_PX, alpha(self.theme.text, 190)),
            TextKind::Body => (BODY_PX, alpha(self.theme.text, 255)),
            TextKind::Muted => (SMALL_PX, alpha(self.theme.text, 170)),
            TextKind::Key => (SMALL_PX, alpha(self.theme.text, 255)),
        };
        self.put_text(c, &l.text, r, Some(r.x), size, color);
    }

    /// Draws the whole toolbar. `canvas` is `layout.bounds` in real pixels.
    pub fn paint(&self, c: &mut Canvas, tb: &Toolbar, icons: &mut Icons) {
        let layout = tb.layout();
        let origin = layout.bounds;
        let t = self.theme;
        let radius = self.px(t.radius as i32);
        let outline = alpha(t.text, 46);
        let panel_fill = alpha(t.panel, PANEL_ALPHA);
        let well = alpha(t.text, 24);
        let hover = alpha(t.text, 30);
        let pressed = alpha(t.text, 56);
        let accent_ink = on_color(t.accent);
        c.clear();

        let boxes = [Some(layout.bar), layout.offer, layout.panel];
        for b in boxes.into_iter().flatten() {
            let r = self.rect(b, origin);
            c.fill_rrect(r, radius + 2.0, panel_fill);
            c.stroke_rrect(r, radius + 2.0, self.scale.round().max(1.0) as f32, outline);
        }
        // The segmented choice sits in a well.
        c.fill_rrect(self.rect(layout.segments, origin), radius, well);
        if let Some(row) = layout.timer_row {
            c.fill_rrect(self.rect(row, origin), radius, well);
        }

        for (item, r) in &layout.items {
            let fr = self.rect(*r, origin);
            let selected = match item {
                Item::Region => tb.mode == Mode::Region,
                Item::Window => tb.mode == Mode::Window,
                Item::Timer(x) => *x == tb.options.timer,
                _ => false,
            };
            let is_button = matches!(
                item,
                Item::Options | Item::Keys | Item::SetUp | Item::NotNow | Item::Close | Item::Undo
            );
            let state = if tb.pressed() == Some(*item) {
                Some(pressed)
            } else if tb.hover() == Some(*item) {
                Some(hover)
            } else {
                None
            };
            let mut ink = alpha(t.text, 255);
            if selected || *item == Item::SetUp {
                c.fill_rrect(fr, radius - 2.0, alpha(t.accent, 255));
                ink = alpha(accent_ink, 255);
            } else if is_button {
                c.fill_rrect(fr, radius - 2.0, well);
            }
            if let Some(s) = state {
                c.fill_rrect(fr, radius - 2.0, s);
            }
            if tb.focus() == Some(*item) {
                c.stroke_rrect(
                    fr.inset(-self.px(1)),
                    radius - 1.0,
                    self.px(2),
                    alpha(t.accent, 255),
                );
            }
            let ink_rgb = [ink[0], ink[1], ink[2]];
            match item {
                Item::Screen | Item::Window | Item::Region | Item::Options => {
                    let icon = match item {
                        Item::Screen => Icon::Screen,
                        Item::Window => Icon::Window,
                        Item::Region => Icon::Region,
                        _ => Icon::Options,
                    };
                    self.bar_button(
                        c,
                        fr,
                        icon,
                        bar_label(*item),
                        ink,
                        ink_rgb,
                        layout.icons_only,
                        tb,
                        icons,
                    );
                }
                Item::Timer(x) => self.put_text(c, timer_label(*x), fr, None, BODY_PX, ink),
                Item::SetUp => self.put_text(c, "Set up", fr, None, BODY_PX, ink),
                Item::NotNow => self.put_text(c, "Not now", fr, None, BODY_PX, ink),
                Item::Close => self.put_text(c, "OK", fr, None, BODY_PX, ink),
                Item::Undo => self.put_text(c, "Undo", fr, None, BODY_PX, ink),
                Item::KeysSwitch => self.row(c, fr, tb.keys_note(), tb.keys_set, false, icons, tb),
                Item::CopyToClipboard => self.row(
                    c,
                    fr,
                    "Copy to clipboard",
                    tb.options.copy_to_clipboard,
                    false,
                    icons,
                    tb,
                ),
                Item::ShutterSound => self.row(
                    c,
                    fr,
                    SHUTTER_LABEL,
                    tb.options.shutter_sound,
                    false,
                    icons,
                    tb,
                ),
                Item::Keys => self.put_text(c, KEYS_BUTTON, fr, None, SMALL_PX, ink),
                Item::Save(d) => {
                    let on = Dest::of(&tb.options.save_to) == *d;
                    let label = save_label(*d, folder_name(&tb.options.save_to).as_deref());
                    self.row(c, fr, &label, on, true, icons, tb);
                }
                Item::ShowPointer => self.row(
                    c,
                    fr,
                    "Show pointer",
                    tb.options.show_pointer,
                    false,
                    icons,
                    tb,
                ),
                Item::Remember => self.row(
                    c,
                    fr,
                    "Remember last selection",
                    tb.options.remember,
                    false,
                    icons,
                    tb,
                ),
                Item::ShowThumbnail => self.row(
                    c,
                    fr,
                    "Show thumbnail",
                    tb.options.show_thumbnail,
                    false,
                    icons,
                    tb,
                ),
                Item::ShowMagnifier => self.row(
                    c,
                    fr,
                    "Show magnifier",
                    tb.options.show_magnifier,
                    false,
                    icons,
                    tb,
                ),
            }
        }
        for l in &layout.labels {
            self.put_label(c, l, origin);
        }
        self.hint(c, tb, layout);
    }

    #[allow(clippy::too_many_arguments)]
    fn bar_button(
        &self,
        c: &mut Canvas,
        r: FRect,
        icon: Icon,
        label: &str,
        ink: Rgba,
        ink_rgb: Rgb,
        icons_only: bool,
        tb: &Toolbar,
        icons: &mut Icons,
    ) {
        let m = tb.metrics();
        let icon_px = self.px(m.icon).round() as u32;
        let pic = icons.get(icon, ink_rgb, icon_px);
        let text_w = self.text.advance(label, BODY_PX * self.scale as f32);
        let total = if icons_only {
            icon_px as f32
        } else {
            icon_px as f32 + self.px(m.gap) + text_w
        };
        let x0 = (r.x + (r.w - total) / 2.0).round();
        let y0 = (r.y + (r.h - icon_px as f32) / 2.0).round();
        c.blit_premultiplied_rgba(
            x0 as i32,
            y0 as i32,
            pic,
            icon_px as usize,
            icon_px as usize,
        );
        if !icons_only {
            self.put_text(
                c,
                label,
                r,
                Some(x0 + icon_px as f32 + self.px(m.gap)),
                BODY_PX,
                ink,
            );
        }
    }

    /// A radio button (`radio`) or a check box with its text.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        c: &mut Canvas,
        r: FRect,
        label: &str,
        on: bool,
        radio: bool,
        icons: &mut Icons,
        tb: &Toolbar,
    ) {
        let t = self.theme;
        let m = tb.metrics();
        let side = self.px(m.icon - 4);
        let bx = r.x + self.px(2);
        let by = (r.y + (r.h - side) / 2.0).round();
        let mark = FRect::new(bx.round(), by, side.round(), side.round());
        let rad = if radio { side / 2.0 } else { self.px(4) };
        let line = self.scale.round().max(1.0) as f32 * 1.5;
        if on {
            c.fill_rrect(mark, rad, alpha(t.accent, 255));
            if radio {
                c.fill_rrect(mark.inset(side * 0.3), side, alpha(on_color(t.accent), 255));
            } else {
                let ink = on_color(t.accent);
                let inner = mark.inset(side * 0.12).w.round().max(1.0) as u32;
                let pic = icons.get(Icon::Check, ink, inner);
                let off = ((mark.w - inner as f32) / 2.0).round();
                c.blit_premultiplied_rgba(
                    (mark.x + off) as i32,
                    (mark.y + off) as i32,
                    pic,
                    inner as usize,
                    inner as usize,
                );
            }
        } else {
            c.stroke_rrect(mark, rad, line, alpha(t.text, 150));
        }
        let left = mark.x + mark.w + self.px(m.gap);
        self.put_text(c, label, r, Some(left), BODY_PX, alpha(t.text, 255));
    }

    /// The hint under the hovered or focused bar button.
    fn hint(&self, c: &mut Canvas, tb: &Toolbar, layout: &Layout) {
        let Some(item) = tb.hover().or(tb.focus()) else {
            return;
        };
        let Some(text) = tooltip(item) else {
            return;
        };
        let w = Widths::new(self.text, self.scale);
        let Some(r) = tooltip_rect(layout, item, tb.screen(), w.small(text), tb.metrics()) else {
            return;
        };
        let t = self.theme;
        let fr = self.rect(r, layout.bounds);
        c.fill_rrect(fr, self.px(6), alpha(t.panel, 245));
        c.stroke_rrect(
            fr,
            self.px(6),
            self.scale.round().max(1.0) as f32,
            alpha(t.text, 60),
        );
        self.put_text(c, text, fr, None, SMALL_PX, alpha(t.text, 255));
    }
}

fn folder_name(s: &SaveTo) -> Option<String> {
    match s {
        SaveTo::Folder(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
