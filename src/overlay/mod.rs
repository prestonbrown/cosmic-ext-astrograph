//! The selection overlay: the frozen screens with a region, window or whole-screen choice on top.
//!
//! One `Overlay` keeps one Wayland connection for the life of the service. [`Overlay::select`] blocks: it opens
//! a layer surface on every screen, captures them, shows each picture as its surface's own buffer, runs the
//! selection and returns the outcome with the pictures it captured, so the caller crops and saves. Another
//! thread can end it through an [`AbortHandle`]. It knows nothing about files, the clipboard or sockets.
//!
//! Drawing is done without a toolkit. The picture is the layer surface's buffer, with the compositor applying
//! its transform and a viewport. The dimmed areas, the border, the size label and the magnifier are
//! subsurfaces, and a move of the selection changes only their positions and sizes (plus a small new buffer
//! for the label and the magnifier). Every batch of pointer events ends in one commit; nothing waits for a frame
//! callback.
//!
//! Order of events: the layer surfaces open with no buffer, the screens are captured, and only then does the
//! first picture commit map them. A surface with no buffer takes no keyboard focus, and taking it closes open
//! menus, which must stay in the picture.
//! The keyboard is exclusive while selecting and given back on every way out: a choice, Esc, an abort, a
//! screen that appears or vanishes, an error. [`Overlay::select`] does not return before the compositor has
//! processed the release.
//!
//! # A toolbar above the overlay (item 1g)
//!
//! [`Update`] reaches the caller's callback after every change of what is on show: the pointer's screen, the
//! mode, the region being dragged and whether a drag is on. A toolbar is a separate layer surface in the
//! `Overlay` layer created after ours (the later one of a layer stacks above) with its own input region and
//! `KeyboardInteractivity::None`, so the keys stay here. It receives clicks as ordinary pointer events. When the
//! pointer moves onto it, our surface gets `wl_pointer.leave`: the magnifier and label hide, the region stays,
//! and the pointer coming back brings an `enter`. A button held since the drag began keeps the pointer on our
//! surface wherever it goes, so a drag can pass under the toolbar. The toolbar should hide while
//! [`Update::view`]'s `dragging` is true. Our subsurfaces have empty input regions, so only the main surface
//! of each screen takes pointer input.

pub(crate) mod bar_layout;
pub(crate) mod bar_paint;
pub(crate) mod buffers;
pub mod canvas;
mod countdown;
pub(crate) mod cursor;
mod error;
pub mod icons;
mod keys;
mod layout;
mod loupe;
mod plan;
mod selector;
pub(crate) mod state;
mod surfaces;
pub mod text;
pub(crate) mod theme;
mod toolbar;
mod windows;

pub use bar_layout::{Dest, Item};
pub use error::Error;
pub use layout::IRect;
pub use selector::{OverlaySelector, Timing, keys_answer};
pub use state::Timings;
pub use toolbar::KeysDone;
pub use toolbar::Options;

use crate::capture::{self, Capturer, WindowId, WindowInfo};
use crate::geometry::{Point, Rect};
use crate::select::{self, Event, Key, Mode, Outcome, Selection, Setup, View};
use crate::settings::{SaveTo, Timer};
use bar_paint::{Painter, Widths};
use cursor::{Fallback, Kind};
use icons::Icons;
use state::{Frame, Input, State};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use surfaces::{Colors, Pending, Screen};
use text::Text;
use theme::Theme;
use toolbar::{Effect, Toolbar};
use wayland_client::backend::WaylandError;
use wayland_client::{Connection, EventQueue};

/// How long the compositor may take to answer a round trip or to configure a surface.
const TIME_LIMIT: Duration = Duration::from_secs(1);

/// Settings of an `Overlay`.
#[derive(Clone, Debug)]
pub struct Config {
    /// Record how long opening and moving take (see [`Finished::timings`]).
    pub timings: bool,
    /// Use cursor-shape-v1 when the compositor has it; otherwise, or when false, the xcursor theme.
    pub cursor_shape: bool,
    /// Where COSMIC's settings are read from. `None` is `$XDG_CONFIG_HOME` or `~/.config`.
    pub config_home: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            timings: false,
            cursor_shape: true,
            config_home: None,
        }
    }
}

/// A region from an earlier capture, with the screen it was drawn on.
#[derive(Clone, Debug, PartialEq)]
pub struct Remembered {
    pub screen: String,
    pub rect: Rect,
    /// That screen's logical size then.
    pub size: (i32, i32),
}

impl Remembered {
    /// The index of the shown screen the region still fits, and the region. A screen that is gone, or whose
    /// size changed since, gives nothing, so a stale rectangle is never drawn.
    pub fn place(&self, screens: &[ScreenInfo]) -> Option<(usize, Rect)> {
        let i = screens
            .iter()
            .position(|s| s.name == self.screen && s.logical == self.size)?;
        Some((i, self.rect))
    }
}

/// How long the line that says the keys are set stays up.
const LINE_SHOWN: Duration = Duration::from_secs(8);

