//! The part of the scripted compositor that shows surfaces and has a pointer, for the selection overlay. It keeps
//! what each subsurface shows and gives buffers back only when told to, as a busy compositor does late.

use super::{BufferData, Server};
use std::collections::HashMap;
use std::sync::Arc;
use wayland_protocols::wp::viewporter::server::{
    wp_viewport::{self, WpViewport},
    wp_viewporter::{self, WpViewporter},
};
use wayland_protocols_wlr::layer_shell::v1::server::{
    zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};
use wayland_server::backend::ObjectId;
use wayland_server::protocol::{
    wl_buffer::WlBuffer,
    wl_callback::{self, WlCallback},
    wl_compositor::{self, WlCompositor},
    wl_pointer::{self, WlPointer},
    wl_region::{self, WlRegion},
    wl_seat::{self, WlSeat},
    wl_subcompositor::{self, WlSubcompositor},
    wl_subsurface::{self, WlSubsurface},
    wl_surface::{self, WlSurface},
};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

/// The size every layer surface is given.
pub const SIZE: (u32, u32) = (1280, 800);
const BTN_LEFT: u32 = 0x110;

#[derive(Clone, Copy, Debug)]
pub enum Pointer {
    Enter(f64, f64),
    Motion(f64, f64),
    Button(bool),
}

#[derive(Default)]
struct Shown {
    at: (i32, i32),
    sub: bool,
    attached: Option<Option<WlBuffer>>,
    current: Option<WlBuffer>,
}

/// Surfaces, the pointer and the buffers not given back yet.
#[derive(Default)]
pub struct Desktop {
    surfaces: HashMap<ObjectId, Shown>,
    layer: Option<(WlSurface, ZwlrLayerSurfaceV1, bool)>,
    pointer: Option<WlPointer>,
    hold: bool,
    owed: Vec<WlBuffer>,
    serial: u32,
}

impl Desktop {
    /// While `hold` is set, replaced buffers are kept; clearing it gives them all back.
    pub fn hold(&mut self, hold: bool) {
        self.hold = hold;
        self.give_back();
    }

    fn give_back(&mut self) {
        if !self.hold {
            for buffer in self.owed.drain(..) {
                buffer.release();
            }
        }
    }

    pub fn point(&mut self, what: Pointer) {
        self.serial += 1;
        let (Some(pointer), Some((surface, ..))) = (&self.pointer, &self.layer) else {
            panic!("no pointer or no surface to point at");
        };
        match what {
            Pointer::Enter(x, y) => pointer.enter(self.serial, surface, x, y),
            Pointer::Motion(x, y) => pointer.motion(self.serial, x, y),
            Pointer::Button(down) => pointer.button(
                self.serial,
                self.serial,
                BTN_LEFT,
                if down {
                    wl_pointer::ButtonState::Pressed
                } else {
                    wl_pointer::ButtonState::Released
                },
            ),
        }
        pointer.frame();
    }

    /// The pixels the largest subsurface shows in this rectangle (x, y, width, height), at scale 1.
    /// Nothing when it does not cover all of it. Without a rectangle, all it shows.
    pub fn pixels(&self, rect: Option<(i32, i32, i32, i32)>) -> Vec<u8> {
        let mut best: Option<(&Shown, Arc<BufferData>)> = None;
        for shown in self.surfaces.values().filter(|s| s.sub) {
            let Some(data) = shown
                .current
                .as_ref()
                .and_then(|b| b.data::<Arc<BufferData>>())
            else {
                continue;
            };
            let area = |d: &BufferData| d.stride * d.height;
            if best.as_ref().is_none_or(|(_, d)| area(data) > area(d)) {
                best = Some((shown, data.clone()));
            }
        }
        let Some((shown, data)) = best else {
            return Vec::new();
        };
        let (x, y, w, h) = rect.unwrap_or((
            shown.at.0,
            shown.at.1,
            (data.stride / 4) as i32,
            data.height as i32,
        ));
        let mut out = vec![0; (w * h * 4) as usize];
        for (i, row) in out.chunks_exact_mut(w as usize * 4).enumerate() {
            let (px, py) = (x - shown.at.0, y - shown.at.1 + i as i32);
            if px < 0 || py < 0 || ((px + w) * 4) as u64 > data.stride || py as u64 >= data.height {
                return Vec::new();
            }
            data.read(py as u64 * data.stride + px as u64 * 4, row);
        }
        out
    }

    fn commit(&mut self, surface: &WlSurface) {
        if let Some((layered, layer, configured)) = &mut self.layer
            && layered == surface
            && !std::mem::replace(configured, true)
        {
            layer.configure(1, SIZE.0, SIZE.1);
        }
        let shown = self.surfaces.entry(surface.id()).or_default();
        if let Some(new) = shown.attached.take() {
            self.owed
                .extend(std::mem::replace(&mut shown.current, new).filter(|b| b.is_alive()));
            self.give_back();
        }
    }
}

