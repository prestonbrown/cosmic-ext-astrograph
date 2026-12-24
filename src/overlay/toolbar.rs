//! The toolbar's behavior: which button is hovered, focused or pressed, what a click or a key does, and when it
//! hides. No Wayland and no drawing; the overlay feeds it events and acts on the effects it returns.

use super::bar_layout::{self, Dest, Inputs, Item, Layout, Metrics, Offer};
use crate::geometry::Point;
use crate::select::Mode;
use crate::settings::{SaveTo, Timer};

/// The choices the options panel edits.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub save_to: SaveTo,
    pub timer: Timer,
    pub show_pointer: bool,
    pub remember: bool,
    pub show_thumbnail: bool,
    /// Whether selection starts with the magnifier beside the pointer.
    pub show_magnifier: bool,
    /// Whether a saved picture also goes to the clipboard.
    pub copy_to_clipboard: bool,
    pub shutter_sound: bool,
}

/// What the overlay must do because of something the toolbar saw.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Switch between region and window selection.
    Mode(Mode),
    /// Take the whole screen under the pointer.
    TakeScreen,
    /// An option changed; save it.
    Changed(Options),
    /// End the selection and let the user pick a folder.
    ChooseFolder,
    /// Run the key set-up. The answer comes back through [`Toolbar::keys_done`].
    InstallKeys,
    /// Give the keys back. The answer comes back through [`Toolbar::keys_done`].
    RemoveKeys,
    /// "Not now": never ask again.
    DismissOffer,
}

/// What setting up or removing the keys came to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeysDone {
    /// The words to show.
    pub text: String,
    /// The keys open this program now.
    pub set: bool,
    /// Something was bound that Undo can take back.
    pub undo: bool,
    /// Not everything that was asked for happened.
    pub failed: bool,
}

/// Keys the toolbar reacts to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Tab,
    BackTab,
    Left,
    Right,
    Up,
    Down,
    Enter,
    Space,
    Escape,
    /// F6: move the keyboard to the toolbar and back.
    Focus,
    /// O: open or close the options.
    Options,
    /// ? or F1: show or hide the list of keys.
    Keys,
}

/// What a key or a click did.
#[derive(Debug, Default, PartialEq)]
pub struct Handled {
    /// The toolbar used the event; the selection must not see it.
    pub used: bool,
    /// Something changed on screen.
    pub redraw: bool,
    pub effects: Vec<Effect>,
}

pub struct Toolbar {
    pub options: Options,
    pub mode: Mode,
    metrics: Metrics,
    offer: Offer,
    reserve_offer: bool,
    panel: bool,
    /// The open panel is the list of keys.
    keys: bool,
    hover: Option<Item>,
    focus: Option<Item>,
    pressed: Option<Item>,
    /// A press went to the toolbar; its release must not reach the selection.
    swallowing: bool,
    hidden: bool,
    /// Whether the shortcuts open this program: the switch under Options.
    pub keys_set: bool,
    /// What the switch says instead of its name after it did not work.
    keys_note: Option<String>,
    layout: Layout,
    screen: (i32, i32),
    folder_name: Option<String>,
}

fn folder_name(save_to: &SaveTo) -> Option<String> {
    match save_to {
        SaveTo::Folder(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()),
        _ => None,
    }
}

impl Toolbar {
    pub fn new(options: Options, mode: Mode, offer: bool, compact: bool) -> Toolbar {
        let offer = if offer { Offer::Ask } else { Offer::None };
        let metrics = Metrics::new(compact);
        let folder = folder_name(&options.save_to);
        Toolbar {
            options,
            mode,
            metrics,
            reserve_offer: offer != Offer::None,
            offer,
            panel: false,
            keys: false,
            hover: None,
            focus: None,
            pressed: None,
            swallowing: false,
            hidden: false,
            keys_set: false,
            keys_note: None,
            layout: Layout {
                bounds: Default::default(),
                bar: Default::default(),
                segments: Default::default(),
                offer: None,
                panel: None,
                items: Vec::new(),
                labels: Vec::new(),
                timer_row: None,
                icons_only: false,
            },
            screen: (0, 0),
            folder_name: folder,
        }
    }

    pub fn screen(&self) -> (i32, i32) {
        self.screen
    }

