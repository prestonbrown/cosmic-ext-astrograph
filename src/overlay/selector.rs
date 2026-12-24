//! The service's [`Selector`] on top of the overlay: one long-lived overlay on its own thread, started with the
//! service so the window list is already known when the first key press arrives.
//!
//! The thread owns the only compositor connection. It reads what the compositor sends the moment it arrives, so
//! the windows and their screens are current when a request comes in, and it answers whole-screen captures too.
//! It makes a new connection when the old one is gone, and tells the service when the compositor stays away.

use super::{
    Action, Config, Ended, Error, Finished, Host, KeysDone, Options, Overlay, Remembered, Request,
};
use crate::capture::{self, ActiveScreens, ActiveWindow, Picture, ScreenResult};
use crate::keys;
use crate::notify::Notifier;
use crate::portal;
use crate::select::{Mode, Outcome};
use crate::service::selector::{SelectError, Selected, Selector};
use crate::settings::{self, SaveTo, Settings};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The longest an idle overlay waits for the compositor before looking at its own state again.
const IDLE_TURN: Duration = Duration::from_secs(1);
/// How long a request waits for the overlay thread to answer a whole-screen capture.
const CAPTURE_WAIT: Duration = Duration::from_secs(10);
/// How long the folder chooser may stay open without an answer.
const CHOOSER_LIMIT: Duration = Duration::from_secs(300);
/// How many times a selection starts again because a screen came or went while it opened.
const SCREEN_CHANGE_RETRIES: u32 = 2;

type Reply = Result<Selected, SelectError>;

struct Job {
    mode: Mode,
    settings: Settings,
    reply: SyncSender<Reply>,
}

/// What the overlay thread is asked to do.
enum Task {
    Select(Job),
    Screens {
        pointer: bool,
        reply: SyncSender<Result<Vec<ScreenResult>, capture::Error>>,
    },
    Active {
        reply: SyncSender<ActiveScreens>,
    },
    ActiveWindow {
        pointer: bool,
        reply: SyncSender<Result<Option<ActiveWindow>, capture::Error>>,
    },
}

/// Wakes the overlay thread when a task is waiting, while it sleeps on the compositor's socket.
struct Bell(OwnedFd);

impl Bell {
    fn new() -> std::io::Result<Bell> {
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Bell(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    fn ring(&self) {
        let one = 1u64.to_ne_bytes();
        unsafe { libc::write(self.0.as_raw_fd(), one.as_ptr().cast(), 8) };
    }

    fn clear(&self) {
        let mut buf = [0u8; 8];
        unsafe { libc::read(self.0.as_raw_fd(), buf.as_mut_ptr().cast(), 8) };
    }

    fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }

    /// Waits until the bell rings or `timeout` passes.
    fn sleep(&self, timeout: Duration) {
        super::wait_fd(self.fd(), timeout);
    }
}

/// How long the compositor has been missing, to tell a short hiccup from a session that is over.
struct Absence {
    since: Option<Instant>,
    limit: Duration,
}

impl Absence {
    fn new(limit: Duration) -> Absence {
        Absence { since: None, limit }
    }

    /// A connection attempt failed at `now`. `true` once the compositor has been gone for the whole limit.
    fn failed(&mut self, now: Instant) -> bool {
        let since = *self.since.get_or_insert(now);
        now.saturating_duration_since(since) >= self.limit
    }

    fn connected(&mut self) {
        self.since = None;
    }
}

/// How the overlay thread paces itself.
#[derive(Clone, Copy)]
pub struct Timing {
    /// Time between connection attempts while the compositor is missing.
    pub retry: Duration,
    /// How long the compositor may be missing before the service gives up.
    pub gone_after: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            retry: Duration::from_secs(1),
            gone_after: Duration::from_secs(20),
        }
    }
}

/// Runs the folder chooser away from the overlay thread, one at a time.
struct Chooser {
    busy: Arc<AtomicBool>,
    settings_path: PathBuf,
    notifier: Arc<dyn Notifier>,
    choose: Arc<dyn Fn() -> Result<Option<PathBuf>, String> + Send + Sync>,
}

