//! The editor window: a thin shell over `editor::session::Session`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use cosmic::app::{Core, Task};
use cosmic::iced::core::keyboard::{Key as IcedKey, Modifiers, key::Named};
use cosmic::iced::event::{self, Event as IcedEvent};
use cosmic::iced::widget::image::Handle;
use cosmic::iced::{Limits, Size, Subscription, keyboard, window};
use cosmic::widget;
use cosmic::{Application, Element};

use cosmic_ext_astrograph::editor::handover::{
    Closing, Placed, Report, closing, digests_to_clear, remember_copy,
};
use cosmic_ext_astrograph::editor::io;
use cosmic_ext_astrograph::editor::io::SaveError;
use cosmic_ext_astrograph::editor::keys::{Cmd, Key, Mods, Tool};
use cosmic_ext_astrograph::editor::marks::{Color, Rect, RedactStyle};
use cosmic_ext_astrograph::editor::notes::save_note;
use cosmic_ext_astrograph::editor::reading::{Finish, Reading};
use cosmic_ext_astrograph::editor::session::{SaveDone, Session};
use cosmic_ext_astrograph::editor::textedit::Motion;
use cosmic_ext_astrograph::editor::thumbnails;
use cosmic_ext_astrograph::overlay::text::Text;

use crate::holders::hand_over_within_limit;
use crate::panel;
use crate::surface::{Input, Surface, redraw_summary};

pub const APP_ID: &str = "io.github.prestonbrown.cosmic-ext-astrograph.editor";
/// Below this window width the style controls move into a popover.
pub const NARROW: f32 = 700.0;
/// What a read that the document outran says.
const STALE_READ: &str = "The picture changed while its text was being read, so nothing was copied. Copy the text again.";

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
    SaveAsText(String),
    SaveAsConfirm,
    /// A picture was handed to the clipboard. `true` when the window stays open.
    Handed(Result<Report, String>, Kind),
    /// A save finished on its worker thread.
    Saved(Finished),
    ReplaceConfirm,
    Pasted(Option<String>),
    /// The compositor's scale for the window.
    WindowScale(f32),
    CloseRequested,
    CloseSave,
    CloseDiscard,
    DialogCancel,
    DismissBanner,
    ToggleStyle,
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

pub enum Dialog {
    Close,
    SaveAs(String),
    /// The Save as name is taken by another file.
    Replace(PathBuf),
}

pub struct Banner {
    pub text: String,
    pub error: bool,
    /// Something the user must be able to read: "Copied." does not replace it.
    pub important: bool,
}

