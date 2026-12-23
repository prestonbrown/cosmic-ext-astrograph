//! Where every part of the toolbar goes, in logical pixels on the screen that shows it. Pure arithmetic on whole
//! pixels in multiples of four, so edges land on real pixels at scales 1, 1.25, 1.5 and 2.

use super::keys::HELP;
use super::layout::IRect;
use crate::geometry::Point;
use crate::settings::{SaveTo, Timer};

/// Which of the four places "save to" can point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dest {
    Screenshots,
    Desktop,
    Clipboard,
    Other,
}

impl Dest {
    pub fn of(save_to: &SaveTo) -> Dest {
        match save_to {
            SaveTo::Screenshots => Dest::Screenshots,
            SaveTo::Desktop => Dest::Desktop,
            SaveTo::Clipboard => Dest::Clipboard,
            SaveTo::Folder(_) => Dest::Other,
        }
    }
}

/// Everything that can be pointed at or reached by key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Screen,
    Window,
    Region,
    Options,
    Save(Dest),
    Timer(Timer),
    ShowPointer,
    Remember,
    ShowThumbnail,
    ShowMagnifier,
    CopyToClipboard,
    ShutterSound,
    /// Opens the list of keys.
    Keys,
    SetUp,
    NotNow,
    Close,
}

/// The switch for the sound of a picture being taken.
pub const SHUTTER_LABEL: &str = "Shutter sound";

/// What the first-run line says.
#[derive(Clone, Debug, PartialEq)]
pub enum Offer {
    None,
    /// Asking whether to set up the keys.
    Ask,
    /// Showing what setting them up did.
    Done(Vec<String>),
}

/// What a piece of text is for, which decides its size and color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Heading,
    Body,
    Muted,
    /// A key's name in the list of keys.
    Key,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub rect: IRect,
    pub kind: TextKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub pad: i32,
    pub inner: i32,
    pub item_h: i32,
    pub icon: i32,
    pub gap: i32,
    pub x_pad: i32,
    pub row_h: i32,
    pub panel_pad: i32,
    pub stack_gap: i32,
    pub margin_bottom: i32,
    pub margin_side: i32,
    pub tip_h: i32,
}

impl Metrics {
    pub fn new(compact: bool) -> Metrics {
        if compact {
            Metrics {
                pad: 4,
                inner: 4,
                item_h: 28,
                icon: 16,
                gap: 8,
                x_pad: 8,
                row_h: 28,
                panel_pad: 8,
                stack_gap: 8,
                margin_bottom: 48,
                margin_side: 16,
                tip_h: 28,
            }
        } else {
            Metrics {
                pad: 8,
                inner: 4,
                item_h: 32,
                icon: 20,
                gap: 8,
                x_pad: 12,
                row_h: 36,
                panel_pad: 12,
                stack_gap: 8,
                margin_bottom: 48,
                margin_side: 16,
                tip_h: 28,
            }
        }
    }

    pub fn bar_h(&self) -> i32 {
        2 * self.pad + self.item_h + 2 * self.inner
    }
}

/// The part of the toolbar the screen shows, from a snapshot of its state.
pub struct Inputs<'a> {
    pub screen: (i32, i32),
    pub offer: &'a Offer,
    /// Whether the options panel is open.
    pub panel_open: bool,
    /// Whether the open panel is the list of keys instead of the options.
    pub keys_open: bool,
    /// The first-run line is reserved in the surface even when it is closed again, so the surface keeps its size.
    pub reserve_offer: bool,
    pub folder_name: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// The toolbar's surface: everything below fits in it.
    pub bounds: IRect,
    pub bar: IRect,
    pub segments: IRect,
    pub offer: Option<IRect>,
    pub panel: Option<IRect>,
    /// Buttons and rows in the order Tab visits them.
    pub items: Vec<(Item, IRect)>,
    pub labels: Vec<Label>,
    /// The two timer-row groups and the like share a backing rectangle.
    pub timer_row: Option<IRect>,
    pub icons_only: bool,
}

