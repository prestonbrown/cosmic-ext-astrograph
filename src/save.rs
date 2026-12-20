//! Writes pictures to disk and prepares them for the clipboard.

use std::borrow::Cow;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use chrono::NaiveDateTime;

use crate::geometry::PixelRect;
use crate::naming;

/// An upright picture of 8-bit RGB pixels, rows top to bottom with no padding.
#[derive(Clone, Copy, Debug)]
pub struct RgbImage<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a [u8],
}

/// An upright picture of 8-bit pixels with 3 (RGB) or 4 (RGBA, straight alpha) bytes each, rows top to bottom
/// with no padding. Every saving function takes anything that converts into this.
#[derive(Clone, Copy, Debug)]
pub struct Pixels<'a> {
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub data: &'a [u8],
}

impl<'a> From<RgbImage<'a>> for Pixels<'a> {
    fn from(img: RgbImage<'a>) -> Self {
        Pixels {
            width: img.width,
            height: img.height,
            channels: 3,
            data: img.data,
        }
    }
}

impl<'a> From<&'a crate::capture::Image> for Pixels<'a> {
    fn from(img: &'a crate::capture::Image) -> Self {
        Pixels {
            width: img.width,
            height: img.height,
            channels: img.channels,
            data: &img.data,
        }
    }
}

/// What a save produced.
#[derive(Debug)]
pub struct Saved {
    /// The file written, `None` when only the bytes were wanted.
    pub path: Option<PathBuf>,
    /// The PNG, ready for the clipboard.
    pub png: Vec<u8>,
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.to_owned())
}

/// The rows of `rect` as one run of pixel bytes, borrowed when the rectangle spans the full width.
fn crop<'a>(img: &Pixels<'a>, rect: PixelRect) -> io::Result<Cow<'a, [u8]>> {
    if img.channels != 3 && img.channels != 4 {
        return Err(invalid("pictures have 3 or 4 channels"));
    }
    let ch = img.channels as usize;
    let (w, h) = (img.width as usize, img.height as usize);
    if img.data.len() != w * h * ch {
        return Err(invalid("picture size does not match its pixels"));
    }
    if !rect.fits_in(img.width, img.height) {
        return Err(invalid("region is outside the picture"));
    }
    let (x, y, rw, rh) = (
        rect.x as usize,
        rect.y as usize,
        rect.w as usize,
        rect.h as usize,
    );
    if rw == w {
        return Ok(Cow::Borrowed(&img.data[y * w * ch..(y + rh) * w * ch]));
    }
    let mut out = Vec::with_capacity(rw * rh * ch);
    for row in y..y + rh {
        let start = (row * w + x) * ch;
        out.extend_from_slice(&img.data[start..start + rw * ch]);
    }
    Ok(Cow::Owned(out))
}

/// Encodes the part of `img` inside `rect` as a PNG: 8-bit RGB or RGBA, fast compression, no text or other
/// metadata.
pub fn encode_png<'a>(img: impl Into<Pixels<'a>>, rect: PixelRect) -> io::Result<Vec<u8>> {
    let img = img.into();
    let pixels = crop(&img, rect)?;
    let mut out = Vec::with_capacity(pixels.len() / 2 + 1024);
    let mut enc = png::Encoder::new(&mut out, rect.w, rect.h);
    enc.set_color(if img.channels == 4 {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header().map_err(io::Error::other)?;
    writer.write_image_data(&pixels).map_err(io::Error::other)?;
    writer.finish().map_err(io::Error::other)?;
    Ok(out)
}

/// Saves the part of `img` inside `rect` into `dir` under the name for `time`, creating `dir` if needed.
/// The bytes go to a hidden temp file first and take their final name only when complete, without replacing
/// an existing file. On any error nothing is left behind.
pub fn save_png<'a>(
    img: impl Into<Pixels<'a>>,
    rect: PixelRect,
    dir: &Path,
    time: &NaiveDateTime,
) -> io::Result<Saved> {
    let png = encode_png(img, rect)?;
    let path = save_encoded(&png, dir, time)?;
    Ok(Saved {
        path: Some(path),
        png,
    })
}

/// Gives already encoded PNG bytes their file in `dir`; see [`save_png`].
pub fn save_encoded(png: &[u8], dir: &Path, time: &NaiveDateTime) -> io::Result<PathBuf> {
    write_new(dir, time, png, |from, to| fs::hard_link(from, to))
}

/// Encodes for the clipboard only.
pub fn png_only<'a>(img: impl Into<Pixels<'a>>, rect: PixelRect) -> io::Result<Saved> {
    Ok(Saved {
        path: None,
        png: encode_png(img, rect)?,
    })
}

