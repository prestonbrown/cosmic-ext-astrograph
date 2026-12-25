//! A scripted compositor with just the screen-capture protocols, on a socket pair. It answers each capture the
//! way its output's `Behavior` says, so tests can see what the capturer does with refusals, failures and silence.

#[path = "desktop.rs"]
pub mod desktop;

use desktop::{Desktop, Pointer};
use std::fs::File;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use wayland_protocols::ext::image_capture_source::v1::server::{
    ext_image_capture_source_v1::{self, ExtImageCaptureSourceV1},
    ext_output_image_capture_source_manager_v1::{self, ExtOutputImageCaptureSourceManagerV1},
};
use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1, FailureReason},
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use wayland_protocols::xdg::xdg_output::zv1::server::{
    zxdg_output_manager_v1::{self, ZxdgOutputManagerV1},
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_server::backend::{ClientData, ClientId, DisconnectReason, GlobalId};
use wayland_server::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_output::{self, WlOutput},
    wl_shm::{self, WlShm},
    wl_shm_pool::{self, WlShmPool},
};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
};

/// What an output does when asked for a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Behavior {
    /// Fills the buffer with `fill` and reports `transform` (a `wl_output.transform` value).
    Picture { fill: u8, transform: u32 },
    /// Stops the session before describing a buffer.
    Refuse,
    /// Accepts, then stops the session when the frame is requested.
    StopWithFrame,
    /// Accepts, then fails the frame.
    FailFrame,
    /// Accepts and never answers.
    Silent,
}

#[derive(Clone, Debug)]
pub struct OutputSpec {
    pub name: String,
    /// Picture size in pixels.
    pub pixels: (u32, u32),
    /// Logical x, y, width, height.
    pub logical: (i32, i32, i32, i32),
    pub behavior: Behavior,
    /// Never sends the logical position and size, as an output still being set up.
    pub withhold_logical: bool,
}

pub enum Command {
    Add(OutputSpec),
    Remove(String),
    SetLogical(String, (i32, i32, i32, i32)),
    SetBehavior(String, Behavior),
    /// Move or click the pointer on the layer surface.
    Pointer(Pointer),
    /// Keep replaced buffers instead of giving them back; `false` gives them back.
    HoldBuffers(bool),
    /// Send back what the largest subsurface shows in a rectangle (x, y, width, height), or all of it.
    Pixels(Option<(i32, i32, i32, i32)>, Sender<Vec<u8>>),
    /// Drop the connection.
    Die,
}

/// Which protocols the fake offers.
#[derive(Clone, Copy)]
pub struct Offer {
    pub capture: bool,
    /// Surfaces, layer shell and a pointer.
    pub desktop: bool,
}

/// How many of each capture object the server holds right now. A capturer that cleans up leaves all at 0.
#[derive(Default)]
pub struct Live {
    pub sources: AtomicIsize,
    pub sessions: AtomicIsize,
    pub frames: AtomicIsize,
    pub buffers: AtomicIsize,
    /// Sessions ever asked to paint the pointer into the picture.
    pub pointer_sessions: AtomicIsize,
}

impl Live {
    pub fn total(&self) -> isize {
        [&self.sources, &self.sessions, &self.frames, &self.buffers]
            .iter()
            .map(|c| c.load(Ordering::SeqCst))
            .sum()
    }
}