pub fn up4(v: i32) -> i32 {
    (v + 3) / 4 * 4
}

/// The label of a bar button.
pub fn bar_label(item: Item) -> &'static str {
    match item {
        Item::Screen => "Screen",
        Item::Window => "Window",
        Item::Region => "Region",
        _ => "Options",
    }
}

/// The hint under a bar button.
pub fn tooltip(item: Item) -> Option<&'static str> {
    Some(match item {
        Item::Screen => "Screen \u{b7} Enter",
        Item::Window => "Window \u{b7} Space",
        Item::Region => "Region \u{b7} Space",
        Item::Options => "Options \u{b7} O",
        _ => return None,
    })
}

pub fn save_label(dest: Dest, folder_name: Option<&str>) -> String {
    match dest {
        Dest::Screenshots => "Pictures/Screenshots".into(),
        Dest::Desktop => "Desktop".into(),
        Dest::Clipboard => "Clipboard only".into(),
        Dest::Other => match folder_name {
            Some(n) => format!("Other folder: {n}"),
            None => "Other folder\u{2026}".into(),
        },
    }
}

pub fn timer_label(t: Timer) -> &'static str {
    match t {
        Timer::None => "None",
        Timer::Secs5 => "5 s",
        Timer::Secs10 => "10 s",
    }
}

pub const KEYS_BUTTON: &str = "Keys  ?";
const HELP_LINE: i32 = 20;
pub const OFFER_QUESTION: &str = "Use Super+Shift+S and Print Screen for this?";
pub const OFFER_KEYS: &str = "Shift+Print Screen: desktop. Alt+Print Screen: window.";
pub const OFFER_UNDO: &str = "Undo any time with: cosmic-ext-astrograph keys remove";
pub const FOLDER_NOTE: &str =
    "Other folder closes this screen to pick a folder. Press the key again afterward.";

