//! One screen's thumbnail stack on the compositor: the layer surface that holds it and the pictures of its cards.

use std::collections::HashMap;
use std::path::PathBuf;

use super::layout::{SURFACE_H, SURFACE_W, input_rects};
use super::paint::{Picture, paint};
use super::state::{Stack, View};
use crate::overlay::buffers::Ring;
use crate::overlay::canvas::Canvas;
use crate::overlay::icons::Icons;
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
    /// The file's pixels per logical pixel.
    pub picture_scale: f64,
    /// The file as it was when the picture was made; a different file there later makes the picture stale.
    pub stamp: Option<crate::editor::io::FileStamp>,
    /// The card was sent away because its file changed.
    pub stale: bool,
    /// The file is being moved to the trash or is there, so it is not where the card says.
    pub deleting: bool,
    /// Where in the trash it is, for Undo.
    pub trashed: Option<PathBuf>,
}

/// What exists only while the stack is on show.
struct Surface {
    id: usize,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    ring: Ring,
    /// The places of the cards the input region covers.
    region_slots: Option<Vec<(usize, bool)>>,
}

pub struct Screen {
    pub name: String,
    pub scale: f64,
    pub logical: (i32, i32),
    pub stack: Stack,
    pub cards: HashMap<u32, Card>,
    /// How many times in a row the compositor closed the surface.
    pub refusals: u32,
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
            refusals: 0,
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
        // The keyboard always stays with the user's window.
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
        });
        self.drawn = None;
        Ok(())
    }

    /// Drops every card of this screen and returns how many there were.
    pub fn give_up(&mut self) -> usize {
        let n = self.cards.len();
        self.stack = Stack::new();
        self.cards.clear();
        n
    }

    /// Takes the surface off the screen. The cards stay; the pointer and button state go with the surface.
    pub fn hide(&mut self, state: &mut State) {
        self.stack.forget_pointer();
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
        icons: &mut Icons,
    ) -> bool {
        let (w, h) = self.size_px();
        let views = self.stack.views(now);
        let Some(s) = &mut self.surf else { return true };
        if state.layers.get(&s.id).and_then(|l| l.size).is_none() {
            // Not configured yet.
            return true;
        }
        self.refusals = 0;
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
            icons,
            self.scale,
        );
        let slots: Vec<(usize, bool)> = views.iter().map(|v| (v.slot, v.deleted)).collect();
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