/// What to select.
#[derive(Clone, Debug)]
pub struct Request {
    /// Whether selection opens on regions or windows.
    pub mode: Mode,
    /// Whether captured pictures include the pointer.
    pub pointer: bool,
    /// The last capture's region, drawn ready to take.
    pub remembered: Option<Remembered>,
    /// The choices the options panel starts from.
    pub options: Options,
    /// Show the first-run line that offers to set up the keys.
    pub offer_keys: bool,
    /// Whether the shortcuts already open this program.
    pub keys_set: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            save_to: SaveTo::Screenshots,
            timer: Timer::None,
            show_pointer: false,
            remember: false,
            show_thumbnail: true,
            show_magnifier: false,
            copy_to_clipboard: true,
            shutter_sound: true,
        }
    }
}

impl Default for Request {
    fn default() -> Request {
        Request {
            mode: Mode::Region,
            pointer: false,
            remembered: None,
            options: Options::default(),
            offer_keys: false,
            keys_set: false,
        }
    }
}

/// Something the toolbar asks of the caller.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// An option changed; keep it.
    Options(Options),
    /// Set up the keys; the answer is what came of it.
    InstallKeys,
    /// Give the keys back.
    RemoveKeys,
    /// The user declined the offer.
    DismissOffer,
}

/// What `select_with` tells and asks the caller while the selection is open.
pub trait Host {
    /// Something on show changed.
    fn update(&mut self, _: &Update) {}
    /// The toolbar wants something done. The key actions answer with what came of them; the rest return nothing.
    fn act(&mut self, _: Action) -> Option<KeysDone> {
        None
    }
}

/// A host that only listens to updates.
struct Listener<'a>(&'a mut dyn FnMut(&Update));

impl Host for Listener<'_> {
    fn update(&mut self, u: &Update) {
        (self.0)(u);
    }
}

/// A shown screen, as the callback sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenInfo {
    pub name: String,
    /// Logical size.
    pub logical: (i32, i32),
    /// Real pixels per logical pixel.
    pub scale: f64,
}

/// What is on show, sent to the callback of [`Overlay::select`] whenever it changes.
pub struct Update<'a> {
    pub view: &'a View,
    /// The shown screens; `view.pointer_screen` and every screen index in the outcome index this.
    pub screens: &'a [ScreenInfo],
}

/// Why selection ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The selection reached an outcome (which may be a cancel by Esc).
    Chosen,
    /// [`AbortHandle::abort`] was called.
    Aborted,
    /// A screen appeared or disappeared.
    ScreensChanged,
    /// The compositor closed a layer surface.
    SurfaceClosed,
    /// The user chose "other folder": the selection ended so a folder chooser can open.
    ChooseFolder,
}

/// Where the toolbar's buttons are on a screen of `screen` logical pixels at `scale`, with the default theme, for
/// tests that click on them.
pub fn toolbar_rects(
    screen: (i32, i32),
    scale: f64,
    panel_open: bool,
    offer: bool,
) -> Vec<(Item, IRect)> {
    let text = Text::load(None).expect("a system font");
    let mut bar = Toolbar::new(Options::default(), Mode::Region, offer, false);
    if panel_open {
        bar.key(toolbar::Nav::Options);
    }
    let w = Widths::new(&text, scale);
    bar.relayout(screen, &|s| w.body(s), &|s| w.small(s));
    bar.layout().items.clone()
}

/// The result of one selection.
#[derive(Debug)]
pub struct Finished {
    /// What was chosen; `Cancel` unless `ended` is `Chosen`. Screen indexes are into `screens`.
    pub outcome: Outcome,
    /// For a window outcome, which window.
    pub window: Option<WindowId>,
    pub ended: Ended,
    /// The pictures of the screens that were shown, in the order the outcome counts them.
    pub screens: Vec<capture::Screen>,
    /// Every window offered while the selection was open. `Outcome::Window`'s id is an index into this.
    pub windows: Vec<WindowInfo>,
    /// Screens that could not be captured or shown, and why. They had no overlay.
    pub failed: Vec<(String, capture::Error)>,
    /// Empty unless [`Config::timings`] is on.
    pub timings: Timings,
    /// Magnifier or label updates skipped because the compositor held every buffer of the ring.
    pub skipped_updates: u32,
    /// The options as the user left them.
    pub options: Options,
}

/// How often the open selection looks for windows that opened, closed or moved.
const WINDOW_REFRESH: Duration = Duration::from_millis(150);

struct AbortInner {
    flag: AtomicBool,
    wake: OwnedFd,
}

/// Ends a running [`Overlay::select`] from another thread. An abort made while nothing runs applies to the next
/// selection.
#[derive(Clone)]
pub struct AbortHandle(Arc<AbortInner>);

impl AbortHandle {
    fn new() -> std::io::Result<AbortHandle> {
        let wake = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if wake < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(AbortHandle(Arc::new(AbortInner {
            flag: AtomicBool::new(false),
            wake: unsafe { OwnedFd::from_raw_fd(wake) },
        })))
    }

    pub fn abort(&self) {
        self.0.flag.store(true, Ordering::SeqCst);
        let one = 1u64.to_ne_bytes();
        unsafe { libc::write(self.0.wake.as_raw_fd(), one.as_ptr().cast(), 8) };
    }

    fn is_set(&self) -> bool {
        self.0.flag.load(Ordering::SeqCst)
    }