/// Breaks `text` into lines no wider than `max` by `width`, at spaces. A word wider than `max` gets a line.
pub fn wrap(text: &str, max: i32, width: &dyn Fn(&str) -> i32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if width(&format!("{line} {word}")) <= max => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

/// Lays everything out. `width` is the logical width of body text; small text is measured with `small`.
pub fn layout(
    m: &Metrics,
    input: &Inputs,
    width: &dyn Fn(&str) -> i32,
    small: &dyn Fn(&str) -> i32,
) -> Layout {
    let (sw, sh) = input.screen;
    let max_w = (sw - 2 * m.margin_side).max(0);
    let button_w = |label: &str, icons_only: bool| {
        if icons_only {
            up4(2 * m.x_pad + m.icon)
        } else {
            up4(2 * m.x_pad + m.icon + m.gap + width(label))
        }
    };
    let bar_w = |icons_only: bool| {
        let seg: i32 = [Item::Screen, Item::Window, Item::Region]
            .iter()
            .map(|i| button_w(bar_label(*i), icons_only))
            .sum();
        m.pad + 2 * m.inner + seg + m.gap + button_w("Options", icons_only) + m.pad
    };
    let icons_only = bar_w(false) > max_w;
    let total_w = bar_w(icons_only);
    let bar_h = m.bar_h();
    let bar_x = ((sw - total_w) / 2).max(0) / 4 * 4;
    let bar_y = (sh - m.margin_bottom - bar_h).max(0) / 4 * 4;
    let bar = IRect::new(bar_x, bar_y, total_w, bar_h);

    let mut items = Vec::new();
    let mut labels = Vec::new();
    let seg_w: i32 = [Item::Screen, Item::Window, Item::Region]
        .iter()
        .map(|i| button_w(bar_label(*i), icons_only))
        .sum();
    let segments = IRect::new(
        bar.x + m.pad,
        bar.y + m.pad,
        seg_w + 2 * m.inner,
        m.item_h + 2 * m.inner,
    );
    let mut x = segments.x + m.inner;
    for item in [Item::Screen, Item::Window, Item::Region] {
        let w = button_w(bar_label(item), icons_only);
        items.push((item, IRect::new(x, segments.y + m.inner, w, m.item_h)));
        x += w;
    }
    let options_w = button_w("Options", icons_only);
    items.push((
        Item::Options,
        IRect::new(segments.right() + m.gap, segments.y, options_w, segments.h),
    ));

    // The first-run line sits right above the bar.
    let offer_h = if m.item_h < 32 { 112 } else { 124 };
    let offer_w = up4((width(OFFER_QUESTION)
        .max(small(OFFER_UNDO))
        .max(small(OFFER_KEYS))
        + 2 * m.panel_pad)
        .max(total_w)
        .min(max_w));
    let offer_rect = IRect::new(
        (bar.x + (bar.w - offer_w) / 2).clamp(0, (sw - offer_w).max(0)) / 4 * 4,
        (bar.y - m.stack_gap - offer_h).max(0),
        offer_w,
        offer_h,
    );
    let show_offer = !matches!(input.offer, Offer::None);
    let mut offer_items = Vec::new();
    let mut offer_labels = Vec::new();
    if show_offer {
        let inner_w = offer_rect.w - 2 * m.panel_pad;
        let lines: Vec<(String, TextKind)> = match input.offer {
            Offer::Ask => vec![
                (OFFER_QUESTION.to_owned(), TextKind::Body),
                (OFFER_KEYS.to_owned(), TextKind::Muted),
                (OFFER_UNDO.to_owned(), TextKind::Muted),
            ],
            Offer::Done(lines) => lines
                .iter()
                .take(3)
                .flat_map(|l| wrap(l, inner_w, width))
                .map(|l| (l, TextKind::Body))
                .take(3)
                .collect(),
            Offer::None => Vec::new(),
        };
        let mut y = offer_rect.y + m.panel_pad;
        for (text, kind) in lines {
            offer_labels.push(Label {
                text,
                rect: IRect::new(offer_rect.x + m.panel_pad, y, inner_w, 20),
                kind,
            });
            y += 20;
        }
        let by = offer_rect.bottom() - m.panel_pad - m.item_h;
        match input.offer {
            Offer::Ask => {
                let (a, b) = (
                    up4(width("Not now") + 2 * m.x_pad),
                    up4(width("Set up") + 2 * m.x_pad),
                );
                let right = offer_rect.right() - m.panel_pad;
                offer_items.push((
                    Item::NotNow,
                    IRect::new(right - b - m.gap - a, by, a, m.item_h),
                ));
                offer_items.push((Item::SetUp, IRect::new(right - b, by, b, m.item_h)));
            }
            Offer::Done(_) => {
                let w = up4(width("OK") + 2 * m.x_pad).max(64);
                offer_items.push((
                    Item::Close,
                    IRect::new(offer_rect.right() - m.panel_pad - w, by, w, m.item_h),
                ));
            }
            Offer::None => {}
        }
    }

    // The options panel sits above the first-run line, or above the bar when there is none.
    let radio = m.icon;
    let rows: Vec<Dest> = vec![
        Dest::Screenshots,
        Dest::Desktop,
        Dest::Clipboard,
        Dest::Other,
    ];
    let row_text_w = rows
        .iter()
        .map(|d| width(&save_label(*d, input.folder_name)))
        .max()
        .unwrap_or(0);
    let toggles = [
        "Show pointer",
        "Remember last selection",
        "Show thumbnail",
        "Show magnifier",
        "Copy to clipboard",
        SHUTTER_LABEL,
    ];
    let toggle_w = toggles.iter().map(|t| width(t)).max().unwrap_or(0);
    let panel_w = up4((2 * m.panel_pad + radio + m.gap + row_text_w.max(toggle_w))
        .max(280)
        .min(max_w.max(160)));
    let inner_w = panel_w - 2 * m.panel_pad;
    let note_lines = wrap(FOLDER_NOTE, inner_w, small);
    let heading_h = 24;
    let note_h = 16 * note_lines.len() as i32;
    let panel_h = m.panel_pad
        + heading_h
        + 4 * m.row_h
        + m.stack_gap
        + heading_h
        + m.row_h
        + m.stack_gap
        + toggles.len() as i32 * m.row_h
        + m.stack_gap
        + note_h
        + m.panel_pad;
    // The list of keys: a heading and one line a key, in two columns.
    let help_key_w = HELP.iter().map(|(k, _)| small(k)).max().unwrap_or(0);
    let help_what_w = HELP.iter().map(|(_, w)| small(w)).max().unwrap_or(0);
    let sheet_w = up4((2 * m.panel_pad + help_key_w + m.x_pad + help_what_w).min(max_w.max(160)));
    let sheet_h = 2 * m.panel_pad + heading_h + HELP_LINE * HELP.len() as i32;
    let shown_h = if input.keys_open { sheet_h } else { panel_h };
    // On a screen too short for the panel above the line, the line steps aside while the panel is open.
    let offer_shown = show_offer && !(input.panel_open && offer_rect.y - m.stack_gap - shown_h < 0);
    if offer_shown {
        items.extend(offer_items);
        labels.extend(offer_labels);
    }
    let stack_top = if offer_shown || (input.reserve_offer && !show_offer) {
        offer_rect.y
    } else {
        bar.y
    };
    let panel_rect = IRect::new(
        (bar.right() - panel_w).clamp(0, (sw - panel_w).max(0)) / 4 * 4,
        (stack_top - m.stack_gap - panel_h).max(0),
        panel_w,
        panel_h,
    );
    let mut panel_items = Vec::new();
    let mut panel_labels = Vec::new();
    let timer_row;
    {
        let px = panel_rect.x + m.panel_pad;
        let mut y = panel_rect.y + m.panel_pad;
        panel_labels.push(Label {
            text: "Save to".into(),
            rect: IRect::new(px, y, inner_w, heading_h),
            kind: TextKind::Heading,
        });
        y += heading_h;
        for d in rows {
            panel_items.push((Item::Save(d), IRect::new(px, y, inner_w, m.row_h)));
            y += m.row_h;
        }
        y += m.stack_gap;
        panel_labels.push(Label {
            text: "Timer".into(),
            rect: IRect::new(px, y, inner_w, heading_h),
            kind: TextKind::Heading,
        });
        y += heading_h;
        let seg = IRect::new(px, y, inner_w, m.row_h);
        timer_row = Some(seg);
        let cell = (inner_w - 2 * m.inner) / 3 / 4 * 4;
        for (i, t) in [Timer::None, Timer::Secs5, Timer::Secs10]
            .into_iter()
            .enumerate()
        {
            panel_items.push((
                Item::Timer(t),
                IRect::new(
                    px + m.inner + i as i32 * cell,
                    y + m.inner,
                    cell,
                    m.row_h - 2 * m.inner,
                ),
            ));
        }
        y += m.row_h + m.stack_gap;
        for item in [
            Item::ShowPointer,
            Item::Remember,
            Item::ShowThumbnail,
            Item::ShowMagnifier,
            Item::CopyToClipboard,
            Item::ShutterSound,
        ] {
            panel_items.push((item, IRect::new(px, y, inner_w, m.row_h)));
            y += m.row_h;
        }
        // The list of keys opens from the corner beside the first heading.
        let keys_w = up4(width(KEYS_BUTTON) + 2 * m.x_pad);
        panel_items.push((
            Item::Keys,
            IRect::new(
                panel_rect.right() - m.panel_pad - keys_w,
                panel_rect.y + m.panel_pad,
                keys_w,
                heading_h,
            ),
        ));
        y += m.stack_gap;
        for line in note_lines {
            panel_labels.push(Label {
                text: line,
                rect: IRect::new(px, y, inner_w, 16),
                kind: TextKind::Muted,
            });
            y += 16;
        }
    }
    let sheet_rect = IRect::new(
        (bar.right() - sheet_w).clamp(0, (sw - sheet_w).max(0)) / 4 * 4,
        (stack_top - m.stack_gap - sheet_h).max(0),
        sheet_w,
        sheet_h,
    );
    let shown_rect = if input.keys_open {
        sheet_rect
    } else {
        panel_rect
    };
    let panel = input.panel_open.then_some(shown_rect);
    if input.panel_open && input.keys_open {
        let x = sheet_rect.x + m.panel_pad;
        let mut y = sheet_rect.y + m.panel_pad;
        let inner = sheet_w - 2 * m.panel_pad;
        labels.push(Label {
            text: "Keys".into(),
            rect: IRect::new(x, y, inner, heading_h),
            kind: TextKind::Heading,
        });
        y += heading_h;
        let what_x = x + help_key_w + m.x_pad;
        for (key, what) in HELP {
            labels.push(Label {
                text: (*key).into(),
                rect: IRect::new(x, y, help_key_w, HELP_LINE),
                kind: TextKind::Key,
            });
            labels.push(Label {
                text: (*what).into(),
                rect: IRect::new(what_x, y, (sheet_rect.right() - what_x).max(0), HELP_LINE),
                kind: TextKind::Muted,
            });
            y += HELP_LINE;
        }
    } else if input.panel_open {
        items.extend(panel_items);
        labels.extend(panel_labels);
    }

    let mut bounds = bar;
    let mut extend = |r: &IRect| {
        let x0 = bounds.x.min(r.x);
        let y0 = bounds.y.min(r.y);
        let x1 = bounds.right().max(r.right());
        let y1 = bounds.bottom().max(r.bottom());
        bounds = IRect::new(x0, y0, x1 - x0, y1 - y0);
    };
    extend(&panel_rect);
    extend(&sheet_rect);
    if input.reserve_offer || offer_shown {
        extend(&offer_rect);
    }
    // Room for the hint under a button.
    extend(&IRect::new(
        bar.x,
        bar.bottom(),
        bar.w,
        (sh - bar.bottom()).clamp(0, m.tip_h + 8),
    ));
    let bounds = IRect::new(bounds.x, bounds.y, up4(bounds.w), up4(bounds.h));
    Layout {
        bounds,
        bar,
        segments,
        offer: offer_shown.then_some(offer_rect),
        panel,
        items,
        labels,
        timer_row: (input.panel_open && !input.keys_open)
            .then_some(timer_row)
            .flatten(),
        icons_only,
    }
}

/// Where the hint for `item` goes: under it, centered, kept on the screen.
pub fn tooltip_rect(
    layout: &Layout,
    item: Item,
    screen: (i32, i32),
    text_w: i32,
    m: &Metrics,
) -> Option<IRect> {
    let (_, r) = layout.items.iter().find(|(i, _)| *i == item)?;
    tooltip(item)?;
    let w = up4(text_w + 2 * m.x_pad);
    let x = (r.x + (r.w - w) / 2).clamp(0, (screen.0 - w).max(0));
    Some(IRect::new(x, layout.bar.bottom() + 4, w, m.tip_h))
}

impl Layout {
    /// The item under `p`, if any.
    pub fn item_at(&self, p: Point) -> Option<Item> {
        self.items
            .iter()
            .find(|(_, r)| contains(r, p))
            .map(|(i, _)| *i)
    }

    /// Whether `p` is on any visible part of the toolbar, buttons or not.
    pub fn covers(&self, p: Point) -> bool {
        contains(&self.bar, p)
            || self.panel.as_ref().is_some_and(|r| contains(r, p))
            || self.offer.as_ref().is_some_and(|r| contains(r, p))
    }

    #[cfg(test)]
    pub fn rect_of(&self, item: Item) -> Option<IRect> {
        self.items.iter().find(|(i, _)| *i == item).map(|(_, r)| *r)
    }
}

fn contains(r: &IRect, p: Point) -> bool {
    p.x >= f64::from(r.x)
        && p.x < f64::from(r.right())
        && p.y >= f64::from(r.y)
        && p.y < f64::from(r.bottom())
}
