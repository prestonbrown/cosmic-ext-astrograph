//! Guards for tests that need a compositor, so none of them can reach the user's own session.

use std::path::{Path, PathBuf};

/// The socket `WAYLAND_DISPLAY` names, resolved against `runtime_dir` when it is not an absolute path.
fn socket_of(display: &str, runtime_dir: &Path) -> PathBuf {
    let d = Path::new(display);
    if d.is_absolute() {
        d.to_owned()
    } else {
        runtime_dir.join(d)
    }
}

/// Whether `socket` sits directly in a user's runtime folder (`/run/user/UID/wayland-1`): the live session or the
/// outer socket of a virtual desktop. Nested compositors of the checks keep their sockets in a folder of their own.
pub fn is_session_socket(socket: &Path) -> bool {
    let Some(dir) = socket.parent() else {
        return false;
    };
    dir.parent() == Some(Path::new("/run/user")) && dir.starts_with("/run/user")
}

/// Why a test may not run against `display` (the value of `WAYLAND_DISPLAY`), or `None` when it may.
pub fn refusal(display: Option<&str>, runtime_dir: &Path) -> Option<String> {
    let Some(display) = display else {
        return Some("WAYLAND_DISPLAY is not set: this test needs a nested compositor (run the tools/*-check.sh script for it)".into());
    };
    let socket = socket_of(display, runtime_dir);
    is_session_socket(&socket).then(|| {
        format!(
            "refusing to run: WAYLAND_DISPLAY points at {}, which is a user session's own socket. Run the tools/*-check.sh \
             script for this test; it starts a nested compositor.",
            socket.display()
        )
    })
}

/// Panics unless `WAYLAND_DISPLAY` names a compositor that is not the user's session.
pub fn require_private_compositor() {
    let display = std::env::var_os("WAYLAND_DISPLAY");
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    if let Some(why) = refusal(
        display.as_deref().map(|d| d.to_str().unwrap_or("")),
        Path::new(&runtime),
    ) {
        panic!("{why}");
    }
}

/// Panics when `WAYLAND_DISPLAY` is set at all, for tests that expect to find no compositor.
pub fn require_no_compositor() {
    if let Some(display) = std::env::var_os("WAYLAND_DISPLAY") {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
        let socket = socket_of(&display.to_string_lossy(), Path::new(&runtime));
        panic!(
            "this test expects no compositor, but WAYLAND_DISPLAY is set ({}{}). Run it with `env -u WAYLAND_DISPLAY`.",
            socket.display(),
            if is_session_socket(&socket) {
                ", a user session's own socket"
            } else {
                ""
            }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sockets_directly_in_a_runtime_folder_are_session_sockets() {
        assert!(is_session_socket(Path::new("/run/user/1000/wayland-1")));
        assert!(is_session_socket(Path::new("/run/user/1000/wayland-3")));
        assert!(!is_session_socket(Path::new(
            "/run/user/1000/vdesk-x/wayland-1"
        )));
        assert!(!is_session_socket(Path::new("/tmp/asjoin/run/wayland-1")));
        assert!(!is_session_socket(Path::new("/run/user/wayland-1")));
    }

    #[test]
    fn the_guard_trips_for_a_session_socket_and_for_no_socket_and_passes_a_nested_one() {
        let live = Path::new("/run/user/1000");
        let why = refusal(Some("wayland-1"), live).expect("the live session is refused");
        assert!(why.contains("/run/user/1000/wayland-1"), "{why}");
        assert!(refusal(Some("/run/user/1000/wayland-7"), Path::new("/tmp/n/run")).is_some());
        assert!(refusal(None, live).is_some());
        assert_eq!(refusal(Some("wayland-1"), Path::new("/tmp/n/run")), None);
        assert_eq!(refusal(Some("/tmp/n/run/wayland-1"), live), None);
    }

    #[test]
    fn a_relative_name_is_looked_up_in_the_runtime_folder() {
        assert_eq!(
            socket_of("wayland-1", Path::new("/run/user/1000")),
            Path::new("/run/user/1000/wayland-1")
        );
        assert_eq!(
            socket_of("/tmp/n/wayland-2", Path::new("/run/user/1000")),
            Path::new("/tmp/n/wayland-2")
        );
        assert!(is_session_socket(&socket_of(
            "wayland-1",
            Path::new("/run/user/1000")
        )));
        assert!(!is_session_socket(&socket_of(
            "wayland-1",
            Path::new("/tmp/n/run")
        )));
    }
}
