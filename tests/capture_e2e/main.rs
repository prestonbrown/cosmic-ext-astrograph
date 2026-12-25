//! End-to-end capture tests against a nested cosmic-comp. They need one, so they are ignored by default and run
//! by `tools/capture-check.sh`, which starts the compositor, runs `cargo test --test capture_e2e -- --ignored`
//! inside it, and fails if fewer tests ran than there are here. Run on their own without a compositor they
//! fail on connecting; they never skip.

mod client;

use client::{Options, TestWindow, alpha_pixel, pattern};
use cosmic_ext_astrograph::capture::{
    Capturer, Error, Image, Screen, Transform, WindowId, WindowInfo, to_rgb, to_rgba,
};
use std::process::Command;
use std::time::{Duration, Instant};

const OUTPUT_PIXELS: (u32, u32) = (1920, 1080);

fn capturer() -> Capturer {
    cosmic_ext_astrograph::testing::require_private_compositor();
    Capturer::connect().expect("connect to the nested compositor (run tools/capture-check.sh)")
}

fn only_screen(capturer: &mut Capturer, pointer: bool) -> Screen {
    let mut screens = capturer.screens(pointer).expect("screens");
    assert_eq!(screens.len(), 1, "the nested compositor has one screen");
    screens.remove(0).1.expect("the screen captured")
}

