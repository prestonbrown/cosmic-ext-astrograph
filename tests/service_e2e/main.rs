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

use client::{Options, TestWindow, pattern};
use cosmic_ext_astrograph::settings::{SaveTo, Settings, settings_path};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use zbus::zvariant::Value;

const BIN: &str = env!("CARGO_BIN_EXE_cosmic-ext-astrograph");

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: run tools/service-check.sh"))
}

/// Scratch folders and the environment of one service.
struct Scratch {
    dir: tempfile::TempDir,
    wayland: String,
    bus: String,
    started: Vec<i32>,
    /// Extra variables for the service and its clients.
    extra: Vec<(&'static str, String)>,
}

impl Scratch {
    fn new() -> Scratch {
        let runtime = var("XDG_RUNTIME_DIR");
        assert!(
            !runtime.starts_with("/run/user"),
            "this looks like the live session ({runtime}); run tools/service-check.sh"
        );
        let wayland = var("WAYLAND_DISPLAY");
        let socket = if wayland.starts_with('/') {
            wayland
        } else {
            format!("{runtime}/{wayland}")
        };
        let dir = tempfile::tempdir().unwrap();
        for sub in ["run", "state", "config", "home"] {
            fs::create_dir(dir.path().join(sub)).unwrap();
        }
        Scratch {
            dir,
            wayland: socket,
            bus: var("DBUS_SESSION_BUS_ADDRESS"),
            started: Vec::new(),
            extra: Vec::new(),
        }
    }

    fn p(&self, sub: &str) -> PathBuf {
        self.dir.path().join(sub)
    }

    fn socket(&self) -> PathBuf {
        self.p("run/astro.sock")
    }

    fn shots_dir(&self) -> PathBuf {
        self.p("home/Pictures/Screenshots")
    }

    fn command(&self, program: &str, args: &[&str]) -> Command {
        let mut c = Command::new(program);
        c.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.p("home"))
            .env("XDG_RUNTIME_DIR", self.p("run"))
            .env("XDG_STATE_HOME", self.p("state"))
            .env("XDG_CONFIG_HOME", self.p("config"))
            .env("XDG_DATA_HOME", self.p("home/data"))
            .env("ASTROGRAPH_SOCKET", self.socket())
            .env("WAYLAND_DISPLAY", &self.wayland)
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus)
            .envs(self.extra.iter().map(|(k, v)| (*k, v.as_str())))
            .stdin(Stdio::null());
        c
    }

    fn cli(&self, args: &[&str]) -> Output {
        self.command(BIN, args).output().unwrap()
    }

    fn serve(&mut self) -> Child {
        let child = self
            .command(BIN, &["serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.wait_for_socket();
        self.started.push(child.id() as i32);
        child
    }

    fn wait_for_socket(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while std::os::unix::net::UnixStream::connect(self.socket()).is_err() {
            assert!(
                Instant::now() < deadline,
                "the service never opened its socket"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn log(&self) -> String {
        fs::read_to_string(self.p("state/cosmic-ext-astrograph/log")).unwrap_or_default()
    }

    /// Every service this test started or a client started for it.
    fn pids(&self) -> Vec<i32> {
        let mut pids = self.started.clone();
        pids.extend(
            self.log()
                .lines()
                .filter_map(|l| l.split("service starting, pid ").nth(1))
                .filter_map(|p| p.trim().parse::<i32>().ok()),
        );
        pids
    }

    fn shots(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.shots_dir())
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .filter(|n| n.ends_with(".png"))
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    fn set_settings(&self, settings: &Settings) {
        settings.save(&settings_path(&self.p("config"))).unwrap();
    }

    /// The clipboard as another client sees it, or `None` when nothing is offered.
    fn paste(&self) -> Option<Vec<u8>> {
        let out = self
            .command(
                "timeout",
                &["10", "wl-paste", "--no-newline", "--type", "image/png"],
            )
            .output()
            .unwrap();
        out.status.success().then_some(out.stdout)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let needle = format!("ASTROGRAPH_SOCKET={}", self.socket().display());
        for pid in self.pids() {
            // Only a process started for this socket: the number may have been reused since.
            let ours = fs::read(format!("/proc/{pid}/environ"))
                .map(|env| {
                    String::from_utf8_lossy(&env)
                        .split('\0')
                        .any(|v| v == needle)
                })
                .unwrap_or(false);
            if ours {
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
        let _ = fs::set_permissions(self.p("ro"), fs::Permissions::from_mode(0o755));
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn terminate(child: &mut Child) -> std::process::ExitStatus {
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "the service ignored SIGTERM");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn decode(bytes: &[u8]) -> (u32, u32, png::ColorType, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, info.color_type, buf)
}

/// Pixels of `png` that differ from `expected(x, y)`, and the first such position.
fn mismatches(
    png_bytes: &[u8],
    expected: impl Fn(u32, u32) -> [u8; 3],
) -> (usize, Option<(u32, u32)>) {
    let (w, h, color, data) = decode(png_bytes);
    assert_eq!(color, png::ColorType::Rgb);
    let mut count = 0;
    let mut first = None;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize * 3;
            if data[i..i + 3] != expected(x, y) {
                count += 1;
                first.get_or_insert((x, y));
            }
        }
    }
    (count, first)
}

/// Runs `screen` until the newest saved file shows the pattern exactly (the window may not be on screen yet),
/// then returns that file's bytes.
fn screen_until_pattern(s: &Scratch, seed: u32) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let out = s.cli(&["screen"]);
        assert!(out.status.success(), "screen failed: {}", text(&out.stderr));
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
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn fullscreen_window(seed: u32) -> TestWindow {
    let w = TestWindow::open(Options {
        seed,
        fullscreen: true,
        alpha: false,
    });
    w.wait_drawn(None);
    w
}

struct Notification {
    app: String,
    summary: String,
    body: String,
}

struct Daemon(mpsc::Sender<Notification>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Daemon {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: String,
        _replaces: u32,
        _icon: String,
        summary: String,
        body: String,
        _actions: Vec<String>,
        _hints: HashMap<String, Value<'_>>,
        _expire: i32,
    ) -> u32 {
        let _ = self.0.send(Notification { app, summary, body });
        1
    }
}

/// A notification daemon on the virtual desktop's own bus. Fails if another one owns the name.
fn notification_daemon(bus: &str) -> (zbus::blocking::Connection, mpsc::Receiver<Notification>) {
    let (tx, rx) = mpsc::channel();
    let conn = zbus::blocking::connection::Builder::address(bus)
        .unwrap()
        .name("org.freedesktop.Notifications")
        .unwrap()
        .serve_at("/org/freedesktop/Notifications", Daemon(tx))
        .unwrap()
        .build()
        .expect("own org.freedesktop.Notifications on the private bus");
    (conn, rx)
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
    assert_eq!(n.body, "Astrograph could not reach the compositor.");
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
