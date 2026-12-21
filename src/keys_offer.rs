//! The offer to set up Super+Shift+S and Print Screen. It is made once: by a desktop notification when the
//! service starts, or by the line above the toolbar when a selection opens, whichever the user answers first.
//! Both write the same `keys_offer_answered` setting.
//!
//! COSMIC's notification popup draws no buttons: a click on the card runs its first action. So the card's first
//! action is `default`, which opens a selection where the line with its real Set up and Not now buttons asks.
//! Only the buttons of daemons that draw them (`set-up`, `not-now`) and the user's own dismissal answer.

use crate::keys;
use crate::overlay::bar_layout::OFFER_UNDO;
use crate::settings::{self, Settings};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Set to anything to keep the service from offering the keys by notification, for tests and check scripts.
pub const NO_OFFER: &str = "ASTROGRAPH_NO_KEYS_OFFER";

const SUMMARY: &str = "Use Super+Shift+S and Print Screen for screenshots?";
const DEFAULT: &str = "default";
const SET_UP: &str = "set-up";
const NOT_NOW: &str = "not-now";
/// The login session's notification daemon can start after the service.
const TRIES: u32 = 6;
const EVERY: Duration = Duration::from_secs(10);
/// `NotificationClosed` reason for a card the user dismissed.
const DISMISSED_BY_USER: u32 = 2;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// What the user did with the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    SetUp,
    NotNow,
    /// Clicked the card itself: open a selection, where the line asks.
    Open,
    /// The card went away without an answer (expired, closed by a call, the bus ended).
    Unanswered,
}

/// Which bus carries the notifications.
#[derive(Clone, Debug)]
pub enum Address {
    Session,
    /// A direct connection to a daemon at this address, for tests.
    Peer(String),
}

/// Whether the offer is still due: not answered yet, and the keys are not already set up.
pub fn due(settings: &Settings, set_up: bool) -> bool {
    !settings.keys_offer_answered && !set_up
}

/// Records that the offer was answered, in either place.
pub fn mark_answered(settings_path: &Path) {
    if let Err(e) = settings::update(settings_path, |s| s.keys_offer_answered = true) {
        crate::log!("settings were not saved: {:?}", e.kind());
    }
}

/// The offer's card on the bus and what is known about it.
pub struct Offer {
    bus: Address,
    /// Where the id of the posted card is kept, so a later run replaces it instead of adding another.
    card_file: Option<PathBuf>,
    /// The card that is on screen from this run.
    pending: Mutex<Option<u32>>,
    /// A selection is showing the line, so the card must not ask as well.
    line_showing: AtomicBool,
}

impl Offer {
    pub fn new(bus: Address, card_file: Option<PathBuf>) -> Offer {
        Offer {
            bus,
            card_file,
            pending: Mutex::new(None),
            line_showing: AtomicBool::new(false),
        }
    }

