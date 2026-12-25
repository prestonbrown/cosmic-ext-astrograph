//! One screen's surfaces: the layer surface that holds the frozen picture, and the small subsurfaces on it. A
//! move of the selection changes subsurface positions and sizes, never the picture.

use super::Error;
use super::bar_paint::Painter;
use super::buffers::{self, Busy, Ring};
use super::canvas::Canvas;
use super::icons::Icons;
use super::layout::{IRect, Ring as Rects};
use super::loupe::{self, Geometry};
use super::plan::Plan;
use super::state::{Frame, State};
use super::text::{LabelSize, Text};
use super::theme::{DIM_ALPHA, Theme};
use super::toolbar::Toolbar;
use crate::capture::{self, Transform, upright_pixel};
use std::os::fd::AsFd;
use std::os::fd::AsRawFd;
use wayland_client::protocol::{
    wl_buffer::WlBuffer, wl_output::Transform as WlTransform, wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{Proxy, QueueHandle};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

/// The three colors of the lit rectangle's surroundings, as one-pixel buffers stretched over each area.
pub struct Colors {
    dim: WlBuffer,
    accent: WlBuffer,
    outline: WlBuffer,
}

impl Colors {
    pub fn new(state: &State, qh: &QueueHandle<State>, theme: &Theme) -> Result<Colors, Error> {
        let shm = state.shm.as_ref().ok_or(Error::MissingProtocol("wl_shm"))?;
        let [r, g, b] = theme.accent;
        Ok(Colors {
            dim: buffers::pixel_buffer(shm, qh, [0, 0, 0, DIM_ALPHA])?,
            accent: buffers::pixel_buffer(shm, qh, [b, g, r, 255])?,
            outline: buffers::pixel_buffer(shm, qh, [0, 0, 0, 160])?,
        })
    }

    pub fn destroy(self) {
        self.dim.destroy();
        self.accent.destroy();
        self.outline.destroy();
    }
}

/// A subsurface of a screen's main surface with its own viewport and no input.
struct Sub {
    surface: WlSurface,
    sub: WlSubsurface,
    viewport: WpViewport,
    /// Where it is now, `None` while it has no buffer.
    shown: Option<IRect>,
}

impl Sub {
    fn new(state: &State, qh: &QueueHandle<State>, parent: &WlSurface) -> Result<Sub, Error> {
        let compositor = state
            .compositor
            .as_ref()
            .ok_or(Error::MissingProtocol("wl_compositor"))?;
        let subcompositor = state
            .subcompositor
            .as_ref()
            .ok_or(Error::MissingProtocol("wl_subcompositor"))?;
        let viewporter = state
            .viewporter
            .as_ref()
            .ok_or(Error::MissingProtocol("wp_viewporter"))?;
        let surface = compositor.create_surface(qh, ());
        // An empty input region: the pointer sees only the main surface.
        let region = compositor.create_region(qh, ());
        surface.set_input_region(Some(&region));
        region.destroy();
        let sub = subcompositor.get_subsurface(&surface, parent, qh, ());
        let viewport = viewporter.get_viewport(&surface, qh, ());
        Ok(Sub {
            surface,
            sub,
            viewport,
            shown: None,
        })
    }

    /// Shows a one-pixel color buffer over `rect`, or hides it. True if anything was sent.
    fn set_color(&mut self, rect: Option<IRect>, color: &WlBuffer) -> bool {
        if rect == self.shown {
            return false;
        }
        match rect {
            None => {
                self.surface.attach(None, 0, 0);
                self.surface.commit();
            }
            Some(r) => {
                if self.shown.is_none() {
                    self.surface.attach(Some(color), 0, 0);
                    self.surface.damage_buffer(0, 0, 1, 1);
                }
                if self.shown.is_none_or(|s| (s.x, s.y) != (r.x, r.y)) {
                    self.sub.set_position(r.x, r.y);
                }
                if self.shown.is_none_or(|s| (s.w, s.h) != (r.w, r.h)) {
                    self.viewport.set_destination(r.w, r.h);
                }
                self.surface.commit();
            }
        }
        self.shown = rect;
        true
    }

    fn move_to(&mut self, rect: IRect) {
        if self.shown.is_none_or(|s| (s.x, s.y) != (rect.x, rect.y)) {
            self.sub.set_position(rect.x, rect.y);
        }
        if let Some(shown) = &mut self.shown {
            shown.x = rect.x;
            shown.y = rect.y;
        }
    }

    /// Puts a new picture of `real` pixels over `rect`.
    fn set_picture(&mut self, rect: IRect, buffer: &WlBuffer, real: (i32, i32)) {
        self.surface.attach(Some(buffer), 0, 0);
        self.surface.damage_buffer(0, 0, real.0, real.1);
        self.sub.set_position(rect.x, rect.y);
        self.viewport.set_destination(rect.w, rect.h);
        self.surface.commit();
        self.shown = Some(rect);
    }

    fn destroy(self) {
        self.viewport.destroy();
        self.sub.destroy();
        self.surface.destroy();
    }
}

fn subs<const N: usize>(
    state: &State,
    qh: &QueueHandle<State>,
    parent: &WlSurface,
) -> Result<[Sub; N], Error> {
    let v: Result<Vec<Sub>, Error> = (0..N).map(|_| Sub::new(state, qh, parent)).collect();
    v?.try_into()
        .map_err(|_| Error::Memory("subsurface count".into()))
}

/// A layer surface that exists before its picture does, so the compositor can map it while the capture runs.
pub struct Pending {
    pub id: usize,
    pub name: String,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
}

impl Pending {
    /// Opens a layer surface on `output`, with no buffer yet. It asks for the keyboard now because the
    /// compositor decides focus when a surface is created, not when a request changes later; a surface without
    /// a buffer takes nothing, so open menus survive until the picture is committed.
    pub fn open(
        state: &mut State,
        qh: &QueueHandle<State>,
        id: usize,
        output_index: usize,
    ) -> Result<Pending, Error> {
        let compositor = state
            .compositor
            .as_ref()
            .ok_or(Error::MissingProtocol("wl_compositor"))?;
        let shell = state
            .layer_shell
            .as_ref()
            .ok_or(Error::MissingProtocol("zwlr_layer_shell_v1"))?;
        let viewporter = state
            .viewporter
            .as_ref()
            .ok_or(Error::MissingProtocol("wp_viewporter"))?;
        let output = &state.outputs[output_index];
        let surface = compositor.create_surface(qh, ());
        let layer = shell.get_layer_surface(
            &surface,
            Some(&output.wl),
            Layer::Overlay,
            "astrograph".into(),
            qh,
            id,
        );
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_exclusive_zone(-1);
        layer.set_size(0, 0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let viewport = viewporter.get_viewport(&surface, qh, ());
        surface.commit();
        state.layers.insert(id, Default::default());
        state.surfaces.push(surface.id());
        Ok(Pending {
            id,
            name: output.name.clone().unwrap_or_default(),
            surface,
            layer,
            viewport,
        })
    }

    pub fn destroy(self, state: &mut State) {
        state.surfaces.retain(|s| *s != self.surface.id());
        state.layers.remove(&self.id);
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
    }
}

/// One screen, shown.
pub struct Screen {
    pub id: usize,
    pub name: String,
    pub logical: (i32, i32),
    pub scale: f64,
    /// The captured picture, handed back to the caller at the end.
    pub capture: capture::Screen,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    picture: WlBuffer,
    pool: wayland_client::protocol::wl_shm_pool::WlShmPool,
    map: capture::Mapping,
    dim: [Sub; 4],
    accent: [Sub; 4],
    outline: [Sub; 4],
    label: Sub,
    label_ring: Ring,
    label_text: Option<String>,
    /// The magnifier's surface and buffers, made the first time it is wanted so a selection without one pays
    /// nothing for it.
    loupe: Option<(Sub, Ring)>,
    loupe_geometry: Geometry,
    loupe_center: Option<(i64, i64)>,
    /// Making the magnifier failed once; it is not tried again for this selection.
    loupe_failed: bool,
    /// The toolbar's picture: one subsurface above everything else, with a ring made on first use.
    bar: Sub,
    bar_ring: Option<(Ring, usize)>,
    /// Slots the compositor had not released when a new magnifier or label was due.
    pub skipped_updates: u32,
    /// The magnifier or the label shows something old, because no slot was free for the new picture. Drawn again
    /// when the compositor gives a buffer back.
    pub behind: bool,
    /// The same for the toolbar.
    pub bar_behind: bool,
}

/// The largest label the ring has room for.
const WIDEST_LABEL: &str = "99999 \u{d7} 99999";

impl Screen {
    /// Gives a pending surface its picture. Nothing is sent to the screen until the
    /// caller commits, so the first frame can already carry the dimming.
    pub fn show(
        state: &mut State,
        qh: &QueueHandle<State>,
        pending: Pending,
        size: (i32, i32),
        capture: capture::Screen,
        text: &Text,
    ) -> Result<Screen, Error> {
        let shm = state.shm.clone().ok_or(Error::MissingProtocol("wl_shm"))?;
        let picture = &capture.picture;
        let (pw, ph, stride) = (
            picture.width() as i32,
            picture.height() as i32,
            picture.stride() as i32,
        );
        let bytes = stride as i64 * i64::from(ph);
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(picture.fd().as_raw_fd(), &mut stat) } != 0
            || (stat.st_size as i64) < bytes
        {
            return Err(Error::Memory(
                "the picture's memory is shorter than its size".into(),
            ));
        }
        let pool = shm.create_pool(picture.fd().as_fd(), bytes as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            pw,
            ph,
            stride,
            picture.format().to_wl(),
            qh,
            Busy::default(),
        );
        let map = picture.map().map_err(Error::Capture)?;

        let scale = capture.scale;
        let loupe_geometry = Geometry::new(scale);
        let label_slot = {
            let s = text.label_size(WIDEST_LABEL, scale);
            (s.real.0 * s.real.1 * 4) as usize
        };
        let parent = pending.surface.clone();
        let dim = subs::<4>(state, qh, &parent)?;
        let outline = subs::<4>(state, qh, &parent)?;
        let accent = subs::<4>(state, qh, &parent)?;
        let label = Sub::new(state, qh, &parent)?;
        let bar = Sub::new(state, qh, &parent)?;
        let label_ring = Ring::new(&shm, qh, label_slot, 4)?;

        pending
            .surface
            .set_buffer_transform(wl_transform(picture.transform()));
        pending.viewport.set_destination(size.0, size.1);
        pending.surface.attach(Some(&buffer), 0, 0);
        pending.surface.damage_buffer(0, 0, pw, ph);

        Ok(Screen {
            id: pending.id,
            name: pending.name,
            logical: size,
            scale,
            capture,
            surface: pending.surface,
            layer: pending.layer,
            viewport: pending.viewport,
            picture: buffer,
            pool,
            map,
            dim,
            accent,
            outline,
            label,
            label_ring,
            label_text: None,
            loupe: None,
            loupe_geometry,
            loupe_center: None,
            loupe_failed: false,
            bar,
            bar_ring: None,
            skipped_updates: 0,
            behind: false,
            bar_behind: false,
        })
    }

    pub fn pixel_size(&self) -> (u32, u32) {
        self.capture.picture.upright_size()
    }

    /// Draws `plan`, sending only what differs from what is already shown. Returns true when anything was
    /// sent, in which case the caller commits the main surface.
    pub fn apply(
        &mut self,
        state: &State,
        qh: &QueueHandle<State>,
        colors: &Colors,
        text: &Text,
        theme: &Theme,
        plan: &Plan,
    ) -> bool {
        self.behind = false;
        let mut sent = false;
        let rings: [(&mut [Sub; 4], &Rects, &WlBuffer); 3] = [
            (&mut self.dim, &plan.frame.dim, &colors.dim),
            (&mut self.outline, &plan.frame.outline, &colors.outline),
            (&mut self.accent, &plan.frame.accent, &colors.accent),
        ];
        for (subs, wanted, color) in rings {
            for (sub, rect) in subs.iter_mut().zip(wanted) {
                sent |= sub.set_color(*rect, color);
            }
        }
        sent |= self.apply_loupe(state, qh, plan);
        sent |= self.apply_label(qh, text, theme, plan);
        sent
    }

    fn apply_loupe(&mut self, state: &State, qh: &QueueHandle<State>, plan: &Plan) -> bool {
        let Some((rect, center)) = plan.loupe else {
            if let Some((loupe, _)) = self.loupe.as_mut().filter(|(l, _)| l.shown.is_some()) {
                loupe.surface.attach(None, 0, 0);
                loupe.surface.commit();
                loupe.shown = None;
                self.loupe_center = None;
                return true;
            }
            return false;
        };
        if self.loupe.is_none() {
            if self.loupe_failed {
                return false;
            }
            match self.make_loupe(state, qh) {
                Ok(made) => self.loupe = Some(made),
                Err(_) => {
                    self.loupe_failed = true;
                    crate::log!("magnifier unavailable");
                    return false;
                }
            }
        }
        let Some((loupe, ring)) = self.loupe.as_mut() else {
            return false;
        };
        if loupe.shown.is_some() && self.loupe_center == Some(center) {
            let moved = loupe.shown.map(|s| (s.x, s.y)) != Some((rect.x, rect.y));
            loupe.move_to(rect);
            return moved;
        }
        let side = self.loupe_geometry.side;
        let Some(slot) = ring.acquire(qh, side, side) else {
            self.skipped_updates += 1;
            self.behind = true;
            return false;
        };
        let (picture, bytes) = (&self.capture.picture, self.map.as_slice());
        loupe::render(
            ring.pixels(slot, side, side),
            &self.loupe_geometry,
            center,
            |x, y| {
                let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
                upright_pixel(picture, bytes, x, y).map(|[r, g, b, _]| [r, g, b])
            },
        );
        let buffer = ring.take_buffer(slot).clone();
        loupe.set_picture(rect, &buffer, (side, side));
        self.loupe_center = Some(center);
        true
    }

    /// The magnifier's subsurface, stacked above the label and below the toolbar, and its buffer ring.
    fn make_loupe(&self, state: &State, qh: &QueueHandle<State>) -> Result<(Sub, Ring), Error> {
        let shm = state.shm.as_ref().ok_or(Error::MissingProtocol("wl_shm"))?;
        let side = self.loupe_geometry.side;
        let sub = Sub::new(state, qh, &self.surface)?;
        sub.sub.place_above(&self.label.surface);
        let ring = Ring::new(shm, qh, (side * side * 4) as usize, 3)?;
        Ok((sub, ring))
    }

    fn apply_label(
        &mut self,
        qh: &QueueHandle<State>,
        text: &Text,
        theme: &Theme,
        plan: &Plan,
    ) -> bool {
        let Some((rect, content)) = &plan.label else {
            if self.label.shown.is_some() {
                self.label.surface.attach(None, 0, 0);
                self.label.surface.commit();
                self.label.shown = None;
                self.label_text = None;
                return true;
            }
            return false;
        };
        if self.label.shown.is_some() && self.label_text.as_ref() == Some(content) {
            let moved = self.label.shown.map(|s| (s.x, s.y)) != Some((rect.x, rect.y));
            self.label.move_to(*rect);
            return moved;
        }
        let size: LabelSize = text.label_size(content, self.scale);
        let Some(slot) = self.label_ring.acquire(qh, size.real.0, size.real.1) else {
            self.skipped_updates += 1;
            self.behind = true;
            return false;
        };
        text.draw(
            self.label_ring.pixels(slot, size.real.0, size.real.1),
            &size,
            content,
            self.scale,
            theme.panel,
            theme.text,
        );
        let buffer = self.label_ring.take_buffer(slot).clone();
        let placed = IRect::new(rect.x, rect.y, size.logical.0, size.logical.1);
        self.label.set_picture(placed, &buffer, size.real);
        self.label_text = Some(content.clone());
        true
    }

    /// Draws the toolbar, or hides it when `toolbar` is `None` or hidden. True when something was sent and the
    /// caller must commit. Sets `bar_behind` when the compositor holds every buffer, so the caller tries again.
    pub fn draw_toolbar(
        &mut self,
        qh: &QueueHandle<State>,
        shm: &wayland_client::protocol::wl_shm::WlShm,
        toolbar: Option<&Toolbar>,
        painter: &Painter,
        icons: &mut Icons,
    ) -> bool {
        self.bar_behind = false;
        let Some(tb) = toolbar.filter(|t| !t.hidden()) else {
            if self.bar.shown.is_some() {
                self.bar.surface.attach(None, 0, 0);
                self.bar.surface.commit();
                self.bar.shown = None;
                return true;
            }
            return false;
        };
        let b = tb.layout().bounds;
        let real = (
            (f64::from(b.w) * self.scale).round() as i32,
            (f64::from(b.h) * self.scale).round() as i32,
        );
        if real.0 <= 0 || real.1 <= 0 {
            return false;
        }
        let need = (real.0 * real.1 * 4) as usize;
        if self.bar_ring.as_ref().is_none_or(|(_, slot)| *slot < need) {
            if let Some((old, _)) = self.bar_ring.take() {
                old.destroy();
            }
            match Ring::new(shm, qh, need, 2) {
                Ok(r) => self.bar_ring = Some((r, need)),
                Err(_) => return false,
            }
        }
        let (ring, _) = self.bar_ring.as_mut().expect("just made");
        let Some(slot) = ring.acquire(qh, real.0, real.1) else {
            self.skipped_updates += 1;
            self.bar_behind = true;
            return false;
        };
        painter.paint(
            &mut Canvas::new(
                ring.pixels(slot, real.0, real.1),
                real.0 as usize,
                real.1 as usize,
            ),
            tb,
            icons,
        );
        let buffer = ring.take_buffer(slot).clone();
        self.bar.set_picture(b, &buffer, real);
        true
    }

    /// Requests a frame callback and commits.
    pub fn commit(&self, qh: &QueueHandle<State>, frame: Option<Frame>) {
        if let Some(frame) = frame {
            self.surface.frame(qh, frame);
        }
        self.surface.commit();
    }

    pub fn surface_id(&self) -> wayland_client::backend::ObjectId {
        self.surface.id()
    }

    /// Releases the keyboard, then destroys everything, children first. Returns the picture to the caller.
    pub fn destroy(self, state: &mut State) -> capture::Screen {
        state.surfaces.retain(|s| *s != self.surface.id());
        state.layers.remove(&self.id);
        self.layer
            .set_keyboard_interactivity(KeyboardInteractivity::None);
        for sub in self.dim.into_iter().chain(self.outline).chain(self.accent) {
            sub.destroy();
        }
        self.label.destroy();
        if let Some((loupe, ring)) = self.loupe {
            loupe.destroy();
            ring.destroy();
        }
        self.bar.destroy();
        if let Some((ring, _)) = self.bar_ring {
            ring.destroy();
        }
        self.label_ring.destroy();
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
        self.picture.destroy();
        self.pool.destroy();
        drop(self.map);
        self.capture
    }
}

fn wl_transform(t: Transform) -> WlTransform {
    match t {
        Transform::Normal => WlTransform::Normal,
        Transform::Rotate90 => WlTransform::_90,
        Transform::Rotate180 => WlTransform::_180,
        Transform::Rotate270 => WlTransform::_270,
        Transform::Flipped => WlTransform::Flipped,
        Transform::Flipped90 => WlTransform::Flipped90,
        Transform::Flipped180 => WlTransform::Flipped180,
        Transform::Flipped270 => WlTransform::Flipped270,
    }
}
