//! Captures screens and windows from cosmic-comp into memory. No UI.
//!
//! A `Capturer` keeps one Wayland connection for the life of the service. Screens that come and go and windows
//! that open and close are followed by the connection's own events, which every call reads first.
//!
//! Pictures are shared-memory files (`Picture`) in whatever orientation and format the compositor wrote, so the
//! overlay can hand them back to the compositor without copying. `to_rgb` and `to_rgba` make upright 8-bit
//! pixels for saving.
//!
//! Saving a window: `to_rgba` gives straight alpha, so save a window as an RGBA PNG when
//! `picture.format.has_alpha()`, and as RGB otherwise. The corners outside a rounded window are transparent;
//! flattening them onto a color is the caller's choice. Screens never carry alpha worth keeping: use `to_rgb`.

mod convert;
mod error;
mod mru;
mod picture;
mod sharp;
mod state;

pub use convert::{Image, to_rgb, to_rgba, upright_pixel};
pub use error::Error;
pub use picture::{Mapping, Picture, PixelFormat, Transform};

use crate::geometry::Rect;
use state::{Finished, State, Target};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};
use wayland_client::backend::WaylandError;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::{Connection, EventQueue};

/// How long a capture, or a round trip to the compositor, may take.
const TIME_LIMIT: Duration = Duration::from_secs(1);

/// A window's stable identity: the compositor's own identifier, the same for the life of the window.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(pub String);

/// One screen's picture and where it sits on the desktop.
#[derive(Debug)]
pub struct Screen {
    pub name: String,
    pub picture: Picture,
    /// Position and size in logical coordinates, as `xdg_output` reports them.
    pub logical: Rect,
    /// Picture pixels per logical pixel, to the nearest 1/120.
    pub scale: f64,
}

/// An open window that is visible on a current workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowInfo {
    pub id: WindowId,
    /// Name of the screen that shows most of it.
    pub screen: String,
    /// Position and size in that screen's logical coordinates. The shadow is not included.
    pub rect: Rect,
    /// Whether it has keyboard focus.
    pub active: bool,
}

/// Which screen had the focused window, now and when one last did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveScreens {
    pub active: Option<String>,
    pub last: Option<String>,
}

/// The focused window's own contents and where it is.
#[derive(Debug)]
pub struct ActiveWindow {
    pub info: WindowInfo,
    pub picture: Picture,
    /// Position and size of the screen it is on, in logical coordinates.
    pub screen: Rect,
    /// Picture pixels per logical pixel, from the picture's width and the window's.
    pub scale: f64,
    /// Real pixels per logical pixel on that screen.
    pub screen_scale: f64,
}

/// One screen's outcome from `screens`.
pub type ScreenResult = (String, Result<Screen, Error>);

pub struct Capturer {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    broken: Option<Error>,
    /// The screen of the window that had focus when one last did.
    last_active: Option<String>,
}

/// The longest a request waits for a window that has just opened to be described and focused by the compositor.
/// A nested compositor on a busy machine takes up to about 330 ms.
const DESCRIBE_WAIT: Duration = Duration::from_millis(400);

impl Capturer {
    /// Connects to the compositor named by the environment and reads its globals.
    pub fn connect() -> Result<Capturer, Error> {
        let connection = Connection::connect_to_env().map_err(|e| Error::Connect(e.to_string()))?;
        Capturer::from_connection(connection)
    }

    /// Connects to the compositor listening on a socket path.
    pub fn connect_to_socket(path: &std::path::Path) -> Result<Capturer, Error> {
        let stream = std::os::unix::net::UnixStream::connect(path)
            .map_err(|e| Error::Connect(e.to_string()))?;
        Capturer::from_connection(
            Connection::from_socket(stream).map_err(|e| Error::Connect(e.to_string()))?,
        )
    }

    /// Uses a connection that is already made.
    pub fn from_connection(connection: Connection) -> Result<Capturer, Error> {
        let queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        let mut capturer = Capturer {
            connection,
            queue,
            state: State::default(),
            broken: None,
            last_active: None,
        };
        capturer.settle()?;
        Ok(capturer)
    }

