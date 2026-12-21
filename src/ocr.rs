//! Reads the text in a picture with Tesseract, the program installed on this machine.
//!
//! The picture goes to the program's standard input as a PNG and the text comes back on its standard output, so
//! nothing is written to disk. The read runs on the caller's thread and polls a cancel flag; a canceled read kills
//! the program. Callers hand it flattened pixels (redactions already drawn in), so text under a redaction is never
//! in what Tesseract sees.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::editor::io::Picture;

/// The program looked for on `PATH`.
const PROGRAM: &str = "tesseract";
/// A read that takes longer than this is given up.
const LIMIT: Duration = Duration::from_secs(180);
/// Pictures up to this many pixels are enlarged twofold first; small interface text reads far better that way.
const ENLARGE_UP_TO: u64 = 2_500_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Tesseract is not installed.
    Missing,
    /// The read ran and found nothing.
    NoText,
    /// The caller gave up.
    Canceled,
    /// Tesseract runs but has no data for its language.
    MissingLanguage,
    /// The program could not run or reported an error.
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Missing => f.write_str(
                "Copy text needs Tesseract. Install the package tesseract-ocr, then try again.",
            ),
            Error::NoText => f.write_str("No text was found in the picture."),
            Error::Canceled => f.write_str("Reading the text was canceled."),
            Error::MissingLanguage => f.write_str(
                "Copy text needs the English language data for Tesseract. Install the package tesseract-ocr-eng, then try again.",
            ),
            Error::Failed(_) => f.write_str("The text could not be read."),
        }
    }
}

/// The first executable named `tesseract` in the folders of `path`.
pub fn find_in(path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .map(|d| d.join(PROGRAM))
        .find(|p| {
            std::fs::metadata(p)
                .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        })
}

/// Whether Tesseract is installed, by this process's `PATH`.
pub fn available() -> bool {
    find_in(std::env::var_os("PATH").as_deref()).is_some()
}

/// The part of `pic` at `x`, `y`, `w` by `h`, limited to the picture.
pub fn region(pic: &Picture, x: u32, y: u32, w: u32, h: u32) -> Picture {
    let x = x.min(pic.width);
    let y = y.min(pic.height);
    let w = w.min(pic.width - x);
    let h = h.min(pic.height - y);
    let c = usize::from(pic.channels);
    let mut data = Vec::with_capacity(w as usize * h as usize * c);
    for row in y..y + h {
        let start = (row as usize * pic.width as usize + x as usize) * c;
        data.extend_from_slice(&pic.data[start..start + w as usize * c]);
    }
    Picture {
        width: w,
        height: h,
        channels: pic.channels,
        data,
        format: pic.format,
        color_chunks: Vec::new(),
    }
}

/// Gray pixels on white, enlarged when small, as a PNG.
fn prepare(pic: &Picture) -> Result<Vec<u8>, Error> {
    use image::imageops::{FilterType, resize};
    let c = usize::from(pic.channels);
    let gray: Vec<u8> = pic
        .data
        .chunks_exact(c)
        .map(|px| {
            let (r, g, b) = match c {
                1 | 2 => (px[0], px[0], px[0]),
                _ => (px[0], px[1], px[2]),
            };
            let luma = (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000;
            let alpha = match c {
                2 => u32::from(px[1]),
                4 => u32::from(px[3]),
                _ => 255,
            };
            ((luma * alpha + 255 * (255 - alpha)) / 255) as u8
        })
        .collect();
    let img = image::GrayImage::from_raw(pic.width, pic.height, gray)
        .ok_or_else(|| Error::Failed("the picture's size does not match its pixels".into()))?;
    let big = u64::from(pic.width) * u64::from(pic.height) <= ENLARGE_UP_TO;
    let img = if big && pic.width > 0 && pic.height > 0 {
        resize(&img, pic.width * 2, pic.height * 2, FilterType::CatmullRom)
    } else {
        img
    };
    let mut out = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    image::ImageEncoder::write_image(
        encoder,
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::L8,
    )
    .map_err(|e| Error::Failed(e.to_string()))?;
    Ok(out)
}

/// Tesseract's output without page marks, trailing spaces or blank lines at the end.
pub fn clean(raw: &str) -> String {
    raw.replace('\x0c', "")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

/// Kills the program and everything in its process group, and reaps it.
fn stop(child: &mut std::process::Child) {
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    let _ = child.kill();
    let _ = child.wait();
}

/// Reads the text in `pic` with the Tesseract on this process's `PATH`.
pub fn recognize(pic: &Picture, cancel: &AtomicBool) -> Result<String, Error> {
    recognize_on(std::env::var_os("PATH").as_deref(), pic, cancel)
}

/// [`recognize`] with the folders to search for the program given.
pub fn recognize_on(
    path: Option<&OsStr>,
    pic: &Picture,
    cancel: &AtomicBool,
) -> Result<String, Error> {
    let program = find_in(path).ok_or(Error::Missing)?;
    recognize_with(&program, pic, cancel)
}

/// Reads the text in `pic` with the program at `program`.
pub fn recognize_with(program: &Path, pic: &Picture, cancel: &AtomicBool) -> Result<String, Error> {
    recognize_within(program, pic, cancel, LIMIT)
}

/// [`recognize_with`] giving up after `limit`.
pub fn recognize_within(
    program: &Path,
    pic: &Picture,
    cancel: &AtomicBool,
    limit: Duration,
) -> Result<String, Error> {
    let started = Instant::now();
    let png = prepare(pic)?;
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    // Its own process group, so a stop reaches anything the program started.
    command.process_group(0);
    // The program dies with the thread that started it, so closing a window or stopping the service during a read
    // leaves nothing running.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command
        .args(["stdin", "stdout"])
        // One thread per read: more only spin on a shared machine.
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::Missing,
            k => Error::Failed(format!("cannot start: {k:?}")),
        })?;
    // Both pipes move on threads of their own, so a full pipe never stalls either side.
    let mut stdin = child.stdin.take().expect("piped");
    let mut stdout = child.stdout.take().expect("piped");
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&png);
    });
    // Only the kind of complaint is kept: what the program says may quote the picture.
    let mut stderr = child.stderr.take().expect("piped");
    let complaint = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = (&mut stderr).take(64 << 10).read_to_end(&mut text);
        let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        let text = String::from_utf8_lossy(&text);
        text.contains("Error opening data file") || text.contains("Failed loading language")
    });
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stdout.read_to_end(&mut text);
        text
    });
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(e) => break Err(Error::Failed(format!("{:?}", e.kind()))),
        }
        if cancel.load(Ordering::SeqCst) {
            stop(&mut child);
            break Err(Error::Canceled);
        }
        if started.elapsed() > limit {
            stop(&mut child);
            break Err(Error::Failed("took too long".into()));
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    let _ = writer.join();
    let text = reader.join().unwrap_or_default();
    let no_language = complaint.join().unwrap_or(false);
    let status = outcome?;
    crate::log!(
        "ocr: {}x{} picture read in {} ms, exit {:?}, {} bytes",
        pic.width,
        pic.height,
        started.elapsed().as_millis(),
        status.code(),
        text.len()
    );
    if !status.success() {
        if no_language {
            return Err(Error::MissingLanguage);
        }
        return Err(Error::Failed(format!("exit {:?}", status.code())));
    }
    let text = clean(&String::from_utf8_lossy(&text));
    if text.is_empty() {
        Err(Error::NoText)
    } else {
        Ok(text)
    }
}

#[cfg(test)]
#[path = "ocr_tests.rs"]
pub(crate) mod tests;
