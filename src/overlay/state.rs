//! The Wayland side of the overlay: globals, input and layer-surface events, collected for the selection loop.

use super::buffers::Busy;
use super::keys::Keyboard;
use crate::select::{Key, Modifiers};
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::WlCompositor,
    wl_data_device_manager::WlDataDeviceManager,
    wl_keyboard::{self, WlKeyboard},
    wl_output::{self, WlOutput},
    wl_pointer::{self, WlPointer},
    wl_region::WlRegion,
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
    wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::ZwlrLayerShellV1,
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

/// Linux input code of the primary button.
const BTN_LEFT: u32 = 0x110;

/// A screen as the compositor announced it.
pub struct Output {
    pub global: u32,
    pub wl: WlOutput,
    pub name: Option<String>,
}

/// What the pointer and keyboard did, in the order it happened.
#[derive(Debug)]
pub enum Input {
    Enter {
        surface: wayland_client::backend::ObjectId,
        x: f64,
        y: f64,
        serial: u32,
    },
    Leave,
    Motion {
        x: f64,
        y: f64,
        /// The compositor's time stamp, in milliseconds.
        time: u32,
    },
    Button {
        pressed: bool,
        serial: u32,
        time: u32,
    },
    /// The wheel or a two-finger scroll, vertical, positive downward.
    Scroll {
        dy: f64,
    },
    Key {
        /// The key the selection knows, if this is one.
        key: Option<Key>,
        /// The keysym the keymap gives this key, for keys the toolbar uses.
        sym: u32,
        code: u32,
        pressed: bool,
    },
    Modifiers(Modifiers),
    /// The keyboard went to one of our surfaces.
    KeyboardEnter {
        surface: wayland_client::backend::ObjectId,
    },
    KeyboardLeave,
}

#[derive(Default)]
pub struct LayerState {
    pub size: Option<(i32, i32)>,
    pub closed: bool,
}

/// Why a frame callback was requested.
#[derive(Clone, Copy, Debug)]
pub enum Frame {
    /// The first picture of a screen.
    Open,
    /// A commit that followed a pointer event received at this time.
    Move(Instant),
    Sync,
}

/// Measurements made when timing is on.
#[derive(Default, Debug, Clone)]
pub struct Timings {
    /// Request to the compositor drawing the picture, per screen opened.
    pub open_to_drawn: Vec<Duration>,
    /// Pointer event received to our commit being sent.
    pub motion_to_commit: Vec<Duration>,
    /// Pointer event received to the compositor drawing it.
    pub motion_to_drawn: Vec<Duration>,
}

#[derive(Default)]
pub struct State {
    pub compositor: Option<WlCompositor>,
    pub subcompositor: Option<WlSubcompositor>,
    pub shm: Option<WlShm>,
    pub viewporter: Option<WpViewporter>,
    pub layer_shell: Option<ZwlrLayerShellV1>,
    pub cursor_shape: Option<WpCursorShapeManagerV1>,
    pub seat: Option<WlSeat>,
    pub data_manager: Option<WlDataDeviceManager>,
    pub outputs: Vec<Output>,
    pub pointer: Option<WlPointer>,
    pub keyboard: Option<WlKeyboard>,
    pub shape_device: Option<WpCursorShapeDeviceV1>,
    pub keys: Keyboard,
    /// Keys per second and the delay before the first repeat, from the compositor.
    pub repeat: Option<(i32, Duration)>,
    pub inbox: Vec<Input>,
    pub layers: HashMap<usize, LayerState>,
    /// Screens were added or removed since this was last cleared.
    pub outputs_changed: bool,
    /// Whether to use cursor-shape-v1 when the compositor offers it.
    pub use_cursor_shape: bool,
    pub sync_done: bool,
    pub timing: Option<Instant>,
    pub timings: Timings,
    /// Where the open request was made, to time the first picture.
    pub request_at: Option<Instant>,
    /// Surface of each screen, to tell which one the pointer entered.
    pub surfaces: Vec<wayland_client::backend::ObjectId>,
}

