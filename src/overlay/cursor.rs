//! The pointer's cursor: a named shape through cursor-shape-v1 where the compositor offers it, else the user's
//! xcursor theme.

use super::state::State;
use wayland_client::protocol::{wl_pointer::WlPointer, wl_surface::WlSurface};
use wayland_client::{Connection, QueueHandle};
use wayland_cursor::CursorTheme;
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;

/// Which cursor the selection wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Region mode: a crosshair to aim with.
    Crosshair,
    /// Window mode: a pointing hand over the window to click.
    Pointer,
    /// Over the toolbar's empty parts.
    Arrow,
}

impl Kind {
    pub fn shape(self) -> Shape {
        match self {
            Kind::Crosshair => Shape::Crosshair,
            Kind::Pointer => Shape::Pointer,
            Kind::Arrow => Shape::Default,
        }
    }

    /// The xcursor theme's name for it.
    pub fn xcursor_name(self) -> &'static str {
        match self {
            Kind::Crosshair => "crosshair",
            Kind::Pointer => "pointer",
            Kind::Arrow => "default",
        }
    }
}

/// The cursor drawn from the xcursor theme, for compositors without cursor-shape-v1.
pub struct Fallback {
    theme: CursorTheme,
    surface: WlSurface,
}

impl Fallback {
    pub fn load(conn: &Connection, state: &State, qh: &QueueHandle<State>) -> Option<Fallback> {
        let theme = CursorTheme::load(conn, state.shm.clone()?, 24).ok()?;
        let surface = state.compositor.as_ref()?.create_surface(qh, ());
        Some(Fallback { theme, surface })
    }

    /// Sets the pointer's cursor. False when the theme has no such cursor.
    pub fn apply(&mut self, pointer: &WlPointer, serial: u32, kind: Kind) -> bool {
        let Some(cursor) = self.theme.get_cursor(kind.xcursor_name()) else {
            return false;
        };
        let image = &cursor[0];
        let (hx, hy) = image.hotspot();
        let (w, h) = image.dimensions();
        self.surface.attach(Some(image), 0, 0);
        self.surface.damage_buffer(0, 0, w as i32, h as i32);
        self.surface.commit();
        pointer.set_cursor(serial, Some(&self.surface), hx as i32, hy as i32);
        true
    }

    pub fn destroy(self) {
        self.surface.destroy();
    }
}
