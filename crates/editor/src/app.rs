//! The editor window: a thin shell over `editor::session::Session`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use cosmic::app::{Core, Task, context_drawer};
use cosmic::iced::core::keyboard::{Key as IcedKey, Modifiers, key::Named};
use cosmic::iced::event::{self, Event as IcedEvent};
use cosmic::iced::widget::image::Handle;
use cosmic::iced::{Limits, Size, Subscription, keyboard, window};
use cosmic::widget::toaster::{Toast, ToastId, Toasts};
use cosmic::widget::{self, about::About};
use cosmic::{Application, Element};

use cosmic_ext_astrograph::editor::handover::{
    Closing, Placed, Report, closing, digests_to_clear, remember_copy,
};
use cosmic_ext_astrograph::editor::io;
use cosmic_ext_astrograph::editor::io::SaveError;
use cosmic_ext_astrograph::editor::keys::{Cmd, Key, Mods, Tool};
use cosmic_ext_astrograph::editor::marks::{Color, Rect, RedactStyle};
use cosmic_ext_astrograph::editor::notes::{close_body, save_note};
use cosmic_ext_astrograph::editor::reading::{Finish, Reading};
use cosmic_ext_astrograph::editor::session::{SaveDone, Session};
use cosmic_ext_astrograph::editor::textedit::Motion;
use cosmic_ext_astrograph::editor::thumbnails;
use cosmic_ext_astrograph::ocr;
use cosmic_ext_astrograph::overlay::text::Text;
use cosmic_ext_astrograph::portal;

use crate::exit::{ExitGate, leave};
use crate::help::{self, Drawer, Entry};
use crate::holders::hand_over_within_limit;
use crate::menus::Menus;
use crate::panel;
use crate::surface::{Input, Surface, redraw_summary};

pub const APP_ID: &str = "io.github.prestonbrown.cosmic-ext-astrograph.editor";
/// Below this window width the style controls move into a popover.
pub const NARROW: f32 = 700.0;
/// Below this width the tools and the actions take a row each.
pub const TWO_ROWS: f32 = 600.0;
/// How long the file chooser may stay open.
const CHOOSER_LIMIT: std::time::Duration = std::time::Duration::from_secs(3600);
/// What a read that the document outran says.
const STALE_READ: &str = "The picture changed, so no text was copied";
const NO_CHOOSER: &str = "The file chooser did not open. Install xdg-desktop-portal-cosmic.";
/// The buttons of the question before closing, in the order Tab visits them.
pub static CLOSE_DISCARD: std::sync::LazyLock<widget::Id> =
    std::sync::LazyLock::new(|| widget::Id::new("close-discard"));
pub static CLOSE_CANCEL: std::sync::LazyLock<widget::Id> =
    std::sync::LazyLock::new(|| widget::Id::new("close-cancel"));
pub static CLOSE_SAVE: std::sync::LazyLock<widget::Id> =
    std::sync::LazyLock::new(|| widget::Id::new("close-save"));
/// The button of the window that could not open its file.
pub static OPEN_ANOTHER: std::sync::LazyLock<widget::Id> =
    std::sync::LazyLock::new(|| widget::Id::new("open-another"));

#[derive(Clone, Debug)]
pub enum Message {
    Input(Input),
    Key {
        key: IcedKey,
        modifiers: Modifiers,
        text: Option<String>,
    },
    Mods(Modifiers),
    Tool(Tool),
    Color(Color),
    Thickness(f32),
    TextSize(f32),
    Redact(RedactStyle),
    Undo,
    Redo,
    Copy,
    /// Read the text in the whole picture and copy it.
    CopyText,
    /// The read with this number finished: copied, or the sentence that says why not.
    TextRead(u32, Result<String, String>),
    /// The text read was handed to the clipboard.
    TextHanded(Result<Report, String>),
    Save,
    SaveAsOpen,
    /// A picture was handed to the clipboard. `true` when the window stays open.
    Handed(Result<Report, String>, Kind),
    /// A save finished on its worker thread.
    Saved(Finished),
    Pasted(Option<String>),
    /// The compositor's scale for the window.
    WindowScale(f32),
    CloseRequested,
    /// The compositor asked for a window or a popup to close.
    WindowClosing(window::Id),
    CloseSave,
    CloseDiscard,
    DialogCancel,
    DismissBanner,
    CloseToast(ToastId),
    /// The save chooser answered.
    SaveChosen(Result<Option<PathBuf>, String>),
    ToggleStyle,
    Surface(cosmic::surface::Action),
    /// A command chosen from a menu or a button.
    Run(Cmd),
    Show(Drawer),
    CloseDrawer,
    OpenUrl(String),
    /// The file chooser answered.
    Chosen(Result<Option<PathBuf>, String>),
}

