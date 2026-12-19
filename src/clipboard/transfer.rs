//! Serving the clipboard bytes to readers without ever blocking.
//!
//! Each paste hands us the write end of a pipe. All of them are written from one thread with non-blocking
//! writes: a reader that is slow just keeps its place, one that closed is dropped, and one that stops reading is
//! dropped after [`STALL`].

use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A reader that takes nothing for this long is given up on.
pub const STALL: Duration = Duration::from_secs(10);

struct Transfer {
    fd: OwnedFd,
    sent: usize,
    last_progress: Instant,
}

pub struct Transfers {
    bytes: Arc<Vec<u8>>,
    items: Vec<Transfer>,
}

fn set_nonblocking(fd: RawFd) -> bool {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
    }
}

impl Transfers {
    pub fn new(bytes: Arc<Vec<u8>>) -> Self {
        Self {
            bytes,
            items: Vec::new(),
        }
    }

    /// Starts serving a reader and writes what its pipe takes at once.
    pub fn add(&mut self, fd: OwnedFd, now: Instant) {
        if !set_nonblocking(fd.as_raw_fd()) {
            return;
        }
        self.items.push(Transfer {
            fd,
            sent: 0,
            last_progress: now,
        });
        self.pump(now);
    }

    /// The pipes that still want bytes, for polling for `POLLOUT`.
    pub fn waiting(&self) -> Vec<RawFd> {
        self.items.iter().map(|t| t.fd.as_raw_fd()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Writes what each pipe will take. Finished, closed and stalled readers are dropped (closing the pipe tells
    /// a finished reader it has everything).
    pub fn pump(&mut self, now: Instant) {
        let bytes = &self.bytes;
        self.items.retain_mut(|t| {
            loop {
                if t.sent == bytes.len() {
                    return false;
                }
                let rest = &bytes[t.sent..];
                let n = unsafe { libc::write(t.fd.as_raw_fd(), rest.as_ptr().cast(), rest.len()) };
                if n > 0 {
                    t.sent += n as usize;
                    t.last_progress = now;
                    continue;
                }
                if n < 0 {
                    match std::io::Error::last_os_error().raw_os_error() {
                        Some(libc::EINTR) => continue,
                        Some(libc::EAGAIN) => return now.duration_since(t.last_progress) < STALL,
                        _ => return false,
                    }
                }
                return false;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::fd::FromRawFd;

    fn pipe() -> (std::fs::File, OwnedFd) {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        unsafe {
            (
                std::fs::File::from_raw_fd(fds[0]),
                OwnedFd::from_raw_fd(fds[1]),
            )
        }
    }

    fn payload(len: usize) -> Arc<Vec<u8>> {
        Arc::new((0..len).map(|i| (i * 7 % 251) as u8).collect())
    }

    /// Pumps until `reader` has `want` bytes, reading in small pieces to stand in for a slow reader.
    fn drain(transfers: &mut Transfers, reader: &mut std::fs::File, want: usize) -> Vec<u8> {
        set_nonblocking(reader.as_raw_fd());
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(5);
        while got.len() < want && Instant::now() < deadline {
            transfers.pump(Instant::now());
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        got
    }

    #[test]
    fn a_picture_larger_than_the_pipe_arrives_whole() {
        let bytes = payload(1_000_000);
        let mut t = Transfers::new(bytes.clone());
        let (mut r, w) = pipe();
        t.add(w, Instant::now());
        assert!(!t.is_empty(), "a pipe holds about 64 KB, so the rest waits");
        assert_eq!(drain(&mut t, &mut r, bytes.len()), *bytes);
        assert!(t.is_empty());
    }

    #[test]
    fn a_small_picture_is_written_at_once_and_the_pipe_closed() {
        let bytes = payload(100);
        let mut t = Transfers::new(bytes.clone());
        let (mut r, w) = pipe();
        t.add(w, Instant::now());
        assert!(t.is_empty());
        let mut got = Vec::new();
        r.read_to_end(&mut got).unwrap();
        assert_eq!(got, *bytes);
    }

    #[test]
    fn a_reader_that_closed_is_dropped_and_others_still_get_everything() {
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
        let bytes = payload(500_000);
        let mut t = Transfers::new(bytes.clone());
        let (dead_r, dead_w) = pipe();
        let (mut live_r, live_w) = pipe();
        t.add(dead_w, Instant::now());
        t.add(live_w, Instant::now());
        assert_eq!(t.waiting().len(), 2);
        drop(dead_r);
        assert_eq!(drain(&mut t, &mut live_r, bytes.len()), *bytes);
        assert!(t.is_empty(), "the dead reader is gone too");
    }

    #[test]
    fn a_reader_that_never_reads_is_dropped_after_the_stall_time() {
        let bytes = payload(500_000);
        let mut t = Transfers::new(bytes);
        let (_r, w) = pipe();
        let start = Instant::now();
        t.add(w, start);
        t.pump(start + STALL - Duration::from_millis(1));
        assert_eq!(t.waiting().len(), 1, "still within the stall time");
        t.pump(start + STALL);
        assert!(t.is_empty());
    }

    #[test]
    fn progress_restarts_the_stall_clock() {
        let bytes = payload(500_000);
        let mut t = Transfers::new(bytes);
        let (mut r, w) = pipe();
        let start = Instant::now();
        t.add(w, start);
        set_nonblocking(r.as_raw_fd());
        let mut buf = vec![0u8; 100_000];
        let _ = r.read(&mut buf);
        t.pump(start + STALL - Duration::from_millis(1));
        // The reader took bytes, so the clock restarted at that pump.
        t.pump(start + STALL * 2 - Duration::from_millis(2));
        assert_eq!(t.waiting().len(), 1);
    }

    #[test]
    fn an_empty_payload_finishes_at_once() {
        let mut t = Transfers::new(Arc::new(Vec::new()));
        let (mut r, w) = pipe();
        t.add(w, Instant::now());
        assert!(t.is_empty());
        let mut got = Vec::new();
        r.read_to_end(&mut got).unwrap();
        assert!(got.is_empty());
    }
}
