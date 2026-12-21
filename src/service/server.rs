//! The socket: claiming it for one service, accepting clients, and shutting down cleanly.

use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::Service;
use super::protocol::{self, READ_TIME, ReadError, Reply, Request, WRITE_TIME};

/// Connections handled at once; more are turned away.
const MAX_CLIENTS: usize = 16;
/// Receives the picture that follows a `hold SIZE` line and hands it to the service.
fn hold(stream: &mut UnixStream, service: &Service, size: usize) -> Reply {
    hold_with_limit(stream, service, size, protocol::HOLD_READ_TIME)
}

/// Receives the text that follows a `holdtext SIZE` line and hands it to the service.
fn hold_text(stream: &mut UnixStream, service: &Service, size: usize) -> Reply {
    receive(
        stream,
        service,
        size,
        protocol::HOLD_READ_TIME,
        Service::hold_text,
    )
}

fn hold_with_limit(
    stream: &mut UnixStream,
    service: &Service,
    size: usize,
    limit: Duration,
) -> Reply {
    receive(stream, service, size, limit, Service::hold)
}

/// Reads `size` bytes within `limit`, in a free hold slot, and gives them to `keep`.
fn receive(
    stream: &mut UnixStream,
    service: &Service,
    size: usize,
    limit: Duration,
    keep: fn(&Service, Vec<u8>) -> Reply,
) -> Reply {
    let Some(_slot) = service.hold_slot() else {
        return Reply::Error("busy receiving other pictures".into());
    };
    match protocol::read_payload(stream, size, limit) {
        Ok(bytes) => keep(service, bytes),
        Err(ReadError::TooSlow) => Reply::Error("the picture came too slowly".into()),
        Err(ReadError::Closed) => Reply::Error("the picture was cut short".into()),
        Err(_) => Reply::Error("the picture could not be read".into()),
    }
}

/// Connections being turned away at once; more are closed without a word.
const MAX_TURNED_AWAY: usize = 32;

/// `$ASTROGRAPH_SOCKET` if set (tests use their own), otherwise `$XDG_RUNTIME_DIR/cosmic-ext-astrograph.sock`.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ASTROGRAPH_SOCKET") {
        return PathBuf::from(p);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    PathBuf::from(dir).join("cosmic-ext-astrograph.sock")
}

#[derive(Debug)]
pub enum ClaimError {
    /// A live service holds the socket.
    AlreadyRunning,
    /// The socket path is taken by something this user may not replace.
    NotOurs(PathBuf),
    Io(io::Error),
}

impl std::fmt::Display for ClaimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClaimError::AlreadyRunning => f.write_str("a service is already running"),
            ClaimError::NotOurs(p) => write!(
                f,
                "{} belongs to another user or is not a socket, so it was left alone",
                p.display()
            ),
            ClaimError::Io(e) => write!(f, "cannot set up the socket: {e}"),
        }
    }
}

impl From<io::Error> for ClaimError {
    fn from(e: io::Error) -> Self {
        ClaimError::Io(e)
    }
}

/// Whether an existing file at the socket path is ours to replace: a socket owned by this user.
pub fn replaceable(is_socket: bool, owner: u32, me: u32) -> bool {
    is_socket && owner == me
}

/// Proof that this process is the service. Dropping it removes the socket and lets the next service start.
pub struct Claim {
    socket: PathBuf,
    lock_path: PathBuf,
    _lock: std::fs::File,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_file(&self.lock_path);
    }
}

/// Makes this process the service at `socket`: takes an exclusive lock on `<socket>.lock`, then replaces a stale
/// socket of this user's and binds a new one that only this user can use. The lock means a live service is never
/// replaced and two never run at once.
pub fn claim(socket: &Path) -> Result<(Claim, UnixListener), ClaimError> {
    let lock_path = socket.with_extension("lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(ClaimError::AlreadyRunning),
        Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
    }
    match std::fs::symlink_metadata(socket) {
        Ok(meta) => {
            let me = unsafe { libc::geteuid() };
            if !replaceable(meta.file_type().is_socket(), meta.uid(), me) {
                return Err(ClaimError::NotOurs(socket.to_owned()));
            }
            std::fs::remove_file(socket)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    // The socket is created with its final permissions, so no other user can connect between bind and chmod.
    let old = unsafe { libc::umask(0o077) };
    let listener = UnixListener::bind(socket);
    unsafe { libc::umask(old) };
    Ok((
        Claim {
            socket: socket.to_owned(),
            lock_path,
            _lock: lock,
        },
        listener?,
    ))
}

/// The user id of the process on the other end of `stream`.
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cred.uid)
}

/// Reads one request from `stream`, answers it and closes. Every failure of the client's own making gets an
/// `error` reply when there is still someone to hear it.
pub fn serve_connection(stream: UnixStream, service: &Service, read_time: Duration) {
    serve_connection_for(stream, service, read_time, unsafe { libc::geteuid() });
}