/// What a hand-over was for.
#[derive(Clone, Copy, Debug)]
pub struct Kind {
    /// The window stays open afterwards.
    stays: bool,
    /// The picture is a copy the user made: remember it, so a later redaction can clear it.
    record: bool,
    /// A redacting save replaced the file, so the clipboard may hold what is now hidden.
    risky: bool,
}

/// A finished save on its way from the worker thread. The message must be `Clone`, so the result waits in a slot
/// that the first reader empties.
#[derive(Clone)]
pub struct Finished(Arc<Mutex<Option<SaveDone>>>);

impl std::fmt::Debug for Finished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Finished")
    }
}

/// What happens when a save has finished.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Copy the saved picture to the clipboard.
    Copy,
    /// Close the window.
    Close,
}

pub struct Flags {
    pub file: PathBuf,
}

/// The question before closing a window with marks that are not saved.
pub struct CloseQuestion {
    /// What Save does.
    pub body: String,
    /// The button with the keyboard, as an index into Discard, Cancel, Save.
    focus: usize,
}

pub struct App {
    core: Core,
    /// Device pixels per logical pixel from the compositor; the interface's own zoom comes on top.
    window_scale: f32,
    pub session: Option<Session>,
    pub open_error: Option<String>,
    pub handle: Option<Handle>,
    mods: Mods,
    /// Something that failed, until it is dismissed.
    pub banner: Option<String>,
    /// Results, which go away by themselves.
    pub toasts: Toasts<Message>,
    pub dialog: Option<CloseQuestion>,
    /// A save is running on another thread. The picture is not edited until it is done.
    saving: bool,
    /// What to do when the running save is done.
    then: Then,
    /// The running save has a redaction in it.
    saving_redaction: bool,
    /// The name the running save writes to, when it is not the opened file.
    saving_to: Option<PathBuf>,
    /// Digest of the opened file's bytes, to recognize it on the clipboard.
    opened: Option<u64>,
    /// Digests of copies this editor made while the picture had no redaction.
    copies: Vec<u64>,
    /// The running text read: its number, and the flag that cancels it.
    reading: Option<Reading>,
    reads_started: u32,
    pub narrow: bool,
    pub style_open: bool,
    pub two_rows: bool,
    drawer: Option<Drawer>,
    about: About,
    pub menu_keys: std::collections::HashMap<widget::menu::KeyBind, Entry>,
    pub menus: Menus,
    /// A file chooser is open.
    choosing: bool,
    gate: ExitGate,
    /// ASTROGRAPH_EDITOR_TRACE is set: log pointer input (positions only).
    trace: bool,
}

pub fn run(file: PathBuf) -> i32 {
    let settings = cosmic::app::Settings::default()
        .size(Size::new(1200.0, 800.0))
        .size_limits(Limits::NONE.min_width(360.0).min_height(320.0))
        .exit_on_close(false);
    match cosmic::app::run::<App>(settings, Flags { file }) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{} the window stopped: {e}", stamp());
            1
        }
    }
}

pub fn stamp() -> String {
    chrono::Local::now()
        .format("%Y-%m-%d %H:%M:%S%.3f")
        .to_string()
}

fn mods_of(m: Modifiers) -> Mods {
    Mods {
        ctrl: m.control(),
        shift: m.shift(),
        alt: m.alt(),
    }
}

/// The editor's view of a key press, or `None` for keys it ignores.
fn key_of<'a>(key: &'a IcedKey, text: &'a Option<String>) -> Key<'a> {
    match key {
        IcedKey::Named(Named::Escape) => Key::Escape,
        IcedKey::Named(Named::Enter) => Key::Enter,
        IcedKey::Named(Named::Backspace) => Key::Backspace,
        IcedKey::Named(Named::Delete) => Key::Delete,
        IcedKey::Named(Named::ArrowLeft) => Key::Arrow(Motion::Left),
        IcedKey::Named(Named::ArrowRight) => Key::Arrow(Motion::Right),
        IcedKey::Named(Named::ArrowUp) => Key::Arrow(Motion::Up),
        IcedKey::Named(Named::ArrowDown) => Key::Arrow(Motion::Down),
        IcedKey::Named(Named::Home) => Key::Arrow(Motion::Home),
        IcedKey::Named(Named::End) => Key::Arrow(Motion::End),
        IcedKey::Named(Named::F1) => Key::F1,
        IcedKey::Character(c) => Key::Char {
            typed: text.as_deref().unwrap_or(""),
            letter: c
                .chars()
                .next()
                .map(|ch| ch.to_ascii_lowercase())
                .unwrap_or(' '),
        },
        _ => Key::Other,
    }
}

fn marker(name: &str) -> Option<PathBuf> {
    cosmic_ext_astrograph::log::state_dir().map(|d| d.join(name))
}

