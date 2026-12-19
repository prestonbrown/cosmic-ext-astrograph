//! Dragging a picture into another app: a `wl_data_source` that offers the file's address and the picture itself.

use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use wayland_client::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_offer::WlDataOffer,
    wl_data_source::{self, WlDataSource},
};
use wayland_client::{Connection, Dispatch, QueueHandle, event_created_child};

use super::actions::uri_list;
use crate::overlay::state::State;

pub const URI_LIST: &str = "text/uri-list";
pub const PNG: &str = "image/png";

/// How a drag ended, as the compositor told us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Running,
    /// Released over an app that wants it; the transfer may still be going on.
    Performed,
    /// The app has the data.
    Dropped,
    /// Nobody took it.
    Canceled,
}

/// What a drag offers and how it ended. Shared with the source's event handler.
pub struct Payload {
    file: PathBuf,
    outcome: AtomicU8,
}

impl Payload {
    pub fn new(file: PathBuf) -> Arc<Payload> {
        Arc::new(Payload {
            file,
            outcome: AtomicU8::new(0),
        })
    }

    pub fn outcome(&self) -> Outcome {
        match self.outcome.load(Ordering::Acquire) {
            1 => Outcome::Dropped,
            2 => Outcome::Canceled,
            3 => Outcome::Performed,
            _ => Outcome::Running,
        }
    }

    /// Records how the drag went. A drag that ended stays ended; a performed drop can still finish or be canceled.
    fn end(&self, how: Outcome) {
        let code = match how {
            Outcome::Running => return,
            Outcome::Dropped => 1,
            Outcome::Canceled => 2,
            Outcome::Performed => 3,
        };
        let _ = self
            .outcome
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                match (old, how) {
                    (0, _) | (3, Outcome::Dropped | Outcome::Canceled) => Some(code),
                    _ => None,
                }
            });
    }

    /// The bytes offered as `mime`, or `None` for a type this source does not offer.
    pub fn bytes(&self, mime: &str) -> Option<Vec<u8>> {
        match mime {
            URI_LIST => Some(uri_list(&self.file).into_bytes()),
            PNG => std::fs::read(&self.file).ok(),
            _ => None,
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlDataDevice,
        _: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        _: wayland_client::protocol::wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlDataSource, Arc<Payload>> for State {
    fn event(
        _: &mut Self,
        _: &WlDataSource,
        event: wl_data_source::Event,
        payload: &Arc<Payload>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => send(payload.clone(), mime_type, fd),
            wl_data_source::Event::DndDropPerformed => payload.end(Outcome::Performed),
            wl_data_source::Event::DndFinished => payload.end(Outcome::Dropped),
            wl_data_source::Event::Cancelled => payload.end(Outcome::Canceled),
            _ => {}
        }
    }
}

/// Writes the offered bytes to the receiver on a thread of its own, so a slow reader never stalls the pointer.
fn send(payload: Arc<Payload>, mime: String, fd: OwnedFd) {
    std::thread::spawn(move || match payload.bytes(&mime) {
        Some(bytes) => {
            let wrote = File::from(fd).write_all(&bytes);
            crate::log!(
                "thumbnail: sent {} bytes as {mime}: {:?}",
                bytes.len(),
                wrote.map_err(|e| e.kind())
            );
        }
        None => crate::log!("thumbnail: asked for {mime}, which is not offered"),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_source_offers_the_address_and_the_picture_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a b.png");
        std::fs::write(&file, b"PNGDATA").unwrap();
        let p = Payload::new(file.clone());
        assert_eq!(
            p.bytes(URI_LIST).unwrap(),
            format!("file://{}/a%20b.png\r\n", dir.path().display()).into_bytes()
        );
        assert_eq!(p.bytes(PNG).unwrap(), b"PNGDATA");
        assert!(p.bytes("text/plain").is_none());
        std::fs::remove_file(&file).unwrap();
        assert!(p.bytes(PNG).is_none());
    }

    #[test]
    fn the_first_ending_wins_but_a_performed_drop_can_still_finish() {
        let p = Payload::new(PathBuf::from("/x"));
        assert_eq!(p.outcome(), Outcome::Running);
        p.end(Outcome::Performed);
        assert_eq!(p.outcome(), Outcome::Performed);
        p.end(Outcome::Dropped);
        assert_eq!(p.outcome(), Outcome::Dropped);
        p.end(Outcome::Canceled);
        assert_eq!(p.outcome(), Outcome::Dropped);
        let q = Payload::new(PathBuf::from("/x"));
        q.end(Outcome::Canceled);
        assert_eq!(q.outcome(), Outcome::Canceled);
    }
}
