//! A test window drawn with a known 1-pixel pattern, running on its own connection and thread.

use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_registry::{self, WlRegistry},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

/// The pixel at (x, y) of a window with this seed. A hash, so no two neighbors agree and any offset, flip or
/// rotation shows.
pub fn pattern(seed: u32, x: u32, y: u32) -> [u8; 3] {
    let mut h =
        seed.wrapping_mul(0x9E37_79B1) ^ x.wrapping_mul(0x85EB_CA6B) ^ y.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    [h as u8, (h >> 8) as u8, (h >> 16) as u8]
}

/// Expected upright RGBA (straight alpha) of a window drawn with `alpha: true`: a clear 8x8 corner, a block of
/// half-transparent red next to it, the pattern elsewhere.
pub fn alpha_pixel(seed: u32, x: u32, y: u32) -> [u8; 4] {
    match (x, y) {
        (0..8, 0..8) => [0, 0, 0, 0],
        (8..16, 0..8) => [128, 0, 0, 128],
        _ => {
            let [r, g, b] = pattern(seed, x, y);
            [r, g, b, 255]
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub seed: u32,
    pub fullscreen: bool,
    pub alpha: bool,
    /// Each color of the pattern covers a square of this many pixels.
    pub block: u32,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            seed: 1,
            fullscreen: false,
            alpha: false,
            block: 1,
        }
    }
}

/// What the window drew last.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    pub logical: (i32, i32),
    pub pixels: (u32, u32),
    pub scale120: u32,
}

pub struct TestWindow {
    fullscreen: Arc<Mutex<Option<bool>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    drawn: Arc<Mutex<Option<Drawn>>>,
    updates: Receiver<Drawn>,
}

impl TestWindow {
    pub fn open(options: Options) -> TestWindow {
        let stop = Arc::new(AtomicBool::new(false));
        let drawn = Arc::new(Mutex::new(None));
        let (tx, updates) = channel();
        let fullscreen = Arc::new(Mutex::new(None));
        let thread = {
            let (stop, drawn, fullscreen) = (stop.clone(), drawn.clone(), fullscreen.clone());
            std::thread::spawn(move || run(options, stop, drawn, tx, fullscreen))
        };
        TestWindow {
            fullscreen,
            stop,
            thread: Some(thread),
            drawn,
            updates,
        }
    }

    /// Moves the window into or out of fullscreen, which changes its size.
    pub fn set_fullscreen(&self, on: bool) {
        *self.fullscreen.lock().unwrap() = Some(on);
    }

    /// Waits for a first draw whose pixel size is `pixels` (or any, when `None`).
    pub fn wait_drawn(&self, pixels: Option<(u32, u32)>) -> Drawn {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(d) = *self.drawn.lock().unwrap()
                && pixels.is_none_or(|p| p == d.pixels)
            {
                return d;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "the test window never drew {pixels:?}; last {:?}",
                *self.drawn.lock().unwrap()
            );
            let _ = self
                .updates
                .recv_timeout(left.min(Duration::from_millis(200)));
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct St {
    options: Options,
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    wm: Option<XdgWmBase>,
    viewporter: Option<WpViewporter>,
    fractional_manager: Option<WpFractionalScaleManagerV1>,
    surface: Option<WlSurface>,
    xdg_surface: Option<XdgSurface>,
    toplevel: Option<XdgToplevel>,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    scale120: u32,
    size: (i32, i32),
    drawn: Option<Drawn>,
    buffers: Vec<WlBuffer>,
    shared: Arc<Mutex<Option<Drawn>>>,
    tx: std::sync::mpsc::Sender<Drawn>,
}

fn run(
    options: Options,
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Option<Drawn>>>,
    tx: std::sync::mpsc::Sender<Drawn>,
    fullscreen: Arc<Mutex<Option<bool>>>,
) {
    cosmic_ext_astrograph::testing::require_private_compositor();
    let connection = Connection::connect_to_env().expect("test window: no compositor");
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    connection.display().get_registry(&qh, ());
    let mut st = St {
        options,
        compositor: None,
        shm: None,
        wm: None,
        viewporter: None,
        fractional_manager: None,
        surface: None,
        xdg_surface: None,
        toplevel: None,
        viewport: None,
        fractional: None,
        scale120: 120,
        size: (0, 0),
        drawn: None,
        buffers: Vec::new(),
        shared,
        tx,
    };
    queue.roundtrip(&mut st).unwrap();
    queue.roundtrip(&mut st).unwrap();
    let surface = st.compositor.as_ref().unwrap().create_surface(&qh, ());
    let xdg = st.wm.as_ref().unwrap().get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_app_id(format!("astrograph.capture.test.{}", options.seed));
    if options.fullscreen {
        toplevel.set_fullscreen(None);
    }
    st.viewport = st
        .viewporter
        .as_ref()
        .map(|v| v.get_viewport(&surface, &qh, ()));
    st.fractional = st
        .fractional_manager
        .as_ref()
        .map(|m| m.get_fractional_scale(&surface, &qh, ()));
    surface.commit();
    st.surface = Some(surface);
    st.xdg_surface = Some(xdg);
    st.toplevel = Some(toplevel);

    while !stop.load(Ordering::SeqCst) {
        if let Some(on) = fullscreen.lock().unwrap().take()
            && let Some(toplevel) = &st.toplevel
        {
            if on {
                toplevel.set_fullscreen(None);
            } else {
                toplevel.unset_fullscreen();
            }
        }
        queue.dispatch_pending(&mut st).unwrap();
        queue.flush().unwrap();
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut poll = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut poll, 1, 50) } > 0 {
            let _ = guard.read();
        } else {
            drop(guard);
        }
        queue.dispatch_pending(&mut st).unwrap();
    }
    for b in st.buffers.drain(..) {
        b.destroy();
    }
    if let Some(t) = st.toplevel.take() {
        t.destroy();
    }
    if let Some(x) = st.xdg_surface.take() {
        x.destroy();
    }
    if let Some(s) = st.surface.take() {
        s.destroy();
    }
    let _ = queue.roundtrip(&mut st);
}