pub struct Fake {
    pub live: Arc<Live>,
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Fake {
    /// Starts the server and returns it with the client end of its socket.
    pub fn start(outputs: Vec<OutputSpec>, offer: Offer) -> (Fake, UnixStream) {
        let (client_end, server_end) = UnixStream::pair().unwrap();
        let (commands, receiver) = channel();
        let live = Arc::new(Live::default());
        let thread = {
            let live = live.clone();
            std::thread::spawn(move || serve(server_end, outputs, offer, receiver, live))
        };
        (
            Fake {
                live,
                commands,
                thread: Some(thread),
            },
            client_end,
        )
    }

    pub fn send(&self, command: Command) {
        self.commands.send(command).unwrap();
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Die);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Data;
impl ClientData for Data {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

struct PoolData {
    file: File,
}

pub struct BufferData {
    pool: Arc<PoolData>,
    offset: u64,
    stride: u64,
    height: u64,
}

impl BufferData {
    fn read(&self, at: u64, into: &mut [u8]) {
        self.pool
            .file
            .read_exact_at(into, self.offset + at)
            .expect("read the buffer");
    }
}

struct FrameData {
    name: String,
    buffer: Mutex<Option<Arc<BufferData>>>,
}

struct OutputState {
    spec: OutputSpec,
    global: GlobalId,
    resources: Vec<WlOutput>,
    xdg: Vec<ZxdgOutputV1>,
}

struct Server {
    outputs: Vec<OutputState>,
    live: Arc<Live>,
    desktop: Desktop,
}

impl Server {
    fn behavior(&self, name: &str) -> Option<Behavior> {
        self.outputs
            .iter()
            .find(|o| o.spec.name == name)
            .map(|o| o.spec.behavior)
    }

    fn spec(&self, name: &str) -> Option<OutputSpec> {
        self.outputs
            .iter()
            .find(|o| o.spec.name == name)
            .map(|o| o.spec.clone())
    }
}

fn serve(
    stream: UnixStream,
    specs: Vec<OutputSpec>,
    offer: Offer,
    commands: Receiver<Command>,
    live: Arc<Live>,
) {
    let mut display = Display::<Server>::new().unwrap();
    let mut dh = display.handle();
    let mut server = Server {
        outputs: Vec::new(),
        live,
        desktop: Desktop::default(),
    };
    if offer.desktop {
        desktop::offer(&dh);
    }
    dh.create_global::<Server, WlShm, ()>(1, ());
    dh.create_global::<Server, ZxdgOutputManagerV1, ()>(3, ());
    if offer.capture {
        dh.create_global::<Server, ExtOutputImageCaptureSourceManagerV1, ()>(1, ());
        dh.create_global::<Server, ExtImageCopyCaptureManagerV1, ()>(1, ());
    }
    for spec in specs {
        add_output(&dh, &mut server, spec);
    }
    dh.insert_client(stream, Arc::new(Data)).unwrap();
    loop {
        while let Ok(command) = commands.try_recv() {
            match command {
                Command::Add(spec) => add_output(&dh, &mut server, spec),
                Command::Remove(name) => {
                    if let Some(i) = server.outputs.iter().position(|o| o.spec.name == name) {
                        let output = server.outputs.remove(i);
                        dh.remove_global::<Server>(output.global);
                    }
                }
                Command::SetLogical(name, (x, y, w, h)) => {
                    if let Some(o) = server.outputs.iter_mut().find(|o| o.spec.name == name) {
                        o.spec.logical = (x, y, w, h);
                        for xdg in &o.xdg {
                            xdg.logical_position(x, y);
                            xdg.logical_size(w, h);
                            xdg.done();
                        }
                    }
                }
                Command::SetBehavior(name, behavior) => {
                    if let Some(o) = server.outputs.iter_mut().find(|o| o.spec.name == name) {
                        o.spec.behavior = behavior;
                    }
                }
                Command::Pointer(what) => server.desktop.point(what),
                Command::HoldBuffers(hold) => server.desktop.hold(hold),
                Command::Pixels(rect, reply) => {
                    let _ = reply.send(server.desktop.pixels(rect));
                }
                Command::Die => return,
            }
        }
        display.flush_clients().unwrap();
        let mut poll = libc::pollfd {
            fd: display.backend().poll_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe { libc::poll(&mut poll, 1, 10) };
        display.dispatch_clients(&mut server).unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn add_output(dh: &DisplayHandle, server: &mut Server, spec: OutputSpec) {
    let global = dh.create_global::<Server, WlOutput, String>(4, spec.name.clone());
    server.outputs.push(OutputState {
        spec,
        global,
        resources: Vec::new(),
        xdg: Vec::new(),
    });
}

impl GlobalDispatch<WlOutput, String> for Server {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlOutput>,
        name: &String,
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(resource, name.clone());
        output.name(name.clone());
        output.done();
        if let Some(o) = state.outputs.iter_mut().find(|o| o.spec.name == *name) {
            o.resources.push(output);
        }
    }
}

impl Dispatch<WlOutput, String> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlOutput,
        _: wl_output::Request,
        _: &String,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl GlobalDispatch<ZxdgOutputManagerV1, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZxdgOutputManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<ZxdgOutputManagerV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZxdgOutputManagerV1,
        request: zxdg_output_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zxdg_output_manager_v1::Request::GetXdgOutput { id, output } = request {
            let name = output.data::<String>().cloned().unwrap_or_default();
            let xdg = init.init(id, name.clone());
            if let Some(o) = state.outputs.iter_mut().find(|o| o.spec.name == name) {
                if !o.spec.withhold_logical {
                    let (x, y, w, h) = o.spec.logical;
                    xdg.logical_position(x, y);
                    xdg.logical_size(w, h);
                    xdg.done();
                }
                o.xdg.push(xdg);
            }
        }
    }
}

impl Dispatch<ZxdgOutputV1, String> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZxdgOutputV1,
        _: zxdg_output_v1::Request,
        _: &String,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl GlobalDispatch<WlShm, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlShm>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<WlShm, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlShm,
        request: wl_shm::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_shm::Request::CreatePool { id, fd, .. } = request {
            let fd: OwnedFd = fd;
            init.init(
                id,
                Arc::new(PoolData {
                    file: File::from(fd),
                }),
            );
        }
    }
}

impl Dispatch<WlShmPool, Arc<PoolData>> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WlShmPool,
        request: wl_shm_pool::Request,
        pool: &Arc<PoolData>,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_shm_pool::Request::CreateBuffer {
            id,
            offset,
            height,
            stride,
            ..
        } = request
        {
            state.live.buffers.fetch_add(1, Ordering::SeqCst);
            init.init(
                id,
                Arc::new(BufferData {
                    pool: pool.clone(),
                    offset: offset as u64,
                    stride: stride as u64,
                    height: height as u64,
                }),
            );
        }
    }
}

