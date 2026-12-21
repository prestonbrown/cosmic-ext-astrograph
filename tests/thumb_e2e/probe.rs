//! A fullscreen window with a known picture that records what reaches it: keys typed while it has the keyboard, and
//! files dropped on it. It is the "other app" in the thumbnail tests.

use std::io::Read;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{DndAction, WlDataDeviceManager},
    wl_data_offer::WlDataOffer,
    wl_keyboard::{self, WlKeyboard},
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

/// The window's pixel at (x, y), as R, G, B: a gradient with a grid of dark lines, so a picture of it shows its
/// shape and a capture can be checked pixel by pixel.
pub fn pixel(x: u32, y: u32) -> [u8; 3] {
    if x % 120 < 2 || y % 120 < 2 {
        return [24, 24, 28];
    }
    [
        (40 + x / 10) as u8,
        (60 + y / 8) as u8,
        (200 - (x + y) / 20) as u8,
    ]
}

#[derive(Default)]
pub struct Seen {
    /// Linux key codes pressed while this window had the keyboard.
    pub keys: Vec<u32>,
    /// Whether it has the keyboard now.
    pub focused: bool,
    /// Whether the keyboard has ever left it after it first had it.
    pub lost_focus: bool,
    /// The `text/uri-list` bodies dropped on it.
    pub drops: Vec<String>,
    /// How many drags have entered it.
    pub entered: u32,
    pub drawn: bool,
}

