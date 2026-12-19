//! The selection state machine: pointer and key events in, what to draw and take out. No Wayland, no drawing.
//!
//! Coordinates are logical, per screen. A region stays on the screen where its drag started. Windows come in
//! most-recently-used order, first is newest; the one under the pointer that was used last is highlighted.

use crate::geometry::{Point, Rect};

/// A drag shorter than this many logical pixels is a click, not a capture.
pub const CLICK_SLOP: f64 = 3.0;
/// Shift + arrow moves a region by this many real pixels, an arrow alone by [`NUDGE_PIXELS`].
pub const NUDGE_PIXELS_FAST: f64 = 10.0;
pub const NUDGE_PIXELS: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// Logical size.
    pub width: f64,
    pub height: f64,
    /// Real pixels per logical unit.
    pub scale: f64,
    /// The size of the screen's picture in real pixels: the one size a saved region is cut from and a size
    /// label is computed against.
    pub pixels: (u32, u32),
}

impl Screen {
    /// A screen whose picture is its logical size times the scale, to the nearest pixel.
    #[cfg(test)]
    pub fn new(width: f64, height: f64, scale: f64) -> Screen {
        Screen {
            width,
            height,
            scale,
            pixels: (
                (width * scale).round() as u32,
                (height * scale).round() as u32,
            ),
        }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width, self.height)
    }

    /// Size of the screen's picture in real pixels.
    pub fn pixel_size(&self) -> (u32, u32) {
        self.pixels
    }

    /// The pixels `rect` covers in this screen's picture.
    pub fn pixels(&self, rect: &Rect) -> crate::geometry::PixelRect {
        let (w, h) = self.pixel_size();
        rect.to_pixels(self.scale, w, h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub id: u64,
    /// Index into [`Setup::screens`].
    pub screen: usize,
    /// In that screen's logical coordinates.
    pub rect: Rect,
}

#[derive(Clone, Debug)]
pub struct Setup {
    pub screens: Vec<Screen>,
    /// Most recently used first.
    pub windows: Vec<Window>,
    /// Screen index and position of the pointer when selection opens.
    pub pointer: (usize, Point),
    /// The region of the last capture, shown ready to take when "remember last selection" is on.
    pub remembered: Option<(usize, Rect)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Space,
    Enter,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// The pointer entered `screen` at `pos`.
    Enter {
        screen: usize,
        pos: Point,
    },
    /// The pointer moved on the screen it is on. During a drag it may leave the screen's bounds.
    Motion(Point),
    /// Primary button.
    Press,
    Release,
    /// Key down; repeats of an arrow count, repeats of Space do not.
    KeyDown(Key),
    KeyUp(Key),
    Modifiers(Modifiers),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Region,
    Window,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Region {
        screen: usize,
        rect: Rect,
        copy_only: bool,
    },
    Window {
        id: u64,
        screen: usize,
        rect: Rect,
        copy_only: bool,
    },
    Screen {
        screen: usize,
        copy_only: bool,
    },
    Cancel,
}

impl Outcome {
    pub fn copy_only(&self) -> bool {
        match self {
            Outcome::Region { copy_only, .. }
            | Outcome::Window { copy_only, .. }
            | Outcome::Screen { copy_only, .. } => *copy_only,
            Outcome::Cancel => false,
        }
    }
}

/// What to draw right now.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub mode: Mode,
    pub pointer_screen: usize,
    pub pointer: Point,
    /// The drawn region and its screen. Hidden in window mode.
    pub region: Option<(usize, Rect)>,
    /// The highlighted window in window mode.
    pub window: Option<Window>,
    /// Size of the region or highlighted window in real pixels, for the label beside the pointer.
    pub size_px: Option<(u32, u32)>,
    pub dragging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Axis {
    X,
    Y,
}

#[derive(Clone, Debug)]
struct Drag {
    screen: usize,
    anchor: Point,
    /// The corner opposite the anchor before Alt is applied; moves with the region while Space is held.
    corner: Point,
    rect: Rect,
    /// The pointer has gone [`CLICK_SLOP`] away at least once.
    moved: bool,
    /// Space went down during this drag and is still down.
    moving: bool,
    /// Shift's frozen axis and the coordinate it is frozen at.
    lock: Option<(Axis, f64)>,
}

#[derive(Clone, Debug)]
pub struct Selection {
    screens: Vec<Screen>,
    windows: Vec<Window>,
    mode: Mode,
    screen: usize,
    pointer: Point,
    region: Option<(usize, Rect)>,
    drag: Option<Drag>,
    /// Button went down in window mode; the release takes the window.
    window_press: bool,
    space_down: bool,
    mods: Modifiers,
    picked: Option<u64>,
    outcome: Option<Outcome>,
}

fn clamp_point(p: Point, b: &Rect) -> Point {
    Point::new(p.x.clamp(b.x, b.right()), p.y.clamp(b.y, b.bottom()))
}

impl Selection {
    pub fn new(setup: Setup) -> Self {
        let Setup {
            screens,
            windows,
            pointer,
            remembered,
        } = setup;
        let screen = if pointer.0 < screens.len() {
            pointer.0
        } else {
            0
        };
        let mut sel = Selection {
            pointer: Point::default(),
            mode: Mode::Region,
            screen,
            region: None,
            drag: None,
            window_press: false,
            space_down: false,
            mods: Modifiers::default(),
            picked: None,
            outcome: None,
            windows,
            screens,
        };
        if sel.screens.is_empty() {
            sel.outcome = Some(Outcome::Cancel);
            return sel;
        }
        sel.pointer = clamp_point(pointer.1, &sel.screens[screen].bounds());
        sel.region = remembered.and_then(|(s, r)| {
            let b = sel.screens.get(s)?.bounds();
            let r = r.intersect(&b);
            (!r.is_empty()).then_some((s, r))
        });
        sel
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// Switches between region and window selection, as Space does. Does nothing during a drag or a press.
    pub fn set_mode(&mut self, mode: Mode) {
        if self.outcome.is_some() || self.drag.is_some() || self.window_press || self.mode == mode {
            return;
        }
        self.mode = mode;
        self.picked = None;
    }

    /// Replaces the window list while the selection is open, most recently used first. The window picked with Tab
    /// stays picked while it is in the new list.
    pub fn set_windows(&mut self, windows: Vec<Window>) {
        if let Some(id) = self.picked
            && !windows.iter().any(|w| w.id == id)
        {
            self.picked = None;
        }
        self.windows = windows;
    }

    /// Takes the whole screen under the pointer, as Enter does with no region drawn, whatever is drawn.
    /// Does nothing during a drag.
    pub fn take_screen(&mut self) {
        if self.outcome.is_some() || self.drag.is_some() || self.screens.is_empty() {
            return;
        }
        self.finish(Outcome::Screen {
            screen: self.screen,
            copy_only: self.mods.ctrl,
        });
    }

    /// Applies one event. Returns the outcome on the event that ends selection, then ignores all later events.
    pub fn handle(&mut self, event: Event) -> Option<Outcome> {
        if self.outcome.is_some() {
            return None;
        }
        match event {
            Event::Enter { screen, pos } => self.on_enter(screen, pos),
            Event::Motion(pos) => self.on_motion(pos),
            Event::Press => self.on_press(),
            Event::Release => self.on_release(),
            Event::KeyDown(key) => self.on_key_down(key),
            Event::KeyUp(Key::Space) => {
                self.space_down = false;
                if let Some(d) = &mut self.drag {
                    d.moving = false;
                }
            }
            Event::KeyUp(_) => {}
            Event::Modifiers(m) => self.on_modifiers(m),
        }
        self.outcome.clone()
    }

    pub fn view(&self) -> View {
        let region = match self.mode {
            Mode::Region => self.shown_region(),
            Mode::Window => None,
        };
        let window = match self.mode {
            Mode::Window => self.highlighted().copied(),
            Mode::Region => None,
        };
        let size_px = match (region, &window) {
            (Some((s, r)), _) => Some((s, r)),
            (None, Some(w)) => Some((w.screen, w.rect)),
            _ => None,
        }
        .and_then(|(s, r)| {
            let p = self.screens.get(s)?.pixels(&r);
            Some((p.w, p.h))
        });
        View {
            mode: self.mode,
            pointer_screen: self.screen,
            pointer: self.pointer,
            region,
            window,
            size_px,
            dragging: self.drag.as_ref().is_some_and(|d| d.moved),
        }
    }

    /// The region on show: the live drag once it is a drag, else the one drawn before.
    fn shown_region(&self) -> Option<(usize, Rect)> {
        match &self.drag {
            Some(d) if d.moved => Some((d.screen, d.rect)),
            _ => self.region,
        }
    }

    fn on_enter(&mut self, screen: usize, pos: Point) {
        // A button held down keeps the pointer grabbed by the screen the drag began on.
        if self.drag.is_some() || screen >= self.screens.len() {
            return;
        }
        self.screen = screen;
        self.pointer = clamp_point(pos, &self.screens[screen].bounds());
        self.picked = None;
    }

    fn on_motion(&mut self, pos: Point) {
        if let Some(drag) = &self.drag {
            let b = self.screens[drag.screen].bounds();
            let p = clamp_point(pos, &b);
            let delta = (p.x - self.pointer.x, p.y - self.pointer.y);
            self.pointer = p;
            if drag.moving && drag.moved {
                self.move_drag(delta);
            } else {
                self.update_drag();
            }
            return;
        }
        self.pointer = clamp_point(pos, &self.screens[self.screen].bounds());
        if self
            .picked
            .is_some_and(|id| !self.under_pointer().iter().any(|w| w.id == id))
        {
            self.picked = None;
        }
    }

    fn on_press(&mut self) {
        match self.mode {
            Mode::Region => {
                if self.drag.is_none() {
                    self.drag = Some(Drag {
                        screen: self.screen,
                        anchor: self.pointer,
                        corner: self.pointer,
                        rect: Rect::new(self.pointer.x, self.pointer.y, 0.0, 0.0),
                        moved: false,
                        moving: false,
                        lock: None,
                    });
                }
            }
            Mode::Window => self.window_press = true,
        }
    }

    fn on_release(&mut self) {
        if std::mem::take(&mut self.window_press) {
            if let Some(w) = self.highlighted().copied() {
                self.finish(Outcome::Window {
                    id: w.id,
                    screen: w.screen,
                    rect: w.rect,
                    copy_only: self.mods.ctrl,
                });
            }
            return;
        }
        let Some(drag) = self.drag.take() else { return };
        if drag.moved {
            self.region = Some((drag.screen, drag.rect));
            self.finish(Outcome::Region {
                screen: drag.screen,
                rect: drag.rect,
                copy_only: self.mods.ctrl,
            });
        } else {
            self.region = None;
        }
    }

    fn on_key_down(&mut self, key: Key) {
        match key {
            Key::Escape => self.finish(Outcome::Cancel),
            Key::Space => {
                if std::mem::replace(&mut self.space_down, true) {
                    return;
                }
                if let Some(d) = &mut self.drag {
                    d.moving = true;
                } else if !self.window_press {
                    self.mode = match self.mode {
                        Mode::Region => Mode::Window,
                        Mode::Window => Mode::Region,
                    };
                }
            }
            Key::Enter => self.on_enter_key(),
            Key::Tab => {
                if self.mode == Mode::Window {
                    self.cycle_window();
                }
            }
            Key::Left | Key::Right | Key::Up | Key::Down => self.nudge(key),
        }
    }

    fn on_enter_key(&mut self) {
        if self.drag.is_some() {
            return;
        }
        let copy_only = self.mods.ctrl;
        if let Some(w) = self
            .highlighted()
            .copied()
            .filter(|_| self.mode == Mode::Window)
        {
            self.finish(Outcome::Window {
                id: w.id,
                screen: w.screen,
                rect: w.rect,
                copy_only,
            });
            return;
        }
        match self.region {
            Some((screen, rect)) => self.finish(Outcome::Region {
                screen,
                rect,
                copy_only,
            }),
            None => self.finish(Outcome::Screen {
                screen: self.screen,
                copy_only,
            }),
        }
    }

    fn on_modifiers(&mut self, m: Modifiers) {
        self.mods = m;
        if let Some(d) = &mut self.drag {
            if !m.shift {
                d.lock = None;
            }
            if !d.moving {
                self.update_drag();
            }
        }
    }

    /// Recomputes the dragged rectangle from the pointer, Shift and Alt.
    fn update_drag(&mut self) {
        let Some(drag) = &mut self.drag else { return };
        let b = self.screens[drag.screen].bounds();
        let p = self.pointer;
        if !drag.moved {
            let (dx, dy) = (p.x - drag.anchor.x, p.y - drag.anchor.y);
            if dx.hypot(dy) >= CLICK_SLOP {
                drag.moved = true;
            } else {
                return;
            }
        }
        let mut corner = p;
        if self.mods.shift {
            let (axis, value) = *drag.lock.get_or_insert_with(|| {
                if (p.x - drag.anchor.x).abs() < (p.y - drag.anchor.y).abs() {
                    (Axis::X, p.x)
                } else {
                    (Axis::Y, p.y)
                }
            });
            match axis {
                Axis::X => corner.x = value,
                Axis::Y => corner.y = value,
            }
        }
        drag.corner = corner;
        drag.rect = if self.mods.alt {
            let a = drag.anchor;
            let hx = (corner.x - a.x).abs().min(a.x - b.x).min(b.right() - a.x);
            let hy = (corner.y - a.y).abs().min(a.y - b.y).min(b.bottom() - a.y);
            Rect::new(a.x - hx, a.y - hy, 2.0 * hx, 2.0 * hy)
        } else {
            Rect::from_points(drag.anchor, corner)
        };
    }

    /// Space held during a drag: the region keeps its size and follows the pointer.
    fn move_drag(&mut self, (dx, dy): (f64, f64)) {
        let Some(drag) = &mut self.drag else { return };
        let b = self.screens[drag.screen].bounds();
        let moved = drag.rect.translated_within(&b, dx, dy);
        let (ax, ay) = (moved.x - drag.rect.x, moved.y - drag.rect.y);
        drag.rect = moved;
        drag.anchor = Point::new(drag.anchor.x + ax, drag.anchor.y + ay);
        drag.corner = Point::new(drag.corner.x + ax, drag.corner.y + ay);
    }

    fn nudge(&mut self, key: Key) {
        if self.drag.is_some() || self.mode != Mode::Region {
            return;
        }
        let Some((screen, rect)) = self.region else {
            return;
        };
        let step_px = if self.mods.shift {
            NUDGE_PIXELS_FAST
        } else {
            NUDGE_PIXELS
        };
        let step = step_px / self.screens[screen].scale;
        let (dx, dy) = match key {
            Key::Left => (-step, 0.0),
            Key::Right => (step, 0.0),
            Key::Up => (0.0, -step),
            _ => (0.0, step),
        };
        let moved = rect.translated_within(&self.screens[screen].bounds(), dx, dy);
        self.region = Some((screen, moved));
    }

    /// Windows on the pointer's screen that contain the pointer, most recently used first.
    fn under_pointer(&self) -> Vec<&Window> {
        self.windows
            .iter()
            .filter(|w| w.screen == self.screen && w.rect.contains(self.pointer))
            .collect()
    }

    fn highlighted(&self) -> Option<&Window> {
        let under = self.under_pointer();
        self.picked
            .and_then(|id| under.iter().find(|w| w.id == id).copied())
            .or_else(|| under.first().copied())
    }

    fn cycle_window(&mut self) {
        let under = self.under_pointer();
        if under.is_empty() {
            return;
        }
        let current = self.highlighted().map(|w| w.id);
        let i = under
            .iter()
            .position(|w| Some(w.id) == current)
            .unwrap_or(0);
        self.picked = Some(under[(i + 1) % under.len()].id);
    }

    fn finish(&mut self, outcome: Outcome) {
        self.drag = None;
        self.outcome = Some(outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: Modifiers = Modifiers {
        shift: true,
        alt: false,
        ctrl: false,
    };
    const ALT: Modifiers = Modifiers {
        shift: false,
        alt: true,
        ctrl: false,
    };
    const CTRL: Modifiers = Modifiers {
        shift: false,
        alt: false,
        ctrl: true,
    };
    const NONE: Modifiers = Modifiers {
        shift: false,
        alt: false,
        ctrl: false,
    };

    fn p(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    /// Screen 0: 1000 x 500 at scale 1. Screen 1: 800 x 600 at scale 2.
    /// Window 2 (newest) overlaps window 1 on screen 0; window 3 is on screen 1.
    fn setup() -> Setup {
        Setup {
            screens: vec![
                Screen::new(1000.0, 500.0, 1.0),
                Screen::new(800.0, 600.0, 2.0),
            ],
            windows: vec![
                Window {
                    id: 2,
                    screen: 0,
                    rect: r(300.0, 200.0, 400.0, 250.0),
                },
                Window {
                    id: 1,
                    screen: 0,
                    rect: r(100.0, 100.0, 400.0, 300.0),
                },
                Window {
                    id: 3,
                    screen: 1,
                    rect: r(50.0, 50.0, 100.0, 100.0),
                },
            ],
            pointer: (0, p(350.0, 250.0)),
            remembered: None,
        }
    }

    fn sel() -> Selection {
        Selection::new(setup())
    }

    fn remembered(screen: usize, rect: Rect) -> Selection {
        let mut s = setup();
        s.remembered = Some((screen, rect));
        Selection::new(s)
    }

    fn drag(s: &mut Selection, from: Point, to: Point) {
        s.handle(Event::Motion(from));
        s.handle(Event::Press);
        s.handle(Event::Motion(to));
    }

    fn region_outcome(screen: usize, rect: Rect, copy_only: bool) -> Option<Outcome> {
        Some(Outcome::Region {
            screen,
            rect,
            copy_only,
        })
    }

    #[test]
    fn drag_and_release_takes_the_region() {
        let mut s = sel();
        drag(&mut s, p(200.0, 100.0), p(400.0, 300.0));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(200.0, 100.0, 200.0, 200.0), false)
        );
        assert_eq!(
            s.outcome(),
            region_outcome(0, r(200.0, 100.0, 200.0, 200.0), false).as_ref()
        );
    }

    #[test]
    fn dragging_up_and_left_gives_the_same_region() {
        let mut s = sel();
        drag(&mut s, p(400.0, 300.0), p(200.0, 100.0));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(200.0, 100.0, 200.0, 200.0), false)
        );
    }

    #[test]
    fn view_shows_the_region_while_dragging() {
        let mut s = sel();
        drag(&mut s, p(200.0, 100.0), p(400.0, 300.0));
        let v = s.view();
        assert!(v.dragging);
        assert_eq!(v.region, Some((0, r(200.0, 100.0, 200.0, 200.0))));
        assert_eq!(v.size_px, Some((200, 200)));
        assert_eq!(v.pointer, p(400.0, 300.0));
        assert_eq!(v.mode, Mode::Region);
    }

    #[test]
    fn under_three_pixels_is_a_click_that_clears_the_region() {
        let mut s = remembered(0, r(10.0, 10.0, 100.0, 100.0));
        assert!(s.view().region.is_some());
        drag(&mut s, p(600.0, 100.0), p(602.9, 100.0));
        assert_eq!(s.view().region, Some((0, r(10.0, 10.0, 100.0, 100.0))));
        assert_eq!(s.handle(Event::Release), None);
        assert_eq!(s.view().region, None);
        assert_eq!(s.outcome(), None);
    }

    #[test]
    fn exactly_three_pixels_is_a_drag() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(103.0, 100.0));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(100.0, 100.0, 3.0, 0.0), false)
        );
    }

    #[test]
    fn diagonal_distance_counts_not_each_axis() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(102.25, 102.25));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(100.0, 100.0, 2.25, 2.25), false)
        );
    }

    #[test]
    fn returning_to_the_start_after_a_real_drag_still_takes_a_region() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(300.0, 300.0));
        s.handle(Event::Motion(p(100.0, 100.0)));
        assert!(matches!(
            s.handle(Event::Release),
            Some(Outcome::Region { .. })
        ));
    }

    #[test]
    fn region_is_clamped_to_the_screen_where_it_started() {
        let mut s = sel();
        drag(&mut s, p(900.0, 400.0), p(1200.0, 700.0));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(900.0, 400.0, 100.0, 100.0), false)
        );
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(-50.0, -20.0));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(0.0, 0.0, 100.0, 100.0), false)
        );
    }

    #[test]
    fn entering_another_screen_mid_drag_is_ignored() {
        let mut s = sel();
        drag(&mut s, p(900.0, 400.0), p(990.0, 450.0));
        s.handle(Event::Enter {
            screen: 1,
            pos: p(5.0, 5.0),
        });
        assert_eq!(s.view().pointer_screen, 0);
        s.handle(Event::Motion(p(995.0, 480.0)));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(900.0, 400.0, 95.0, 80.0), false)
        );
    }

    #[test]
    fn a_drag_on_the_second_screen_stays_there_and_reports_pixels() {
        let mut s = sel();
        s.handle(Event::Enter {
            screen: 1,
            pos: p(10.0, 10.0),
        });
        s.handle(Event::Press);
        s.handle(Event::Motion(p(20.25, 30.0)));
        assert_eq!(s.view().size_px, Some((21, 40)));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(1, r(10.0, 10.0, 10.25, 20.0), false)
        );
    }

    #[test]
    fn ctrl_on_release_means_copy_only() {
        let mut s = sel();
        drag(&mut s, p(200.0, 100.0), p(400.0, 300.0));
        s.handle(Event::Modifiers(CTRL));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(200.0, 100.0, 200.0, 200.0), true)
        );
    }

    #[test]
    fn ctrl_released_before_the_release_means_save() {
        let mut s = sel();
        s.handle(Event::Modifiers(CTRL));
        drag(&mut s, p(200.0, 100.0), p(400.0, 300.0));
        s.handle(Event::Modifiers(NONE));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(200.0, 100.0, 200.0, 200.0), false)
        );
    }

    #[test]
    fn shift_locks_the_axis_that_moved_less() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(200.0, 110.0));
        s.handle(Event::Modifiers(SHIFT));
        s.handle(Event::Motion(p(300.0, 250.0)));
        assert_eq!(s.view().region, Some((0, r(100.0, 100.0, 200.0, 10.0))));
        s.handle(Event::Modifiers(NONE));
        assert_eq!(s.view().region, Some((0, r(100.0, 100.0, 200.0, 150.0))));
        s.handle(Event::Modifiers(SHIFT));
        s.handle(Event::Motion(p(120.0, 400.0)));
        assert_eq!(s.view().region, Some((0, r(100.0, 100.0, 20.0, 150.0))));
    }

    #[test]
    fn alt_resizes_from_the_center() {
        let mut s = sel();
        s.handle(Event::Modifiers(ALT));
        drag(&mut s, p(500.0, 250.0), p(600.0, 300.0));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(400.0, 200.0, 200.0, 100.0), false)
        );
    }

    #[test]
    fn alt_keeps_the_center_when_the_screen_edge_limits_it() {
        let mut s = sel();
        drag(&mut s, p(50.0, 250.0), p(200.0, 300.0));
        s.handle(Event::Modifiers(ALT));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(0.0, 200.0, 100.0, 100.0), false)
        );
    }

    #[test]
    fn space_held_during_a_drag_moves_the_region() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(200.0, 200.0));
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::Motion(p(250.0, 230.0)));
        assert_eq!(s.view().region, Some((0, r(150.0, 130.0, 100.0, 100.0))));
        assert_eq!(s.view().mode, Mode::Region);
        s.handle(Event::KeyUp(Key::Space));
        s.handle(Event::Motion(p(300.0, 300.0)));
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(150.0, 130.0, 150.0, 170.0), false)
        );
    }

    #[test]
    fn moving_a_region_stops_at_the_screen_edge_and_keeps_its_size() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(200.0, 200.0));
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::Motion(p(2000.0, 2000.0)));
        assert_eq!(s.view().region, Some((0, r(900.0, 400.0, 100.0, 100.0))));
        s.handle(Event::Motion(p(-500.0, -500.0)));
        assert_eq!(s.view().region, Some((0, r(0.0, 0.0, 100.0, 100.0))));
    }

    #[test]
    fn space_down_during_a_drag_does_not_switch_modes() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(200.0, 200.0));
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::KeyUp(Key::Space));
        s.handle(Event::Release);
        assert_eq!(s.view().mode, Mode::Region);
    }

    #[test]
    fn space_switches_between_region_and_window_and_ignores_repeats() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        assert_eq!(s.view().mode, Mode::Window);
        s.handle(Event::KeyDown(Key::Space));
        assert_eq!(s.view().mode, Mode::Window);
        s.handle(Event::KeyUp(Key::Space));
        s.handle(Event::KeyDown(Key::Space));
        assert_eq!(s.view().mode, Mode::Region);
    }

    #[test]
    fn window_mode_highlights_the_newest_window_under_the_pointer() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        let v = s.view();
        assert_eq!(v.window.map(|w| w.id), Some(2));
        assert_eq!(v.size_px, Some((400, 250)));
        assert_eq!(v.region, None);
        s.handle(Event::Motion(p(150.0, 150.0)));
        assert_eq!(s.view().window.map(|w| w.id), Some(1));
        s.handle(Event::Motion(p(900.0, 20.0)));
        assert_eq!(s.view().window, None);
        assert_eq!(s.view().size_px, None);
    }

    #[test]
    fn clicking_in_window_mode_takes_the_window_on_release() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        assert_eq!(s.handle(Event::Press), None);
        assert_eq!(
            s.handle(Event::Release),
            Some(Outcome::Window {
                id: 2,
                screen: 0,
                rect: r(300.0, 200.0, 400.0, 250.0),
                copy_only: false
            })
        );
    }

    #[test]
    fn ctrl_click_on_a_window_copies_only() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::Modifiers(CTRL));
        s.handle(Event::Press);
        assert!(s.handle(Event::Release).unwrap().copy_only());
    }

    #[test]
    fn clicking_on_no_window_takes_nothing() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::Motion(p(900.0, 20.0)));
        s.handle(Event::Press);
        assert_eq!(s.handle(Event::Release), None);
        assert_eq!(s.outcome(), None);
    }

    #[test]
    fn window_on_another_screen_is_not_under_the_pointer() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::Motion(p(150.0, 150.0)));
        assert_eq!(s.view().window.map(|w| w.id), Some(1));
        s.handle(Event::Enter {
            screen: 1,
            pos: p(60.0, 60.0),
        });
        assert_eq!(s.view().window.map(|w| w.id), Some(3));
        assert_eq!(s.view().size_px, Some((200, 200)));
    }

    #[test]
    fn tab_cycles_the_windows_under_the_pointer_and_wraps() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::KeyDown(Key::Tab));
        assert_eq!(s.view().window.map(|w| w.id), Some(1));
        s.handle(Event::KeyDown(Key::Tab));
        assert_eq!(s.view().window.map(|w| w.id), Some(2));
    }

    #[test]
    fn tab_choice_survives_small_moves_and_resets_when_the_window_is_left() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::KeyDown(Key::Tab));
        s.handle(Event::Motion(p(340.0, 245.0)));
        assert_eq!(s.view().window.map(|w| w.id), Some(1));
        s.handle(Event::Motion(p(650.0, 300.0)));
        assert_eq!(s.view().window.map(|w| w.id), Some(2));
        s.handle(Event::Motion(p(340.0, 245.0)));
        assert_eq!(s.view().window.map(|w| w.id), Some(2));
    }

    #[test]
    fn tab_with_a_single_window_or_none_changes_nothing() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::Motion(p(150.0, 150.0)));
        s.handle(Event::KeyDown(Key::Tab));
        assert_eq!(s.view().window.map(|w| w.id), Some(1));
        s.handle(Event::Motion(p(900.0, 20.0)));
        s.handle(Event::KeyDown(Key::Tab));
        assert_eq!(s.view().window, None);
    }

    #[test]
    fn tab_in_region_mode_does_nothing() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Tab));
        s.handle(Event::KeyDown(Key::Space));
        assert_eq!(s.view().window.map(|w| w.id), Some(2));
    }

    #[test]
    fn enter_takes_the_whole_screen_under_the_pointer() {
        let mut s = sel();
        assert_eq!(
            s.handle(Event::KeyDown(Key::Enter)),
            Some(Outcome::Screen {
                screen: 0,
                copy_only: false
            })
        );
        let mut s = sel();
        s.handle(Event::Enter {
            screen: 1,
            pos: p(1.0, 1.0),
        });
        s.handle(Event::Modifiers(CTRL));
        assert_eq!(
            s.handle(Event::KeyDown(Key::Enter)),
            Some(Outcome::Screen {
                screen: 1,
                copy_only: true
            })
        );
    }

    #[test]
    fn enter_takes_the_region_on_show() {
        let mut s = remembered(1, r(10.0, 20.0, 30.0, 40.0));
        assert_eq!(
            s.handle(Event::KeyDown(Key::Enter)),
            region_outcome(1, r(10.0, 20.0, 30.0, 40.0), false)
        );
    }

    #[test]
    fn enter_after_a_click_cleared_the_region_takes_the_screen() {
        let mut s = remembered(0, r(10.0, 20.0, 30.0, 40.0));
        s.handle(Event::Press);
        s.handle(Event::Release);
        assert_eq!(
            s.handle(Event::KeyDown(Key::Enter)),
            Some(Outcome::Screen {
                screen: 0,
                copy_only: false
            })
        );
    }

    #[test]
    fn enter_in_window_mode_takes_the_highlighted_window() {
        let mut s = remembered(0, r(10.0, 20.0, 30.0, 40.0));
        s.handle(Event::KeyDown(Key::Space));
        assert_eq!(
            s.handle(Event::KeyDown(Key::Enter)),
            Some(Outcome::Window {
                id: 2,
                screen: 0,
                rect: r(300.0, 200.0, 400.0, 250.0),
                copy_only: false
            })
        );
    }

    #[test]
    fn enter_in_window_mode_with_no_window_falls_back_to_the_region() {
        let mut s = remembered(0, r(10.0, 20.0, 30.0, 40.0));
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::Motion(p(900.0, 20.0)));
        assert_eq!(
            s.handle(Event::KeyDown(Key::Enter)),
            region_outcome(0, r(10.0, 20.0, 30.0, 40.0), false)
        );
    }

    #[test]
    fn enter_during_a_drag_is_ignored() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(200.0, 200.0));
        assert_eq!(s.handle(Event::KeyDown(Key::Enter)), None);
        assert!(matches!(
            s.handle(Event::Release),
            Some(Outcome::Region { .. })
        ));
    }

    #[test]
    fn escape_cancels_even_mid_drag_and_ends_the_session() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(200.0, 200.0));
        assert_eq!(s.handle(Event::KeyDown(Key::Escape)), Some(Outcome::Cancel));
        assert_eq!(s.handle(Event::Release), None);
        assert_eq!(s.handle(Event::KeyDown(Key::Enter)), None);
        assert_eq!(s.outcome(), Some(&Outcome::Cancel));
        assert!(!Outcome::Cancel.copy_only());
    }

    #[test]
    fn arrows_nudge_a_region_by_one_pixel_and_shift_by_ten() {
        let mut s = remembered(0, r(100.0, 100.0, 50.0, 40.0));
        s.handle(Event::KeyDown(Key::Right));
        assert_eq!(s.view().region, Some((0, r(101.0, 100.0, 50.0, 40.0))));
        s.handle(Event::KeyDown(Key::Up));
        assert_eq!(s.view().region, Some((0, r(101.0, 99.0, 50.0, 40.0))));
        s.handle(Event::Modifiers(SHIFT));
        s.handle(Event::KeyDown(Key::Left));
        s.handle(Event::KeyDown(Key::Down));
        assert_eq!(s.view().region, Some((0, r(91.0, 109.0, 50.0, 40.0))));
    }

    #[test]
    fn nudges_count_real_pixels_not_logical_units() {
        let mut s = remembered(1, r(10.0, 10.0, 20.0, 20.0));
        s.handle(Event::KeyDown(Key::Right));
        assert_eq!(s.view().region, Some((1, r(10.5, 10.0, 20.0, 20.0))));
        s.handle(Event::Modifiers(SHIFT));
        s.handle(Event::KeyDown(Key::Down));
        assert_eq!(s.view().region, Some((1, r(10.5, 15.0, 20.0, 20.0))));
    }

    #[test]
    fn a_nudge_cannot_push_the_region_off_the_screen_or_resize_it() {
        let mut s = remembered(0, r(0.0, 0.0, 50.0, 40.0));
        s.handle(Event::KeyDown(Key::Left));
        s.handle(Event::KeyDown(Key::Up));
        assert_eq!(s.view().region, Some((0, r(0.0, 0.0, 50.0, 40.0))));
        let mut s = remembered(0, r(950.0, 465.0, 50.0, 35.0));
        s.handle(Event::Modifiers(SHIFT));
        s.handle(Event::KeyDown(Key::Right));
        s.handle(Event::KeyDown(Key::Down));
        assert_eq!(s.view().region, Some((0, r(950.0, 465.0, 50.0, 35.0))));
        let mut s = remembered(0, r(945.0, 100.0, 50.0, 35.0));
        s.handle(Event::Modifiers(SHIFT));
        s.handle(Event::KeyDown(Key::Right));
        assert_eq!(s.view().region, Some((0, r(950.0, 100.0, 50.0, 35.0))));
    }

    #[test]
    fn nudged_region_is_what_enter_takes() {
        let mut s = remembered(0, r(100.0, 100.0, 50.0, 40.0));
        s.handle(Event::KeyDown(Key::Right));
        assert_eq!(
            s.handle(Event::KeyDown(Key::Enter)),
            region_outcome(0, r(101.0, 100.0, 50.0, 40.0), false)
        );
    }

    #[test]
    fn nudge_needs_a_drawn_region_in_region_mode_and_no_drag() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Right));
        assert_eq!(s.view().region, None);
        let mut s = remembered(0, r(100.0, 100.0, 50.0, 40.0));
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::KeyDown(Key::Right));
        s.handle(Event::KeyUp(Key::Space));
        s.handle(Event::KeyDown(Key::Space));
        assert_eq!(s.view().region, Some((0, r(100.0, 100.0, 50.0, 40.0))));
    }

    #[test]
    fn a_remembered_region_is_clipped_and_bad_ones_dropped() {
        let s = remembered(0, r(950.0, 450.0, 100.0, 100.0));
        assert_eq!(s.view().region, Some((0, r(950.0, 450.0, 50.0, 50.0))));
        assert_eq!(
            remembered(0, r(2000.0, 0.0, 10.0, 10.0)).view().region,
            None
        );
        assert_eq!(remembered(5, r(0.0, 0.0, 10.0, 10.0)).view().region, None);
        assert_eq!(remembered(0, r(10.0, 10.0, 0.0, 10.0)).view().region, None);
    }

    #[test]
    fn a_region_on_another_screen_stays_on_show_when_the_pointer_moves_there() {
        let mut s = remembered(0, r(10.0, 10.0, 100.0, 100.0));
        s.handle(Event::Enter {
            screen: 1,
            pos: p(5.0, 5.0),
        });
        let v = s.view();
        assert_eq!(v.pointer_screen, 1);
        assert_eq!(v.region, Some((0, r(10.0, 10.0, 100.0, 100.0))));
    }

    #[test]
    fn a_new_drag_replaces_the_remembered_region() {
        let mut s = remembered(0, r(10.0, 10.0, 100.0, 100.0));
        s.handle(Event::Enter {
            screen: 1,
            pos: p(5.0, 5.0),
        });
        s.handle(Event::Press);
        s.handle(Event::Motion(p(105.0, 5.0)));
        assert_eq!(s.view().region, Some((1, r(5.0, 5.0, 100.0, 0.0))));
    }

    #[test]
    fn pointer_is_clamped_into_the_screen() {
        let mut s = sel();
        s.handle(Event::Motion(p(5000.0, -30.0)));
        assert_eq!(s.view().pointer, p(1000.0, 0.0));
    }

    #[test]
    fn a_second_press_during_a_drag_changes_nothing() {
        let mut s = sel();
        drag(&mut s, p(100.0, 100.0), p(200.0, 200.0));
        s.handle(Event::Press);
        assert_eq!(
            s.handle(Event::Release),
            region_outcome(0, r(100.0, 100.0, 100.0, 100.0), false)
        );
    }

    #[test]
    fn release_without_a_press_does_nothing() {
        let mut s = sel();
        assert_eq!(s.handle(Event::Release), None);
        assert_eq!(s.outcome(), None);
    }

    #[test]
    fn no_screens_cancels_at_once() {
        let s = Selection::new(Setup {
            screens: vec![],
            windows: vec![],
            pointer: (0, p(0.0, 0.0)),
            remembered: None,
        });
        assert_eq!(s.outcome(), Some(&Outcome::Cancel));
    }

    #[test]
    fn the_size_shown_is_computed_against_the_pictures_own_size() {
        // 1707 x 1.5 = 2560.5 rounds to 2561, but the compositor's picture is 2560 wide.
        let mut st = setup();
        st.screens[0] = Screen {
            width: 1707.0,
            height: 960.0,
            scale: 1.5,
            pixels: (2560, 1440),
        };
        let mut s = Selection::new(st);
        drag(&mut s, p(0.0, 0.0), p(1707.0, 960.0));
        assert_eq!(s.view().size_px, Some((2560, 1440)));
    }

    #[test]
    fn a_pointer_on_a_missing_screen_falls_back_to_the_first() {
        let mut st = setup();
        st.pointer = (9, p(10.0, 10.0));
        assert_eq!(Selection::new(st).view().pointer_screen, 0);
    }

    #[test]
    fn a_window_that_appears_while_selecting_can_be_chosen() {
        let mut st = setup();
        st.windows.clear();
        let mut s = Selection::new(st);
        s.set_mode(Mode::Window);
        assert_eq!(s.view().window, None);
        s.set_windows(setup().windows);
        assert_eq!(s.view().window.map(|w| w.id), Some(2));
        s.handle(Event::Press);
        assert_eq!(
            s.handle(Event::Release),
            Some(Outcome::Window {
                id: 2,
                screen: 0,
                rect: r(300.0, 200.0, 400.0, 250.0),
                copy_only: false
            })
        );
    }

    #[test]
    fn a_new_window_list_keeps_the_tab_choice_while_that_window_stays() {
        let mut s = sel();
        s.handle(Event::KeyDown(Key::Space));
        s.handle(Event::KeyDown(Key::Tab));
        assert_eq!(s.view().window.map(|w| w.id), Some(1));
        s.set_windows(setup().windows);
        assert_eq!(s.view().window.map(|w| w.id), Some(1));
        let without_one: Vec<Window> = setup().windows.into_iter().filter(|w| w.id != 1).collect();
        s.set_windows(without_one);
        assert_eq!(s.view().window.map(|w| w.id), Some(2));
        // The choice was dropped with the window: it does not come back when a window with that id does.
        s.set_windows(setup().windows);
        assert_eq!(s.view().window.map(|w| w.id), Some(2));
    }

    #[test]
    fn set_mode_switches_like_space_and_clears_the_picked_window() {
        let mut s = sel();
        s.set_mode(Mode::Window);
        assert_eq!(s.view().mode, Mode::Window);
        s.set_mode(Mode::Window);
        assert_eq!(s.view().mode, Mode::Window);
        s.set_mode(Mode::Region);
        assert_eq!(s.view().mode, Mode::Region);
    }

    #[test]
    fn set_mode_is_ignored_during_a_drag_and_during_a_window_press() {
        let mut s = sel();
        s.handle(Event::Enter {
            screen: 0,
            pos: p(100.0, 100.0),
        });
        s.handle(Event::Press);
        s.set_mode(Mode::Window);
        assert_eq!(s.view().mode, Mode::Region);
        s.handle(Event::Release);
        s.set_mode(Mode::Window);
        s.handle(Event::Press);
        s.set_mode(Mode::Region);
        assert_eq!(s.view().mode, Mode::Window);
    }

    #[test]
    fn take_screen_takes_the_pointer_screen_even_with_a_region_on_show() {
        let mut s = remembered(1, r(10.0, 10.0, 100.0, 100.0));
        s.handle(Event::Enter {
            screen: 1,
            pos: p(50.0, 50.0),
        });
        s.take_screen();
        assert_eq!(
            s.outcome(),
            Some(&Outcome::Screen {
                screen: 1,
                copy_only: false
            })
        );
    }

    #[test]
    fn take_screen_copies_only_with_control_and_waits_for_a_drag_to_end() {
        let mut s = sel();
        s.handle(Event::Modifiers(CTRL));
        s.take_screen();
        assert_eq!(
            s.outcome(),
            Some(&Outcome::Screen {
                screen: 0,
                copy_only: true
            })
        );
        let mut s = sel();
        s.handle(Event::Press);
        s.handle(Event::Motion(p(300.0, 300.0)));
        s.take_screen();
        assert_eq!(s.outcome(), None);
    }
}
