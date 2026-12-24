//! The real binary against scratch folders, with no compositor and no session bus. Nothing here touches the
//! user's home, runtime folder or desktop: every variable is set explicitly.

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_cosmic-ext-astrograph");

struct Env {
    dir: tempfile::TempDir,
    children: Vec<Child>,
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["run", "state", "config", "home"] {
            fs::create_dir(dir.path().join(sub)).unwrap();
        }
        Env {
            dir,
            children: Vec::new(),
        }
    }

    fn p(&self, sub: &str) -> PathBuf {
        self.dir.path().join(sub)
    }

    fn socket(&self) -> PathBuf {
        self.p("run/astro.sock")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.p("home"))
            .env("XDG_RUNTIME_DIR", self.p("run"))
            .env("XDG_STATE_HOME", self.p("state"))
            .env("XDG_CONFIG_HOME", self.p("config"))
            .env("XDG_DATA_HOME", self.p("home/data"))
            .env("XDG_DATA_DIRS", self.p("home/none"))
            .env("ASTROGRAPH_SOCKET", self.socket())
            .env("ASTROGRAPH_NO_KEYS_OFFER", "1")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn serve(&mut self) -> Child {
        let mut child = self
            .command(&["serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        self.wait_for_socket();
        assert!(
            child.try_wait().unwrap().is_none(),
            "the service exited early"
        );
        child
    }

    /// Waits until a client gets an answer. A socket that merely accepts is not enough: a stale one can still
    /// accept for a moment while a forked test process holds its descriptor.
    fn wait_for_socket(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while text(&self.run(&["status"]).stdout) != "idle\n" {
            assert!(Instant::now() < deadline, "the service never answered");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn log(&self) -> String {
        fs::read_to_string(self.p("state/cosmic-ext-astrograph/log")).unwrap_or_default()
    }

    /// Every process of this user started for this environment's socket, found by its environment (a service a
    /// client started has no handle here, and a number written in a log may have been reused).
    fn ours(&self) -> Vec<i32> {
        let needle = format!("ASTROGRAPH_SOCKET={}", self.socket().display());
        fs::read_dir("/proc")
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<i32>().ok())
            .filter(|pid| {
                fs::read(format!("/proc/{pid}/environ"))
                    .map(|env| {
                        String::from_utf8_lossy(&env)
                            .split('\0')
                            .any(|v| v == needle)
                    })
                    .unwrap_or(false)
            })
            .collect()
    }

    /// Process ids the service wrote to its log when it started.
    fn logged_pids(&self) -> Vec<i32> {
        self.log()
            .lines()
            .filter_map(|l| l.split("service starting, pid ").nth(1))
            .filter_map(|p| p.trim().parse().ok())
            .collect()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        for pid in self.ours() {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        for c in &mut self.children {
            let _ = c.kill();
            let _ = c.wait();
        }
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

#[test]
fn a_service_whose_compositor_never_appears_exits_and_frees_its_socket() {
    let env = Env::new();
    let begun = Instant::now();
    let mut child = env
        .command(&["serve"])
        .env("ASTROGRAPH_COMPOSITOR_WAIT_MS", "600")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the service did not exit");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status:?}");
    assert!(
        begun.elapsed() >= Duration::from_millis(600),
        "it waited the whole limit first"
    );
    assert!(!env.socket().exists(), "the socket is removed");
}

#[test]
fn status_reports_idle_and_a_second_serve_exits_with_a_clear_message() {
    let mut env = Env::new();
    let mut first = env.serve();
    let out = env.run(&["status"]);
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "idle\n");
    let second = env.run(&["serve"]);
    assert_eq!(second.status.code(), Some(1));
    assert!(
        text(&second.stderr).contains("a service is already running"),
        "{}",
        text(&second.stderr)
    );
    assert_eq!(
        env.run(&["status"]).status.code(),
        Some(0),
        "the first is unharmed"
    );
    terminate(&mut first);
    env.children.push(first);
}

#[test]
fn sigterm_ends_the_service_and_removes_its_socket_and_lock() {
    let mut env = Env::new();
    let mut child = env.serve();
    assert!(env.socket().exists());
    let status = terminate(&mut child);
    assert!(status.success(), "{status:?}");
    assert!(!env.socket().exists());
    assert!(!env.p("run/astro.lock").exists());
    assert!(env.log().contains("service stopping"), "{}", env.log());
}

#[test]
fn a_stale_socket_is_replaced_by_the_next_service() {
    let mut env = Env::new();
    drop(std::os::unix::net::UnixListener::bind(env.socket()).unwrap());
    assert!(env.socket().exists());
    let mut child = env.serve();
    let out = env.run(&["status"]);
    assert_eq!(text(&out.stdout), "idle\n", "stderr: {}", text(&out.stderr));
    terminate(&mut child);
}

#[test]
fn a_file_in_the_socket_path_is_left_alone_and_serve_says_why() {
    let env = Env::new();
    fs::write(env.socket(), b"mine").unwrap();
    let out = env.run(&["serve"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).contains("left alone"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(fs::read(env.socket()).unwrap(), b"mine");
}

#[test]
fn region_and_window_are_accepted_and_the_service_returns_to_idle_when_there_is_no_compositor() {
    let mut env = Env::new();
    let mut child = env.serve();
    for verb in ["region", "window"] {
        let out = env.run(&[verb]);
        assert_eq!(out.status.code(), Some(0), "{verb}");
        assert_eq!(text(&out.stderr), "", "{verb}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while text(&env.run(&["status"]).stdout) != "idle\n" {
            assert!(std::time::Instant::now() < deadline, "{verb} never ended");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    terminate(&mut child);
}

#[test]
fn a_screen_request_without_a_compositor_fails_with_a_sentence_and_the_service_survives() {
    let mut env = Env::new();
    let mut child = env.serve();
    let out = env.run(&["screen"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr),
        "cosmic-ext-astrograph: Astrograph could not reach the compositor. Try again, or log out and back in.\n"
    );
    assert_eq!(text(&env.run(&["status"]).stdout), "idle\n");
    assert!(
        env.log().contains("capture failed: connect"),
        "{}",
        env.log()
    );
    terminate(&mut child);
}

#[test]
fn a_client_starts_the_service_when_none_runs() {
    let env = Env::new();
    assert!(!env.socket().exists());
    let out = env.run(&["screen"]);
    // The service started and answered, even though there is no compositor to capture.
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).contains("compositor"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(env.logged_pids().len(), 1, "{}", env.log());
    assert_eq!(text(&env.run(&["status"]).stdout), "idle\n");
}

#[test]
fn no_start_makes_the_client_report_that_nothing_runs() {
    let env = Env::new();
    let out = env
        .command(&["screen"])
        .env("ASTROGRAPH_NO_START", "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(!env.socket().exists());
    assert!(env.logged_pids().is_empty());
}

#[test]
fn status_never_starts_a_service_and_cancel_is_harmless_without_one() {
    let env = Env::new();
    assert_eq!(env.run(&["status"]).status.code(), Some(3));
    assert_eq!(env.run(&["cancel"]).status.code(), Some(0));
    assert!(!env.socket().exists());
}

#[test]
fn bad_command_lines_print_usage_and_exit_2() {
    let env = Env::new();
    for args in [
        &[][..],
        &["frob"],
        &["screen", "a", "b"],
        &["keys"],
        &["keys", "install", "--bogus"],
    ] {
        let out = env.run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(text(&out.stderr).contains("usage:"), "{args:?}");
    }
}

#[test]
fn a_screen_name_that_is_not_a_name_is_refused_by_the_service() {
    let mut env = Env::new();
    let mut child = env.serve();
    let out = env.run(&["screen", "../../etc/passwd"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr),
        "cosmic-ext-astrograph: not a screen name\n"
    );
    terminate(&mut child);
}

#[test]
fn every_log_line_starts_with_a_timestamp_and_names_no_folders() {
    let mut env = Env::new();
    let mut child = env.serve();
    env.run(&["screen"]);
    terminate(&mut child);
    let log = env.log();
    assert!(log.lines().count() >= 3, "{log}");
    for line in log.lines() {
        let (date, rest) = line.split_once(' ').unwrap();
        let (time, _) = rest.split_once(' ').unwrap();
        assert_eq!(date.len(), 10, "{line}");
        assert_eq!(time.len(), 12, "{line}");
        assert_eq!(&date[4..5], "-", "{line}");
        assert_eq!(&time[2..3], ":", "{line}");
        assert_eq!(&time[8..9], ".", "{line}");
    }
    assert!(!log.contains(env.dir.path().to_str().unwrap()), "{log}");
}

#[test]
fn keys_install_status_and_remove_work_on_scratch_files() {
    let env = Env::new();
    let shortcuts = |f: &str| -> PathBuf {
        env.p("config/cosmic/com.system76.CosmicSettings.Shortcuts/v1")
            .join(f)
    };
    let out = env.run(&["keys", "install"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    // The command names the program by its real path, whatever links lead to it.
    let command = fs::canonicalize(BIN).unwrap().display().to_string() + " region";
    assert!(
        fs::read_to_string(shortcuts("custom"))
            .unwrap()
            .contains(&format!("Spawn(\"{command}\")"))
    );
    assert!(
        fs::read_to_string(shortcuts("system_actions"))
            .unwrap()
            .contains(&command)
    );
    let status = text(&env.run(&["keys", "status"]).stdout);
    assert!(
        status.contains("Super+Shift+S: runs Astrograph"),
        "{status}"
    );
    assert!(
        env.p("state/cosmic-ext-astrograph/shortcuts-receipt")
            .exists()
    );
    let out = env.run(&["keys", "remove"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(
        !fs::read_to_string(shortcuts("custom"))
            .unwrap()
            .contains("Spawn")
    );
    assert!(
        !env.p("state/cosmic-ext-astrograph/shortcuts-receipt")
            .exists()
    );
}

#[test]
fn keys_install_exits_1_when_a_key_is_taken_and_does_not_replace_it() {
    let env = Env::new();
    let custom = env
        .p("config/cosmic/com.system76.CosmicSettings.Shortcuts/v1")
        .join("custom");
    fs::create_dir_all(custom.parent().unwrap()).unwrap();
    let other = "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"someone-else\"),\n}\n";
    fs::write(&custom, other).unwrap();
    let out = env.run(&["keys", "install"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stdout).contains("not replaced"),
        "{}",
        text(&out.stdout)
    );
    // The taken key keeps its owner; the free Print Screen keys are bound beside it.
    let after = fs::read_to_string(&custom).unwrap();
    assert!(after.starts_with(other.trim_end_matches("}\n")), "{after}");
    assert!(!after.contains("astrograph region"), "{after}");
}

#[test]
fn version_and_help_print_and_exit_0_without_a_service() {
    let env = Env::new();
    let out = env.run(&["--version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        text(&out.stdout),
        concat!("cosmic-ext-astrograph ", env!("CARGO_PKG_VERSION"), "\n")
    );
    let out = env.run(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(text(&out.stdout).starts_with("usage:"));
    assert!(!env.socket().exists());
}

#[test]
fn quit_stops_the_service_and_returns_after_the_socket_is_gone() {
    let mut env = Env::new();
    let mut child = env.serve();
    let out = env.run(&["quit"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(!env.socket().exists());
    assert!(child.wait().unwrap().success());
}

#[test]
fn quit_without_a_service_does_nothing_and_starts_none() {
    let env = Env::new();
    assert_eq!(env.run(&["quit"]).status.code(), Some(0));
    assert!(!env.socket().exists());
    assert!(env.logged_pids().is_empty());
}

#[test]
fn the_first_region_starts_the_service() {
    let env = Env::new();
    assert!(!env.socket().exists());
    let out = env.run(&["region"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(env.logged_pids().len(), 1, "{}", env.log());
    assert_eq!(env.run(&["quit"]).status.code(), Some(0));
}

#[test]
fn a_file_name_that_is_not_utf8_gets_the_usage_text_not_a_panic() {
    use std::os::unix::ffi::OsStrExt;
    let env = Env::new();
    let name = std::ffi::OsStr::from_bytes(b"pic\xff.png");
    let out = env.command(&["edit"]).arg(name).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr).starts_with("usage:"),
        "{}",
        text(&out.stderr)
    );
}