pub fn offer(dh: &DisplayHandle) {
    dh.create_global::<Server, WlCompositor, ()>(4, ());
    dh.create_global::<Server, WlSubcompositor, ()>(1, ());
    dh.create_global::<Server, WpViewporter, ()>(1, ());
    dh.create_global::<Server, ZwlrLayerShellV1, ()>(4, ());
    dh.create_global::<Server, WlSeat, ()>(5, ());
}

macro_rules! global {
    ($what:ty) => {
        impl GlobalDispatch<$what, ()> for Server {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$what>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                init.init(resource, ());
            }
        }
    };
}
global!(WlCompositor);
global!(WlSubcompositor);
global!(WpViewporter);
global!(ZwlrLayerShellV1);

/// `handle!(Interface, Data, request type, |state, resource, request, data, init| ...)`
macro_rules! handle {
    ($what:ty, $data:ty, $request:ty, |$state:ident, $resource:ident, $req:ident, $d:ident, $init:ident| $body:block) => {
        impl Dispatch<$what, $data> for Server {
            fn request(
                $state: &mut Self,
                _: &Client,
                $resource: &$what,
                $req: $request,
                $d: &$data,
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) $body
        }
    };
}

impl GlobalDispatch<WlSeat, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlSeat>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ())
            .capabilities(wl_seat::Capability::Pointer);
    }
}

handle!(
    WlSeat,
    (),
    wl_seat::Request,
    |state, _r, request, _d, init| {
        if let wl_seat::Request::GetPointer { id } = request {
            state.desktop.pointer = Some(init.init(id, ()));
        }
    }
);
handle!(WlPointer, (), wl_pointer::Request, |_s, _r, _q, _d, _i| {});
handle!(
    WlCompositor,
    (),
    wl_compositor::Request,
    |_s, _r, request, _d, init| {
        match request {
            wl_compositor::Request::CreateSurface { id } => {
                init.init(id, ());
            }
            wl_compositor::Request::CreateRegion { id } => {
                init.init(id, ());
            }
            _ => {}
        }
    }
);
handle!(WlRegion, (), wl_region::Request, |_s, _r, _q, _d, _i| {});
handle!(
    WlCallback,
    (),
    wl_callback::Request,
    |_s, _r, _q, _d, _i| {}
);
handle!(
    WlSurface,
    (),
    wl_surface::Request,
    |state, surface, request, _d, init| {
        match request {
            wl_surface::Request::Attach { buffer, .. } => {
                let shown = state.desktop.surfaces.entry(surface.id()).or_default();
                shown.attached = Some(buffer);
            }
            wl_surface::Request::Commit => state.desktop.commit(surface),
            wl_surface::Request::Frame { callback } => init.init(callback, ()).done(0),
            wl_surface::Request::Destroy => {
                state.desktop.surfaces.remove(&surface.id());
            }
            _ => {}
        }
    }
);
handle!(
    WlSubcompositor,
    (),
    wl_subcompositor::Request,
    |state, _r, request, _d, init| {
        if let wl_subcompositor::Request::GetSubsurface { id, surface, .. } = request {
            state.desktop.surfaces.entry(surface.id()).or_default().sub = true;
            init.init(id, surface.id());
        }
    }
);
handle!(
    WlSubsurface,
    ObjectId,
    wl_subsurface::Request,
    |state, _r, request, surface, _i| {
        if let wl_subsurface::Request::SetPosition { x, y } = request
            && let Some(shown) = state.desktop.surfaces.get_mut(surface)
        {
            shown.at = (x, y);
        }
    }
);
handle!(
    WpViewporter,
    (),
    wp_viewporter::Request,
    |_s, _r, request, _d, init| {
        if let wp_viewporter::Request::GetViewport { id, .. } = request {
            init.init(id, ());
        }
    }
);
handle!(
    WpViewport,
    (),
    wp_viewport::Request,
    |_s, _r, _q, _d, _i| {}
);
handle!(
    ZwlrLayerShellV1,
    (),
    zwlr_layer_shell_v1::Request,
    |state, _r, request, _d, init| {
        if let zwlr_layer_shell_v1::Request::GetLayerSurface {
            id, surface, layer, ..
        } = request
        {
            assert!(matches!(layer, WEnum::Value(_)));
            let layer = init.init(id, ());
            state.desktop.layer = Some((surface, layer, false));
        }
    }
);
handle!(
    ZwlrLayerSurfaceV1,
    (),
    zwlr_layer_surface_v1::Request,
    |_s, _r, _q, _d, _i| {}
);
