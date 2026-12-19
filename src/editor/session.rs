//! One editing session: the picture, the marks, and what pointer and key input do to them. No windows: the
//! interface hands in positions in window pixels and shows the frame it gets back.

use std::path::PathBuf;

use super::chrome;
use super::constrain;
use super::history::History;
use super::hit::{self, Handle};
use super::io::{self, Picture, SaveError};
use super::keys::{self, Cmd, Key, Mods, Tool};
use super::marks::{Doc, Pt, Rect, RedactStyle, Shape, Style};
use super::render::{self, View};
use super::view::{Display, Viewport};
use crate::overlay::text::Text;

/// Pointer reach for picking a mark and for its handles, in window pixels.
const PICK_REACH: f32 = 6.0;
const HANDLE_REACH: f32 = 9.0;
/// A drag shorter than this, in window pixels, draws nothing.
const MIN_DRAG: f32 = 3.0;
/// Pen points closer than this, in window pixels, are dropped.
const PEN_STEP: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Other,
}

enum Drag {
    /// Drawing the mark `id`, which began at `start`.
    Draw {
        id: u32,
        start: Pt,
        before: Doc,
    },
    Move {
        id: u32,
        last: Pt,
        before: Doc,
    },
    Resize {
        id: u32,
        handle: Handle,
        before: Doc,
    },
    Crop {
        start: Pt,
        before: Doc,
    },
    Pan {
        last: (f32, f32),
    },
}

/// A text mark being typed into.
struct Editing {
    id: u32,
    before: Doc,
}

pub struct Session {
    pub path: PathBuf,
    pic: Picture,
    pub doc: Doc,
    history: History,
    saved: Doc,
    pub tool: Tool,
    pub style: Style,
    pub selected: Option<u32>,
    drag: Option<Drag>,
    editing: Option<Editing>,
    pub viewport: Viewport,
    display: Display,
    font: Text,
    /// Color around the picture.
    pub background: [u8; 3],
}

impl Session {
    pub fn new(pic: Picture, path: PathBuf, font: Text) -> Session {
        Session {
            path,
            viewport: Viewport::new(pic.width, pic.height),
            pic,
            doc: Doc::default(),
            history: History::default(),
            saved: Doc::default(),
            tool: Tool::Arrow,
            style: Style::default(),
            selected: None,
            drag: None,
            editing: None,
            display: Display::new(),
            font,
            background: [0x20, 0x20, 0x20],
        }
    }

    pub fn picture(&self) -> &Picture {
        &self.pic
    }

    pub fn resize(&mut self, w: f32, h: f32) {
        self.viewport.width = w.max(1.0);
        self.viewport.height = h.max(1.0);
    }

    fn view(&self) -> View {
        self.viewport.view(self.pic.width, self.pic.height)
    }

    fn at(&self, x: f32, y: f32) -> Pt {
        self.view().to_picture(Pt::new(x, y))
    }

    /// Window pixels per picture pixel, for turning pixel reaches into picture distances.
    fn px(&self, window_px: f32) -> f32 {
        window_px / self.view().scale
    }

