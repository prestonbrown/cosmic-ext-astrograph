//! The Wayland side: globals, screens, windows, workspaces and the capture jobs, all updated by events.
//! Nothing here panics on what the compositor sends.

use super::mru::Recent;
use super::picture::memfd;
use super::{Error, PixelFormat, Transform, log};
use crate::geometry::Rect;
use cosmic_protocols::toplevel_info::v1::client::{
    zcosmic_toplevel_handle_v1::{self, ZcosmicToplevelHandleV1},
    zcosmic_toplevel_info_v1::{self, ZcosmicToplevelInfoV1},
};
use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_callback::{self, WlCallback},
    wl_output::{self, WlOutput},
    wl_registry::{self, WlRegistry},
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, backend::ObjectId, delegate_noop,
    event_created_child,
};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::client::{
        ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
        ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
    },
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1},
        ext_image_copy_capture_manager_v1::{self as manager, ExtImageCopyCaptureManagerV1},
        ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1},
    },
    workspace::v1::client::{
        ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
        ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
        ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
    },
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};

/// How long after it appears a window is still waited for until the compositor has described it.
pub(super) const GRACE: Duration = Duration::from_secs(2);
/// How long after it appears a window is still waited for until it has the keyboard focus, which a new window
/// usually takes a moment after it is shown.
pub(super) const FOCUS_GRACE: Duration = Duration::from_millis(300);

/// Whether a window of this age is worth waiting for: not described yet, or new and not focused yet.
pub(super) fn needs_wait(described: bool, activated: bool, age: Duration) -> bool {
    (!described && age < GRACE) || (!activated && age < FOCUS_GRACE)
}

/// A screen as the compositor describes it.
pub(super) struct Output {
    pub global: u32,
    pub wl: WlOutput,
    xdg: Option<ZxdgOutputV1>,
    pub name: Option<String>,
    /// Logical position and size, from xdg-output.
    pub logical: Option<Rect>,
    /// The size in real pixels, not turned with the screen.
    pub mode: Option<(i32, i32)>,
}

impl Output {
    pub fn ready(&self) -> bool {
        self.name.is_some() && self.logical.is_some()
    }

    pub fn scale(&self) -> Option<f64> {
        Some(super::screen_scale(self.mode?, self.logical?))
    }
}

/// An open window. The title is never stored.
pub(super) struct Toplevel {
    pub ext: ExtForeignToplevelHandleV1,
    cosmic: Option<ZcosmicToplevelHandleV1>,
    pub identifier: Option<String>,
    pub minimized: bool,
    pub activated: bool,
    /// Rectangle in each screen's logical coordinates, by the screen's global name.
    pub geometry: Vec<(u32, Rect)>,
    pub workspaces: Vec<ObjectId>,
    /// When the compositor announced the window.
    pub born: Instant,
    /// A state report arrived, so the next `done` of the info object completes the description.
    got_state: bool,
    /// State, geometry and workspaces are known: the compositor has finished its first report.
    pub described: bool,
}

struct Workspace {
    handle: ExtWorkspaceHandleV1,
    active: bool,
}

pub(super) enum Target {
    Output(WlOutput),
    Toplevel(ExtForeignToplevelHandleV1),
}

enum JobState {
    Waiting,
    Ready,
    Failed(Error),
}

/// One capture in flight. Every protocol object it creates is destroyed in `destroy`.
pub(super) struct Job {
    source: ExtImageCaptureSourceV1,
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    buffer: Option<WlBuffer>,
    fd: Option<OwnedFd>,
    width: u32,
    height: u32,
    formats: Vec<PixelFormat>,
    format: Option<PixelFormat>,
    want_alpha: bool,
    transform: Option<Transform>,
    constraints_seen: bool,
    state: JobState,
}

/// What a finished job leaves: the memory and the facts about it.
pub(super) struct Finished {
    pub fd: OwnedFd,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub transform: Transform,
}

impl Job {
    fn fail(&mut self, error: Error) {
        if matches!(self.state, JobState::Waiting) {
            self.state = JobState::Failed(error);
        }
    }

