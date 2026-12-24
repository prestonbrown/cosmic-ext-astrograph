//! The file and folder chooser of the desktop portal (`org.freedesktop.portal.FileChooser`). The portal's window
//! cannot open above our selection screen, so the overlay closes the selection first.

use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

/// Asks the user for a folder and gives up after `limit`. `Ok(None)` when they cancel.
pub fn choose_folder(title: &str, limit: Duration) -> Result<Option<PathBuf>, String> {
    choose(title, Ask::Folder, limit)
}

/// Asks the user for a file, like [`choose_folder`].
pub fn choose_file(title: &str, limit: Duration) -> Result<Option<PathBuf>, String> {
    choose(title, Ask::File, limit)
}

/// Asks the user where to save a picture, starting at `name` in `folder`. The chooser itself asks before it
/// answers with a file that exists. `Ok(None)` when they cancel.
pub fn save_file(
    title: &str,
    name: &str,
    folder: &Path,
    limit: Duration,
) -> Result<Option<PathBuf>, String> {
    let ask = Ask::Save {
        name: name.to_owned(),
        folder: folder.to_path_buf(),
    };
    choose(title, ask, limit)
}

/// What the chooser is asked for.
enum Ask {
    Folder,
    File,
    Save { name: String, folder: PathBuf },
}

impl Ask {
    /// The portal's method, and the options that go with it.
    fn request(&self) -> (&'static str, HashMap<&'static str, Value<'static>>) {
        let mut options: HashMap<&str, Value> = HashMap::new();
        let method = match self {
            Ask::Folder | Ask::File => {
                options.insert("directory", Value::from(matches!(self, Ask::Folder)));
                "OpenFile"
            }
            Ask::Save { name, folder } => {
                options.insert("current_name", Value::from(name.clone()));
                // The portal takes the folder as bytes that end with a zero.
                let mut bytes = folder.as_os_str().as_bytes().to_vec();
                bytes.push(0);
                options.insert("current_folder", Value::from(bytes));
                let kind =
                    |label: &str, mime: &str| (label.to_owned(), vec![(1u32, mime.to_owned())]);
                let (png, jpeg) = (
                    kind("PNG image", "image/png"),
                    kind("JPEG image", "image/jpeg"),
                );
                let current = match crate::editor::io::format_for_name(Path::new(name)) {
                    Some(crate::editor::io::Format::Jpeg) => jpeg.clone(),
                    _ => png.clone(),
                };
                options.insert("filters", Value::from(vec![png, jpeg]));
                options.insert("current_filter", Value::from(current));
                "SaveFile"
            }
        };
        (method, options)
    }
}

fn choose(title: &str, ask: Ask, limit: Duration) -> Result<Option<PathBuf>, String> {
    let conn = Connection::session().map_err(|e| format!("no session bus: {e}"))?;
    let title = title.to_owned();
    let asking = conn.clone();
    let answer = with_limit(limit, move || choose_on(&asking, &title, &ask));
    match answer {
        Some(result) => result,
        None => {
            // Closing the connection ends the wait of the thread that is still listening.
            conn.graceful_shutdown();
            Err(format!(
                "the chooser gave no answer in {} s",
                limit.as_secs()
            ))
        }
    }
}

/// Runs `work` on its own thread and waits at most `limit` for its result. `None` when it is not done by then;
/// the thread is left to finish on its own.
pub fn with_limit<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (done, result) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("portal".into())
        .spawn(move || {
            let _ = done.send(work());
        })
        .ok()?;
    result.recv_timeout(limit).ok()
}

fn choose_on(conn: &Connection, title: &str, ask: &Ask) -> Result<Option<PathBuf>, String> {
    let sender = conn
        .unique_name()
        .map(|n| n.as_str().trim_start_matches(':').replace('.', "_"))
        .ok_or("the bus gave no name")?;
    let token = format!("astrograph{}", std::process::id());
    // The answer comes as a signal on a path both sides can work out, so listen before asking.
    let request_path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let request = Proxy::new(
        conn,
        DESTINATION,
        request_path,
        "org.freedesktop.portal.Request",
    )
    .map_err(|e| e.to_string())?;
    let mut responses = request
        .receive_signal("Response")
        .map_err(|e| e.to_string())?;
    let chooser = Proxy::new(
        conn,
        DESTINATION,
        PATH,
        "org.freedesktop.portal.FileChooser",
    )
    .map_err(|e| e.to_string())?;
    let (method, mut options) = ask.request();
    options.insert("handle_token", Value::from(token));
    options.insert("modal", Value::from(false));
    let _handle: OwnedObjectPath = chooser
        .call(method, &("", title, options))
        .map_err(|e| format!("the chooser is not available: {e}"))?;
    let message = responses
        .next()
        .ok_or("the chooser closed without an answer")?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = message
        .body()
        .deserialize()
        .map_err(|e| format!("unreadable answer: {e}"))?;
    if code != 0 {
        return Ok(None);
    }
    let uris: Vec<String> = results
        .get("uris")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .unwrap_or_default();
    Ok(uris.first().and_then(|u| path_from_uri(u)))
}

/// The path in a `file://` URI, with percent escapes decoded. Other kinds of URI give nothing.
pub fn path_from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // An optional host (empty or localhost) comes before the path.
    let path = rest.find('/').map(|i| &rest[i..])?;
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let path = PathBuf::from(String::from_utf8(out).ok()?);
    (path.is_absolute()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_uri_becomes_its_path_with_escapes_decoded() {
        assert_eq!(
            path_from_uri("file:///home/me/My%20Shots"),
            Some(PathBuf::from("/home/me/My Shots"))
        );
        assert_eq!(
            path_from_uri("file://localhost/tmp/a%2Fb"),
            Some(PathBuf::from("/tmp/a/b"))
        );
        assert_eq!(
            path_from_uri("file:///caf%C3%A9"),
            Some(PathBuf::from("/café"))
        );
    }

    #[test]
    fn work_that_never_ends_is_given_up_on_at_the_limit() {
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let begun = std::time::Instant::now();
        let got = with_limit(Duration::from_millis(100), move || {
            let _ = held.recv();
            1
        });
        assert_eq!(got, None);
        assert!(begun.elapsed() < Duration::from_secs(2));
        drop(hold);
    }

    #[test]
    fn work_that_ends_in_time_gives_its_result() {
        assert_eq!(with_limit(Duration::from_secs(5), || 7), Some(7));
    }

    #[test]
    fn anything_else_gives_nothing() {
        assert_eq!(path_from_uri("https://example.org/x"), None);
        assert_eq!(path_from_uri("file://nopath"), None);
        assert_eq!(path_from_uri("file:///bad%zz"), None);
        assert_eq!(path_from_uri("file:///cut%2"), None);
        assert_eq!(path_from_uri(""), None);
    }
}
