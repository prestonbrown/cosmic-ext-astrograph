use super::*;
use crate::service::protocol::Request;
use crate::service::tests::{Setup, rig};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::time::Instant;

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn ask(path: &Path, line: &[u8]) -> String {
    let mut s = UnixStream::connect(path).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    // The service may already have answered and closed (too many clients).
    let _ = s.write_all(line);
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn a_second_claim_is_refused_while_the_first_lives_and_allowed_after() {
    let d = dir();
    let sock = d.path().join("a.sock");
    let first = claim(&sock).unwrap();
    assert!(matches!(claim(&sock), Err(ClaimError::AlreadyRunning)));
    drop(first);
    assert!(!sock.exists(), "the socket is removed with the claim");
    assert!(claim(&sock).is_ok());
}

#[test]
fn a_stale_socket_of_ours_is_replaced() {
    let d = dir();
    let sock = d.path().join("a.sock");
    drop(UnixListener::bind(&sock).unwrap());
    assert!(sock.exists(), "a dead listener leaves its file behind");
    let (_claim, listener) = claim(&sock).unwrap();
    // The new socket answers connections.
    assert!(UnixStream::connect(&sock).is_ok());
    drop(listener);
}

#[test]
fn something_that_is_not_a_socket_is_never_deleted() {
    let d = dir();
    let sock = d.path().join("a.sock");
    std::fs::write(&sock, b"precious").unwrap();
    assert!(matches!(claim(&sock), Err(ClaimError::NotOurs(_))));
    assert_eq!(std::fs::read(&sock).unwrap(), b"precious");
}

#[test]
fn only_our_own_sockets_may_be_replaced() {
    assert!(replaceable(true, 1000, 1000));
    assert!(!replaceable(true, 0, 1000), "another user's socket");
    assert!(!replaceable(false, 1000, 1000), "a regular file");
    assert!(!replaceable(false, 0, 1000));
}

#[test]
fn the_socket_is_for_its_owner_only() {
    let d = dir();
    let sock = d.path().join("a.sock");
    let (_c, _l) = claim(&sock).unwrap();
    let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode & 0o077, 0, "mode {mode:o}");
    assert_ne!(mode & 0o200, 0, "the owner can connect");
}

#[test]
fn the_peer_of_a_local_socket_is_this_user() {
    let (a, _b) = UnixStream::pair().unwrap();
    assert_eq!(peer_uid(&a).unwrap(), unsafe { libc::geteuid() });
}

fn one_request(service: &Service, line: &[u8], read_time: Duration) -> String {
    let (server, mut client) = UnixStream::pair().unwrap();
    client.write_all(line).unwrap();
    let service = service.clone();
    let t = std::thread::spawn(move || serve_connection(server, &service, read_time));
    let mut out = String::new();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    client.read_to_string(&mut out).unwrap();
    t.join().unwrap();
    out
}

#[test]
fn a_status_request_is_answered_with_one_line() {
    let r = rig(Setup::default());
    assert_eq!(one_request(&r.service, b"status\n", READ_TIME), "ok idle\n");
}

#[test]
fn malformed_requests_get_an_error_line() {
    let r = rig(Setup::default());
    for (line, want) in [
        (&b"\n"[..], "error empty request\n"),
        (b"frobnicate\n", "error unknown request\n"),
        (b"screen ../../etc\n", "error not a screen name\n"),
        (b"status now\n", "error too many words\n"),
        (b"\xff\xfe\n", "error unreadable request\n"),
    ] {
        assert_eq!(one_request(&r.service, line, READ_TIME), want, "{line:?}");
    }
}

#[test]
fn an_oversized_request_is_refused_without_reading_it_all() {
    let r = rig(Setup::default());
    let mut line = vec![b'a'; protocol::MAX_LINE + 50];
    line.push(b'\n');
    assert_eq!(
        one_request(&r.service, &line, READ_TIME),
        "error request too long\n"
    );
}

