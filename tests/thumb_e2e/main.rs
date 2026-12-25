//! End-to-end tests of the corner thumbnail and the pin, in a nested cosmic-comp, with the pointer and keys sent to
//! the virtual desktop around it (`tools/vinput.py`). They are ignored by default and run by
//! `tools/thumb-check.sh`, which starts the compositor and the input daemon, sets the environment, runs this binary
//! with `--ignored`, and fails if fewer tests ran than exist. Without that environment they fail; they never skip.
//!
//! What is on screen is read back by capturing the output on a separate connection and comparing it with a
//! capture taken before the first thumbnail. Screen sizes below are logical pixels at scale 1.

mod behavior;
#[allow(dead_code)]
#[path = "../overlay_e2e/input.rs"]
mod input;
mod leaks;
mod probe;
#[allow(dead_code)]
#[path = "../service_e2e/scratch.rs"]
mod scratch;

use cosmic_ext_astrograph::capture::{Capturer, to_rgb};
use cosmic_ext_astrograph::settings::Settings;
use input::Input;
use probe::Probe;
use scratch::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Child;
use std::time::{Duration, Instant};

/// The nested output.
const W: u32 = 1920;
const H: u32 = 1080;

/// A rectangle as left, top, right, bottom, the right and bottom edges excluded.
type Box4 = (u32, u32, u32, u32);

/// Card `slot` (0 lowest) on the 1920 x 1080 screen: 274 x 152, 16 px from the corner, 162 px apart.
fn card(slot: u32) -> Box4 {
    let (left, top) = (W - 16 - 274, H - 16 - 152 - 162 * slot);
    (left, top, left + 274, top + 152)
}

/// A point on a card's picture, left of the buttons.
fn card_picture_point(slot: u32) -> (f64, f64) {
    let b = card(slot);
    (f64::from(b.0 + 110), f64::from(b.1 + 40))
}

/// A button's center: they are 32 x 32, 36 apart, in a column 6 in from the card's top, right and bottom.
fn button(slot: u32, index: u32) -> (f64, f64) {
    let b = card(slot);
    (
        f64::from(b.2 - 6 - 16),
        f64::from(b.1 + 6 + 16 + 36 * index),
    )
}

/// The box that stands in a deleted card's place: 160 x 40 at the card's right, level with its middle.
fn deleted_box(slot: u32) -> Box4 {
    let b = card(slot);
    (b.2 - 160, b.1 + 56, b.2, b.1 + 96)
}

/// The center of its Undo button, 64 x 28 and 6 in from the right.
fn undo(slot: u32) -> (f64, f64) {
    let b = deleted_box(slot);
    (f64::from(b.2 - 38), f64::from(b.1 + 20))
}

const COPY: u32 = 0;
const COPY_TEXT: u32 = 1;
const PIN: u32 = 2;
const DELETE: u32 = 3;

struct Shot {
    w: u32,
    h: u32,
    rgb: Vec<u8>,
}

impl Shot {
    fn px(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y * self.w + x) as usize * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    /// The smallest box holding every pixel that differs from `base`.
    fn changed_since(&self, base: &Shot) -> Option<Box4> {
        let mut found: Option<Box4> = None;
        for y in 0..self.h {
            for x in 0..self.w {
                if self.px(x, y) != base.px(x, y) {
                    found = Some(match found {
                        None => (x, y, x + 1, y + 1),
                        Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x + 1), d.max(y + 1)),
                    });
                }
            }
        }
        found
    }
}

struct Rig {
    s: Scratch,
    svc: Child,
    input: Input,
    probe: Probe,
    cap: Capturer,
    base: Shot,
    editor_argv: std::path::PathBuf,
}

impl Rig {
    fn start() -> Rig {
        Rig::start_with(&Settings::default())
    }

    fn start_with(settings: &Settings) -> Rig {
        Rig::start_on(Scratch::new(), settings)
    }