/// Milliseconds the window waits after a drop before it asks for the data.
pub static DROP_DELAY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Lines of text the next window draws in black on a white band over the gradient, for the tests that read text.
pub static TEXT: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub struct Probe {
    seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Probe {
    pub fn open() -> Probe {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (seen, stop) = (seen.clone(), stop.clone());
            std::thread::spawn(move || run(seen, stop))
        };
        let probe = Probe {
            seen,
            stop,
            thread: Some(thread),
        };
        probe.wait(|s| s.drawn, "the probe window to draw");
        probe
    }

    pub fn seen<T>(&self, f: impl FnOnce(&Seen) -> T) -> T {
        f(&self.seen.lock().unwrap())
    }

    pub fn wait(&self, ok: impl Fn(&Seen) -> bool, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.seen(&ok) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct St {
    seen: Arc<Mutex<Seen>>,
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    wm: Option<XdgWmBase>,
    seat: Option<WlSeat>,
    manager: Option<WlDataDeviceManager>,
    surface: Option<WlSurface>,
    size: (i32, i32),
    drawn_size: (i32, i32),
    buffers: Vec<WlBuffer>,
    /// The offer of the drag now over the window.
    offer: Option<WlDataOffer>,
    had_focus: bool,
}

fn run(seen: Arc<Mutex<Seen>>, stop: Arc<AtomicBool>) {
    cosmic_ext_astrograph::testing::require_private_compositor();
    let connection = Connection::connect_to_env().expect("probe: no compositor");
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    connection.display().get_registry(&qh, ());
    let mut st = St {
        seen,
        compositor: None,
        shm: None,
        wm: None,
        seat: None,
        manager: None,
        surface: None,
        size: (0, 0),
        drawn_size: (0, 0),
        buffers: Vec::new(),
        offer: None,
        had_focus: false,
    };
    queue.roundtrip(&mut st).unwrap();
    queue.roundtrip(&mut st).unwrap();
    let seat = st.seat.clone().expect("probe: no seat");
    let _keyboard = seat.get_keyboard(&qh, ());
    let _device = st
        .manager
        .as_ref()
        .expect("probe: no data device manager")
        .get_data_device(&seat, &qh, ());
    let surface = st.compositor.as_ref().unwrap().create_surface(&qh, ());
    let xdg = st.wm.as_ref().unwrap().get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_app_id("astrograph.thumb.probe".into());
    toplevel.set_fullscreen(None);
    surface.commit();
    st.surface = Some(surface);
    while !stop.load(Ordering::SeqCst) {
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
    toplevel.destroy();
    xdg.destroy();
    if let Some(s) = st.surface.take() {
        s.destroy();
    }
    let _ = queue.roundtrip(&mut st);
}

impl St {
    fn draw(&mut self, qh: &QueueHandle<St>) {
        let (w, h) = if self.size.0 > 0 && self.size.1 > 0 {
            self.size
        } else {
            (400, 300)
        };
        if self.drawn_size == (w, h) {
            return;
        }
        let len = w as usize * h as usize * 4;
        let fd = unsafe {
            OwnedFd::from_raw_fd(libc::memfd_create(c"probe".as_ptr(), libc::MFD_CLOEXEC))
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
        for (i, px) in bytes.chunks_exact_mut(4).enumerate() {
            let [r, g, b] = pixel((i % w as usize) as u32, (i / w as usize) as u32);
            px.copy_from_slice(&[b, g, r, 0]);
        }
        let lines = TEXT.lock().unwrap().clone();
        if !lines.is_empty() {
            let font = cosmic_ext_astrograph::overlay::text::Text::load(None).expect("a font");
            let mut canvas =
                cosmic_ext_astrograph::overlay::canvas::Canvas::new(bytes, w as usize, h as usize);
            let band =
                |canvas: &mut cosmic_ext_astrograph::overlay::canvas::Canvas, y0: i32, y1: i32| {
                    for y in y0..y1 {
                        for x in 100..1100 {
                            canvas.plot(x, y, [255, 255, 255, 255], 1.0);
                        }
                    }
                };
            band(&mut canvas, 100, 100 + 90 * lines.len() as i32);
            for (i, line) in lines.iter().enumerate() {
                font.paint(
                    &mut canvas,
                    120.0,
                    170.0 + 90.0 * i as f32,
                    line,
                    48.0,
                    [0, 0, 0, 255],
                );
            }
        }
        unsafe { libc::munmap(map, len) };
        let pool = self
            .shm
            .as_ref()
            .unwrap()
            .create_pool(fd.as_fd(), len as i32, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, qh, ());
        pool.destroy();
        let surface = self.surface.as_ref().unwrap();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
        self.buffers.push(buffer);
        self.drawn_size = (w, h);
        self.seen.lock().unwrap().drawn = true;
    }

    /// Reads the dropped file address from the offer, then tells the source the drop is finished.
    fn take_drop(&mut self, offer: &WlDataOffer, conn: &Connection) {
        std::thread::sleep(Duration::from_millis(DROP_DELAY.load(Ordering::SeqCst)));
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        offer.receive("text/uri-list".into(), write.as_fd());
        drop(write);
        // The request must be on its way before waiting for the source's bytes.
        let _ = conn.flush();
        let mut text = String::new();
        let mut file = std::fs::File::from(read);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut chunk = [0u8; 4096];
        loop {
            let mut poll = libc::pollfd {
                fd: file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || unsafe { libc::poll(&mut poll, 1, left.as_millis() as i32) } <= 0 {
                break;
            }
            match file.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => text.push_str(&String::from_utf8_lossy(&chunk[..n])),
            }
        }
        offer.finish();
        self.seen.lock().unwrap().drops.push(text);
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
            name,
            interface,
            version,
        } = e
        {
            match interface.as_str() {
                "wl_compositor" => st.compositor = Some(r.bind(name, 4, qh, ())),
                "wl_shm" => st.shm = Some(r.bind(name, 1, qh, ())),
                "xdg_wm_base" => st.wm = Some(r.bind(name, 1, qh, ())),
                "wl_seat" if st.seat.is_none() => {
                    st.seat = Some(r.bind(name, version.min(5), qh, ()))
                }
                "wl_data_device_manager" => st.manager = Some(r.bind(name, version.min(3), qh, ())),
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

impl Dispatch<WlSeat, ()> for St {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlKeyboard, ()> for St {
    fn event(
        st: &mut Self,
        _: &WlKeyboard,
        e: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut seen = st.seen.lock().unwrap();
        match e {
            wl_keyboard::Event::Enter { .. } => {
                seen.focused = true;
                st.had_focus = true;
            }
            wl_keyboard::Event::Leave { .. } => {
                seen.focused = false;
                seen.lost_focus = true;
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => seen.keys.push(key),
            _ => {}
        }
    }
}

impl Dispatch<WlDataDevice, ()> for St {
    fn event(
        st: &mut Self,
        _: &WlDataDevice,
        e: wl_data_device::Event,
        _: &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            wl_data_device::Event::Enter {
                serial,
                id: Some(offer),
                ..
            } => {
                offer.accept(serial, Some("text/uri-list".into()));
                if offer.version() >= 3 {
                    offer.set_actions(DndAction::Copy, DndAction::Copy);
                }
                st.seen.lock().unwrap().entered += 1;
                st.offer = Some(offer);
            }
            wl_data_device::Event::Drop => {
                if let Some(offer) = st.offer.clone() {
                    st.take_drop(&offer, conn);
                }
            }
            wl_data_device::Event::Leave => st.offer = None,
            _ => {}
        }
    }

    event_created_child!(St, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataOffer, ()> for St {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        _: wayland_client::protocol::wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(St: ignore WlCompositor);
delegate_noop!(St: ignore WlShm);
delegate_noop!(St: ignore WlSurface);
delegate_noop!(St: ignore WlBuffer);
delegate_noop!(St: WlShmPool);
delegate_noop!(St: WlDataDeviceManager);
