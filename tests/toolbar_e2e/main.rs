//! End-to-end tests of the real service with its selection screen and toolbar, in a nested cosmic-comp, with
//! synthetic input sent to the virtual desktop around it (`tools/vinput.py`). They are ignored by default and run
//! by `tools/toolbar-check.sh`, which starts the compositor and the input daemon, sets the environment below,
//! runs this binary with `--ignored`, and fails if fewer tests ran than exist. Without that environment they fail;
//! they never skip.
//!
//! Environment: `OVERLAY_VINPUT_SOCKET`, `OVERLAY_OUTER_SIZE` (`WxH`), plus what `service_e2e` needs.

#[allow(dead_code)]
#[path = "../capture_e2e/client.rs"]
mod client;
#[allow(dead_code)]
#[path = "../overlay_e2e/input.rs"]
mod input;
#[allow(dead_code)]
#[path = "../service_e2e/scratch.rs"]
mod scratch;

use client::{Options, TestWindow, alpha_pixel, pattern};
use cosmic_ext_astrograph::settings::Settings;
use input::Input;
use scratch::*;
use std::fs;
use std::process::Child;
use std::time::{Duration, Instant};

const SEED: u32 = 5;

/// A service with its own scratch folders and a known pattern filling the screen.
struct Rig {
    s: Scratch,
    svc: Child,
    input: Input,
    _window: TestWindow,
}

impl Rig {
    fn start(settings: &Settings) -> Rig {
        Rig::start_with(
            settings,
            Options {
                seed: SEED,
                fullscreen: true,
                alpha: false,
            },
        )
    }

    fn start_with(settings: &Settings, window: Options) -> Rig {
        let mut s = Scratch::new();
        s.set_settings(settings);
        let svc = s.serve();
        let _window = TestWindow::open(window);
        _window.wait_drawn(None);
        // The window is drawn; give the compositor a moment to show it before the first capture.
        std::thread::sleep(Duration::from_millis(300));
        Rig {
            s,
            svc,
            input: Input::start(),
            _window,
        }
    }

    /// Runs a client command and returns its output text; fails on a non-zero exit.
    fn run(&self, verb: &str) -> String {
        let out = self.s.cli(&[verb]);
        assert!(
            out.status.success(),
            "{verb} failed: {} {}",
            text(&out.stdout),
            text(&out.stderr)
        );
        text(&out.stdout)
    }

    /// Opens the selection and waits until it is drawn.
    fn open(&self, verb: &str) {
        let before = self.s.log().matches("selection shown").count();
        self.run(verb);
        self.wait_log(before + 1, "selection shown");
    }