    /// The service's offer, on the session bus.
    pub fn service() -> &'static Offer {
        static SERVICE_OFFER: OnceLock<Offer> = OnceLock::new();
        SERVICE_OFFER.get_or_init(|| {
            let card_file = if std::env::var_os(NO_OFFER).is_some() {
                None
            } else {
                crate::log::state_dir().map(|d| d.join("keys-offer-card"))
            };
            Offer::new(Address::Session, card_file)
        })
    }

    /// Tells the offer whether a selection is showing the first-run line.
    pub fn line_shown(&self, shown: bool) {
        self.line_showing.store(shown, Ordering::SeqCst);
    }

    /// The user answered in the selection: record it and take the card away.
    pub fn answered_in_selection(&self, settings_path: &Path) {
        mark_answered(settings_path);
        let _ = self.close_card();
    }

    fn saved_card(&self) -> u32 {
        self.card_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0)
    }

    fn save_card(&self, id: u32) {
        if let Some(file) = &self.card_file {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(file, id.to_string()) {
                crate::log!("keys offer: card id not saved: {:?}", e.kind());
            }
        }
    }

    fn forget_card(&self) {
        if let Some(file) = &self.card_file {
            let _ = std::fs::remove_file(file);
        }
    }

    /// Closes this run's card, or the one a run before it left. The returned channel gets a message once the
    /// daemon has been told; callers that must not wait drop it.
    pub fn close_card(&self) -> Receiver<()> {
        let (done, wait) = mpsc::channel();
        let id = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .unwrap_or_else(|| self.saved_card());
        self.forget_card();
        if id == 0 {
            let _ = done.send(());
            return wait;
        }
        let bus = self.bus.clone();
        let spawned = std::thread::Builder::new()
            .name("keys-offer-close".into())
            .spawn(move || {
                if let Err(e) = close(&bus, id) {
                    crate::log!("keys offer: card not closed: {e}");
                }
                let _ = done.send(());
            });
        if let Err(e) = spawned {
            crate::log!("keys offer: no thread: {e}");
        }
        wait
    }

    /// Asks once if the offer is due and no selection shows the line, and acts on the answer. `ask` puts the
    /// question to the user and waits; `install` sets the keys up and returns the lines to tell the user;
    /// `open` opens a selection. Returns whether the question was put to the user.
    pub fn offer_with(
        &self,
        settings_path: &Path,
        set_up: &dyn Fn() -> bool,
        ask: impl FnOnce() -> Result<Answer, String>,
        install: impl FnOnce() -> Vec<String>,
        open: impl FnOnce(),
        tell: impl FnOnce(&[String]),
    ) -> Result<bool, String> {
        let due_now = || due(&Settings::load(settings_path).settings, set_up());
        if self.line_showing.load(Ordering::SeqCst) || !due_now() {
            return Ok(false);
        }
        let answer = ask()?;
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // The answer may have come from the selection while the card was up: then there is nothing left to do.
        if !due_now() {
            return Ok(true);
        }
        match answer {
            Answer::SetUp => {
                mark_answered(settings_path);
                self.forget_card();
                tell(&install());
            }
            Answer::NotNow => {
                mark_answered(settings_path);
                self.forget_card();
            }
            Answer::Open => open(),
            Answer::Unanswered => {}
        }
        Ok(true)
    }

    /// [`offer_with`](Offer::offer_with) with the real card.
    pub fn offer_once(
        &self,
        settings_path: &Path,
        set_up: &dyn Fn() -> bool,
        install: impl FnOnce() -> Vec<String>,
        open: impl FnOnce(),
    ) -> Result<bool, String> {
        self.offer_with(
            settings_path,
            set_up,
            || self.ask(),
            install,
            open,
            |lines| {
                if let Err(e) = self.say(&lines.join("\n")) {
                    crate::log!("keys offer: could not show the result: {e}");
                }
            },
        )
    }

    fn connect(&self) -> Result<zbus::blocking::Connection, String> {
        use zbus::blocking::{Connection, connection::Builder};
        match &self.bus {
            Address::Session => Connection::session().map_err(text),
            Address::Peer(a) => Builder::address(a.as_str())
                .and_then(|b| b.p2p().build())
                .map_err(text),
        }
    }

    fn proxy(
        &self,
    ) -> Result<(zbus::blocking::Connection, zbus::blocking::Proxy<'static>), String> {
        let conn = self.connect()?;
        let proxy = zbus::blocking::Proxy::new(&conn, SERVICE, PATH, SERVICE).map_err(text)?;
        Ok((conn, proxy))
    }

    /// Posts the card and waits until the user acts on it or it goes away. A card that expires moves to the
    /// notification center, where its actions still arrive.
    fn ask(&self) -> Result<Answer, String> {
        use std::collections::HashMap;
        use zbus::zvariant::Value;
        let (_conn, proxy) = self.proxy()?;
        // Subscribed before posting, so an instant answer is not missed.
        let signals = proxy.receive_all_signals().map_err(text)?;
        let hints: HashMap<&str, Value> = HashMap::new();
        let id: u32 = proxy
            .call(
                "Notify",
                &(
                    "Astrograph",
                    self.saved_card(),
                    "camera-photo-symbolic",
                    SUMMARY,
                    format!("Click to choose. {OFFER_UNDO}"),
                    vec![DEFAULT, "", SET_UP, "Set up", NOT_NOW, "Not now"],
                    hints,
                    -1i32,
                ),
            )
            .map_err(text)?;
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
        self.save_card(id);
        crate::log!("keys offer: asked");
        for msg in signals {
            let header = msg.header();
            match header.member().map(|m| m.as_str()) {
                Some("ActionInvoked") => {
                    let Ok((nid, action)) = msg.body().deserialize::<(u32, String)>() else {
                        continue;
                    };
                    if nid != id {
                        continue;
                    }
                    return Ok(match action.as_str() {
                        SET_UP => Answer::SetUp,
                        NOT_NOW => Answer::NotNow,
                        DEFAULT => Answer::Open,
                        _ => Answer::Unanswered,
                    });
                }
                Some("NotificationClosed") => {
                    let Ok((nid, reason)) = msg.body().deserialize::<(u32, u32)>() else {
                        continue;
                    };
                    if nid == id {
                        return Ok(if reason == DISMISSED_BY_USER {
                            Answer::NotNow
                        } else {
                            Answer::Unanswered
                        });
                    }
                }
                _ => {}
            }
        }
        Ok(Answer::Unanswered)
    }

    /// Shows a plain message with no buttons.
    fn say(&self, body: &str) -> Result<(), String> {
        use std::collections::HashMap;
        use zbus::zvariant::Value;
        let (_conn, proxy) = self.proxy()?;
        let hints: HashMap<&str, Value> = HashMap::new();
        let actions: Vec<&str> = Vec::new();
        proxy
            .call::<_, _, u32>(
                "Notify",
                &(
                    "Astrograph",
                    0u32,
                    "camera-photo-symbolic",
                    "Astrograph keys",
                    body,
                    actions,
                    hints,
                    10_000i32,
                ),
            )
            .map(|_| ())
            .map_err(text)
    }
}