impl Chooser {
    /// Opens the chooser on a thread of its own. `false` when one is already open.
    fn open(&self) -> bool {
        if self.busy.swap(true, Ordering::SeqCst) {
            crate::log!("the folder chooser is already open");
            return false;
        }
        let busy = self.busy.clone();
        let settings_path = self.settings_path.clone();
        let notifier = self.notifier.clone();
        let choose = self.choose.clone();
        let spawned = std::thread::Builder::new()
            .name("chooser".into())
            .spawn(move || {
                match choose() {
                    Ok(Some(path)) => {
                        crate::log!("save folder chosen");
                        if let Err(e) =
                            settings::update(&settings_path, |s| s.save_to = SaveTo::Folder(path))
                        {
                            crate::log!("settings were not saved: {:?}", e.kind());
                            notifier.failure(
                                "Could not keep the folder",
                                "The settings could not be saved. Check that your config folder is writable.",
                            );
                        }
                    }
                    Ok(None) => crate::log!("the folder chooser was canceled"),
                    Err(e) => {
                        crate::log!("the folder chooser failed: {e}");
                        notifier.failure(
                            "Could not choose a folder",
                            "The folder chooser did not open. Install xdg-desktop-portal-cosmic, then log out and in.",
                        );
                    }
                }
                busy.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
        spawned.is_ok()
    }
}

/// Whether a capture error means the connection to the compositor cannot be used again.
fn connection_is_broken(e: &capture::Error) -> bool {
    matches!(
        e,
        capture::Error::Connection(_) | capture::Error::TimedOut | capture::Error::Connect(_)
    )
}

/// Whether a selection that ended because a screen came or went opens again, after `attempt` earlier tries.
fn reopens(ended: &Ended, attempt: u32) -> bool {
    *ended == Ended::ScreensChanged && attempt < SCREEN_CHANGE_RETRIES
}

/// Whether the frozen picture is not the one to save: a timer has run since it was taken, or the pointer option
/// changed from what the picture was captured with.
fn picture_is_stale(timer_seconds: u32, captured_with_pointer: bool, wants_pointer: bool) -> bool {
    timer_seconds > 0 || captured_with_pointer != wants_pointer
}

/// The settings now on disk, or `fallback` when they cannot be read. A selection that opens again uses the
/// options the user changed in the toolbar since the first opening.
fn latest_settings(path: &Path, fallback: &Settings) -> Settings {
    let loaded = Settings::load(path);
    if loaded.unreadable.is_some() {
        fallback.clone()
    } else {
        loaded.settings
    }
}

/// Remembers an abort that arrives before the call it is meant for has started.
#[derive(Default)]
struct Aborter {
    state: Mutex<AbortState>,
}

#[derive(Default)]
struct AbortState {
    pending: bool,
    handle: Option<super::AbortHandle>,
}

impl Aborter {
    fn abort(&self) {
        let mut s = self.state.lock().unwrap();
        s.pending = true;
        if let Some(h) = &s.handle {
            h.abort();
        }
    }

    /// A call is about to run with this handle; an abort made earlier applies to it, and one that nobody
    /// asked for does not.
    fn begin(&self, handle: super::AbortHandle) {
        let mut s = self.state.lock().unwrap();
        if s.pending {
            handle.abort();
        } else {
            handle.clear();
        }
        s.handle = Some(handle);
    }

    /// The call is over: whatever abort reached it is spent.
    fn end(&self) {
        let mut s = self.state.lock().unwrap();
        s.pending = false;
        if let Some(h) = s.handle.take() {
            h.clear();
        }
    }
}

pub struct OverlaySelector {
    tasks: Sender<Task>,
    bell: Arc<Bell>,
    abort: Arc<Aborter>,
}

impl OverlaySelector {
    /// The desktop portal's folder chooser, given up on after `CHOOSER_LIMIT`.
    pub fn folder_chooser() -> Arc<dyn Fn() -> Result<Option<PathBuf>, String> + Send + Sync> {
        Arc::new(|| portal::choose_folder("Folder for screenshots", CHOOSER_LIMIT))
    }

    /// Starts the overlay thread. The compositor connection is made on that thread, and again whenever it is
    /// needed and missing. Changes made in the toolbar are saved to `settings_path`. `on_gone` is called once
    /// when the compositor has been missing for `timing.gone_after`.
    pub fn start_with(
        config: Config,
        settings_path: PathBuf,
        notifier: Arc<dyn Notifier>,
        on_gone: Box<dyn Fn() + Send>,
        timing: Timing,
        choose: Arc<dyn Fn() -> Result<Option<PathBuf>, String> + Send + Sync>,
    ) -> OverlaySelector {
        let (tasks, queue) = channel();
        let abort = Arc::new(Aborter::default());
        let bell = Arc::new(Bell::new().expect("make the overlay thread's bell"));
        let worker = Worker {
            config,
            chooser: Chooser {
                busy: Arc::default(),
                settings_path: settings_path.clone(),
                notifier,
                choose,
            },
            settings_path,
            abort: abort.clone(),
            bell: bell.clone(),
            overlay: None,
            absence: Absence::new(timing.gone_after),
            timing,
            on_gone,
            gone: false,
        };
        std::thread::Builder::new()
            .name("overlay".into())
            .spawn(move || worker.run(queue))
            .expect("start the overlay thread");
        OverlaySelector { tasks, bell, abort }
    }

    fn send(&self, task: Task) -> bool {
        let sent = self.tasks.send(task).is_ok();
        self.bell.ring();
        sent
    }

    /// Captures every screen on the overlay's connection.
    pub fn screens(&self, pointer: bool) -> Result<Vec<ScreenResult>, capture::Error> {
        let (reply, wait) = sync_channel(1);
        if !self.send(Task::Screens { pointer, reply }) {
            return Err(capture::Error::Stopped);
        }
        wait.recv_timeout(CAPTURE_WAIT)
            .unwrap_or(Err(capture::Error::Stopped))
    }

    /// The focused window's contents, captured on the overlay's connection.
    pub fn active_window(&self, pointer: bool) -> Result<Option<ActiveWindow>, capture::Error> {
        let (reply, wait) = sync_channel(1);
        if !self.send(Task::ActiveWindow { pointer, reply }) {
            return Err(capture::Error::Stopped);
        }
        wait.recv_timeout(CAPTURE_WAIT)
            .unwrap_or(Err(capture::Error::Stopped))
    }

    /// The screens of the focused window now and of the one that last had focus.
    pub fn active_screens(&self) -> ActiveScreens {
        let (reply, wait) = sync_channel(1);
        if !self.send(Task::Active { reply }) {
            return ActiveScreens::default();
        }
        wait.recv_timeout(CAPTURE_WAIT).unwrap_or_default()
    }
}

impl Selector for OverlaySelector {
    fn select(&self, mode: Mode, settings: &Settings) -> Reply {
        let (reply, wait) = sync_channel(1);
        if !self.send(Task::Select(Job {
            mode,
            settings: settings.clone(),
            reply,
        })) {
            return Err(SelectError::Failed("the overlay thread is gone".into()));
        }
        wait.recv()
            .unwrap_or_else(|_| Err(SelectError::Failed("the overlay thread stopped".into())))
    }

    fn abort(&self) {
        self.abort.abort();
        self.bell.ring();
    }
}

struct Worker {
    config: Config,
    settings_path: PathBuf,
    abort: Arc<Aborter>,
    bell: Arc<Bell>,
    overlay: Option<Overlay>,
    chooser: Chooser,
    absence: Absence,
    timing: Timing,
    on_gone: Box<dyn Fn() + Send>,
    gone: bool,
}

/// What the toolbar asks of the service while the selection is open: keep an option, set up the keys.
struct Bridge {
    settings_path: PathBuf,
}

impl Bridge {
    fn keep(&self, change: impl FnOnce(&mut Settings)) {
        if let Err(e) = settings::update(&self.settings_path, change) {
            crate::log!("settings were not saved: {:?}", e.kind());
        }
    }
}

/// The key a line of the keys report says is bound, for lines like "Super+Shift+s now runs `...`".
fn bound_key(line: &str) -> Option<&str> {
    if line.starts_with("The Screenshot action (Print Screen)") {
        return Some("Print Screen");
    }
    [" now runs ", " already runs "]
        .iter()
        .find_map(|m| line.split_once(m).map(|(key, _)| key))
}

/// A key as the shortcuts report names it, with its letter in capitals: "Super+Shift+S".
fn key_name(key: &str) -> String {
    match key.rsplit_once('+') {
        Some((mods, last)) if last.len() == 1 => format!("{mods}+{}", last.to_ascii_uppercase()),
        _ => key.to_owned(),
    }
}

/// What to say after "Set up". `set` is whether the keys open this program now.
pub fn keys_answer(result: Result<keys::Report, String>, set: bool) -> KeysDone {
    match result {
        Ok(report) if !report.refused => KeysDone {
            text: "Keys set".to_owned(),
            set,
            undo: true,
            failed: false,
        },
        Ok(report) => {
            let undo = report.lines.iter().any(|l| bound_key(l).is_some());
            let taken: Vec<String> = report
                .lines
                .iter()
                .filter_map(|l| {
                    l.split_once(" is already bound to ")
                        .map(|(k, _)| key_name(k))
                })
                .collect();
            let verb = if taken.len() == 1 { "is" } else { "are" };
            KeysDone {
                text: format!("{} {verb} taken", taken.join(", ")),
                set,
                undo,
                failed: true,
            }
        }
        Err(e) => {
            crate::log!("keys were not set up: {e}");
            KeysDone {
                text: "Could not set up the keys".to_owned(),
                set,
                undo: false,
                failed: true,
            }
        }
    }
}

/// Binds the keys, or gives them back, and says what came of it.
fn change_keys(bind: bool) -> KeysDone {
    let setup = match keys::Setup::from_env() {
        Ok(setup) => setup,
        Err(e) => return keys_answer(Err(e), false),
    };
    if bind {
        let result = keys::install(&setup, false, false);
        return keys_answer(result, keys::is_set_up(&setup));
    }
    let failed = keys::remove(&setup)
        .inspect_err(|e| crate::log!("keys were not removed: {e}"))
        .is_err();
    KeysDone {
        text: "Could not remove the keys".to_owned(),
        set: keys::is_set_up(&setup),
        undo: false,
        failed,
    }
}

impl Host for Bridge {
    fn act(&mut self, action: Action) -> Option<KeysDone> {
        match action {
            Action::Options(o) => {
                self.keep(|s| {
                    s.save_to = o.save_to;
                    s.timer = o.timer;
                    s.show_pointer = o.show_pointer;
                    s.remember_selection = o.remember;
                    s.show_thumbnail = o.show_thumbnail;
                    s.show_magnifier = o.show_magnifier;
                    s.copy_to_clipboard = o.copy_to_clipboard;
                    s.shutter_sound = o.shutter_sound;
                });
                None
            }
            Action::InstallKeys => {
                crate::keys_offer::Offer::service().answered_in_selection(&self.settings_path);
                Some(change_keys(true))
            }
            Action::RemoveKeys => Some(change_keys(false)),
            Action::DismissOffer => {
                crate::keys_offer::Offer::service().answered_in_selection(&self.settings_path);
                None
            }
        }
    }
}

impl Worker {
    fn run(mut self, queue: Receiver<Task>) {
        self.connect();
        loop {
            // Cleared before the queue is looked at, so a task that arrives meanwhile is not slept through.
            self.bell.clear();
            loop {
                match queue.try_recv() {
                    Ok(task) => self.guarded(task),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            self.wait();
        }
    }

    /// Runs a task so that a panic in it costs that task and the connection, not the thread.
    fn guarded(&mut self, task: Task) {
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.task(task)));
        if caught.is_err() {
            crate::log!("the overlay thread panicked; starting from a new connection");
            self.overlay = None;
        }
    }

    fn task(&mut self, task: Task) {
        match task {
            Task::Select(job) => {
                let result = self.select(&job);
                self.abort.end();
                let _ = job.reply.send(result);
            }
            Task::Screens { pointer, reply } => {
                let _ = reply.send(self.screens(pointer));
            }
            Task::Active { reply } => {
                let _ = reply.send(self.active_screens());
            }
            Task::ActiveWindow { pointer, reply } => {
                let _ = reply.send(self.active_window(pointer));
            }
        }
    }

    fn screens(&mut self, pointer: bool) -> Result<Vec<ScreenResult>, capture::Error> {
        if !self.connect() {
            return Err(capture::Error::Connect(
                "no connection to the compositor".into(),
            ));
        }
        let result = self
            .overlay
            .as_mut()
            .expect("connected")
            .capturer()
            .screens(pointer);
        if let Err(e) = &result {
            self.drop_if_broken(e);
        }
        result
    }

    fn active_window(&mut self, pointer: bool) -> Result<Option<ActiveWindow>, capture::Error> {
        if !self.connect() {
            return Err(capture::Error::Connect(
                "no connection to the compositor".into(),
            ));
        }
        let result = self
            .overlay
            .as_mut()
            .expect("connected")
            .capturer()
            .active_window(pointer);
        if let Err(e) = &result {
            self.drop_if_broken(e);
        }
        result
    }

    fn active_screens(&mut self) -> ActiveScreens {
        if !self.connect() {
            return ActiveScreens::default();
        }
        match self
            .overlay
            .as_mut()
            .expect("connected")
            .capturer()
            .active_screens()
        {
            Ok(a) => a,
            Err(e) => {
                self.drop_if_broken(&e);
                ActiveScreens::default()
            }
        }
    }

    /// Forgets a connection that broke so the next request opens a new one.
    fn drop_if_broken(&mut self, e: &capture::Error) {
        if connection_is_broken(e) {
            self.overlay = None;
        }
    }

    fn connect(&mut self) -> bool {
        if self.overlay.is_some() {
            return true;
        }
        match Overlay::connect(self.config.clone()) {
            Ok(mut overlay) => {
                overlay.warm();
                crate::log!("overlay connected");
                self.overlay = Some(overlay);
                self.absence.connected();
                true
            }
            Err(e) => {
                crate::log!("overlay cannot connect: {e}");
                if self.absence.failed(Instant::now()) && !self.gone {
                    self.gone = true;
                    crate::log!("the compositor has been gone too long; the service stops");
                    (self.on_gone)();
                }
                false
            }
        }
    }

    /// Sleeps until the compositor sends something, a task arrives, or a second passes, and handles what came.
    fn wait(&mut self) {
        let Some(overlay) = &mut self.overlay else {
            // No compositor yet, or it went away: try again after a pause that a task cuts short.
            self.bell.sleep(self.timing.retry);
            self.connect();
            return;
        };
        if let Err(e) = overlay.wait(IDLE_TURN, self.bell.fd()) {
            crate::log!("overlay connection lost: {e}");
            self.overlay = None;
        }
    }

    fn select(&mut self, job: &Job) -> Reply {
        let mut attempt = 0;
        let mut reconnected = false;
        loop {
            if !self.connect() {
                return Err(SelectError::Failed(
                    "no connection to the compositor".into(),
                ));
            }
            let overlay = self.overlay.as_mut().expect("connected");
            let latest;
            let settings = if attempt == 0 {
                &job.settings
            } else {
                latest = latest_settings(&self.settings_path, &job.settings);
                &latest
            };
            let keys_set = keys::Setup::from_env().is_ok_and(|s| keys::is_set_up(&s));
            let request = Request {
                mode: job.mode,
                pointer: settings.show_pointer,
                remembered: remembered(settings),
                options: Options {
                    save_to: settings.save_to.clone(),
                    timer: settings.timer,
                    show_pointer: settings.show_pointer,
                    remember: settings.remember_selection,
                    show_thumbnail: settings.show_thumbnail,
                    show_magnifier: settings.show_magnifier,
                    copy_to_clipboard: settings.copy_to_clipboard,
                    shutter_sound: settings.shutter_sound,
                },
                offer_keys: crate::keys_offer::due(settings, keys_set),
                keys_set,
            };
            self.abort.begin(overlay.abort_handle());
            let began = Instant::now();
            let mut host = Shown {
                inner: Bridge {
                    settings_path: self.settings_path.clone(),
                },
                began,
                shown: false,
            };
            crate::keys_offer::Offer::service().line_shown(request.offer_keys);
            let result = overlay.select_with(&request, &mut host);
            crate::keys_offer::Offer::service().line_shown(false);
            match result {
                Ok(done) if reopens(&done.ended, attempt) => {
                    attempt += 1;
                    crate::log!("a screen came or went while opening; opening again");
                }
                Ok(done) => return self.finish(done, &request),
                Err(e @ (Error::Connection(_) | Error::Connect(_)))
                | Err(e @ Error::Capture(capture::Error::Connection(_))) => {
                    crate::log!("overlay connection lost: {e}");
                    self.overlay = None;
                    if reconnected {
                        return Err(SelectError::Failed(e.to_string()));
                    }
                    reconnected = true;
                }
                Err(e) => return Err(select_error(e)),
            }
        }
    }

    /// Turns what the overlay returned into what the service takes: waits out the timer, takes the picture
    /// again when it must be new, and captures a window from its own surface.
    fn finish(&mut self, done: Finished, request: &Request) -> Reply {
        let Finished {
            outcome,
            window,
            ended,
            mut screens,
            failed,
            windows,
            options,
            ..
        } = done;
        for (name, why) in &failed {
            crate::log!("screen {name} was not shown: {why}");
        }
        match ended {
            Ended::Chosen => {}
            Ended::Aborted | Ended::ScreensChanged => return Ok(canceled()),
            Ended::ChooseFolder => {
                self.chooser.open();
                return Ok(canceled());
            }
            Ended::SurfaceClosed => {
                return Err(SelectError::Failed(
                    "the compositor closed the selection screen".into(),
                ));
            }
        }
        let overlay = self.overlay.as_mut().expect("connected");
        let seconds = options.timer.seconds();
        let (screen_index, window_screen) = match &outcome {
            Outcome::Region { screen, .. } | Outcome::Screen { screen, .. } => {
                (Some(*screen), None)
            }
            Outcome::Window { id, .. } => {
                (None, windows.get(*id as usize).map(|w| w.screen.clone()))
            }
            Outcome::Cancel => return Ok(canceled()),
        };
        if seconds > 0 {
            let (name, scale) = match (screen_index, &window_screen) {
                (Some(i), _) => (screens[i].name.clone(), screens[i].scale),
                (None, Some(name)) => (
                    name.clone(),
                    screens
                        .iter()
                        .find(|s| s.name == *name)
                        .map_or(1.0, |s| s.scale),
                ),
                (None, None) => return Err(SelectError::Failed("the window is not known".into())),
            };
            match overlay.countdown(&name, scale, seconds) {
                Ok(true) => {}
                Ok(false) => return Ok(canceled()),
                Err(e) => return Err(select_error(e)),
            }
        }
        if let Some(i) = screen_index
            && picture_is_stale(seconds, request.pointer, options.show_pointer)
        {
            screens = recapture(overlay, screens, i, options.show_pointer)?;
        }
        let picture: Option<Picture> = match (&outcome, window) {
            (Outcome::Window { .. }, Some(id)) => Some(
                overlay
                    .capturer()
                    .window(&id, options.show_pointer)
                    .map_err(SelectError::Capture)?,
            ),
            (Outcome::Window { .. }, None) => {
                return Err(SelectError::Failed("the window is not known".into()));
            }
            _ => None,
        };
        Ok(Selected {
            outcome,
            screens,
            window: picture,
        })
    }
}

/// Logs how long the first picture took and passes everything to the bridge.
struct Shown {
    inner: Bridge,
    began: Instant,
    shown: bool,
}

impl Host for Shown {
    fn update(&mut self, _: &super::Update) {
        if !std::mem::replace(&mut self.shown, true) {
            crate::log!("selection shown in {} ms", self.began.elapsed().as_millis());
        }
    }

    fn act(&mut self, action: Action) -> Option<KeysDone> {
        self.inner.act(action)
    }
}

/// The remembered region from the settings, when the user wants it.
fn remembered(settings: &Settings) -> Option<Remembered> {
    let r = settings
        .last_region
        .as_ref()
        .filter(|_| settings.remember_selection)?;
    Some(Remembered {
        screen: r.screen.clone(),
        rect: r.rect(),
        size: r.screen_size,
    })
}

/// New pictures of the screens, because the old ones are stale or lack the pointer. A screen that is gone or
/// has another size now cannot take the same rectangle.
fn recapture(
    overlay: &mut Overlay,
    old: Vec<capture::Screen>,
    wanted: usize,
    pointer: bool,
) -> Result<Vec<capture::Screen>, SelectError> {
    let results = overlay
        .capturer()
        .screens(pointer)
        .map_err(SelectError::Capture)?;
    let mut fresh: Vec<(String, Result<capture::Screen, capture::Error>)> = results;
    let mut out = Vec::with_capacity(old.len());
    for (i, before) in old.into_iter().enumerate() {
        let at = fresh.iter().position(|(n, _)| *n == before.name);
        match (at.map(|p| fresh.remove(p).1), i == wanted) {
            (Some(Ok(now)), _) if now.logical == before.logical && now.scale == before.scale => {
                out.push(now)
            }
            (_, true) => {
                crate::log!("the screen changed while waiting");
                return Err(SelectError::Capture(capture::Error::ScreenNotReady));
            }
            _ => out.push(before),
        }
    }
    Ok(out)
}

fn select_error(e: Error) -> SelectError {
    match e {
        Error::Capture(e) => SelectError::Capture(e),
        other => SelectError::Failed(other.to_string()),
    }
}

fn canceled() -> Selected {
    Selected {
        outcome: Outcome::Cancel,
        screens: Vec::new(),
        window: None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn taken_keys_are_named_and_what_was_bound_can_be_undone() {
        let taken = "Shift+Print is already bound to Spawn(\"x\") (your shortcuts); not replaced, use --replace to take it";
        let report = keys::Report {
            lines: vec![
                taken.into(),
                "Alt+Print already runs `cosmic-ext-astrograph window --active`".into(),
            ],
            refused: true,
        };
        let done = keys_answer(Ok(report), true);
        assert_eq!(done.text, "Shift+Print is taken");
        assert!(done.failed && done.undo && done.set);

        let report = keys::Report {
            lines: vec![
                "Super+Shift+s is already bound to Spawn(\"x\") (your shortcuts); not replaced, use --replace to take it".into(),
                taken.into(),
            ],
            refused: true,
        };
        let done = keys_answer(Ok(report), false);
        assert_eq!(done.text, "Super+Shift+S, Shift+Print are taken");
        assert!(done.failed && !done.undo && !done.set);
    }

    #[test]
    fn keys_that_were_all_bound_say_so_in_two_words() {
        let done = keys_answer(
            Ok(keys::Report {
                lines: Vec::new(),
                refused: false,
            }),
            true,
        );
        assert_eq!(done.text, "Keys set");
        assert!(done.set && done.undo && !done.failed);
        let broken = keys_answer(Err("disk full".into()), false);
        assert_eq!(broken.text, "Could not set up the keys");
        assert!(broken.failed && !broken.undo);
    }

    use super::*;

    use crate::notify::Recorder;
    use crate::settings::Timer;

    #[test]
    fn an_abort_before_the_call_starts_applies_to_it_and_only_to_it() {
        let a = Aborter::default();
        a.abort();
        assert!(a.state.lock().unwrap().pending);
        let handle = super::super::AbortHandle::new().unwrap();
        a.begin(handle.clone());
        assert!(handle.is_set(), "the earlier abort reaches the call");
        a.end();
        assert!(!a.state.lock().unwrap().pending);
        assert!(
            !handle.is_set(),
            "the spent abort does not reach the next call"
        );
    }

    #[test]
    fn an_abort_during_a_call_is_gone_when_the_call_has_ended() {
        let a = Aborter::default();
        let handle = super::super::AbortHandle::new().unwrap();
        a.begin(handle.clone());
        a.abort();
        assert!(handle.is_set());
        a.end();
        assert!(!handle.is_set());
        let next = super::super::AbortHandle::new().unwrap();
        a.begin(next.clone());
        assert!(!next.is_set());
    }

    #[test]
    fn a_stale_flag_on_the_handle_is_cleared_when_nothing_is_pending() {
        let a = Aborter::default();
        let handle = super::super::AbortHandle::new().unwrap();
        handle.abort();
        a.begin(handle.clone());
        assert!(!handle.is_set());
    }

    #[test]
    fn a_timer_or_a_changed_pointer_option_means_a_new_picture() {
        assert!(!picture_is_stale(0, false, false));
        assert!(!picture_is_stale(0, true, true));
        assert!(picture_is_stale(3, false, false));
        assert!(picture_is_stale(3, true, true));
        assert!(picture_is_stale(0, false, true));
        assert!(picture_is_stale(0, true, false));
    }

    #[test]
    fn a_screen_change_reopens_the_selection_a_limited_number_of_times() {
        assert!(reopens(&Ended::ScreensChanged, 0));
        assert!(reopens(&Ended::ScreensChanged, SCREEN_CHANGE_RETRIES - 1));
        assert!(!reopens(&Ended::ScreensChanged, SCREEN_CHANGE_RETRIES));
        assert!(!reopens(&Ended::Aborted, 0));
        assert!(!reopens(&Ended::Chosen, 0));
    }

    #[test]
    fn only_errors_of_the_connection_itself_discard_it() {
        assert!(connection_is_broken(&capture::Error::Connection(
            "x".into()
        )));
        assert!(connection_is_broken(&capture::Error::TimedOut));
        assert!(connection_is_broken(&capture::Error::Connect("x".into())));
        assert!(!connection_is_broken(&capture::Error::Refused));
        assert!(!connection_is_broken(&capture::Error::ScreenNotReady));
    }

    #[test]
    fn the_selector_can_be_shared_between_threads() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<OverlaySelector>();
    }

    #[test]
    fn the_compositor_is_gone_only_after_it_stayed_away_for_the_whole_limit() {
        let t0 = Instant::now();
        let mut a = Absence::new(Duration::from_secs(10));
        assert!(!a.failed(t0));
        assert!(!a.failed(t0 + Duration::from_secs(9)));
        assert!(a.failed(t0 + Duration::from_secs(10)));
    }

    #[test]
    fn a_connection_in_between_restarts_the_wait() {
        let t0 = Instant::now();
        let mut a = Absence::new(Duration::from_secs(10));
        assert!(!a.failed(t0));
        a.connected();
        assert!(!a.failed(t0 + Duration::from_secs(9)));
        assert!(!a.failed(t0 + Duration::from_secs(18)));
        assert!(a.failed(t0 + Duration::from_secs(19)));
    }

    fn settings_file(dir: &Path, timer: Timer) -> PathBuf {
        let path = dir.join("settings.ron");
        let s = Settings {
            timer,
            ..Settings::default()
        };
        s.save(&path).unwrap();
        path
    }

    #[test]
    fn a_selection_that_opens_again_uses_the_options_changed_since() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(dir.path(), Timer::Secs5);
        let stale = Settings::default();
        assert_eq!(latest_settings(&path, &stale).timer, Timer::Secs5);
    }

    #[test]
    fn unreadable_settings_leave_the_options_the_selection_began_with() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.ron");
        std::fs::create_dir(&path).unwrap();
        let began = Settings {
            timer: Timer::Secs5,
            ..Settings::default()
        };
        assert_eq!(latest_settings(&path, &began).timer, Timer::Secs5);
    }

