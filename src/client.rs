//! The tiny side: sends one request to the service and prints its answer. Loads nothing heavy and starts a
//! service when none is running.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::service::protocol::{Reply, Request};
use crate::service::server::socket_path;

/// How long a new service has to open its socket.
const START_TIME: Duration = Duration::from_secs(5);
/// How long a service has to exit after `quit`.
const STOP_TIME: Duration = Duration::from_secs(5);
/// How long to wait for an answer. A screen capture answers when the file is saved.
const ANSWER_TIME: Duration = Duration::from_secs(30);

/// Set to anything to forbid starting a service (checks of the not-running case).
pub const NO_START: &str = "ASTROGRAPH_NO_START";

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The service answered `ok`; the text is its sentence.
    Done(String),
    /// The service answered `error`.
    Refused(String),
    /// No service, and none could be started.
    NotRunning(String),
}

fn wants_service(request: &Request) -> bool {
    matches!(
        request,
        Request::Region | Request::Window | Request::Screen(_)
    )
}

/// Connects, starting a service first when `start` is set and none answers.
fn connect(path: &Path, start: bool) -> Result<UnixStream, String> {
    let first = match UnixStream::connect(path) {
        Ok(s) => return Ok(s),
        Err(e) => e,
    };
    if !start {
        return Err(format!("not running ({first})"));
    }
    spawn_service().map_err(|e| format!("could not start the service: {e}"))?;
    let deadline = Instant::now() + START_TIME;
    loop {
        match UnixStream::connect(path) {
            Ok(s) => return Ok(s),
            Err(e) if Instant::now() > deadline => {
                return Err(format!("the service did not start ({e})"));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn spawn_service() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    std::process::Command::new(exe)
        .arg("serve")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .map(|_| ())
}

pub fn send(path: &Path, request: &Request, may_start: bool) -> Outcome {
    let start = may_start && wants_service(request) && std::env::var_os(NO_START).is_none();
    let mut stream = match connect(path, start) {
        Ok(s) => s,
        Err(e) => return Outcome::NotRunning(e),
    };
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_read_timeout(Some(ANSWER_TIME));
    // A service that is full answers and closes without reading, so a failed write still leaves a reply to read.
    let _ = stream.write_all(request.to_line().as_bytes());
    let mut text = Vec::new();
    // The reply is one short line, so reading until the service closes is enough.
    if let Err(e) = (&stream).take(4096).read_to_end(&mut text) {
        return Outcome::Refused(format!("no answer from the service ({e})"));
    }
    match Reply::from_line(&String::from_utf8_lossy(&text)) {
        Reply::Ok(t) => Outcome::Done(t),
        Reply::Error(t) => Outcome::Refused(t),
    }
}

/// Stops the service and waits until its socket is gone. Does nothing when no service runs.
pub fn quit(path: &Path) -> i32 {
    match send(path, &Request::Quit, false) {
        Outcome::Done(_) => {}
        Outcome::NotRunning(_) => return 0,
        Outcome::Refused(t) => {
            eprintln!("cosmic-ext-astrograph: {t}");
            return 1;
        }
    }
    let deadline = Instant::now() + STOP_TIME;
    while UnixStream::connect(path).is_ok() {
        if Instant::now() > deadline {
            eprintln!("cosmic-ext-astrograph: the service did not stop");
            return 1;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    0
}

/// Runs one client command and returns the process exit code: 0 done, 1 refused, 3 no service.
pub fn run(request: Request) -> i32 {
    let is_cancel = request == Request::Cancel;
    if request == Request::Quit {
        return quit(&socket_path());
    }
    match send(&socket_path(), &request, true) {
        Outcome::Done(t) => {
            if !t.is_empty() && matches!(request, Request::Status | Request::Screen(_)) {
                println!("{t}");
            }
            0
        }
        Outcome::Refused(t) => {
            eprintln!("cosmic-ext-astrograph: {t}");
            1
        }
        Outcome::NotRunning(t) if is_cancel => {
            eprintln!("cosmic-ext-astrograph: nothing to cancel, {t}");
            0
        }
        Outcome::NotRunning(t) => {
            eprintln!("cosmic-ext-astrograph: {t}");
            3
        }
    }
}