    fn destroy(&mut self) {
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
        if let Some(buffer) = self.buffer.take() {
            buffer.destroy();
        }
        self.session.destroy();
        self.source.destroy();
    }
}

#[derive(Default)]
pub(super) struct State {
    pub shm: Option<WlShm>,
    xdg_output_manager: Option<ZxdgOutputManagerV1>,
    output_source_manager: Option<ExtOutputImageCaptureSourceManagerV1>,
    toplevel_source_manager: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    copy_manager: Option<ExtImageCopyCaptureManagerV1>,
    toplevel_list: Option<ExtForeignToplevelListV1>,
    cosmic_info: Option<ZcosmicToplevelInfoV1>,
    workspace_manager: Option<ExtWorkspaceManagerV1>,
    /// Global names of the singletons above, to drop one when the compositor removes it.
    singleton_names: Vec<(u32, &'static str)>,

    pub outputs: Vec<Output>,
    pub toplevels: Vec<Toplevel>,
    workspaces: HashMap<ObjectId, Workspace>,
    mru: Recent<ObjectId>,

    jobs: HashMap<u64, Job>,
    next_job: u64,

    pub sync_done: bool,
    /// Counts new outputs, windows and workspaces, so a caller can tell whether another round trip could
    /// still bring something.
    pub generation: u64,
}

impl State {
    /// Rank of a window in the most-recently-used list, smaller is more recent.
    pub fn mru_rank(&self, toplevel: &Toplevel) -> usize {
        self.mru.rank(&toplevel.ext.id())
    }

    /// Whether a window that just appeared still lacks its description or its focus (see `needs_wait`).
    pub fn awaiting_description(&self, now: Instant) -> bool {
        self.toplevels.iter().any(|t| {
            needs_wait(
                t.described,
                t.activated,
                now.saturating_duration_since(t.born),
            )
        })
    }

    pub fn workspace_active(&self, id: &ObjectId) -> bool {
        self.workspaces.get(id).is_some_and(|w| w.active)
    }

    pub fn require_capture(&self) -> Result<(), Error> {
        self.shm.as_ref().ok_or(Error::MissingProtocol("wl_shm"))?;
        self.copy_manager
            .as_ref()
            .ok_or(Error::MissingProtocol("ext_image_copy_capture_manager_v1"))?;
        Ok(())
    }

    pub fn require_screens(&self) -> Result<(), Error> {
        self.require_capture()?;
        self.output_source_manager
            .as_ref()
            .ok_or(Error::MissingProtocol(
                "ext_output_image_capture_source_manager_v1",
            ))?;
        self.xdg_output_manager
            .as_ref()
            .ok_or(Error::MissingProtocol("zxdg_output_manager_v1"))?;
        Ok(())
    }

    pub fn require_windows(&self) -> Result<(), Error> {
        self.require_capture()?;
        self.toplevel_source_manager
            .as_ref()
            .ok_or(Error::MissingProtocol(
                "ext_foreign_toplevel_image_capture_source_manager_v1",
            ))?;
        self.toplevel_list
            .as_ref()
            .ok_or(Error::MissingProtocol("ext_foreign_toplevel_list_v1"))?;
        self.cosmic_info
            .as_ref()
            .ok_or(Error::MissingProtocol("zcosmic_toplevel_info_v1"))?;
        self.workspace_manager
            .as_ref()
            .ok_or(Error::MissingProtocol("ext_workspace_manager_v1"))?;
        Ok(())
    }

