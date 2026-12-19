//! Why an overlay call failed. The compositor's replies never panic; they end up here.

use crate::capture;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// No compositor to connect to.
    Connect(String),
    /// The connection broke. Make a new `Overlay`.
    Connection(String),
    /// The compositor lacks a protocol the overlay needs.
    MissingProtocol(&'static str),
    /// No screen could be captured and shown. Holds each screen's name and why.
    NoScreens(Vec<(String, capture::Error)>),
    /// Capturing failed as a whole (not one screen).
    Capture(capture::Error),
    /// Shared memory for the overlay's own buffers could not be made.
    Memory(String),
    /// No font could be loaded for the size label.
    Font(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Connect(e) => write!(f, "no compositor: {e}"),
            Error::Connection(e) => write!(f, "connection lost: {e}"),
            Error::MissingProtocol(p) => write!(f, "the compositor does not offer {p}"),
            Error::NoScreens(why) => {
                write!(f, "no screen could be shown")?;
                for (name, e) in why {
                    write!(f, "; {name}: {e}")?;
                }
                Ok(())
            }
            Error::Capture(e) => write!(f, "capture failed: {e}"),
            Error::Memory(e) => write!(f, "overlay memory: {e}"),
            Error::Font(e) => write!(f, "no font: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<capture::Error> for Error {
    fn from(e: capture::Error) -> Self {
        Error::Capture(e)
    }
}