impl St {
    fn draw(&mut self, qh: &QueueHandle<St>) {
        let (lw, lh) = if self.size.0 > 0 && self.size.1 > 0 {
            self.size
        } else {
            (400, 300)
        };
        let scale = self.scale120 as f64 / 120.0;
        let (pw, ph) = (
            (lw as f64 * scale).round() as u32,
            (lh as f64 * scale).round() as u32,
        );
        let drawn = Drawn {
            logical: (lw, lh),
            pixels: (pw, ph),
            scale120: self.scale120,
        };
        if self.drawn == Some(drawn) {
            return;
        }
        let len = pw as usize * ph as usize * 4;
        let fd = unsafe {
            OwnedFd::from_raw_fd(libc::memfd_create(
                c"test-window".as_ptr(),
                libc::MFD_CLOEXEC,
            ))
        };
        assert_eq!(unsafe { libc::ftruncate(fd.as_raw_fd(), len as i64) }, 0);
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        assert_ne!(map, libc::MAP_FAILED);
        let bytes = unsafe { std::slice::from_raw_parts_mut(map as *mut u8, len) };
        for y in 0..ph {
            for x in 0..pw {
                let i = (y * pw + x) as usize * 4;
                let px = if self.options.alpha {
                    let [r, g, b, a] = alpha_pixel(self.options.seed, x, y);
                    // Premultiplied: the half-transparent block stores red 64 at alpha 128.
                    let premultiplied = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
                    [premultiplied(b), premultiplied(g), premultiplied(r), a]
                } else {
                    let block = self.options.block;
                    let [r, g, b] = pattern(self.options.seed, x / block, y / block);
                    [b, g, r, 0]
                };
                bytes[i..i + 4].copy_from_slice(&px);
            }
        }
        unsafe { libc::munmap(map, len) };
        let format = if self.options.alpha {
            wl_shm::Format::Argb8888
        } else {
            wl_shm::Format::Xrgb8888
        };
        let pool = self
            .shm
            .as_ref()
            .unwrap()
            .create_pool(fd.as_fd(), len as i32, qh, ());
        let buffer = pool.create_buffer(0, pw as i32, ph as i32, pw as i32 * 4, format, qh, ());
        pool.destroy();
        let surface = self.surface.as_ref().unwrap();
        if let Some(viewport) = &self.viewport {
            viewport.set_destination(lw, lh);
        }
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, pw as i32, ph as i32);
        surface.commit();
        self.buffers.push(buffer);
        self.drawn = Some(drawn);
        if let Ok(mut shared) = self.shared.lock() {
            *shared = Some(drawn);
        }
        let _ = self.tx.send(drawn);
    }
}

impl Dispatch<WlRegistry, ()> for St {
    fn event(
        st: &mut Self,
        r: &WlRegistry,
        e: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = e
        {
            match interface.as_str() {
                "wl_compositor" => st.compositor = Some(r.bind(name, 4, qh, ())),
                "wl_shm" => st.shm = Some(r.bind(name, 1, qh, ())),
                "xdg_wm_base" => st.wm = Some(r.bind(name, 1, qh, ())),
                "wp_viewporter" => st.viewporter = Some(r.bind(name, 1, qh, ())),
                "wp_fractional_scale_manager_v1" => {
                    st.fractional_manager = Some(r.bind(name, 1, qh, ()))
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<XdgWmBase, ()> for St {
    fn event(
        _: &mut Self,
        wm: &XdgWmBase,
        e: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            wm.pong(serial);
        }
    }
}

impl Dispatch<XdgToplevel, ()> for St {
    fn event(
        st: &mut Self,
        _: &XdgToplevel,
        e: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = e {
            st.size = (width, height);
        }
    }
}

impl Dispatch<XdgSurface, ()> for St {
    fn event(
        st: &mut Self,
        x: &XdgSurface,
        e: xdg_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = e {
            x.ack_configure(serial);
            st.draw(qh);
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for St {
    fn event(
        st: &mut Self,
        _: &WpFractionalScaleV1,
        e: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = e {
            st.scale120 = scale;
            if st.drawn.is_some() {
                st.draw(qh);
            }
        }
    }
}

delegate_noop!(St: ignore WlCompositor);
delegate_noop!(St: ignore WlShm);
delegate_noop!(St: ignore WlSurface);
delegate_noop!(St: ignore WlBuffer);
delegate_noop!(St: WlShmPool);
delegate_noop!(St: WpViewporter);
delegate_noop!(St: WpViewport);
delegate_noop!(St: WpFractionalScaleManagerV1);
