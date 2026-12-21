//! Desktop notifications for failures (`org.freedesktop.Notifications`).
//!
//! Each message opens its own short-lived connection on a helper thread and closes it afterwards, so the idle
//! service holds no D-Bus state and a notification daemon that hangs blocks nothing but that thread. A failed
//! notification is only logged.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use zbus::blocking::connection::Builder;
use zbus::zvariant::Value;

/// How many notifications may be on their way at once; more are dropped (and logged).
const MAX_IN_FLIGHT: usize = 3;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// A short word for the log. The error's own text can carry the bus address, which is a path.
fn error_code(e: &zbus::Error) -> String {
    match e {
        zbus::Error::InputOutput(io) => format!("io {:?}", io.kind()),
        zbus::Error::Address(_) => "bad bus address".into(),
        zbus::Error::MethodError(name, _, _) => format!("method error {}", name.as_str()),
        zbus::Error::Failure(_) => "failure".into(),
        _ => "other".into(),
    }
}

/// Shows the user a plain sentence. Never blocks the caller.
pub trait Notifier: Send + Sync {
    fn failure(&self, summary: &str, body: &str);
}

/// Sends to the session bus, or to an explicit address for tests.
pub struct DBusNotifier {
    address: Option<(String, bool)>,
    in_flight: Arc<AtomicUsize>,
}

impl DBusNotifier {
    /// The session bus named by `DBUS_SESSION_BUS_ADDRESS`.
    pub fn session() -> Self {
        Self {
            address: None,
            in_flight: Arc::default(),
        }
    }

    /// A direct connection to one peer at `address` (no bus in between).
    pub fn peer(address: &str) -> Self {
        Self {
            address: Some((address.to_owned(), true)),
            in_flight: Arc::default(),
        }
    }
}

fn send(address: &Option<(String, bool)>, summary: &str, body: &str) -> zbus::Result<u32> {
    let builder = match address {
        None => Builder::session()?,
        Some((a, _)) => Builder::address(a.as_str())?,
    };
    let builder = if matches!(address, Some((_, true))) {
        builder.p2p()
    } else {
        builder
    };
    let conn = builder.build()?;
    let hints: HashMap<&str, Value> = HashMap::new();
    let actions: Vec<&str> = Vec::new();
    let reply = conn.call_method(
        Some(SERVICE),
        PATH,
        Some(SERVICE),
        "Notify",
        &(
            "Astrograph",
            0u32,
            "dialog-warning-symbolic",
            summary,
            body,
            actions,
            hints,
            10_000i32,
        ),
    )?;
    reply.body().deserialize::<u32>()
}

impl Notifier for DBusNotifier {
    fn failure(&self, summary: &str, body: &str) {
        if self.in_flight.fetch_add(1, Ordering::SeqCst) >= MAX_IN_FLIGHT {
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            crate::log!("notification dropped: too many waiting");
            return;
        }
        let (address, in_flight) = (self.address.clone(), self.in_flight.clone());
        let (summary, body) = (summary.to_owned(), body.to_owned());
        let spawned = std::thread::Builder::new()
            .name("notify".into())
            .stack_size(256 * 1024)
            .spawn({
                let in_flight = in_flight.clone();
                move || {
                    if let Err(e) = send(&address, &summary, &body) {
                        crate::log!("notification failed: {}", error_code(&e));
                    }
                    in_flight.fetch_sub(1, Ordering::SeqCst);
                }
            });
        if let Err(e) = spawned {
            in_flight.fetch_sub(1, Ordering::SeqCst);
            crate::log!("notification thread failed: {e}");
        }
    }
}

/// Collects messages instead of showing them, for tests of the code that notifies.
#[derive(Default)]
pub struct Recorder(pub Mutex<Vec<(String, String)>>);

impl Notifier for Recorder {
    fn failure(&self, summary: &str, body: &str) {
        self.0
            .lock()
            .unwrap()
            .push((summary.to_owned(), body.to_owned()));
    }
}

