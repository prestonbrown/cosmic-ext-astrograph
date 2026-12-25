//! End-to-end tests of the real binary against a nested cosmic-comp. They need one, so they are ignored by
//! default and run by `tools/service-check.sh`, which starts the compositor, runs
//! `cargo test --test service_e2e -- --ignored` inside it, and fails if fewer tests ran than exist here. Run on
//! their own without a compositor they fail; they never skip.
//!
//! Every test uses its own scratch HOME and XDG folders and its own socket. The service talks to the nested
//! compositor and to the private bus of the virtual desktop only.

#[allow(dead_code)]
#[path = "../capture_e2e/client.rs"]
mod client;

mod scratch;

use client::{Options, TestWindow, pattern};
use cosmic_ext_astrograph::settings::{SaveTo, Settings};
use scratch::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Runs `screen` until the newest saved file shows the pattern exactly (the window may not be on screen yet),
/// then returns that file's bytes.
fn screen_until_pattern(s: &Scratch, seed: u32) -> Vec<u8> {
    capture_until_pattern(s, &["screen"], seed, Duration::from_millis(100))
}

/// Runs the capture command until the newest saved file shows the pattern exactly. `pause` goes between tries;
/// the one-key captures need more than their repeat guard (0.6 s) or a retry is turned away.
fn capture_until_pattern(s: &Scratch, args: &[&str], seed: u32, pause: Duration) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let out = s.cli(args);
        assert!(
            out.status.success(),
            "{args:?} failed: {}",
            text(&out.stderr)
        );
        let newest = s.shots().pop().expect("a file was saved");
        let bytes = fs::read(s.shots_dir().join(newest)).unwrap();
        let (bad, first) = mismatches(&bytes, |x, y| pattern(seed, x, y));
        if bad == 0 {
            return bytes;
        }
        assert!(
            Instant::now() < deadline,
            "{bad} pixels differ, first at {first:?}"
        );
        std::thread::sleep(pause);
    }
}

fn fullscreen_window(seed: u32) -> TestWindow {
    let w = TestWindow::open(Options {
        seed,
        fullscreen: true,
        alpha: false,
        block: 1,
    });
    w.wait_drawn(None);
    w
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn screen_saves_the_exact_pattern_and_the_clipboard_returns_the_same_bytes() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    let _window = fullscreen_window(5);
    let file = screen_until_pattern(&s, 5);
    let (w, h, _, _) = decode(&file);
    assert_eq!((w, h), (1920, 1080));
    let pasted = s.paste().expect("the clipboard offers image/png");
    assert_eq!(pasted, file, "the clipboard holds the saved bytes");
    assert_eq!(s.paste().unwrap(), file, "a second reader gets them too");
    assert!(s.log().contains("delivered"), "{}", s.log());
    terminate(&mut svc);
}