    /// Captures every screen at once, each with a new capture session. A screen that fails does not stop the
    /// others: each entry has its own result. An `Err` as a whole means the connection or the compositor's
    /// protocols are unusable.
    pub fn screens(&mut self, pointer: bool) -> Result<Vec<ScreenResult>, Error> {
        let begun = Instant::now();
        self.refresh()?;
        self.state.require_screens()?;
        let qh = self.queue.handle();

        struct Pending {
            name: String,
            logical: Option<Rect>,
            job: Result<u64, Error>,
        }
        let outputs: Vec<_> = self
            .state
            .outputs
            .iter()
            .map(|o| {
                (
                    o.name.clone().unwrap_or_default(),
                    o.logical,
                    o.ready(),
                    o.wl.clone(),
                )
            })
            .collect();
        let mut pending = Vec::new();
        for (name, logical, ready, wl) in outputs {
            let job = if ready {
                self.state
                    .start_job(&Target::Output(wl), pointer, false, &qh)
            } else {
                Err(Error::ScreenNotReady)
            };
            pending.push(Pending { name, logical, job });
        }

        let ids: Vec<u64> = pending
            .iter()
            .filter_map(|p| p.job.as_ref().ok().copied())
            .collect();
        let waited = self.wait_jobs(&ids);

        let mut results = Vec::new();
        for p in pending {
            let outcome = match (p.job, p.logical) {
                (Ok(id), Some(logical)) => self
                    .state
                    .finish_job(id)
                    .and_then(|f| screen(&p.name, logical, f)),
                (Ok(id), None) => self
                    .state
                    .finish_job(id)
                    .and_then(|_| Err(Error::ScreenNotReady)),
                (Err(e), _) => Err(e),
            };
            results.push((p.name, outcome));
        }
        self.flush();
        waited?;
        log(&format!(
            "screens: {} of {} captured in {} ms",
            results.iter().filter(|(_, r)| r.is_ok()).count(),
            results.len(),
            begun.elapsed().as_millis()
        ));
        Ok(results)
    }

    /// The windows visible on the current workspaces, most recently used first. Windows never seen active
    /// follow in the order they opened.
    ///
    /// A window that opened a moment ago is waited for, for at most `DESCRIBE_WAIT`.
    pub fn windows(&mut self) -> Result<Vec<WindowInfo>, Error> {
        self.refresh()?;
        self.wait_described()?;
        self.windows_now()
    }

    /// The screen showing the focused window, and the screen that showed one last. The focused window is waited
    /// for like in `windows`.
    pub fn active_screens(&mut self) -> Result<ActiveScreens, Error> {
        let windows = self.windows()?;
        Ok(ActiveScreens {
            active: windows.into_iter().find(|w| w.active).map(|w| w.screen),
            last: self.last_active.clone(),
        })
    }

    /// The window that has the focus, as it looks itself, with the size of its screen. `None` when no window has
    /// the focus.
    pub fn active_window(&mut self, pointer: bool) -> Result<Option<ActiveWindow>, Error> {
        let Some(info) = self.windows()?.into_iter().find(|w| w.active) else {
            return Ok(None);
        };
        let (screen, screen_scale) = self
            .state
            .outputs
            .iter()
            .find(|o| o.name.as_deref() == Some(info.screen.as_str()))
            .and_then(|o| Some((o.logical?, o.scale())))
            .ok_or(Error::ScreenNotReady)?;
        let picture = self.window(&info.id, pointer)?;
        let scale = scale_of(picture.upright_size().0, info.rect.w);
        Ok(Some(ActiveWindow {
            scale,
            screen_scale: screen_scale.unwrap_or(scale),
            info,
            picture,
            screen,
        }))
    }

