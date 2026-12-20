//! One pinned picture on screen.
//!
//! A layer surface covers the whole screen, with a one-pixel transparent buffer stretched over it and an input
//! region the size of the picture, so the rest of the screen is clicks-through. The picture is a subsurface of it.
//! Moving the pin changes the subsurface position and the input region; the layer surface never moves, so the
//! pointer positions it reports are screen positions and a drag has no feedback loop.

use super::state::{DoubleClick, Pin};
use crate::geometry::Point;
use crate::overlay::buffers::{self, Ring};
use crate::overlay::canvas::{Canvas, FRect};
use crate::overlay::state::State;
use crate::overlay::theme::Theme;
use crate::thumb::image::{Image, resize};
use std::time::{Duration, Instant};
use wayland_client::backend::ObjectId;
use wayland_client::protocol::{
    wl_buffer::WlBuffer, wl_output::WlOutput, wl_subsurface::WlSubsurface, wl_surface::WlSurface,
};
use wayland_client::{Proxy, QueueHandle};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

/// How the pin holds the keyboard.
#[derive(Clone, Copy)]
enum Keyboard {
    /// Not asked for: the keyboard stays with the user's window.
    Never,
    /// Asked for exclusively since this moment.
    Asked(Instant),
    /// Asked for on demand, after a click.
    OnDemand,
}

/// The longest the exclusive request lasts when the compositor does not answer it.
const KEYBOARD_HOLD: Duration = Duration::from_millis(300);

pub struct PinWindow {
    /// The key of this surface in `State::layers`.
    pub id: usize,
    pub screen: String,
    scale: f64,
    parent: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    parent_viewport: WpViewport,
    clear: WlBuffer,
    child: WlSurface,
    sub: WlSubsurface,
    child_viewport: WpViewport,
    /// Made once the screen's size is known; two buffers of the largest the picture can become.
    ring: Option<Ring>,
    source: Image,
    /// `None` until the compositor has said how big the screen is.
    pub pin: Option<Pin>,
    /// The picture at the size last drawn, so a move does not resize again.
    cache: Option<Image>,
    pub dirty: bool,
    /// Whether the transparent buffer is on the layer surface.
    attached: bool,
    /// Where on the picture the button went down while it is held.
    pub grab: Option<Point>,
    pub double: DoubleClick,
    /// The screen size last configured, in logical pixels.
    screen_size: (i32, i32),
    keyboard: Keyboard,
    /// How many times this pin was reopened after its screen went away.
    pub reopened: u8,
}

impl PinWindow {
    pub fn scale(&self) -> f64 {
        self.scale
    }

    pub fn surface_id(&self) -> ObjectId {
        self.parent.id()
    }

    /// Opens a pin of `source` on `output`. It shows once the compositor has configured the layer surface.
    pub fn create(
        state: &mut State,
        qh: &QueueHandle<State>,
        id: usize,
        screen: &str,
        output: Option<&WlOutput>,
        scale: f64,
        source: Image,
    ) -> Result<PinWindow, String> {
        let missing = |what: &str| format!("the compositor lacks {what}");
        let compositor = state
            .compositor
            .as_ref()
            .ok_or_else(|| missing("wl_compositor"))?;
        let subcompositor = state
            .subcompositor
            .as_ref()
            .ok_or_else(|| missing("wl_subcompositor"))?;
        let viewporter = state
            .viewporter
            .as_ref()
            .ok_or_else(|| missing("wp_viewporter"))?;
        let shell = state
            .layer_shell
            .as_ref()
            .ok_or_else(|| missing("layer shell"))?;
        let shm = state.shm.as_ref().ok_or_else(|| missing("wl_shm"))?;
        let parent = compositor.create_surface(qh, ());
        let layer = shell.get_layer_surface(
            &parent,
            output,
            Layer::Overlay,
            "astrograph-pin".into(),
            qh,
            id,
        );
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_exclusive_zone(-1);
        layer.set_size(0, 0);
        // The keyboard stays with the user's window until they click the pin (see `take_keyboard`).
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let parent_viewport = viewporter.get_viewport(&parent, qh, ());
        let child = compositor.create_surface(qh, ());
        // The picture takes no input of its own: the pointer sees only the layer surface.
        let none = compositor.create_region(qh, ());
        child.set_input_region(Some(&none));
        none.destroy();
        let sub = subcompositor.get_subsurface(&child, &parent, qh, ());
        let child_viewport = viewporter.get_viewport(&child, qh, ());
        let clear = buffers::pixel_buffer(shm, qh, [0, 0, 0, 0]).map_err(|e| e.to_string())?;
        parent.commit();
        state.layers.insert(id, Default::default());
        state.surfaces.push(parent.id());
        Ok(PinWindow {
            id,
            screen: screen.to_owned(),
            scale,
            parent,
            layer,
            parent_viewport,
            clear,
            child,
            sub,
            child_viewport,
            ring: None,
            source,
            pin: None,
            cache: None,
            dirty: true,
            attached: false,
            grab: None,
            double: DoubleClick::default(),
            screen_size: (0, 0),
            keyboard: Keyboard::Never,
            reopened: 0,
        })
    }