/// [`serve_connection`] for clients of user `owner` only.
fn serve_connection_for(
    mut stream: UnixStream,
    service: &Service,
    read_time: Duration,
    owner: u32,
) {
    let _ = stream.set_write_timeout(Some(WRITE_TIME));
    let mut quit = false;
    let reply = match peer_uid(&stream) {
        Ok(uid) if uid == owner => match protocol::read_line(&mut stream, read_time) {
            Ok(line) => match protocol::parse(&line) {
                Ok(request) => {
                    quit = request == Request::Quit;
                    match request {
                        Request::Hold(size) => hold(&mut stream, service, size),
                        Request::HoldText(size) => hold_text(&mut stream, service, size),
                        request => service.handle(request),
                    }
                }
                Err(e) => Reply::Error(e.to_string()),
            },
            Err(ReadError::TooLong) => Reply::Error("request too long".into()),
            Err(ReadError::TooSlow) => Reply::Error("request too slow".into()),
            Err(ReadError::Closed) => return,
            Err(ReadError::Io(_)) => Reply::Error("unreadable request".into()),
        },
        _ => Reply::Error("not your service".into()),
    };
    // A client that left or reads too slowly is not the service's problem.
    let _ = stream.write_all(reply.to_line().as_bytes());
    let _ = stream.shutdown(std::net::Shutdown::Write);
    if quit {
        request_stop();
    }
    drain(&mut stream);
}

/// Reads and discards what the client still sends, briefly. Closing with unread data would reset the connection
/// and the client could lose the reply.
fn drain(stream: &mut UnixStream) {
    use std::io::Read;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
    let mut sink = [0u8; 4096];
    let mut left = 64 * 1024;
    while left > 0 {
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => return,
            Ok(n) => left -= n.min(left),
        }
    }
}

/// How long the accept loop pauses after `accept` fails.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// A pipe the signal handler writes to, so the accept loop can wake up and stop.
static SIGNAL_PIPE: AtomicUsize = AtomicUsize::new(usize::MAX);

extern "C" fn on_signal(_: libc::c_int) {
    request_stop();
}

/// Wakes the accept loop of [`run`], so it returns.
pub fn request_stop() {
    let fd = SIGNAL_PIPE.load(Ordering::Relaxed);
    if fd != usize::MAX {
        let byte = 1u8;
        unsafe { libc::write(fd as RawFd, (&byte as *const u8).cast(), 1) };
    }
}

/// Makes SIGTERM and SIGINT end [`run`], and a closed client connection harmless. Returns the pipe's read end.
pub fn install_signals() -> io::Result<OwnedFd> {
    let mut fds = [0; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    SIGNAL_PIPE.store(fds[1] as usize, Ordering::Relaxed);
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
        libc::sigemptyset(&mut action.sa_mask);
        for sig in [libc::SIGTERM, libc::SIGINT] {
            if libc::sigaction(sig, &action, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(OwnedFd::from_raw_fd(fds[0]))
    }
}

/// Accepts clients until `stop` becomes readable. Each client gets its own short-lived thread.
pub fn run(listener: &UnixListener, service: &Service, stop: &OwnedFd) {
    let active = Arc::new(AtomicUsize::new(0));
    loop {
        let mut fds = [
            libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: stop.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if n < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if fds[1].revents != 0 {
            return;
        }
        if fds[0].revents & libc::POLLIN == 0 {
            continue;
        }
        let Ok((stream, _)) = listener.accept() else {
            // A failing accept (no free descriptors, for one) stays ready: without a pause this loop would spin.
            std::thread::sleep(ACCEPT_RETRY);
            continue;
        };
        let now_active = active.fetch_add(1, Ordering::SeqCst);
        if now_active >= MAX_CLIENTS {
            // Turned away with an answer, on a thread of its own so the loop keeps accepting. Beyond a hard cap
            // the connection is just closed.
            if now_active < MAX_CLIENTS + MAX_TURNED_AWAY {
                let active = active.clone();
                let mut stream = stream;
                let spawned = std::thread::Builder::new()
                    .name("turn-away".into())
                    .stack_size(128 * 1024)
                    .spawn(move || {
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                        let _ = stream.write_all(
                            Reply::Error("too many clients".into()).to_line().as_bytes(),
                        );
                        let _ = stream.shutdown(std::net::Shutdown::Write);
                        drain(&mut stream);
                        active.fetch_sub(1, Ordering::SeqCst);
                    });
                if spawned.is_ok() {
                    continue;
                }
            }
            active.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (service, active) = (service.clone(), active.clone());
        let spawned = std::thread::Builder::new()
            .name("client".into())
            .stack_size(256 * 1024)
            .spawn({
                let active = active.clone();
                move || {
                    serve_connection(stream, &service, READ_TIME);
                    active.fetch_sub(1, Ordering::SeqCst);
                }
            });
        if spawned.is_err() {
            active.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
