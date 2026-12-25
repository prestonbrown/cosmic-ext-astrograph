//! Capture against a scripted compositor: typed errors, cleanup, and screens that come and go. Needs no real
//! compositor and runs in the normal test suite.

#[allow(dead_code)]
mod server;

use cosmic_ext_astrograph::capture::{Capturer, Error, PixelFormat, Transform};
use server::{Behavior, Command, Fake, OutputSpec};
use std::os::unix::net::UnixStream;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use wayland_client::Connection;

fn spec(
    name: &str,
    pixels: (u32, u32),
    logical: (i32, i32, i32, i32),
    behavior: Behavior,
) -> OutputSpec {
    OutputSpec {
        name: name.into(),
        pixels,
        logical,
        behavior,
        withhold_logical: false,
    }
}

fn picture(fill: u8) -> Behavior {
    Behavior::Picture { fill, transform: 0 }
}

fn connect(outputs: Vec<OutputSpec>, offer: server::Offer) -> (Fake, Capturer) {
    let (fake, stream) = Fake::start(outputs, offer);
    let capturer = Capturer::from_connection(Connection::from_socket(stream).unwrap())
        .expect("connect to the fake");
    (fake, capturer)
}

const FULL: server::Offer = server::Offer {
    capture: true,
    desktop: false,
};

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn screens_return_pictures_with_their_geometry_and_scale() {
    let (_fake, mut capturer) = connect(
        vec![
            spec("DP-1", (100, 50), (0, 0, 100, 50), picture(0x11)),
            spec(
                "DP-2",
                (200, 100),
                (100, 20, 100, 50),
                Behavior::Picture {
                    fill: 0x22,
                    transform: 6,
                },
            ),
        ],
        FULL,
    );
    let mut screens = capturer.screens(false).unwrap();
    screens.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        screens.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(),
        ["DP-1", "DP-2"]
    );

    let first = screens.remove(0).1.unwrap();
    assert_eq!(
        (
            first.logical.x,
            first.logical.y,
            first.logical.w,
            first.logical.h
        ),
        (0.0, 0.0, 100.0, 50.0)
    );
    assert_eq!(first.scale, 1.0);
    assert_eq!(
        (
            first.picture.width(),
            first.picture.height(),
            first.picture.stride()
        ),
        (100, 50, 400)
    );
    assert_eq!(
        (first.picture.format(), first.picture.transform()),
        (PixelFormat::Xrgb8888, Transform::Normal)
    );
    let map = first.picture.map().unwrap();
    assert!(map.as_slice().iter().all(|b| *b == 0x11));

    let second = screens.remove(0).1.unwrap();
    assert_eq!(
        (
            second.logical.x,
            second.logical.y,
            second.logical.w,
            second.logical.h
        ),
        (100.0, 20.0, 100.0, 50.0)
    );
    assert_eq!(second.scale, 2.0);
    assert_eq!(second.picture.transform(), Transform::Flipped180);
    assert!(
        second
            .picture
            .map()
            .unwrap()
            .as_slice()
            .iter()
            .all(|b| *b == 0x22)
    );
}

#[test]
fn a_screen_that_fails_does_not_stop_the_others() {
    let (fake, mut capturer) = connect(
        vec![
            spec("ok", (64, 32), (0, 0, 64, 32), picture(0x33)),
            spec("refused", (64, 32), (64, 0, 64, 32), Behavior::Refuse),
            spec(
                "stopped",
                (64, 32),
                (128, 0, 64, 32),
                Behavior::StopWithFrame,
            ),
            spec("failed", (64, 32), (192, 0, 64, 32), Behavior::FailFrame),
            spec("empty", (0, 0), (256, 0, 64, 32), picture(0)),
        ],
        FULL,
    );
    let results: std::collections::HashMap<_, _> =
        capturer.screens(false).unwrap().into_iter().collect();
    assert!(results["ok"].is_ok());
    assert_eq!(results["refused"].as_ref().unwrap_err(), &Error::Refused);
    assert_eq!(results["stopped"].as_ref().unwrap_err(), &Error::Stopped);
    assert_eq!(
        results["failed"].as_ref().unwrap_err(),
        &Error::Failed("unknown".into())
    );
    assert!(
        matches!(results["empty"], Err(Error::BadSize(_))),
        "{:?}",
        results["empty"]
    );
    // Every object made for the five captures, failed or not, is destroyed.
    wait_until("the server to see every object destroyed", || {
        fake.live.total() == 0
    });
}

#[test]
fn a_screen_without_its_logical_size_reports_not_ready_and_the_others_return() {
    let mut unready = spec("unready", (64, 32), (64, 0, 64, 32), picture(0x66));
    unready.withhold_logical = true;
    let (fake, mut capturer) = connect(
        vec![spec("ok", (64, 32), (0, 0, 64, 32), picture(0x44)), unready],
        FULL,
    );
    let results: std::collections::HashMap<_, _> =
        capturer.screens(false).unwrap().into_iter().collect();
    assert!(results["ok"].is_ok());
    assert_eq!(
        results["unready"].as_ref().unwrap_err(),
        &Error::ScreenNotReady
    );
    wait_until("no leftovers", || fake.live.total() == 0);
}

