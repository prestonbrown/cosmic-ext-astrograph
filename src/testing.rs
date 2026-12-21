//! Guards for tests that need a compositor, so none of them can reach the user's own session.

use std::path::{Path, PathBuf};

/// The socket `WAYLAND_DISPLAY` names, resolved against `runtime_dir` when it is not an absolute path.
/// `..` and `.` are resolved, and so are symbolic links when the socket exists.
fn socket_of(display: &str, runtime_dir: &Path) -> PathBuf {
    let d = Path::new(display);
    let joined = if d.is_absolute() {
        d.to_owned()
    } else {
        runtime_dir.join(d)
    };
    std::fs::canonicalize(&joined).unwrap_or_else(|_| without_dots(&joined))
}

/// `path` with `.` and `..` components resolved by name alone.
fn without_dots(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Whether `socket` sits directly in a user's runtime folder (`/run/user/UID/wayland-1`): the live session or the
/// outer socket of a virtual desktop. Nested compositors of the checks keep their sockets in a folder of their own.
pub fn is_session_socket(socket: &Path) -> bool {
    is_session_socket_in(socket, Path::new("/run/user"))
}

/// [`is_session_socket`] with the folder that holds the runtime folders named.
fn is_session_socket_in(socket: &Path, runtime_parent: &Path) -> bool {
    socket
        .parent()
        .is_some_and(|dir| dir.parent() == Some(runtime_parent))
}

/// Why a test may not run against `display` (the value of `WAYLAND_DISPLAY`), or `None` when it may.
/// `inherited` is whether `WAYLAND_SOCKET` is set: a socket handed down as a file descriptor cannot be told from
/// the user's own.
pub fn refusal(display: Option<&str>, runtime_dir: &Path, inherited: bool) -> Option<String> {
    if inherited {
        return Some("refusing to run: WAYLAND_SOCKET is set, so the compositor cannot be told from the user's session. Run the tools/*-check.sh script for this test.".into());
    }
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
        std::env::var_os("WAYLAND_SOCKET").is_some(),
    ) {
        panic!("{why}");
    }
}

/// Panics when `WAYLAND_DISPLAY` is set at all, for tests that expect to find no compositor.
pub fn require_no_compositor() {
    if std::env::var_os("WAYLAND_SOCKET").is_some() {
        panic!("this test expects no compositor, but WAYLAND_SOCKET is set");
    }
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
        let why = refusal(Some("wayland-1"), live, false).expect("the live session is refused");
        assert!(why.contains("/run/user/1000/wayland-1"), "{why}");
        assert!(
            refusal(
                Some("/run/user/1000/wayland-7"),
                Path::new("/tmp/n/run"),
                false
            )
            .is_some()
        );
        assert!(refusal(None, live, false).is_some());
        assert_eq!(
            refusal(Some("wayland-1"), Path::new("/tmp/n/run"), false),
            None
        );
        assert_eq!(refusal(Some("/tmp/n/run/wayland-1"), live, false), None);
    }

    #[test]
    fn dots_in_the_name_do_not_hide_the_session_socket() {
        let live = Path::new("/run/user/1000");
        for name in [
            "/run/user/1000/x/../wayland-1",
            "/tmp/n/../../run/user/1000/wayland-1",
            "./wayland-1",
            "sub/../wayland-1",
        ] {
            assert!(refusal(Some(name), live, false).is_some(), "{name}");
        }
        assert_eq!(
            refusal(Some("/run/user/1000/x/./wayland-1"), live, false),
            None
        );
    }

    #[test]
    fn a_link_to_a_session_socket_is_refused() {
        let base = std::fs::canonicalize(tempfile::tempdir().unwrap().keep()).unwrap();
        let session = base.join("1000");
        std::fs::create_dir(&session).unwrap();
        std::fs::File::create(session.join("wayland-1")).unwrap();
        let elsewhere = base.join("a/b");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(session.join("wayland-1"), elsewhere.join("link")).unwrap();
        let socket = socket_of(elsewhere.join("link").to_str().unwrap(), &elsewhere);
        assert!(is_session_socket_in(&socket, &base));
        assert!(!is_session_socket_in(&elsewhere.join("plain"), &base));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn an_inherited_socket_is_refused() {
        assert!(refusal(Some("/tmp/n/run/wayland-1"), Path::new("/tmp/n/run"), true).is_some());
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
