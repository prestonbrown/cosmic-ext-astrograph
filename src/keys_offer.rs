//! The offer to set up Super+Shift+S and Print Screen. It is made once: by a desktop notification when the
//! service starts, or by the line above the toolbar when a selection opens, whichever comes first. Both write
//! the same `keys_offer_answered` setting, so the user is asked once in all.

use crate::keys;
use crate::overlay::bar_layout::{OFFER_QUESTION, OFFER_UNDO};
use crate::settings::{self, Settings};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Set to anything to keep the service from offering the keys by notification, for tests and check scripts.
pub const NO_OFFER: &str = "ASTROGRAPH_NO_KEYS_OFFER";

const SET_UP: &str = "set-up";
const NOT_NOW: &str = "not-now";
/// The login session's notification daemon can start after the service.
const TRIES: u32 = 6;
const EVERY: Duration = Duration::from_secs(10);

/// What the user did with the notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    SetUp,
    NotNow,
    /// Closed without choosing.
    Dismissed,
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

/// Asks once, if the offer is still due, and acts on the answer. `ask` shows the question and waits for the
/// answer, or says why it cannot yet; `install` sets the keys up and returns the lines to tell the user.
/// Returns whether the question was put to the user.
pub fn offer_once(
    settings_path: &Path,
    set_up: bool,
    ask: impl FnOnce() -> Result<Answer, String>,
    install: impl FnOnce() -> Vec<String>,
    tell: impl FnOnce(&[String]),
) -> Result<bool, String> {
    if !due(&Settings::load(settings_path).settings, set_up) {
        return Ok(false);
    }
    let answer = ask()?;
    mark_answered(settings_path);
    if answer == Answer::SetUp {
        tell(&install());
    }
    Ok(true)
}

