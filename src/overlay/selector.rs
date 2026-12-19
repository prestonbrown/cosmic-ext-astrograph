//! The service's [`Selector`] on top of the overlay: one long-lived overlay on its own thread, started with the
//! service so the window list is already known when the first key press arrives.
//!
//! The thread keeps the compositor connection. While no selection runs it reads what the compositor sends, so
//! nothing piles up, and it makes a new connection when the old one is gone.

use super::{Action, Config, Ended, Error, Finished, Host, Options, Overlay, Remembered, Request};
use crate::capture::{self, Picture};
use crate::keys;
use crate::portal;
use crate::select::{Mode, Outcome};
use crate::service::selector::{SelectError, Selected, Selector};
use crate::settings::{self, SaveTo, Settings};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often an idle overlay reads what the compositor sent.
const IDLE_TURN: Duration = Duration::from_secs(1);
/// How many times a selection starts again because a screen came or went while it opened.
const SCREEN_CHANGE_RETRIES: u32 = 2;

type Reply = Result<Selected, SelectError>;

struct Job {
    mode: Mode,
    settings: Settings,
    reply: SyncSender<Reply>,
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

    /// A call is about to run with this handle; an abort made earlier applies to it.
    fn begin(&self, handle: super::AbortHandle) {
        let mut s = self.state.lock().unwrap();
        if s.pending {
            handle.abort();
        }
        s.handle = Some(handle);
    }

    fn end(&self) {
        let mut s = self.state.lock().unwrap();
        s.pending = false;
        s.handle = None;
    }
}

pub struct OverlaySelector {
    jobs: Sender<Job>,
    abort: Arc<Aborter>,
}

impl OverlaySelector {
    /// Starts the overlay thread. The compositor connection is made on that thread, and again whenever it is
    /// needed and missing. Changes made in the toolbar are saved to `settings_path`.
    pub fn start(config: Config, settings_path: PathBuf) -> OverlaySelector {
        let (jobs, queue) = channel();
        let abort = Arc::new(Aborter::default());
        let worker = Worker {
            config,
            settings_path,
            abort: abort.clone(),
            overlay: None,
        };
        std::thread::Builder::new()
            .name("overlay".into())
            .spawn(move || worker.run(queue))
            .expect("start the overlay thread");
        OverlaySelector { jobs, abort }
    }
}

impl Selector for OverlaySelector {
    fn select(&self, mode: Mode, settings: &Settings) -> Reply {
        let (reply, wait) = sync_channel(1);
        self.jobs
            .send(Job {
                mode,
                settings: settings.clone(),
                reply,
            })
            .map_err(|_| SelectError::Failed("the overlay thread is gone".into()))?;
        wait.recv()
            .unwrap_or_else(|_| Err(SelectError::Failed("the overlay thread stopped".into())))
    }

    fn abort(&self) {
        self.abort.abort();
    }
}

struct Worker {
    config: Config,
    settings_path: PathBuf,
    abort: Arc<Aborter>,
    overlay: Option<Overlay>,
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

/// The lines the first-run offer shows after "Set up".
pub fn keys_answer(result: Result<keys::Report, String>) -> Vec<String> {
    match result {
        Ok(report) if !report.refused => vec![
            "Done. Super+Shift+S and Print Screen open this.".to_owned(),
            "To undo, run: cosmic-ext-astrograph keys remove".to_owned(),
        ],
        Ok(report) => {
            let mut lines: Vec<String> = report
                .lines
                .iter()
                .filter(|l| l.contains("not replaced"))
                .map(|l| l.replace("; not replaced, use --replace to take it", " (kept)"))
                .collect();
            lines.push("Run `cosmic-ext-astrograph keys install --replace` to take it.".into());
            lines
        }
        Err(e) => vec![format!("Could not set up the keys: {e}")],
    }
}

impl Host for Bridge {
    fn act(&mut self, action: Action) -> Option<Vec<String>> {
        match action {
            Action::Options(o) => {
                self.keep(|s| {
                    s.save_to = o.save_to;
                    s.timer = o.timer;
                    s.show_pointer = o.show_pointer;
                    s.remember_selection = o.remember;
                });
                None
            }
            Action::InstallKeys => {
                self.keep(|s| s.keys_offer_answered = true);
                let result =
                    keys::Setup::from_env().and_then(|setup| keys::install(&setup, false, false));
                Some(keys_answer(result))
            }
            Action::DismissOffer => {
                self.keep(|s| s.keys_offer_answered = true);
                None
            }
        }
    }
}

impl Worker {
    fn run(mut self, queue: Receiver<Job>) {
        self.connect();
        loop {
            match queue.recv_timeout(IDLE_TURN) {
                Ok(job) => {
                    let result = self.select(&job);
                    self.abort.end();
                    let _ = job.reply.send(result);
                }
                Err(RecvTimeoutError::Timeout) => self.idle(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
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
                true
            }
            Err(e) => {
                crate::log!("overlay cannot connect: {e}");
                false
            }
        }
    }

    fn idle(&mut self) {
        let Some(overlay) = &mut self.overlay else {
            // No compositor yet, or it went away: try again at the next turn.
            self.connect();
            return;
        };
        if let Err(e) = overlay.idle() {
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
            let settings = &job.settings;
            let request = Request {
                mode: job.mode,
                pointer: settings.show_pointer,
                remembered: remembered(settings),
                options: Options {
                    save_to: settings.save_to.clone(),
                    timer: settings.timer,
                    show_pointer: settings.show_pointer,
                    remember: settings.remember_selection,
                },
                offer_keys: !settings.keys_offer_answered
                    && keys::Setup::from_env().is_ok_and(|s| !keys::is_set_up(&s)),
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
            let result = overlay.select_with(&request, &mut host);
            match result {
                Ok(done)
                    if done.ended == Ended::ScreensChanged && attempt < SCREEN_CHANGE_RETRIES =>
                {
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
                self.choose_folder();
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
        let pointer_changed = options.show_pointer != request.pointer;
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
            && (seconds > 0 || pointer_changed)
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

    /// Opens the folder chooser and keeps the folder the user picks. The selection is already closed.
    fn choose_folder(&self) {
        match portal::choose_folder("Folder for screenshots") {
            Ok(Some(path)) => {
                crate::log!("save folder chosen");
                if let Err(e) =
                    settings::update(&self.settings_path, |s| s.save_to = SaveTo::Folder(path))
                {
                    crate::log!("settings were not saved: {:?}", e.kind());
                }
            }
            Ok(None) => crate::log!("the folder chooser was canceled"),
            Err(e) => crate::log!("the folder chooser failed: {e}"),
        }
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

    fn act(&mut self, action: Action) -> Option<Vec<String>> {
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
    use super::*;

    #[test]
    fn an_abort_before_the_call_starts_applies_to_it_and_only_to_it() {
        let a = Aborter::default();
        a.abort();
        assert!(a.state.lock().unwrap().pending);
        a.end();
        assert!(!a.state.lock().unwrap().pending);
    }

    #[test]
    fn the_selector_can_be_shared_between_threads() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<OverlaySelector>();
    }
}