    fn start_on(mut s: Scratch, settings: &Settings) -> Rig {
        s.set_settings(settings);
        // An editor that writes its arguments down, one per line.
        let editor = s.p("editor.sh");
        let editor_argv = s.p("editor-argv");
        fs::write(
            &editor,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n",
                editor_argv.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
        s.extra
            .push(("ASTROGRAPH_EDITOR_PROGRAM", editor.display().to_string()));
        let svc = s.serve();
        let probe = Probe::open();
        // The window is drawn; give the compositor a moment to show it before the first capture.
        std::thread::sleep(Duration::from_millis(400));
        let mut input = Input::start();
        // An earlier test may have left the pointer over where a card goes.
        input.send("move 300 300");
        input.send("wait 0.3");
        cosmic_ext_astrograph::testing::require_private_compositor();
        let mut cap = Capturer::connect().expect("connect to the nested compositor");
        let base = look(&mut cap);
        assert_eq!((base.w, base.h), (W, H), "the nested output is {W}x{H}");
        Rig {
            s,
            svc,
            input,
            probe,
            cap,
            base,
            editor_argv,
        }
    }

    fn snap(&mut self) -> Shot {
        look(&mut self.cap)
    }

    /// Saves what is on screen as `$THUMB_SHOTS/NAME.png`, when that is set.
    fn shot(&mut self, name: &str) {
        let Some(dir) = std::env::var_os("THUMB_SHOTS") else {
            return;
        };
        let shot = self.snap();
        fs::create_dir_all(&dir).unwrap();
        let file =
            fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
        let mut enc = png::Encoder::new(file, shot.w, shot.h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&shot.rgb)
            .unwrap();
    }

    /// What differs from the empty screen now.
    fn changed(&mut self) -> Option<Box4> {
        let shot = self.snap();
        shot.changed_since(&self.base)
    }

    fn wait_changed(&mut self, what: &str, ok: impl Fn(Option<Box4>) -> bool) -> Option<Box4> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let c = self.changed();
            if ok(c) {
                return c;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; the screen differs in {c:?}\n{}",
                self.s.log()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn run(&self, verb: &str) -> String {
        let out = self.s.cli(&[verb]);
        assert!(out.status.success(), "{verb} failed: {}", text(&out.stderr));
        text(&out.stdout)
    }

    /// Takes a whole-screen picture and waits until its card is built.
    fn capture(&mut self) {
        let before = self.s.log().matches("card ready").count();
        self.run("screen");
        self.wait_log(before + 1, "card ready");
    }

    fn wait_log(&self, count: usize, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.s.log().matches(what).count() < count {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what:?}:\n{}",
                self.s.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Moves the pointer onto `to` and waits for the compositor to deliver its `enter`, which comes some time
    /// after the first move; a press before it is lost.
    fn hover(&mut self, to: (f64, f64)) {
        self.input
            .send(&format!("move {} {}", to.0 - 3.0, to.1 - 3.0));
        self.input.send(&format!("move {} {}", to.0, to.1));
        self.input.send("wait 0.4");
    }

    fn click(&mut self, at: (f64, f64)) {
        self.hover(at);
        self.input.send("down");
        self.input.send("wait 0.05");
        self.input.send("up");
    }

    /// Moves the pointer to a place no card or pin covers.
    fn park(&mut self) {
        self.input.send("move 300 300");
        self.input.send("wait 0.3");
    }

    fn file(&self) -> std::path::PathBuf {
        let name = self.s.shots().pop().expect("a file was saved");
        self.s.shots_dir().join(name)
    }

    fn finish(mut self) {
        terminate(&mut self.svc);
    }
}

fn look(cap: &mut Capturer) -> Shot {
    let mut screens = cap.screens(false).expect("screens");
    let screen = screens.remove(0).1.expect("the screen captured");
    let image = to_rgb(&screen.picture).expect("an RGB picture");
    Shot {
        w: image.width,
        h: image.height,
        rgb: image.data,
    }
}

/// How many pixels of an RGB picture of `w` columns differ from the probe window's.
fn mismatches(rgb: &[u8], w: u32) -> usize {
    rgb.chunks(3)
        .enumerate()
        .filter(|(i, p)| **p != probe::pixel(*i as u32 % w, *i as u32 / w))
        .count()
}

fn inside(b: Box4, outer: Box4) -> bool {
    b.0 >= outer.0 && b.1 >= outer.1 && b.2 <= outer.2 && b.3 <= outer.3
}

/// The card's own area, with a little room for its outline and shadow.
fn around_card(slot: u32) -> Box4 {
    let b = card(slot);
    (b.0 - 4, b.1 - 4, b.2 + 4, b.3 + 4)
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn a_saved_still_gets_a_thumbnail_that_slides_away_after_five_seconds() {
    let mut rig = Rig::start();
    assert!(rig.changed().is_none(), "nothing before the capture");
    rig.capture();
    let appeared = Instant::now();
    let seen = rig
        .wait_changed("the thumbnail", |c| {
            c.is_some_and(|b| inside(b, around_card(0)))
        })
        .unwrap();
    // The whole card is there: its left and top edges are where the layout puts them.
    assert!(
        seen.0 <= card(0).0 + 2 && seen.1 <= card(0).1 + 2,
        "{seen:?}"
    );
    rig.shot("01-appear");
    rig.park();
    // Still there well into its time.
    std::thread::sleep(Duration::from_millis(2500));
    assert!(rig.changed().is_some(), "gone after 3 s");
    rig.wait_changed("the thumbnail to go", |c| c.is_none());
    let lasted = appeared.elapsed();
    assert!(
        lasted > Duration::from_millis(4800) && lasted < Duration::from_millis(6500),
        "the thumbnail lasted {lasted:?}"
    );
    println!("MEASURE thumbnail lasted {} ms", lasted.as_millis());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn with_the_setting_off_no_thumbnail_appears_but_the_file_is_saved() {
    let mut rig = Rig::start_with(&Settings {
        show_thumbnail: false,
        show_magnifier: false,
        copy_to_clipboard: true,
        shutter_sound: false,
        ..Settings::default()
    });
    rig.run("screen");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(rig.changed().is_none());
    assert_eq!(rig.s.shots().len(), 1);
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn hovering_keeps_the_card_moves_nothing_and_names_the_button_and_leaving_lets_it_go() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    std::thread::sleep(Duration::from_millis(500));
    let plain = rig.snap();
    rig.hover(card_picture_point(0));
    let hovered = rig.snap();
    rig.shot("02-hover");
    let c = card(0);
    // Inside the outline, right of its rounded corners.
    let differs = |a: &Shot, b: &Shot, from: u32, to: u32| {
        (c.1 + 4..c.3 - 4)
            .flat_map(|y| (c.0 + from..c.0 + to).map(move |x| (x, y)))
            .filter(|(x, y)| a.px(*x, *y) != b.px(*x, *y))
            .count()
    };
    assert_eq!(differs(&plain, &hovered, 12, 230), 0, "the picture changed");
    rig.hover(button(0, PIN));
    let named = rig.snap();
    rig.shot("03-over-a-button");
    let b = button(0, PIN);
    let edge = |s: &Shot| s.px(b.0 as u32 - 14, b.1 as u32);
    assert_ne!(edge(&hovered), edge(&named), "the button is marked");
    assert!(
        differs(&hovered, &named, 150, 230) > 100,
        "the button's name shows beside it"
    );
    // Past the five seconds it would have gone.
    std::thread::sleep(Duration::from_millis(6500));
    assert!(rig.changed().is_some(), "a hovered card stays");
    rig.park();
    rig.wait_changed("the card to go after the pointer left", |c| c.is_none());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn the_copy_button_puts_the_saved_file_on_the_clipboard_and_dismisses_the_card() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(button(0, COPY));
    let saved = fs::read(rig.file()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if rig.s.paste().as_deref() == Some(saved.as_slice()) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the clipboard never got the file:\n{}",
            rig.s.log()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    rig.wait_changed("the card to go", |c| c.is_none());
    rig.finish();
}

/// The words of `text`, one space apart: Tesseract's paragraph breaks do not matter to what was read.
fn words(text: &[u8]) -> String {
    String::from_utf8_lossy(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn the_copy_text_button_puts_the_words_in_the_picture_on_the_clipboard_as_text() {
    *probe::TEXT.lock().unwrap() = vec!["Quarterly report 2026".into(), "Totals are final".into()];
    let mut rig = Rig::start();
    probe::TEXT.lock().unwrap().clear();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(button(0, COPY_TEXT));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let got = rig.s.paste_text().map(|t| words(&t));
        if got.as_deref() == Some("Quarterly report 2026 Totals are final") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the clipboard never got the text (has {got:?}):\n{}",
            rig.s.log()
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        rig.s.paste().is_none(),
        "the picture is not on the clipboard as well"
    );
    rig.wait_changed("the card to go", |c| c.is_none());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn without_tesseract_copy_text_says_what_to_install_and_the_card_stays() {
    *probe::TEXT.lock().unwrap() = vec!["Quarterly report 2026".into()];
    let mut s = Scratch::new();
    // A search path with no Tesseract in it.
    let empty = s.p("no-programs");
    fs::create_dir_all(&empty).unwrap();
    s.service_path = Some(empty.display().to_string());
    let mut rig = Rig::start_on(s, &Settings::default());
    probe::TEXT.lock().unwrap().clear();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(button(0, COPY_TEXT));
    rig.wait_log(1, "copy text failed");
    let log = rig.s.log();
    assert!(
        log.contains("tesseract-ocr"),
        "the failure names the package:\n{log}"
    );
    assert!(rig.s.paste_text().is_none(), "nothing was copied");
    std::thread::sleep(Duration::from_millis(500));
    assert!(rig.changed().is_some(), "the card is still there");
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn the_delete_button_moves_the_file_to_the_trash_and_leaves_undo_for_a_few_seconds() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    let file = rig.file();
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    let bytes = fs::read(&file).unwrap();
    rig.click(button(0, DELETE));
    rig.wait_changed("Deleted in the card's place", |c| {
        c.is_some_and(|c| inside(c, deleted_box(0)))
    });
    rig.shot("06-deleted");
    assert!(!file.exists(), "the file is still in the folder");
    rig.wait_changed("the box to go", |c| c.is_none());
    let trash = rig.s.p("home/data/Trash");
    assert_eq!(fs::read(trash.join("files").join(&name)).unwrap(), bytes);
    let info = fs::read_to_string(trash.join("info").join(format!("{name}.trashinfo"))).unwrap();
    assert!(info.starts_with("[Trash Info]\nPath="), "{info}");
    assert!(info.contains("DeletionDate=20"), "{info}");
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn undo_after_delete_brings_back_the_file_and_the_thumbnail() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    let file = rig.file();
    let bytes = fs::read(&file).unwrap();
    rig.click(button(0, DELETE));
    rig.wait_changed("Deleted in the card's place", |c| {
        c.is_some_and(|c| inside(c, deleted_box(0)))
    });
    rig.input.send("wait 0.5");
    rig.click(undo(0));
    rig.wait_changed("the card to come back", |c| {
        c.is_some_and(|c| c.0 <= card(0).0 + 2 && c.1 <= card(0).1 + 2)
    });
    rig.shot("07-undone");
    assert_eq!(fs::read(&file).unwrap(), bytes);
    let trash = rig.s.p("home/data/Trash");
    assert_eq!(fs::read_dir(trash.join("files")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 0);
    // The card that came back is an ordinary one.
    rig.click(button(0, DELETE));
    rig.wait_changed("Deleted again", |c| {
        c.is_some_and(|c| inside(c, deleted_box(0)))
    });
    assert!(!file.exists());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn delete_works_while_the_text_of_the_same_card_is_being_read() {
    let mut s = Scratch::new();
    // A Tesseract that never finishes; the program that stands in for it records that it started.
    let fake = s.p("fake");
    fs::create_dir_all(&fake).unwrap();
    let started = s.p("started");
    let program = fake.join("tesseract");
    fs::write(
        &program,
        format!(
            "#!/bin/sh\ncat > /dev/null\necho x > '{}'\nexec sleep 120\n",
            started.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    s.service_path = Some(format!("{}:/usr/bin:/bin", fake.display()));
    let mut rig = Rig::start_on(s, &Settings::default());
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    let file = rig.file();
    rig.click(button(0, COPY_TEXT));
    let deadline = Instant::now() + Duration::from_secs(20);
    while !started.exists() {
        assert!(
            Instant::now() < deadline,
            "the read never started:\n{}",
            rig.s.log()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    rig.click(button(0, DELETE));
    rig.wait_changed("Deleted in the card's place", |c| {
        c.is_some_and(|c| inside(c, deleted_box(0)))
    });
    assert!(!file.exists(), "the file was not trashed during the read");
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn a_click_on_the_picture_starts_the_editor_with_edit_and_the_file() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(card_picture_point(0));
    let deadline = Instant::now() + Duration::from_secs(10);
    let argv = loop {
        if let Ok(t) = fs::read_to_string(&rig.editor_argv)
            && t.lines().count() >= 2
        {
            break t;
        }
        assert!(
            Instant::now() < deadline,
            "the editor never started:\n{}",
            rig.s.log()
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let file = rig.file();
    assert_eq!(argv, format!("edit\n{}\n", file.display()));
    rig.wait_changed("the card to go", |c| c.is_none());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn dragging_the_card_into_another_window_drops_the_file_address_there() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    let from = card_picture_point(0);
    rig.hover(from);
    rig.input.send("down");
    rig.input.send("wait 0.1");
    // Up and left, away from the corner: a drag, not a swipe.
    for (x, y) in [
        (from.0 - 20.0, from.1 - 20.0),
        (from.0 - 200.0, from.1 - 200.0),
        (800.0, 500.0),
    ] {
        rig.input.send(&format!("move {x} {y}"));
        rig.input.send("wait 0.1");
    }
    rig.input.send("wait 0.3");
    rig.input.send("up");
    rig.probe.wait(|s| !s.drops.is_empty(), "the drop");
    let file = rig.file();
    let want = format!(
        "file://{}\r\n",
        file.display().to_string().replace(' ', "%20")
    );
    assert_eq!(
        rig.probe.seen(|s| s.drops.clone()),
        vec![want],
        "{}",
        rig.s.log()
    );
    rig.park();
    rig.wait_changed("the card to go after the drop", |c| c.is_none());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn a_flick_to_the_right_dismisses_and_a_short_slow_swipe_does_not() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    let from = card_picture_point(0);
    rig.hover(from);
    // A slow short swipe: the card follows and snaps back.
    rig.input.send("down");
    rig.input.send("wait 0.1");
    rig.input
        .send(&format!("move {} {}", from.0 + 15.0, from.1));
    rig.input.send("wait 0.2");
    rig.input
        .send(&format!("move {} {}", from.0 + 40.0, from.1));
    rig.input.send("wait 0.5");
    rig.shot("04-swipe");
    let moved = rig.changed().expect("the card is on screen");
    assert!(
        moved.0 >= card(0).0 + 35,
        "the card follows the pointer: {moved:?}\n{}",
        rig.s.log()
    );
    rig.input.send("up");
    rig.input.send("wait 0.5");
    let back = rig.changed().expect("it snapped back and stayed");
    assert!(inside(back, around_card(0)), "{back:?}");
    // A flick: 60 px in a few milliseconds.
    rig.hover(from);
    rig.input.send("down");
    rig.input.send("wait 0.1");
    rig.input
        .send(&format!("move {} {}", from.0 + 20.0, from.1));
    rig.input
        .send(&format!("move {} {}", from.0 + 60.0, from.1));
    rig.input.send("up");
    rig.wait_changed("the flicked card to go", |c| c.is_none());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn three_cards_stack_upward_and_a_fourth_pushes_the_oldest_off() {
    let mut rig = Rig::start();
    for n in 1..=3u32 {
        // A new name each second.
        std::thread::sleep(Duration::from_millis(1100));
        rig.capture();
        std::thread::sleep(Duration::from_millis(400));
        let c = rig.wait_changed("the stack", |c| c.is_some()).unwrap();
        assert!(
            c.1 <= card(n - 1).1 + 2,
            "card {n} is above the earlier ones: {c:?}"
        );
    }
    rig.shot("05-stack-of-three");
    let all = rig.changed().unwrap();
    assert!(all.1 <= card(2).1 + 2 && all.3 >= card(0).3 - 2, "{all:?}");
    // Each slot has its own card: between two cards there is the gap.
    let shot = rig.snap();
    for slot in 0..3 {
        let b = card(slot);
        assert!(
            shot.changed_since(&rig.base).is_some_and(
                |_| (b.1..b.3).any(|y| shot.px(b.0 + 110, y) != rig.base.px(b.0 + 110, y))
            ),
            "slot {slot} is empty"
        );
    }
    std::thread::sleep(Duration::from_millis(1100));
    rig.capture();
    std::thread::sleep(Duration::from_millis(400));
    rig.shot("06-fourth-replaces-first");
    let shot = rig.snap();
    let above = card(2).1 - 20;
    assert!(
        (above - 10..above).all(|y| shot.px(card(2).0 + 110, y) == rig.base.px(card(2).0 + 110, y)),
        "a fourth card went above the third slot"
    );
    assert!(rig.s.log().matches("card ready").count() == 4);
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn a_new_capture_does_not_contain_the_earlier_thumbnail() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    std::thread::sleep(Duration::from_millis(1100));
    rig.run("screen");
    let shots = rig.s.shots();
    assert_eq!(shots.len(), 2);
    for name in &shots {
        let (w, h, _, data) = decode(&fs::read(rig.s.shots_dir().join(name)).unwrap());
        assert_eq!((w, h), (W, H));
        let bad = mismatches(&data, w);
        assert_eq!(bad, 0, "{name}: {bad} pixels are not the window's");
    }
    // The thumbnails come back afterwards.
    rig.wait_changed("the cards to return", |c| {
        c.is_some_and(|b| b.1 <= card(1).1 + 2)
    });
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn a_selection_opens_without_the_thumbnail_in_the_frozen_picture() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.run("region");
    // Enter takes the whole screen.
    rig.wait_log(1, "selection shown");
    for line in rig
        .s
        .log()
        .lines()
        .filter(|l| l.contains("hidden in") || l.contains("selection shown"))
    {
        println!("MEASURE {line}");
    }
    rig.input.send("key enter");
    let deadline = Instant::now() + Duration::from_secs(10);
    while rig.s.shots().len() < 2 {
        assert!(
            Instant::now() < deadline,
            "no second file:\n{}",
            rig.s.log()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let shots = rig.s.shots();
    let (_, _, _, data) = decode(&fs::read(rig.s.shots_dir().join(shots.last().unwrap())).unwrap());
    let bad = mismatches(&data, W);
    assert_eq!(bad, 0, "{bad} pixels are not the window's");
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn typing_in_another_window_is_not_disturbed_by_a_thumbnail() {
    let mut rig = Rig::start_with(&Settings {
        show_thumbnail: std::env::var_os("NOTHUMB").is_none(),
        show_magnifier: false,
        copy_to_clipboard: true,
        shutter_sound: false,
        ..Settings::default()
    });
    // Give the window the keyboard with a click, as a user working in it would have.
    rig.click((300.0, 300.0));
    rig.probe
        .wait(|s| s.focused, "the window to have the keyboard");
    if std::env::var_os("NOTHUMB").is_some() {
        rig.run("screen");
        std::thread::sleep(Duration::from_secs(1));
    } else {
        rig.capture();
        rig.wait_changed("the thumbnail", |c| c.is_some());
    }
    rig.probe
        .seen(|s| assert!(s.focused, "the thumbnail took the keyboard"));
    rig.input.send("text ab");
    rig.input.send("wait 0.3");
    rig.hover(card_picture_point(0));
    rig.input.send("text cd");
    rig.input.send("wait 0.3");
    let (keys, lost) = rig.probe.seen(|s| (s.keys.clone(), s.lost_focus));
    // q=16 w=17 e=18 ... a=30 b=48 c=46 d=32
    assert_eq!(keys, vec![30, 48, 46, 32], "keys reached the other window");
    assert!(!lost, "the other window lost the keyboard at some point");
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn a_pin_stays_above_moves_with_a_drag_resizes_with_the_wheel_and_closes_with_escape() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(button(0, PIN));
    rig.park();
    // The card goes; the pin is centered at half the screen: 960 x 540.
    let pin = rig
        .wait_changed("the pin alone", |c| c == Some((480, 270, 1440, 810)))
        .unwrap();
    assert_eq!(pin, (480, 270, 1440, 810));
    rig.shot("07-pin");
    // Drag by 100, 50.
    rig.hover((700.0, 400.0));
    rig.input.send("down");
    rig.input.send("wait 0.1");
    for (x, y) in [(740.0, 420.0), (800.0, 450.0)] {
        rig.input.send(&format!("move {x} {y}"));
        rig.input.send("wait 0.1");
    }
    rig.input.send("up");
    let moved = rig
        .wait_changed("the pin to move", |c| c == Some((580, 320, 1540, 860)))
        .unwrap();
    assert_eq!(moved, (580, 320, 1540, 860));
    rig.shot("08-pin-moved");
    // Two notches up at (800, 450) enlarge it by 1.1 twice around that point: 960 x 540 becomes 1162 x 653.
    rig.input.send("scroll -2");
    let grown = rig
        .wait_changed("the pin to grow", |c| c == Some((534, 293, 1696, 946)))
        .unwrap();
    assert_eq!(grown, (534, 293, 1696, 946));
    rig.shot("09-pin-resized");
    // Escape goes to the pin once it has the keyboard from the click.
    rig.input.send("key esc");
    rig.wait_changed("the pin to close with Escape", |c| c.is_none());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn a_double_click_closes_a_pin() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(button(0, PIN));
    rig.park();
    rig.wait_changed("the pin alone", |c| c == Some((480, 270, 1440, 810)));
    rig.hover((900.0, 500.0));
    for _ in 0..2 {
        rig.input.send("down");
        rig.input.send("wait 0.03");
        rig.input.send("up");
        rig.input.send("wait 0.08");
    }
    rig.wait_changed("the pin to close", |c| c.is_none());
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn the_service_goes_back_to_its_idle_size_when_the_last_card_is_gone() {
    let mut rig = Rig::start();
    let rss = |pid: u32| -> u64 {
        let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        status
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .and_then(|v| v.trim().trim_end_matches(" kB").trim().parse().ok())
            .unwrap()
    };
    let pid = rig.svc.id();
    let idle = rss(pid);
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    let shown = rss(pid);
    rig.wait_changed("the card to go", |c| c.is_none());
    std::thread::sleep(Duration::from_millis(500));
    let after = rss(pid);
    println!("MEMORY idle {idle} kB, with a card {shown} kB, after {after} kB");
    assert!(
        after <= idle + 6_000,
        "the service kept {} kB after the card went",
        after - idle
    );
    rig.finish();
}