/// A notification daemon on a private peer-to-peer socket, for tests of the code that notifies. It records what it
/// is sent and can send the signals a real daemon sends when the user acts on a card.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::AtomicU32;
    use std::sync::mpsc::{self, Receiver, Sender};

    /// One `Notify` call.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Posted {
        pub app: String,
        pub replaces: u32,
        pub summary: String,
        pub body: String,
        pub actions: Vec<String>,
        pub expire: i32,
        /// The id the daemon answered with.
        pub id: u32,
    }

    struct Shared {
        posted: Mutex<Sender<Posted>>,
        closed: Mutex<Sender<u32>>,
        next_id: AtomicU32,
    }

    struct Daemon(Arc<Shared>);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Daemon {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            app: String,
            replaces: u32,
            _icon: String,
            summary: String,
            body: String,
            actions: Vec<String>,
            _hints: HashMap<String, Value<'_>>,
            expire: i32,
        ) -> u32 {
            let id = if replaces != 0 {
                replaces
            } else {
                self.0.next_id.fetch_add(1, Ordering::SeqCst)
            };
            let _ = self.0.posted.lock().unwrap().send(Posted {
                app,
                replaces,
                summary,
                body,
                actions,
                expire,
                id,
            });
            id
        }

        fn close_notification(&self, id: u32) {
            let _ = self.0.closed.lock().unwrap().send(id);
        }
    }

    pub struct Fake {
        pub address: String,
        pub posted: Receiver<Posted>,
        /// Ids the client asked to close.
        pub closed: Receiver<u32>,
        conns: Arc<Mutex<Vec<zbus::blocking::Connection>>>,
    }

    impl Fake {
        pub fn start(dir: &std::path::Path) -> Fake {
            let path = dir.join("bus");
            let listener = UnixListener::bind(&path).unwrap();
            let (posted_tx, posted) = mpsc::channel();
            let (closed_tx, closed) = mpsc::channel();
            let shared = Arc::new(Shared {
                posted: Mutex::new(posted_tx),
                closed: Mutex::new(closed_tx),
                next_id: AtomicU32::new(7),
            });
            let conns: Arc<Mutex<Vec<zbus::blocking::Connection>>> = Arc::default();
            let kept = conns.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { return };
                    let conn = Builder::async_io_unix_stream(stream)
                        .server(zbus::Guid::generate())
                        .unwrap()
                        .p2p()
                        .serve_at(PATH, Daemon(shared.clone()))
                        .unwrap()
                        .build()
                        .unwrap();
                    kept.lock().unwrap().push(conn);
                }
            });
            Fake {
                address: format!("unix:path={}", path.display()),
                posted,
                closed,
                conns,
            }
        }

        pub fn next_posted(&self) -> Posted {
            self.posted
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("a notification")
        }

        fn emit(&self, member: &str, body: &(u32, impl serde::Serialize + zbus::zvariant::Type)) {
            for conn in self.conns.lock().unwrap().iter() {
                let _ = conn.emit_signal(None::<&str>, PATH, SERVICE, member, body);
            }
        }

        /// The user clicked a card or one of its buttons.
        pub fn action(&self, id: u32, key: &str) {
            self.emit("ActionInvoked", &(id, key.to_owned()));
        }

        /// The card went away for `reason` (1 expired, 2 dismissed by the user, 3 closed by a call, 4 undefined).
        pub fn closed_signal(&self, id: u32, reason: u32) {
            self.emit("NotificationClosed", &(id, reason));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    #[test]
    fn the_daemon_receives_the_summary_and_body() {
        let dir = tempfile::tempdir().unwrap();
        let fake = fake::Fake::start(dir.path());
        DBusNotifier::peer(&fake.address).failure("Could not save", "The folder is full.");
        let got = fake.next_posted();
        assert_eq!(
            (got.app.as_str(), got.summary.as_str(), got.body.as_str()),
            ("Astrograph", "Could not save", "The folder is full.")
        );
    }

    #[test]
    fn a_missing_daemon_is_not_an_error_for_the_caller() {
        let n = DBusNotifier::peer("unix:path=/nonexistent/astrograph-bus");
        n.failure("a", "b");
        let deadline = Instant::now() + Duration::from_secs(10);
        while n.in_flight.load(Ordering::SeqCst) != 0 {
            assert!(Instant::now() < deadline, "the slot was never freed");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_stuck_daemon_costs_a_few_slots_and_then_messages_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stuck");
        let listener = UnixListener::bind(&path).unwrap();
        let n = DBusNotifier::peer(&format!("unix:path={}", path.display()));
        // The listener never answers the handshake, so every sender waits.
        for _ in 0..MAX_IN_FLIGHT + 4 {
            n.failure("a", "b");
        }
        assert_eq!(n.in_flight.load(Ordering::SeqCst), MAX_IN_FLIGHT);
        drop(listener);
    }
}