    pub fn dirty(&self) -> bool {
        self.doc != self.saved
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn editing_text(&self) -> bool {
        self.editing.is_some()
    }

    // ---- tools and style ----

    pub fn set_tool(&mut self, tool: Tool) {
        self.finish_text();
        self.tool = tool;
        if tool != Tool::Select {
            self.selected = None;
        }
    }

    /// Changes the style for new marks and for the selected mark.
    pub fn restyle(&mut self, change: impl Fn(&mut Style)) {
        change(&mut self.style);
        if let Some(id) = self.selected {
            let before = self.doc.clone();
            if let Some(m) = self.doc.get_mut(id) {
                change(&mut m.style);
                if self.doc != before {
                    self.history.record(before);
                }
            }
        }
    }

    pub fn set_redact_style(&mut self, style: RedactStyle) {
        self.restyle(|s| s.redact = style);
    }

    // ---- pointer ----

    pub fn press(&mut self, x: f32, y: f32, button: Button) {
        if button == Button::Middle {
            self.drag = Some(Drag::Pan { last: (x, y) });
            return;
        }
        if button != Button::Left {
            return;
        }
        let p = self.at(x, y);
        if self.editing.is_some() {
            self.finish_text();
        }
        let before = self.doc.clone();
        let style = self.style;
        match self.tool {
            Tool::Select => self.press_select(p, before),
            Tool::Arrow | Tool::Line => {
                let shape = if self.tool == Tool::Arrow {
                    Shape::Arrow { from: p, to: p }
                } else {
                    Shape::Line { from: p, to: p }
                };
                let id = self.doc.add(shape, style);
                self.drag = Some(Drag::Draw {
                    id,
                    start: p,
                    before,
                });
            }
            Tool::Rect | Tool::Ellipse | Tool::Redact => {
                let shape = match self.tool {
                    Tool::Rect => Shape::Rect { a: p, b: p },
                    Tool::Ellipse => Shape::Ellipse { a: p, b: p },
                    _ => Shape::Redact { a: p, b: p },
                };
                let id = self.doc.add(shape, style);
                self.drag = Some(Drag::Draw {
                    id,
                    start: p,
                    before,
                });
            }
            Tool::Pen | Tool::Highlighter => {
                let pts = vec![p];
                let shape = if self.tool == Tool::Pen {
                    Shape::Pen { pts }
                } else {
                    Shape::Highlight { pts }
                };
                let id = self.doc.add(shape, style);
                self.drag = Some(Drag::Draw {
                    id,
                    start: p,
                    before,
                });
            }
            Tool::Step => {
                self.doc.add(Shape::Step { at: p }, style);
                self.history.record(before);
            }
            Tool::Text => self.press_text(p, before),
            Tool::Crop => {
                self.doc.crop = Some(Rect::from_corners(p, p));
                self.drag = Some(Drag::Crop { start: p, before });
            }
        }
    }

    fn press_select(&mut self, p: Pt, before: Doc) {
        let hit_reach = self.px(HANDLE_REACH);
        if let Some(id) = self.selected
            && let Some(m) = self.doc.get(id)
            && let Some(handle) = hit::handle_at(m, p, hit_reach, &self.font)
        {
            self.drag = Some(Drag::Resize { id, handle, before });
            return;
        }
        self.selected = hit::topmost(&self.doc, p, self.px(PICK_REACH), &self.font);
        if let Some(id) = self.selected {
            self.drag = Some(Drag::Move {
                id,
                last: p,
                before,
            });
        }
    }

    fn press_text(&mut self, p: Pt, before: Doc) {
        let existing = hit::topmost(&self.doc, p, 0.0, &self.font)
            .and_then(|id| self.doc.get(id))
            .filter(|m| matches!(m.shape, Shape::Text { .. }))
            .map(|m| m.id);
        if let Some(id) = existing {
            self.editing = Some(Editing { id, before });
            return;
        }
        let style = self.style;
        let id = self.doc.add(
            Shape::Text {
                at: p,
                text: String::new(),
            },
            style,
        );
        self.editing = Some(Editing { id, before });
    }

    pub fn motion(&mut self, x: f32, y: f32, mods: Mods) {
        let p = self.at(x, y);
        let pen_step = self.px(PEN_STEP);
        let (w, h) = (self.pic.width as f32, self.pic.height as f32);
        match &mut self.drag {
            None => {}
            Some(Drag::Pan { last }) => {
                let (dx, dy) = (x - last.0, y - last.1);
                *last = (x, y);
                self.viewport
                    .pan_by(dx, dy, self.pic.width, self.pic.height);
            }
            Some(Drag::Draw { id, start, .. }) => {
                let (id, start) = (*id, *start);
                if let Some(m) = self.doc.get_mut(id) {
                    match &mut m.shape {
                        Shape::Arrow { from, to } | Shape::Line { from, to } => {
                            *from = start;
                            *to = if mods.shift {
                                constrain::straight(start, p)
                            } else {
                                p
                            };
                        }
                        Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Redact { a, b } => {
                            *a = start;
                            *b = if mods.shift {
                                constrain::square(start, p)
                            } else {
                                p
                            };
                        }
                        Shape::Pen { pts } | Shape::Highlight { pts }
                            if pts
                                .last()
                                .is_none_or(|l| constrain::far_enough(*l, p, pen_step)) =>
                        {
                            pts.push(p);
                        }
                        _ => {}
                    }
                }
            }
            Some(Drag::Move { id, last, .. }) => {
                let (dx, dy) = (p.x - last.x, p.y - last.y);
                *last = p;
                let id = *id;
                if let Some(m) = self.doc.get_mut(id) {
                    m.translate(dx, dy);
                }
            }
            Some(Drag::Resize { id, handle, .. }) => {
                let (id, handle) = (*id, *handle);
                if let Some(mut m) = self.doc.get(id).cloned() {
                    hit::drag_handle(&mut m, handle, p, mods.shift, &self.font);
                    if let Some(slot) = self.doc.get_mut(id) {
                        *slot = m;
                    }
                }
            }
            Some(Drag::Crop { start, .. }) => {
                let mut q = if mods.shift {
                    constrain::square(*start, p)
                } else {
                    p
                };
                q = Pt::new(q.x.clamp(0.0, w), q.y.clamp(0.0, h));
                self.doc.crop = Some(Rect::from_corners(
                    Pt::new(start.x.clamp(0.0, w), start.y.clamp(0.0, h)),
                    q,
                ));
            }
        }
    }

    pub fn release(&mut self, x: f32, y: f32, mods: Mods) {
        self.motion(x, y, mods);
        let min = self.px(MIN_DRAG);
        match self.drag.take() {
            None | Some(Drag::Pan { .. }) => {}
            Some(Drag::Draw { id, before, .. }) => {
                let big_enough = self.doc.get(id).is_some_and(|m| {
                    let b = m.bounds(&self.font);
                    match &m.shape {
                        Shape::Pen { pts } | Shape::Highlight { pts } => {
                            pts.len() > 1 || pts.is_empty()
                        }
                        Shape::Arrow { .. } | Shape::Line { .. } => {
                            b.width().hypot(b.height()) >= min
                        }
                        _ => b.width() >= min && b.height() >= min,
                    }
                });
                if big_enough {
                    self.history.record(before);
                } else {
                    self.doc.remove(id);
                }
            }
            Some(Drag::Move { before, .. }) | Some(Drag::Resize { before, .. }) => {
                if self.doc != before {
                    self.history.record(before);
                }
            }
            Some(Drag::Crop { before, .. }) => {
                let tiny = self
                    .doc
                    .crop
                    .is_none_or(|c| c.width() < min || c.height() < min);
                if tiny {
                    self.doc.crop = before.crop;
                } else if self.doc != before {
                    self.history.record(before);
                }
            }
        }
    }

    /// Wheel: zooms around the pointer. `lines` is positive when scrolling up (zoom in).
    pub fn wheel(&mut self, x: f32, y: f32, lines: f32) {
        let factor = 1.15f32.powf(lines.clamp(-10.0, 10.0));
        self.viewport
            .zoom_at(x, y, factor, self.pic.width, self.pic.height);
    }

    // ---- keys and commands ----

    /// Runs the commands for a key press and returns the ones the interface carries out itself
    /// (copy, save, save as).
    pub fn key(&mut self, mods: Mods, key: Key) -> Vec<Cmd> {
        keys::route(self.editing.is_some(), mods, key)
            .into_iter()
            .filter_map(|c| self.apply(c))
            .collect()
    }

    /// Applies a command; those needing the file system or clipboard come back for the interface.
    pub fn apply(&mut self, cmd: Cmd) -> Option<Cmd> {
        match cmd {
            Cmd::Tool(t) => self.set_tool(t),
            Cmd::Undo => self.undo(),
            Cmd::Redo => self.redo(),
            Cmd::DeleteSelected => self.delete_selected(),
            Cmd::Deselect => {
                self.selected = None;
                if self.tool == Tool::Crop {
                    self.set_crop(None);
                }
            }
            Cmd::Type(s) => self.edit_text(|t| t.push_str(&s)),
            Cmd::Newline => self.edit_text(|t| t.push('\n')),
            Cmd::EraseChar => self.edit_text(|t| {
                t.pop();
            }),
            Cmd::FinishText => self.finish_text(),
            Cmd::CancelText => self.cancel_text(),
            Cmd::Copy | Cmd::Save | Cmd::SaveAs => return Some(cmd),
        }
        None
    }

    pub fn undo(&mut self) {
        self.finish_text();
        if self.history.undo(&mut self.doc) {
            self.drop_stale_selection();
        }
    }

    pub fn redo(&mut self) {
        self.finish_text();
        if self.history.redo(&mut self.doc) {
            self.drop_stale_selection();
        }
    }

    fn drop_stale_selection(&mut self) {
        if self.selected.is_some_and(|id| self.doc.get(id).is_none()) {
            self.selected = None;
        }
    }

    pub fn delete_selected(&mut self) {
        if let Some(id) = self.selected.take() {
            let before = self.doc.clone();
            if self.doc.remove(id) {
                self.history.record(before);
            }
        }
    }

    pub fn set_crop(&mut self, crop: Option<Rect>) {
        if self.doc.crop != crop {
            self.history.record(self.doc.clone());
            self.doc.crop = crop;
        }
    }

    fn edit_text(&mut self, change: impl FnOnce(&mut String)) {
        let Some(e) = &self.editing else { return };
        if let Some(Shape::Text { text, .. }) = self.doc.get_mut(e.id).map(|m| &mut m.shape) {
            change(text);
        }
    }

    /// Keeps the typed text. An empty text mark is removed.
    pub fn finish_text(&mut self) {
        let Some(e) = self.editing.take() else { return };
        let empty = matches!(self.doc.get(e.id).map(|m| &m.shape), Some(Shape::Text { text, .. }) if text.is_empty());
        if empty {
            self.doc.remove(e.id);
        }
        if self.doc != e.before {
            self.history.record(e.before);
        }
    }

    /// Throws away what this edit typed.
    pub fn cancel_text(&mut self) {
        let Some(e) = self.editing.take() else { return };
        self.doc = e.before;
    }

    // ---- result ----

    /// The picture as it would be saved.
    pub fn export(&self) -> Picture {
        render::export(&self.pic, &self.doc, &self.font)
    }

    /// Encodes the result in the original's format, for saving.
    pub fn encoded(&self) -> std::io::Result<Vec<u8>> {
        io::encode(&self.export())
    }

    /// The result as a PNG for the clipboard.
    pub fn png(&self) -> std::io::Result<Vec<u8>> {
        let mut out = self.export();
        out.format = io::Format::Png;
        io::encode(&out)
    }

    /// Writes the result over the file it came from, or to `to`. On success the session holds the saved
    /// pixels and no marks: nothing of what lay under a redaction is kept.
    pub fn save(&mut self, to: Option<PathBuf>) -> Result<PathBuf, SaveError> {
        self.finish_text();
        let bytes = self
            .encoded()
            .map_err(|e| SaveError::Other(e.to_string()))?;
        let (target, existing) = match to {
            Some(p) => (p, false),
            None => (
                io::target_for(&self.path, self.pic.format),
                self.pic.format != io::Format::Other,
            ),
        };
        io::save_over(&target, &bytes, existing)?;
        self.pic = self.export();
        self.doc = Doc::default();
        self.saved = Doc::default();
        self.history = History::default();
        self.selected = None;
        self.display.reset();
        self.viewport.fit(self.pic.width, self.pic.height);
        self.path = target.clone();
        Ok(target)
    }

    /// True when the marks include a redaction.
    pub fn has_redaction(&self) -> bool {
        self.doc
            .marks
            .iter()
            .any(|m| matches!(m.shape, Shape::Redact { .. }))
    }

    // ---- drawing ----

    /// The window's pixels: the picture, the marks and the editing aids, as straight-alpha RGBA.
    pub fn frame(&mut self) -> (u32, u32, Vec<u8>) {
        let (w, h) = (
            self.viewport.width.round() as u32,
            self.viewport.height.round() as u32,
        );
        let view = self.view();
        let mut out = self
            .display
            .base(&self.pic, view, w, h, self.background)
            .to_vec();
        let mut layer = render::render_layer(&self.doc, view, w, h, &self.font);
        if let Some(keep) = self.doc.crop {
            chrome::crop(&mut layer, keep, (self.pic.width, self.pic.height), view);
        }
        if let Some(m) = self.selected.and_then(|id| self.doc.get(id)) {
            chrome::selection(&mut layer, m, view, &self.font);
        }
        if let Some(m) = self.editing.as_ref().and_then(|e| self.doc.get(e.id)) {
            chrome::caret(&mut layer, m, view, &self.font);
        }
        render::composite(&mut out, 4, &layer);
        (w, h, out)
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