    /// Like `windows`, without waiting for windows that are still being described.
    pub fn windows_now(&mut self) -> Result<Vec<WindowInfo>, Error> {
        self.refresh()?;
        self.state.require_windows()?;
        let mut windows: Vec<(usize, WindowInfo)> = Vec::new();
        for toplevel in &self.state.toplevels {
            let Some(identifier) = &toplevel.identifier else {
                continue;
            };
            let on_workspace: Vec<bool> = toplevel
                .workspaces
                .iter()
                .map(|w| self.state.workspace_active(w))
                .collect();
            if !is_visible(toplevel.minimized, &on_workspace) {
                continue;
            }
            let Some((output, rect)) = best_screen(toplevel.geometry.as_slice(), &self.state)
            else {
                continue;
            };
            let Some(name) = output.name.clone() else {
                continue;
            };
            windows.push((
                self.state.mru_rank(toplevel),
                WindowInfo {
                    id: WindowId(identifier.clone()),
                    screen: name,
                    rect,
                    active: toplevel.activated,
                },
            ));
        }
        // Stable: windows with the same rank keep the order they opened in.
        windows.sort_by_key(|(rank, _)| *rank);
        let windows: Vec<WindowInfo> = windows.into_iter().map(|(_, w)| w).collect();
        if let Some(active) = windows.iter().find(|w| w.active) {
            self.last_active = Some(active.screen.clone());
        }
        Ok(windows)
    }

    fn wait_described(&mut self) -> Result<(), Error> {
        if self.state.require_windows().is_err() {
            return Ok(());
        }
        if !self.state.awaiting_description(Instant::now()) {
            return Ok(());
        }
        let begun = Instant::now();
        let done = self.wait_until(begun + DESCRIBE_WAIT, |s| {
            !s.awaiting_description(Instant::now())
        })?;
        log(&format!(
            "windows: waited {} ms for a new window, {}",
            begun.elapsed().as_millis(),
            if done { "complete" } else { "gave up" }
        ));
        Ok(())
    }

    /// One window's own contents, even when other windows cover it, at the real pixels of the screen that shows
    /// most of it. What is covered or off the screen is enlarged from the compositor's own picture of the window,
    /// which has one pixel per logical pixel (see `sharp`). A window with rounded corners keeps its alpha (see
    /// the module comment).
    pub fn window(&mut self, id: &WindowId, pointer: bool) -> Result<Picture, Error> {
        let begun = Instant::now();
        self.refresh()?;
        self.state.require_windows()?;
        let mut shots = self.window_shots(id, pointer)?;
        // A window that is just changing its size is not where the last report says; the next one is due.
        if shots.on.is_some() && !shots.in_place() {
            self.refresh()?;
            shots = self.window_shots(id, pointer)?;
        }
        let captured = begun.elapsed();
        let (outcome, share) = match shots.on {
            None => (Ok(shots.own_shown.unwrap_or(shots.own)), None),
            Some(_) => match shots.sharpen() {
                Ok((picture, share)) => (Ok(picture), Some(share)),
                Err(e) => (Err(e), None),
            },
        };
        log(&format!(
            "window: {} in {} ms{}",
            if outcome.is_ok() {
                "captured"
            } else {
                "failed"
            },
            captured.as_millis(),
            share.map_or(String::new(), |s| format!(
                ", {:.0}% at real pixels in {} ms more",
                s * 100.0,
                (begun.elapsed() - captured).as_millis()
            ))
        ));
        outcome
    }