/// True the first time it is asked: the marker file is written so the next time is false.
fn first_time(name: &str) -> bool {
    let Some(m) = marker(name) else { return false };
    if m.exists() {
        return false;
    }
    if let Some(dir) = m.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(m, b"");
    true
}

/// The editing aids and the area around the picture take the theme's accent and window background.
fn apply_theme(s: &mut Session, theme: &cosmic::cosmic_theme::Theme) {
    let rgb = |c: &cosmic::cosmic_theme::palette::Srgba| {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        [q(c.red), q(c.green), q(c.blue)]
    };
    s.accent = rgb(&theme.accent_color());
    s.background = rgb(&theme.bg_color());
}

impl App {
    fn refresh(&mut self) {
        let scale = self.window_scale * self.core.scale_factor();
        if let Some(s) = &mut self.session {
            s.set_scale(scale);
            let (w, h, data) = s.frame();
            if self.trace {
                eprintln!("{} frame {w}x{h} at scale {scale}", stamp());
            }
            self.handle = Some(Handle::from_rgba(w, h, data));
        }
    }

    /// Reads the text in the result, or in `area` of it, on a worker thread. A read already running is canceled.
    fn text_task(&mut self, area: Option<Rect>) -> Task<Message> {
        self.cancel_reading();
        let Some(s) = &self.session else {
            return Task::none();
        };
        let job = s.render_job();
        self.reads_started += 1;
        let number = self.reads_started;
        let reading = Reading::start(number, &s.doc);
        let cancel = reading.cancel_flag();
        self.reading = Some(reading);
        cosmic::task::future(async move {
            let result =
                tokio::task::spawn_blocking(move || crate::text::read(&job, area, &cancel))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);
            Message::TextRead(number, result)
        })
    }

    /// Whether text is being read now.
    pub fn reading_text(&self) -> bool {
        self.reading.is_some()
    }

    fn cancel_reading(&mut self) {
        if let Some(r) = self.reading.take() {
            r.cancel();
        }
    }

    /// Cancels the read when the document is no longer the one it started on.
    fn drop_stale_reading(&mut self) -> Task<Message> {
        let (Some(r), Some(s)) = (&self.reading, &self.session) else {
            return Task::none();
        };
        if r.cancel_if_changed(&s.doc) {
            self.reading = None;
            return self.toast(STALE_READ, false);
        }
        Task::none()
    }

    /// A read finished: its text is copied only if the document is still the one it was read from.
    fn text_read(&mut self, number: u32, result: Result<String, String>) -> Task<Message> {
        let (Some(r), Some(s)) = (&self.reading, &self.session) else {
            return Task::none();
        };
        match r.finish(number, &s.doc) {
            Finish::Ignore => Task::none(),
            Finish::Stale => {
                self.reading = None;
                self.toast(STALE_READ, false)
            }
            Finish::Copy => {
                self.reading = None;
                if let Some(s) = &mut self.session {
                    s.grab = None;
                }
                if result.is_ok() {
                    self.gate.hand_started();
                }
                match result {
                    Ok(text) => cosmic::task::future(async move {
                        let result = tokio::task::spawn_blocking(move || {
                            crate::holders::hand_over_text_within_limit(text, true)
                        })
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r);
                        Message::TextHanded(result)
                    }),
                    Err(e) if e == ocr::Error::NoText.to_string() => {
                        self.toast("No text found", false)
                    }
                    Err(e) => {
                        self.banner(e);
                        Task::none()
                    }
                }
            }
        }
    }

    fn text_handed(&mut self, result: Result<Report, String>) -> Task<Message> {
        let placed = match &result {
            Ok(report) => {
                for f in &report.failures {
                    eprintln!("{} clipboard: {f}", stamp());
                }
                matches!(report.placed, Placed::Service | Placed::Local)
            }
            Err(e) => {
                eprintln!("{} clipboard hand-over failed: {e}", stamp());
                false
            }
        };
        if placed && let Ok(report) = &result {
            remember_copy(&mut self.copies, report.digest, true);
            self.toast("Text copied", false)
        } else {
            self.banner("The text could not be copied to the clipboard.");
            Task::none()
        }
    }

    /// Ends the process, or, while a picture or text is still going to the clipboard, does so when that answers.
    fn quit(&mut self) -> Task<Message> {
        self.cancel_reading();
        if self.gate.ask() {
            self.end();
        }
        Task::none()
    }

    fn end(&self) -> ! {
        if std::env::var_os("ASTROGRAPH_EDITOR_PERF").is_some()
            && let Some((n, p50, p95, max)) = redraw_summary()
        {
            eprintln!(
                "{} redraw n={n} p50={p50:.2}ms p95={p95:.2}ms max={max:.2}ms",
                stamp()
            );
        }
        leave()
    }

    /// Says that something failed. It stays until dismissed.
    fn banner(&mut self, text: impl Into<String>) {
        self.banner = Some(text.into());
    }

    /// Says what was done, for a few seconds, or longer when there is something to read.
    fn toast(&mut self, text: impl Into<String>, long: bool) -> Task<Message> {
        let toast = Toast::new(text);
        let toast = if long {
            toast.duration(cosmic::widget::toaster::Duration::Long)
        } else {
            toast
        };
        self.toasts.push(toast).map(cosmic::Action::App)
    }

    /// Asks whether to save the marks before the window closes. The keyboard starts on Save.
    fn ask_to_close(&mut self) -> Task<Message> {
        let Some(s) = &self.session else {
            return Task::none();
        };
        let body = match s.save_target() {
            Ok((target, new_file)) => close_body(&s.path, &target, new_file),
            Err(e) => e.to_string(),
        };
        self.style_open = false;
        self.dialog = Some(CloseQuestion { body, focus: 2 });
        cosmic::widget::button::focus(CLOSE_SAVE.clone())
    }

    /// Draws and encodes the picture as it is now off the window's thread, then puts it on the clipboard.
    fn copy_task(&mut self) -> Task<Message> {
        let Some(s) = &self.session else {
            return Task::none();
        };
        let job = s.render_job();
        self.gate.hand_started();
        let kind = Kind {
            stays: true,
            record: true,
            risky: false,
        };
        cosmic::task::future(async move {
            let result = tokio::task::spawn_blocking(move || {
                let png = job.png().map_err(|e| e.to_string())?;
                hand_over_within_limit(Some(png), true, Vec::new())
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            Message::Handed(result, kind)
        })
    }

    /// Hands `png` to the clipboard. `replaced` are the digests of the pictures a redaction just hid; the clipboard
    /// is emptied of them when the picture cannot be placed. `stays` is false when the window closes afterwards.
    fn hand_task(png: Option<Vec<u8>>, stays: bool, replaced: Vec<u64>) -> Task<Message> {
        let kind = Kind {
            stays,
            record: false,
            risky: !replaced.is_empty(),
        };
        cosmic::task::future(async move {
            let result =
                tokio::task::spawn_blocking(move || hand_over_within_limit(png, stays, replaced))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);
            Message::Handed(result, kind)
        })
    }

    /// Starts saving over the original, or to `to`, on a worker thread.
    fn start_save(&mut self, to: Option<PathBuf>, replace: bool, then: Then) -> Task<Message> {
        if self.saving {
            return Task::none();
        }
        // A read still running would put its text over the saved picture.
        self.cancel_reading();
        self.banner = None;
        let Some(s) = &mut self.session else {
            return Task::none();
        };
        let redacted = s.has_redaction();
        match s.begin_save(to.clone(), replace, true) {
            Ok(job) => {
                self.saving = true;
                self.then = then;
                self.saving_redaction = redacted;
                self.saving_to = to;
                cosmic::task::future(async move {
                    let done = tokio::task::spawn_blocking(move || job.run())
                        .await
                        .unwrap_or_else(|e| {
                            SaveDone(Err(SaveError::Other(format!("the save stopped: {e}"))))
                        });
                    Message::Saved(Finished(Arc::new(Mutex::new(Some(done)))))
                })
            }
            Err(e) => {
                self.banner(e.to_string());
                Task::none()
            }
        }
    }

    /// Takes in a save that finished on the worker thread.
    fn saved(&mut self, done: SaveDone) -> Task<Message> {
        self.saving = false;
        self.saving_to = None;
        let then = self.then;
        let redacted = self.saving_redaction;
        let before = self.opened;
        let Some(s) = &mut self.session else {
            return Task::none();
        };
        let mut done = done;
        let (png, took) = match &mut done.0 {
            Ok(saved) => (saved.png.take(), Some(saved.took)),
            Err(_) => (None, None),
        };
        match s.finish_save(done) {
            Ok(path) => {
                let outcome = s.outcome();
                let (w, h) = (s.picture().width, s.picture().height);
                if outcome.replaced_original
                    && let Some(cache) = thumbnails::cache_home()
                {
                    thumbnails::forget(&path, &cache);
                }
                let first_save = first_time("editor-notice-seen");
                let first_redaction = redacted && first_time("editor-redaction-notice-seen");
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let note = save_note(outcome, &name, redacted, first_save, first_redaction);
                if let Some(t) = took {
                    eprintln!(
                        "{} saved {w}x{h}: draw {:?}, encode {:?}, write {:?}",
                        stamp(),
                        t.render,
                        t.encode,
                        t.write
                    );
                }
                let said = self.toast(note.text, note.important);
                self.core.set_header_title(name);
                // The clipboard may still hold the file as it was: that is what a redaction must not leave there.
                let replaced =
                    digests_to_clear(before, &self.copies, redacted, outcome.replaced_original);
                if !replaced.is_empty() {
                    self.copies.clear();
                }
                if outcome.replaced_original {
                    self.opened = png.as_deref().map(io::digest);
                }
                self.gate.hand_started();
                Task::batch([said, Self::hand_task(png, then == Then::Copy, replaced)])
            }
            Err(e) => {
                self.banner(e.to_string());
                Task::none()
            }
        }
    }

    /// A picture was handed to the clipboard, or that failed. A closing window goes either way.
    fn handed(&mut self, result: Result<Report, String>, kind: Kind) -> Task<Message> {
        let stays = kind.stays;
        let placed = match &result {
            Ok(report) => {
                for f in &report.failures {
                    eprintln!("{} clipboard: {f}", stamp());
                }
                eprintln!("{} clipboard: {:?}", stamp(), report.placed);
                matches!(report.placed, Placed::Service | Placed::Local)
            }
            Err(e) => {
                eprintln!("{} clipboard hand-over failed: {e}", stamp());
                false
            }
        };
        if placed && let Ok(report) = &result {
            remember_copy(&mut self.copies, report.digest, kind.record);
        }
        if !stays {
            if closing(&result, kind.risky) == Closing::Quit {
                return self.quit();
            }
            self.gate.call_off();
            self.banner(
                "The unredacted picture may still be on the clipboard. Copy something else, then close.",
            );
            return Task::none();
        }
        if !placed {
            self.banner("The picture could not be copied to the clipboard.");
        } else if kind.record {
            // A save's own hand-over says nothing: the save already has.
            return self.toast("Copied", false);
        }
        Task::none()
    }

    fn cmd(&mut self, cmd: Cmd) -> Task<Message> {
        match cmd {
            Cmd::Copy => {
                self.cancel_reading();
                self.copy_task()
            }
            Cmd::CopyText => self.text_task(None),
            Cmd::Paste => {
                cosmic::iced::clipboard::read().map(|t| cosmic::Action::App(Message::Pasted(t)))
            }
            Cmd::Save => self.start_save(None, false, Then::Copy),
            Cmd::SaveAs => self.save_as(),
            Cmd::Open => self.open_another(),
            Cmd::Close => cosmic::task::message(Message::CloseRequested),
            Cmd::Shortcuts => {
                self.show(Drawer::Keys);
                Task::none()
            }
            _ => Task::none(),
        }
    }

    /// Runs a command from a menu or a button, as its key would.
    fn run_command(&mut self, cmd: Cmd) -> Task<Message> {
        match (&mut self.session, cmd) {
            (Some(s), cmd) => match s.apply(cmd) {
                Some(outward) => self.cmd(outward),
                None => Task::none(),
            },
            (None, cmd @ (Cmd::Open | Cmd::Close | Cmd::Shortcuts)) => self.cmd(cmd),
            (None, _) => Task::none(),
        }
    }

    /// Opens the drawer on `what`, or closes it when it already shows that.
    fn show(&mut self, what: Drawer) {
        if self.drawer == Some(what) && self.core.window.show_context {
            self.core.window.show_context = false;
            self.drawer = None;
        } else {
            self.drawer = Some(what);
            self.core.window.show_context = true;
        }
    }

    /// Asks for another picture. It opens in a window of its own, so this one's marks are never at risk.
    fn open_another(&mut self) -> Task<Message> {
        self.ask_chooser(Message::Chosen, || {
            portal::choose_file("Open a picture", CHOOSER_LIMIT)
        })
    }

    /// Runs a file chooser, one at a time, and hands its answer to `then`.
    fn ask_chooser(
        &mut self,
        then: fn(Result<Option<PathBuf>, String>) -> Message,
        ask: impl FnOnce() -> Result<Option<PathBuf>, String> + Send + 'static,
    ) -> Task<Message> {
        if std::mem::replace(&mut self.choosing, true) {
            return Task::none();
        }
        // A thread of its own: the runtime waits for its blocking tasks when the window closes, and the dialog may
        // stay open for as long as the user likes.
        let (answer, answered) = cosmic::iced::futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = answer.send(ask());
        });
        cosmic::task::future(async move {
            let result = answered
                .await
                .unwrap_or_else(|_| Err("the chooser's thread ended".to_owned()));
            then(result)
        })
    }

    /// Asks the system's chooser where to save.
    fn save_as(&mut self) -> Task<Message> {
        let Some(s) = &mut self.session else {
            return Task::none();
        };
        s.finish_drag();
        s.finish_text();
        let Ok((target, _)) = s.save_target() else {
            return Task::none();
        };
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folder = std::path::absolute(&target)
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_default();
        self.ask_chooser(Message::SaveChosen, move || {
            portal::save_file("Save as", &name, &folder, CHOOSER_LIMIT)
        })
    }

    fn save_chosen(&mut self, result: Result<Option<PathBuf>, String>) -> Task<Message> {
        self.choosing = false;
        match result {
            Ok(Some(picked)) => {
                match io::picked_target(&picked, |p| p.symlink_metadata().is_ok()) {
                    Some((path, replace)) => {
                        return self.start_save(Some(path), replace, Then::Copy);
                    }
                    None => self.banner(SaveError::BadName.to_string()),
                }
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("{} file chooser: {e}", stamp());
                self.banner(NO_CHOOSER);
            }
        }
        Task::none()
    }

    fn chosen(&mut self, result: Result<Option<PathBuf>, String>) {
        self.choosing = false;
        match result {
            Ok(Some(path)) => {
                if let Err(e) = start_editor(&path) {
                    eprintln!("{} another window did not start: {:?}", stamp(), e.kind());
                    self.banner("Another window did not start.");
                }
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("{} file chooser: {e}", stamp());
                self.banner(NO_CHOOSER);
            }
        }
    }

    fn on_key(
        &mut self,
        key: IcedKey,
        modifiers: Modifiers,
        text: Option<String>,
    ) -> Task<Message> {
        let mods = mods_of(modifiers);
        self.mods = mods;
        // Tab stays among the buttons of the question while it is up.
        if matches!(key, IcedKey::Named(Named::Tab))
            && let Some(q) = &mut self.dialog
        {
            q.focus = (q.focus + if mods.shift { 2 } else { 1 }) % 3;
            let id = [&CLOSE_DISCARD, &CLOSE_CANCEL, &CLOSE_SAVE][q.focus];
            return cosmic::widget::button::focus((*id).clone());
        }
        // Tab walks the buttons of the window. Not while typing: the next Enter would press one.
        if matches!(key, IcedKey::Named(Named::Tab)) {
            if self.session.as_ref().is_some_and(|s| s.editing_text()) {
                return Task::none();
            }
            return if mods.shift {
                cosmic::iced::widget::operation::focus_previous()
            } else {
                cosmic::iced::widget::operation::focus_next()
            };
        }
        let escape = matches!(key, IcedKey::Named(Named::Escape));
        if escape && self.menus.close() {
            return Task::none();
        }
        if self.dialog.is_some() {
            if escape {
                self.dialog = None;
            } else if matches!(key, IcedKey::Named(Named::Enter)) {
                // A focused button takes Enter itself; this is for when the focus is nowhere.
                return cosmic::task::message(Message::CloseSave);
            }
            return Task::none();
        }
        if escape && self.style_open {
            self.style_open = false;
            return Task::none();
        }
        if escape && self.core.window.show_context {
            self.core.window.show_context = false;
            self.drawer = None;
            return Task::none();
        }
        let k = key_of(&key, &text);
        let Some(session) = &mut self.session else {
            // With no picture open, only the keys that need none work.
            return cosmic_ext_astrograph::editor::keys::route(false, mods, k)
                .into_iter()
                .next()
                .map_or_else(Task::none, |c| self.run_command(c));
        };
        let outward = session.key(mods, k);
        let mut tasks = Vec::new();
        for cmd in outward {
            tasks.push(self.cmd(cmd));
        }
        Task::batch(tasks)
    }
}