pub struct App {
    core: Core,
    /// Device pixels per logical pixel from the compositor; the interface's own zoom comes on top.
    window_scale: f32,
    pub session: Option<Session>,
    pub open_error: Option<String>,
    pub handle: Option<Handle>,
    mods: Mods,
    pub banner: Option<Banner>,
    pub dialog: Option<Dialog>,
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
        self.banner_with("Reading the text...", false, false);
        cosmic::task::future(async move {
            let result =
                tokio::task::spawn_blocking(move || crate::text::read(&job, area, &cancel))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);
            Message::TextRead(number, result)
        })
    }

    fn cancel_reading(&mut self) {
        if let Some(r) = self.reading.take() {
            r.cancel();
        }
    }

    /// Cancels the read when the document is no longer the one it started on.
    fn drop_stale_reading(&mut self) {
        let (Some(r), Some(s)) = (&self.reading, &self.session) else {
            return;
        };
        if r.cancel_if_changed(&s.doc) {
            self.reading = None;
            self.banner(STALE_READ, true);
        }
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
                self.banner(STALE_READ, true);
                Task::none()
            }
            Finish::Copy => {
                self.reading = None;
                if let Some(s) = &mut self.session {
                    s.grab = None;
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
                    Err(e) => {
                        self.banner(e, true);
                        Task::none()
                    }
                }
            }
        }
    }

    fn text_handed(&mut self, result: Result<Report, String>) {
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
            self.banner_with("Text copied.", false, false);
        } else {
            self.banner("The text could not be copied to the clipboard.", true);
        }
    }

    fn quit(&mut self) -> Task<Message> {
        self.cancel_reading();
        if std::env::var_os("ASTROGRAPH_EDITOR_PERF").is_some()
            && let Some((n, p50, p95, max)) = redraw_summary()
        {
            eprintln!(
                "{} redraw n={n} p50={p50:.2}ms p95={p95:.2}ms max={max:.2}ms",
                stamp()
            );
        }
        cosmic::iced::exit()
    }

    fn banner(&mut self, text: impl Into<String>, error: bool) {
        self.banner_with(text, error, error);
    }

    fn banner_with(&mut self, text: impl Into<String>, error: bool, important: bool) {
        self.banner = Some(Banner {
            text: text.into(),
            error,
            important,
        });
    }

    /// Draws and encodes the picture as it is now off the window's thread, then puts it on the clipboard.
    fn copy_task(&self) -> Task<Message> {
        let Some(s) = &self.session else {
            return Task::none();
        };
        let job = s.render_job();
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
                self.banner_with("Saving...", false, true);
                cosmic::task::future(async move {
                    let done = tokio::task::spawn_blocking(move || job.run())
                        .await
                        .unwrap_or_else(|e| {
                            SaveDone(Err(SaveError::Other(format!("the save stopped: {e}"))))
                        });
                    Message::Saved(Finished(Arc::new(Mutex::new(Some(done)))))
                })
            }
            Err(e) => self.save_failed(e, to),
        }
    }

    fn save_failed(&mut self, e: SaveError, to: Option<PathBuf>) -> Task<Message> {
        match (e, to) {
            (SaveError::Exists, Some(path)) => self.dialog = Some(Dialog::Replace(path)),
            (e, to) => {
                self.banner(e.to_string(), true);
                if let Some(p) = to {
                    self.dialog = Some(Dialog::SaveAs(p.display().to_string()));
                }
            }
        }
        Task::none()
    }

    /// Takes in a save that finished on the worker thread.
    fn saved(&mut self, done: SaveDone) -> Task<Message> {
        self.saving = false;
        let to = self.saving_to.take();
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
                self.banner_with(note.text, false, note.important);
                // The clipboard may still hold the file as it was: that is what a redaction must not leave there.
                let replaced =
                    digests_to_clear(before, &self.copies, redacted, outcome.replaced_original);
                if !replaced.is_empty() {
                    self.copies.clear();
                }
                if outcome.replaced_original {
                    self.opened = png.as_deref().map(io::digest);
                }
                Self::hand_task(png, then == Then::Copy, replaced)
            }
            Err(e) => self.save_failed(e, to),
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
            self.banner_with(
                "The unredacted picture may still be on the clipboard. Copy something else, then close.",
                true,
                true,
            );
            return Task::none();
        }
        if placed {
            if !self.banner.as_ref().is_some_and(|b| b.important) {
                self.banner("Copied.", false);
            }
        } else {
            self.banner("The picture could not be copied to the clipboard.", true);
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
            Cmd::SaveAs => {
                let path = match &mut self.session {
                    Some(s) => {
                        s.finish_drag();
                        s.path.display().to_string()
                    }
                    None => String::new(),
                };
                self.dialog = Some(Dialog::SaveAs(path));
                Task::none()
            }
            _ => Task::none(),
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
        if self.dialog.is_some() {
            if matches!(key, IcedKey::Named(Named::Escape)) {
                self.dialog = None;
            }
            return Task::none();
        }
        let k = key_of(&key, &text);
        if mods.ctrl
            && matches!(
                k,
                Key::Char {
                    letter: 'q' | 'w',
                    ..
                }
            )
        {
            return cosmic::task::message(Message::CloseRequested);
        }
        let Some(session) = &mut self.session else {
            return Task::none();
        };
        if mods.ctrl && !session.editing_text() {
            match k {
                Key::Char { letter: '0', .. } => {
                    session
                        .viewport
                        .fit(session.picture().width, session.picture().height);
                    return Task::none();
                }
                Key::Char {
                    letter: '=' | '+', ..
                } => {
                    let (w, h) = (session.viewport.width, session.viewport.height);
                    session.wheel(w / 2.0, h / 2.0, 3.0);
                    return Task::none();
                }
                Key::Char { letter: '-', .. } => {
                    let (w, h) = (session.viewport.width, session.viewport.height);
                    session.wheel(w / 2.0, h / 2.0, -3.0);
                    return Task::none();
                }
                _ => {}
            }
        }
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
        let app = App {
            core,
            window_scale: 1.0,
            session,
            open_error,
            handle: None,
            mods: Mods::default(),
            banner: None,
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
            trace: std::env::var_os("ASTROGRAPH_EDITOR_TRACE").is_some(),
        };
        (app, Task::none())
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
                // Keys a text field took (the Save as path) are not ours.
                let taken = status == event::Status::Captured;
                (!taken).then(|| Message::Key {
                    key,
                    modifiers,
                    text: text.map(|t| t.to_string()),
                })
            }
            IcedEvent::Keyboard(keyboard::Event::ModifiersChanged(m)) => Some(Message::Mods(m)),
            IcedEvent::Window(window::Event::CloseRequested) => Some(Message::CloseRequested),
            _ => None,
        })
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let mut task = Task::none();
        // While a save runs the picture is not edited: it is about to be replaced by the saved one.
        let idle = matches!(
            &message,
            Message::Saved(_)
                | Message::Mods(_)
                | Message::WindowScale(_)
                | Message::Handed(..)
                | Message::TextRead(..)
                | Message::TextHanded(..)
                | Message::DismissBanner
                | Message::Input(Input::Resized(_))
        );
        if self.saving && !idle {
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
            Message::TextHanded(result) => self.text_handed(result),
            Message::Save => task = self.cmd(Cmd::Save),
            Message::SaveAsOpen => task = self.cmd(Cmd::SaveAs),
            Message::SaveAsText(t) => self.dialog = Some(Dialog::SaveAs(t)),
            Message::SaveAsConfirm => {
                if let Some(Dialog::SaveAs(path)) = self.dialog.take()
                    && !path.trim().is_empty()
                {
                    task = self.start_save(Some(PathBuf::from(path.trim())), false, Then::Copy);
                }
            }
            Message::ReplaceConfirm => {
                if let Some(Dialog::Replace(path)) = self.dialog.take() {
                    task = self.start_save(Some(path), true, Then::Copy);
                }
            }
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
            Message::Handed(result, kind) => task = self.handed(result, kind),
            Message::CloseRequested => {
                if let Some(s) = &mut self.session {
                    s.finish_drag();
                    s.finish_text();
                }
                if self.session.as_ref().is_some_and(|s| s.dirty()) {
                    self.dialog = Some(Dialog::Close);
                } else {
                    task = self.quit();
                }
            }
            Message::CloseSave => {
                self.dialog = None;
                task = self.start_save(None, false, Then::Close);
            }
            Message::CloseDiscard => task = self.quit(),
            Message::DialogCancel => self.dialog = None,
            Message::DismissBanner => self.banner = None,
            Message::ToggleStyle => self.style_open = !self.style_open,
        }
        self.drop_stale_reading();
        self.refresh();
        task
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
