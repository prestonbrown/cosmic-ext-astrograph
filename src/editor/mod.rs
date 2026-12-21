//! The markup editor's data and drawing. Nothing here knows about windows: the interface in
//! `src/bin/editor` feeds it pointer and key input and shows what [`render`] draws.
//!
//! Coordinates are picture pixels (`f32`, origin top left) unless a function says otherwise.

pub mod chrome;
pub mod constrain;
pub mod handover;
pub mod history;
pub mod hit;
pub mod io;
pub mod keys;
pub mod marks;
pub mod notes;
pub mod reading;
pub mod render;
pub mod session;
pub mod textedit;
pub mod thumbnails;
pub mod view;

pub use history::History;
pub use marks::{Doc, Mark, Pt, Rect, Shape, Style};