    fn clear(&self) {
        self.0.flag.store(false, Ordering::SeqCst);
        let mut buf = [0u8; 8];
        // The wake descriptor is non-blocking: this fails harmlessly when it holds nothing.
        unsafe { libc::read(self.0.wake.as_raw_fd(), buf.as_mut_ptr().cast(), 8) };
    }
}

pub struct Overlay {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    capturer: Capturer,
    config: Config,
    abort: AbortHandle,
    theme: Theme,
    text: Text,
    next_id: usize,
}

/// What one selection has made so far, so every way out can tear it down.
#[derive(Default)]
struct Session {
    pending: Vec<Pending>,
    screens: Vec<Screen>,
    colors: Option<Colors>,
    fallback: Option<Fallback>,
    /// The options as they stand now.
    options: Option<Options>,
    /// Whether the magnifier is shown now.
    magnifier: bool,
}

/// The toolbar and what the overlay keeps about it while a selection runs.
struct Bar {
    toolbar: Toolbar,
    icons: Icons,
    /// The pointer's position on its screen.
    pos: Point,
    /// The screen that shows the toolbar.
    screen: usize,
    /// It must be drawn again.
    dirty: bool,
    /// When the line that says the keys are set goes away.
    line_until: Option<Instant>,
}

/// Acts on what the toolbar asked for.
fn apply_effects(
    effects: Vec<Effect>,
    selection: &mut Selection,
    bar: &mut Bar,
    host: &mut dyn Host,
    options: &mut Option<Options>,
    magnifier: &mut bool,
    choose_folder: &mut bool,
) {
    for effect in effects {
        match effect {
            Effect::Mode(mode) => selection.set_mode(mode),
            Effect::TakeScreen => selection.take_screen(),
            Effect::Changed(o) => {
                // Switching the option changes this selection too; other options leave a toggle by Z alone.
                if options
                    .as_ref()
                    .is_some_and(|p| p.show_magnifier != o.show_magnifier)
                {
                    *magnifier = o.show_magnifier;
                }
                *options = Some(o.clone());
                host.act(Action::Options(o));
            }
            Effect::ChooseFolder => *choose_folder = true,
            Effect::InstallKeys => {
                let done = host.act(Action::InstallKeys).unwrap_or_else(|| KeysDone {
                    text: "Could not set up the keys".to_owned(),
                    failed: true,
                    ..KeysDone::default()
                });
                bar.toolbar.keys_done(done);
                bar.line_until = bar
                    .toolbar
                    .line_expires()
                    .then(|| Instant::now() + LINE_SHOWN);
            }
            Effect::RemoveKeys => {
                if let Some(done) = host.act(Action::RemoveKeys) {
                    bar.toolbar.keys_done(done);
                }
                bar.line_until = None;
            }
            Effect::DismissOffer => {
                host.act(Action::DismissOffer);
            }
        }
    }
}

struct Repeat {
    key: Key,
    code: u32,
    next: Instant,
}

impl Overlay {
    /// Connects to the compositor named by the environment.
    pub fn connect(config: Config) -> Result<Overlay, Error> {
        let conn = Connection::connect_to_env().map_err(|e| Error::Connect(e.to_string()))?;
        Overlay::from_connection(conn, config)
    }

    /// Uses a connection that is already made.
    pub fn from_connection(conn: Connection, config: Config) -> Result<Overlay, Error> {
        let mut queue = conn.new_event_queue();
        conn.display().get_registry(&queue.handle(), ());
        let mut state = State {
            use_cursor_shape: config.cursor_shape,
            ..State::default()
        };
        for _ in 0..2 {
            queue
                .roundtrip(&mut state)
                .map_err(|e| Error::Connection(e.to_string()))?;
        }
        for (present, name) in [
            (state.compositor.is_some(), "wl_compositor"),
            (state.subcompositor.is_some(), "wl_subcompositor"),
            (state.shm.is_some(), "wl_shm"),
            (state.viewporter.is_some(), "wp_viewporter"),
            (state.layer_shell.is_some(), "zwlr_layer_shell_v1"),
            (state.seat.is_some(), "wl_seat"),
        ] {
            if !present {
                return Err(Error::MissingProtocol(name));
            }
        }
        let capturer = Capturer::from_connection(conn.clone())?;
        let theme = Theme::load(&config_home(&config));
        let text = Text::load(theme.font_pattern().as_deref()).map_err(Error::Font)?;
        let abort = AbortHandle::new().map_err(|e| Error::Memory(format!("eventfd: {e}")))?;
        Ok(Overlay {
            conn,
            queue,
            state,
            capturer,
            config,
            abort,
            theme,
            text,
            next_id: 0,
        })
    }

    pub fn abort_handle(&self) -> AbortHandle {
        self.abort.clone()
    }

    /// Learns the windows now, so the first selection after a start already has them.
    pub fn warm(&mut self) {
        if let Err(e) = self.capturer.windows() {
            log(&format!("warm-up: {e}"));
        }
    }

    /// Handles what the compositor sent while no selection ran. Call it now and then on a long-lived overlay.
    pub fn idle(&mut self) -> Result<(), Error> {
        self.pump()?;
        self.capturer.idle()?;
        Ok(())
    }