    type Pick = Arc<dyn Fn() -> Result<Option<PathBuf>, String> + Send + Sync>;

    fn chooser(dir: &Path, choose: Pick) -> (Chooser, Arc<Recorder>) {
        let notes = Arc::new(Recorder::default());
        (
            Chooser {
                busy: Arc::default(),
                settings_path: dir.join("settings.ron"),
                notifier: notes.clone(),
                choose,
            },
            notes,
        )
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_chooser_runs_on_its_own_thread_and_only_one_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = Mutex::new(held);
        let folder = dir.path().join("pictures");
        let answer = folder.clone();
        let (c, _) = chooser(
            dir.path(),
            Arc::new(move || {
                let _ = held.lock().unwrap().recv();
                Ok(Some(answer.clone()))
            }),
        );
        let begun = Instant::now();
        assert!(c.open());
        assert!(
            begun.elapsed() < Duration::from_millis(500),
            "open does not wait"
        );
        assert!(!c.open(), "a second chooser is not opened");
        release.send(()).unwrap();
        wait_until("the folder is kept", || {
            Settings::load(&dir.path().join("settings.ron"))
                .settings
                .save_to
                == SaveTo::Folder(folder.clone())
        });
        wait_until("the chooser is free again", || {
            !c.busy.load(Ordering::SeqCst)
        });
    }

