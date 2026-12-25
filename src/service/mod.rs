//! The resident service: takes requests from the socket, runs captures one at a time, and delivers each picture to
//! a file, the clipboard and, on failure, a notification.
//!
//! One worker thread does all the work, so two captures never overlap. The request handlers only look at the
//! phase, start a job or cancel one, and return.

pub mod deliver;
pub mod live;
pub mod protocol;
mod quick;
pub mod selector;
pub mod server;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::NaiveDateTime;

use crate::capture::{self, Picture, ScreenResult, to_rgb, to_rgba};
use crate::clipboard::ClipboardSink;
use crate::geometry::PixelRect;
use crate::naming::Dirs;
use crate::notify::Notifier;
use crate::save::Pixels;
use crate::select::{Mode, Outcome};
use crate::settings::{RememberedRegion, Settings, settings_path};
use crate::sound::Shutter;
use crate::thumb::{NewShot, Thumbnails};
use deliver::{Delivered, Plan, capture_code, describe_capture, describe_io, io_advice};
use protocol::{Reply, Request};
use selector::{SelectError, Selected, Selector};

/// The version of this program, which the client compares with the running service's.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where captures come from when no selection is involved.
pub trait ScreenSource: Send {
    /// Every screen, each with its own result.
    fn screens(&mut self, pointer: bool) -> Result<Vec<ScreenResult>, capture::Error>;
    /// The screen that shows the focused window, if there is one, and the one that last did.
    fn active_screens(&mut self) -> capture::ActiveScreens;
    /// The focused window's own contents, or `None` when no window has the focus.
    fn active_window(
        &mut self,
        pointer: bool,
    ) -> Result<Option<capture::ActiveWindow>, capture::Error>;
}

/// Everything the service touches, so tests can replace each part.
pub struct Deps {
    pub selector: Option<Arc<dyn Selector>>,
    pub screens: Box<dyn ScreenSource>,
    pub clipboard: Arc<dyn ClipboardSink>,
    pub notifier: Arc<dyn Notifier>,
    pub shutter: Arc<dyn Shutter>,
    /// The corner thumbnails: hidden around every capture, one added per saved still.
    pub thumbs: Arc<dyn Thumbnails>,
    pub dirs: Dirs,
    pub settings_path: PathBuf,
    pub clock: fn() -> NaiveDateTime,
}

impl Deps {
    /// The settings file in the user's config folder.
    pub fn default_settings_path(dirs: &Dirs) -> PathBuf {
        settings_path(&dirs.config_home)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    /// A screen capture or a finished selection is being saved.
    Working,
    /// The selection screen is open (or about to be).
    Selecting,
}

impl Phase {
    fn word(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Working => "working",
            Phase::Selecting => "selecting",
        }
    }
}

enum Job {
    Screen {
        name: Option<String>,
        reply: SyncSender<Reply>,
    },
    Select(Mode),
    /// A capture of the desktop or the focused window, which happens at once.
    Quick {
        what: quick::What,
        copy: bool,
        reply: SyncSender<Reply>,
    },
}

struct Shared {
    phase: Mutex<Phase>,
    /// When the last desktop or active window request arrived, even one that was turned away.
    last_quick: Mutex<Option<Instant>>,
    selector: Option<Arc<dyn Selector>>,
    /// Where `hold` puts pictures: the same owner of the clipboard as for captures.
    clipboard: Arc<dyn ClipboardSink>,
    /// Pictures being received for `hold`.
    holding: AtomicUsize,
}

/// Pictures being received for `hold` at once; each can be [`protocol::MAX_HOLD`] bytes.
const MAX_HOLDS: usize = 2;

/// A place among the pictures being received; given back on drop.
pub struct HoldSlot(Arc<Shared>);

impl Drop for HoldSlot {
    fn drop(&mut self) {
        self.0.holding.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Clone)]
pub struct Service {
    shared: Arc<Shared>,
    jobs: Sender<Job>,
}