/// Sets the nested output's scale and waits until the capturer sees it.
fn set_scale(capturer: &mut Capturer, name: &str, scale: f64) {
    let status = Command::new("cosmic-randr")
        .args(["mode", "--scale", &scale.to_string(), name])
        .args([OUTPUT_PIXELS.0.to_string(), OUTPUT_PIXELS.1.to_string()])
        .status()
        .expect("run cosmic-randr");
    assert!(status.success(), "cosmic-randr failed");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let screen = only_screen(capturer, false);
        if screen.scale == scale {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "scale stayed {} instead of {scale}",
            screen.scale
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Number of pixels that differ from `expected(x, y)` (RGB), and the first such position.
fn rgb_mismatches(
    picture: &cosmic_ext_astrograph::capture::Picture,
    expected: impl Fn(u32, u32) -> [u8; 3],
) -> (usize, Option<(u32, u32)>) {
    differing(&to_rgb(picture).expect("to_rgb"), |x, y, px| {
        px != expected(x, y)
    })
}

/// Number of pixels of an RGB image that `differs` picks out, and the first such position.
fn differing(
    image: &Image,
    differs: impl Fn(u32, u32, [u8; 3]) -> bool,
) -> (usize, Option<(u32, u32)>) {
    let mut count = 0;
    let mut first = None;
    for y in 0..image.height {
        for x in 0..image.width {
            let i = (y * image.width + x) as usize * 3;
            let px = [image.data[i], image.data[i + 1], image.data[i + 2]];
            if differs(x, y, px) {
                count += 1;
                first.get_or_insert((x, y));
            }
        }
    }
    (count, first)
}

/// Captures the screen until it shows `expected` exactly, or fails after a few seconds.
fn expect_screen_shows(capturer: &mut Capturer, expected: impl Fn(u32, u32) -> [u8; 3]) -> Screen {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let screen = only_screen(capturer, false);
        let (bad, first) = rgb_mismatches(&screen.picture, &expected);
        if bad == 0 {
            return screen;
        }
        assert!(
            Instant::now() < deadline,
            "{bad} pixels differ, first at {first:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn a_full_screen_pattern_comes_back_exactly_at_scales_1_1_5_and_2() {
    let mut capturer = capturer();
    let name = only_screen(&mut capturer, false).name;
    for scale in [1.0, 1.5, 2.0] {
        set_scale(&mut capturer, &name, scale);
        let window = TestWindow::open(Options {
            seed: 7,
            fullscreen: true,
            ..Options::default()
        });
        let drawn = window.wait_drawn(Some(OUTPUT_PIXELS));
        assert_eq!(drawn.scale120, (scale * 120.0) as u32);

        let screen = expect_screen_shows(&mut capturer, |x, y| pattern(7, x, y));
        let logical = (1920.0 / scale, 1080.0 / scale);
        assert_eq!(
            (screen.logical.w, screen.logical.h),
            logical,
            "scale {scale}"
        );
        assert_eq!(screen.scale, scale);
        assert_eq!(screen.picture.upright_size(), OUTPUT_PIXELS);
        assert_eq!(screen.picture.stride(), screen.picture.width() * 4);
        // cosmic-comp's nested output is flipped upside down; to_rgb undid that.
        assert_eq!(screen.picture.transform(), Transform::Flipped180);
        drop(window);
    }
    set_scale(&mut capturer, &name, 1.0);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn a_window_covered_by_another_still_returns_its_own_contents() {
    let mut capturer = capturer();
    let behind = TestWindow::open(Options {
        seed: 11,
        ..Options::default()
    });
    let behind_drawn = behind.wait_drawn(None);
    let cover = TestWindow::open(Options {
        seed: 12,
        fullscreen: true,
        ..Options::default()
    });
    cover.wait_drawn(Some(OUTPUT_PIXELS));

    // The screen shows only the covering window.
    expect_screen_shows(&mut capturer, |x, y| pattern(12, x, y));

    let windows = capturer.windows().expect("windows");
    let behind_info =
        find_window_of_size(&windows, behind_drawn.logical).expect("the covered window is listed");
    let picture = capturer
        .window(&behind_info.id, false)
        .expect("capture the covered window");
    let (bad, first) = rgb_mismatches(&picture, |x, y| pattern(11, x, y));
    assert_eq!(
        bad, 0,
        "covered window differs from its own pattern, first at {first:?}"
    );
    assert_eq!(
        picture.upright_size(),
        (behind_drawn.logical.0 as u32, behind_drawn.logical.1 as u32)
    );

    let cover_info =
        find_window_of_size(&windows, (1920, 1080)).expect("the covering window is listed");
    let picture = capturer
        .window(&cover_info.id, false)
        .expect("capture the covering window");
    assert_eq!(rgb_mismatches(&picture, |x, y| pattern(12, x, y)).0, 0);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn a_window_has_the_real_pixels_of_its_screen_at_every_scale() {
    let mut capturer = capturer();
    let name = only_screen(&mut capturer, false).name;
    for (scale, size) in [
        (1.0, (400, 300)),
        (1.25, (500, 375)),
        (1.5, (600, 450)),
        (2.0, (800, 600)),
    ] {
        set_scale(&mut capturer, &name, scale);
        let window = TestWindow::open(Options {
            seed: 17,
            block: 4,
            ..Options::default()
        });
        window.wait_drawn(Some(size));
        let info = wait_for_windows(&mut capturer, 1).remove(0);
        let picture = capturer.window(&info.id, false).expect("capture");
        assert_eq!(picture.upright_size(), size, "scale {scale}");
        // The compositor draws the mark of the focused window over the edge, and corners are round.
        let edge = |x: u32, y: u32| x.min(y).min(size.0 - 1 - x).min(size.1 - 1 - y) < 16;
        let image = to_rgb(&picture).unwrap();
        let (bad, first) = differing(&image, |x, y, px| {
            !edge(x, y) && px != pattern(17, x / 4, y / 4)
        });
        assert_eq!(bad, 0, "scale {scale}: first at {first:?}");
        drop(window);
        wait_for_windows(&mut capturer, 0);
    }
    set_scale(&mut capturer, &name, 1.0);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn a_partly_covered_window_on_a_scaled_screen_shows_nothing_of_the_other() {
    let mut capturer = capturer();
    let name = only_screen(&mut capturer, false).name;
    set_scale(&mut capturer, &name, 2.0);
    let open = |seed| {
        let window = TestWindow::open(Options {
            seed,
            block: 24,
            ..Options::default()
        });
        window.wait_drawn(Some((800, 600)));
        window
    };
    let _behind = open(41);
    let behind = wait_for_windows(&mut capturer, 1).remove(0);
    let _cover = open(42);
    let cover = wait_for_windows(&mut capturer, 2)
        .into_iter()
        .find(|w| w.id != behind.id)
        .expect("the second window is listed");
    let (dx, dy) = (cover.rect.x - behind.rect.x, cover.rect.y - behind.rect.y);
    assert!(
        dx > 0.0 && dx < 200.0 && dy > 0.0 && dy < 200.0,
        "the second window covers the larger part of the first: {dx}, {dy}"
    );
    let picture = capturer.window(&behind.id, false).expect("capture");
    assert_eq!(picture.upright_size(), (800, 600));
    // The middle of each square has its color, whether it was enlarged or is a real pixel in a light shadow.
    let image = to_rgb(&picture).unwrap();
    let (bad, first) = differing(&image, |x, y, px| {
        let middle = x % 24 == 12 && y % 24 == 12;
        let want = pattern(41, x / 24, y / 24);
        middle && (0..3).any(|c| px[c].abs_diff(want[c]) > 8)
    });
    assert_eq!(bad, 0, "first at {first:?}");
    set_scale(&mut capturer, &name, 1.0);
}

fn find_window_of_size(windows: &[WindowInfo], size: (i32, i32)) -> Option<&WindowInfo> {
    windows
        .iter()
        .find(|w| (w.rect.w as i32, w.rect.h as i32) == size)
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn windows_come_with_rectangles_and_most_recently_used_first() {
    let mut capturer = capturer();
    let screen = only_screen(&mut capturer, false);
    assert!(
        capturer.windows().unwrap().is_empty(),
        "no windows are open before the test"
    );

    let first = TestWindow::open(Options {
        seed: 21,
        ..Options::default()
    });
    first.wait_drawn(None);
    wait_for_windows(&mut capturer, 1);
    let second = TestWindow::open(Options {
        seed: 22,
        ..Options::default()
    });
    second.wait_drawn(None);
    let third = TestWindow::open(Options {
        seed: 23,
        ..Options::default()
    });
    third.wait_drawn(None);
    let windows = wait_for_windows(&mut capturer, 3);

    // Each new window takes focus, so the newest is first.
    assert!(
        windows[0].active,
        "the newest window is active: {windows:?}"
    );
    assert_eq!(windows.iter().filter(|w| w.active).count(), 1);
    let drawn = [
        first.wait_drawn(None),
        second.wait_drawn(None),
        third.wait_drawn(None),
    ];
    let sizes: Vec<_> = windows
        .iter()
        .map(|w| (w.rect.w as i32, w.rect.h as i32))
        .collect();
    // Tiled windows differ in size from one another after the third opens; every rectangle is inside the screen.
    for w in &windows {
        assert_eq!(w.screen, screen.name);
        // The windows draw 400x300 and are not resized.
        assert_eq!((w.rect.w, w.rect.h), (400.0, 300.0), "{w:?}");
        assert!(w.rect.x >= 0.0 && w.rect.y >= 0.0, "{w:?}");
        assert!(
            w.rect.x + w.rect.w <= screen.logical.w && w.rect.y + w.rect.h <= screen.logical.h,
            "{w:?}"
        );
    }
    // The newest window is first, and the other two follow in some order: the compositor decides which of
    // them took focus earlier. All three are distinct windows with their own patterns.
    let seeds: Vec<u32> = windows
        .iter()
        .map(|w| {
            let picture = capturer.window(&w.id, false).expect("capture");
            [21, 22, 23]
                .into_iter()
                .find(|seed| rgb_mismatches(&picture, |x, y| pattern(*seed, x, y)).0 == 0)
                .expect("a window shows one of the patterns")
        })
        .collect();
    assert_eq!(seeds[0], 23, "sizes {sizes:?}, drawn {drawn:?}");
    let mut sorted = seeds.clone();
    sorted.sort();
    assert_eq!(sorted, [21, 22, 23]);

    // Closing the active window hands focus to another, which moves to the front.
    drop(third);
    let after = wait_for_windows(&mut capturer, 2);
    assert!(
        !after.iter().any(|w| w.id == windows[0].id),
        "a closed window is no longer listed"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let list = capturer.windows().unwrap();
        if list.first().is_some_and(|w| w.active) {
            assert_eq!(list.iter().filter(|w| w.active).count(), 1);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no window took focus after the active one closed: {list:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(second);
    drop(first);
}

fn wait_for_windows(capturer: &mut Capturer, count: usize) -> Vec<WindowInfo> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let windows = capturer.windows().expect("windows");
        if windows.len() == count {
            return windows;
        }
        assert!(
            Instant::now() < deadline,
            "expected {count} windows, have {}",
            windows.len()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn a_window_that_changes_size_is_listed_with_its_new_rectangle_and_captured_at_the_new_size() {
    let mut capturer = capturer();
    let window = TestWindow::open(Options {
        seed: 81,
        ..Options::default()
    });
    window.wait_drawn(None);
    let id = wait_for_windows(&mut capturer, 1)[0].id.clone();
    window.set_fullscreen(true);
    window.wait_drawn(Some(OUTPUT_PIXELS));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let list = capturer.windows().unwrap();
        if (list[0].rect.w, list[0].rect.h) == (1920.0, 1080.0) {
            assert_eq!(list[0].id, id, "the id stays the same through a resize");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "rectangle stayed {:?}",
            list[0].rect
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let picture = capturer.window(&id, false).unwrap();
    assert_eq!(rgb_mismatches(&picture, |x, y| pattern(81, x, y)).0, 0);
    assert_eq!(picture.upright_size(), OUTPUT_PIXELS);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn a_window_with_transparent_corners_keeps_its_alpha() {
    let mut capturer = capturer();
    let window = TestWindow::open(Options {
        seed: 31,
        alpha: true,
        ..Options::default()
    });
    let drawn = window.wait_drawn(None);
    let windows = wait_for_windows(&mut capturer, 1);
    let picture = capturer.window(&windows[0].id, false).expect("capture");
    assert!(
        picture.format().has_alpha(),
        "window pictures keep alpha: {:?}",
        picture.format()
    );
    assert_eq!(
        picture.upright_size(),
        (drawn.logical.0 as u32, drawn.logical.1 as u32)
    );
    let image = to_rgba(&picture).unwrap();
    let mut bad = 0;
    let mut first = None;
    for y in 0..image.height {
        for x in 0..image.width {
            let i = (y * image.width + x) as usize * 4;
            if image.data[i..i + 4] != alpha_pixel(31, x, y) {
                bad += 1;
                first.get_or_insert((x, y, image.data[i..i + 4].to_vec(), alpha_pixel(31, x, y)));
            }
        }
    }
    assert_eq!(bad, 0, "{bad} RGBA pixels differ, first {first:?}");
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn a_closed_window_is_gone() {
    let mut capturer = capturer();
    assert_eq!(
        capturer
            .window(&WindowId("never existed".into()), false)
            .unwrap_err(),
        Error::NoSuchWindow
    );
    let window = TestWindow::open(Options {
        seed: 41,
        ..Options::default()
    });
    window.wait_drawn(None);
    let id = wait_for_windows(&mut capturer, 1)[0].id.clone();
    drop(window);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !capturer.windows().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "the closed window stayed listed");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        capturer.window(&id, false).unwrap_err(),
        Error::NoSuchWindow
    );
}

fn rss_kb(pid: &str) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("read /proc status");
    let line = status
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .expect("VmRSS line");
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn open_fds() -> usize {
    std::fs::read_dir("/proc/self/fd").unwrap().count()
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn thirty_captures_grow_neither_the_compositor_nor_us() {
    let comp = std::env::var("ASTROGRAPH_COMP_PID")
        .expect("ASTROGRAPH_COMP_PID names the compositor process");
    let mut capturer = capturer();
    let window = TestWindow::open(Options {
        seed: 51,
        fullscreen: true,
        ..Options::default()
    });
    window.wait_drawn(Some(OUTPUT_PIXELS));
    let windows = wait_for_windows(&mut capturer, 1);
    let id = windows[0].id.clone();

    let round = |capturer: &mut Capturer| {
        // The pictures are dropped at the end of each call, as the service does after saving.
        only_screen(capturer, true);
        capturer.window(&id, false).expect("window");
    };
    for _ in 0..5 {
        round(&mut capturer);
    }
    let (comp_before, own_before, fds_before) = (rss_kb(&comp), rss_kb("self"), open_fds());
    for _ in 0..30 {
        round(&mut capturer);
    }
    let (comp_after, own_after, fds_after) = (rss_kb(&comp), rss_kb("self"), open_fds());
    eprintln!(
        "cosmic-comp RSS {comp_before} -> {comp_after} kB, ours {own_before} -> {own_after} kB, fds {fds_before} -> {fds_after}"
    );
    // One leaked screen picture is 8100 kB, so a leak of even a few of the 60 captures shows.
    assert!(
        comp_after < comp_before + 6000,
        "cosmic-comp grew {} kB",
        comp_after as i64 - comp_before as i64
    );
    assert!(
        own_after < own_before + 6000,
        "we grew {} kB",
        own_after as i64 - own_before as i64
    );
    assert_eq!(fds_after, fds_before, "file descriptors leaked");
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn the_pointer_option_is_accepted_for_screens_and_windows() {
    let mut capturer = capturer();
    let window = TestWindow::open(Options {
        seed: 61,
        fullscreen: true,
        ..Options::default()
    });
    window.wait_drawn(Some(OUTPUT_PIXELS));
    let id = wait_for_windows(&mut capturer, 1)[0].id.clone();
    let with = only_screen(&mut capturer, true);
    assert_eq!(with.picture.upright_size(), OUTPUT_PIXELS);
    capturer.window(&id, true).expect("window with pointer");
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
}

/// Times `screens()` and `to_rgb` on a full screen of pattern pixels, at whatever size the nested output has.
#[test]
#[ignore = "needs a nested cosmic-comp: tools/capture-check.sh"]
fn timing_of_screens_and_conversion() {
    let mut capturer = capturer();
    let size = only_screen(&mut capturer, false).picture.upright_size();
    let window = TestWindow::open(Options {
        seed: 71,
        fullscreen: true,
        ..Options::default()
    });
    window.wait_drawn(Some(size));
    expect_screen_shows(&mut capturer, |x, y| pattern(71, x, y));
    let mut capture_ms = Vec::new();
    let mut convert_ms = Vec::new();
    let mut first = 0.0;
    for i in 0..31 {
        let begun = Instant::now();
        let mut screens = capturer.screens(false).expect("screens");
        let elapsed = begun.elapsed().as_secs_f64() * 1000.0;
        let screen = screens.remove(0).1.expect("screen");
        let begun = Instant::now();
        let image = to_rgb(&screen.picture).expect("to_rgb");
        let converted = begun.elapsed().as_secs_f64() * 1000.0;
        assert_eq!((image.width, image.height), size);
        if i == 0 {
            first = elapsed;
        } else {
            capture_ms.push(elapsed);
            convert_ms.push(converted);
        }
    }
    capture_ms.sort_by(f64::total_cmp);
    convert_ms.sort_by(f64::total_cmp);
    println!(
        "TIMING {}x{} first {first:.1} ms, screens() p50 {:.1} p95 {:.1} max {:.1} ms, to_rgb p50 {:.1} p95 {:.1} ms (30 runs)",
        size.0,
        size.1,
        percentile(&capture_ms, 0.5),
        percentile(&capture_ms, 0.95),
        capture_ms[capture_ms.len() - 1],
        percentile(&convert_ms, 0.5),
        percentile(&convert_ms, 0.95),
    );
}
