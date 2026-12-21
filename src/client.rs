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
        Request::Region
            | Request::Window
            | Request::Screen(_)
            | Request::Desktop { .. }
            | Request::ActiveWindow { .. }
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

/// Asks the running service to keep `png` on the clipboard. Never starts a service. Returns when the service has
/// answered, or says why not, within `limit` in total.
pub fn hold(path: &Path, png: &[u8], limit: Duration) -> Result<(), String> {
    send_held(path, &Request::Hold(png.len()), png, limit)
}

/// Asks the running service to keep `text` on the clipboard, like [`hold`].
pub fn hold_text(path: &Path, text: &str, limit: Duration) -> Result<(), String> {
    send_held(path, &Request::HoldText(text.len()), text.as_bytes(), limit)
}

fn send_held(path: &Path, request: &Request, body: &[u8], limit: Duration) -> Result<(), String> {
    let deadline = Instant::now() + limit;
    let left = || deadline.saturating_duration_since(Instant::now());
    let mut stream =
        UnixStream::connect(path).map_err(|e| format!("the service is not running ({e})"))?;
    let write = (|| {
        for chunk in [request.to_line().as_bytes(), body] {
            stream.set_write_timeout(Some(left().max(Duration::from_millis(1))))?;
            stream.write_all(chunk)?;
        }
        Ok::<(), std::io::Error>(())
    })();
    // A service that refuses answers and closes before the picture is sent, so a failed write still has a reply.
    let _ = stream.shutdown(std::net::Shutdown::Write);
    stream
        .set_read_timeout(Some(left().max(Duration::from_millis(1))))
        .map_err(|e| e.to_string())?;
    let mut text = Vec::new();
    if let Err(e) = (&stream).take(4096).read_to_end(&mut text) {
        return Err(format!("no answer from the service ({e})"));
    }
    match Reply::from_line(&String::from_utf8_lossy(&text)) {
        Reply::Ok(_) if write.is_ok() => Ok(()),
        Reply::Ok(_) => Err("the picture was not sent whole".into()),
        Reply::Error(t) => Err(t),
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

/// Whether a running service is replaced before this request: it is another version than this program (an
/// upgrade happened) and it is doing nothing.
pub fn should_replace(running_version: &str, own_version: &str, status: &str) -> bool {
    running_version != own_version && status == "idle"
}

/// Stops a service left over from before an upgrade, when it is idle, so the request starts the new one.
fn replace_old_service(path: &Path) {
    let Outcome::Done(running) = send(path, &Request::Version, false) else {
        return;
    };
    let Outcome::Done(status) = send(path, &Request::Status, false) else {
        return;
    };
    if should_replace(&running, crate::service::VERSION, &status) {
        eprintln!(
            "cosmic-ext-astrograph: replacing the running service ({running}) with this version"
        );
        quit(path);
    }
}

/// Runs one client command and returns the process exit code: 0 done, 1 refused, 3 no service.
pub fn run(request: Request) -> i32 {
    let is_cancel = request == Request::Cancel;
    if request == Request::Quit {
        return quit(&socket_path());
    }
    if wants_service(&request) && std::env::var_os(NO_START).is_none() {
        replace_old_service(&socket_path());
    }
    match send(&socket_path(), &request, true) {
        Outcome::Done(t) => {
            if !t.is_empty()
                && matches!(
                    request,
                    Request::Status
                        | Request::Screen(_)
                        | Request::Desktop { .. }
                        | Request::ActiveWindow { .. }
                )
            {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_service_of_another_version_is_replaced() {
        assert!(should_replace("0.1.0", "0.2.0", "idle"));
    }

    #[test]
    fn a_busy_service_or_the_same_version_is_left_alone() {
        assert!(!should_replace("0.1.0", "0.2.0", "working"));
        assert!(!should_replace("0.1.0", "0.2.0", "selecting"));
        assert!(!should_replace("0.2.0", "0.2.0", "idle"));
    }
}