    /// Captures a window and, when they are scaled, the screens it is on. All together, so the pictures show the
    /// same moment.
    fn window_shots(&mut self, id: &WindowId, pointer: bool) -> Result<WindowShots, Error> {
        let toplevel = self
            .state
            .toplevels
            .iter()
            .find(|t| t.identifier.as_deref() == Some(id.0.as_str()))
            .ok_or(Error::NoSuchWindow)?;
        let handle = toplevel.ext.clone();
        let on = place(&toplevel.geometry, &self.state);

        // With the pointer wanted, the pictures without it are the ones compared, because it is drawn at another
        // size in a window's own picture.
        let modes: &[bool] = match (pointer, on.is_some()) {
            (true, true) => &[false, true],
            (true, false) => &[true],
            (false, _) => &[false],
        };
        let targets: Vec<Target> = std::iter::once(Target::Toplevel(handle))
            .chain(
                on.iter()
                    .flat_map(|on| &on.screens)
                    .map(|(wl, _)| Target::Output(wl.clone())),
            )
            .collect();
        let qh = self.queue.handle();
        let mut jobs = Vec::new();
        for pointer in modes {
            for target in &targets {
                let window = matches!(target, Target::Toplevel(_));
                jobs.push(self.state.start_job(target, *pointer, window, &qh));
            }
        }
        let ids: Vec<u64> = jobs
            .iter()
            .filter_map(|j| j.as_ref().ok().copied())
            .collect();
        let waited = self.wait_jobs(&ids);
        let mut plain: Vec<Result<Picture, Error>> = jobs
            .into_iter()
            .map(|job| self.state.finish_job(job?).and_then(to_picture))
            .collect();
        self.flush();
        waited?;
        let mut shown = plain.split_off(targets.len());
        Ok(WindowShots {
            on,
            own: plain.remove(0)?,
            own_shown: (!shown.is_empty()).then(|| shown.remove(0)).transpose()?,
            screens: plain,
            screens_shown: shown,
        })
    }

    /// Handles what the compositor sent while nothing was asked, so a long-lived `Capturer` does not pile it up.
    pub fn idle(&mut self) -> Result<(), Error> {
        self.refresh()?;
        // Keeps the last active screen current for a request that finds no focused window.
        if self.state.require_windows().is_ok() {
            self.windows_now()?;
        }
        Ok(())
    }

    /// Handles what the compositor sent while idle. Round trips are only for objects that appeared meanwhile,
    /// which need a moment to describe themselves.
    fn refresh(&mut self) -> Result<(), Error> {
        if let Some(e) = &self.broken {
            return Err(e.clone());
        }
        let before = self.state.generation;
        // A bounded loop: a compositor that never stops sending still gets its captures served.
        for _ in 0..100 {
            if self.turn(Duration::ZERO)? == 0 {
                break;
            }
        }
        if self.state.generation != before {
            self.settle()
        } else {
            Ok(())
        }
    }

    /// Round trips until one brings no new outputs, windows or workspaces.
    fn settle(&mut self) -> Result<(), Error> {
        if let Some(e) = &self.broken {
            return Err(e.clone());
        }
        for _ in 0..6 {
            let before = self.state.generation;
            self.round_trip()?;
            if self.state.generation == before {
                return Ok(());
            }
        }
        Ok(())
    }

    fn round_trip(&mut self) -> Result<(), Error> {
        self.state.sync_done = false;
        let qh = self.queue.handle();
        self.connection.display().sync(&qh, ());
        let deadline = Instant::now() + TIME_LIMIT;
        if self.wait_until(deadline, |s| s.sync_done)? {
            Ok(())
        } else {
            Err(self.break_with(Error::TimedOut))
        }
    }

    /// Waits until the jobs are all done or the time limit passes. Jobs still waiting then count as timed out
    /// when finished.
    fn wait_jobs(&mut self, ids: &[u64]) -> Result<(), Error> {
        let deadline = Instant::now() + TIME_LIMIT;
        self.wait_until(deadline, |s| ids.iter().all(|id| !s.job_waiting(*id)))
            .map(|_| ())
    }

    /// Dispatches events until `done` is true (returns true) or the deadline passes (false).
    fn wait_until(
        &mut self,
        deadline: Instant,
        done: impl Fn(&State) -> bool,
    ) -> Result<bool, Error> {
        loop {
            if done(&self.state) {
                return Ok(true);
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(false);
            }
            self.turn(deadline - now)?;
        }
    }

