//! The thumbnail thread: its own connection to the compositor, the stacks on each screen, the pins, and the drag
//! that starts from a card. It lives while there is a card or a pin and ends when the last one is gone, so an idle
//! service holds none of it.

use std::os::fd::{AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::protocol::{
    wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, EventQueue, Proxy, QueueHandle};

use super::actions;
use super::drag::{self, Outcome, Payload};
use super::image::{decode_png, resize};
use super::layout::{CARD_H, CARD_W, picture_rect};
use super::paint::Picture;
use super::screen::{Card, Screen};
use super::state::Effect;
use super::{Cmd, NewShot, Shared};
use crate::clipboard::ClipboardSink;
use crate::geometry::Point;
use crate::overlay::buffers::Ring;
use crate::overlay::cursor::{Fallback, Kind};
use crate::overlay::state::{Input, State};
use crate::overlay::text::Text;
use crate::overlay::theme::Theme;
use crate::pin::window::PinWindow;
use crate::select::Key;

/// What the thread needs from the service.
pub struct Config {
    pub clipboard: Arc<dyn ClipboardSink>,
    /// `$XDG_CONFIG_HOME`, for the theme.
    pub config_home: PathBuf,
    /// `$XDG_DATA_HOME`, for the trash.
    pub data_home: PathBuf,
}

/// How long a performed drop may wait for the app to say it has the data.
const DROP_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

fn log(message: &str) {
    crate::log!("thumbnail: {message}");
}

#[derive(Clone, PartialEq)]
enum Focus {
    Thumbs(String),
    Pin(usize),
}

struct ActiveDrag {
    payload: Arc<Payload>,
    source: WlDataSource,
    icon: WlSurface,
    ring: Ring,
    screen: String,
    card: u32,
    /// When the drop was performed, once it was; the card has been dismissed by then.
    performed: Option<Instant>,
}

struct Shell {
    config: Config,
    _conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    theme: Theme,
    text: Text,
    fallback: Option<Fallback>,
    data_device: Option<WlDataDevice>,
    t0: Instant,
    next_id: usize,
    hidden: bool,
    screens: Vec<Screen>,
    pins: Vec<PinWindow>,
    drags: Vec<ActiveDrag>,
    focus: Option<Focus>,
    keyboard: Option<ObjectId>,
    cursor_serial: u32,
    press_serial: u32,
    /// The pointer's last position on the surface it is over.
    pointer: Point,
    shared: Arc<Shared>,
    /// Something could not be drawn because the compositor held the buffers.
    retry: bool,
}

/// Runs until nothing is left to show. `shared.handle` is cleared before returning, so the next card starts a new
/// thread.
pub(super) fn run(config: Config, rx: Receiver<Cmd>, bell: Arc<OwnedFd>, shared: Arc<Shared>) {
    let mut shell = match Shell::connect(config, shared.clone()) {
        Ok(s) => s,
        Err(e) => {
            log(&format!("cannot start: {e}"));
            finish_without(&rx, &shared);
            return;
        }
    };
    shell.main(&rx, &bell);
    shell.shutdown();
}

/// Ends a thread that never got going: whatever was queued is dropped and counted as gone.
fn finish_without(rx: &Receiver<Cmd>, shared: &Shared) {
    let mut handle = shared.handle.lock().unwrap();
    while let Ok(cmd) = rx.try_recv() {
        match cmd {
            Cmd::Add(_) => {
                shared
                    .cards
                    .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
            }
            Cmd::Hide(ack) => {
                let _ = ack.send(());
            }
            Cmd::Show => {}
        }
    }
    *handle = None;
}

impl Shell {
    fn connect(config: Config, shared: Arc<Shared>) -> Result<Shell, String> {
        let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut state = State {
            use_cursor_shape: true,
            ..State::default()
        };
        for _ in 0..3 {
            queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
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
                return Err(format!("the compositor does not offer {name}"));
            }
        }
        let theme = Theme::load(&config.config_home);
        let text = Text::load(theme.font_family.as_deref())?;
        let fallback = Fallback::load(&conn, &state, &qh);
        let data_device = match (&state.data_manager, &state.seat) {
            (Some(m), Some(seat)) => Some(m.get_data_device(seat, &qh, ())),
            _ => None,
        };
        Ok(Shell {
            config,
            _conn: conn,
            queue,
            qh,
            state,
            theme,
            text,
            fallback,
            data_device,
            t0: Instant::now(),
            next_id: 0,
            hidden: false,
            screens: Vec::new(),
            pins: Vec::new(),
            drags: Vec::new(),
            focus: None,
            keyboard: None,
            cursor_serial: 0,
            press_serial: 0,
            pointer: Point::default(),
            shared,
            retry: false,
        })
    }

    fn now(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }

    fn main(&mut self, rx: &Receiver<Cmd>, bell: &OwnedFd) {
        loop {
            while let Ok(cmd) = rx.try_recv() {
                self.command(cmd);
            }
            self.handle_input();
            self.update();
            if self.screens.is_empty() && self.pins.is_empty() {
                // Leave only if nothing arrived meanwhile: the handle is cleared under the lock the senders use.
                let mut handle = self.shared.handle.lock().unwrap();
                match rx.try_recv() {
                    Ok(cmd) => {
                        drop(handle);
                        self.command(cmd);
                        continue;
                    }
                    Err(_) => {
                        *handle = None;
                        return;
                    }
                }
            }
            let wait = self.wait_ms();
            if let Err(e) = self.turn(wait, bell) {
                log(&format!("connection lost: {e}"));
                self.fail_all();
                *self.shared.handle.lock().unwrap() = None;
                return;
            }
        }
    }

    /// How long to sleep: until the next thing that moves or expires, or until something arrives.
    fn wait_ms(&self) -> i32 {
        let now = self.now();
        let mut wake: Option<u64> = None;
        let mut sooner = |ms: u64| wake = Some(wake.map_or(ms, |w| w.min(ms)));
        if !self.hidden {
            for s in &self.screens {
                if let Some(ms) = s.stack.next_wake(now) {
                    sooner(ms);
                }
            }
        }
        if self.retry || self.pins.iter().any(|p| p.dirty) {
            sooner(16);
        }
        if !self.drags.is_empty() {
            sooner(50);
        }
        wake.map_or(-1, |ms| ms.clamp(1, 60_000) as i32)
    }

    fn turn(&mut self, timeout_ms: i32, bell: &OwnedFd) -> Result<(), String> {
        let conn_err = |e: &dyn std::fmt::Display| e.to_string();
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|e| conn_err(&e))?;
        match self.queue.flush() {
            Ok(()) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(conn_err(&e)),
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
                fd: bell.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout_ms) };
        if ready > 0 && fds[0].revents != 0 {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(conn_err(&e)),
            }
        } else {
            drop(guard);
        }
        if fds[1].revents != 0 {
            let mut buf = [0u8; 8];
            unsafe { libc::read(bell.as_raw_fd(), buf.as_mut_ptr().cast(), 8) };
        }
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|e| conn_err(&e))?;
        Ok(())
    }

    /// Sends our requests and waits until the compositor has handled them.
    fn settle(&mut self) {
        if self.queue.roundtrip(&mut self.state).is_err() {
            log("the compositor did not answer a round trip");
        }
    }

    fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Add(shot) => self.add(shot),
            Cmd::Hide(ack) => {
                self.hidden = true;
                for s in &mut self.screens {
                    s.hide(&mut self.state);
                }
                self.settle();
                let _ = ack.send(());
            }
            Cmd::Show => {
                self.hidden = false;
                let now = self.now();
                for s in &mut self.screens {
                    s.stack.restart_timers(now);
                }
            }
        }
    }

    fn lose_card(&self) {
        self.shared
            .cards
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }

    fn output_for(&self, name: &str) -> Option<wayland_client::protocol::wl_output::WlOutput> {
        self.state
            .outputs
            .iter()
            .find(|o| o.name.as_deref() == Some(name))
            .or(self.state.outputs.first())
            .map(|o| o.wl.clone())
    }

    fn add(&mut self, shot: NewShot) {
        let begun = Instant::now();
        let decoded = std::fs::read(&shot.file)
            .map_err(|e| format!("read: {:?}", e.kind()))
            .and_then(|b| decode_png(&b));
        let image = match decoded {
            Ok(i) => i,
            Err(e) => {
                log(&format!("no thumbnail: {e}"));
                self.lose_card();
                return;
            }
        };
        let scale = shot.scale.max(1.0);
        let logical = (image.w as f64 / scale, image.h as f64 / scale);
        let place = picture_rect(
            crate::geometry::Rect::new(0.0, 0.0, CARD_W, CARD_H),
            logical.0,
            logical.1,
        );
        let pixels = resize(
            &image,
            (place.w * scale).round().max(1.0) as usize,
            (place.h * scale).round().max(1.0) as usize,
        );
        drop(image);
        let at = match self.screens.iter().position(|s| s.name == shot.screen) {
            Some(i) => i,
            None => {
                self.screens
                    .push(Screen::new(&shot.screen, scale, shot.logical));
                self.screens.len() - 1
            }
        };
        let now = self.now();
        let screen = &mut self.screens[at];
        screen.scale = scale;
        screen.logical = shot.logical;
        let (id, evicted) = screen.stack.add(now);
        for old in evicted {
            screen.cards.remove(&old);
            self.shared
                .cards
                .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        }
        screen.cards.insert(
            id,
            Card {
                file: shot.file,
                picture: Picture { logical, pixels },
            },
        );
        log(&format!(
            "card ready in {} ms, {} on screen",
            begun.elapsed().as_millis(),
            screen.cards.len()
        ));
    }

    fn handle_input(&mut self) {
        for input in std::mem::take(&mut self.state.inbox) {
            let now = self.now();
            match input {
                Input::Enter {
                    surface,
                    x,
                    y,
                    serial,
                } => {
                    self.cursor_serial = serial;
                    self.focus = self.focus_of(&surface);
                    if let Some(Focus::Thumbs(name)) = &self.focus
                        && let Some(s) = self.screens.iter_mut().find(|s| &s.name == name)
                    {
                        s.want_keyboard(true);
                    }
                    self.set_cursor(Kind::Arrow);
                    self.motion(now, now, Point::new(x, y));
                }
                Input::Leave => {
                    if let Some(Focus::Thumbs(name)) = self.focus.take()
                        && let Some(s) = self.screens.iter_mut().find(|s| s.name == name)
                    {
                        s.stack.pointer_leave(now);
                        s.want_keyboard(false);
                    }
                    self.focus = None;
                }
                Input::Motion { x, y, time } => self.motion(now, u64::from(time), Point::new(x, y)),
                Input::Button {
                    pressed,
                    serial,
                    time,
                } => {
                    if pressed {
                        self.press_serial = serial;
                    }
                    self.button(now, u64::from(time), pressed);
                }
                Input::Scroll { dy } => self.scroll(dy),
                Input::KeyboardEnter { surface } => self.keyboard = Some(surface),
                Input::KeyboardLeave => self.keyboard = None,
                Input::Key {
                    key: Some(Key::Escape),
                    pressed: true,
                    ..
                } => self.escape(now),
                _ => {}
            }
        }
    }

    fn focus_of(&self, surface: &ObjectId) -> Option<Focus> {
        if let Some(s) = self
            .screens
            .iter()
            .find(|s| s.surface_id().as_ref() == Some(surface))
        {
            return Some(Focus::Thumbs(s.name.clone()));
        }
        self.pins
            .iter()
            .find(|p| &p.surface_id() == surface)
            .map(|p| Focus::Pin(p.id))
    }

    fn set_cursor(&mut self, kind: Kind) {
        if self
            .state
            .set_cursor_shape(self.cursor_serial, kind.shape())
        {
            return;
        }
        if let (Some(fallback), Some(pointer)) = (&mut self.fallback, &self.state.pointer) {
            fallback.apply(pointer, self.cursor_serial, kind);
        }
    }

    fn motion(&mut self, now: u64, at: u64, p: Point) {
        self.pointer = p;
        match self.focus.clone() {
            Some(Focus::Thumbs(name)) => {
                let effects = match self.screens.iter_mut().find(|s| s.name == name) {
                    Some(s) => s.stack.pointer_move(now, at, p),
                    None => return,
                };
                self.apply(&name, effects);
            }
            Some(Focus::Pin(id)) => {
                if let Some(pin) = self.pins.iter_mut().find(|w| w.id == id)
                    && let (Some(grab), Some(model)) = (pin.grab, pin.pin.as_mut())
                {
                    model.drag(grab, p);
                    pin.dirty = true;
                }
            }
            None => {}
        }
    }

    fn button(&mut self, now: u64, at: u64, pressed: bool) {
        match self.focus.clone() {
            Some(Focus::Thumbs(name)) => {
                let p = self.pointer;
                let effects = match self.screens.iter_mut().find(|s| s.name == name) {
                    Some(s) if pressed => {
                        s.stack.press(now, at, p);
                        Vec::new()
                    }
                    Some(s) => s.stack.release(now, p),
                    None => return,
                };
                self.apply(&name, effects);
            }
            Some(Focus::Pin(id)) => {
                let p = self.pointer;
                let Some(i) = self.pins.iter().position(|w| w.id == id) else {
                    return;
                };
                if !pressed {
                    self.pins[i].grab = None;
                    return;
                }
                let w = &mut self.pins[i];
                let Some(model) = w.pin.as_ref() else { return };
                if !model.contains(p) {
                    return;
                }
                if w.double.press(now, p) {
                    self.close_pin(id);
                    return;
                }
                w.grab = Some(Point::new(p.x - model.pos.x, p.y - model.pos.y));
            }
            None => {}
        }
    }

    fn scroll(&mut self, dy: f64) {
        let Some(Focus::Pin(id)) = self.focus.clone() else {
            return;
        };
        let p = self.pointer;
        if let Some(w) = self.pins.iter_mut().find(|w| w.id == id)
            && let Some(model) = w.pin.as_mut()
            && model.contains(p)
        {
            // One wheel notch reports 15; scrolling up (negative) enlarges.
            model.zoom(-dy / 15.0, p);
            w.dirty = true;
        }
    }

    fn escape(&mut self, now: u64) {
        // A hovered card goes first.
        for s in &mut self.screens {
            if s.stack.escape(now) {
                return;
            }
        }
        let keyboard = self.keyboard.clone();
        let target = self
            .pins
            .iter()
            .find(|p| Some(p.surface_id()) == keyboard)
            .or_else(|| match &self.focus {
                Some(Focus::Pin(id)) => self.pins.iter().find(|p| p.id == *id),
                _ => None,
            })
            .map(|p| p.id);
        if let Some(id) = target {
            self.close_pin(id);
        }
    }

    fn close_pin(&mut self, id: usize) {
        if let Some(i) = self.pins.iter().position(|p| p.id == id) {
            let pin = self.pins.remove(i);
            pin.close(&mut self.state);
            if self.focus == Some(Focus::Pin(id)) {
                self.focus = None;
            }
            log("pin closed");
        }
    }

    fn apply(&mut self, screen: &str, effects: Vec<Effect>) {
        for effect in effects {
            let file_of = |shell: &Shell, id: u32| {
                shell
                    .screens
                    .iter()
                    .find(|s| s.name == screen)
                    .and_then(|s| s.cards.get(&id))
                    .map(|c| c.file.clone())
            };
            match effect {
                Effect::Open(id) => {
                    if let Some(file) = file_of(self, id) {
                        match actions::open_in_editor(&file) {
                            Ok(()) => log("editor started"),
                            Err(e) => log(&format!("the editor did not start: {:?}", e.kind())),
                        }
                    }
                }
                Effect::Copy(id) => {
                    if let Some(file) = file_of(self, id) {
                        let clipboard = self.config.clipboard.clone();
                        // The clipboard answers only once the compositor has the picture; not on this thread.
                        std::thread::spawn(move || match std::fs::read(&file) {
                            Ok(bytes) => match clipboard.set_png(Arc::new(bytes)) {
                                Ok(()) => log("copied"),
                                Err(e) => log(&format!("copy failed: {e}")),
                            },
                            Err(e) => log(&format!("copy failed: {:?}", e.kind())),
                        });
                    }
                }
                Effect::Delete(id) => {
                    if let Some(file) = file_of(self, id) {
                        let when = chrono::Local::now().naive_local();
                        match actions::move_to_trash(&file, &self.config.data_home, &when) {
                            Ok(_) => log("moved to the trash"),
                            Err(e) => log(&format!("could not trash: {:?}", e.kind())),
                        }
                    }
                }
                Effect::Pin(id) => {
                    if let Some(file) = file_of(self, id) {
                        let (scale, name) = self
                            .screens
                            .iter()
                            .find(|s| s.name == screen)
                            .map(|s| (s.scale, s.name.clone()))
                            .unwrap_or((1.0, screen.to_owned()));
                        self.pin(&file, &name, scale);
                    }
                }
                Effect::Drag(id) => self.start_drag(screen, id),
                Effect::Gone(id) => {
                    if let Some(s) = self.screens.iter_mut().find(|s| s.name == screen) {
                        s.cards.remove(&id);
                    }
                    self.lose_card();
                }
            }
        }
    }

    fn pin(&mut self, file: &std::path::Path, screen: &str, scale: f64) {
        let image = match std::fs::read(file)
            .map_err(|e| format!("read: {:?}", e.kind()))
            .and_then(|b| decode_png(&b))
        {
            Ok(i) => i,
            Err(e) => {
                log(&format!("cannot pin: {e}"));
                return;
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        let output = self.output_for(screen);
        match PinWindow::create(
            &mut self.state,
            &self.qh,
            id,
            screen,
            output.as_ref(),
            scale,
            image,
        ) {
            Ok(w) => {
                self.pins.push(w);
                log("pinned");
            }
            Err(e) => log(&format!("cannot pin: {e}")),
        }
    }

    fn start_drag(&mut self, screen: &str, id: u32) {
        let Some(s) = self.screens.iter().find(|s| s.name == screen) else {
            return;
        };
        let (Some(card), Some(origin)) = (s.cards.get(&id), s.surface()) else {
            return;
        };
        let (Some(device), Some(manager), Some(shm), Some(compositor)) = (
            &self.data_device,
            &self.state.data_manager,
            &self.state.shm,
            &self.state.compositor,
        ) else {
            log("dragging needs wl_data_device_manager, which the compositor lacks");
            return;
        };
        // The icon is the picture at its logical size, so it looks the same on any screen.
        let icon_image = resize(
            &card.picture.pixels,
            (card.picture.pixels.w as f64 / s.scale).round().max(1.0) as usize,
            (card.picture.pixels.h as f64 / s.scale).round().max(1.0) as usize,
        );
        let Ok(mut ring) = Ring::new(shm, &self.qh, icon_image.w * icon_image.h * 4, 1) else {
            return;
        };
        let payload = Payload::new(card.file.clone());
        let source = manager.create_data_source(&self.qh, payload.clone());
        source.offer(drag::URI_LIST.into());
        source.offer(drag::PNG.into());
        if source.version() >= 3 {
            source.set_actions(DndAction::Copy);
        }
        let icon = compositor.create_surface(&self.qh, ());
        device.start_drag(Some(&source), origin, Some(&icon), self.press_serial);
        if let Some(slot) = ring.acquire(&self.qh, icon_image.w as i32, icon_image.h as i32) {
            ring.pixels(slot, icon_image.w as i32, icon_image.h as i32)
                .copy_from_slice(&icon_image.bgra);
            icon.attach(Some(ring.take_buffer(slot)), 0, 0);
            icon.damage_buffer(0, 0, icon_image.w as i32, icon_image.h as i32);
            icon.commit();
        }
        log("drag started");
        self.drags.push(ActiveDrag {
            payload,
            source,
            icon,
            ring,
            screen: screen.to_owned(),
            card: id,
            performed: None,
        });
    }

    /// Ends drags the compositor has finished with, opens and closes surfaces, ticks the stacks and draws.
    fn update(&mut self) {
        let now = self.now();
        let mut i = 0;
        while i < self.drags.len() {
            let how = self.drags[i].payload.outcome();
            if how == Outcome::Performed && self.drags[i].performed.is_none() {
                // The card has done its job; the transfer goes on until the app says it has the data.
                self.drags[i].performed = Some(Instant::now());
                let (screen, card) = (self.drags[i].screen.clone(), self.drags[i].card);
                if let Some(s) = self.screens.iter_mut().find(|s| s.name == screen) {
                    s.stack.dismiss(card, now);
                }
                log("drop performed");
            }
            let stuck = self.drags[i]
                .performed
                .is_some_and(|t| t.elapsed() > DROP_LIMIT);
            if matches!(how, Outcome::Running | Outcome::Performed) && !stuck {
                i += 1;
                continue;
            }
            let d = self.drags.remove(i);
            log(match how {
                Outcome::Dropped => "drag finished",
                Outcome::Canceled => "drag canceled",
                _ => "drag abandoned",
            });
            if how == Outcome::Canceled
                && d.performed.is_none()
                && let Some(s) = self.screens.iter_mut().find(|s| s.name == d.screen)
            {
                s.stack.restart_timers(now);
            }
            d.source.destroy();
            d.icon.destroy();
            d.ring.destroy();
        }
        let mut gone = Vec::new();
        for s in &mut self.screens {
            for effect in s.stack.tick(now) {
                if let Effect::Gone(id) = effect {
                    s.cards.remove(&id);
                    gone.push(());
                }
            }
        }
        for _ in gone {
            self.lose_card();
        }
        if !self.hidden {
            for k in 0..self.screens.len() {
                if self.screens[k].closed(&self.state) {
                    self.screens[k].hide(&mut self.state);
                }
                if !self.screens[k].stack.is_empty() && !self.screens[k].is_shown() {
                    let id = self.next_id;
                    self.next_id += 1;
                    let output = self.output_for(&self.screens[k].name.clone());
                    if let Err(e) =
                        self.screens[k].show(&mut self.state, &self.qh, id, output.as_ref())
                    {
                        log(&format!("cannot show: {e}"));
                    }
                }
            }
        }
        self.retry = false;
        if !self.hidden {
            for s in &mut self.screens {
                if !s.draw(&self.state, &self.qh, now, &self.theme, &self.text) {
                    self.retry = true;
                }
            }
        }
        for s in &mut self.screens {
            if s.stack.is_empty() {
                s.hide(&mut self.state);
            }
        }
        self.screens.retain(|s| !s.stack.is_empty());
        for k in 0..self.pins.len() {
            self.pins[k].configured(&self.state, &self.qh);
            if !self.pins[k].draw(&self.state, &self.qh, &self.theme) {
                self.retry = true;
            }
        }
        let closed: Vec<usize> = self
            .pins
            .iter()
            .filter(|p| p.closed(&self.state))
            .map(|p| p.id)
            .collect();
        for id in closed {
            self.close_pin(id);
        }
    }

    /// The connection went away: nothing on screen is ours any more.
    fn fail_all(&mut self) {
        for s in &self.screens {
            for _ in &s.cards {
                self.lose_card();
            }
        }
        self.screens.clear();
        self.pins.clear();
    }

    /// Takes everything off the screen before the connection closes.
    fn shutdown(&mut self) {
        for s in &mut self.screens {
            s.hide(&mut self.state);
        }
        for p in std::mem::take(&mut self.pins) {
            p.close(&mut self.state);
        }
        let _ = self.queue.roundtrip(&mut self.state);
        log("thumbnail thread ended");
    }
}