#[test]
fn a_client_that_says_nothing_is_cut_off_at_the_time_limit() {
    let r = rig(Setup::default());
    let (server, mut client) = UnixStream::pair().unwrap();
    let service = r.service.clone();
    let begun = Instant::now();
    let t =
        std::thread::spawn(move || serve_connection(server, &service, Duration::from_millis(150)));
    let mut out = String::new();
    client.read_to_string(&mut out).unwrap();
    t.join().unwrap();
    assert_eq!(out, "error request too slow\n");
    assert!(begun.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_client_that_leaves_mid_request_gets_no_reply_and_costs_nothing() {
    let r = rig(Setup::default());
    let (server, mut client) = UnixStream::pair().unwrap();
    client.write_all(b"regi").unwrap();
    drop(client);
    serve_connection(server, &r.service, READ_TIME);
    assert_eq!(
        r.service.handle(Request::Status),
        protocol::Reply::Ok("idle".into())
    );
}

#[test]
fn a_client_that_leaves_before_the_answer_does_not_hurt_the_service() {
    let r = rig(Setup::default());
    let (server, mut client) = UnixStream::pair().unwrap();
    client.write_all(b"screen\n").unwrap();
    drop(client);
    serve_connection(server, &r.service, READ_TIME);
    assert_eq!(one_request(&r.service, b"status\n", READ_TIME), "ok idle\n");
}

/// Runs the accept loop on a real socket until the returned stop pipe is written.
struct Running {
    sock: PathBuf,
    stop: OwnedFd,
    thread: Option<std::thread::JoinHandle<()>>,
    _dir: tempfile::TempDir,
    _rig: crate::service::tests::Rig,
}

fn running() -> Running {
    let d = dir();
    let sock = d.path().join("s.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let rig = rig(Setup::default());
    let mut fds = [0; 2];
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let service = rig.service.clone();
    let thread = std::thread::spawn(move || run(&listener, &service, &read));
    Running {
        sock,
        stop: write,
        thread: Some(thread),
        _dir: d,
        _rig: rig,
    }
}

impl Running {
    fn stop(&mut self) {
        unsafe { libc::write(self.stop.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
        self.thread.take().unwrap().join().unwrap();
    }
}

#[test]
fn the_accept_loop_serves_clients_and_stops_when_told() {
    let mut s = running();
    assert_eq!(ask(&s.sock, b"status\n"), "ok idle\n");
    assert_eq!(ask(&s.sock, b"cancel\n"), "ok nothing to cancel\n");
    s.stop();
}

#[test]
fn many_idle_clients_cannot_starve_the_next_one_beyond_the_limit() {
    let mut s = running();
    let idle: Vec<UnixStream> = (0..MAX_CLIENTS)
        .map(|_| UnixStream::connect(&s.sock).unwrap())
        .collect();
    // Let the loop take them all before the next one arrives.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(ask(&s.sock, b"status\n"), "error too many clients\n");
    drop(idle);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if ask(&s.sock, b"status\n") == "ok idle\n" {
            break;
        }
        assert!(Instant::now() < deadline, "slots were never freed");
        std::thread::sleep(Duration::from_millis(20));
    }
    s.stop();
}

#[test]
fn clients_at_the_same_time_are_all_answered() {
    let mut s = running();
    let handles: Vec<_> = (0..10)
        .map(|_| {
            let sock = s.sock.clone();
            std::thread::spawn(move || ask(&sock, b"status\n"))
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().unwrap(), "ok idle\n");
    }
    s.stop();
}

#[test]
fn a_client_of_another_user_is_turned_away_before_its_request_is_read() {
    let r = rig(Setup::default());
    let (server, mut client) = UnixStream::pair().unwrap();
    client.write_all(b"screen\n").unwrap();
    let other = unsafe { libc::geteuid() } + 1;
    serve_connection_for(server, &r.service, READ_TIME, other);
    let mut out = String::new();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    client.read_to_string(&mut out).unwrap();
    assert_eq!(out, "error not your service\n");
    assert_eq!(
        r.service.handle(Request::Status),
        protocol::Reply::Ok("idle".into())
    );
}