    /// Starts a capture and returns its id. The caller has checked `require_*` for the target.
    pub fn start_job(
        &mut self,
        target: &Target,
        pointer: bool,
        want_alpha: bool,
        qh: &QueueHandle<State>,
    ) -> Result<u64, Error> {
        let copy = self
            .copy_manager
            .as_ref()
            .ok_or(Error::MissingProtocol("ext_image_copy_capture_manager_v1"))?;
        let source = match target {
            Target::Output(output) => self
                .output_source_manager
                .as_ref()
                .ok_or(Error::MissingProtocol(
                    "ext_output_image_capture_source_manager_v1",
                ))?
                .create_source(output, qh, ()),
            Target::Toplevel(handle) => self
                .toplevel_source_manager
                .as_ref()
                .ok_or(Error::MissingProtocol(
                    "ext_foreign_toplevel_image_capture_source_manager_v1",
                ))?
                .create_source(handle, qh, ()),
        };
        let options = if pointer {
            manager::Options::PaintCursors
        } else {
            manager::Options::empty()
        };
        let id = self.next_job;
        self.next_job += 1;
        let session = copy.create_session(&source, options, qh, id);
        self.jobs.insert(
            id,
            Job {
                source,
                session,
                frame: None,
                buffer: None,
                fd: None,
                width: 0,
                height: 0,
                formats: Vec::new(),
                format: None,
                want_alpha,
                transform: None,
                constraints_seen: false,
                state: JobState::Waiting,
            },
        );
        Ok(id)
    }

    pub fn job_waiting(&self, id: u64) -> bool {
        self.jobs
            .get(&id)
            .is_some_and(|j| matches!(j.state, JobState::Waiting))
    }

    /// Takes the job out, destroys its protocol objects, and returns its outcome. A job still waiting is a
    /// timeout.
    pub fn finish_job(&mut self, id: u64) -> Result<Finished, Error> {
        let Some(mut job) = self.jobs.remove(&id) else {
            return Err(Error::Stopped);
        };
        job.destroy();
        match job.state {
            JobState::Waiting => Err(Error::TimedOut),
            JobState::Failed(e) => Err(e),
            JobState::Ready => match (job.fd.take(), job.format, job.transform) {
                (Some(fd), Some(format), transform) => Ok(Finished {
                    fd,
                    width: job.width,
                    height: job.height,
                    format,
                    transform: transform.unwrap_or(Transform::Normal),
                }),
                _ => Err(Error::Failed("no picture delivered".into())),
            },
        }
    }

    fn output_index(&self, global: u32) -> Option<usize> {
        self.outputs.iter().position(|o| o.global == global)
    }

    fn toplevel_index(&self, ext: &ExtForeignToplevelHandleV1) -> Option<usize> {
        self.toplevels.iter().position(|t| t.ext == *ext)
    }

    fn remove_toplevel(&mut self, index: usize) {
        let toplevel = self.toplevels.remove(index);
        self.mru.forget(&toplevel.ext.id());
        if let Some(cosmic) = toplevel.cosmic {
            cosmic.destroy();
        }
        toplevel.ext.destroy();
    }