impl Service {
    pub fn new(deps: Deps) -> Service {
        let shared = Arc::new(Shared {
            phase: Mutex::new(Phase::Idle),
            last_quick: Mutex::new(None),
            selector: deps.selector.clone(),
            clipboard: deps.clipboard.clone(),
            holding: AtomicUsize::new(0),
        });
        let (jobs, queue) = mpsc::channel();
        let worker = Worker {
            shared: shared.clone(),
            deps,
        };
        std::thread::Builder::new()
            .name("worker".into())
            .spawn(move || worker.run(queue))
            .expect("start the worker thread");
        Service { shared, jobs }
    }

    /// Ends a selection in progress, if any. Used when the service shuts down.
    pub fn abort(&self) {
        let phase = self.shared.phase.lock().unwrap();
        if *phase == Phase::Selecting {
            self.abort_locked();
        }
    }

    /// Answers one request. `screen` returns when the picture is saved; the others return at once.
    pub fn handle(&self, request: Request) -> Reply {
        let too_soon = quick::arrived(&self.shared.last_quick, &request);
        let screen_reply = {
            let mut phase = self.shared.phase.lock().unwrap();
            match &request {
                Request::Status => return Reply::Ok(phase.word().into()),
                Request::Version => return Reply::Ok(VERSION.into()),
                Request::Quit => return Reply::Ok("stopping".into()),
                // The picture comes after the line; `hold` answers it.
                Request::Hold(_) | Request::HoldText(_) => {
                    return Reply::Error("nothing was sent".into());
                }
                Request::Cancel => {
                    return if *phase == Phase::Selecting {
                        self.abort_locked();
                        Reply::Ok("canceled".into())
                    } else {
                        Reply::Ok("nothing to cancel".into())
                    };
                }
                _ => {}
            }
            match *phase {
                // Pressing the key again closes the selection.
                Phase::Selecting => {
                    self.abort_locked();
                    return Reply::Ok("canceled".into());
                }
                Phase::Working => return Reply::Error("busy with another capture".into()),
                Phase::Idle => {}
            }
            match request {
                Request::Region | Request::Window => {
                    if self.shared.selector.is_none() {
                        return Reply::Error("not available in this build".into());
                    }
                    *phase = Phase::Selecting;
                    let mode = if request == Request::Region {
                        Mode::Region
                    } else {
                        Mode::Window
                    };
                    let _ = self.jobs.send(Job::Select(mode));
                    return Reply::Ok("selecting".into());
                }
                Request::Screen(name) => {
                    *phase = Phase::Working;
                    let (reply, wait) = mpsc::sync_channel(1);
                    if self.jobs.send(Job::Screen { name, reply }).is_err() {
                        *phase = Phase::Idle;
                        return Reply::Error("the service is shutting down".into());
                    }
                    wait
                }
                Request::Desktop { .. } | Request::ActiveWindow { .. } if too_soon => {
                    return Reply::Ok("ignored, pressed again too soon".into());
                }
                Request::Desktop { copy } | Request::ActiveWindow { copy } => {
                    let what = if matches!(request, Request::Desktop { .. }) {
                        quick::What::Desktop
                    } else {
                        quick::What::ActiveWindow
                    };
                    *phase = Phase::Working;
                    let (reply, wait) = mpsc::sync_channel(1);
                    if self.jobs.send(Job::Quick { what, copy, reply }).is_err() {
                        *phase = Phase::Idle;
                        return Reply::Error("the service is shutting down".into());
                    }
                    wait
                }
                Request::Cancel
                | Request::Status
                | Request::Version
                | Request::Quit
                | Request::Hold(_)
                | Request::HoldText(_) => {
                    unreachable!("answered above")
                }
            }
        };
        screen_reply
            .recv()
            .unwrap_or_else(|_| Reply::Error("the capture ended without an answer".into()))
    }

