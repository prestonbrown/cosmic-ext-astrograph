//! Every way a capture can fail. The compositor's replies never panic; they end up here.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// No compositor to connect to (no `WAYLAND_DISPLAY`, or its socket is gone).
    Connect(String),
    /// The connection broke after it was made. The `Capturer` is unusable; connect again.
    Connection(String),
    /// The compositor lacks a protocol the request needs.
    MissingProtocol(&'static str),
    /// A screen was announced but its name or logical size has not arrived.
    ScreenNotReady,
    /// No open window has this id.
    NoSuchWindow,
    /// The compositor stopped the session before it described a buffer: the source can't be captured
    /// (a Flatpak client, for one).
    Refused,
    /// The compositor stopped the session after it had accepted it.
    Stopped,
    /// The compositor accepted the capture and then failed it; the text is its reason.
    Failed(String),
    /// No answer within the time limit.
    TimedOut,
    /// The compositor offers no shared-memory format this module can read.
    NoFormat,
    /// A picture size that can't be allocated or described.
    BadSize(String),
    /// The picture's memory could not be created or mapped.
    Memory(String),
    /// The compositor sent a transform value outside the eight defined ones.
    BadTransform(u32),
    /// The picture's bytes do not match its stated size, stride and format.
    BadPicture(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Connect(e) => write!(f, "no compositor: {e}"),
            Error::Connection(e) => write!(f, "connection lost: {e}"),
            Error::MissingProtocol(p) => write!(f, "the compositor does not offer {p}"),
            Error::ScreenNotReady => write!(f, "screen information has not arrived"),
            Error::NoSuchWindow => write!(f, "no such window"),
            Error::Refused => write!(f, "the compositor refused the capture"),
            Error::Stopped => write!(f, "the compositor stopped the capture"),
            Error::Failed(r) => write!(f, "the capture failed: {r}"),
            Error::TimedOut => write!(f, "the capture timed out"),
            Error::NoFormat => write!(f, "no readable shared-memory format offered"),
            Error::BadSize(e) => write!(f, "bad picture size: {e}"),
            Error::Memory(e) => write!(f, "picture memory: {e}"),
            Error::BadTransform(t) => write!(f, "unknown transform {t}"),
            Error::BadPicture(e) => write!(f, "inconsistent picture: {e}"),
        }
    }
}

impl std::error::Error for Error {}
