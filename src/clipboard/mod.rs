//! Offers a PNG on the Wayland clipboard through `ext-data-control-v1`, or `zwlr-data-control` when that is all
//! the compositor has.
//!
//! Each copy gets its own thread and its own connection. The thread serves every paste of that picture until the
//! compositor says another client took the clipboard, then ends and frees the picture. Nothing is held while
//! nothing has been copied. Pastes are served with non-blocking writes (see [`transfer`]), so a slow or dead
//! reader never delays the service or another reader.

mod transfer;

use std::os::fd::AsRawFd;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle};

use transfer::Transfers;

pub const MIME: &str = "image/png";

/// The types text is offered as: what GTK, Qt and terminals ask for.
pub const TEXT_MIMES: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];

/// What a copy puts on the clipboard: the bytes and every type they are offered as.
#[derive(Clone)]
pub struct Content {
    bytes: Arc<Vec<u8>>,
    mimes: &'static [&'static str],
}

impl Content {
    pub fn png(png: Arc<Vec<u8>>) -> Content {
        Content {
            bytes: png,
            mimes: &[MIME],
        }
    }

    pub fn text(text: Arc<Vec<u8>>) -> Content {
        Content {
            bytes: text,
            mimes: &TEXT_MIMES,
        }
    }

    /// Whether a paste asking for `mime` is answered with these bytes.
    pub fn serves(&self, mime: &str) -> bool {
        self.mimes.contains(&mime)
    }
}

/// How long a copy may take to be accepted by the compositor.
const READY_TIME: Duration = Duration::from_secs(3);

/// Where the service puts pictures.
pub trait ClipboardSink: Send + Sync {
    /// Says a copy is coming, so what does not depend on its content can be done meanwhile. Safe to call for a copy
    /// that never comes.
    fn prepare(&self) {}
    /// Makes `png` the clipboard's content. Returns once the compositor has it, or says why not.
    fn set_png(&self, png: Arc<Vec<u8>>) -> Result<(), String>;
    /// Makes `text` (UTF-8) the clipboard's content, as plain text.
    fn set_text(&self, text: Arc<Vec<u8>>) -> Result<(), String>;
}

/// The two protocols that let a client own the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Ext,
    Wlr,
}

impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Protocol::Ext => "ext-data-control-v1",
            Protocol::Wlr => "zwlr-data-control-v1",
        }
    }

    /// `ext` or `wlr`, as `ASTROGRAPH_DATA_CONTROL` spells it.
    pub fn parse(word: &str) -> Option<Protocol> {
        match word {
            "ext" => Some(Protocol::Ext),
            "wlr" => Some(Protocol::Wlr),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Clipboard {
    /// Use only this protocol. Normally unset: `ext` when the compositor has it, else `wlr`.
    pub only: Option<Protocol>,
    /// A thread that is connected, or connecting, and waits for something to offer.
    waiting: Mutex<Option<mpsc::Sender<Copy>>>,
}

/// Something to offer and where to say whether the compositor took it.
type Copy = (Content, mpsc::Sender<Result<(), String>>);

/// How long a prepared connection waits for a copy before it is given up.
const PREPARED_TIME: Duration = Duration::from_secs(10);

impl ClipboardSink for Clipboard {
    fn prepare(&self) {
        // Without a thread the copy itself tries again and reports what is wrong.
        *self.waiting.lock().unwrap() = self.start().ok();
    }

    fn set_png(&self, png: Arc<Vec<u8>>) -> Result<(), String> {
        self.set(Content::png(png))
    }

    fn set_text(&self, text: Arc<Vec<u8>>) -> Result<(), String> {
        self.set(Content::text(text))
    }
}

impl Clipboard {
    pub fn new(only: Option<Protocol>) -> Clipboard {
        Clipboard {
            only,
            ..Clipboard::default()
        }
    }

    /// Starts a thread that connects and offers the first content it is sent.
    fn start(&self) -> Result<mpsc::Sender<Copy>, String> {
        let (tx, rx) = mpsc::channel();
        let only = self.only;
        std::thread::Builder::new()
            .name("clipboard".into())
            .stack_size(512 * 1024)
            .spawn(move || serve(only, rx))
            .map_err(|e| format!("cannot start the clipboard thread: {e}"))?;
        Ok(tx)
    }

    fn set(&self, content: Content) -> Result<(), String> {
        let prepared = self.waiting.lock().unwrap().take();
        if let Some(waiting) = prepared {
            match offer_through(&waiting, content.clone()) {
                // It waited too long or lost its compositor: a new connection is made.
                Err(e) if e != LATE => {}
                result => return result,
            }
        }
        offer_through(&self.start()?, content)
    }
}

fn offer_through(thread: &mpsc::Sender<Copy>, content: Content) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let gone = || "the clipboard thread ended".to_owned();
    thread.send((content, tx)).map_err(|_| gone())?;
    rx.recv_timeout(READY_TIME).unwrap_or_else(|e| {
        Err(match e {
            mpsc::RecvTimeoutError::Timeout => LATE.to_owned(),
            mpsc::RecvTimeoutError::Disconnected => gone(),
        })
    })
}

const LATE: &str = "the compositor did not accept the clipboard in time";

enum Manager {
    Ext(ext::Manager),
    Wlr(wlr::Manager),
}

#[derive(Default)]
struct State {
    seat: Option<wl_seat::WlSeat>,
    ext: Option<ext::Manager>,
    wlr: Option<wlr::Manager>,
    transfers: Option<Transfers>,
    cancelled: bool,
    /// What a paste is answered with.
    content: Option<Content>,
    /// Reading the clipboard instead of serving it: offers are kept and their types recorded.
    reading: bool,
    selection: Option<Selection>,
    /// (protocol id of an offer, a type it offers)
    mimes: Vec<(u32, String)>,
}

/// The clipboard's current offer, from whichever protocol is in use.
enum Selection {
    Ext(ext::Offer),
    Wlr(wlr::Offer),
}

impl Selection {
    fn id(&self) -> u32 {
        use wayland_client::Proxy;
        match self {
            Selection::Ext(o) => o.id().protocol_id(),
            Selection::Wlr(o) => o.id().protocol_id(),
        }
    }

    fn receive(&self, mime: &str, fd: std::os::fd::BorrowedFd<'_>) {
        match self {
            Selection::Ext(o) => o.receive(mime.to_owned(), fd),
            Selection::Wlr(o) => o.receive(mime.to_owned(), fd),
        }
    }
}

/// How long reading the clipboard's current picture may take.
const READ_TIME: Duration = Duration::from_secs(3);
/// The largest picture read back.
const READ_LIMIT: usize = 256 << 20;

/// Reads from `fd` until the other end closes it, within `READ_TIME`. `None` on timeout, error or too much data.
fn read_all(fd: std::os::fd::OwnedFd) -> Option<Vec<u8>> {
    let deadline = Instant::now() + READ_TIME;
    let mut file = std::fs::File::from(fd);
    let mut out = Vec::new();
    let mut buf = [0u8; 65536];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        let mut p = libc::pollfd {
            fd: file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let n = unsafe { libc::poll(&mut p, 1, left.as_millis().min(i32::MAX as u128) as i32) };
        if n <= 0 {
            return None;
        }
        match std::io::Read::read(&mut file, &mut buf) {
            Ok(0) => return Some(out),
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                if out.len() > READ_LIMIT {
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

impl Clipboard {
    /// Empties the clipboard if it holds content of type `mime` for which `is_ours` says yes (it is given the
    /// bytes). Returns whether it was emptied. Anything else the user copied is left alone.
    pub fn clear_if(&self, mime: &str, is_ours: impl Fn(&[u8]) -> bool) -> Result<bool, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("no compositor: {e}"))?;
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut state = State {
            reading: true,
            ..State::default()
        };
        let roundtrip = |queue: &mut wayland_client::EventQueue<State>, state: &mut State| {
            queue
                .roundtrip(state)
                .map_err(|e| format!("compositor connection: {e}"))
        };
        roundtrip(&mut queue, &mut state)?;
        let seat = state.seat.clone().ok_or("the compositor has no seat")?;
        let ext = state
            .ext
            .clone()
            .filter(|_| self.only != Some(Protocol::Wlr));
        let wlr = state
            .wlr
            .clone()
            .filter(|_| self.only != Some(Protocol::Ext));
        enum Device {
            Ext(ext::Device),
            Wlr(wlr::Device),
        }
        let device = match (ext, wlr) {
            (Some(m), _) => Device::Ext(ext::watch(&m, &seat, &qh)),
            (None, Some(m)) => Device::Wlr(wlr::watch(&m, &seat, &qh)),
            (None, None) => {
                return Err(
                    "the compositor offers neither ext-data-control nor wlr-data-control".into(),
                );
            }
        };
        roundtrip(&mut queue, &mut state)?;
        roundtrip(&mut queue, &mut state)?;
        let result = (|| {
            let Some(selection) = state.selection.take() else {
                return Ok(false);
            };
            if !state
                .mimes
                .iter()
                .any(|(id, m)| *id == selection.id() && m == mime)
            {
                return Ok(false);
            }
            let mut fds = [0 as libc::c_int; 2];
            if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
                return Err("cannot make a pipe".to_string());
            }
            use std::os::fd::{FromRawFd, OwnedFd};
            let (read, write) =
                unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
            selection.receive(mime, std::os::fd::AsFd::as_fd(&write));
            queue.flush().map_err(|e| e.to_string())?;
            drop(write);
            let Some(bytes) = read_all(read) else {
                return Ok(false);
            };
            if !is_ours(&bytes) {
                return Ok(false);
            }
            match &device {
                Device::Ext(d) => d.set_selection(None),
                Device::Wlr(d) => d.set_selection(None),
            }
            roundtrip(&mut queue, &mut state)?;
            Ok(true)
        })();
        match &device {
            Device::Ext(d) => d.destroy(),
            Device::Wlr(d) => d.destroy(),
        }
        let _ = queue.flush();
        result
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind(name, 1, qh, ()));
                }
                "ext_data_control_manager_v1" => state.ext = Some(registry.bind(name, 1, qh, ())),
                "zwlr_data_control_manager_v1" => state.wlr = Some(registry.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// The two protocols have the same requests and events under different names. This writes the handlers once.
macro_rules! protocol {
    ($m:ident, $client:path, $mgr:ident, $dev:ident, $src:ident, $off:ident, $Mgr:ident, $Dev:ident, $Src:ident, $Off:ident, $Var:ident) => {
        mod $m {
            use super::State;
            use std::time::Instant;
            use wayland_client::{Connection, Dispatch, QueueHandle, event_created_child};
            use $client::{$dev, $mgr, $off, $src};

            pub type Manager = $mgr::$Mgr;
            pub type Device = $dev::$Dev;
            pub type Source = $src::$Src;
            pub type Offer = $off::$Off;

            pub struct Offered {
                pub device: Device,
                pub source: Source,
            }

            /// A device that reports the clipboard's current offer, to read it.
            pub fn watch(
                manager: &Manager,
                seat: &wayland_client::protocol::wl_seat::WlSeat,
                qh: &QueueHandle<State>,
            ) -> Device {
                manager.get_data_device(seat, qh, ())
            }

            /// Creates the source for `State.transfers`' bytes and makes it the clipboard.
            pub fn offer(
                manager: &Manager,
                seat: &wayland_client::protocol::wl_seat::WlSeat,
                mimes: &[&str],
                qh: &QueueHandle<State>,
            ) -> Offered {
                let device = manager.get_data_device(seat, qh, ());
                let source = manager.create_data_source(qh, ());
                for mime in mimes {
                    source.offer((*mime).to_owned());
                }
                device.set_selection(Some(&source));
                Offered { device, source }
            }

            impl Dispatch<Manager, ()> for State {
                fn event(
                    _: &mut Self,
                    _: &Manager,
                    _: $mgr::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }

            impl Dispatch<Device, ()> for State {
                fn event(
                    state: &mut Self,
                    _: &Device,
                    event: $dev::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    match event {
                        // Offers other clients make are never read while serving; freeing them keeps the
                        // compositor's list short.
                        $dev::Event::DataOffer { id } if !state.reading => id.destroy(),
                        $dev::Event::Selection { id } if state.reading => {
                            state.selection = id.map(super::Selection::$Var);
                        }
                        _ => {}
                    }
                }

                event_created_child!(State, Device, [
                    $dev::EVT_DATA_OFFER_OPCODE => (Offer, ()),
                ]);
            }

            impl Dispatch<Offer, ()> for State {
                fn event(
                    state: &mut Self,
                    offer: &Offer,
                    event: $off::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    use wayland_client::Proxy;
                    if let $off::Event::Offer { mime_type } = event
                        && state.reading
                    {
                        state.mimes.push((offer.id().protocol_id(), mime_type));
                    }
                }
            }

            impl Dispatch<Source, ()> for State {
                fn event(
                    state: &mut Self,
                    _: &Source,
                    event: $src::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    match event {
                        $src::Event::Send { mime_type, fd }
                            if state.content.as_ref().is_some_and(|c| c.serves(&mime_type)) =>
                        {
                            if let Some(t) = state.transfers.as_mut() {
                                t.add(fd, Instant::now());
                            }
                        }
                        $src::Event::Cancelled => state.cancelled = true,
                        _ => {}
                    }
                }
            }
        }
    };
}

protocol!(
    ext,
    wayland_protocols::ext::data_control::v1::client,
    ext_data_control_manager_v1,
    ext_data_control_device_v1,
    ext_data_control_source_v1,
    ext_data_control_offer_v1,
    ExtDataControlManagerV1,
    ExtDataControlDeviceV1,
    ExtDataControlSourceV1,
    ExtDataControlOfferV1,
    Ext
);
protocol!(
    wlr,
    wayland_protocols_wlr::data_control::v1::client,
    zwlr_data_control_manager_v1,
    zwlr_data_control_device_v1,
    zwlr_data_control_source_v1,
    zwlr_data_control_offer_v1,
    ZwlrDataControlManagerV1,
    ZwlrDataControlDeviceV1,
    ZwlrDataControlSourceV1,
    ZwlrDataControlOfferV1,
    Wlr
);

/// Keeps the objects alive while the thread runs.
enum Held {
    Ext(ext::Offered),
    Wlr(wlr::Offered),
}

impl Drop for Held {
    fn drop(&mut self) {
        match self {
            Held::Ext(o) => {
                o.source.destroy();
                o.device.destroy();
            }
            Held::Wlr(o) => {
                o.source.destroy();
                o.device.destroy();
            }
        }
    }
}

type Setup = (
    Connection,
    wayland_client::EventQueue<State>,
    State,
    Held,
    Protocol,
);

/// Connects, waits for something to offer and offers it. What came of it goes to whoever sent the content.
fn setup(only: Option<Protocol>, copies: &mpsc::Receiver<Copy>) -> Option<Setup> {
    let connected = connect();
    let (content, ready) = copies.recv_timeout(PREPARED_TIME).ok()?;
    let offered = connected.and_then(|connected| offer(connected, content, only));
    let (result, setup) = match offered {
        Ok(setup) => (Ok(()), Some(setup)),
        Err(e) => (Err(e), None),
    };
    if let Some((.., used)) = &setup {
        crate::log!("clipboard offered through {}", used.name());
    }
    let _ = ready.send(result);
    setup
}

type Connected = (Connection, wayland_client::EventQueue<State>, State);

fn connect() -> Result<Connected, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no compositor: {e}"))?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut state = State::default();
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("compositor connection: {e}"))?;
    Ok((conn, queue, state))
}

fn offer(
    (conn, mut queue, mut state): Connected,
    content: Content,
    only: Option<Protocol>,
) -> Result<Setup, String> {
    let qh = queue.handle();
    state.transfers = Some(Transfers::new(content.bytes.clone()));
    state.content = Some(content.clone());
    let seat = state.seat.clone().ok_or("the compositor has no seat")?;
    let ext = state.ext.clone().filter(|_| only != Some(Protocol::Wlr));
    let wlr = state.wlr.clone().filter(|_| only != Some(Protocol::Ext));
    let manager = match (ext, wlr) {
        (Some(m), _) => Manager::Ext(m),
        (None, Some(m)) => Manager::Wlr(m),
        (None, None) => {
            return Err(
                "the compositor offers neither ext-data-control nor wlr-data-control".into(),
            );
        }
    };
    let used = match manager {
        Manager::Ext(_) => Protocol::Ext,
        Manager::Wlr(_) => Protocol::Wlr,
    };
    let held = match &manager {
        Manager::Ext(m) => Held::Ext(ext::offer(m, &seat, content.mimes, &qh)),
        Manager::Wlr(m) => Held::Wlr(wlr::offer(m, &seat, content.mimes, &qh)),
    };
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("the compositor refused the clipboard: {e}"))?;
    Ok((conn, queue, state, held, used))
}

fn transfers_empty(state: &State) -> bool {
    state.transfers.as_ref().is_none_or(Transfers::is_empty)
}

/// Whether the thread has more to do. A source another copy replaced is cancelled, but a paste that already began
/// is finished first; `Transfers` drops a reader that stalls.
fn keep_serving(cancelled: bool, no_transfers: bool) -> bool {
    !cancelled || !no_transfers
}

fn serve(only: Option<Protocol>, copies: mpsc::Receiver<Copy>) {
    let Some((conn, mut queue, mut state, _held, _)) = setup(only, &copies) else {
        return;
    };
    drop(copies);
    while keep_serving(state.cancelled, transfers_empty(&state)) {
        if queue.dispatch_pending(&mut state).is_err() || queue.flush().is_err() {
            return;
        }
        if !keep_serving(state.cancelled, transfers_empty(&state)) {
            break;
        }
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let transfers = state.transfers.as_ref().expect("set at setup");
        let mut fds = vec![libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }];
        fds.extend(transfers.waiting().into_iter().map(|fd| libc::pollfd {
            fd,
            events: libc::POLLOUT,
            revents: 0,
        }));
        let timeout = if transfers.is_empty() { -1 } else { 200 };
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if n > 0 && fds[0].revents & libc::POLLIN != 0 {
            if guard.read().is_err() {
                return;
            }
        } else {
            drop(guard);
        }
        if let Some(t) = state.transfers.as_mut() {
            t.pump(Instant::now());
        }
    }
    drop(conn);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_source_finishes_the_pastes_under_way_and_then_ends() {
        // (cancelled, no transfers left) -> keeps going
        assert!(keep_serving(false, true), "offered and idle");
        assert!(keep_serving(false, false), "offered and pasting");
        assert!(keep_serving(true, false), "replaced, a paste still running");
        assert!(!keep_serving(true, true), "replaced and done");
    }

    #[test]
    fn a_connection_that_gave_up_waiting_is_told_apart_from_a_slow_compositor() {
        // The first is tried again on a new connection; after the second the copy may still arrive.
        let (thread, copies) = mpsc::channel();
        drop(copies);
        let gone = offer_through(&thread, Content::png(Arc::new(vec![1])));
        assert_eq!(gone, Err("the clipboard thread ended".to_owned()));
        let (thread, copies) = mpsc::channel::<Copy>();
        std::thread::spawn(move || drop(copies.recv()));
        let gone = offer_through(&thread, Content::png(Arc::new(vec![1])));
        assert_eq!(gone, Err("the clipboard thread ended".to_owned()));
    }

    #[test]
    fn text_is_offered_under_the_plain_text_types_and_a_picture_only_as_png() {
        let text = Content::text(Arc::new(b"hi".to_vec()));
        for m in ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"] {
            assert!(text.serves(m), "{m}");
        }
        assert!(!text.serves("image/png"));
        let png = Content::png(Arc::new(vec![1]));
        assert!(png.serves("image/png"));
        assert!(!png.serves("text/plain"));
    }

    #[test]
    fn the_protocol_override_knows_two_words() {
        assert_eq!(Protocol::parse("ext"), Some(Protocol::Ext));
        assert_eq!(Protocol::parse("wlr"), Some(Protocol::Wlr));
        assert_eq!(Protocol::parse("x11"), None);
        assert_eq!(Protocol::parse(""), None);
    }
}
