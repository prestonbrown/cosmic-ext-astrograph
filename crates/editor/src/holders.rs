//! The real places a picture goes: the resident service, this process's own clipboard, and the compositor's
//! clipboard for emptying it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use cosmic_ext_astrograph::client;
use cosmic_ext_astrograph::clipboard::{Clipboard, ClipboardSink, MIME, TEXT_MIMES};
use cosmic_ext_astrograph::editor::handover::{
    Handover, Holders, Report, hand_over, hand_over_text,
};
use cosmic_ext_astrograph::editor::io;
use cosmic_ext_astrograph::service::server::socket_path;

/// How long the service has to take a picture, whole.
const SERVICE_TIME: Duration = Duration::from_secs(3);
/// How long a hand-over may take in all before the window gives up on it.
const TOTAL_TIME: Duration = Duration::from_secs(10);

pub struct Real {
    pub socket: PathBuf,
}

impl Default for Real {
    fn default() -> Self {
        Real {
            socket: socket_path(),
        }
    }
}

impl Holders for Real {
    fn service_hold(&self, png: &[u8]) -> Result<(), String> {
        client::hold(&self.socket, png, SERVICE_TIME)
    }

    fn local_set(&self, png: &[u8]) -> Result<(), String> {
        Clipboard::default().set_png(Arc::new(png.to_vec()))
    }

    fn service_hold_text(&self, text: &str) -> Result<(), String> {
        client::hold_text(&self.socket, text, SERVICE_TIME)
    }

    fn local_set_text(&self, text: &str) -> Result<(), String> {
        Clipboard::default().set_text(Arc::new(text.as_bytes().to_vec()))
    }

    fn clear_matching(&self, digests: &[u64]) -> Result<bool, String> {
        let ours = |bytes: &[u8]| digests.contains(&io::digest(bytes));
        let clipboard = Clipboard::default();
        // A copied picture, or copied text.
        Ok(clipboard.clear_if(MIME, ours)? || clipboard.clear_if(TEXT_MIMES[0], ours)?)
    }
}

/// [`hand_over`] on a thread of its own, given up on after [`TOTAL_TIME`]. Call from a blocking context.
pub fn hand_over_within_limit(
    png: Option<Vec<u8>>,
    stays: bool,
    replaced: Vec<u64>,
) -> Result<Report, String> {
    within_limit(move || {
        hand_over(
            &Real::default(),
            &Handover {
                png: png.as_deref(),
                window_stays: stays,
                replaced_unredacted: &replaced,
            },
        )
    })
}

/// [`hand_over_text`] under the same limit.
pub fn hand_over_text_within_limit(text: String, stays: bool) -> Result<Report, String> {
    within_limit(move || hand_over_text(&Real::default(), &text, stays))
}

fn within_limit(work: impl FnOnce() -> Report + Send + 'static) -> Result<Report, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("handover".into())
        .spawn(move || {
            let _ = tx.send(work());
        })
        .map_err(|e| format!("cannot start the hand-over: {e}"))?;
    rx.recv_timeout(TOTAL_TIME)
        .map_err(|_| "the hand-over took too long".to_string())
}
