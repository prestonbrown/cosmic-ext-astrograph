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
use cosmic_ext_astrograph::overlay::{Item, toolbar_rects};
use cosmic_ext_astrograph::settings::{SaveTo, Settings, Timer, settings_path};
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
                block: 1,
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
            block: 1,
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

/// The rule the last `screen` request used to choose its screen, from the log.
fn last_rule(log: &str) -> Option<String> {
    log.lines()
        .rev()
        .find_map(|l| l.split("screen chosen by rule: ").nth(1))
        .map(|r| r.trim().to_owned())
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_window_opened_just_before_screen_is_always_the_active_one() {
    let mut s = Scratch::new();
    s.set_settings(&answered());
    let mut svc = s.serve();
    let mut rules = Vec::new();
    for round in 0..20 {
        // No pause after the window is drawn: the request follows at once.
        let window = TestWindow::open(Options {
            seed: SEED,
            fullscreen: true,
            alpha: false,
            block: 1,
        });
        window.wait_drawn(None);
        let out = s.cli(&["screen"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let rule = last_rule(&s.log()).expect("the rule is logged");
        rules.push(rule);
        assert_eq!(
            rules.last().map(String::as_str),
            Some("active window"),
            "round {round}: {rules:?}\n{}",
            s.log()
        );
        drop(window);
    }
    let waits: Vec<String> = s
        .log()
        .lines()
        .filter_map(|l| l.split("waited ").nth(1).map(str::to_owned))
        .collect();
    println!(
        "RULES {} active; WAITS {waits:?}",
        rules.iter().filter(|r| *r == "active window").count()
    );
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_window_that_opens_while_selecting_can_be_clicked() {
    let mut s = Scratch::new();
    s.set_settings(&answered());
    let mut svc = s.serve();
    let mut input = Input::start();
    let status = |s: &Scratch| text(&s.cli(&["status"]).stdout).trim().to_owned();
    let out = s.cli(&["window"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.log().matches("0 windows offered").count() < 1 {
        assert!(Instant::now() < deadline, "{}", s.log());
        std::thread::sleep(Duration::from_millis(20));
    }
    let window = TestWindow::open(Options {
        seed: SEED,
        fullscreen: true,
        alpha: false,
        block: 1,
    });
    window.wait_drawn(None);
    // The open selection finds the window by itself.
    std::thread::sleep(Duration::from_millis(1200));
    input.send("move 600 500");
    input.send("wait 0.3");
    input.send("down");
    input.send("up");
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.shots().is_empty() {
        assert!(Instant::now() < deadline, "{}", s.log());
        std::thread::sleep(Duration::from_millis(20));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while status(&s) != "idle" {
        assert!(Instant::now() < deadline, "{}", s.log());
        std::thread::sleep(Duration::from_millis(20));
    }
    terminate(&mut svc);
}

/// How many windows the last selection offered, from the log.
fn windows_offered(log: &str) -> Option<usize> {
    log.lines()
        .rev()
        .find_map(|l| {
            l.split(" overlay: ")
                .nth(1)?
                .strip_suffix(" windows offered")
        })
        .and_then(|n| n.trim().parse().ok())
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_service_started_by_the_key_press_offers_the_open_windows_every_time() {
    let s = Scratch::new();
    s.set_settings(&answered());
    let window = TestWindow::open(Options {
        seed: SEED,
        fullscreen: true,
        alpha: false,
        block: 1,
    });
    window.wait_drawn(None);
    std::thread::sleep(Duration::from_millis(500));
    for round in 0..20 {
        // The press starts the service, as the shortcut does.
        let out = s.cli(&["window"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let deadline = Instant::now() + Duration::from_secs(10);
        while s.log().matches("selection shown").count() <= round {
            assert!(Instant::now() < deadline, "round {round}: {}", s.log());
            std::thread::sleep(Duration::from_millis(10));
        }
        let offered = windows_offered(&s.log());
        assert!(
            offered.is_some_and(|n| n >= 1),
            "round {round}: {offered:?}\n{}",
            s.log()
        );
        s.cli(&["cancel"]);
        let out = s.cli(&["quit"]);
        assert!(out.status.success());
    }
}

fn answered() -> Settings {
    Settings {
        keys_offer_answered: true,
        ..Settings::default()
    }
}

fn set_scale(scale: f64) {
    let name = {
        cosmic_ext_astrograph::testing::require_private_compositor();
        let mut c = cosmic_ext_astrograph::capture::Capturer::connect().expect("connect");
        c.screens(false).unwrap().remove(0).0
    };
    let status = std::process::Command::new("cosmic-randr")
        .args(["mode", "--scale", &scale.to_string(), &name, "1920", "1080"])
        .status()
        .expect("run cosmic-randr");
    assert!(status.success());
    std::thread::sleep(Duration::from_millis(900));
}

impl Rig {
    fn logical(scale: f64) -> (i32, i32) {
        (
            (1920.0 / scale).round() as i32,
            (1080.0 / scale).round() as i32,
        )
    }

    /// The middle of a toolbar button in outer pixels.
    fn center(item: Item, scale: f64, panel: bool, offer: bool) -> (f64, f64) {
        let rects = toolbar_rects(Rig::logical(scale), scale, panel, offer);
        let (_, r) = rects.iter().find(|(i, _)| *i == item).expect("a button");
        (
            ((f64::from(r.x) + f64::from(r.w) / 2.0) * scale).round(),
            ((f64::from(r.y) + f64::from(r.h) / 2.0) * scale).round(),
        )
    }

    fn click_item(&mut self, item: Item, scale: f64, panel: bool, offer: bool) {
        let (x, y) = Rig::center(item, scale, panel, offer);
        self.input.send(&format!("move {x} {y}"));
        self.input.send("wait 0.35");
        self.input.send("down");
        self.input.send("wait 0.05");
        self.input.send("up");
        self.input.send("wait 0.2");
    }

    fn saved(&self) -> Settings {
        Settings::load(&settings_path(&self.s.p("config"))).settings
    }

    fn wait_status(&self, want: &str) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while self.status() != want {
            assert!(Instant::now() < deadline, "never {want}:\n{}", self.s.log());
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn the_screen_button_takes_the_whole_screen_at_every_scale_without_the_toolbar() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        set_scale(scale);
        let mut rig = Rig::start(&answered());
        rig.open("region");
        rig.click_item(Item::Screen, scale, false, false);
        rig.wait_files(1);
        // Every pixel is the pattern: no toolbar, no label, no dimming.
        assert_crop_is_pattern(&rig.newest(), (0, 0), (1920, 1080));
        rig.wait_idle();
        rig.finish();
    }
    set_scale(1.0);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn the_window_button_switches_to_window_mode_and_a_click_takes_the_window() {
    let mut rig = Rig::start_with(
        &answered(),
        Options {
            seed: SEED,
            fullscreen: true,
            alpha: true,
            block: 1,
        },
    );
    rig.open("region");
    rig.click_item(Item::Window, 1.0, false, false);
    rig.input.send("move 600 400");
    rig.input.send("wait 0.3");
    rig.input.send("down");
    rig.input.send("up");
    rig.wait_files(1);
    let bytes = rig.newest();
    let (w, h, color, _) = decode(&bytes);
    assert_eq!((w, h, color), (1920, 1080, png::ColorType::Rgba));
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn the_region_button_returns_from_window_mode_and_a_drag_takes_a_region() {
    let mut rig = Rig::start(&answered());
    rig.open("window");
    rig.click_item(Item::Region, 1.0, false, false);
    rig.drag((300.0, 300.0), (500.0, 420.0));
    rig.wait_files(1);
    assert_crop_is_pattern(&rig.newest(), (300, 300), (200, 120));
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn options_changed_in_the_panel_are_saved_at_once_and_kept_after_a_restart() {
    let mut rig = Rig::start(&answered());
    rig.open("region");
    rig.click_item(Item::Options, 1.0, false, false);
    rig.click_item(
        Item::Save(cosmic_ext_astrograph::overlay::Dest::Clipboard),
        1.0,
        true,
        false,
    );
    rig.click_item(Item::Timer(Timer::Secs10), 1.0, true, false);
    rig.click_item(Item::ShowPointer, 1.0, true, false);
    rig.click_item(Item::Remember, 1.0, true, false);
    rig.click_item(Item::ShutterSound, 1.0, true, false);
    let got = rig.saved();
    assert!(!got.shutter_sound);
    assert_eq!(got.save_to, SaveTo::Clipboard);
    assert_eq!(got.timer, Timer::Secs10);
    assert!(got.show_pointer && got.remember_selection);
    rig.run("cancel");
    rig.wait_idle();
    // A new service reads them back.
    terminate(&mut rig.svc);
    let svc2 = rig.s.serve();
    rig.svc = svc2;
    rig.open("region");
    rig.input.send("press ctrl");
    rig.input.send("release ctrl");
    rig.run("cancel");
    rig.wait_idle();
    let again = rig.saved();
    assert_eq!(
        (again.save_to, again.timer),
        (SaveTo::Clipboard, Timer::Secs10)
    );
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn the_clipboard_choice_in_the_panel_applies_to_the_picture_being_taken() {
    let mut rig = Rig::start(&answered());
    rig.open("region");
    rig.click_item(Item::Options, 1.0, false, false);
    rig.click_item(
        Item::Save(cosmic_ext_astrograph::overlay::Dest::Clipboard),
        1.0,
        true,
        false,
    );
    rig.click_item(Item::Options, 1.0, true, false);
    rig.drag((200.0, 200.0), (400.0, 380.0));
    rig.wait_idle();
    assert!(rig.s.shots().is_empty(), "nothing is saved to a file");
    assert_crop_is_pattern(&rig.s.paste().expect("copied"), (200, 200), (200, 180));
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn escape_closes_the_panel_first_and_cancels_second() {
    let mut rig = Rig::start(&answered());
    rig.open("region");
    rig.input.send("move 900 500");
    rig.input.send("wait 0.3");
    rig.input.send("key o");
    rig.input.send("wait 0.3");
    rig.input.send("key esc");
    rig.input.send("wait 0.5");
    assert_eq!(
        rig.status(),
        "selecting",
        "the first Escape only closed the panel"
    );
    rig.input.send("key esc");
    rig.wait_status("idle");
    assert!(rig.s.shots().is_empty());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_press_on_the_toolbar_never_starts_a_drag() {
    let mut rig = Rig::start(&answered());
    rig.open("region");
    // The bar's left padding is on the toolbar but on no button.
    let rects = toolbar_rects((1920, 1080), 1.0, false, false);
    let (_, screen) = rects.iter().find(|(i, _)| *i == Item::Screen).unwrap();
    let (x, y) = (f64::from(screen.x - 4), f64::from(screen.y + 16));
    rig.input.send(&format!("move {x} {y}"));
    rig.input.send("wait 0.4");
    rig.input.send("down");
    rig.input.send("move 700 500");
    rig.input.send("move 900 600");
    rig.input.send("up");
    rig.input.send("wait 0.6");
    assert_eq!(rig.status(), "selecting");
    assert!(rig.s.shots().is_empty());
    rig.run("cancel");
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_drag_across_the_toolbar_is_not_interrupted() {
    let mut rig = Rig::start(&answered());
    rig.open("region");
    // From above the bar to below it, so the drag passes under the toolbar and ends on it.
    rig.drag((700.0, 900.0), (1200.0, 1040.0));
    rig.wait_files(1);
    assert_crop_is_pattern(&rig.newest(), (700, 900), (500, 140));
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_timer_waits_then_takes_the_picture_without_the_countdown() {
    let settings = Settings {
        timer: Timer::Secs5,
        ..answered()
    };
    let mut rig = Rig::start(&settings);
    rig.open("region");
    // The region covers the middle of the screen, where the countdown is drawn.
    let began = Instant::now();
    rig.drag((600.0, 300.0), (1300.0, 800.0));
    rig.wait_files(1);
    let waited = began.elapsed();
    assert!(waited >= Duration::from_millis(4800), "{waited:?}");
    assert_crop_is_pattern(&rig.newest(), (600, 300), (700, 500));
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn the_same_key_stops_a_countdown_and_nothing_is_saved() {
    let settings = Settings {
        timer: Timer::Secs5,
        ..answered()
    };
    let mut rig = Rig::start(&settings);
    rig.open("region");
    rig.input.send("move 600 300");
    rig.input.send("wait 0.4");
    rig.input.send("key enter");
    // Enter took the whole screen; the countdown is running.
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(rig.status(), "selecting");
    rig.run("region");
    rig.wait_status("idle");
    std::thread::sleep(Duration::from_secs(5));
    assert!(
        rig.s.shots().is_empty(),
        "the stopped countdown still took a picture"
    );
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_timed_window_capture_of_a_closed_window_says_so() {
    let settings = Settings {
        timer: Timer::Secs5,
        ..answered()
    };
    let mut rig = Rig::start(&settings);
    let (_daemon, rx) = notification_daemon(&rig.s.bus);
    rig.open("window");
    rig.input.send("move 700 500");
    rig.input.send("wait 0.4");
    rig.input.send("down");
    rig.input.send("up");
    std::thread::sleep(Duration::from_millis(1200));
    drop(std::mem::replace(
        &mut rig._window,
        TestWindow::open(Options {
            seed: 9,
            fullscreen: false,
            alpha: false,
            block: 1,
        }),
    ));
    let n = rx
        .recv_timeout(Duration::from_secs(15))
        .expect("a notification");
    assert_eq!(n.summary, "Could not take the screenshot");
    assert!(rig.s.shots().is_empty());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn remember_last_selection_draws_the_region_again_and_enter_takes_it() {
    let settings = Settings {
        remember_selection: true,
        ..answered()
    };
    let mut rig = Rig::start(&settings);
    rig.open("region");
    rig.drag((300.0, 200.0), (700.0, 500.0));
    rig.wait_files(1);
    rig.wait_idle();
    let r = rig.saved().last_region.expect("the region was written");
    assert_eq!((r.x, r.y, r.w, r.h), (300.0, 200.0, 400.0, 300.0));
    assert_eq!(r.screen_size, (1920, 1080));
    rig.open("region");
    rig.input.send("move 900 700");
    rig.input.send("wait 0.4");
    rig.input.send("key enter");
    rig.wait_files(2);
    let shots = rig.s.shots();
    let bytes = fs::read(rig.s.shots_dir().join(&shots[1])).unwrap();
    assert_crop_is_pattern(&bytes, (300, 200), (400, 300));
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn a_remembered_region_from_a_screen_of_another_size_is_not_drawn() {
    let mut s = Settings {
        remember_selection: true,
        ..answered()
    };
    let name = {
        cosmic_ext_astrograph::testing::require_private_compositor();
        let mut c = cosmic_ext_astrograph::capture::Capturer::connect().expect("connect");
        c.screens(false).unwrap().remove(0).0
    };
    s.last_region = Some(
        cosmic_ext_astrograph::settings::RememberedRegion::new(
            &name,
            cosmic_ext_astrograph::geometry::Rect::new(300.0, 200.0, 400.0, 300.0),
        )
        .on_screen_of_size((1280, 720)),
    );
    let mut rig = Rig::start(&s);
    rig.open("region");
    rig.input.send("move 900 700");
    rig.input.send("wait 0.4");
    rig.input.send("key enter");
    rig.wait_files(1);
    // With no region on show, Enter takes the whole screen.
    assert_crop_is_pattern(&rig.newest(), (0, 0), (1920, 1080));
    rig.wait_idle();
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn not_now_ends_the_first_run_offer_for_good_and_set_up_binds_the_keys() {
    let mut rig = Rig::start(&Settings::default());
    rig.open("region");
    rig.click_item(Item::NotNow, 1.0, false, true);
    assert!(rig.saved().keys_offer_answered);
    rig.run("cancel");
    rig.wait_idle();
    assert!(
        !rig.s
            .p("config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom")
            .exists()
    );
    rig.finish();

    let mut rig = Rig::start(&Settings::default());
    rig.open("region");
    rig.click_item(Item::SetUp, 1.0, false, true);
    assert!(rig.saved().keys_offer_answered);
    let custom = fs::read_to_string(
        rig.s
            .p("config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom"),
    )
    .expect("the shortcuts file");
    assert!(custom.contains("region"), "{custom}");
    rig.run("cancel");
    rig.wait_idle();
    rig.finish();
}

fn rss_kb(pid: u32) -> u64 {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).expect("the process is running");
    text.lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("VmRSS")
}

/// Total CPU time of a process in clock ticks (utime + stime).
fn cpu_ticks(pid: u32) -> u64 {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).expect("the process is running");
    let after = &text[text.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = after.split(' ').collect();
    f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/toolbar-check.sh"]
fn the_idle_service_with_a_warm_overlay_stays_under_50_mb_and_uses_no_cpu() {
    let mut rig = Rig::start(&answered());
    // One selection first, so the fonts, icons and rings that a first open creates are counted.
    rig.open("region");
    rig.input.send("move 900 500");
    rig.input.send("wait 0.4");
    rig.run("cancel");
    rig.wait_status("idle");
    std::thread::sleep(Duration::from_secs(3));
    let pid = rig.svc.id();
    let (rss, before) = (rss_kb(pid), cpu_ticks(pid));
    std::thread::sleep(Duration::from_secs(10));
    let used = cpu_ticks(pid) - before;
    println!("MEMORY service idle {rss} kB, cpu in 10 s idle: {used} ticks");
    assert!(rss < 50 * 1024, "{rss} kB");
    assert!(used <= 2, "{used} ticks of CPU while idle");
    rig.finish();
}
