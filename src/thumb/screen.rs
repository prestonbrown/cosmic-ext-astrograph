//! One screen's thumbnail stack on the compositor: the layer surface that holds it and the pictures of its cards.

use std::collections::HashMap;
use std::path::PathBuf;

use super::layout::{SURFACE_H, SURFACE_W, input_rects};
use super::paint::{Picture, paint};
use super::state::{Stack, View};
use crate::overlay::buffers::Ring;
use crate::overlay::canvas::Canvas;
use crate::overlay::state::State;
use crate::overlay::text::Text;
use crate::overlay::theme::Theme;
use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_output::WlOutput, wl_surface::WlSurface};
use wayland_client::{Proxy, QueueHandle};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

pub struct Card {
    pub file: PathBuf,
    pub picture: Picture,
}

/// What exists only while the stack is on show.
struct Surface {
    id: usize,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    ring: Ring,
    /// The places of the cards the input region covers.
    region_slots: Option<Vec<usize>>,
    keyboard: bool,
}

pub struct Screen {
    pub name: String,
    pub scale: f64,
    pub logical: (i32, i32),
    pub stack: Stack,
    pub cards: HashMap<u32, Card>,
    surf: Option<Surface>,
    drawn: Option<Vec<View>>,
}

impl Screen {
    pub fn new(name: &str, scale: f64, logical: (i32, i32)) -> Screen {
        Screen {
            name: name.to_owned(),
            scale,
            logical,
            stack: Stack::new(),
            cards: HashMap::new(),
            surf: None,
            drawn: None,
        }
    }

    pub fn surface_id(&self) -> Option<ObjectId> {
        self.surf.as_ref().map(|s| s.surface.id())
    }

    pub fn surface(&self) -> Option<&WlSurface> {
        self.surf.as_ref().map(|s| &s.surface)
    }

    pub fn is_shown(&self) -> bool {
        self.surf.is_some()
    }

    fn size_px(&self) -> (i32, i32) {
        (
            (f64::from(SURFACE_W) * self.scale).round() as i32,
            (f64::from(SURFACE_H) * self.scale).round() as i32,
        )
    }

    /// Opens the layer surface at the bottom right of `output`.
    pub fn show(
        &mut self,
        state: &mut State,
        qh: &QueueHandle<State>,
        id: usize,
        output: Option<&WlOutput>,
    ) -> Result<(), String> {
        if self.surf.is_some() {
            return Ok(());
        }
        let missing = |what: &str| format!("the compositor lacks {what}");
        let compositor = state
            .compositor
            .as_ref()
            .ok_or_else(|| missing("wl_compositor"))?;
        let viewporter = state
            .viewporter
            .as_ref()
            .ok_or_else(|| missing("wp_viewporter"))?;
        let shell = state
            .layer_shell
            .as_ref()
            .ok_or_else(|| missing("layer shell"))?;
        let shm = state.shm.as_ref().ok_or_else(|| missing("wl_shm"))?;
        let surface = compositor.create_surface(qh, ());
        let layer = shell.get_layer_surface(
            &surface,
            output,
            Layer::Overlay,
            "astrograph-thumbnail".into(),
            qh,
            id,
        );
        layer.set_anchor(Anchor::Bottom | Anchor::Right);
        layer.set_size(SURFACE_W as u32, SURFACE_H as u32);
        layer.set_exclusive_zone(0);
        // The keyboard stays with the user's window until the pointer is over a card (see `want_keyboard`).
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let viewport = viewporter.get_viewport(&surface, qh, ());
        let (w, h) = self.size_px();
        let ring = Ring::new(shm, qh, (w * h * 4) as usize, 2).map_err(|e| e.to_string())?;
        surface.commit();
        state.layers.insert(id, Default::default());
        state.surfaces.push(surface.id());
        self.surf = Some(Surface {
            id,
            surface,
            layer,
            viewport,
            ring,
            region_slots: None,
            keyboard: false,
        });
        self.drawn = None;
        Ok(())
    }

    /// Lets the surface take the keyboard when asked (for Esc) while the pointer is over it, and never otherwise.
    pub fn want_keyboard(&mut self, on: bool) {
        if let Some(s) = &mut self.surf
            && s.keyboard != on
        {
            s.layer.set_keyboard_interactivity(if on {
                KeyboardInteractivity::OnDemand
            } else {
                KeyboardInteractivity::None
            });
            s.surface.commit();
            s.keyboard = on;
        }
    }

    /// Takes the surface off the screen. The cards stay.
    pub fn hide(&mut self, state: &mut State) {
        if let Some(s) = self.surf.take() {
            state.layers.remove(&s.id);
            state.surfaces.retain(|x| *x != s.surface.id());
            s.viewport.destroy();
            s.layer.destroy();
            s.surface.destroy();
            s.ring.destroy();
        }
        self.drawn = None;
    }

    /// Whether the compositor has closed the surface under us.
    pub fn closed(&self, state: &State) -> bool {
        self.surf
            .as_ref()
            .is_some_and(|s| state.layers.get(&s.id).is_some_and(|l| l.closed))
    }

    /// Draws the stack if what is on show has changed. Returns false when the compositor still holds both
    /// buffers, so the caller tries again soon.
    pub fn draw(
        &mut self,
        state: &State,
        qh: &QueueHandle<State>,
        now: u64,
        theme: &Theme,
        text: &Text,
    ) -> bool {
        let (w, h) = self.size_px();
        let views = self.stack.views(now);
        let Some(s) = &mut self.surf else { return true };
        if state.layers.get(&s.id).and_then(|l| l.size).is_none() {
            // Not configured yet.
            return true;
        }
        if self.drawn.as_ref() == Some(&views) {
            return true;
        }
        let Some(slot) = s.ring.acquire(qh, w, h) else {
            return false;
        };
        let pictures: HashMap<u32, &Picture> =
            self.cards.iter().map(|(k, c)| (*k, &c.picture)).collect();
        paint(
            &mut Canvas::new(s.ring.pixels(slot, w, h), w as usize, h as usize),
            &views,
            &pictures,
            theme,
            text,
            self.scale,
        );
        let slots: Vec<usize> = views.iter().map(|v| v.slot).collect();
        if s.region_slots.as_ref() != Some(&slots) {
            if let Some(compositor) = &state.compositor {
                let region = compositor.create_region(qh, ());
                for r in input_rects(&slots) {
                    region.add(r.x as i32, r.y as i32, r.w as i32, r.h as i32);
                }
                s.surface.set_input_region(Some(&region));
                region.destroy();
            }
            s.region_slots = Some(slots);
        }
        s.viewport.set_destination(SURFACE_W, SURFACE_H);
        s.surface.attach(Some(s.ring.take_buffer(slot)), 0, 0);
        s.surface.damage_buffer(0, 0, w, h);
        s.surface.commit();
        self.drawn = Some(views);
        true
    }
}
