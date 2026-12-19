//! The editor window: a thin shell over `editor::session::Session`.

use std::path::PathBuf;
use std::sync::Arc;

use cosmic::app::{Core, Task};
use cosmic::iced::core::keyboard::{Key as IcedKey, Modifiers, key::Named};
use cosmic::iced::event::{self, Event as IcedEvent};
use cosmic::iced::widget::image::Handle;
use cosmic::iced::{Limits, Size, Subscription, keyboard, window};
use cosmic::widget;
use cosmic::{Application, Element};

use cosmic_ext_astrograph::clipboard::{Clipboard, ClipboardSink};
use cosmic_ext_astrograph::editor::io;
use cosmic_ext_astrograph::editor::keys::{Cmd, Key, Mods, Tool};
use cosmic_ext_astrograph::editor::marks::{Color, RedactStyle};
use cosmic_ext_astrograph::editor::session::Session;
use cosmic_ext_astrograph::editor::textedit::Motion;
use cosmic_ext_astrograph::overlay::text::Text;

use crate::panel;
use crate::surface::{Input, Surface, redraw_summary};

pub const APP_ID: &str = "io.github.prestonbrown.cosmic-ext-astrograph.editor";
/// Below this window width the style controls move into a popover.
pub const NARROW: f32 = 700.0;
const FIRST_SAVE_NOTE: &str = "Saved over the original. Marks are now part of the picture and no copy of what was under them is kept.";
const CLIPBOARD_NOTE: &str =
    " A clipboard history may still hold the original if it was copied earlier.";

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
    Save,
    SaveAsOpen,
    SaveAsText(String),
    SaveAsConfirm,
    Copied(Result<(), String>),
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

pub struct Flags {
    pub file: PathBuf,
}

pub enum Dialog {
    Close,
    SaveAs(String),
}

pub struct Banner {
    pub text: String,
    pub error: bool,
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

fn stamp() -> String {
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

fn notice_marker() -> Option<PathBuf> {
    cosmic_ext_astrograph::log::state_dir().map(|d| d.join("editor-notice-seen"))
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

    fn quit(&self) -> Task<Message> {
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
        self.banner = Some(Banner {
            text: text.into(),
            error,
        });
    }

    fn copy_task(&self) -> Task<Message> {
        let Some(s) = &self.session else {
            return Task::none();
        };
        let png = match s.png() {
            Ok(p) => Arc::new(p),
            Err(e) => return cosmic::task::message(Message::Copied(Err(e.to_string()))),
        };
        cosmic::task::future(async move {
            let result = tokio::task::spawn_blocking(move || Clipboard::default().set_png(png))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
            Message::Copied(result)
        })
    }

    /// Saves over the original, or to `to`. Returns whether it worked.
    fn save(&mut self, to: Option<PathBuf>) -> bool {
        let Some(s) = &mut self.session else {
            return false;
        };
        let redacted = s.has_redaction();
        match s.save(to) {
            Ok(_) => {
                let (w, h) = (s.picture().width, s.picture().height);
                let marker = notice_marker();
                let first = marker.as_ref().is_some_and(|m| !m.exists());
                let mut text = if first { FIRST_SAVE_NOTE } else { "Saved." }.to_string();
                if first && redacted {
                    text.push_str(CLIPBOARD_NOTE);
                }
                if let (true, Some(m)) = (first, marker) {
                    if let Some(dir) = m.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(m, b"");
                }
                eprintln!("{} saved {w}x{h}", stamp());
                self.banner(text, false);
                true
            }
            Err(e) => {
                self.banner(e.to_string(), true);
                false
            }
        }
    }

    fn cmd(&mut self, cmd: Cmd) -> Task<Message> {
        match cmd {
            Cmd::Copy => self.copy_task(),
            Cmd::Paste => {
                cosmic::iced::clipboard::read().map(|t| cosmic::Action::App(Message::Pasted(t)))
            }
            Cmd::Save => {
                if self.save(None) {
                    return self.copy_task();
                }
                Task::none()
            }
            Cmd::SaveAs => {
                let path = self
                    .session
                    .as_ref()
                    .map(|s| s.path.display().to_string())
                    .unwrap_or_default();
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
                s.background = if cosmic::theme::is_dark() {
                    [0x1b, 0x1b, 0x1b]
                } else {
                    [0xd8, 0xd8, 0xd8]
                };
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
            narrow: false,
            style_open: false,
            trace: std::env::var_os("ASTROGRAPH_EDITOR_TRACE").is_some(),
        };
        (app, Task::none())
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
                        Input::Release(p, _) => s.release(p.x, p.y, m),
                        Input::Wheel(p, lines) => s.wheel(p.x, p.y, lines),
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
            Message::Save => task = self.cmd(Cmd::Save),
            Message::SaveAsOpen => task = self.cmd(Cmd::SaveAs),
            Message::SaveAsText(t) => self.dialog = Some(Dialog::SaveAs(t)),
            Message::SaveAsConfirm => {
                if let Some(Dialog::SaveAs(path)) = self.dialog.take()
                    && !path.trim().is_empty()
                {
                    if self.save(Some(PathBuf::from(path.trim()))) {
                        task = self.copy_task();
                    } else if let Some(s) = &self.session {
                        self.dialog = Some(Dialog::SaveAs(s.path.display().to_string()));
                    }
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
            Message::Copied(Ok(())) => self.banner("Copied.", false),
            Message::Copied(Err(e)) => {
                eprintln!("{} copy failed: {e}", stamp());
                self.banner("The picture could not be copied to the clipboard.", true);
            }
            Message::CloseRequested => {
                if let Some(s) = &mut self.session {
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
                if self.save(None) {
                    task = self.quit();
                }
            }
            Message::CloseDiscard => task = self.quit(),
            Message::DialogCancel => self.dialog = None,
            Message::DismissBanner => self.banner = None,
            Message::ToggleStyle => self.style_open = !self.style_open,
        }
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