impl Dispatch<WlBuffer, Arc<BufferData>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlBuffer,
        _: wl_buffer::Request,
        _: &Arc<BufferData>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &WlBuffer, _: &Arc<BufferData>) {
        state.live.buffers.fetch_sub(1, Ordering::SeqCst);
    }
}

impl GlobalDispatch<ExtOutputImageCaptureSourceManagerV1, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtOutputImageCaptureSourceManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtOutputImageCaptureSourceManagerV1,
        request: ext_output_image_capture_source_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let ext_output_image_capture_source_manager_v1::Request::CreateSource {
            source,
            output,
        } = request
        {
            state.live.sources.fetch_add(1, Ordering::SeqCst);
            init.init(source, output.data::<String>().cloned().unwrap_or_default());
        }
    }
}

impl Dispatch<ExtImageCaptureSourceV1, String> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtImageCaptureSourceV1,
        _: ext_image_capture_source_v1::Request,
        _: &String,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &ExtImageCaptureSourceV1, _: &String) {
        state.live.sources.fetch_sub(1, Ordering::SeqCst);
    }
}

impl GlobalDispatch<ExtImageCopyCaptureManagerV1, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtImageCopyCaptureManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtImageCopyCaptureManagerV1,
        request: ext_image_copy_capture_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let ext_image_copy_capture_manager_v1::Request::CreateSession {
            session,
            source,
            options,
        } = request
        {
            let name = source.data::<String>().cloned().unwrap_or_default();
            let spec = state.spec(&name);
            state.live.sessions.fetch_add(1, Ordering::SeqCst);
            if matches!(options, wayland_server::WEnum::Value(o) if o.contains(ext_image_copy_capture_manager_v1::Options::PaintCursors))
            {
                state.live.pointer_sessions.fetch_add(1, Ordering::SeqCst);
            }
            let session = init.init(session, name);
            match spec {
                Some(spec) if spec.behavior == Behavior::Refuse => session.stopped(),
                Some(spec) => {
                    session.buffer_size(spec.pixels.0, spec.pixels.1);
                    session.shm_format(wl_shm::Format::Xrgb8888);
                    session.done();
                }
                None => session.stopped(),
            }
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, String> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        session: &ExtImageCopyCaptureSessionV1,
        request: ext_image_copy_capture_session_v1::Request,
        name: &String,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let ext_image_copy_capture_session_v1::Request::CreateFrame { frame } = request {
            state.live.frames.fetch_add(1, Ordering::SeqCst);
            let frame = init.init(
                frame,
                FrameData {
                    name: name.clone(),
                    buffer: Mutex::new(None),
                },
            );
            if state.behavior(name) == Some(Behavior::StopWithFrame) {
                session.stopped();
            }
            let _ = frame;
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &ExtImageCopyCaptureSessionV1, _: &String) {
        state.live.sessions.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, FrameData> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        frame: &ExtImageCopyCaptureFrameV1,
        request: ext_image_copy_capture_frame_v1::Request,
        data: &FrameData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            ext_image_copy_capture_frame_v1::Request::AttachBuffer { buffer: attached } => {
                *data.buffer.lock().unwrap() = attached.data::<Arc<BufferData>>().cloned();
            }
            ext_image_copy_capture_frame_v1::Request::Capture => match state.behavior(&data.name) {
                Some(Behavior::Picture { fill, transform }) => {
                    if let Some(b) = data.buffer.lock().unwrap().clone() {
                        let row = vec![fill; b.stride as usize];
                        for y in 0..b.height {
                            let _ = b.pool.file.write_at(&row, b.offset + y * b.stride);
                        }
                    }
                    let transform = wl_output::Transform::try_from(transform)
                        .unwrap_or(wl_output::Transform::Normal);
                    frame.transform(transform);
                    frame.ready();
                }
                Some(Behavior::FailFrame) => frame.failed(FailureReason::Unknown),
                _ => {}
            },
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &ExtImageCopyCaptureFrameV1, _: &FrameData) {
        state.live.frames.fetch_sub(1, Ordering::SeqCst);
    }
}