#[test]
fn a_screen_that_never_answers_times_out_after_a_second_and_the_others_still_return() {
    let (fake, mut capturer) = connect(
        vec![
            spec("ok", (64, 32), (0, 0, 64, 32), picture(0x44)),
            spec("silent", (64, 32), (64, 0, 64, 32), Behavior::Silent),
        ],
        FULL,
    );
    let begun = Instant::now();
    let results: std::collections::HashMap<_, _> =
        capturer.screens(false).unwrap().into_iter().collect();
    let took = begun.elapsed();
    assert!(results["ok"].is_ok());
    assert_eq!(results["silent"].as_ref().unwrap_err(), &Error::TimedOut);
    assert!(
        took >= Duration::from_millis(990) && took < Duration::from_millis(1500),
        "took {took:?}"
    );
    wait_until("the timed-out capture to be destroyed", || {
        fake.live.total() == 0
    });
    // The connection is still good afterwards.
    fake.send(Command::SetBehavior("silent".into(), picture(0x55)));
    std::thread::sleep(Duration::from_millis(50));
    assert!(
        capturer
            .screens(false)
            .unwrap()
            .into_iter()
            .all(|(_, r)| r.is_ok())
    );
}

#[test]
fn screens_added_removed_and_changed_while_idle_are_followed() {
    let (fake, mut capturer) = connect(
        vec![spec("A", (100, 50), (0, 0, 100, 50), picture(1))],
        FULL,
    );
    let names = |capturer: &mut Capturer| {
        let mut names: Vec<String> = capturer
            .screens(false)
            .unwrap()
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(&mut capturer), ["A"]);

    fake.send(Command::Add(spec(
        "B",
        (200, 100),
        (100, 0, 100, 50),
        picture(2),
    )));
    wait_until("B to appear", || names(&mut capturer) == ["A", "B"]);

    fake.send(Command::Remove("A".into()));
    wait_until("A to disappear", || names(&mut capturer) == ["B"]);

    fake.send(Command::SetLogical("B".into(), (0, 0, 200, 100)));
    wait_until("B's new logical size", || {
        let screens = capturer.screens(false).unwrap();
        screens[0]
            .1
            .as_ref()
            .is_ok_and(|s| s.logical.w == 200.0 && s.scale == 1.0)
    });
    wait_until("no leftovers", || fake.live.total() == 0);
}

#[test]
fn a_compositor_without_capture_protocols_is_a_typed_error() {
    let (_fake, mut capturer) = connect(
        vec![spec("A", (10, 10), (0, 0, 10, 10), picture(1))],
        server::Offer {
            capture: false,
            desktop: false,
        },
    );
    assert_eq!(
        capturer.screens(false).unwrap_err(),
        Error::MissingProtocol("ext_image_copy_capture_manager_v1")
    );
    assert!(matches!(capturer.windows(), Err(Error::MissingProtocol(_))));
}

#[test]
fn windows_need_the_toplevel_protocols() {
    let (_fake, mut capturer) =
        connect(vec![spec("A", (10, 10), (0, 0, 10, 10), picture(1))], FULL);
    assert_eq!(
        capturer.windows().unwrap_err(),
        Error::MissingProtocol("ext_foreign_toplevel_image_capture_source_manager_v1")
    );
    let id = cosmic_ext_astrograph::capture::WindowId("x".into());
    assert!(matches!(
        capturer.window(&id, false),
        Err(Error::MissingProtocol(_))
    ));
}

#[test]
fn a_lost_connection_is_a_typed_error_and_stays_one() {
    let (fake, mut capturer) = connect(vec![spec("A", (10, 10), (0, 0, 10, 10), picture(1))], FULL);
    assert!(capturer.screens(false).is_ok());
    fake.send(Command::Die);
    wait_until("the connection to fail", || {
        matches!(capturer.screens(false), Err(Error::Connection(_)))
    });
    assert!(matches!(capturer.screens(false), Err(Error::Connection(_))));
    assert!(matches!(capturer.windows(), Err(Error::Connection(_))));
}

#[test]
fn a_socket_nobody_listens_on_is_a_connect_error() {
    let path =
        std::env::temp_dir().join(format!("astrograph-no-such-socket-{}", std::process::id()));
    assert!(matches!(
        Capturer::connect_to_socket(&path),
        Err(Error::Connect(_))
    ));
}

#[test]
fn a_connection_whose_other_end_is_already_closed_is_an_error() {
    let (a, b) = UnixStream::pair().unwrap();
    drop(b);
    let outcome = Capturer::from_connection(Connection::from_socket(a).unwrap());
    assert!(
        matches!(outcome, Err(Error::Connection(_))),
        "{:?}",
        outcome.err()
    );
}

#[test]
fn the_pointer_option_reaches_the_compositor_for_every_screen() {
    let (fake, mut capturer) = connect(
        vec![
            spec("A", (10, 10), (0, 0, 10, 10), picture(1)),
            spec("B", (10, 10), (10, 0, 10, 10), picture(2)),
        ],
        FULL,
    );
    assert!(
        capturer
            .screens(false)
            .unwrap()
            .into_iter()
            .all(|(_, r)| r.is_ok())
    );
    assert_eq!(fake.live.pointer_sessions.load(Ordering::SeqCst), 0);
    assert!(
        capturer
            .screens(true)
            .unwrap()
            .into_iter()
            .all(|(_, r)| r.is_ok())
    );
    assert_eq!(fake.live.pointer_sessions.load(Ordering::SeqCst), 2);
}