    fn wait_log(&self, count: usize, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.s.log().matches(what).count() < count {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what:?} in the log:\n{}",
                self.s.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait_files(&self, n: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let shots = self.s.shots();
            if shots.len() >= n {
                return shots;
            }
            assert!(
                Instant::now() < deadline,
                "expected {n} files, have {shots:?}\n{}",
                self.s.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn status(&self) -> String {
        self.run("status").trim().to_owned()
    }

    fn wait_idle(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.status() != "idle" {
            assert!(Instant::now() < deadline, "the service never became idle");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Drags with the pointer. The compositor sends the pointer's `enter` some time after the first move, and a
    /// press before it is lost, so a drag that left the selection open is made again.
    fn drag(&mut self, from: (f64, f64), to: (f64, f64)) {
        for attempt in 0..4 {
            self.input.send(&format!("move {} {}", from.0, from.1));
            self.input
                .send(&format!("wait {}", 0.15 + 0.2 * f64::from(attempt)));
            self.input.send("down");
            self.input.send(&format!(
                "move {} {}",
                (from.0 + to.0) / 2.0,
                (from.1 + to.1) / 2.0
            ));
            self.input.send(&format!("move {} {}", to.0, to.1));
            self.input.send("up");
            let deadline = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < deadline {
                if self.status() != "selecting" {
                    return;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        panic!("the drag never ended the selection:\n{}", self.s.log());
    }

    fn newest(&self) -> Vec<u8> {
        let name = self.s.shots().pop().expect("a file was saved");
        fs::read(self.s.shots_dir().join(name)).unwrap()
    }

    fn finish(mut self) {
        terminate(&mut self.svc);
    }
}

fn assert_crop_is_pattern(png: &[u8], origin: (u32, u32), size: (u32, u32)) {
    let (w, h, color, _) = decode(png);
    assert_eq!((w, h), size);
    assert_eq!(color, png::ColorType::Rgb);
    let (bad, first) = mismatches(png, |x, y| pattern(SEED, x + origin.0, y + origin.1));
    assert_eq!(bad, 0, "pixels differ from the pattern, first at {first:?}");
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_region_drag_saves_exactly_those_pixels_and_copies_them() {
    let mut rig = Rig::start(&Settings::default());
    rig.open("region");
    rig.drag((100.0, 200.0), (400.0, 450.0));
    rig.wait_files(1);
    assert_crop_is_pattern(&rig.newest(), (100, 200), (300, 250));
    let pasted = rig.s.paste().expect("the clipboard has the picture");
    assert_eq!(pasted, rig.newest());
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn control_held_on_release_copies_without_saving() {
    let mut rig = Rig::start(&Settings::default());
    rig.open("region");
    rig.input.send("press ctrl");
    rig.drag((50.0, 60.0), (150.0, 140.0));
    rig.input.send("release ctrl");
    let deadline = Instant::now() + Duration::from_secs(10);
    let pasted = loop {
        if let Some(p) = rig.s.paste() {
            break p;
        }
        assert!(Instant::now() < deadline, "nothing was copied");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_crop_is_pattern(&pasted, (50, 60), (100, 80));
    assert!(rig.s.shots().is_empty(), "a file was saved");
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn the_same_key_again_closes_the_selection_and_saves_nothing() {
    let rig = Rig::start(&Settings::default());
    rig.open("region");
    assert_eq!(rig.status(), "selecting");
    rig.run("region");
    rig.wait_idle();
    assert!(rig.s.shots().is_empty());
    // The overlay is usable again afterwards.
    rig.open("region");
    rig.run("cancel");
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_click_in_window_mode_saves_the_window_with_its_alpha() {
    let mut rig = Rig::start_with(
        &Settings::default(),
        Options {
            seed: SEED,
            fullscreen: true,
            alpha: true,
        },
    );
    rig.open("window");
    rig.input.send("move 600 500");
    rig.input.send("wait 0.2");
    rig.input.send("down");
    rig.input.send("up");
    rig.wait_files(1);
    let bytes = rig.newest();
    let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!((info.width, info.height), (1920, 1080));
    for (x, y) in [(0u32, 0u32), (10, 3), (100, 100), (1919, 1079), (960, 540)] {
        let i = (y * info.width + x) as usize * 4;
        assert_eq!(buf[i..i + 4], alpha_pixel(SEED, x, y), "pixel {x},{y}");
    }
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn an_error_while_saving_reaches_the_user_as_a_notification() {
    let mut rig = Rig::start(&Settings::default());
    let (_daemon, rx) = notification_daemon(&rig.s.bus);
    // A file where the Screenshots folder should be makes the save fail.
    fs::create_dir_all(rig.s.p("home/Pictures")).unwrap();
    fs::write(rig.s.p("home/Pictures/Screenshots"), b"in the way").unwrap();
    rig.open("region");
    rig.drag((100.0, 100.0), (300.0, 300.0));
    let n = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("a notification");
    assert_eq!(n.summary, "Screenshot problem");
    assert!(
        !n.body.contains(rig.s.p("home").to_str().unwrap()),
        "{}",
        n.body
    );
    // The picture is still on the clipboard.
    assert!(rig.s.paste().is_some());
    rig.wait_idle();
    rig.finish();
}