    /// Reads what the compositor sends, for up to `timeout`, and returns early when `bell` becomes readable. What
    /// arrived is handled before this returns, so the windows and screens it describes are current.
    pub fn wait(&mut self, timeout: Duration, bell: std::os::fd::RawFd) -> Result<(), Error> {
        self.idle()?;
        let Some(guard) = self.queue.prepare_read() else {
            return Ok(());
        };
        let mut fds = [
            libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: bell,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let millis = timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) };
        if ready > 0 && fds[0].revents != 0 {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(Error::Connection(e.to_string())),
            }
        } else {
            drop(guard);
        }
        self.idle()
    }

    /// The capturer on this connection, for whole-screen and window captures that skip the selection.
    pub fn capturer(&mut self) -> &mut Capturer {
        &mut self.capturer
    }

    /// Opens the overlay and returns when the selection ends. `on_update` is called on this thread with what is
    /// on show, once at the start and after every change.
    pub fn select(
        &mut self,
        request: &Request,
        on_update: &mut dyn FnMut(&Update),
    ) -> Result<Finished, Error> {
        self.select_with(request, &mut Listener(on_update))
    }

    /// Like [`select`](Overlay::select), and answers the toolbar's requests through `host`.
    pub fn select_with(
        &mut self,
        request: &Request,
        host: &mut dyn Host,
    ) -> Result<Finished, Error> {
        let mut session = Session {
            magnifier: request.options.show_magnifier,
            ..Session::default()
        };
        let result = self.run(&mut session, request, host);
        let options = session.options.take();
        let screens = self.close(session);
        self.settle();
        self.abort.clear();
        result.map(|mut done| {
            done.screens = screens;
            done.timings = std::mem::take(&mut self.state.timings);
            done.options = options.unwrap_or_else(|| request.options.clone());
            done
        })
    }

    fn run(
        &mut self,
        session: &mut Session,
        request: &Request,
        host: &mut dyn Host,
    ) -> Result<Finished, Error> {
        let started = Instant::now();
        self.state.request_at = Some(started);
        self.state.timings = Timings::default();
        self.state.timing = None;
        self.state.inbox.clear();
        self.pump()?;
        if self.abort.is_set() {
            return Ok(ended(Ended::Aborted, Vec::new(), Vec::new()));
        }
        self.state.outputs_changed = false;

        self.theme = Theme::load(&config_home(&self.config));
        self.text = Text::load(self.theme.font_pattern().as_deref()).map_err(Error::Font)?;
        let qh = self.queue.handle();

        // Surfaces first, without the keyboard, so the compositor maps them while the screens are captured.
        for index in 0..self.state.outputs.len() {
            if self.state.outputs[index].name.is_none() {
                continue;
            }
            self.next_id += 1;
            session
                .pending
                .push(Pending::open(&mut self.state, &qh, self.next_id, index)?);
        }
        if session.pending.is_empty() {
            return Err(Error::NoScreens(Vec::new()));
        }
        session.colors = Some(Colors::new(&self.state, &qh, &self.theme)?);
        let _ = self.conn.flush();

        let results = self.capturer.screens(request.pointer)?;
        let mut failed: Vec<(String, capture::Error)> = Vec::new();
        let mut captured: Vec<(Pending, capture::Screen)> = Vec::new();
        let mut results: Vec<_> = results.into_iter().collect();
        for pending in std::mem::take(&mut session.pending) {
            match results.iter().position(|(name, _)| *name == pending.name) {
                Some(i) => match results.remove(i).1 {
                    Ok(screen) => captured.push((pending, screen)),
                    Err(e) => {
                        failed.push((pending.name.clone(), e));
                        pending.destroy(&mut self.state);
                    }
                },
                None => pending.destroy(&mut self.state),
            }
        }
        if self.abort.is_set() {
            session.pending = captured.into_iter().map(|(p, _)| p).collect();
            return Ok(ended(Ended::Aborted, Vec::new(), failed));
        }

        // Wait until each surface knows its size.
        let deadline = Instant::now() + TIME_LIMIT;
        loop {
            let waiting = captured.iter().any(|(p, _)| {
                self.state
                    .layers
                    .get(&p.id)
                    .is_some_and(|l| l.size.is_none() && !l.closed)
            });
            if !waiting || Instant::now() >= deadline {
                break;
            }
            self.turn(deadline.saturating_duration_since(Instant::now()))?;
        }
        let mut ready: Vec<(Pending, capture::Screen, (i32, i32))> = Vec::new();
        for (pending, screen) in captured {
            let size = self
                .state
                .layers
                .get(&pending.id)
                .filter(|l| !l.closed)
                .and_then(|l| l.size)
                .filter(|(w, h)| *w > 0 && *h > 0);
            match size {
                Some(size) => ready.push((pending, screen, size)),
                None => {
                    failed.push((pending.name.clone(), capture::Error::TimedOut));
                    pending.destroy(&mut self.state);
                }
            }
        }
        if ready.is_empty() {
            return Err(Error::NoScreens(failed));
        }

        // No waiting for a window that just opened: the list is refreshed while the selection is open.
        let first_windows = match self.capturer.windows_now() {
            Ok(w) => w,
            Err(e) => {
                log(&format!("windows: {e}"));
                Vec::new()
            }
        };

        for (pending, screen, size) in ready {
            session.screens.push(Screen::show(
                &mut self.state,
                &qh,
                pending,
                size,
                screen,
                &self.text,
            )?);
        }
        let screen_infos: Vec<ScreenInfo> = session
            .screens
            .iter()
            .map(|s| ScreenInfo {
                name: s.name.clone(),
                logical: s.logical,
                scale: s.scale,
            })
            .collect();

        let mut seen = windows::Seen::default();
        let shown_names: Vec<String> = session.screens.iter().map(|s| s.name.clone()).collect();
        let mut window_list = seen.list(&first_windows, &shown_names);
        log(&format!("{} windows offered", window_list.len()));
        let mut refreshed_at = Instant::now();
        let setup = Setup {
            screens: session
                .screens
                .iter()
                .map(|s| select::Screen {
                    width: f64::from(s.logical.0),
                    height: f64::from(s.logical.1),
                    scale: s.scale,
                    pixels: s.pixel_size(),
                })
                .collect(),
            windows: window_list.clone(),
            pointer: (
                0,
                Point::new(
                    f64::from(session.screens[0].logical.0) / 2.0,
                    f64::from(session.screens[0].logical.1) / 2.0,
                ),
            ),
            remembered: request
                .remembered
                .as_ref()
                .and_then(|r| r.place(&screen_infos)),
        };
        let mut selection = Selection::new(setup);
        if request.mode == Mode::Window {
            selection.handle(Event::KeyDown(Key::Space));
            selection.handle(Event::KeyUp(Key::Space));
        }

        if self.state.cursor_shape.is_none() || !self.config.cursor_shape {
            session.fallback = Fallback::load(&self.conn, &self.state, &qh);
        }

        // First frame: the picture already dimmed, one commit per screen.
        let mut view = selection.view();
        let mut inside = false;
        let mut shown_inside = false;
        self.draw(session, &view, inside, None);
        for screen in &session.screens {
            screen.commit(&qh, self.config.timings.then_some(Frame::Open));
        }
        let _ = self.conn.flush();
        host.update(&Update {
            view: &view,
            screens: &screen_infos,
        });

        // The toolbar follows the first picture instead of delaying it.
        session.options = Some(request.options.clone());
        let mut bar = Bar {
            toolbar: Toolbar::new(
                request.options.clone(),
                request.mode,
                request.offer_keys,
                self.theme.compact,
            ),
            icons: Icons::default(),
            pos: Point::default(),
            screen: view.pointer_screen,
            dirty: true,
            line_until: None,
        };
        bar.toolbar.keys_set = request.keys_set;
        let mut choose_folder = false;
        self.sync_bar(session, &mut bar);

        let mut repeat: Option<Repeat> = None;
        let mut held = select::Modifiers::default();
        let mut cursor_serial: Option<u32> = None;
        let mut cursor_kind: Option<Kind> = None;
        loop {
            let mut changed = false;
            if refreshed_at.elapsed() >= WINDOW_REFRESH {
                refreshed_at = Instant::now();
                if let Ok(now) = self.capturer.windows_now() {
                    let list = seen.list(&now, &shown_names);
                    if list != window_list {
                        selection.set_windows(list.clone());
                        window_list = list;
                        changed = true;
                    }
                }
            }
            for input in std::mem::take(&mut self.state.inbox) {
                match input {
                    Input::Enter {
                        surface,
                        x,
                        y,
                        serial,
                    } => {
                        let ids: Vec<_> = session.screens.iter().map(|s| s.surface_id()).collect();
                        let Some(screen) = index_of(&ids, &surface) else {
                            continue;
                        };
                        inside = true;
                        cursor_serial = Some(serial);
                        cursor_kind = None;
                        let pos = Point::new(x, y);
                        selection.handle(Event::Enter { screen, pos });
                        // A drag keeps the screen it began on; the toolbar stays with the selection's screen.
                        bar.screen = selection.view().pointer_screen;
                        bar.pos = pos;
                        self.relayout_bar(session, &mut bar);
                        bar.toolbar.pointer(Some(pos));
                        bar.dirty = true;
                    }
                    Input::Leave => {
                        inside = false;
                        bar.dirty |= bar.toolbar.pointer(None);
                    }
                    Input::Motion { x, y, .. } => {
                        let pos = Point::new(x, y);
                        selection.handle(Event::Motion(pos));
                        bar.pos = pos;
                        bar.dirty |= bar.toolbar.pointer(Some(pos));
                    }
                    Input::Button { pressed, .. } => {
                        let handled = if pressed {
                            bar.toolbar.press(bar.pos)
                        } else {
                            bar.toolbar.release(bar.pos)
                        };
                        bar.dirty |= handled.redraw;
                        self.relayout_bar(session, &mut bar);
                        apply_effects(
                            handled.effects,
                            &mut selection,
                            &mut bar,
                            host,
                            &mut session.options,
                            &mut session.magnifier,
                            &mut choose_folder,
                        );
                        if !handled.used {
                            selection.handle(if pressed {
                                Event::Press
                            } else {
                                Event::Release
                            });
                        }
                    }
                    Input::Key {
                        key,
                        sym,
                        code,
                        pressed,
                    } => {
                        if pressed {
                            let handled = keys::nav_from_keysym(sym)
                                .map(|n| bar.toolbar.key(n))
                                .unwrap_or_default();
                            bar.dirty |= handled.redraw;
                            self.relayout_bar(session, &mut bar);
                            apply_effects(
                                handled.effects,
                                &mut selection,
                                &mut bar,
                                host,
                                &mut session.options,
                                &mut session.magnifier,
                                &mut choose_folder,
                            );
                            if handled.used {
                                repeat = None;
                            } else if keys::is_magnifier_key(sym, held) {
                                session.magnifier = !session.magnifier;
                            } else if let Some(key) = key {
                                selection.handle(Event::KeyDown(key));
                                repeat = self.state.repeat.filter(|_| keys::repeats(key)).map(
                                    |(_, delay)| Repeat {
                                        key,
                                        code,
                                        next: Instant::now() + delay,
                                    },
                                );
                            }
                        } else {
                            if let Some(key) = key {
                                selection.handle(Event::KeyUp(key));
                            }
                            if repeat.as_ref().is_some_and(|r| r.code == code) {
                                repeat = None;
                            }
                        }
                    }
                    Input::Modifiers(m) => {
                        held = m;
                        selection.handle(Event::Modifiers(m));
                    }
                    Input::KeyboardLeave => repeat = None,
                    Input::Scroll { .. } | Input::KeyboardEnter { .. } => {}
                }
                changed = true;
                if selection.outcome().is_some() || choose_folder {
                    break;
                }
            }
            if let (Some(r), Some((rate, _))) = (&mut repeat, self.state.repeat) {
                let interval = Duration::from_secs_f64(1.0 / f64::from(rate.max(1)));
                let mut guard = 0;
                while Instant::now() >= r.next && guard < 20 {
                    selection.handle(Event::KeyDown(r.key));
                    r.next += interval;
                    guard += 1;
                    changed = true;
                }
            }

            if choose_folder {
                return Ok(ended(Ended::ChooseFolder, seen.into_all(), failed));
            }
            if let Some(outcome) = selection.outcome().cloned() {
                let motion_at = self.state.timing.take();
                self.draw(session, &selection.view(), inside, motion_at);
                let window = match &outcome {
                    Outcome::Window { id, .. } => seen.get(*id).map(|w| w.id.clone()),
                    _ => None,
                };
                let mut done = ended(Ended::Chosen, seen.into_all(), failed);
                done.outcome = outcome;
                done.window = window;
                done.skipped_updates = session.screens.iter().map(|s| s.skipped_updates).sum();
                return Ok(done);
            }
            let reason = if self.abort.is_set() {
                Some(Ended::Aborted)
            } else if self.state.outputs_changed {
                Some(Ended::ScreensChanged)
            } else if session
                .screens
                .iter()
                .any(|s| self.state.layers.get(&s.id).is_none_or(|l| l.closed))
            {
                Some(Ended::SurfaceClosed)
            } else {
                None
            };
            if let Some(reason) = reason {
                return Ok(ended(reason, seen.into_all(), failed));
            }

            // With the pointer or the keyboard on it, the line stays and is looked at again a second later.
            if bar.line_until.is_some_and(|at| Instant::now() >= at) {
                if bar.toolbar.expire_line() {
                    bar.dirty = true;
                    bar.line_until = None;
                } else {
                    bar.line_until = Some(Instant::now() + Duration::from_secs(1));
                }
            }
            let now_view = selection.view();
            bar.dirty |= bar.toolbar.set_hidden(now_view.dragging);
            bar.dirty |= bar.toolbar.set_mode(now_view.mode);
            if bar.screen != now_view.pointer_screen && !now_view.dragging {
                bar.screen = now_view.pointer_screen;
                bar.dirty = true;
            }
            let covered = bar.toolbar.covers(bar.pos);
            let inside_now = inside && !covered;
            if changed || now_view != view || bar.dirty {
                let motion_at = self.state.timing.take();
                self.draw(session, &now_view, inside_now, motion_at);
                let differs = now_view != view || inside_now != shown_inside;
                view = now_view;
                shown_inside = inside_now;
                if differs {
                    host.update(&Update {
                        view: &view,
                        screens: &screen_infos,
                    });
                }
                if bar.dirty {
                    self.sync_bar(session, &mut bar);
                }
                let kind = if covered {
                    if bar.toolbar.hover().is_some() {
                        Kind::Pointer
                    } else {
                        Kind::Arrow
                    }
                } else {
                    match view.mode {
                        Mode::Region => Kind::Crosshair,
                        Mode::Window => Kind::Pointer,
                    }
                };
                if let (Some(serial), true) = (cursor_serial, cursor_kind != Some(kind)) {
                    self.set_cursor(session, serial, kind);
                    cursor_kind = Some(kind);
                }
            }

            let timeout = repeat
                .as_ref()
                .map_or(Duration::from_millis(500), |r| {
                    r.next.saturating_duration_since(Instant::now())
                })
                .min(Duration::from_millis(500));
            self.turn(timeout)?;
        }
    }

    /// Computes the toolbar's layout for the screen it is on.
    fn relayout_bar(&self, session: &Session, bar: &mut Bar) {
        let Some(screen) = session.screens.get(bar.screen) else {
            return;
        };
        let w = Widths::new(&self.text, screen.scale);
        bar.toolbar
            .relayout(screen.logical, &|s| w.body(s), &|s| w.small(s));
    }

    /// Draws the toolbar on the screen it is on and hides it on the others, then commits what changed.
    fn sync_bar(&mut self, session: &mut Session, bar: &mut Bar) {
        bar.dirty = false;
        self.relayout_bar(session, bar);
        let qh = self.queue.handle();
        let Some(shm) = self.state.shm.clone() else {
            return;
        };
        let mut any = false;
        for (i, screen) in session.screens.iter_mut().enumerate() {
            let painter = Painter {
                theme: &self.theme,
                text: &self.text,
                scale: screen.scale,
            };
            let shown = (i == bar.screen).then_some(&bar.toolbar);
            if screen.draw_toolbar(&qh, &shm, shown, &painter, &mut bar.icons) {
                screen.commit(&qh, None);
                any = true;
            }
        }
        if any {
            let _ = self.conn.flush();
        }
    }

    /// Sends the plan of every screen. `motion_at` is when the pointer event behind this draw arrived.
    fn draw(
        &mut self,
        session: &mut Session,
        view: &View,
        inside: bool,
        motion_at: Option<Instant>,
    ) {
        let qh = self.queue.handle();
        let Some(colors) = &session.colors else {
            return;
        };
        let mut any = false;
        for (i, screen) in session.screens.iter_mut().enumerate() {
            let scale = screen.scale;
            let text = &self.text;
            let plan = plan::plan(
                view,
                i,
                screen.logical,
                scale,
                screen.pixel_size(),
                plan::Show {
                    magnifier: session.magnifier,
                    pointer_inside: inside,
                },
                |t| text.label_size(t, scale).logical,
            );
            if screen.apply(&self.state, &qh, colors, &self.text, &self.theme, &plan) {
                let frame = match (self.config.timings, motion_at) {
                    (true, Some(at)) => Some(Frame::Move(at)),
                    _ => None,
                };
                screen.commit(&qh, frame);
                any = true;
            }
        }
        if any {
            let _ = self.conn.flush();
            if let Some(at) = motion_at.filter(|_| self.config.timings) {
                self.state.timings.motion_to_commit.push(at.elapsed());
            }
        }
    }

    fn set_cursor(&mut self, session: &mut Session, serial: u32, kind: Kind) {
        if self.state.set_cursor_shape(serial, kind.shape()) {
            return;
        }
        if let (Some(fallback), Some(pointer)) = (&mut session.fallback, &self.state.pointer)
            && !fallback.apply(pointer, serial, kind)
        {
            log(&format!("cursor theme has no {}", kind.xcursor_name()));
        }
    }

    /// Destroys the session's objects and returns the captured pictures of the shown screens.
    fn close(&mut self, session: Session) -> Vec<capture::Screen> {
        let Session {
            pending,
            screens,
            colors,
            fallback,
            options: _,
            magnifier: _,
        } = session;
        for p in pending {
            p.destroy(&mut self.state);
        }
        let pictures = screens
            .into_iter()
            .map(|s| s.destroy(&mut self.state))
            .collect();
        if let Some(c) = colors {
            c.destroy();
        }
        if let Some(f) = fallback {
            f.destroy();
        }
        pictures
    }

    /// Shows a countdown on the live screen named `screen` and returns when it reaches zero (`true`) or an abort
    /// ends it (`false`). The countdown's surface is gone, and the compositor has handled that, before this
    /// returns, so a capture that follows has none of it.
    pub fn countdown(&mut self, screen: &str, scale: f64, seconds: u32) -> Result<bool, Error> {
        self.state.inbox.clear();
        self.pump()?;
        if self.abort.is_set() {
            self.abort.clear();
            return Ok(false);
        }
        let Some(index) = self
            .state
            .outputs
            .iter()
            .position(|o| o.name.as_deref() == Some(screen))
        else {
            return Err(Error::NoScreens(vec![(
                screen.to_owned(),
                capture::Error::ScreenNotReady,
            )]));
        };
        let shm = self
            .state
            .shm
            .clone()
            .ok_or(Error::MissingProtocol("wl_shm"))?;
        let qh = self.queue.handle();
        self.next_id += 1;
        let mut surface =
            countdown::Surface::open(&mut self.state, &qh, &shm, self.next_id, index, scale)?;
        let plan = countdown::Countdown::new(seconds);
        let started = Instant::now();
        let mut completed = true;
        let deadline = Instant::now() + TIME_LIMIT;
        let result = (|| -> Result<(), Error> {
            // The surface may not be drawn before the compositor has configured it.
            while self
                .state
                .layers
                .get(&surface.id)
                .is_some_and(|l| l.size.is_none() && !l.closed)
                && Instant::now() < deadline
            {
                self.turn(deadline.saturating_duration_since(Instant::now()))?;
            }
            loop {
                let elapsed = started.elapsed();
                let Some(number) = plan.shown(elapsed) else {
                    return Ok(());
                };
                if surface.show(&qh, number, &self.theme, &self.text) {
                    let _ = self.conn.flush();
                }
                if self.abort.is_set() {
                    completed = false;
                    return Ok(());
                }
                if self.state.layers.get(&surface.id).is_none_or(|l| l.closed) {
                    return Ok(());
                }
                self.turn(plan.until_change(elapsed).min(Duration::from_millis(100)))?;
            }
        })();
        surface.destroy(&mut self.state);
        self.settle();
        self.abort.clear();
        result.map(|()| completed)
    }

    /// Sends everything and waits until the compositor has handled it, so the keyboard is back with its owner
    /// when `select` returns.
    fn settle(&mut self) {
        self.state.sync_done = false;
        let qh = self.queue.handle();
        self.conn.display().sync(&qh, Frame::Sync);
        let deadline = Instant::now() + TIME_LIMIT;
        while !self.state.sync_done && Instant::now() < deadline {
            if self
                .turn(deadline.saturating_duration_since(Instant::now()))
                .is_err()
            {
                return;
            }
        }
        if !self.state.sync_done {
            log("the compositor did not answer the final round trip");
        }
        self.state.inbox.clear();
    }

    /// Handles what the compositor sent while idle.
    fn pump(&mut self) -> Result<(), Error> {
        for _ in 0..100 {
            let before = self.state.outputs.len();
            self.turn(Duration::ZERO)?;
            if self
                .queue
                .dispatch_pending(&mut self.state)
                .map_err(conn_err)?
                == 0
                && before == self.state.outputs.len()
            {
                break;
            }
        }
        Ok(())
    }

    /// One pass: send our requests, wait up to `timeout` for events or an abort, run the handlers.
    fn turn(&mut self, timeout: Duration) -> Result<(), Error> {
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(conn_err)?;
        match self.queue.flush() {
            Ok(()) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(Error::Connection(e.to_string())),
        }
        let Some(guard) = self.queue.prepare_read() else {
            return Ok(());
        };
        let mut fds = [
            libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.abort.0.wake.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let millis = timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) };
        if ready > 0 && fds[0].revents != 0 {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(Error::Connection(e.to_string())),
            }
        } else {
            drop(guard);
        }
        if fds[1].revents != 0 {
            // Wake-ups carry no data; the flag is what counts. Reading keeps poll from returning at once.
            let mut buf = [0u8; 8];
            unsafe { libc::read(self.abort.0.wake.as_raw_fd(), buf.as_mut_ptr().cast(), 8) };
        }
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(conn_err)?;
        Ok(())
    }
}