    /// One pass: send our requests, read what is waiting (for up to `timeout`), and run the handlers. Returns
    /// how many events were handled.
    fn turn(&mut self, timeout: Duration) -> Result<usize, Error> {
        let mut handled = self.dispatch()?;
        match self.queue.flush() {
            Ok(()) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(self.break_with(Error::Connection(e.to_string()))),
        }
        // `None`: events are already queued and the next dispatch handles them.
        let Some(guard) = self.queue.prepare_read() else {
            return Ok(handled);
        };
        let mut poll = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let millis = timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        let ready = unsafe { libc::poll(&mut poll, 1, millis) };
        if ready > 0 {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(self.break_with(Error::Connection(e.to_string()))),
            }
        } else {
            drop(guard);
        }
        handled += self.dispatch()?;
        Ok(handled)
    }

    fn dispatch(&mut self) -> Result<usize, Error> {
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|e| self.break_with(Error::Connection(e.to_string())))
    }

    fn flush(&mut self) {
        let _ = self.queue.flush();
    }

    fn break_with(&mut self, error: Error) -> Error {
        log(&format!("connection unusable: {error}"));
        self.broken = Some(error.clone());
        error
    }
}

impl Drop for Capturer {
    fn drop(&mut self) {
        self.state.destroy_all_jobs();
        let _ = self.queue.flush();
    }
}

fn to_picture(f: Finished) -> Result<Picture, Error> {
    Picture::from_fd(f.fd, f.width, f.height, f.width * 4, f.format, f.transform)
}

fn screen(name: &str, logical: Rect, f: Finished) -> Result<Screen, Error> {
    let picture = to_picture(f)?;
    let (pixels_wide, _) = picture.upright_size();
    let scale = scale_of(pixels_wide, logical.w);
    Ok(Screen {
        name: name.to_string(),
        picture,
        logical,
        scale,
    })
}

/// Pixels per logical pixel to the nearest 1/120, the step fractional scales come in. A logical width is
/// rounded to whole pixels, so the plain ratio is off by a little (3440 / 2293 for 1.5).
fn scale_of(pixels: u32, logical_width: f64) -> f64 {
    if logical_width <= 0.0 {
        return 1.0;
    }
    (pixels as f64 / logical_width * 120.0).round() / 120.0
}

/// Real pixels per logical pixel of a screen with the pixel size `mode`. The long side of the one is the long side of
/// the other, however the screen is turned.
fn screen_scale(mode: (i32, i32), logical: Rect) -> f64 {
    scale_of(mode.0.max(mode.1).max(0) as u32, logical.w.max(logical.h))
}

/// Whether a window is on screen: not minimized, and on at least one workspace that is showing.
/// `workspaces_active` holds one entry per workspace the window is on.
fn is_visible(minimized: bool, workspaces_active: &[bool]) -> bool {
    !minimized && workspaces_active.iter().any(|active| *active)
}

/// The screen showing the largest part of a window, with the window's rectangle on it.
fn best_screen<'a>(
    geometry: &[(u32, Rect)],
    state: &'a State,
) -> Option<(&'a state::Output, Rect)> {
    let candidates = geometry.iter().filter_map(|(global, rect)| {
        let output = state.outputs.iter().find(|o| o.global == *global)?;
        let logical = output.logical?;
        Some(((output, *rect), overlap(rect, logical.w, logical.h)))
    });
    largest(candidates)
}

/// Where a window is on screens that are not at scale 1. `S` names a screen.
#[derive(Debug, PartialEq)]
struct OnScaled<S> {
    /// Its rectangle on the screen that shows most of it, and that screen's scale.
    rect: Rect,
    scale: f64,
    /// Every screen of that scale it is on, with its rectangle there. A window can reach over two.
    screens: Vec<(S, Rect)>,
}

/// The pictures a window's real pixels are put together from.
struct WindowShots {
    on: Option<OnScaled<WlOutput>>,
    /// The window's own picture; without the pointer when there is one with it.
    own: Picture,
    own_shown: Option<Picture>,
    /// The screens in the order of `OnScaled::screens`, likewise.
    screens: Vec<Result<Picture, Error>>,
    screens_shown: Vec<Result<Picture, Error>>,
}