impl Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn header_start(&self) -> Vec<Element<'_, Message>> {
        vec![help::menu_bar(self)]
    }

    fn context_drawer(&self) -> Option<context_drawer::ContextDrawer<'_, Message>> {
        if !self.core.window.show_context {
            return None;
        }
        Some(match self.drawer? {
            Drawer::Keys => context_drawer::context_drawer(help::keys_list(), Message::CloseDrawer)
                .title("Keyboard shortcuts"),
            Drawer::About => context_drawer::about(
                &self.about,
                |url| Message::OpenUrl(url.to_owned()),
                Message::CloseDrawer,
            ),
        })
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        self.menus.closed(id);
        Some(Message::WindowClosing(id))
    }

    fn init(mut core: Core, flags: Flags) -> (Self, Task<Message>) {
        let name = flags
            .file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        core.set_header_title(name);
        core.set_keyboard_nav(false);
        let (session, open_error) = match (io::open(&flags.file), Text::load(None)) {
            (Ok(pic), Ok(font)) => {
                eprintln!("{} opened {}x{}", stamp(), pic.width, pic.height);
                let mut s = Session::new(pic, flags.file.clone(), font);
                apply_theme(&mut s, cosmic::theme::active().cosmic());
                (Some(s), None)
            }
            (Err(e), _) => {
                eprintln!("{} open failed: {e}", stamp());
                (None, Some(e.to_string()))
            }
            (_, Err(e)) => (None, Some(format!("No font could be loaded: {e}."))),
        };
        let (menus, menu_actions) = Menus::new("astrograph-menu");
        let app = App {
            core,
            window_scale: 1.0,
            session,
            open_error,
            handle: None,
            mods: Mods::default(),
            banner: None,
            toasts: Toasts::new(Message::CloseToast),
            dialog: None,
            saving: false,
            then: Then::Copy,
            saving_redaction: false,
            saving_to: None,
            copies: Vec::new(),
            reading: None,
            reads_started: 0,
            opened: std::fs::read(&flags.file).ok().map(|b| io::digest(&b)),
            narrow: false,
            style_open: false,
            two_rows: false,
            drawer: None,
            about: help::about(),
            menu_keys: help::menu_keys(),
            menus,
            choosing: false,
            gate: ExitGate::default(),
            trace: std::env::var_os("ASTROGRAPH_EDITOR_TRACE").is_some(),
        };
        let task = if app.session.is_none() {
            cosmic::widget::button::focus(OPEN_ANOTHER.clone())
        } else {
            Task::none()
        };
        (app, Task::batch([menu_actions, task]))
    }

    fn system_theme_update(
        &mut self,
        _keys: &[&'static str],
        new_theme: &cosmic::cosmic_theme::Theme,
    ) -> Task<Message> {
        if let Some(s) = &mut self.session {
            apply_theme(s, new_theme);
        }
        self.refresh();
        Task::none()
    }

    fn on_window_resize(&mut self, _id: window::Id, width: f32, _height: f32) {
        self.narrow = width < NARROW;
        self.two_rows = width < TWO_ROWS;
    }

    fn on_app_exit(&mut self) -> Option<Message> {
        Some(Message::CloseRequested)
    }

    fn subscription(&self) -> Subscription<Message> {
        event::listen_with(|e, status, _| match e {
            IcedEvent::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                text,
                ..
            }) => {
                // Keys a focused button took are not ours.
                let taken = status == event::Status::Captured;
                (!taken).then(|| Message::Key {
                    key,
                    modifiers,
                    text: text.map(|t| t.to_string()),
                })
            }
            IcedEvent::Keyboard(keyboard::Event::ModifiersChanged(m)) => Some(Message::Mods(m)),
            // The desktop's own way to close a window (Super+Q).
            IcedEvent::Window(window::Event::CloseRequested) => Some(Message::CloseRequested),
            _ => None,
        })
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let mut task = Task::none();
        if (self.saving || self.gate.asked()) && !handled_while_saving(&message) {
            return Task::none();
        }
        match message {
            Message::Input(i) => {
                if self.trace {
                    eprintln!("{} input {i:?}", stamp());
                }
                if let (Some(s), None) = (&mut self.session, &self.dialog) {
                    let m = self.mods;
                    match i {
                        Input::Resized(sz) => {
                            s.resize(sz.width, sz.height);
                            if let Some(id) = self.core.main_window_id() {
                                task = cosmic::iced::window::scale_factor(id)
                                    .map(|f| cosmic::Action::App(Message::WindowScale(f)));
                            }
                        }
                        Input::Press(p, b) => s.press(p.x, p.y, b),
                        Input::Move(p) => s.motion(p.x, p.y, m),
                        Input::Release(p, b) => s.release_button(p.x, p.y, m, b),
                        Input::Wheel(p, lines) => s.wheel(p.x, p.y, lines),
                    }
                    if let Some(area) = s.take_text_request() {
                        task = self.text_task(Some(area));
                    }
                }
            }
            Message::Key {
                key,
                modifiers,
                text,
            } => {
                if self.trace {
                    eprintln!(
                        "{} key {key:?} ctrl={} shift={}",
                        stamp(),
                        modifiers.control(),
                        modifiers.shift()
                    );
                }
                task = self.on_key(key, modifiers, text)
            }
            Message::Mods(m) => self.mods = mods_of(m),
            Message::Tool(t) => {
                if let Some(s) = &mut self.session {
                    s.set_tool(t);
                }
            }
            Message::Color(c) => self.restyle(|s| s.color = c),
            Message::Thickness(v) => self.restyle(|s| s.thickness = v),
            Message::TextSize(v) => self.restyle(|s| s.text_size = v),
            Message::Redact(r) => self.restyle(|s| s.redact = r),
            Message::Undo => {
                if let Some(s) = &mut self.session {
                    s.undo();
                }
            }
            Message::Redo => {
                if let Some(s) = &mut self.session {
                    s.redo();
                }
            }
            Message::Copy => task = self.cmd(Cmd::Copy),
            Message::CopyText => task = self.cmd(Cmd::CopyText),
            Message::TextRead(number, result) => task = self.text_read(number, result),
            Message::TextHanded(result) => {
                self.gate.hand_done();
                task = self.text_handed(result);
            }
            Message::Save => task = self.cmd(Cmd::Save),
            Message::SaveAsOpen => task = self.cmd(Cmd::SaveAs),
            Message::SaveChosen(result) => task = self.save_chosen(result),
            Message::CloseToast(id) => self.toasts.remove(id),
            Message::Saved(Finished(slot)) => {
                let done = slot.lock().ok().and_then(|mut s| s.take());
                if let Some(done) = done {
                    task = self.saved(done);
                }
            }
            Message::WindowScale(f) => {
                if self.trace {
                    eprintln!("{} window scale {f}", stamp());
                }
                self.window_scale = f;
            }
            Message::Pasted(text) => {
                if let (Some(s), Some(t)) = (self.session.as_mut(), text) {
                    s.paste(&t);
                }
            }
            Message::Handed(result, kind) => {
                self.gate.hand_done();
                task = self.handed(result, kind);
            }
            Message::CloseRequested => {
                if let Some(s) = &mut self.session {
                    s.finish_drag();
                    s.finish_text();
                }
                if self.session.as_ref().is_some_and(|s| s.dirty()) {
                    task = self.ask_to_close();
                } else {
                    task = self.quit();
                }
            }
            Message::WindowClosing(id) => {
                // Menu popups close through here too; only the window itself ends the editor.
                if Some(id) == self.core.main_window_id() {
                    task = cosmic::task::message(Message::CloseRequested);
                }
            }
            Message::Surface(a) => {
                self.menus.send(a);
                return Task::none();
            }
            Message::Run(cmd) => task = self.run_command(cmd),
            Message::Show(what) => self.show(what),
            Message::CloseDrawer => {
                self.core.window.show_context = false;
                self.drawer = None;
            }
            Message::OpenUrl(url) => {
                if let Err(e) = start("xdg-open", [url.as_str()]) {
                    eprintln!("{} xdg-open: {:?}", stamp(), e.kind());
                    self.banner(format!("Could not open a browser. The address is {url}"));
                }
            }
            Message::Chosen(result) => self.chosen(result),
            Message::CloseSave => {
                self.dialog = None;
                task = self.start_save(None, false, Then::Close);
            }
            Message::CloseDiscard => task = self.quit(),
            Message::DialogCancel => self.dialog = None,
            Message::DismissBanner => self.banner = None,
            Message::ToggleStyle => self.style_open = !self.style_open,
        }
        if self.gate.ready() {
            self.end();
        }
        let stale = self.drop_stale_reading();
        self.refresh();
        Task::batch([task, stale])
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        panel::dialog(self)
    }

    fn view(&self) -> Element<'_, Message> {
        panel::content(self)
    }
}

