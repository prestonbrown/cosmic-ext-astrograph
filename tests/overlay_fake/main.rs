//! The selection overlay against a scripted compositor that gives buffers back late. Needs no real compositor and
//! runs in the normal test suite.

#[allow(dead_code)]
#[path = "../capture_fake/server.rs"]
mod server;

use cosmic_ext_astrograph::overlay::{
    AbortHandle, Config, Item, Overlay, Request, Update, toolbar_rects,
};
use server::desktop::{Pointer, SIZE};
use server::{Behavior, Command, Fake, Offer, OutputSpec};
use std::sync::mpsc::channel;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wayland_client::Connection;

/// A selection open on a fake screen of `SIZE` at scale 1.
struct Selecting {
    fake: Fake,
    abort: AbortHandle,
    thread: Option<JoinHandle<()>>,
}

impl Selecting {
    fn open() -> Selecting {
        let (fake, stream) = Fake::start(
            vec![OutputSpec {
                name: "DP-1".into(),
                pixels: SIZE,
                logical: (0, 0, SIZE.0 as i32, SIZE.1 as i32),
                behavior: Behavior::Picture {
                    fill: 0x40,
                    transform: 0,
                },
                withhold_logical: false,
            }],
            Offer {
                capture: true,
                desktop: true,
            },
        );
        let config = Config {
            // No settings there: the default theme.
            config_home: Some("/nonexistent".into()),
            ..Config::default()
        };
        let mut overlay =
            Overlay::from_connection(Connection::from_socket(stream).unwrap(), config).unwrap();
        let abort = overlay.abort_handle();
        let (shown, wait) = channel();
        let thread = std::thread::spawn(move || {
            let mut on_update = |_: &Update| {
                let _ = shown.send(());
            };
            overlay
                .select(&Request::default(), &mut on_update)
                .expect("the selection ran");
        });
        wait.recv_timeout(Duration::from_secs(10))
            .expect("the selection opened");
        let open = Selecting {
            fake,
            abort,
            thread: Some(thread),
        };
        open.wait("the toolbar is drawn", || {
            !open.pixels((640, 720, 1, 1)).is_empty()
        });
        open
    }

    fn pixels(&self, rect: (i32, i32, i32, i32)) -> Vec<u8> {
        self.shown(Some(rect))
    }

    fn shown(&self, rect: Option<(i32, i32, i32, i32)>) -> Vec<u8> {
        let (reply, answer) = channel();
        self.fake.send(Command::Pixels(rect, reply));
        answer.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    fn wait(&self, what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn point(&self, what: Pointer) {
        self.fake.send(Command::Pointer(what));
    }

    /// Clicks `item` while the compositor keeps every buffer it was given, then lets it give them back. The
    /// picture of `watch` must change without any further input.
    fn click_while_buffers_are_held(&self, item: Item, watch: (i32, i32, i32, i32)) {
        let (x, y, w, h) = rect_of(item, false);
        let (cx, cy) = (f64::from(x + w / 2), f64::from(y + h / 2));
        let bare = self.pixels((x, y, w, h));
        self.fake.send(Command::HoldBuffers(true));
        self.point(Pointer::Enter(cx, cy));
        self.wait("the button under the pointer is lit", || {
            self.pixels((x, y, w, h)) != bare
        });
        let before = self.pixels(watch);
        self.point(Pointer::Button(true));
        self.point(Pointer::Button(false));
        // Long enough for both to be handled with no buffer free.
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(self.pixels(watch), before, "a held buffer was drawn into");
        self.fake.send(Command::HoldBuffers(false));
        self.wait(&format!("the click on {item:?} shows"), || {
            self.pixels(watch) != before
        });
    }
}

impl Drop for Selecting {
    fn drop(&mut self) {
        self.abort.abort();
        let ended = self.thread.take().unwrap().join();
        if !std::thread::panicking() {
            ended.unwrap();
        }
    }
}

fn rect_of(item: Item, panel_open: bool) -> (i32, i32, i32, i32) {
    let size = (SIZE.0 as i32, SIZE.1 as i32);
    let rects = toolbar_rects(size, 1.0, panel_open, false);
    let r = rects.iter().find(|(i, _)| *i == item).expect("on show").1;
    (r.x, r.y, r.w, r.h)
}

#[test]
fn a_click_on_options_shows_the_panel_though_no_buffer_was_free_for_it() {
    Selecting::open().click_while_buffers_are_held(Item::Options, rect_of(Item::Keys, true));
}

#[test]
fn a_click_on_window_shows_though_no_buffer_was_free_for_it() {
    Selecting::open().click_while_buffers_are_held(Item::Window, rect_of(Item::Region, false));
}

#[test]
fn the_size_beside_a_dragged_region_catches_up_when_a_buffer_comes_back() {
    let open = Selecting::open();
    open.point(Pointer::Enter(100.0, 100.0));
    open.point(Pointer::Button(true));
    open.point(Pointer::Motion(110.0, 110.0));
    // The toolbar hides during a drag, which leaves the label as the largest picture.
    open.wait("only the label is shown", || {
        let all = open.shown(None).len();
        all > 4 && all < 40_000
    });
    open.fake.send(Command::HoldBuffers(true));
    // More sizes than the label has buffers, each drawn on its own.
    for i in 2..9 {
        open.point(Pointer::Motion(100.0 + 20.0 * f64::from(i), 300.0));
        std::thread::sleep(Duration::from_millis(30));
    }
    let stale = open.shown(None);
    open.fake.send(Command::HoldBuffers(false));
    open.wait("the last size shows", || open.shown(None) != stale);
}