const AFTER_REPEAT_GUARD: Duration = Duration::from_millis(750);

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn desktop_with_one_screen_saves_the_exact_pattern_and_copy_saves_no_file() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    let _window = fullscreen_window(11);
    let file = capture_until_pattern(&s, &["desktop"], 11, AFTER_REPEAT_GUARD);
    assert_eq!(s.paste().expect("the clipboard has the picture"), file);
    let saved = s.shots().len();
    std::thread::sleep(AFTER_REPEAT_GUARD);
    let out = s.cli(&["desktop", "--copy"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(s.shots().len(), saved, "--copy saves no file");
    let copied = s.paste().expect("the clipboard has the picture");
    assert_eq!(mismatches(&copied, |x, y| pattern(11, x, y)).0, 0);
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn a_desktop_key_pressed_twice_quickly_saves_one_picture() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    assert!(s.cli(&["desktop"]).status.success());
    let second = s.cli(&["desktop"]);
    assert!(second.status.success());
    assert!(
        text(&second.stdout).starts_with("ignored"),
        "{}",
        text(&second.stdout)
    );
    assert_eq!(s.shots().len(), 1);
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn window_active_saves_the_focused_windows_own_pixels() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    let window = TestWindow::open(Options {
        seed: 12,
        fullscreen: false,
        alpha: false,
        block: 1,
    });
    let drawn = window.wait_drawn(None);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let out = s.cli(&["window", "--active"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let newest = s.shots().pop().expect("a file was saved");
        let bytes = fs::read(s.shots_dir().join(newest)).unwrap();
        let (w, h, color, data) = decode(&bytes);
        assert_eq!((w, h), drawn.pixels);
        let channels = if color == png::ColorType::Rgba { 4 } else { 3 };
        let bad = (0..w * h)
            .filter(|i| {
                let (x, y) = (i % w, i / w);
                let at = *i as usize * channels;
                data[at..at + 3] != client::pattern(12, x, y)
                    || (channels == 4 && data[at + 3] != 255)
            })
            .count();
        if bad == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "{bad} pixels differ");
        std::thread::sleep(AFTER_REPEAT_GUARD);
    }
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn window_active_keeps_the_transparent_corners() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    let window = TestWindow::open(Options {
        seed: 13,
        fullscreen: false,
        alpha: true,
        block: 1,
    });
    window.wait_drawn(None);
    let deadline = Instant::now() + Duration::from_secs(15);
    let file = loop {
        let out = s.cli(&["window", "--active"]);
        if out.status.success() {
            let newest = s.shots().pop().expect("a file was saved");
            let bytes = fs::read(s.shots_dir().join(newest)).unwrap();
            let (_, _, color, data) = decode(&bytes);
            if color == png::ColorType::Rgba && data[3] == 0 {
                break bytes;
            }
        }
        assert!(
            Instant::now() < deadline,
            "no transparent corner: {}",
            text(&out.stderr)
        );
        std::thread::sleep(AFTER_REPEAT_GUARD);
    };
    let (w, _, _, data) = decode(&file);
    let at = |x: u32, y: u32| {
        let i = (y * w + x) as usize * 4;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    };
    assert_eq!(at(0, 0), [0, 0, 0, 0]);
    assert_eq!(at(20, 20), client::alpha_pixel(13, 20, 20));
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn window_active_without_a_focused_window_saves_nothing_and_notifies() {
    let mut s = Scratch::new();
    let (_daemon, notices) = notification_daemon(&s.bus);
    let mut svc = s.serve();
    let out = s.cli(&["window", "--active"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(s.shots().is_empty());
    let n = notices
        .recv_timeout(Duration::from_secs(5))
        .expect("a notification");
    assert_eq!(n.summary, "Nothing to capture");
    assert_eq!(
        n.body,
        "No window has the focus. Click a window, then press the key again."
    );
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn each_data_control_protocol_serves_the_clipboard_on_its_own() {
    for word in ["ext", "wlr"] {
        let mut s = Scratch::new();
        s.extra.push(("ASTROGRAPH_DATA_CONTROL", word.to_owned()));
        let mut svc = s.serve();
        assert!(s.cli(&["screen"]).status.success());
        let file = fs::read(s.shots_dir().join(&s.shots()[0])).unwrap();
        assert_eq!(s.paste().unwrap_or_default(), file, "{word}");
        let wanted = if word == "ext" {
            "ext-data-control-v1"
        } else {
            "zwlr-data-control-v1"
        };
        assert!(
            s.log()
                .contains(&format!("clipboard offered through {wanted}")),
            "{word}: {}",
            s.log()
        );
        terminate(&mut svc);
    }
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn a_slow_reader_and_a_dead_reader_do_not_block_the_service_or_other_readers() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    let _window = fullscreen_window(6);
    let file = screen_until_pattern(&s, 6);
    assert!(
        file.len() > 1 << 20,
        "the picture must be bigger than a pipe"
    );
    // A reader that never reads its end of the pipe.
    let mut slow = s
        .command("wl-paste", &["--no-newline", "--type", "image/png"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // A reader that dies as soon as it has started.
    let mut dead = s
        .command("wl-paste", &["--no-newline", "--type", "image/png"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let _ = dead.kill();
    let _ = dead.wait();
    let begun = Instant::now();
    let status = s.cli(&["status"]);
    assert!(
        begun.elapsed() < Duration::from_millis(500),
        "status was slow"
    );
    assert_eq!(text(&status.stdout), "idle\n");
    assert_eq!(
        s.paste().expect("another reader still gets the picture"),
        file
    );
    // The service still captures while the slow reader holds its pipe.
    let out = s.cli(&["screen"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let _ = slow.kill();
    let _ = slow.wait();
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn a_read_only_folder_still_copies_notifies_and_exits_with_an_error() {
    let mut s = Scratch::new();
    let (_daemon, notices) = notification_daemon(&s.bus);
    let mut svc = s.serve();
    let _window = fullscreen_window(7);
    // Wait until the window is on screen using a normal save.
    screen_until_pattern(&s, 7);
    let ro = s.p("ro");
    fs::create_dir(&ro).unwrap();
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
    s.set_settings(&Settings {
        save_to: SaveTo::Folder(ro.clone()),
        ..Settings::default()
    });
    while notices.try_recv().is_ok() {}
    let out = s.cli(&["screen"]);
    assert_eq!(out.status.code(), Some(1));
    let err = text(&out.stderr);
    assert!(
        err.contains("Could not save the screenshot: Astrograph has no permission"),
        "{err}"
    );
    assert!(err.contains("It is on the clipboard."), "{err}");
    assert_eq!(fs::read_dir(&ro).unwrap().count(), 0, "nothing was written");
    let pasted = s.paste().expect("the picture was copied anyway");
    assert_eq!(mismatches(&pasted, |x, y| pattern(7, x, y)).0, 0);
    let n = notices
        .recv_timeout(Duration::from_secs(5))
        .expect("a notification");
    assert_eq!(n.app, "Astrograph");
    assert_eq!(n.summary, "Screenshot problem");
    assert!(
        n.body.starts_with("Could not save the screenshot: "),
        "{}",
        n.body
    );
    assert!(
        !n.body.contains(ro.to_str().unwrap()),
        "no paths in notifications"
    );
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn an_unreachable_compositor_is_a_notification_with_a_plain_sentence() {
    let mut s = Scratch::new();
    let (_daemon, notices) = notification_daemon(&s.bus);
    s.wayland = s.p("run/no-such-display").to_string_lossy().into_owned();
    let mut svc = s.serve();
    let out = s.cli(&["screen"]);
    assert_eq!(out.status.code(), Some(1));
    let n = notices
        .recv_timeout(Duration::from_secs(5))
        .expect("a notification");
    assert_eq!(n.summary, "Could not take the screenshot");
    assert_eq!(
        n.body,
        "Astrograph could not reach the compositor. Try again, or log out and back in."
    );
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn no_notification_is_shown_when_a_capture_succeeds() {
    let mut s = Scratch::new();
    let (_daemon, notices) = notification_daemon(&s.bus);
    let mut svc = s.serve();
    let out = s.cli(&["screen"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(notices.recv_timeout(Duration::from_millis(500)).is_err());
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn captures_in_quick_succession_each_get_their_own_file() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    for _ in 0..8 {
        assert!(s.cli(&["screen"]).status.success());
    }
    let names = s.shots();
    assert_eq!(names.len(), 8, "{names:?}");
    let stamps: std::collections::HashSet<&str> = names
        .iter()
        .map(|n| n.split(" (").next().unwrap().trim_end_matches(".png"))
        .collect();
    assert!(
        stamps.len() < names.len(),
        "8 captures finished within fewer than 8 seconds: {names:?}"
    );
    assert!(names.iter().any(|n| n.contains(" (2).png")), "{names:?}");
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn a_restarted_service_captures_again_and_the_old_clipboard_goes_with_the_old_service() {
    let mut s = Scratch::new();
    let mut first = s.serve();
    assert!(s.cli(&["screen"]).status.success());
    assert!(s.paste().is_some());
    assert!(terminate(&mut first).success());
    assert!(
        s.paste().is_none(),
        "the clipboard offered by a dead service is gone"
    );
    let mut second = s.serve();
    assert!(s.cli(&["screen"]).status.success());
    assert!(s.paste().is_some());
    assert_eq!(s.shots().len(), 2);
    terminate(&mut second);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn a_service_that_was_killed_leaves_a_stale_socket_and_the_next_client_replaces_it() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    unsafe { libc::kill(svc.id() as i32, libc::SIGKILL) };
    let _ = svc.wait();
    assert!(s.socket().exists(), "SIGKILL leaves the socket behind");
    let out = s.cli(&["screen"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(s.shots().len(), 1);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn sigterm_removes_the_socket_and_the_lock_and_the_clipboard() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    assert!(s.cli(&["screen"]).status.success());
    assert!(s.paste().is_some());
    let status = terminate(&mut svc);
    assert!(status.success(), "{status:?}");
    assert!(!s.socket().exists());
    assert!(!s.p("run/astro.lock").exists());
    assert!(s.paste().is_none());
    assert!(s.log().contains("service stopping"));
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn a_clipboard_taken_by_another_client_ends_our_offer_and_frees_the_picture() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    assert!(s.cli(&["screen"]).status.success());
    let mut other = s
        .command(
            "wl-copy",
            &["--foreground", "--type", "text/plain", "hello"],
        )
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        s.paste().is_none(),
        "the clipboard now holds text, not a picture"
    );
    let _ = other.kill();
    let _ = other.wait();
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn a_copy_that_was_announced_arrives_and_so_does_one_that_was_not() {
    use cosmic_ext_astrograph::clipboard::{Clipboard, ClipboardSink};
    use std::sync::Arc;
    let s = Scratch::new();
    let clipboard = Clipboard::default();
    clipboard.prepare();
    assert_eq!(s.paste(), None, "announcing a copy offers nothing");
    clipboard.prepare();
    clipboard.set_png(Arc::new(b"announced".to_vec())).unwrap();
    assert_eq!(s.paste().as_deref(), Some(&b"announced"[..]));
    clipboard.set_png(Arc::new(b"sudden".to_vec())).unwrap();
    assert_eq!(s.paste().as_deref(), Some(&b"sudden"[..]));
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn clear_if_empties_a_clipboard_that_holds_the_saved_picture() {
    use cosmic_ext_astrograph::clipboard::Clipboard;
    let mut s = Scratch::new();
    let mut svc = s.serve();
    let _window = fullscreen_window(6);
    let file = screen_until_pattern(&s, 6);
    assert_eq!(s.paste().as_deref(), Some(&file[..]));
    let cleared = Clipboard::default()
        .clear_if("image/png", |png| png == file)
        .unwrap();
    assert!(cleared, "the picture was recognized");
    assert!(s.paste().is_none(), "the clipboard is empty now");
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn clear_if_leaves_a_clipboard_that_holds_something_else() {
    use cosmic_ext_astrograph::clipboard::Clipboard;
    use std::io::Write;
    let s = Scratch::new();
    let mut other = s
        .command("wl-copy", &["--foreground", "--type", "image/png"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    other
        .stdin
        .take()
        .unwrap()
        .write_all(b"another picture")
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let cleared = Clipboard::default()
        .clear_if("image/png", |png| png == b"the saved one")
        .unwrap();
    assert!(!cleared, "a different picture is not ours to clear");
    assert_eq!(s.paste().as_deref(), Some(&b"another picture"[..]));
    let _ = other.kill();
    let _ = other.wait();
    let mut text = s
        .command(
            "wl-copy",
            &["--foreground", "--type", "text/plain", "hello"],
        )
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !Clipboard::default()
            .clear_if("image/png", |_| true)
            .unwrap(),
        "text is not a picture"
    );
    let _ = text.kill();
    let _ = text.wait();
}

// ---- numbers ----

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let i = ((sorted.len() as f64 * p).ceil() as usize).clamp(1, sorted.len()) - 1;
    sorted[i]
}

fn rss_kib(pid: i32) -> u64 {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("VmRSS")
}

fn cpu_ticks(pid: i32) -> u64 {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let after_name = stat.rsplit_once(')').unwrap().1;
    let f: Vec<&str> = after_name.split_whitespace().collect();
    f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
}

fn size_label() -> String {
    let out = Command::new("cosmic-randr")
        .arg("list")
        .output()
        .expect("cosmic-randr");
    let list = text(&out.stdout);
    list.lines()
        .find_map(|l| {
            let l = l.trim();
            l.contains("current")
                .then(|| l.split_whitespace().next().unwrap_or("").to_owned())
        })
        .unwrap_or_default()
}

fn burn(count: usize) -> Vec<Child> {
    (0..count)
        .map(|_| {
            Command::new("sh")
                .args(["-c", "while :; do :; done"])
                .stdout(Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect()
}

/// Times `screen` from process start to exit (file saved and copied), `runs` times.
fn time_screens(s: &Scratch, runs: usize) -> Vec<f64> {
    let mut ms: Vec<f64> = (0..runs)
        .map(|_| {
            let t = Instant::now();
            let out = s.cli(&["screen"]);
            let took = t.elapsed().as_secs_f64() * 1000.0;
            assert!(out.status.success(), "{}", text(&out.stderr));
            took
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    ms
}

fn report(label: &str, ms: &[f64]) {
    println!(
        "TIMING {} {label}: p50 {:.0} ms, p95 {:.0} ms, max {:.0} ms",
        size_label(),
        percentile(ms, 0.5),
        percentile(ms, 0.95),
        ms[ms.len() - 1]
    );
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn timing_screen_from_client_start_to_file_saved() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    // Warm up: the first capture connects to the compositor.
    let t = Instant::now();
    assert!(s.cli(&["screen"]).status.success());
    println!(
        "TIMING {} first capture after service start: {:.0} ms",
        size_label(),
        t.elapsed().as_secs_f64() * 1000.0
    );
    println!(
        "uptime: {}",
        text(&Command::new("uptime").output().unwrap().stdout).trim()
    );
    report("empty screen, 20 runs", &time_screens(&s, 20));
    {
        let _window = fullscreen_window(9);
        screen_until_pattern(&s, 9);
        report(
            "full-screen noise pattern (worst case for PNG), 20 runs",
            &time_screens(&s, 20),
        );
        let mut load = burn(8);
        println!(
            "uptime with 8 busy loops: {}",
            text(&Command::new("uptime").output().unwrap().stdout).trim()
        );
        report(
            "full-screen noise pattern with 8 busy loops, 20 runs",
            &time_screens(&s, 20),
        );
        for l in &mut load {
            let _ = l.kill();
            let _ = l.wait();
        }
    }
    terminate(&mut svc);
}

/// Times `desktop` from process start to exit, `runs` times, a little apart so the repeat guard lets each through.
fn time_desktops(s: &Scratch, runs: usize) -> Vec<f64> {
    let mut ms: Vec<f64> = (0..runs)
        .map(|_| {
            std::thread::sleep(AFTER_REPEAT_GUARD);
            let t = Instant::now();
            let out = s.cli(&["desktop"]);
            let took = t.elapsed().as_secs_f64() * 1000.0;
            assert!(out.status.success(), "{}", text(&out.stderr));
            assert!(!text(&out.stdout).starts_with("ignored"));
            took
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    ms
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn timing_screen_desktop_from_client_start_to_file_saved() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    assert!(s.cli(&["desktop"]).status.success());
    let _window = fullscreen_window(14);
    capture_until_pattern(&s, &["desktop"], 14, AFTER_REPEAT_GUARD);
    // The harness has printed the test's name without a newline.
    println!();
    report(
        "desktop, full-screen noise pattern, 20 runs",
        &time_desktops(&s, 20),
    );
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn timing_client_start_time() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    let mut ms = Vec::new();
    for _ in 0..100 {
        let t = Instant::now();
        let out = s.cli(&["status"]);
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(out.status.success());
    }
    ms.sort_by(f64::total_cmp);
    println!(
        "TIMING client `status` round trip, process start to exit: p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms (100 runs)",
        percentile(&ms, 0.5),
        percentile(&ms, 0.95),
        ms[ms.len() - 1]
    );
    terminate(&mut svc);
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/service-check.sh"]
fn timing_idle_memory_cpu_and_the_memory_one_picture_holds() {
    let mut s = Scratch::new();
    let mut svc = s.serve();
    let pid = svc.id() as i32;
    std::thread::sleep(Duration::from_secs(1));
    let (rss0, t0) = (rss_kib(pid), cpu_ticks(pid));
    std::thread::sleep(Duration::from_secs(30));
    let (rss1, t1) = (rss_kib(pid), cpu_ticks(pid));
    let tick = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    println!(
        "TIMING idle service before any capture: RSS {} KiB at 1 s, {} KiB at 31 s; CPU {:.2} s over 30 s ({:.2}%)",
        rss0,
        rss1,
        (t1 - t0) as f64 / tick,
        (t1 - t0) as f64 / tick / 30.0 * 100.0
    );
    // One capture of the empty screen, then of the noise pattern.
    assert!(s.cli(&["screen"]).status.success());
    std::thread::sleep(Duration::from_secs(1));
    let (rss2, bytes2) = (rss_kib(pid), s.paste().unwrap().len());
    println!(
        "TIMING after one empty-screen capture held on the clipboard: RSS {rss2} KiB (+{} KiB) for a {} KiB PNG",
        rss2 as i64 - rss1 as i64,
        bytes2 / 1024
    );
    let _window = fullscreen_window(10);
    screen_until_pattern(&s, 10);
    std::thread::sleep(Duration::from_secs(1));
    let (rss3, bytes3) = (rss_kib(pid), s.paste().unwrap().len());
    println!(
        "TIMING after a noise-pattern capture held on the clipboard: RSS {rss3} KiB (+{} KiB over idle) for a {} KiB PNG",
        rss3 as i64 - rss1 as i64,
        bytes3 / 1024
    );
    // Another client takes the clipboard: our offer ends and the picture is released.
    let mut other = s
        .command("wl-copy", &["--foreground", "--type", "text/plain", "hi"])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let rss4 = rss_kib(pid);
    println!("TIMING after another client took the clipboard: RSS {rss4} KiB");
    let _ = other.kill();
    let _ = other.wait();
    let (c0, ts) = (cpu_ticks(pid), Instant::now());
    std::thread::sleep(Duration::from_secs(10));
    println!(
        "TIMING idle again after captures: CPU {:.2}% over {:.0} s",
        (cpu_ticks(pid) - c0) as f64 / tick / ts.elapsed().as_secs_f64() * 100.0,
        ts.elapsed().as_secs_f64()
    );
    terminate(&mut svc);
}
