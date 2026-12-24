//! Saving and exporting a session's result. The heavy work (drawing the marks, encoding, writing) is a job that
//! owns copies of what it needs, so it can run on another thread while the window stays responsive.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::Session;
use crate::editor::history::History;
use crate::editor::io::{self, FileStamp, Format, Picture, SaveError};
use crate::editor::marks::{Doc, Rect, Shape};
use crate::editor::render;
use crate::overlay::text::Text;

/// What the last save did, for the words the window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveOutcome {
    /// The picture that was opened is still on disk as it was, so what lies under a redaction is still in it.
    pub original_kept: bool,
    /// The file replaced has other names, which still lead to the old picture.
    pub other_names: bool,
    /// The opened file itself was replaced.
    pub replaced_original: bool,
}

/// Draws the marks into the picture. Owns what it needs, so it can run anywhere.
pub struct RenderJob {
    pic: Arc<Picture>,
    doc: Doc,
    font: Text,
}

impl RenderJob {
    /// The picture with every mark drawn in and the crop applied.
    pub fn export(&self) -> Picture {
        render::export(&self.pic, &self.doc, &self.font)
    }

    /// The pixels to read text from: the result with every mark and redaction drawn in, or the part of it inside
    /// `area` (in the opened picture's pixels). Redacted places are white: the program finds nothing there and
    /// does not mistake the bars for characters. `None` when the area lies outside the result.
    pub fn text_picture(&self, area: Option<Rect>) -> Option<Picture> {
        let mut out = self.export();
        let (cx, cy, cw, ch) = render::crop_pixels(&self.doc, self.pic.width, self.pic.height);
        for mark in &self.doc.marks {
            if let Shape::Redact { a, b } = &mark.shape {
                let (x0, y0, x1, y1) = Rect::from_corners(*a, *b).pixels_covering();
                blank(
                    &mut out,
                    x0 - cx as i32,
                    y0 - cy as i32,
                    x1 - cx as i32,
                    y1 - cy as i32,
                );
            }
        }
        let Some(area) = area else {
            return Some(out);
        };
        let inside = Rect {
            x0: area.x0.round() - cx as f32,
            y0: area.y0.round() - cy as f32,
            x1: area.x1.round() - cx as f32,
            y1: area.y1.round() - cy as f32,
        }
        .clamp_to(cw as f32, ch as f32)?;
        let (x, y) = (inside.x0 as u32, inside.y0 as u32);
        let (w, h) = (
            (inside.x1 - inside.x0) as u32,
            (inside.y1 - inside.y0) as u32,
        );
        (w > 0 && h > 0).then(|| crate::ocr::region(&out, x, y, w, h))
    }

    /// The result as a PNG.
    pub fn png(&self) -> std::io::Result<Vec<u8>> {
        let mut out = self.export();
        out.format = Format::Png;
        io::encode(&out)
    }
}

/// Makes the whole-pixel box [x0, x1) x [y0, y1) of `pic`, limited to it, white.
fn blank(pic: &mut Picture, x0: i32, y0: i32, x1: i32, y1: i32) {
    let c = usize::from(pic.channels);
    let (w, h) = (pic.width as i32, pic.height as i32);
    for y in y0.max(0)..y1.min(h) {
        for x in x0.max(0)..x1.min(w) {
            let at = (y as usize * pic.width as usize + x as usize) * c;
            pic.data[at..at + c].fill(255);
        }
    }
}

/// How a save treats the file at its target.
enum Write {
    /// The opened file: it must still be the one the editor last saw.
    InPlace { stamp: Option<FileStamp> },
    /// A different file the user agreed to replace.
    Replace,
    /// A name nobody uses.
    New,
}

/// A save, ready to run.
pub struct SaveJob {
    render: RenderJob,
    target: PathBuf,
    format: Format,
    from: Format,
    write: Write,
    original: PathBuf,
    want_png: bool,
}

/// How long each part of a save took.
#[derive(Clone, Copy, Debug, Default)]
pub struct Took {
    pub render: Duration,
    pub encode: Duration,
    pub write: Duration,
}

/// What a finished save wrote.
pub struct Saved {
    picture: Picture,
    pub target: PathBuf,
    stamp: Option<FileStamp>,
    outcome: SaveOutcome,
    /// The result as a PNG, when the job was asked for one. For a PNG target these are the file's bytes.
    pub png: Option<Vec<u8>>,
    pub took: Took,
}

/// The result of running a [`SaveJob`].
pub struct SaveDone(pub Result<Saved, SaveError>);

impl SaveJob {
    /// Does the work: draws once, encodes once, writes. With `want_png` the PNG for the clipboard comes out of the
    /// same drawing (and for a PNG target is the very bytes written).
    pub fn run(self) -> SaveDone {
        SaveDone(self.run_inner())
    }