    /// The words on the keys switch.
    pub fn keys_note(&self) -> &str {
        self.keys_note.as_deref().unwrap_or(bar_layout::KEYS_SWITCH)
    }

    pub fn metrics(&self) -> &Metrics {
        &self.metrics
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    #[cfg(test)]
    pub fn offer(&self) -> &Offer {
        &self.offer
    }

    #[cfg(test)]
    pub fn panel_open(&self) -> bool {
        self.panel
    }

    pub fn hover(&self) -> Option<Item> {
        self.hover
    }

    pub fn focus(&self) -> Option<Item> {
        self.focus
    }

    pub fn pressed(&self) -> Option<Item> {
        self.pressed
    }

    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// Recomputes where everything goes for a screen of `screen` logical pixels.
    pub fn relayout(
        &mut self,
        screen: (i32, i32),
        width: &dyn Fn(&str) -> i32,
        small: &dyn Fn(&str) -> i32,
    ) {
        self.screen = screen;
        self.layout = bar_layout::layout(
            &self.metrics,
            &Inputs {
                screen,
                offer: &self.offer,
                panel_open: self.panel,
                keys_open: self.keys,
                reserve_offer: self.reserve_offer,
                keys_note: self.keys_note.as_deref(),
                folder_name: self.folder_name.as_deref(),
            },
            width,
            small,
        );
    }

    /// The toolbar hides during a drag and returns when it ends.
    pub fn set_hidden(&mut self, hidden: bool) -> bool {
        if self.hidden == hidden {
            return false;
        }
        self.hidden = hidden;
        if hidden {
            self.hover = None;
        }
        true
    }

    /// Follows the selection's mode (Space changes it too).
    pub fn set_mode(&mut self, mode: Mode) -> bool {
        std::mem::replace(&mut self.mode, mode) != mode
    }

    /// Where the pointer is now, or `None` when it is not on this toolbar's screen. True if the hover changed.
    pub fn pointer(&mut self, at: Option<Point>) -> bool {
        let item = match at {
            Some(p) if !self.hidden => self.layout.item_at(p),
            _ => None,
        };
        std::mem::replace(&mut self.hover, item) != item
    }

    /// Whether the pointer is over any visible part of the toolbar.
    pub fn covers(&self, at: Point) -> bool {
        !self.hidden && self.layout.covers(at)
    }

    /// A press of the primary button at `at`.
    pub fn press(&mut self, at: Point) -> Handled {
        if self.hidden {
            return Handled::default();
        }
        if let Some(item) = self.layout.item_at(at) {
            self.pressed = Some(item);
            self.swallowing = true;
            return Handled {
                used: true,
                redraw: true,
                effects: vec![],
            };
        }
        if self.layout.covers(at) {
            self.swallowing = true;
            return Handled {
                used: true,
                ..Handled::default()
            };
        }
        if self.panel {
            // A click outside closes the options and does nothing else, so it cannot start a drag by accident.
            self.swallowing = true;
            self.close_panel();
            return Handled {
                used: true,
                redraw: true,
                effects: vec![],
            };
        }
        Handled::default()
    }

    /// The primary button went up at `at`.
    pub fn release(&mut self, at: Point) -> Handled {
        if !std::mem::take(&mut self.swallowing) {
            return Handled::default();
        }
        let pressed = self.pressed.take();
        let mut out = Handled {
            used: true,
            redraw: pressed.is_some(),
            effects: vec![],
        };
        if let (Some(p), Some(under)) = (pressed, self.layout.item_at(at))
            && p == under
        {
            out.effects = self.activate(under);
        }
        out
    }

    fn close_panel(&mut self) {
        self.panel = false;
        self.keys = false;
        self.focus = None;
    }

    fn open_keys(&mut self) {
        self.panel = true;
        self.keys = true;
        self.focus = None;
    }

    fn open_panel(&mut self, with_focus: bool) {
        self.panel = true;
        self.focus = with_focus.then(|| Item::Save(Dest::of(&self.options.save_to)));
    }

    /// What clicking or pressing Enter on `item` does.
    pub fn activate(&mut self, item: Item) -> Vec<Effect> {
        let keyboard = self.focus.is_some();
        match item {
            Item::Screen => vec![Effect::TakeScreen],
            Item::Window => {
                self.mode = Mode::Window;
                vec![Effect::Mode(Mode::Window)]
            }
            Item::Region => {
                self.mode = Mode::Region;
                vec![Effect::Mode(Mode::Region)]
            }
            Item::Options => {
                if self.panel {
                    self.close_panel();
                } else {
                    self.open_panel(keyboard);
                }
                vec![]
            }
            Item::Save(Dest::Other) => vec![Effect::ChooseFolder],
            Item::Save(dest) => {
                self.options.save_to = match dest {
                    Dest::Screenshots => SaveTo::Screenshots,
                    Dest::Desktop => SaveTo::Desktop,
                    _ => SaveTo::Clipboard,
                };
                vec![Effect::Changed(self.options.clone())]
            }
            Item::Timer(t) => {
                self.options.timer = t;
                vec![Effect::Changed(self.options.clone())]
            }
            Item::ShowPointer => {
                self.options.show_pointer = !self.options.show_pointer;
                vec![Effect::Changed(self.options.clone())]
            }
            Item::Remember => {
                self.options.remember = !self.options.remember;
                vec![Effect::Changed(self.options.clone())]
            }
            Item::ShowThumbnail => {
                self.options.show_thumbnail = !self.options.show_thumbnail;
                vec![Effect::Changed(self.options.clone())]
            }
            Item::ShowMagnifier => {
                self.options.show_magnifier = !self.options.show_magnifier;
                vec![Effect::Changed(self.options.clone())]
            }
            Item::CopyToClipboard => {
                self.options.copy_to_clipboard = !self.options.copy_to_clipboard;
                vec![Effect::Changed(self.options.clone())]
            }
            Item::ShutterSound => {
                self.options.shutter_sound = !self.options.shutter_sound;
                vec![Effect::Changed(self.options.clone())]
            }
            Item::Keys => {
                self.open_keys();
                vec![]
            }
            Item::KeysSwitch => vec![if self.keys_set {
                Effect::RemoveKeys
            } else {
                Effect::InstallKeys
            }],
            Item::SetUp => vec![Effect::InstallKeys],
            Item::Undo => {
                self.offer = Offer::None;
                self.focus = None;
                vec![Effect::RemoveKeys]
            }
            Item::NotNow => {
                self.offer = Offer::None;
                self.focus = None;
                vec![Effect::DismissOffer]
            }
            Item::Close => {
                self.offer = Offer::None;
                self.focus = None;
                vec![]
            }
        }
    }

    /// Takes in what setting up or removing the keys came to. The first-run line shows it; from the switch
    /// under Options only a failure is shown, on the switch itself, so that nothing moves.
    pub fn keys_done(&mut self, done: KeysDone) {
        self.keys_set = done.set;
        if self.offer == Offer::Ask && !self.panel {
            self.offer = Offer::Done(done);
            self.focus = None;
        } else {
            if self.offer == Offer::Ask {
                self.offer = Offer::None;
            }
            self.keys_note = done.failed.then_some(done.text);
        }
    }

    /// Whether the line says that everything worked, and so goes away by itself.
    pub fn line_expires(&self) -> bool {
        matches!(&self.offer, Offer::Done(done) if !done.failed)
    }

    /// Takes away a line that has been up long enough, unless the pointer or the keyboard is on it. True when it went.
    pub fn expire_line(&mut self) -> bool {
        let on_it = |item: Option<Item>| matches!(item, Some(Item::Undo | Item::Close));
        if !self.line_expires() || on_it(self.hover) || on_it(self.focus) {
            return false;
        }
        self.offer = Offer::None;
        true
    }

    /// Items Tab visits now: the panel's when it is open (the toolbar is modal then), else the bar and the
    /// first-run buttons.
    fn order(&self) -> Vec<Item> {
        let panel = |i: &Item| {
            matches!(
                i,
                Item::Save(_)
                    | Item::Timer(_)
                    | Item::ShowPointer
                    | Item::Remember
                    | Item::ShowThumbnail
                    | Item::ShowMagnifier
                    | Item::CopyToClipboard
                    | Item::ShutterSound
                    | Item::KeysSwitch
                    | Item::Keys
            )
        };
        self.layout
            .items
            .iter()
            .map(|(i, _)| *i)
            .filter(|i| panel(i) == self.panel)
            .collect()
    }

    fn step(&mut self, delta: i32) -> bool {
        let order = self.order();
        if order.is_empty() {
            return false;
        }
        let at = self.focus.and_then(|f| order.iter().position(|i| *i == f));
        let next = match at {
            Some(i) => (i as i32 + delta).rem_euclid(order.len() as i32) as usize,
            None if delta >= 0 => 0,
            None => order.len() - 1,
        };
        self.focus = Some(order[next]);
        true
    }

    /// A key. `used` tells whether the selection must be kept from seeing it.
    pub fn key(&mut self, nav: Nav) -> Handled {
        let used = Handled {
            used: true,
            redraw: true,
            effects: vec![],
        };
        match nav {
            Nav::Focus => {
                if self.hidden || self.panel {
                    return Handled {
                        used: self.panel,
                        ..Handled::default()
                    };
                }
                self.focus = match self.focus {
                    Some(_) => None,
                    None => Some(match self.mode {
                        Mode::Region => Item::Region,
                        Mode::Window => Item::Window,
                    }),
                };
                used
            }
            Nav::Options => {
                if self.hidden {
                    return Handled::default();
                }
                if self.panel {
                    self.close_panel();
                } else {
                    self.open_panel(true);
                }
                used
            }
            Nav::Keys => {
                if self.hidden {
                    return Handled::default();
                }
                if self.keys {
                    self.close_panel();
                } else {
                    self.open_keys();
                }
                used
            }
            Nav::Escape => {
                if self.panel {
                    self.close_panel();
                    used
                } else {
                    self.focus = None;
                    Handled {
                        redraw: true,
                        ..Handled::default()
                    }
                }
            }
            _ if self.hidden => Handled::default(),
            _ if !self.panel && self.focus.is_none() => Handled::default(),
            // The list has nothing to focus or press.
            _ if self.keys => used,
            Nav::Tab => Handled {
                redraw: self.step(1),
                used: true,
                ..Handled::default()
            },
            Nav::BackTab => Handled {
                redraw: self.step(-1),
                used: true,
                ..Handled::default()
            },
            Nav::Left | Nav::Right => {
                let d = if nav == Nav::Left { -1 } else { 1 };
                if self.panel {
                    if let Some(Item::Timer(t)) = self.focus {
                        let all = [Timer::None, Timer::Secs5, Timer::Secs10];
                        let i = all.iter().position(|x| *x == t).unwrap_or(0) as i32;
                        self.focus = Some(Item::Timer(all[(i + d).clamp(0, 2) as usize]));
                    }
                } else {
                    self.step(d);
                }
                used
            }
            Nav::Up | Nav::Down => {
                if self.panel {
                    self.move_vertically(nav == Nav::Down);
                }
                used
            }
            Nav::Enter | Nav::Space => match self.focus {
                Some(item) => Handled {
                    used: true,
                    redraw: true,
                    effects: self.activate(item),
                },
                None => used,
            },
        }
    }

    /// Up and Down inside the options: rows in order, the timer's three buttons count as one row.
    fn move_vertically(&mut self, down: bool) {
        let rows: [Vec<Item>; 12] = [
            vec![Item::Keys],
            vec![Item::Save(Dest::Screenshots)],
            vec![Item::Save(Dest::Desktop)],
            vec![Item::Save(Dest::Clipboard)],
            vec![Item::Save(Dest::Other)],
            vec![
                Item::Timer(Timer::None),
                Item::Timer(Timer::Secs5),
                Item::Timer(Timer::Secs10),
            ],
            vec![Item::ShowPointer],
            vec![Item::Remember],
            vec![Item::ShowThumbnail],
            vec![Item::ShowMagnifier],
            vec![Item::CopyToClipboard],
            vec![Item::ShutterSound],
        ];
        let at = self
            .focus
            .and_then(|f| rows.iter().position(|r| r.contains(&f)));
        let next = match (at, down) {
            (None, _) => 1,
            (Some(i), true) => (i + 1).min(rows.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.focus = Some(if rows[next].len() > 1 {
            Item::Timer(self.options.timer)
        } else {
            rows[next][0]
        });
    }
}

#[cfg(test)]
mod tests;