    /// A place to receive a picture in, or `None` while others are being received.
    pub fn hold_slot(&self) -> Option<HoldSlot> {
        self.shared
            .holding
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < MAX_HOLDS).then_some(n + 1)
            })
            .ok()
            .map(|_| HoldSlot(self.shared.clone()))
    }

    /// Makes `png` the clipboard's content and keeps it there. Refuses anything that is not a PNG.
    pub fn hold(&self, png: Vec<u8>) -> Reply {
        if !protocol::is_png(&png) {
            return Reply::Error("that is not a PNG picture".into());
        }
        let size = png.len();
        match self.shared.clipboard.set_png(Arc::new(png)) {
            Ok(()) => {
                crate::log!("service: holding a picture of {size} bytes on the clipboard");
                Reply::Ok("holding".into())
            }
            Err(e) => {
                crate::log!("service: could not hold a picture: {e}");
                Reply::Error("the clipboard did not take the picture".into())
            }
        }
    }

    /// Makes `text` the clipboard's content and keeps it there. Refuses anything that is not UTF-8.
    pub fn hold_text(&self, text: Vec<u8>) -> Reply {
        if std::str::from_utf8(&text).is_err() {
            return Reply::Error("that is not UTF-8 text".into());
        }
        let size = text.len();
        match self.shared.clipboard.set_text(Arc::new(text)) {
            Ok(()) => {
                crate::log!("service: holding text of {size} bytes on the clipboard");
                Reply::Ok("holding".into())
            }
            Err(e) => {
                crate::log!("service: could not hold text: {e}");
                Reply::Error("the clipboard did not take the text".into())
            }
        }
    }

    fn abort_locked(&self) {
        if let Some(s) = &self.shared.selector {
            s.abort();
        }
    }
}

struct Worker {
    shared: Arc<Shared>,
    deps: Deps,
}

/// Why `pick_screen` chose the screen it did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Named,
    Pointer,
    ActiveWindow,
    LastActiveWindow,
    FirstScreen,
}

impl Rule {
    pub fn word(self) -> &'static str {
        match self {
            Rule::Named => "named",
            Rule::Pointer => "pointer",
            Rule::ActiveWindow => "active window",
            Rule::LastActiveWindow => "last active window",
            Rule::FirstScreen => "first screen",
        }
    }
}

/// The screen a plain `screen` captures: the named one, else the one with the pointer, else the one showing the
/// active window, else the one that showed the active window last, else the first that was captured.
pub fn pick_screen(
    results: Vec<ScreenResult>,
    name: Option<&str>,
    pointer: Option<&str>,
    active: &capture::ActiveScreens,
) -> Result<(capture::Screen, Rule), String> {
    let names: Vec<String> = results.iter().map(|(n, _)| n.clone()).collect();
    let wanted = |want: &str| results.iter().position(|(n, _)| n == want);
    let (index, rule) = if let Some(name) = name {
        match wanted(name) {
            Some(i) => (i, Rule::Named),
            None => {
                return Err(format!(
                    "no screen is named {name}; the screens are {}",
                    if names.is_empty() {
                        "none".to_owned()
                    } else {
                        names.join(", ")
                    }
                ));
            }
        }
    } else {
        let screens: Vec<(&str, bool)> = results
            .iter()
            .map(|(n, r)| (n.as_str(), r.is_ok()))
            .collect();
        default_screen(&screens, pointer, active).ok_or_else(|| "no screens".to_owned())?
    };
    match results.into_iter().nth(index).expect("index is in range") {
        (_, Ok(screen)) => Ok((screen, rule)),
        (n, Err(e)) => Err(format!("{n}: {}", describe_capture(&e))),
    }
}

/// The screen a thumbnail goes on.
pub(crate) struct OnScreen {
    pub name: String,
    pub scale: f64,
    /// The picture's pixels per logical pixel; a window's picture can have fewer than its screen.
    pub picture_scale: f64,
    /// Logical size, whole pixels.
    pub logical: (i32, i32),
}

impl From<&capture::Screen> for OnScreen {
    fn from(screen: &capture::Screen) -> OnScreen {
        OnScreen {
            name: screen.name.clone(),
            scale: screen.scale,
            picture_scale: screen.scale,
            logical: (
                screen.logical.w.round() as i32,
                screen.logical.h.round() as i32,
            ),
        }
    }
}

