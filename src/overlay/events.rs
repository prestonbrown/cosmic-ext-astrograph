//! Waiting for the compositor's events on a connection that other event queues read too.

use super::Error;
use std::os::fd::{AsRawFd, RawFd};
use std::time::Duration;
use wayland_client::EventQueue;
use wayland_client::backend::WaylandError;

/// One pass: send the requests, wait up to `timeout` for events or for `wake` to become readable, run the
/// handlers.
pub fn pass<S: 'static>(
    queue: &mut EventQueue<S>,
    state: &mut S,
    wake: RawFd,
    timeout: Duration,
) -> Result<(), Error> {
    // The capturer reads the same connection, so events for this queue can be waiting with nothing left on the
    // socket. The caller acts on them before anything sleeps.
    let handled = queue.dispatch_pending(state).map_err(conn_err)?;
    let timeout = if handled > 0 { Duration::ZERO } else { timeout };
    match queue.flush() {
        Ok(()) => {}
        Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
        Err(e) => return Err(Error::Connection(e.to_string())),
    }
    let Some(guard) = queue.prepare_read() else {
        return Ok(());
    };
    let mut fds = [
        libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake,
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let millis = timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
    let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) };
    if ready > 0 && fds[0].revents != 0 {
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(Error::Connection(e.to_string())),
        }
    } else {
        drop(guard);
    }
    if fds[1].revents != 0 {
        // Wake-ups carry no data. Reading keeps poll from returning at once the next time.
        let mut buf = [0u8; 8];
        unsafe { libc::read(wake, buf.as_mut_ptr().cast(), 8) };
    }
    queue.dispatch_pending(state).map_err(conn_err)?;
    Ok(())
}

pub fn conn_err(e: wayland_client::DispatchError) -> Error {
    Error::Connection(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;
    use wayland_client::protocol::wl_callback::{self, WlCallback};
    use wayland_client::{Connection, Dispatch, QueueHandle};

    /// Counts the answers that reached its handlers.
    #[derive(Default)]
    struct Answers(u32);

    impl Dispatch<WlCallback, ()> for Answers {
        fn event(
            state: &mut Self,
            _: &WlCallback,
            event: wl_callback::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_callback::Event::Done { .. } = event {
                state.0 += 1;
            }
        }
    }

    /// A compositor that only answers `sync`.
    struct Bare {
        end: UnixStream,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Bare {
        fn start() -> Bare {
            struct Client;
            impl wayland_server::backend::ClientData for Client {}
            let (end, server_end) = UnixStream::pair().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = stop.clone();
            let thread = std::thread::spawn(move || {
                let mut display = wayland_server::Display::<()>::new().unwrap();
                display
                    .handle()
                    .insert_client(server_end, Arc::new(Client))
                    .unwrap();
                while !stopped.load(Ordering::SeqCst) {
                    display.dispatch_clients(&mut ()).unwrap();
                    display.flush_clients().unwrap();
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            Bare {
                end,
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for Bare {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = self.thread.take().unwrap().join();
        }
    }

    #[test]
    fn events_read_by_another_queue_are_handed_over_without_waiting() {
        let server = Bare::start();
        let conn = Connection::from_socket(server.end.try_clone().unwrap()).unwrap();
        let mut ours = conn.new_event_queue::<Answers>();
        let mut other = conn.new_event_queue::<Answers>();
        let wake = unsafe { OwnedFd::from_raw_fd(libc::eventfd(0, libc::EFD_CLOEXEC)) };

        // The answer to our request arrives while the other queue is the one reading the socket.
        conn.display().sync(&ours.handle(), ());
        other.roundtrip(&mut Answers::default()).unwrap();

        let mut state = Answers::default();
        let begun = Instant::now();
        pass(
            &mut ours,
            &mut state,
            wake.as_raw_fd(),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(state.0, 1);
        assert!(
            begun.elapsed() < Duration::from_secs(2),
            "handled only after {:?}",
            begun.elapsed()
        );
    }
}
