//! End-to-end overlay tests in a nested cosmic-comp, with synthetic input sent to the virtual desktop around it
//! (`tools/vinput.py`). They are ignored by default and run by `tools/overlay-check.sh`, which starts the
//! compositor, sets the environment below, runs this binary with `--ignored`, and fails if fewer tests ran than
//! exist. Without that environment they fail; they never skip.
//!
//! Environment: `OVERLAY_VINPUT_SOCKET` (the vinput daemon's socket),
//! `OVERLAY_OUTER_SIZE` (its size, `WxH`), `ASTROGRAPH_COMP_PID` (the nested compositor, for memory checks).

#[allow(dead_code)]
#[path = "../capture_e2e/client.rs"]
mod client;

use client::{Options, TestWindow, pattern};
use cosmic_ext_astrograph::capture::{self, to_rgb};
use cosmic_ext_astrograph::geometry::{PixelRect, Rect};
use cosmic_ext_astrograph::overlay::{
    AbortHandle, Config, Ended, Error, Finished, Overlay, Request,
};
use cosmic_ext_astrograph::select::{Mode, Outcome, View};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const OUTPUT: (u32, u32) = (1920, 1080);

/// The size of the nested output, from `OVERLAY_OUTER_SIZE` or 1920x1080.
fn outer_size() -> (u32, u32) {
    std::env::var("OVERLAY_OUTER_SIZE")
        .ok()
        .and_then(|v| {
            v.split_once('x')
                .map(|(w, h)| (w.parse().ok(), h.parse().ok()))
        })
        .and_then(|(w, h)| Some((w?, h?)))
        .unwrap_or(OUTPUT)
}

/// Synthetic pointer and keyboard on the outer virtual desktop, through the `vinput.py` daemon that
/// `tools/overlay-check.sh` starts before the nested compositor.
struct Input {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

impl Input {
    fn start() -> Input {
        let path = std::env::var("OVERLAY_VINPUT_SOCKET")
            .expect("OVERLAY_VINPUT_SOCKET (run tools/overlay-check.sh)");
        let stream = UnixStream::connect(&path).expect("connect to the vinput daemon");
        let reader = BufReader::new(stream.try_clone().unwrap());
        Input { stream, reader }
    }

    /// Sends one command and waits until vinput has sent it.
    fn send(&mut self, line: &str) {
        writeln!(self.stream, "{line}").unwrap();
        self.stream.flush().unwrap();
        let mut answer = String::new();
        self.reader.read_line(&mut answer).unwrap();
        assert_eq!(
            answer.trim(),
            "done",
            "vinput answered {answer:?} to {line:?}"
        );
    }

    /// Moves the pointer to a logical position on a screen of scale `scale`.
    fn move_to(&mut self, scale: f64, x: f64, y: f64) {
        self.send(&format!(
            "move {} {}",
            (x * scale).round(),
            (y * scale).round()
        ));
    }
}

/// An overlay selection running on its own thread.
struct Run {
    views: Receiver<View>,
    abort: AbortHandle,
    thread: JoinHandle<(Overlay, Result<Finished, Error>)>,
    last: Option<View>,
}

fn overlay(timings: bool) -> Overlay {
    Overlay::connect(Config {
        timings,
        ..Config::default()
    })
    .expect("connect (run tools/overlay-check.sh)")
}

impl Run {
    fn start(mut overlay: Overlay, request: Request) -> Run {
        let (tx, views) = channel();
        let abort = overlay.abort_handle();
        let thread = std::thread::spawn(move || {
            let result = overlay.select(&request, &mut |u| {
                let _ = tx.send(u.view.clone());
            });
            (overlay, result)
        });
        let mut run = Run {
            views,
            abort,
            thread,
            last: None,
        };
        run.wait_view("the first picture", |_| true);
        run
    }

    /// Waits for an update that satisfies `ok`.
    fn wait_view(&mut self, what: &str, ok: impl Fn(&View) -> bool) -> View {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.views.recv_timeout(left.max(Duration::from_millis(1))) {
                Ok(v) if ok(&v) => {
                    self.last = Some(v.clone());
                    return v;
                }
                Ok(_) => {}
                Err(_) => panic!("timed out waiting for {what}; last view {:?}", self.last),
            }
        }
    }