/// The screen chosen when none is named: the one with the pointer, else the one showing the active window, else
/// the one that showed it last, else the first that was captured, else the first. Each screen is a name and
/// whether its capture worked.
pub(crate) fn default_screen(
    screens: &[(&str, bool)],
    pointer: Option<&str>,
    active: &capture::ActiveScreens,
) -> Option<(usize, Rule)> {
    let wanted = |want: &str| screens.iter().position(|(n, _)| *n == want);
    let by = |want: &Option<&str>, rule| want.and_then(wanted).map(|i| (i, rule));
    by(&pointer, Rule::Pointer)
        .or_else(|| by(&active.active.as_deref(), Rule::ActiveWindow))
        .or_else(|| by(&active.last.as_deref(), Rule::LastActiveWindow))
        .or_else(|| {
            screens
                .iter()
                .position(|(_, ok)| *ok)
                .map(|i| (i, Rule::FirstScreen))
        })
        .or(if screens.is_empty() {
            None
        } else {
            Some((0, Rule::FirstScreen))
        })
}

/// The saved picture's rectangle for a region outcome.
fn region_pixels(
    screen: &capture::Screen,
    rect: &crate::geometry::Rect,
    size: (u32, u32),
) -> PixelRect {
    rect.to_pixels(screen.scale, size.0, size.1)
}

