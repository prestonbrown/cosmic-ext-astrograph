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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;
    use std::time::Duration;

    type Call = (String, String, String);

    struct Daemon(mpsc::Sender<Call>);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Daemon {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            app: String,
            _replaces: u32,
            _icon: String,
            summary: String,
            body: String,
            _actions: Vec<String>,
            _hints: HashMap<String, Value<'_>>,
            _expire: i32,
        ) -> u32 {
            self.0.send((app, summary, body)).unwrap();
            7
        }
    }

    /// A notification daemon on a private peer-to-peer socket.
    fn daemon(dir: &std::path::Path) -> (String, mpsc::Receiver<Call>) {
        let path = dir.join("bus");
        let listener = UnixListener::bind(&path).unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _conn = Builder::async_io_unix_stream(stream)
                .server(zbus::Guid::generate())
                .unwrap()
                .p2p()
                .serve_at(PATH, Daemon(tx))
                .unwrap()
                .build()
                .unwrap();
            std::thread::sleep(Duration::from_secs(5));
        });
        (format!("unix:path={}", path.display()), rx)
    }

    #[test]
    fn the_daemon_receives_the_summary_and_body() {
        let dir = tempfile::tempdir().unwrap();
        let (address, rx) = daemon(dir.path());
        DBusNotifier::peer(&address).failure("Could not save", "The folder is full.");
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            got,
            (
                "Astrograph".to_owned(),
                "Could not save".to_owned(),
                "The folder is full.".to_owned()
            )
        );
    }

    #[test]
    fn a_missing_daemon_is_not_an_error_for_the_caller() {
        let n = DBusNotifier::peer("unix:path=/nonexistent/astrograph-bus");
        n.failure("a", "b");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(n.in_flight.load(Ordering::SeqCst), 0, "the slot is freed");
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