    /// Learns the screen's size once configured, and makes the first pin and the buffers from it. The buffers are
    /// as big as the screen in real pixels, the most the picture can grow to; pages nobody writes cost nothing.
    pub fn configured(&mut self, state: &State, qh: &QueueHandle<State>) {
        let Some((w, h)) = state.layers.get(&self.id).and_then(|l| l.size) else {
            return;
        };
        let (Some(shm), true) = (state.shm.as_ref(), w > 0 && h > 0) else {
            return;
        };
        if self.pin.is_some() && (w, h) == self.screen_size {
            return;
        }
        let bytes = (f64::from(w) * self.scale).ceil() as usize
            * (f64::from(h) * self.scale).ceil() as usize
            * 4;
        let Ok(ring) = Ring::new(shm, qh, bytes, 2) else {
            return;
        };
        if let Some(old) = self.ring.replace(ring) {
            old.destroy();
        }
        self.screen_size = (w, h);
        let screen = (f64::from(w), f64::from(h));
        match &mut self.pin {
            Some(pin) => pin.set_screen(screen),
            None => {
                self.pin = Some(Pin::new(
                    self.source.w as u32,
                    self.source.h as u32,
                    self.scale,
                    screen,
                ));
            }
        }
        self.parent_viewport.set_destination(w, h);
        self.cache = None;
        self.dirty = true;
    }

    /// Gives the keyboard to the pin, for a click on it. The compositor hands an on-demand surface the keyboard
    /// only when it was on-demand before the click, so the pin asks for it exclusively first and, once it has it
    /// (see [`settle_keyboard`](PinWindow::settle_keyboard)), goes back to on-demand: it keeps the keyboard until the
    /// user clicks elsewhere and never holds it from them.
    pub fn take_keyboard(&mut self) {
        if matches!(self.keyboard, Keyboard::Never) {
            self.layer
                .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            self.parent.commit();
            self.keyboard = Keyboard::Asked(Instant::now());
        }
    }

    /// Ends the exclusive request once the compositor has given the pin the keyboard (`granted`), or has not
    /// within [`KEYBOARD_HOLD`].
    pub fn settle_keyboard(&mut self, granted: bool) {
        if let Keyboard::Asked(at) = self.keyboard
            && (granted || at.elapsed() >= KEYBOARD_HOLD)
        {
            self.layer
                .set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
            self.parent.commit();
            self.keyboard = Keyboard::OnDemand;
        }
    }

    /// Whether the pin needs to be called again soon for [`settle_keyboard`](PinWindow::settle_keyboard).
    pub fn keyboard_pending(&self) -> bool {
        matches!(self.keyboard, Keyboard::Asked(_))
    }

    /// Takes the pin off the screen and returns its picture, to show again elsewhere.
    pub fn into_source(self, state: &mut State) -> Image {
        let source = self.source.clone();
        self.close(state);
        source
    }

    pub fn closed(&self, state: &State) -> bool {
        state.layers.get(&self.id).is_some_and(|l| l.closed)
    }

    /// Draws the picture at its current size and position, if anything changed. Returns false when it could not
    /// because the compositor still holds the buffers; call again soon.
    pub fn draw(&mut self, state: &State, qh: &QueueHandle<State>, theme: &Theme) -> bool {
        let (Some(pin), Some(ring)) = (self.pin.clone(), self.ring.as_mut()) else {
            return true;
        };
        if !self.dirty {
            return true;
        }
        let (dw, dh) = (
            (pin.w * self.scale).round().max(1.0) as usize,
            (pin.h * self.scale).round().max(1.0) as usize,
        );
        let Some(slot) = ring.acquire(qh, dw as i32, dh as i32) else {
            return false;
        };
        if self.cache.as_ref().is_none_or(|c| (c.w, c.h) != (dw, dh)) {
            self.cache = Some(resize(&self.source, dw, dh));
        }
        {
            let cache = self.cache.as_ref().expect("resized above");
            let px = ring.pixels(slot, dw as i32, dh as i32);
            px.copy_from_slice(&cache.bgra);
            let line = self.scale.round().max(1.0) as f32;
            Canvas::new(px, dw, dh).stroke_rrect(
                FRect::new(0.0, 0.0, dw as f32, dh as f32),
                0.0,
                line,
                [theme.text[0], theme.text[1], theme.text[2], 70],
            );
        }
        if !self.attached {
            self.parent.attach(Some(&self.clear), 0, 0);
            self.parent.damage_buffer(0, 0, 1, 1);
            self.attached = true;
        }
        self.child_viewport
            .set_destination(pin.w as i32, pin.h as i32);
        self.child.attach(Some(ring.take_buffer(slot)), 0, 0);
        self.child.damage_buffer(0, 0, dw as i32, dh as i32);
        self.child.commit();
        let (x, y) = (pin.pos.x.round() as i32, pin.pos.y.round() as i32);
        self.sub.set_position(x, y);
        if let Some(compositor) = &state.compositor {
            let region = compositor.create_region(qh, ());
            region.add(x, y, pin.w as i32, pin.h as i32);
            self.parent.set_input_region(Some(&region));
            region.destroy();
        }
        self.parent.commit();
        self.dirty = false;
        true
    }

    /// Takes the pin off the screen and frees everything it held.
    pub fn close(self, state: &mut State) {
        state.layers.remove(&self.id);
        state.surfaces.retain(|s| *s != self.parent.id());
        self.child_viewport.destroy();
        self.sub.destroy();
        self.child.destroy();
        self.parent_viewport.destroy();
        self.layer.destroy();
        self.parent.destroy();
        self.clear.destroy();
        if let Some(ring) = self.ring {
            ring.destroy();
        }
    }
}