impl App {
    fn restyle(&mut self, change: impl Fn(&mut cosmic_ext_astrograph::editor::marks::Style)) {
        if let Some(s) = &mut self.session {
            s.restyle(change);
        }
    }
}

/// Whether `message` is acted on while a save runs or the window is closing. The picture is not edited then: it is
/// about to be replaced by the saved one, or to be gone.
fn handled_while_saving(message: &Message) -> bool {
    matches!(
        message,
        Message::Saved(_)
            | Message::Mods(_)
            | Message::WindowScale(_)
            | Message::Handed(..)
            | Message::TextRead(..)
            | Message::TextHanded(..)
            | Message::DismissBanner
            | Message::Chosen(_)
            | Message::CloseToast(_)
            | Message::Surface(_)
            | Message::Input(Input::Resized(_))
    )
}

/// Starts `program` and collects it when it ends.
fn start<A: AsRef<std::ffi::OsStr>>(
    program: impl AsRef<std::ffi::OsStr>,
    args: impl IntoIterator<Item = A>,
) -> std::io::Result<()> {
    let mut child = std::process::Command::new(program).args(args).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn start_editor(file: &std::path::Path) -> std::io::Result<()> {
    start(std::env::current_exe()?, [file])
}

/// The picture area for `panel`.
pub fn surface(app: &App) -> Element<'_, Message> {
    let image = widget::image(
        app.handle
            .clone()
            .unwrap_or_else(|| Handle::from_rgba(1, 1, vec![0, 0, 0, 0])),
    )
    .content_fit(cosmic::iced::ContentFit::Fill)
    .filter_method(cosmic::iced::widget::image::FilterMethod::Nearest)
    .width(cosmic::iced::Length::Fill)
    .height(cosmic::iced::Length::Fill);
    Surface::new(image, Message::Input).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_holds_back_edits_but_not_answers_that_come_once() {
        assert!(!handled_while_saving(&Message::Undo));
        assert!(!handled_while_saving(&Message::Run(Cmd::Undo)));
        // Dropping these would lose the picked file and block Open, or leave a menu on screen.
        assert!(handled_while_saving(&Message::Chosen(Ok(None))));
        assert!(handled_while_saving(&Message::Surface(
            cosmic::surface::action::destroy_popup(window::Id::unique())
        )));
    }
}
