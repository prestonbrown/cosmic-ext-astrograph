use super::*;
use crate::service::protocol::Request;
use crate::service::tests::{Rig, Setup, rig};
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

/// Bytes that start like a PNG; the service checks the signature only.
fn fake_png(n: usize) -> Vec<u8> {
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    v.extend((0..n).map(|i| (i % 251) as u8));
    v
}

fn hold_request(size: usize, body: &[u8]) -> Vec<u8> {
    let mut v = format!("hold {size}\n").into_bytes();
    v.extend_from_slice(body);
    v
}

#[test]
fn a_held_picture_goes_to_the_clipboard_byte_for_byte() {
    let r = rig(Setup::default());
    let png = fake_png(3000);
    let line = hold_request(png.len(), &png);
    assert_eq!(one_request(&r.service, &line, READ_TIME), "ok holding\n");
    assert_eq!(r.clipboard_got(), vec![png]);
}

#[test]
fn a_held_picture_that_is_not_a_png_is_refused() {
    let r = rig(Setup::default());
    let body = vec![b'x'; 100];
    let reply = one_request(&r.service, &hold_request(100, &body), READ_TIME);
    assert_eq!(reply, "error that is not a PNG picture\n");
    assert!(r.clipboard_got().is_empty());
}

#[test]
fn a_picture_cut_short_is_not_held() {
    let r = rig(Setup::default());
    let png = fake_png(500);
    let line = hold_request(png.len() + 100, &png);
    let (server, mut client) = UnixStream::pair().unwrap();
    client.write_all(&line).unwrap();
    client.shutdown(std::net::Shutdown::Write).unwrap();
    let service = r.service.clone();
    let t = std::thread::spawn(move || serve_connection(server, &service, READ_TIME));
    let mut out = String::new();
    client.read_to_string(&mut out).unwrap();
    t.join().unwrap();
    assert_eq!(out, "error the picture was cut short\n");
    assert!(r.clipboard_got().is_empty());
}

#[test]
fn a_hold_without_a_size_or_over_the_limit_is_refused_before_any_picture_is_read() {
    let r = rig(Setup::default());
    for line in [
        &b"hold\n"[..],
        b"hold 0\n",
        b"hold 67108865\n",
        b"hold -1\n",
    ] {
        assert_eq!(
            one_request(&r.service, line, READ_TIME),
            "error not a picture size\n",
            "{line:?}"
        );
    }
}

#[test]
fn a_clipboard_that_fails_makes_the_hold_fail() {
    let r = rig(Setup {
        clipboard_fails: true,
        ..Setup::default()
    });
    let png = fake_png(10);
    let reply = one_request(&r.service, &hold_request(png.len(), &png), READ_TIME);
    assert_eq!(reply, "error the clipboard did not take the picture\n");
}

#[test]
fn another_users_picture_is_not_held() {
    let r = rig(Setup::default());
    let png = fake_png(10);
    let (server, mut client) = UnixStream::pair().unwrap();
    client.write_all(&hold_request(png.len(), &png)).unwrap();
    let service = r.service.clone();
    let me = unsafe { libc::geteuid() };
    let t = std::thread::spawn(move || {
        serve_connection_for(server, &service, READ_TIME, me + 1);
    });
    let mut out = String::new();
    client.read_to_string(&mut out).unwrap();
    t.join().unwrap();
    assert_eq!(out, "error not your service\n");
    assert!(r.clipboard_got().is_empty());
}

#[test]
fn a_picture_that_trickles_in_too_slowly_is_not_held() {
    let r = rig(Setup::default());
    let png = fake_png(100);
    let (server, mut client) = UnixStream::pair().unwrap();
    client
        .write_all(format!("hold {}\n", png.len()).as_bytes())
        .unwrap();
    client.write_all(&png[..10]).unwrap();
    let service = r.service.clone();
    let t = std::thread::spawn(move || {
        let mut server = server;
        hold_with_limit(&mut server, &service, 100, Duration::from_millis(200))
    });
    let begun = Instant::now();
    let reply = t.join().unwrap();
    assert_eq!(reply, Reply::Error("the picture came too slowly".into()));
    assert!(begun.elapsed() < Duration::from_secs(2));
    assert!(r.clipboard_got().is_empty());
    drop(client);
}