/// Writes `png` to a new file in `dir`. `link` gives the temp file its final name and must fail with
/// `AlreadyExists` rather than replace. Folders that cannot hard-link (FAT, some network shares) get the bytes
/// written straight into a new file instead.
fn write_new(
    dir: &Path,
    time: &NaiveDateTime,
    png: &[u8],
    link: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let tmp = write_temp(dir, png, 0o666)?;
    let result = naming::claim(dir, time, |final_path| match link(&tmp, final_path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => write_direct(final_path, png),
        other => other,
    });
    let _ = fs::remove_file(&tmp);
    result
}

/// Writes `bytes` to a new hidden temp file in `dir` and syncs it, so a crash never leaves a final name on a
/// partial file (about 15 ms for 5 MB on an SSD). It is created with `mode` (less the umask), so a file meant to
/// be private is never readable by others, not even briefly. The caller gives it a name or removes it.
fn write_temp(dir: &Path, bytes: &[u8], mode: u32) -> io::Result<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let tmp = dir.join(format!(
        ".astrograph-{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    })();
    match written {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Replaces the file at `path` with `bytes` in one step: readers see the old file or the new one, never a
/// mix, and on any error the old file is untouched. A link is followed, so the file it points to is the one
/// replaced. The new file keeps the old one's permissions. A file the user cannot write is not replaced, even
/// though the folder would allow it.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let old = fs::metadata(&real).ok();
    if old.is_some() && !writable(&real) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let dir = real.parent().filter(|d| !d.as_os_str().is_empty());
    let dir = dir.unwrap_or_else(|| Path::new("."));
    let tmp = write_temp(dir, bytes, if old.is_some() { 0o600 } else { 0o666 })?;
    let result = (|| {
        if let Some(meta) = &old {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, &real)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
}

/// Writes `bytes` to `path`, which must not exist: the name is taken only when the bytes are complete, and an
/// existing file is never replaced (`AlreadyExists`).
pub fn create_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    let dir = dir.unwrap_or_else(|| Path::new("."));
    let tmp = write_temp(dir, bytes, 0o666)?;
    let result = match fs::hard_link(&tmp, path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => write_direct(path, bytes),
        other => other,
    };
    let _ = fs::remove_file(&tmp);
    result
}

fn write_direct(path: &Path, png: &[u8]) -> io::Result<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(e) = f.write_all(png) {
        drop(f);
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn time() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 18)
            .unwrap()
            .and_hms_opt(20, 42, 10)
            .unwrap()
    }

    /// 4 x 3 picture; the pixel at column c, row r is (10r + c, 100 + 10r + c, 200 + 10r + c), written out.
    const IMG4X3: [u8; 36] = [
        0, 100, 200, 1, 101, 201, 2, 102, 202, 3, 103, 203, //
        10, 110, 210, 11, 111, 211, 12, 112, 212, 13, 113, 213, //
        20, 120, 220, 21, 121, 221, 22, 122, 222, 23, 123, 223,
    ];

    fn img() -> RgbImage<'static> {
        RgbImage {
            width: 4,
            height: 3,
            data: &IMG4X3,
        }
    }

    fn decode(png_bytes: &[u8]) -> (u32, u32, png::ColorType, png::BitDepth, Vec<u8>) {
        let mut reader = png::Decoder::new(io::Cursor::new(png_bytes))
            .read_info()
            .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        buf.truncate(info.buffer_size());
        (
            info.width,
            info.height,
            info.color_type,
            info.bit_depth,
            buf,
        )
    }

    fn chunk_types(bytes: &[u8]) -> Vec<String> {
        let mut types = Vec::new();
        let mut i = 8;
        while i + 8 <= bytes.len() {
            let len = u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
            types.push(String::from_utf8_lossy(&bytes[i + 4..i + 8]).into_owned());
            i += 12 + len;
        }
        types
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_crop_has_exactly_the_pixels_inside_the_rect() {
        let png = encode_png(img(), PixelRect::new(1, 1, 2, 2)).unwrap();
        let (w, h, color, depth, pixels) = decode(&png);
        assert_eq!(
            (w, h, color, depth),
            (2, 2, png::ColorType::Rgb, png::BitDepth::Eight)
        );
        assert_eq!(
            pixels,
            vec![11, 111, 211, 12, 112, 212, 21, 121, 221, 22, 122, 222]
        );
    }

    #[test]
    fn a_full_width_crop_takes_whole_rows() {
        let png = encode_png(img(), PixelRect::new(0, 1, 4, 1)).unwrap();
        let (w, h, _, _, pixels) = decode(&png);
        assert_eq!((w, h), (4, 1));
        assert_eq!(pixels, IMG4X3[12..24].to_vec());
    }

    #[test]
    fn the_whole_picture_round_trips() {
        let (w, h, _, _, pixels) = decode(&encode_png(img(), PixelRect::new(0, 0, 4, 3)).unwrap());
        assert_eq!((w, h), (4, 3));
        assert_eq!(pixels, IMG4X3.to_vec());
    }

    #[test]
    fn a_single_corner_pixel_crops_correctly() {
        let (_, _, _, _, pixels) = decode(&encode_png(img(), PixelRect::new(3, 2, 1, 1)).unwrap());
        assert_eq!(pixels, vec![23, 123, 223]);
    }

    #[test]
    fn the_file_carries_no_metadata_chunks() {
        let png = encode_png(img(), PixelRect::new(0, 0, 4, 3)).unwrap();
        assert_eq!(chunk_types(&png), vec!["IHDR", "IDAT", "IEND"]);
    }

    #[test]
    fn a_rect_outside_the_picture_is_refused() {
        for rect in [
            PixelRect::new(3, 0, 2, 1),
            PixelRect::new(0, 2, 1, 2),
            PixelRect::new(0, 0, 0, 1),
            PixelRect::new(4, 0, 1, 1),
        ] {
            assert_eq!(
                encode_png(img(), rect).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{rect:?}"
            );
        }
    }

    #[test]
    fn pixels_that_do_not_fill_the_picture_are_refused() {
        let short = RgbImage {
            width: 4,
            height: 3,
            data: &IMG4X3[..35],
        };
        assert!(encode_png(short, PixelRect::new(0, 0, 1, 1)).is_err());
    }

    #[test]
    fn save_writes_the_named_file_with_the_returned_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Pictures").join("Screenshots");
        let saved = save_png(img(), PixelRect::new(1, 0, 2, 3), &dir, &time()).unwrap();
        let path = saved.path.unwrap();
        assert_eq!(path, dir.join("Screenshot 2026-12-18 at 20.42.10.png"));
        assert_eq!(fs::read(&path).unwrap(), saved.png);
        assert_eq!(files(&dir), vec!["Screenshot 2026-12-18 at 20.42.10.png"]);
    }

    #[test]
    fn a_second_save_in_the_same_second_gets_a_new_name_and_keeps_the_first() {
        let tmp = tempfile::tempdir().unwrap();
        let a = save_png(img(), PixelRect::new(0, 0, 1, 1), tmp.path(), &time()).unwrap();
        let b = save_png(img(), PixelRect::new(1, 1, 2, 2), tmp.path(), &time()).unwrap();
        assert_eq!(fs::read(a.path.unwrap()).unwrap(), a.png);
        assert_eq!(
            files(tmp.path()),
            vec![
                "Screenshot 2026-12-18 at 20.42.10 (2).png",
                "Screenshot 2026-12-18 at 20.42.10.png"
            ]
        );
        assert_eq!(fs::read(b.path.unwrap()).unwrap(), b.png);
        assert_ne!(a.png, b.png);
    }

    #[test]
    fn saves_from_several_threads_never_overwrite_each_other() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    let saved =
                        save_png(img(), PixelRect::new(i % 4, 0, 1, 1), &dir, &time()).unwrap();
                    (saved.path.unwrap(), saved.png)
                })
            })
            .collect();
        for h in handles {
            let (path, png) = h.join().unwrap();
            assert_eq!(fs::read(path).unwrap(), png);
        }
        assert_eq!(files(&dir).len(), 8);
    }

    #[test]
    fn a_refused_region_leaves_no_file() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(save_png(img(), PixelRect::new(3, 0, 2, 1), tmp.path(), &time()).is_err());
        assert_eq!(files(tmp.path()), Vec::<String>::new());
    }

    #[test]
    fn an_unwritable_folder_fails_and_leaves_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ro");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        let result = save_png(img(), PixelRect::new(0, 0, 1, 1), &dir, &time());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(result.is_err());
        assert_eq!(files(&dir), Vec::<String>::new());
    }

    #[test]
    fn a_folder_that_is_really_a_file_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("f");
        fs::write(&file, b"x").unwrap();
        assert!(
            save_png(
                img(),
                PixelRect::new(0, 0, 1, 1),
                &file.join("sub"),
                &time()
            )
            .is_err()
        );
        assert_eq!(fs::read(&file).unwrap(), b"x");
    }

    #[test]
    fn folders_without_hard_links_get_the_bytes_written_directly() {
        let tmp = tempfile::tempdir().unwrap();
        let no_links = |_: &Path, _: &Path| Err(io::Error::from(io::ErrorKind::Unsupported));
        let first = write_new(tmp.path(), &time(), b"one", no_links).unwrap();
        let second = write_new(tmp.path(), &time(), b"two", no_links).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"one");
        assert_eq!(fs::read(&second).unwrap(), b"two");
        assert_eq!(files(tmp.path()).len(), 2);
    }

    #[test]
    fn a_failure_while_naming_removes_the_temp_file() {
        let tmp = tempfile::tempdir().unwrap();
        let err = write_new(tmp.path(), &time(), b"x", |_, _| {
            Err(io::Error::from(io::ErrorKind::AlreadyExists))
        });
        assert_eq!(err.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(files(tmp.path()), Vec::<String>::new());
    }

    #[test]
    fn png_only_writes_no_file() {
        let saved = png_only(img(), PixelRect::new(0, 0, 2, 2)).unwrap();
        assert_eq!(saved.path, None);
        assert_eq!(decode(&saved.png).0, 2);
    }

    /// 3 x 2 RGBA: pixel (c, r) is (c, r, 50, 200 + 10c + r), written out.
    const RGBA3X2: [u8; 24] = [
        0, 0, 50, 200, 1, 0, 50, 210, 2, 0, 50, 220, //
        0, 1, 50, 201, 1, 1, 50, 211, 2, 1, 50, 221,
    ];

    fn rgba() -> Pixels<'static> {
        Pixels {
            width: 3,
            height: 2,
            channels: 4,
            data: &RGBA3X2,
        }
    }

    #[test]
    fn an_rgba_crop_keeps_four_channels_and_straight_alpha() {
        let png = encode_png(rgba(), PixelRect::new(1, 0, 2, 2)).unwrap();
        let mut reader = png::Decoder::new(io::Cursor::new(&png))
            .read_info()
            .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type, info.bit_depth),
            (2, 2, png::ColorType::Rgba, png::BitDepth::Eight)
        );
        assert_eq!(
            buf[..info.buffer_size()].to_vec(),
            vec![1, 0, 50, 210, 2, 0, 50, 220, 1, 1, 50, 211, 2, 1, 50, 221]
        );
        assert_eq!(chunk_types(&png), vec!["IHDR", "IDAT", "IEND"]);
    }

    #[test]
    fn a_full_width_rgba_crop_takes_whole_rows() {
        let (_, _, color, _, pixels) =
            decode(&encode_png(rgba(), PixelRect::new(0, 1, 3, 1)).unwrap());
        assert_eq!(color, png::ColorType::Rgba);
        assert_eq!(pixels, RGBA3X2[12..].to_vec());
    }

    #[test]
    fn rgba_pixels_of_the_wrong_length_or_channel_count_are_refused() {
        let short = Pixels {
            data: &RGBA3X2[..23],
            ..rgba()
        };
        assert!(encode_png(short, PixelRect::new(0, 0, 1, 1)).is_err());
        let five = Pixels {
            channels: 5,
            data: &[0; 30],
            ..rgba()
        };
        assert!(encode_png(five, PixelRect::new(0, 0, 1, 1)).is_err());
        // An RGBA buffer described as RGB does not fit its own size.
        let lying = Pixels {
            channels: 3,
            ..rgba()
        };
        assert!(encode_png(lying, PixelRect::new(0, 0, 1, 1)).is_err());
    }

    #[test]
    fn an_rgba_picture_saves_to_its_file() {
        let tmp = tempfile::tempdir().unwrap();
        let saved = save_png(rgba(), PixelRect::new(0, 0, 3, 2), tmp.path(), &time()).unwrap();
        let (_, _, color, _, pixels) = decode(&fs::read(saved.path.unwrap()).unwrap());
        assert_eq!(color, png::ColorType::Rgba);
        assert_eq!(pixels, RGBA3X2.to_vec());
    }

    #[test]
    fn replacing_swaps_the_file_instead_of_writing_into_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        let other_name = dir.path().join("b.png");
        fs::write(&path, b"old").unwrap();
        fs::hard_link(&path, &other_name).unwrap();
        replace(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(
            fs::read(&other_name).unwrap(),
            b"old",
            "the old file was written into"
        );
    }

    #[test]
    fn the_new_file_keeps_the_permissions_of_the_old_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        replace(&path, b"new").unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[test]
    fn a_private_temp_file_is_never_created_wider_than_asked() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let tmp = write_temp(dir.path(), b"x", 0o600).unwrap();
        assert_eq!(
            fs::metadata(&tmp).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn a_failed_replace_leaves_no_temp_file_and_the_target_alone() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.png");
        fs::create_dir(&target).unwrap();
        assert!(replace(&target, b"new").is_err());
        assert_eq!(files(dir.path()), ["a.png"]);
    }

    #[test]
    fn create_new_never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        create_new(&path, b"first").unwrap();
        let err = create_new(&path, b"second").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"first");
        assert_eq!(files(dir.path()), ["a.png"]);
    }
}