    fn run_inner(self) -> Result<Saved, SaveError> {
        let t0 = Instant::now();
        let mut picture = self.render.export();
        let t1 = Instant::now();
        // A profile is written in the file's own way; across PNG and JPEG it is dropped.
        if (self.from == Format::Jpeg) != (self.format == Format::Jpeg) {
            picture.color_chunks.clear();
        }
        picture.format = self.format;
        let bytes = io::encode(&picture).map_err(|e| SaveError::Other(e.to_string()))?;
        let other_png = (self.want_png && self.format != Format::Png)
            .then(|| {
                let kept = std::mem::take(&mut picture.color_chunks);
                picture.format = Format::Png;
                let png = io::encode(&picture);
                picture.format = self.format;
                picture.color_chunks = kept;
                png
            })
            .transpose()
            .map_err(|e| SaveError::Other(e.to_string()))?;
        let t2 = Instant::now();

        let mut other_names = false;
        match &self.write {
            Write::InPlace { stamp } => {
                if !self.target.exists() {
                    return Err(SaveError::Vanished);
                }
                if FileStamp::of(&self.target) != *stamp {
                    return Err(SaveError::Changed);
                }
                other_names = io::has_other_names(&self.target);
                io::save_over(&self.target, &bytes, true)?;
            }
            Write::Replace => io::save_over(&self.target, &bytes, false)?,
            Write::New => io::save_new(&self.target, &bytes)?,
        }
        let t3 = Instant::now();
        let same = io::same_file(&self.target, &self.original);
        Ok(Saved {
            stamp: FileStamp::of(&self.target),
            outcome: SaveOutcome {
                original_kept: !same,
                other_names,
                replaced_original: same,
            },
            png: if self.want_png {
                other_png.or(Some(bytes))
            } else {
                None
            },
            took: Took {
                render: t1 - t0,
                encode: t2 - t1,
                write: t3 - t2,
            },
            target: self.target,
            picture,
        })
    }
}

impl Session {
    /// What the last save did.
    pub fn outcome(&self) -> SaveOutcome {
        self.outcome
    }

    /// The marks and picture as they are now, for drawing the result somewhere else.
    pub fn render_job(&self) -> RenderJob {
        RenderJob {
            pic: Arc::clone(&self.pic),
            doc: self.doc.clone(),
            font: self.font.clone(),
        }
    }

    /// The picture as it would be saved.
    pub fn export(&self) -> Picture {
        self.render_job().export()
    }

    /// Encodes the result in the original's format, for saving.
    pub fn encoded(&self) -> std::io::Result<Vec<u8>> {
        io::encode(&self.export())
    }

    /// The result as a PNG for the clipboard.
    pub fn png(&self) -> std::io::Result<Vec<u8>> {
        self.render_job().png()
    }

    /// True when saving as `to` would replace a different file.
    pub fn would_replace(&self, to: &std::path::Path) -> bool {
        to.symlink_metadata().is_ok() && !io::same_file(to, &self.path)
    }

    /// The file a plain Save writes, and whether that is a new file beside the opened one rather than over it: a
    /// picture of a format that is not written back goes to a new PNG.
    pub fn save_target(&self) -> Result<(PathBuf, bool), SaveError> {
        if self.pic.format != Format::Other {
            return Ok((self.path.clone(), false));
        }
        io::unused_png_name(&self.path, |p| p.symlink_metadata().is_ok())
            .map(|p| (p, true))
            .ok_or_else(|| SaveError::Other("no free file name beside the original".into()))
    }

    /// Prepares a save over the file this came from, or to `to`, to run with [`SaveJob::run`] and hand back to
    /// [`Session::finish_save`]. A picture of a format that is not written back goes to a new PNG beside it. `to`
    /// must be a new name unless it is the opened file, or `replace_other` says a different file may be replaced.
    pub fn begin_save(
        &mut self,
        to: Option<PathBuf>,
        replace_other: bool,
        want_png: bool,
    ) -> Result<SaveJob, SaveError> {
        self.finish_drag();
        self.finish_text();
        let (target, format, write) = match to {
            Some(p) => {
                let format = io::format_for_name(&p).ok_or(SaveError::BadName)?;
                if io::same_file(&p, &self.path) {
                    (p, format, Write::InPlace { stamp: self.stamp })
                } else if p.symlink_metadata().is_ok() {
                    if !replace_other {
                        return Err(SaveError::Exists);
                    }
                    (p, format, Write::Replace)
                } else {
                    (p, format, Write::New)
                }
            }
            None => match self.save_target()? {
                (target, true) => (target, Format::Png, Write::New),
                (target, false) => (
                    target,
                    self.pic.format,
                    Write::InPlace { stamp: self.stamp },
                ),
            },
        };
        Ok(SaveJob {
            render: self.render_job(),
            target,
            format,
            from: self.pic.format,
            write,
            original: self.original.clone(),
            want_png,
        })
    }

    /// Takes in a finished save: the session now holds the saved pixels and no marks, so nothing of what lay under
    /// a redaction is kept. On an error nothing changes.
    pub fn finish_save(&mut self, done: SaveDone) -> Result<PathBuf, SaveError> {
        let saved = done.0?;
        self.outcome = saved.outcome;
        self.pic = Arc::new(saved.picture);
        self.doc = Doc::default();
        self.saved = Doc::default();
        self.history = History::default();
        self.selected = None;
        self.display.reset();
        self.viewport.fit(self.pic.width, self.pic.height);
        self.stamp = saved.stamp;
        self.path = saved.target.clone();
        Ok(saved.target)
    }

    /// Saves now, on this thread. See [`Session::begin_save`].
    pub fn save(&mut self, to: Option<PathBuf>) -> Result<PathBuf, SaveError> {
        let job = self.begin_save(to, false, false)?;
        self.finish_save(job.run())
    }

    /// Like [`Session::save`] to `to`, replacing a different file of that name.
    pub fn save_replacing(&mut self, to: PathBuf) -> Result<PathBuf, SaveError> {
        let job = self.begin_save(Some(to), true, false)?;
        self.finish_save(job.run())
    }
}
