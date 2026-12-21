//! Shared by the end-to-end tests that start the real service in a nested cosmic-comp: scratch folders, the
//! service's environment, a notification daemon on the private bus, and PNG helpers.

use cosmic_ext_astrograph::settings::{Settings, settings_path};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use zbus::zvariant::Value;

pub const BIN: &str = env!("CARGO_BIN_EXE_cosmic-ext-astrograph");

pub fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: run tools/service-check.sh"))
}

/// Scratch folders and the environment of one service.
pub struct Scratch {
    pub dir: tempfile::TempDir,
    pub wayland: String,
    pub bus: String,
    pub started: Vec<i32>,
    /// Extra variables for the service and its clients.
    pub extra: Vec<(&'static str, String)>,
    /// A search path for the service alone; the commands that look at it keep the normal one.
    pub service_path: Option<String>,
}

impl Scratch {
    pub fn new() -> Scratch {
        cosmic_ext_astrograph::testing::require_private_compositor();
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
            service_path: None,
        }
    }

    pub fn p(&self, sub: &str) -> PathBuf {
        self.dir.path().join(sub)
    }

    pub fn socket(&self) -> PathBuf {
        self.p("run/astro.sock")
    }

    pub fn shots_dir(&self) -> PathBuf {
        self.p("home/Pictures/Screenshots")
    }

    pub fn command(&self, program: &str, args: &[&str]) -> Command {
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
            .env("ASTROGRAPH_NO_KEYS_OFFER", "1")
            .env("WAYLAND_DISPLAY", &self.wayland)
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus)
            .envs(self.extra.iter().map(|(k, v)| (*k, v.as_str())))
            .stdin(Stdio::null());
        c
    }

    pub fn cli(&self, args: &[&str]) -> Output {
        self.command(BIN, args).output().unwrap()
    }

    pub fn serve(&mut self) -> Child {
        let mut command = self.command(BIN, &["serve"]);
        if let Some(path) = &self.service_path {
            command.env("PATH", path);
        }
        let child = command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.wait_for_socket();
        self.started.push(child.id() as i32);
        child
    }

    pub fn wait_for_socket(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while std::os::unix::net::UnixStream::connect(self.socket()).is_err() {
            assert!(
                Instant::now() < deadline,
                "the service never opened its socket"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.p("state/cosmic-ext-astrograph/log")).unwrap_or_default()
    }

    /// Every service this test started or a client started for it.
    pub fn pids(&self) -> Vec<i32> {
        let mut pids = self.started.clone();
        pids.extend(
            self.log()
                .lines()
                .filter_map(|l| l.split("service starting, pid ").nth(1))
                .filter_map(|p| p.trim().parse::<i32>().ok()),
        );
        pids
    }

    pub fn shots(&self) -> Vec<String> {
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

    pub fn set_settings(&self, settings: &Settings) {
        settings.save(&settings_path(&self.p("config"))).unwrap();
    }

    /// The clipboard as another client sees it, or `None` when nothing is offered.
    pub fn paste(&self) -> Option<Vec<u8>> {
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

impl Scratch {
    /// The clipboard's plain text as another client sees it, or `None` when it offers none. Not every test
    /// binary that shares this file reads text.
    #[allow(dead_code)]
    pub fn paste_text(&self) -> Option<Vec<u8>> {
        let out = self
            .command(
                "timeout",
                &["10", "wl-paste", "--no-newline", "--type", "text/plain"],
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

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn terminate(child: &mut Child) -> std::process::ExitStatus {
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

pub fn decode(bytes: &[u8]) -> (u32, u32, png::ColorType, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, info.color_type, buf)
}

/// Pixels of `png` that differ from `expected(x, y)`, and the first such position.
pub fn mismatches(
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

pub struct Notification {
    pub app: String,
    pub summary: String,
    pub body: String,
}

pub struct Daemon(mpsc::Sender<Notification>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Daemon {
    #[allow(clippy::too_many_arguments)]
    pub fn notify(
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
pub fn notification_daemon(
    bus: &str,
) -> (zbus::blocking::Connection, mpsc::Receiver<Notification>) {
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