/// A service on a real socket that handles `n` connections, then stops.
fn serve_n(r: &Rig, n: usize) -> (tempfile::TempDir, PathBuf, std::thread::JoinHandle<()>) {
    let d = dir();
    let sock = d.path().join("s.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let service = r.service.clone();
    let t = std::thread::spawn(move || {
        for _ in 0..n {
            let (s, _) = listener.accept().unwrap();
            serve_connection(s, &service, READ_TIME);
        }
    });
    (d, sock, t)
}

#[test]
fn the_client_holds_a_picture_through_the_socket() {
    let r = rig(Setup::default());
    let (_d, sock, t) = serve_n(&r, 1);
    let png = fake_png(200_000);
    crate::client::hold(&sock, &png, Duration::from_secs(5)).unwrap();
    t.join().unwrap();
    assert_eq!(r.clipboard_got(), vec![png]);
}

#[test]
fn held_text_goes_to_the_clipboard_as_text_byte_for_byte() {
    let r = rig(Setup::default());
    let text = "Zeile eins\nLine two \u{e9}\u{4e2d}";
    let mut line = format!("holdtext {}\n", text.len()).into_bytes();
    line.extend_from_slice(text.as_bytes());
    assert_eq!(one_request(&r.service, &line, READ_TIME), "ok holding\n");
    assert_eq!(r.clipboard_texts(), vec![text.as_bytes().to_vec()]);
    assert!(r.clipboard_got().is_empty(), "no picture was set");
}

#[test]
fn held_bytes_that_are_not_utf8_are_refused() {
    let r = rig(Setup::default());
    let mut line = b"holdtext 3\n".to_vec();
    line.extend_from_slice(&[0xff, 0xfe, 0x41]);
    assert_eq!(
        one_request(&r.service, &line, READ_TIME),
        "error that is not UTF-8 text\n"
    );
    assert!(r.clipboard_texts().is_empty());
}

#[test]
fn the_client_holds_text_through_the_socket() {
    let r = rig(Setup::default());
    let (_d, sock, t) = serve_n(&r, 1);
    crate::client::hold_text(&sock, "Invoice 4821", Duration::from_secs(5)).unwrap();
    t.join().unwrap();
    assert_eq!(r.clipboard_texts(), vec![b"Invoice 4821".to_vec()]);
}

#[test]
fn the_client_reports_a_refusal() {
    let r = rig(Setup {
        clipboard_fails: true,
        ..Setup::default()
    });
    let (_d, sock, t) = serve_n(&r, 1);
    let err = crate::client::hold(&sock, &fake_png(10), Duration::from_secs(5)).unwrap_err();
    t.join().unwrap();
    assert_eq!(err, "the clipboard did not take the picture");
}

#[test]
fn the_client_reports_no_service() {
    let d = dir();
    let err = crate::client::hold(
        &d.path().join("none.sock"),
        &fake_png(10),
        Duration::from_secs(1),
    )
    .unwrap_err();
    assert!(err.starts_with("the service is not running"), "{err}");
}

#[test]
fn a_service_that_dies_before_answering_is_an_error_not_a_success() {
    let d = dir();
    let sock = d.path().join("s.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let t = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut sink = [0u8; 64];
        let _ = s.read(&mut sink);
        // Killed: the connection closes without a reply.
    });
    let err = crate::client::hold(&sock, &fake_png(10), Duration::from_secs(5)).unwrap_err();
    t.join().unwrap();
    assert!(err.contains("unexpected reply"), "{err}");
}

#[test]
fn a_silent_service_is_given_up_on_within_the_limit() {
    let d = dir();
    let sock = d.path().join("s.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let t = std::thread::spawn(move || {
        let (s, _) = listener.accept().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        drop(s);
    });
    let begun = Instant::now();
    let err = crate::client::hold(&sock, &fake_png(10), Duration::from_millis(300)).unwrap_err();
    assert!(begun.elapsed() < Duration::from_millis(1200), "{err}");
    t.join().unwrap();
}

#[test]
fn only_two_pictures_are_received_at_once_and_a_place_is_given_back() {
    let r = rig(Setup::default());
    let first = r.service.hold_slot().expect("first place");
    let second = r.service.hold_slot().expect("second place");
    assert!(r.service.hold_slot().is_none(), "a third waits");
    drop(first);
    let third = r.service.hold_slot().expect("a place was given back");
    assert!(r.service.hold_slot().is_none());
    drop((second, third));
    assert!(r.service.hold_slot().is_some());
}