    fn wait_pointer(&mut self, x: f64, y: f64) -> View {
        self.wait_view(&format!("pointer at {x},{y}"), |v| {
            (v.pointer.x - x).abs() < 0.01 && (v.pointer.y - y).abs() < 0.01
        })
    }

    fn finish(self) -> (Overlay, Finished) {
        // A selection that never ends fails the test instead of hanging it.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.thread.is_finished() {
            if Instant::now() > deadline {
                self.abort.abort();
                self.thread.join().ok();
                panic!("the selection did not end within 10 s");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let (overlay, result) = self.thread.join().expect("select thread");
        (overlay, result.expect("select"))
    }
}

/// Sets the nested output's scale and waits for the compositor to settle.
fn set_scale(name: &str, scale: f64) {
    let status = Command::new("cosmic-randr")
        .args(["mode", "--scale", &scale.to_string(), name])
        .args([OUTPUT.0.to_string(), OUTPUT.1.to_string()])
        .status()
        .expect("run cosmic-randr");
    assert!(status.success());
    std::thread::sleep(Duration::from_millis(700));
}

fn screen_name() -> String {
    let mut capturer = capture::Capturer::connect().expect("connect");
    capturer.screens(false).unwrap().remove(0).0
}

/// Checks the returned picture against the test window's pattern at the corners of `rect` and some more points.
fn assert_pattern(screen: &capture::Screen, seed: u32, rect: PixelRect) {
    let image = to_rgb(&screen.picture).unwrap();
    assert_eq!((image.width, image.height), OUTPUT);
    let points = [
        (rect.x, rect.y),
        (rect.x + rect.w - 1, rect.y),
        (rect.x, rect.y + rect.h - 1),
        (rect.x + rect.w - 1, rect.y + rect.h - 1),
        (rect.x + rect.w / 2, rect.y + rect.h / 2),
        (0, 0),
        (OUTPUT.0 - 1, OUTPUT.1 - 1),
        (rect.x.saturating_sub(1), rect.y),
    ];
    for (x, y) in points {
        let i = (y * image.width + x) as usize * 3;
        assert_eq!(image.data[i..i + 3], pattern(seed, x, y), "pixel {x},{y}");
    }
}

fn fullscreen_pattern(seed: u32) -> TestWindow {
    let window = TestWindow::open(Options {
        seed,
        fullscreen: true,
        alpha: false,
    });
    window.wait_drawn(Some(OUTPUT));
    std::thread::sleep(Duration::from_millis(300));
    window
}

fn region_request() -> Request {
    Request::default()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

/// Drags from logical `from` to `to` on a screen of `scale` and returns the finished selection.
fn drag(
    overlay: Overlay,
    input: &mut Input,
    scale: f64,
    from: (f64, f64),
    to: (f64, f64),
) -> (Overlay, Finished) {
    let mut run = Run::start(overlay, region_request());
    input.move_to(scale, from.0, from.1);
    run.wait_pointer(from.0, from.1);
    input.send("down");
    input.move_to(scale, (from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
    input.move_to(scale, to.0, to.1);
    run.wait_pointer(to.0, to.1);
    input.send("up");
    run.finish()
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn a_drag_returns_the_exact_region_and_pixels_at_scales_1_1_25_1_5_and_2() {
    let name = screen_name();
    let mut input = Input::start();
    let mut overlay = overlay(false);
    // (scale, logical from, logical to, expected pixels), from the rounding rule in docs/PLAN.md: left and top
    // round down, right and bottom up. Every pointer position is a whole number of real pixels.
    type Case = (f64, (f64, f64), (f64, f64), PixelRect);
    let cases: [Case; 4] = [
        (
            1.0,
            (100.0, 200.0),
            (400.0, 450.0),
            PixelRect::new(100, 200, 300, 250),
        ),
        (
            1.25,
            (80.0, 40.0),
            (320.0, 200.0),
            PixelRect::new(100, 50, 300, 200),
        ),
        (
            1.5,
            (60.0, 30.0),
            (300.0, 150.0),
            PixelRect::new(90, 45, 360, 180),
        ),
        (
            2.0,
            (50.0, 20.0),
            (250.0, 120.0),
            PixelRect::new(100, 40, 400, 200),
        ),
    ];
    for (scale, from, to, pixels) in cases {
        set_scale(&name, scale);
        let window = fullscreen_pattern(5);
        let (back, done) = drag(overlay, &mut input, scale, from, to);
        overlay = back;
        assert_eq!(done.ended, Ended::Chosen, "scale {scale}");
        let Outcome::Region {
            screen,
            rect,
            copy_only,
        } = done.outcome
        else {
            panic!("scale {scale}: {:?}", done.outcome)
        };
        assert!(!copy_only);
        let expected = Rect::new(from.0, from.1, to.0 - from.0, to.1 - from.1);
        assert!(
            close(rect.x, expected.x)
                && close(rect.y, expected.y)
                && close(rect.w, expected.w)
                && close(rect.h, expected.h),
            "scale {scale}: {rect:?} vs {expected:?}"
        );
        let shown = &done.screens[screen];
        assert_eq!(shown.scale, scale);
        let (w, h) = shown.picture.upright_size();
        assert_eq!(rect.to_pixels(scale, w, h), pixels, "scale {scale}");
        assert_pattern(shown, 5, pixels);
        drop(window);
    }
    set_scale(&name, 1.0);
}

/// Opens with a remembered region and returns the view after `keys` were sent, then the finished selection.
fn with_remembered(
    overlay: Overlay,
    input: &mut Input,
    name: &str,
    region: Rect,
    keys: &[&str],
) -> (Overlay, Finished) {
    let request = Request {
        remembered: Some((name.to_string(), region)),
        ..Request::default()
    };
    let mut run = Run::start(overlay, request);
    input.move_to(1.0, 960.0, 540.0);
    run.wait_pointer(960.0, 540.0);
    for k in keys {
        input.send(k);
    }
    run.finish()
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn escape_cancels_and_enter_takes_the_screen_or_the_remembered_region() {
    set_scale(&screen_name(), 1.0);
    let name = screen_name();
    let _window = fullscreen_pattern(5);
    let mut input = Input::start();
    let overlay = overlay(false);
    let region = Rect::new(100.0, 100.0, 200.0, 100.0);

    let run = Run::start(overlay, region_request());
    input.send("key esc");
    let (overlay, done) = run.finish_pair();
    assert_eq!((done.outcome, done.ended), (Outcome::Cancel, Ended::Chosen));

    let mut run = Run::start(overlay, region_request());
    input.move_to(1.0, 500.0, 500.0);
    run.wait_pointer(500.0, 500.0);
    input.send("key enter");
    let (overlay, done) = run.finish_pair();
    assert_eq!(
        done.outcome,
        Outcome::Screen {
            screen: 0,
            copy_only: false
        }
    );

    let (overlay, done) = with_remembered(overlay, &mut input, &name, region, &["key enter"]);
    assert_eq!(
        done.outcome,
        Outcome::Region {
            screen: 0,
            rect: region,
            copy_only: false
        }
    );

    // Ctrl + Enter copies only.
    let (_, done) = with_remembered(overlay, &mut input, &name, region, &["chord ctrl+enter"]);
    assert_eq!(
        done.outcome,
        Outcome::Region {
            screen: 0,
            rect: region,
            copy_only: true
        }
    );
}

impl Run {
    fn finish_pair(self) -> (Overlay, Finished) {
        self.finish()
    }
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn arrow_keys_nudge_a_remembered_region_by_one_or_ten_pixels() {
    set_scale(&screen_name(), 1.0);
    let name = screen_name();
    let _window = fullscreen_pattern(5);
    let mut input = Input::start();
    let region = Rect::new(100.0, 100.0, 200.0, 100.0);
    // right x3 (+3), down x1 (+1), shift+right (+10), shift+up (-10), left x1 (-1)
    let keys = [
        "key right",
        "key right",
        "key right",
        "key down",
        "chord shift+right",
        "chord shift+up",
        "key left",
        "key enter",
    ];
    let (_, done) = with_remembered(overlay(false), &mut input, &name, region, &keys);
    // x: 100 + 3 + 10 - 1 = 112; y: 100 + 1 - 10 = 91
    assert_eq!(
        done.outcome,
        Outcome::Region {
            screen: 0,
            rect: Rect::new(112.0, 91.0, 200.0, 100.0),
            copy_only: false
        }
    );
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn space_switches_to_window_mode_and_back_and_the_v_key_does_nothing() {
    set_scale(&screen_name(), 1.0);
    let _window = fullscreen_pattern(5);
    let mut input = Input::start();
    let mut run = Run::start(overlay(false), region_request());
    input.move_to(1.0, 400.0, 400.0);
    run.wait_pointer(400.0, 400.0);
    input.send("key space");
    assert_eq!(
        run.wait_view("window mode", |v| v.mode == Mode::Window)
            .mode,
        Mode::Window
    );
    input.send("key space");
    assert_eq!(
        run.wait_view("region mode", |v| v.mode == Mode::Region)
            .mode,
        Mode::Region
    );
    input.send("key v");
    input.send("key esc");
    let (_, done) = run.finish();
    assert_eq!(done.outcome, Outcome::Cancel);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn ctrl_held_on_release_copies_only_and_alt_draws_from_the_center() {
    set_scale(&screen_name(), 1.0);
    let _window = fullscreen_pattern(5);
    let mut input = Input::start();
    let mut run = Run::start(overlay(false), region_request());
    input.move_to(1.0, 500.0, 400.0);
    run.wait_pointer(500.0, 400.0);
    input.send("press alt");
    input.send("down");
    input.move_to(1.0, 560.0, 430.0);
    input.move_to(1.0, 600.0, 450.0);
    run.wait_pointer(600.0, 450.0);
    input.send("press ctrl");
    input.send("up");
    input.send("release ctrl");
    input.send("release alt");
    let (_, done) = run.finish();
    // from the center (500, 400), 100 right and 50 down: the region is 200 x 100 around it
    assert_eq!(
        done.outcome,
        Outcome::Region {
            screen: 0,
            rect: Rect::new(400.0, 350.0, 200.0, 100.0),
            copy_only: true
        }
    );
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn window_mode_picks_the_newest_window_and_tab_the_one_behind() {
    set_scale(&screen_name(), 1.0);
    // The overlay connects before the windows exist, as the long-lived service does: a connection made later
    // needs a fraction of a second before the compositor describes its windows.
    let mut early = overlay(false);
    let mut capturer = capture::Capturer::connect().unwrap();
    let behind = TestWindow::open(Options {
        seed: 11,
        fullscreen: false,
        alpha: false,
    });
    behind.wait_drawn(None);
    let cover = TestWindow::open(Options {
        seed: 12,
        fullscreen: true,
        alpha: false,
    });
    cover.wait_drawn(Some(OUTPUT));
    let deadline = Instant::now() + Duration::from_secs(5);
    let listed = loop {
        let listed = capturer.windows().unwrap();
        if listed.len() == 2 {
            break listed;
        }
        assert!(
            Instant::now() < deadline,
            "expected two windows, have {listed:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    std::thread::sleep(Duration::from_millis(300));
    let (newest, other) = (listed[0].clone(), listed[1].clone());
    assert!(newest.active);
    // The overlay's own connection learns of the windows a moment after the test's does.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !early
        .capturer()
        .windows()
        .unwrap()
        .first()
        .is_some_and(|w| w.id == newest.id && w.active)
    {
        assert!(
            Instant::now() < deadline,
            "the overlay's connection never saw the windows"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut input = Input::start();

    let request = Request {
        mode: Mode::Window,
        ..Request::default()
    };
    let mut run = Run::start(early, request.clone());
    // The pointer goes where both windows are.
    input.move_to(1.0, 960.0, 300.0);
    let view = run.wait_pointer(960.0, 300.0);
    assert_eq!(view.mode, Mode::Window);
    input.send("key enter");
    let (overlay, done) = run.finish();
    assert_eq!(done.window.as_ref(), Some(&newest.id), "{:?}", done.outcome);
    assert!(matches!(done.outcome, Outcome::Window { screen: 0, .. }));

    let mut run = Run::start(overlay, request);
    input.move_to(1.0, 960.0, 300.0);
    run.wait_pointer(960.0, 300.0);
    input.send("key tab");
    run.wait_view("the other window", |v| {
        v.window.is_some_and(|w| w.rect == other.rect) || other.rect == newest.rect
    });
    input.send("key enter");
    let (_, done) = run.finish();
    assert_eq!(done.window.as_ref(), Some(&other.id), "{:?}", done.outcome);
    // A click takes the highlighted window too.
    drop(cover);
    drop(behind);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn abort_ends_the_selection_from_another_thread_and_the_next_one_still_opens() {
    set_scale(&screen_name(), 1.0);
    let _window = fullscreen_pattern(5);
    let run = Run::start(overlay(false), region_request());
    let begun = Instant::now();
    run.abort.abort();
    let (overlay, done) = run.finish();
    assert_eq!(done.ended, Ended::Aborted);
    assert_eq!(done.outcome, Outcome::Cancel);
    assert!(
        begun.elapsed() < Duration::from_millis(500),
        "{:?}",
        begun.elapsed()
    );
    // Keyboard and surfaces were released: a new selection works and Esc reaches it.
    let mut input = Input::start();
    let run = Run::start(overlay, region_request());
    input.send("key esc");
    let (_, done) = run.finish_pair();
    assert_eq!((done.ended, done.outcome), (Ended::Chosen, Outcome::Cancel));
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn the_screen_shows_the_frozen_picture_upright_and_dimmed() {
    set_scale(&screen_name(), 1.0);
    let _window = fullscreen_pattern(9);
    let mut input = Input::start();
    input.send("move 960 540");
    let mut run = Run::start(overlay(false), region_request());
    run.wait_pointer(960.0, 540.0);
    std::thread::sleep(Duration::from_millis(300));
    let mut capturer = capture::Capturer::connect().expect("connect");
    let shown = capturer
        .screens(false)
        .unwrap()
        .remove(0)
        .1
        .expect("capture");
    let image = to_rgb(&shown.picture).unwrap();
    run.abort.abort();
    run.finish();
    // The dim layer is black at alpha 102 of 255, so every channel is 60 % of the pattern's. Points far from the
    // pointer, in all four quadrants and not on a mirror line, so a flipped or rotated picture misses.
    for (x, y) in [
        (37, 61),
        (1801, 77),
        (53, 991),
        (1777, 1003),
        (211, 303),
        (1500, 200),
    ] {
        let i = (y * image.width + x) as usize * 3;
        let want = pattern(9, x, y).map(|c| (u32::from(c) * 153 / 255) as i32);
        for (k, want) in want.iter().enumerate() {
            let got = i32::from(image.data[i + k]);
            assert!(
                (got - want).abs() <= 3,
                "pixel {x},{y} channel {k}: {got} vs {want}"
            );
        }
    }
}

fn rss_kb(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("read status");
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("VmRSS")
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn thirty_opens_do_not_grow_our_process_or_the_compositor() {
    set_scale(&screen_name(), 1.0);
    let comp: u32 = std::env::var("ASTROGRAPH_COMP_PID")
        .expect("ASTROGRAPH_COMP_PID")
        .parse()
        .unwrap();
    let _window = fullscreen_pattern(5);
    let mut overlay = overlay(false);
    let open_and_abort = |overlay: Overlay| {
        let run = Run::start(overlay, region_request());
        run.abort.abort();
        run.finish().0
    };
    for _ in 0..8 {
        overlay = open_and_abort(overlay);
    }
    let (ours0, comp0) = (rss_kb(std::process::id()), rss_kb(comp));
    for _ in 0..30 {
        overlay = open_and_abort(overlay);
    }
    let (ours1, comp1) = (rss_kb(std::process::id()), rss_kb(comp));
    println!("MEMORY ours {ours0} -> {ours1} kB, compositor {comp0} -> {comp1} kB");
    // One leaked 1920 x 1080 picture is 8100 kB; thirty would be 243 MB.
    assert!(
        ours1 < ours0 + 3000,
        "our process grew from {ours0} to {ours1} kB"
    );
    assert!(
        comp1 < comp0 + 12000,
        "the compositor grew from {comp0} to {comp1} kB"
    );
}

fn percentile(values: &mut [f64], p: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    values[((values.len() as f64 - 1.0) * p).round() as usize]
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn timing_thirty_opens_and_four_hundred_moves() {
    let (w, h) = outer_size();
    let mut input = Input::start();
    let mut overlay = overlay(true);
    let (mut opens, mut commits, mut drawn) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..30 {
        let run = Run::start(overlay, region_request());
        // Long enough for the compositor to draw the first picture, which is what is timed.
        std::thread::sleep(Duration::from_millis(250));
        run.abort.abort();
        let (back, done) = run.finish();
        overlay = back;
        opens.extend(
            done.timings
                .open_to_drawn
                .iter()
                .map(|d| d.as_secs_f64() * 1000.0),
        );
    }
    // 400 moves in one drag, on a smooth curve with uneven gaps, as the prototype did.
    let mut run = Run::start(overlay, region_request());
    input.send(&format!("move {} {}", w / 3, h / 3));
    run.wait_view("the pointer", |v| v.pointer.x > 0.0);
    input.send("down");
    for i in 0..400u32 {
        let t = f64::from(i) * 0.02;
        let x = f64::from(w) * (0.55 + 0.4 * (t * 1.3).sin());
        let y = f64::from(h) * (0.55 + 0.35 * (t * 0.9).cos());
        input.send(&format!("move {} {}", x as i32, y as i32));
        std::thread::sleep(Duration::from_millis(u64::from(i * 7 % 11)));
    }
    input.send("wait 0.3");
    run.abort.abort();
    let (_, done) = run.finish();
    commits.extend(
        done.timings
            .motion_to_commit
            .iter()
            .map(|d| d.as_secs_f64() * 1000.0),
    );
    drawn.extend(
        done.timings
            .motion_to_drawn
            .iter()
            .map(|d| d.as_secs_f64() * 1000.0),
    );
    // Moves that arrive together share one commit.
    assert!(
        opens.len() >= 25 && commits.len() >= 100,
        "{} opens, {} commits",
        opens.len(),
        commits.len()
    );
    println!(
        "TIMING {}x{} request-to-drawn p50 {:.1} p95 {:.1} max {:.1} ms ({} opens); motion-to-commit p50 {:.2} p95 {:.2} max {:.2} ms ({} moves); motion-to-drawn p95 {:.1} ms",
        w,
        h,
        percentile(&mut opens.clone(), 0.5),
        percentile(&mut opens.clone(), 0.95),
        opens.iter().cloned().fold(0.0, f64::max),
        opens.len(),
        percentile(&mut commits.clone(), 0.5),
        percentile(&mut commits.clone(), 0.95),
        commits.iter().cloned().fold(0.0, f64::max),
        commits.len(),
        percentile(&mut drawn, 0.95)
    );
}

/// Kills the child on drop.
struct Kill(std::process::Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/overlay-check.sh"]
fn an_open_gtk_menu_is_in_the_frozen_picture() {
    set_scale(&screen_name(), 1.0);
    let script = format!("{}/tools/menu.py", env!("CARGO_MANIFEST_DIR"));
    let _app = Kill(
        Command::new("python3")
            .args(["-I", &script])
            .spawn()
            .expect("start the GTK window"),
    );
    let mut capturer = capture::Capturer::connect().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while capturer.windows().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "the GTK window never opened");
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(1));
    let mut input = Input::start();
    // The GTK window sits in the middle of the screen; the menu opens at the pointer.
    input.move_to(1.0, 690.0, 390.0);
    std::thread::sleep(Duration::from_millis(300));
    input.move_to(1.0, 700.0, 400.0);
    std::thread::sleep(Duration::from_millis(300));
    let without = to_rgb(
        &capturer
            .screens(false)
            .unwrap()
            .remove(0)
            .1
            .unwrap()
            .picture,
    )
    .unwrap();
    input.send("rightclick");
    std::thread::sleep(Duration::from_millis(800));
    let with = to_rgb(
        &capturer
            .screens(false)
            .unwrap()
            .remove(0)
            .1
            .unwrap()
            .picture,
    )
    .unwrap();

    let menu = (710u32, 410u32, 100u32, 100u32);
    let differing = |a: &capture::Image, b: &capture::Image| {
        let mut n = 0;
        for y in menu.1..menu.1 + menu.3 {
            for x in menu.0..menu.0 + menu.2 {
                let i = (y * a.width + x) as usize * 3;
                n += usize::from(a.data[i..i + 3] != b.data[i..i + 3]);
            }
        }
        n
    };
    assert!(
        differing(&without, &with) > 2000,
        "the menu did not open: {} pixels changed",
        differing(&without, &with)
    );

    let run = Run::start(overlay(false), region_request());
    input.send("key esc");
    let (_, done) = run.finish();
    let frozen = to_rgb(&done.screens[0].picture).unwrap();
    assert_eq!(
        differing(&with, &frozen),
        0,
        "the frozen picture lost the open menu"
    );
}