/// The index of the screen whose surface the pointer entered.
fn index_of<T: PartialEq>(surfaces: &[T], entered: &T) -> Option<usize> {
    surfaces.iter().position(|s| s == entered)
}

/// Sleeps until `fd` is readable or `timeout` passes.
fn wait_fd(fd: std::os::fd::RawFd, timeout: Duration) {
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let millis = timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
    unsafe { libc::poll(&mut poll, 1, millis) };
}

fn conn_err(e: wayland_client::DispatchError) -> Error {
    Error::Connection(e.to_string())
}

fn ended(
    reason: Ended,
    windows: Vec<WindowInfo>,
    failed: Vec<(String, capture::Error)>,
) -> Finished {
    Finished {
        outcome: Outcome::Cancel,
        window: None,
        ended: reason,
        screens: Vec::new(),
        windows,
        failed,
        timings: Timings::default(),
        skipped_updates: 0,
        options: Options::default(),
    }
}

fn config_home(config: &Config) -> PathBuf {
    config.config_home.clone().unwrap_or_else(|| {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_default()
    })
}

/// A line on stderr with a timestamp. Sizes, timings and errors only; never window titles or pixels.
pub(crate) fn log(message: &str) {
    crate::log!("overlay: {message}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_entering_a_surface_means_that_surfaces_screen() {
        assert_eq!(index_of(&[10, 20, 30], &30), Some(2));
        assert_eq!(index_of(&[10, 20, 30], &20), Some(1));
        assert_eq!(index_of(&[10, 20, 30], &99), None);
    }

    #[test]
    fn overlay_and_abort_handle_can_move_between_threads() {
        fn send<T: Send>() {}
        fn send_sync<T: Send + Sync>() {}
        send::<Overlay>();
        send_sync::<AbortHandle>();
    }

    fn screen(name: &str, w: i32, h: i32) -> ScreenInfo {
        ScreenInfo {
            name: name.into(),
            logical: (w, h),
            scale: 1.0,
        }
    }

    fn remembered() -> Remembered {
        Remembered {
            screen: "DP-2".into(),
            rect: Rect::new(10.0, 20.0, 300.0, 200.0),
            size: (1920, 1080),
        }
    }

    #[test]
    fn a_remembered_region_returns_on_the_same_screen_of_the_same_size() {
        let screens = [screen("DP-1", 1920, 1080), screen("DP-2", 1920, 1080)];
        assert_eq!(
            remembered().place(&screens),
            Some((1, Rect::new(10.0, 20.0, 300.0, 200.0)))
        );
    }

    #[test]
    fn a_remembered_region_is_dropped_when_its_screen_is_gone_or_changed_size() {
        assert_eq!(remembered().place(&[screen("DP-1", 1920, 1080)]), None);
        assert_eq!(remembered().place(&[screen("DP-2", 1280, 720)]), None);
        assert_eq!(remembered().place(&[]), None);
        let unknown = Remembered {
            size: (0, 0),
            ..remembered()
        };
        assert_eq!(unknown.place(&[screen("DP-2", 1920, 1080)]), None);
    }
}