    #[test]
    fn a_chooser_that_fails_tells_the_user() {
        let dir = tempfile::tempdir().unwrap();
        let (c, notes) = chooser(dir.path(), Arc::new(|| Err("no portal".into())));
        assert!(c.open());
        wait_until("a notification", || !notes.0.lock().unwrap().is_empty());
        wait_until("the chooser is free again", || {
            !c.busy.load(Ordering::SeqCst)
        });
        assert!(!dir.path().join("settings.ron").exists());
    }

    #[test]
    fn a_canceled_chooser_changes_nothing_and_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (c, notes) = chooser(dir.path(), Arc::new(|| Ok(None)));
        assert!(c.open());
        wait_until("the chooser is free again", || {
            !c.busy.load(Ordering::SeqCst)
        });
        assert!(notes.0.lock().unwrap().is_empty());
        assert!(!dir.path().join("settings.ron").exists());
    }

    #[test]
    fn the_service_is_told_once_when_the_compositor_does_not_come_back() {
        // The test needs the connection to fail; a compositor in the environment would make it succeed.
        crate::testing::require_no_compositor();
        let (told, heard) = std::sync::mpsc::channel();
        let timing = Timing {
            retry: Duration::from_millis(10),
            gone_after: Duration::from_millis(100),
        };
        let dir = tempfile::tempdir().unwrap();
        let _selector = OverlaySelector::start_with(
            Config::default(),
            dir.path().join("settings.ron"),
            Arc::new(Recorder::default()),
            Box::new(move || {
                let _ = told.send(());
            }),
            timing,
            Arc::new(|| Ok(None)),
        );
        heard
            .recv_timeout(Duration::from_secs(5))
            .expect("the callback ran");
        assert!(
            heard.recv_timeout(Duration::from_millis(300)).is_err(),
            "only once"
        );
    }
}