impl WindowShots {
    /// Whether the window's own picture has the size the compositor reported for the window.
    fn in_place(&self) -> bool {
        let (w, h) = self.own.upright_size();
        self.on
            .as_ref()
            .is_some_and(|on| (f64::from(w), f64::from(h)) == (on.rect.w, on.rect.h))
    }

    /// The window at the real pixels of its screen, and the share of it a screen showed. A screen that could not
    /// be captured counts as not showing it.
    fn sharpen(&self) -> Result<(Picture, f64), Error> {
        let (rect, scale) = self
            .on
            .as_ref()
            .map_or((Rect::default(), 1.0), |on| (on.rect, on.scale));
        let (w, h) = self.own.upright_size();
        let placed = sharp::Placed::new(
            &Rect::new(rect.x, rect.y, f64::from(w), f64::from(h)),
            scale,
        );
        let mut views = Vec::new();
        for (i, (_, rect)) in self.on.iter().flat_map(|on| &on.screens).enumerate() {
            let plain = self.screens.get(i).and_then(|p| p.as_ref().ok());
            let shown = match self.screens_shown.get(i) {
                Some(shown) => shown.as_ref().ok(),
                None => plain,
            };
            if let (true, Some(plain), Some(shown)) = (self.in_place(), plain, shown) {
                let at = sharp::Placed::new(rect, scale);
                views.push(sharp::View {
                    plain,
                    shown,
                    at: (at.x, at.y),
                });
            }
        }
        sharp::sharpen(
            &self.own,
            self.own_shown.as_ref().unwrap_or(&self.own),
            (placed.w, placed.h),
            &views,
        )
    }
}

fn place(geometry: &[(u32, Rect)], state: &State) -> Option<OnScaled<WlOutput>> {
    on_scaled(geometry.iter().filter_map(|(global, rect)| {
        let output = state.outputs.iter().find(|o| o.global == *global)?;
        let shows = overlap(rect, output.logical?.w, output.logical?.h);
        Some((output.wl.clone(), *rect, shows, output.scale()?))
    }))
}

/// From every screen a window is on: the screen, the window's rectangle there, how much of the window it shows and
/// its scale. `None` when the window's own picture already has the real pixels of the screen that shows most of it.
fn on_scaled<S: Clone>(
    screens: impl Iterator<Item = (S, Rect, f64, f64)> + Clone,
) -> Option<OnScaled<S>> {
    let (rect, scale) = largest(
        screens
            .clone()
            .map(|(_, rect, shows, s)| ((rect, s), shows)),
    )?;
    (scale != 1.0).then(|| OnScaled {
        rect,
        scale,
        screens: screens
            .filter(|(.., s)| *s == scale)
            .map(|(screen, rect, ..)| (screen, rect))
            .collect(),
    })
}

/// The item with the greatest weight; the first of equals.
fn largest<T>(candidates: impl Iterator<Item = (T, f64)>) -> Option<T> {
    let mut best: Option<(T, f64)> = None;
    for (item, weight) in candidates {
        if best.as_ref().is_none_or(|(_, w)| weight > *w) {
            best = Some((item, weight));
        }
    }
    best.map(|(item, _)| item)
}

/// Area of `rect` inside a screen of `w` by `h` at the origin.
fn overlap(rect: &Rect, w: f64, h: f64) -> f64 {
    let x = (rect.x + rect.w).min(w) - rect.x.max(0.0);
    let y = (rect.y + rect.h).min(h) - rect.y.max(0.0);
    x.max(0.0) * y.max(0.0)
}

/// A line on stderr with a timestamp. Sizes, timings and errors only; never window titles or pixels.
pub(crate) fn log(message: &str) {
    crate::log!("capture: {message}");
}

#[cfg(test)]
mod tests;