impl State {
    /// Pushes the shape for the pointer; the serial is that of the latest `enter`.
    pub fn set_cursor_shape(&self, serial: u32, shape: Shape) -> bool {
        match (&self.shape_device, self.use_cursor_shape) {
            (Some(device), true) => {
                device.set_shape(serial, shape);
                true
            }
            _ => false,
        }
    }
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_compositor" => {
                    state.compositor = Some(registry.bind(name, version.min(4), qh, ()))
                }
                "wl_subcompositor" => state.subcompositor = Some(registry.bind(name, 1, qh, ())),
                "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
                "wp_viewporter" => state.viewporter = Some(registry.bind(name, 1, qh, ())),
                "zwlr_layer_shell_v1" => {
                    state.layer_shell = Some(registry.bind(name, version.min(4), qh, ()))
                }
                "wp_cursor_shape_manager_v1" => {
                    state.cursor_shape = Some(registry.bind(name, 1, qh, ()))
                }
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind(name, version.min(7), qh, ()));
                }
                "wl_data_device_manager" => {
                    state.data_manager = Some(registry.bind(name, version.min(3), qh, ()))
                }
                "wl_output" => {
                    let wl = registry.bind(name, version.min(4), qh, name);
                    state.outputs.push(Output {
                        global: name,
                        wl,
                        name: None,
                    });
                    state.outputs_changed = true;
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(i) = state.outputs.iter().position(|o| o.global == name) {
                    let gone = state.outputs.remove(i);
                    if gone.wl.version() >= 3 {
                        gone.wl.release();
                    }
                    state.outputs_changed = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(o) = state.outputs.iter_mut().find(|o| o.global == *global)
        {
            o.name = Some(name);
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        else {
            return;
        };
        if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
            let pointer = seat.get_pointer(qh, ());
            if let Some(manager) = &state.cursor_shape {
                state.shape_device = Some(manager.get_pointer(&pointer, qh, ()));
            }
            state.pointer = Some(pointer);
        }
        if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
            state.keyboard = Some(seat.get_keyboard(qh, ()));
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                let id = surface.id();
                if state.surfaces.contains(&id) {
                    state.inbox.push(Input::Enter {
                        surface: id,
                        x: surface_x,
                        y: surface_y,
                        serial,
                    });
                }
            }
            wl_pointer::Event::Leave { .. } => state.inbox.push(Input::Leave),
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                time,
            } => {
                state.timing.get_or_insert_with(Instant::now);
                state.inbox.push(Input::Motion {
                    x: surface_x,
                    y: surface_y,
                    time,
                });
            }
            wl_pointer::Event::Button {
                button,
                serial,
                time,
                state: WEnum::Value(button_state),
                ..
            } if button == BTN_LEFT => {
                state.timing.get_or_insert_with(Instant::now);
                state.inbox.push(Input::Button {
                    pressed: button_state == wl_pointer::ButtonState::Pressed,
                    serial,
                    time,
                });
            }
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                value,
                ..
            } => state.inbox.push(Input::Scroll { dy: value }),
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => set_keymap(state, fd, size as usize),
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(key_state),
                ..
            } => {
                let pressed = key_state == wl_keyboard::KeyState::Pressed;
                state.inbox.push(Input::Key {
                    key: state.keys.key(key),
                    sym: state.keys.sym(key),
                    code: key,
                    pressed,
                });
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                let mods = state
                    .keys
                    .update_mask(mods_depressed, mods_latched, mods_locked, group);
                state.inbox.push(Input::Modifiers(mods));
            }
            wl_keyboard::Event::Enter { surface, .. } => {
                let id = surface.id();
                if state.surfaces.contains(&id) {
                    state.inbox.push(Input::KeyboardEnter { surface: id });
                }
            }
            wl_keyboard::Event::Leave { .. } => state.inbox.push(Input::KeyboardLeave),
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                state.repeat =
                    (rate > 0).then(|| (rate, Duration::from_millis(delay.max(0) as u64)));
            }
            _ => {}
        }
    }
}

fn set_keymap(state: &mut State, fd: OwnedFd, size: usize) {
    if let Err(e) = state.keys.set_keymap_fd(fd, size) {
        super::log(&format!("keymap: {e}"));
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, usize> for State {
    fn event(
        state: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        id: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                state.layers.entry(*id).or_default().size = Some((width as i32, height as i32));
            }
            zwlr_layer_surface_v1::Event::Closed => {
                state.layers.entry(*id).or_default().closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlBuffer, Busy> for State {
    fn event(
        _: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        busy: &Busy,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            busy.store(false, Ordering::Release);
        }
    }
}

impl Dispatch<WlCallback, Frame> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        frame: &Frame,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if !matches!(event, wl_callback::Event::Done { .. }) {
            return;
        }
        match frame {
            Frame::Open => {
                if let Some(at) = state.request_at {
                    state.timings.open_to_drawn.push(at.elapsed());
                }
            }
            Frame::Move(at) => state.timings.motion_to_drawn.push(at.elapsed()),
            Frame::Sync => state.sync_done = true,
        }
    }
}

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: WlDataDeviceManager);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: WlSubcompositor);
delegate_noop!(State: WlSubsurface);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
