//! The service's [`Selector`] on top of the overlay: one long-lived overlay on its own thread, started with the
//! service so the window list is already known when the first key press arrives.
//!
//! The thread keeps the compositor connection. While no selection runs it reads what the compositor sends, so
//! nothing piles up, and it makes a new connection when the old one is gone.

use super::{Config, Ended, Error, Finished, Overlay, Request};
use crate::capture::{self, Picture};
use crate::select::{Mode, Outcome};
use crate::service::selector::{SelectError, Selected, Selector};
use crate::settings::Settings;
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
    /// needed and missing.
    pub fn start(config: Config) -> OverlaySelector {
        let (jobs, queue) = channel();
        let abort = Arc::new(Aborter::default());
        let worker = Worker {
            config,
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
    abort: Arc<Aborter>,
    overlay: Option<Overlay>,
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
            let request = Request {
                mode: job.mode,
                pointer: job.settings.show_pointer,
                remembered: None,
            };
            self.abort.begin(overlay.abort_handle());
            let began = Instant::now();
            let mut shown = false;
            let result = overlay.select(&request, &mut |_| {
                if !std::mem::replace(&mut shown, true) {
                    crate::log!("selection shown in {} ms", began.elapsed().as_millis());
                }
            });
            match result {
                Ok(done)
                    if done.ended == Ended::ScreensChanged && attempt < SCREEN_CHANGE_RETRIES =>
                {
                    attempt += 1;
                    crate::log!("a screen came or went while opening; opening again");
                }
                Ok(done) => return finish(overlay, done, &job.settings),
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
}

fn select_error(e: Error) -> SelectError {
    match e {
        Error::Capture(e) => SelectError::Capture(e),
        other => SelectError::Failed(other.to_string()),
    }
}

/// Turns what the overlay returned into what the service takes. A window is captured from its own surface.
fn finish(overlay: &mut Overlay, done: Finished, settings: &Settings) -> Reply {
    let Finished {
        outcome,
        window,
        ended,
        screens,
        failed,
        ..
    } = done;
    for (name, why) in &failed {
        crate::log!("screen {name} was not shown: {why}");
    }
    match ended {
        Ended::Chosen => {}
        Ended::Aborted | Ended::ScreensChanged => return Ok(canceled()),
        Ended::SurfaceClosed => {
            return Err(SelectError::Failed(
                "the compositor closed the selection screen".into(),
            ));
        }
    }
    let picture: Option<Picture> = match (&outcome, window) {
        (Outcome::Window { .. }, Some(id)) => Some(
            overlay
                .capturer()
                .window(&id, settings.show_pointer)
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