impl Worker {
    fn run(mut self, queue: Receiver<Job>) {
        for job in queue {
            let reply = match &job {
                Job::Screen { reply, .. } | Job::Quick { reply, .. } => Some(reply.clone()),
                Job::Select(_) => None,
            };
            // The thumbnails of earlier pictures must not be in this one.
            self.deps.thumbs.hide();
            // A panic costs the job, not the service: the phase is freed and the client gets an answer.
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match job {
                Job::Screen { name, reply } => {
                    let answer = self.screen(name.as_deref());
                    *self.shared.phase.lock().unwrap() = Phase::Idle;
                    let _ = reply.send(answer);
                }
                Job::Quick { what, copy, reply } => {
                    let answer = self.quick(what, copy);
                    *self.shared.phase.lock().unwrap() = Phase::Idle;
                    let _ = reply.send(answer);
                }
                Job::Select(mode) => {
                    self.select(mode);
                    *self.shared.phase.lock().unwrap() = Phase::Idle;
                }
            }));
            self.deps.thumbs.show();
            if caught.is_err() {
                crate::log!("a job panicked; the service is idle again");
                *self.shared.phase.lock().unwrap() = Phase::Idle;
                if let Some(reply) = reply {
                    let _ = reply.send(Reply::Error("the capture failed unexpectedly".into()));
                }
            }
        }
    }

    fn settings(&self) -> Settings {
        let loaded = Settings::load(&self.deps.settings_path);
        if let Some(moved) = &loaded.set_aside {
            crate::log!(
                "settings were unreadable and were set aside as {}",
                moved
                    .file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default()
            );
        }
        loaded.settings
    }

    fn screen(&mut self, name: Option<&str>) -> Reply {
        let begun = Instant::now();
        let settings = self.settings();
        let results = match self.deps.screens.screens(settings.show_pointer) {
            Ok(r) => r,
            Err(e) => return self.capture_failed(&e),
        };
        let captured = begun.elapsed();
        let active = if name.is_none() {
            self.deps.screens.active_screens()
        } else {
            capture::ActiveScreens::default()
        };
        let screen = match pick_screen(results, name, None, &active) {
            Ok((s, rule)) => {
                crate::log!("screen chosen by rule: {}", rule.word());
                s
            }
            Err(why) => {
                crate::log!("screen request failed: {why}");
                self.deps
                    .notifier
                    .failure("Could not take the screenshot", &format!("{why}."));
                return Reply::Error(why);
            }
        };
        self.taken(&settings);
        let image = match to_rgb(&screen.picture) {
            Ok(i) => i,
            Err(e) => return self.capture_failed(&e),
        };
        let rect = PixelRect::new(0, 0, image.width, image.height);
        let reply = self.finish(
            (&image).into(),
            rect,
            false,
            &settings,
            Some((&screen).into()),
        );
        crate::log!(
            "screen {}x{}: captured in {} ms, done in {} ms",
            image.width,
            image.height,
            captured.as_millis(),
            begun.elapsed().as_millis()
        );
        reply
    }

    fn select(&mut self, mode: Mode) {
        let begun = Instant::now();
        let settings = self.settings();
        let selector = self.shared.selector.clone().expect("checked at admission");
        let result = selector.select(mode, &settings);
        // From here on `abort` must not reach the next selection.
        *self.shared.phase.lock().unwrap() = Phase::Working;
        let selected = match result {
            Ok(s) => s,
            Err(SelectError::Capture(e)) => {
                self.capture_failed(&e);
                return;
            }
            Err(SelectError::Failed(why)) => {
                crate::log!("selection failed: {why}");
                self.deps.notifier.failure(
                    "Could not take the screenshot",
                    "The selection screen failed to open. Press the key again.",
                );
                return;
            }
        };
        // The toolbar may have changed the options while the selection was open.
        let settings = self.settings();
        let reply = self.after_selection(selected, &settings);
        if let Some(Reply::Error(e)) = reply {
            crate::log!("selection result not delivered: {e}");
        }
        crate::log!("selection finished in {} ms", begun.elapsed().as_millis());
    }

    /// Crops and delivers what the selection chose. `None` for a cancel.
    fn after_selection(&mut self, selected: Selected, settings: &Settings) -> Option<Reply> {
        let Selected {
            outcome,
            screens,
            window,
        } = selected;
        let copy_only = outcome.copy_only();
        let has_picture = match &outcome {
            Outcome::Cancel => false,
            Outcome::Region { screen, .. } | Outcome::Screen { screen, .. } => {
                screens.get(*screen).is_some()
            }
            Outcome::Window { .. } => window.is_some(),
        };
        if has_picture {
            self.taken(settings);
        }
        match outcome {
            Outcome::Cancel => {
                crate::log!("selection canceled");
                None
            }
            Outcome::Region {
                screen,
                rect,
                copy_only,
            } => {
                let Some(s) = screens.get(screen) else {
                    return Some(self.not_delivered("the selected screen has no picture"));
                };
                if settings.remember_selection {
                    self.remember_region(s, &rect);
                }
                Some(match to_rgb(&s.picture) {
                    Ok(image) => {
                        let px = region_pixels(s, &rect, (image.width, image.height));
                        self.finish((&image).into(), px, copy_only, settings, Some(s.into()))
                    }
                    Err(e) => self.capture_failed(&e),
                })
            }
            Outcome::Screen { screen, copy_only } => {
                let Some(s) = screens.get(screen) else {
                    return Some(self.not_delivered("the selected screen has no picture"));
                };
                Some(match to_rgb(&s.picture) {
                    Ok(image) => {
                        let px = PixelRect::new(0, 0, image.width, image.height);
                        self.finish((&image).into(), px, copy_only, settings, Some(s.into()))
                    }
                    Err(e) => self.capture_failed(&e),
                })
            }
            Outcome::Window { screen, .. } => {
                let Some(picture) = window else {
                    return Some(self.not_delivered("the selected window has no picture"));
                };
                Some(self.window(
                    &picture,
                    copy_only,
                    settings,
                    screens.get(screen).map(Into::into),
                ))
            }
        }
    }

    /// Keeps the region and the size of its screen, so the next selection can draw it again.
    fn remember_region(&self, screen: &capture::Screen, rect: &crate::geometry::Rect) {
        let size = (
            screen.logical.w.round() as i32,
            screen.logical.h.round() as i32,
        );
        let region = RememberedRegion::new(&screen.name, *rect).on_screen_of_size(size);
        if let Err(e) =
            crate::settings::update(&self.deps.settings_path, |s| s.last_region = Some(region))
        {
            crate::log!("the region was not remembered: {:?}", e.kind());
        }
    }

    /// A window keeps its alpha when its format has any (rounded corners).
    fn window(
        &mut self,
        picture: &Picture,
        copy_only: bool,
        settings: &Settings,
        on: Option<OnScreen>,
    ) -> Reply {
        let image = if picture.format().has_alpha() {
            to_rgba(picture)
        } else {
            to_rgb(picture)
        };
        match image {
            Ok(image) => {
                let px = PixelRect::new(0, 0, image.width, image.height);
                self.finish((&image).into(), px, copy_only, settings, on)
            }
            Err(e) => self.capture_failed(&e),
        }
    }

    /// The picture exists. The sound starts here, before encoding and saving, so it comes right after the key.
    fn taken(&self, settings: &Settings) {
        if settings.shutter_sound {
            self.deps.shutter.click();
        }
    }

    fn not_delivered(&self, why: &str) -> Reply {
        crate::log!("not delivered: {why}");
        self.deps
            .notifier
            .failure("Could not take the screenshot", &format!("{why}."));
        Reply::Error(why.to_owned())
    }

    fn capture_failed(&self, e: &capture::Error) -> Reply {
        crate::log!("capture failed: {}", capture_code(e));
        self.deps
            .notifier
            .failure("Could not take the screenshot", &describe_capture(e));
        Reply::Error(describe_capture(e))
    }

    /// Saves and copies as the settings say, and reports what went wrong. The picture is never dropped silently:
    /// a failed save still copies it, and a failure of both is reported. A saved file gets a thumbnail on `on`,
    /// the screen it was taken on, if the settings ask for one.
    fn finish(
        &mut self,
        pixels: Pixels,
        rect: PixelRect,
        copy_only: bool,
        settings: &Settings,
        on: Option<OnScreen>,
    ) -> Reply {
        let plan: Plan = deliver::plan(settings, &self.deps.dirs, copy_only);
        let time = (self.deps.clock)();
        let Delivered {
            file,
            png,
            copy,
            save_error,
        } = match deliver::deliver(pixels, rect, &plan, &time) {
            Ok(d) => d,
            Err(e) => {
                crate::log!("encoding failed: {:?}", e.kind());
                self.deps.notifier.failure(
                    "Could not take the screenshot",
                    "The picture could not be encoded. Take it again.",
                );
                return Reply::Error("the picture could not be encoded".into());
            }
        };
        let size = png.len();
        if let (Some(path), Some(screen), true) = (&file, on, settings.show_thumbnail) {
            self.deps.thumbs.add(NewShot {
                file: path.clone(),
                screen: screen.name,
                scale: screen.scale,
                picture_scale: screen.picture_scale,
                logical: screen.logical,
            });
        }
        let mut problems = Vec::new();
        let mut advice = None;
        if let Some(e) = &save_error {
            crate::log!(
                "save failed: os error {:?}, {:?}",
                e.raw_os_error(),
                e.kind()
            );
            problems.push(format!("Could not save the screenshot: {}", describe_io(e)));
            advice = Some(io_advice(e));
        }
        let mut copied = false;
        if copy {
            match self.deps.clipboard.set_png(Arc::new(png)) {
                Ok(()) => copied = true,
                Err(e) => {
                    crate::log!("clipboard failed: {e}");
                    problems.push("Could not copy the screenshot to the clipboard".to_owned());
                }
            }
        }
        if !problems.is_empty() {
            let kept = match (&file, copied) {
                (Some(_), _) => " It is saved in the folder.",
                (None, true) => " It is on the clipboard.",
                (None, false) => " The picture was lost. Take it again.",
            };
            let mut text = format!("{}.{kept}", problems.join(". "));
            if let Some(advice) = advice {
                text.push(' ');
                text.push_str(advice);
            }
            self.deps.notifier.failure("Screenshot problem", &text);
            return Reply::Error(text);
        }
        let name = file
            .as_ref()
            .and_then(|f| f.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        crate::log!(
            "delivered {size} bytes, saved: {}, copied: {copied}",
            name.is_some()
        );
        Reply::Ok(match (name, copied) {
            (Some(n), true) => format!("saved {n} and copied"),
            (Some(n), false) => format!("saved {n}"),
            (None, _) => "copied".into(),
        })
    }
}

#[cfg(test)]
mod quick_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod thumb_tests;