/// Offers the keys by notification from a thread of its own, retrying while the notification daemon is not up
/// yet. Does nothing when notifications are off or the offer is no longer due.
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
                let setup = match keys::Setup::from_env() {
                    Ok(s) => s,
                    Err(_) => return,
                };
                let result = offer_once(
                    &settings_path,
                    keys::is_set_up(&setup),
                    dbus::ask,
                    || crate::overlay::keys_answer(keys::install(&setup, false, false)),
                    |lines| {
                        if let Err(e) = dbus::say(&lines.join("\n")) {
                            crate::log!("keys offer: could not show the result: {e}");
                        }
                    },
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

/// The question and its answer over the session bus.
mod dbus {
    use super::*;
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::Value;

    fn text(e: zbus::Error) -> String {
        match e {
            zbus::Error::InputOutput(io) => format!("io {:?}", io.kind()),
            zbus::Error::MethodError(name, _, _) => format!("method error {}", name.as_str()),
            _ => "other error".into(),
        }
    }

    fn proxy() -> Result<Proxy<'static>, String> {
        let conn = Connection::session().map_err(text)?;
        Proxy::new(
            &conn,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )
        .map_err(text)
    }

    /// Posts the question with its two buttons and waits until the user answers or closes it. A notification
    /// that expires stays in the notification center with its buttons, so it never times out.
    pub fn ask() -> Result<Answer, String> {
        let proxy = proxy()?;
        // Subscribed before posting, so an instant answer is not missed.
        let signals = proxy.receive_all_signals().map_err(text)?;
        let hints: HashMap<&str, Value> = HashMap::new();
        let id: u32 = proxy
            .call(
                "Notify",
                &(
                    "Astrograph",
                    0u32,
                    "camera-photo-symbolic",
                    OFFER_QUESTION,
                    OFFER_UNDO,
                    vec![SET_UP, "Set up", NOT_NOW, "Not now"],
                    hints,
                    0i32,
                ),
            )
            .map_err(text)?;
        crate::log!("keys offer: asked");
        for msg in signals {
            let header = msg.header();
            match header.member().map(|m| m.as_str()) {
                Some("ActionInvoked") => {
                    let Ok((nid, action)) = msg.body().deserialize::<(u32, String)>() else {
                        continue;
                    };
                    if nid == id {
                        return Ok(if action == SET_UP {
                            Answer::SetUp
                        } else {
                            Answer::NotNow
                        });
                    }
                }
                Some("NotificationClosed")
                    if msg
                        .body()
                        .deserialize::<(u32, u32)>()
                        .is_ok_and(|(nid, _)| nid == id) =>
                {
                    return Ok(Answer::Dismissed);
                }
                _ => {}
            }
        }
        Ok(Answer::Dismissed)
    }

    /// Shows a plain message with no buttons.
    pub fn say(body: &str) -> Result<(), String> {
        let hints: HashMap<&str, Value> = HashMap::new();
        let actions: Vec<&str> = Vec::new();
        proxy()?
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn path(dir: &tempfile::TempDir) -> PathBuf {
        dir.path().join("settings.ron")
    }

    fn run(path: &Path, answer: Answer, asked: &Cell<u32>, installed: &Cell<u32>) -> bool {
        offer_once(
            path,
            false,
            || {
                asked.set(asked.get() + 1);
                Ok(answer)
            },
            || {
                installed.set(installed.get() + 1);
                vec!["Done.".into()]
            },
            |_| {},
        )
        .unwrap()
    }

    #[test]
    fn it_is_due_until_answered_or_set_up() {
        let fresh = Settings::default();
        let answered = Settings {
            keys_offer_answered: true,
            ..Settings::default()
        };
        assert!(due(&fresh, false));
        assert!(!due(&answered, false));
        assert!(!due(&fresh, true));
    }

    #[test]
    fn the_notification_asks_once_whatever_the_answer() {
        for answer in [Answer::SetUp, Answer::NotNow, Answer::Dismissed] {
            let dir = tempfile::tempdir().unwrap();
            let (asked, installed) = (Cell::new(0), Cell::new(0));
            assert!(run(&path(&dir), answer, &asked, &installed));
            assert!(!run(&path(&dir), answer, &asked, &installed));
            assert_eq!(asked.get(), 1, "{answer:?}");
        }
    }

    #[test]
    fn only_set_up_installs_the_keys() {
        for (answer, installs) in [
            (Answer::SetUp, 1),
            (Answer::NotNow, 0),
            (Answer::Dismissed, 0),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (asked, installed) = (Cell::new(0), Cell::new(0));
            run(&path(&dir), answer, &asked, &installed);
            assert_eq!(installed.get(), installs, "{answer:?}");
        }
    }

    #[test]
    fn an_answer_given_in_the_selection_stops_the_notification() {
        let dir = tempfile::tempdir().unwrap();
        mark_answered(&path(&dir));
        let (asked, installed) = (Cell::new(0), Cell::new(0));
        assert!(!run(&path(&dir), Answer::SetUp, &asked, &installed));
        assert_eq!(asked.get(), 0);
    }

    #[test]
    fn an_answer_to_the_notification_stops_the_selection_offer() {
        let dir = tempfile::tempdir().unwrap();
        let (asked, installed) = (Cell::new(0), Cell::new(0));
        run(&path(&dir), Answer::NotNow, &asked, &installed);
        let settings = Settings::load(&path(&dir)).settings;
        assert!(!due(&settings, false));
    }

    #[test]
    fn a_daemon_that_is_not_up_yet_leaves_the_offer_due() {
        let dir = tempfile::tempdir().unwrap();
        let got = offer_once(
            &path(&dir),
            false,
            || Err("no daemon".into()),
            Vec::new,
            |_| {},
        );
        assert_eq!(got, Err("no daemon".to_owned()));
        assert!(due(&Settings::load(&path(&dir)).settings, false));
    }

    #[test]
    fn keys_already_set_up_are_not_offered() {
        let dir = tempfile::tempdir().unwrap();
        let asked = Cell::new(0);
        let got = offer_once(
            &path(&dir),
            true,
            || {
                asked.set(1);
                Ok(Answer::SetUp)
            },
            Vec::new,
            |_| {},
        );
        assert_eq!(got, Ok(false));
        assert_eq!(asked.get(), 0);
    }
}