    fn remove_output(&mut self, index: usize) {
        let output = self.outputs.remove(index);
        if let Some(xdg) = output.xdg {
            xdg.destroy();
        }
        if output.wl.version() >= 3 {
            output.wl.release();
        }
        for toplevel in &mut self.toplevels {
            toplevel.geometry.retain(|(g, _)| *g != output.global);
        }
    }
}

/// The largest version of each protocol this module understands.
const WL_OUTPUT_VERSION: u32 = 4;
const XDG_OUTPUT_VERSION: u32 = 3;
const COSMIC_INFO_VERSION: u32 = 3;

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
            } => {
                let single = |state: &mut State, kind: &'static str| {
                    state.singleton_names.push((name, kind))
                };
                match interface.as_str() {
                    "wl_output" if version >= 4 => {
                        let wl = registry.bind::<WlOutput, _, _>(
                            name,
                            version.min(WL_OUTPUT_VERSION),
                            qh,
                            name,
                        );
                        let xdg = state
                            .xdg_output_manager
                            .as_ref()
                            .map(|m| m.get_xdg_output(&wl, qh, name));
                        state.outputs.push(Output {
                            global: name,
                            wl,
                            xdg,
                            name: None,
                            logical: None,
                            mode: None,
                        });
                        state.generation += 1;
                    }
                    "zxdg_output_manager_v1" => {
                        let manager = registry.bind::<ZxdgOutputManagerV1, _, _>(
                            name,
                            version.min(XDG_OUTPUT_VERSION),
                            qh,
                            (),
                        );
                        // Outputs announced before the manager get their xdg output now.
                        for output in state.outputs.iter_mut().filter(|o| o.xdg.is_none()) {
                            output.xdg =
                                Some(manager.get_xdg_output(&output.wl, qh, output.global));
                        }
                        state.xdg_output_manager = Some(manager);
                        single(state, "zxdg_output_manager_v1");
                    }
                    "wl_shm" => {
                        state.shm = Some(registry.bind(name, 1, qh, ()));
                        single(state, "wl_shm");
                    }
                    "ext_output_image_capture_source_manager_v1" => {
                        state.output_source_manager = Some(registry.bind(name, 1, qh, ()));
                        single(state, "ext_output_image_capture_source_manager_v1");
                    }
                    "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                        state.toplevel_source_manager = Some(registry.bind(name, 1, qh, ()));
                        single(
                            state,
                            "ext_foreign_toplevel_image_capture_source_manager_v1",
                        );
                    }
                    "ext_image_copy_capture_manager_v1" => {
                        state.copy_manager = Some(registry.bind(name, 1, qh, ()));
                        single(state, "ext_image_copy_capture_manager_v1");
                    }
                    "ext_foreign_toplevel_list_v1" => {
                        state.toplevel_list = Some(registry.bind(name, 1, qh, ()));
                        single(state, "ext_foreign_toplevel_list_v1");
                    }
                    "zcosmic_toplevel_info_v1" if version >= 3 => {
                        state.cosmic_info =
                            Some(registry.bind(name, version.min(COSMIC_INFO_VERSION), qh, ()));
                        single(state, "zcosmic_toplevel_info_v1");
                    }
                    "ext_workspace_manager_v1" => {
                        state.workspace_manager = Some(registry.bind(name, 1, qh, ()));
                        single(state, "ext_workspace_manager_v1");
                    }
                    _ => {}
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(index) = state.output_index(name) {
                    state.remove_output(index);
                    state.generation += 1;
                }
                if let Some(at) = state.singleton_names.iter().position(|(n, _)| *n == name) {
                    let (_, kind) = state.singleton_names.remove(at);
                    match kind {
                        "zxdg_output_manager_v1" => state.xdg_output_manager = None,
                        "wl_shm" => state.shm = None,
                        "ext_output_image_capture_source_manager_v1" => {
                            state.output_source_manager = None
                        }
                        "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                            state.toplevel_source_manager = None
                        }
                        "ext_image_copy_capture_manager_v1" => state.copy_manager = None,
                        "ext_foreign_toplevel_list_v1" => state.toplevel_list = None,
                        "zcosmic_toplevel_info_v1" => state.cosmic_info = None,
                        "ext_workspace_manager_v1" => state.workspace_manager = None,
                        _ => {}
                    }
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
        let Some(i) = state.output_index(*global) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => state.outputs[i].name = Some(name),
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => {
                state.outputs[i].mode = Some((width, height));
            }
            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(i) = state.output_index(*global) else {
            return;
        };
        let output = &mut state.outputs[i];
        let mut logical = output.logical.unwrap_or_default();
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                logical.x = x as f64;
                logical.y = y as f64;
                output.logical = Some(logical);
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                logical.w = width as f64;
                logical.h = height as f64;
                output.logical = Some(logical);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.sync_done = true;
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, u64> for State {
    fn event(
        state: &mut Self,
        s: &ExtImageCopyCaptureSessionV1,
        event: session::Event,
        id: &u64,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let State { jobs, shm, .. } = state;
        let Some(job) = jobs.get_mut(id).filter(|j| j.session == *s) else {
            return;
        };
        match event {
            session::Event::BufferSize { width, height } => {
                job.width = width;
                job.height = height;
            }
            session::Event::ShmFormat {
                format: WEnum::Value(format),
            } => {
                if let Some(format) = PixelFormat::from_wl(format) {
                    job.formats.push(format);
                }
            }
            session::Event::Done => {
                if job.constraints_seen {
                    return;
                }
                job.constraints_seen = true;
                let want_alpha = job.want_alpha;
                job.format = job
                    .formats
                    .iter()
                    .copied()
                    .min_by_key(|f| f.rank(want_alpha));
                let Some(format) = job.format else {
                    job.fail(Error::NoFormat);
                    return;
                };
                let Some(shm) = shm.as_ref() else {
                    job.fail(Error::MissingProtocol("wl_shm"));
                    return;
                };
                let stride = job.width as u64 * 4;
                let len = stride * job.height as u64;
                if job.width == 0 || job.height == 0 || len > i32::MAX as u64 {
                    job.fail(Error::BadSize(format!("{}x{}", job.width, job.height)));
                    return;
                }
                let fd = match memfd(len as usize) {
                    Ok(fd) => fd,
                    Err(e) => {
                        job.fail(e);
                        return;
                    }
                };
                let pool = shm.create_pool(fd.as_fd(), len as i32, qh, ());
                let buffer = pool.create_buffer(
                    0,
                    job.width as i32,
                    job.height as i32,
                    stride as i32,
                    format.to_wl(),
                    qh,
                    (),
                );
                pool.destroy();
                let frame = s.create_frame(qh, *id);
                frame.attach_buffer(&buffer);
                frame.damage_buffer(0, 0, job.width as i32, job.height as i32);
                frame.capture();
                job.frame = Some(frame);
                job.buffer = Some(buffer);
                job.fd = Some(fd);
            }
            session::Event::Stopped => {
                job.fail(if job.constraints_seen {
                    Error::Stopped
                } else {
                    Error::Refused
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, u64> for State {
    fn event(
        state: &mut Self,
        f: &ExtImageCopyCaptureFrameV1,
        event: frame::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(job) = state
            .jobs
            .get_mut(id)
            .filter(|j| j.frame.as_ref() == Some(f))
        else {
            return;
        };
        match event {
            frame::Event::Transform { transform } => match transform {
                WEnum::Value(t) => match Transform::from_wl(t as u32) {
                    Ok(t) => job.transform = Some(t),
                    Err(e) => job.fail(e),
                },
                WEnum::Unknown(raw) => job.fail(Error::BadTransform(raw)),
            },
            frame::Event::Ready => {
                if matches!(job.state, JobState::Waiting) {
                    job.state = JobState::Ready;
                }
            }
            frame::Event::Failed { reason } => {
                let reason = match reason {
                    WEnum::Value(frame::FailureReason::BufferConstraints) => {
                        "buffer constraints changed".to_string()
                    }
                    WEnum::Value(frame::FailureReason::Stopped) => "session stopped".to_string(),
                    WEnum::Value(frame::FailureReason::Unknown) => "unknown".to_string(),
                    WEnum::Value(_) | WEnum::Unknown(_) => "unrecognized".to_string(),
                };
                log(&format!("capture frame failed: {reason}"));
                job.fail(Error::Failed(reason));
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            let cosmic = state
                .cosmic_info
                .as_ref()
                .map(|info| info.get_cosmic_toplevel(&toplevel, qh, toplevel.id()));
            state.toplevels.push(Toplevel {
                ext: toplevel,
                cosmic,
                identifier: None,
                minimized: false,
                activated: false,
                geometry: Vec::new(),
                workspaces: Vec::new(),
                born: Instant::now(),
                got_state: false,
                described: false,
            });
            state.generation += 1;
        }
    }

    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ())
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(i) = state.toplevel_index(handle) else {
            return;
        };
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                state.toplevels[i].identifier = Some(identifier)
            }
            ext_foreign_toplevel_handle_v1::Event::Closed => state.remove_toplevel(i),
            _ => {}
        }
    }
}

impl Dispatch<ZcosmicToplevelInfoV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZcosmicToplevelInfoV1,
        event: zcosmic_toplevel_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // `done` closes a batch of updates: every window that reported its state in it is now described.
        if let zcosmic_toplevel_info_v1::Event::Done = event {
            for toplevel in state.toplevels.iter_mut().filter(|t| t.got_state) {
                toplevel.described = true;
            }
        }
    }

    // The version 1 `toplevel` event is never sent at version 2 and above, but its child still needs a type.
    event_created_child!(State, ZcosmicToplevelInfoV1, [
        zcosmic_toplevel_info_v1::EVT_TOPLEVEL_OPCODE => (ZcosmicToplevelHandleV1, ObjectId::null())
    ]);
}

impl Dispatch<ZcosmicToplevelHandleV1, ObjectId> for State {
    fn event(
        state: &mut Self,
        _: &ZcosmicToplevelHandleV1,
        event: zcosmic_toplevel_handle_v1::Event,
        ext: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(i) = state.toplevels.iter().position(|t| t.ext.id() == *ext) else {
            return;
        };
        match event {
            zcosmic_toplevel_handle_v1::Event::State { state: list } => {
                let has = |wanted: zcosmic_toplevel_handle_v1::State| {
                    list.chunks_exact(4)
                        .any(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]) == wanted as u32)
                };
                let toplevel = &mut state.toplevels[i];
                toplevel.got_state = true;
                toplevel.minimized = has(zcosmic_toplevel_handle_v1::State::Minimized);
                let activated = has(zcosmic_toplevel_handle_v1::State::Activated);
                let became_active = activated && !toplevel.activated;
                toplevel.activated = activated;
                if became_active {
                    let id = toplevel.ext.id();
                    state.mru.activated(id);
                }
            }
            zcosmic_toplevel_handle_v1::Event::Geometry {
                output,
                x,
                y,
                width,
                height,
            } => {
                let Some(global) = state
                    .outputs
                    .iter()
                    .find(|o| o.wl == output)
                    .map(|o| o.global)
                else {
                    return;
                };
                let rect = Rect {
                    x: x as f64,
                    y: y as f64,
                    w: width as f64,
                    h: height as f64,
                };
                let geometry = &mut state.toplevels[i].geometry;
                match geometry.iter_mut().find(|(g, _)| *g == global) {
                    Some(entry) => entry.1 = rect,
                    None => geometry.push((global, rect)),
                }
            }
            zcosmic_toplevel_handle_v1::Event::OutputLeave { output } => {
                if let Some(global) = state
                    .outputs
                    .iter()
                    .find(|o| o.wl == output)
                    .map(|o| o.global)
                {
                    state.toplevels[i].geometry.retain(|(g, _)| *g != global);
                }
            }
            zcosmic_toplevel_handle_v1::Event::ExtWorkspaceEnter { workspace } => {
                let id = workspace.id();
                if !state.toplevels[i].workspaces.contains(&id) {
                    state.toplevels[i].workspaces.push(id);
                }
            }
            zcosmic_toplevel_handle_v1::Event::ExtWorkspaceLeave { workspace } => {
                let id = workspace.id();
                state.toplevels[i].workspaces.retain(|w| *w != id);
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_workspace_manager_v1::Event::Workspace { workspace } = event {
            state.workspaces.insert(
                workspace.id(),
                Workspace {
                    handle: workspace,
                    active: false,
                },
            );
            state.generation += 1;
        }
    }

    event_created_child!(State, ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ())
    ]);
}

impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for State {
    fn event(
        _: &mut Self,
        group: &ExtWorkspaceGroupHandleV1,
        event: ext_workspace_group_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_workspace_group_handle_v1::Event::Removed = event {
            group.destroy();
        }
    }
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtWorkspaceHandleV1,
        event: ext_workspace_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_workspace_handle_v1::Event::State { state: bits } => {
                let active = matches!(bits, WEnum::Value(b) if b.contains(ext_workspace_handle_v1::State::Active))
                    || matches!(bits, WEnum::Unknown(raw) if raw & 1 != 0);
                if let Some(workspace) = state.workspaces.get_mut(&handle.id()) {
                    workspace.active = active;
                }
            }
            ext_workspace_handle_v1::Event::Removed => {
                if let Some(workspace) = state.workspaces.remove(&handle.id()) {
                    workspace.handle.destroy();
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ZxdgOutputManagerV1);
delegate_noop!(State: ExtImageCaptureSourceV1);
delegate_noop!(State: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ExtImageCopyCaptureManagerV1);

impl State {
    /// Destroys everything still in flight, for when the capturer is dropped mid-capture.
    pub fn destroy_all_jobs(&mut self) {
        for (_, mut job) in self.jobs.drain() {
            job.destroy();
        }
    }
}