fn close(bus: &Address, id: u32) -> Result<(), String> {
    let offer = Offer::new(bus.clone(), None);
    let (_conn, proxy) = offer.proxy()?;
    proxy
        .call::<_, _, ()>("CloseNotification", &(id,))
        .map_err(text)
}

/// A short word for the log. The error's own text can carry the bus address, which is a path.
fn text(e: zbus::Error) -> String {
    match e {
        zbus::Error::InputOutput(io) => format!("io {:?}", io.kind()),
        zbus::Error::MethodError(name, _, _) => format!("method error {}", name.as_str()),
        _ => "other error".into(),
    }
}

/// Opens a selection by running this program's `region` command against the service.
fn open_selection() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    match std::process::Command::new(exe).arg("region").spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => crate::log!("keys offer: no selection opened: {:?}", e.kind()),
    }
}

/// Offers the keys by notification from a thread of its own, retrying while the notification daemon is not up
/// yet. Does nothing when notifications for it are off or the offer is no longer due.
pub fn offer_in_background(settings_path: PathBuf) {
    if std::env::var_os(NO_OFFER).is_some() {
        return;
    }
    let Ok(setup) = keys::Setup::from_env() else {
        return;
    };
    if !due(
        &Settings::load(&settings_path).settings,
        keys::is_set_up(&setup),
    ) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("keys-offer".into())
        .spawn(move || {
            for _ in 0..TRIES {
                std::thread::sleep(EVERY);
                let Ok(setup) = keys::Setup::from_env() else {
                    return;
                };
                let result = Offer::service().offer_once(
                    &settings_path,
                    &|| keys::is_set_up(&setup),
                    || crate::overlay::keys_answer(keys::install(&setup, false, false)),
                    open_selection,
                );
                match result {
                    Ok(_) => return,
                    Err(e) => crate::log!("keys offer: not shown yet: {e}"),
                }
            }
        });
    if let Err(e) = spawned {
        crate::log!("keys offer: no thread: {e}");
    }
}

#[cfg(test)]
mod tests;
