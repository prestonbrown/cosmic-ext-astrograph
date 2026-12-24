//! Opening a picture for editing and writing the result back.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::geometry::PixelRect;
use image::ImageEncoder;

use crate::save::{self, Pixels};

/// What a file was, which decides how it is saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    /// Any other picture the editor can read. It is saved as a PNG beside the original.
    Other,
}

/// An upright 8-bit picture: 3 (RGB) or 4 (RGBA, straight alpha) bytes a pixel, rows top to bottom.
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub data: Vec<u8>,
    pub format: Format,
    /// For a PNG source: the raw PNG chunks that say how to read its colors (profile, gamma), spliced back into
    /// every PNG written. For a JPEG: its ICC profile, written back as the JPEG's own profile. Empty otherwise.
    pub color_chunks: Vec<u8>,
}

impl Picture {
    pub fn pixels(&self) -> Pixels<'_> {
        Pixels {
            width: self.width,
            height: self.height,
            channels: self.channels,
            data: &self.data,
        }
    }
}

#[derive(Debug)]
pub enum OpenError {
    Missing,
    NotAPicture,
    Unreadable(String),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::Missing => {
                f.write_str("This file is gone. It was moved or deleted. Open another picture.")
            }
            OpenError::NotAPicture => f.write_str(
                "This file is not a picture the editor can open. It opens PNG, JPEG, WebP and GIF.",
            ),
            OpenError::Unreadable(why) => {
                write!(f, "This file cannot be read: {why}. Check its permissions.")
            }
        }
    }
}

/// Reads and decodes `path`.
pub fn open(path: &Path) -> Result<Picture, OpenError> {
    let bytes = std::fs::read(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => OpenError::Missing,
        _ => OpenError::Unreadable(plain(&e)),
    })?;
    let guessed = image::guess_format(&bytes).map_err(|_| OpenError::NotAPicture)?;
    let format = match guessed {
        // A PNG that cannot be written back faithfully (animated, 16-bit) is kept like WebP and GIF.
        image::ImageFormat::Png if png_is_plain(&bytes) => Format::Png,
        image::ImageFormat::Jpeg => Format::Jpeg,
        _ => Format::Other,
    };
    let (decoded, profile) = decode_upright(&bytes).ok_or(OpenError::NotAPicture)?;
    let (width, height) = (decoded.width(), decoded.height());
    let (channels, data) = if decoded.color().has_alpha() {
        (4, decoded.into_rgba8().into_raw())
    } else {
        (3, decoded.into_rgb8().into_raw())
    };
    let color_chunks = match guessed {
        image::ImageFormat::Png => png_color_chunks(&bytes),
        image::ImageFormat::Jpeg => profile.unwrap_or_default(),
        _ => Vec::new(),
    };
    Ok(Picture {
        width,
        height,
        channels,
        data,
        format,
        color_chunks,
    })
}

/// Decodes a picture and turns it the way its orientation tag says, so what is shown and saved is upright.
fn decode_upright(bytes: &[u8]) -> Option<(image::DynamicImage, Option<Vec<u8>>)> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let profile = decoder.icc_profile().ok().flatten();
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Some((img, profile))
}

fn plain(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "permission denied".into(),
        _ => e.to_string(),
    }
}

/// Whether a PNG is one still picture of 8 bits or less a channel, which the editor writes back without loss.
fn png_is_plain(png: &[u8]) -> bool {
    let bit_depth = png.get(PNG_HEADER_LEN + 16).copied();
    bit_depth != Some(16) && !png_chunks(png).any(|(kind, _)| kind == b"acTL")
}

/// The chunks of a PNG as (type, whole chunk bytes), stopping at the first one that is cut off.
fn png_chunks(png: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = PNG_HEADER_LEN;
    std::iter::from_fn(move || {
        if at + 12 > png.len() {
            return None;
        }
        let len = u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]) as usize;
        let end = at.checked_add(12 + len).filter(|e| *e <= png.len())?;
        let chunk = (&png[at + 4..at + 8], &png[at..end]);
        at = end;
        Some(chunk)
    })
}

const COLOR_CHUNKS: [&[u8; 4]; 5] = [b"iCCP", b"sRGB", b"gAMA", b"cHRM", b"cICP"];
const PNG_HEADER_LEN: usize = 8;
const IHDR_CHUNK_LEN: usize = 25;

/// The raw bytes (length, type, data, CRC) of the chunks that say how to read a PNG's colors. A gray picture's
/// profile describes gray, which the RGB result cannot carry, so it is left out.
fn png_color_chunks(png: &[u8]) -> Vec<u8> {
    let gray = matches!(png.get(PNG_HEADER_LEN + 17), Some(0 | 4));
    png_chunks(png)
        .filter(|(kind, _)| COLOR_CHUNKS.iter().any(|t| kind == &&t[..]))
        .filter(|(kind, _)| !(gray && kind == b"iCCP"))
        .flat_map(|(_, chunk)| chunk.iter().copied())
        .collect()
}

/// Encodes `pic` in its own format: PNG with no metadata but its color chunks, or JPEG at quality 95 with none.
pub fn encode(pic: &Picture) -> io::Result<Vec<u8>> {
    match pic.format {
        Format::Png | Format::Other => {
            let mut png =
                save::encode_png(pic.pixels(), PixelRect::new(0, 0, pic.width, pic.height))?;
            let at = PNG_HEADER_LEN + IHDR_CHUNK_LEN;
            if !pic.color_chunks.is_empty() && png.len() >= at {
                png.splice(at..at, pic.color_chunks.iter().copied());
            }
            Ok(png)
        }
        Format::Jpeg => {
            let rgb: Vec<u8> = if pic.channels == 3 {
                pic.data.clone()
            } else {
                pic.data
                    .chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect()
            };
            let mut out = Vec::new();
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95);
            if !pic.color_chunks.is_empty() {
                // A profile too large for a JPEG is dropped rather than failing the save.
                let _ = encoder.set_icc_profile(pic.color_chunks.clone());
            }
            encoder
                .encode(&rgb, pic.width, pic.height, image::ExtendedColorType::Rgb8)
                .map_err(io::Error::other)?;
            Ok(out)
        }
    }
}

/// A number for `bytes`, equal for equal bytes within one run of the program. It tells whether the clipboard holds
/// a file's contents without keeping them.
pub fn digest(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.len().hash(&mut h);
    bytes.hash(&mut h);
    h.finish()
}

/// The format a file name asks for: `.png`, `.jpg` or `.jpeg` in any case.
pub fn format_for_name(path: &Path) -> Option<Format> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some(Format::Png),
        "jpg" | "jpeg" => Some(Format::Jpeg),
        _ => None,
    }
}

/// Where a picture of another format goes: a PNG beside `path` under the first name nobody uses (`a.png`,
/// `a (2).png`, ... up to 1000 names, then `None`). The caller still writes it without replacing, so a name taken meanwhile is skipped.
pub fn unused_png_name(path: &Path, taken: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "picture".into());
    (1u32..=1000)
        .map(|n| match n {
            1 => path.with_file_name(format!("{stem}.png")),
            n => path.with_file_name(format!("{stem} ({n}).png")),
        })
        .find(|p| !taken(p))
}

/// Where "Save as" writes when the chooser answered `picked`, and whether a file there may be replaced. The chooser
/// has asked about replacing the very name it answered with. A name that says no format gets `.png` added, and then
/// nothing that exists is replaced, since the chooser was not asked about that name.
pub fn picked_target(picked: &Path, taken: impl Fn(&Path) -> bool) -> Option<(PathBuf, bool)> {
    if format_for_name(picked).is_some() {
        return Some((picked.to_path_buf(), true));
    }
    let mut name = picked.file_name()?.to_os_string();
    // `unused_png_name` drops one extension; this one is there to be dropped.
    name.push(".new");
    unused_png_name(&picked.with_file_name(name), taken).map(|p| (p, false))
}

/// Whether two paths name the same file, following links. Paths that do not exist are equal only if identical.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// What a file looked like when the editor last read or wrote it. A different stamp means someone else changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
}

impl FileStamp {
    /// The stamp of the file `path` leads to, or `None` when there is none.
    pub fn of(path: &Path) -> Option<FileStamp> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(path).ok()?;
        Some(FileStamp {
            device: m.dev(),
            inode: m.ino(),
            size: m.size(),
            modified: (m.mtime(), m.mtime_nsec()),
        })
    }
}

/// True when more than one name leads to the file at `path`, so replacing it leaves the old bytes under another
/// name.
pub fn has_other_names(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).is_ok_and(|m| m.nlink() > 1)
}

#[derive(Debug, PartialEq, Eq)]
pub enum SaveError {
    /// The file was moved or deleted since it was opened.
    Vanished,
    ReadOnly,
    /// Another program changed the file since the editor read or wrote it.
    Changed,
    /// The name is taken by a file other than the one being edited.
    Exists,
    /// The name does not end in .png, .jpg or .jpeg.
    BadName,
    /// The folder of the new name does not exist.
    NoFolder,
    /// The disk has no room left.
    Full,
    Other(String),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::Vanished => f.write_str("The file is gone. Use Save as to keep your marks."),
            SaveError::ReadOnly => {
                f.write_str("This file or its folder is read-only. Use Save as to pick another.")
            }
            SaveError::Changed => f.write_str(
                "Another program changed this file. Saving would undo that. Use Save as to keep your marks.",
            ),
            SaveError::Exists => f.write_str("A file with this name already exists."),
            SaveError::BadName => f.write_str("The name must end in .png, .jpg or .jpeg."),
            SaveError::NoFolder => f.write_str("That folder does not exist. Pick another name."),
            SaveError::Full => f.write_str(
                "There is no space left on the disk. Free some space and save again, or use Save as to save somewhere else. Your marks are still here.",
            ),
            SaveError::Other(why) => write!(
                f,
                "Saving failed: {why}. Your marks are still here; try Save as."
            ),
        }
    }
}

/// Replaces `path` with `bytes`. With `must_exist` a file that has gone away is an error instead of being made
/// again.
pub fn save_over(path: &Path, bytes: &[u8], must_exist: bool) -> Result<(), SaveError> {
    if must_exist && !path.exists() {
        return Err(SaveError::Vanished);
    }
    save::replace(path, bytes).map_err(|e| map_write_error(&e, must_exist))
}

/// Writes `bytes` to `path`, which must not exist yet.
pub fn save_new(path: &Path, bytes: &[u8]) -> Result<(), SaveError> {
    save::create_new(path, bytes).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => SaveError::Exists,
        _ => map_write_error(&e, false),
    })
}

fn map_write_error(e: &io::Error, must_exist: bool) -> SaveError {
    match e.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => SaveError::ReadOnly,
        io::ErrorKind::NotFound if must_exist => SaveError::Vanished,
        io::ErrorKind::NotFound => SaveError::NoFolder,
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => SaveError::Full,
        _ => SaveError::Other(plain(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_picture_name_is_kept_and_another_gets_png_without_replacing() {
        let none = |_: &Path| false;
        assert_eq!(
            picked_target(Path::new("/p/a.JPG"), none),
            Some((PathBuf::from("/p/a.JPG"), true))
        );
        assert_eq!(
            picked_target(Path::new("/p/notes"), none),
            Some((PathBuf::from("/p/notes.png"), false))
        );
        assert_eq!(
            picked_target(Path::new("/p/report.v2"), |p| p
                == Path::new("/p/report.v2.png")),
            Some((PathBuf::from("/p/report.v2 (2).png"), false))
        );
    }
    use std::fs;

    fn rgb(w: u32, h: u32, format: Format) -> Picture {
        let data = (0..w * h * 3).map(|i| (i * 7 % 251) as u8).collect();
        Picture {
            width: w,
            height: h,
            channels: 3,
            data,
            format,
            color_chunks: Vec::new(),
        }
    }

    #[test]
    fn a_png_round_trips_pixel_for_pixel() {
        let dir = tempfile::tempdir().unwrap();
        let pic = rgb(5, 4, Format::Png);
        let path = dir.path().join("a.png");
        fs::write(&path, encode(&pic).unwrap()).unwrap();
        let back = open(&path).unwrap();
        assert_eq!(
            (back.width, back.height, back.channels, back.format),
            (5, 4, 3, Format::Png)
        );
        assert_eq!(back.data, pic.data);
    }

    #[test]
    fn an_alpha_png_keeps_its_alpha_and_straight_colors() {
        let dir = tempfile::tempdir().unwrap();
        let data = vec![10, 20, 30, 0, 200, 100, 50, 128];
        let pic = Picture {
            width: 2,
            height: 1,
            channels: 4,
            data: data.clone(),
            format: Format::Png,
            color_chunks: vec![],
        };
        let path = dir.path().join("a.png");
        fs::write(&path, encode(&pic).unwrap()).unwrap();
        let back = open(&path).unwrap();
        assert_eq!((back.channels, back.data), (4, data));
    }

    #[test]
    fn color_chunks_survive_and_other_metadata_does_not() {
        let plain = encode(&rgb(3, 3, Format::Png)).unwrap();
        // Hand-built gAMA chunk (gamma 1/2.2 = 45455) and a tEXt chunk, as a file from some other program has.
        let gama = [
            0, 0, 0, 4, b'g', b'A', b'M', b'A', 0, 0, 0xb1, 0x8f, 0x0b, 0xfc, 0x61, 0x05,
        ];
        let text = [
            0, 0, 0, 5, b't', b'E', b'X', b't', b'a', 0, b'b', b'c', b'd', 0, 0, 0, 0,
        ];
        let mut original = plain[..33].to_vec();
        original.extend_from_slice(&gama);
        original.extend_from_slice(&text);
        original.extend_from_slice(&plain[33..]);
        assert_eq!(png_color_chunks(&original), gama.to_vec());

        let mut pic = rgb(3, 3, Format::Png);
        pic.color_chunks = png_color_chunks(&original);
        let saved = encode(&pic).unwrap();
        let types: Vec<String> = chunk_types(&saved);
        assert_eq!(types, ["IHDR", "gAMA", "IDAT", "IEND"]);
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

    #[test]
    fn a_jpeg_is_saved_as_a_jpeg_and_opens_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut pic = rgb(16, 16, Format::Jpeg);
        pic.data = vec![120; 16 * 16 * 3];
        let path = dir.path().join("a.jpg");
        fs::write(&path, encode(&pic).unwrap()).unwrap();
        let back = open(&path).unwrap();
        assert_eq!(
            (back.format, back.width, back.height),
            (Format::Jpeg, 16, 16)
        );
        assert!(back.data.iter().all(|v| (118..=122).contains(v)));
    }

    #[test]
    fn a_jpeg_is_saved_at_high_quality() {
        // Black and white squares of 4 pixels: sharp edges are what a low quality smears.
        let mut pic = rgb(64, 64, Format::Jpeg);
        for (i, px) in pic.data.chunks_mut(3).enumerate() {
            let (x, y) = (i % 64, i / 64);
            px.fill(if (x / 4 + y / 4) % 2 == 0 { 255 } else { 0 });
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        fs::write(&path, encode(&pic).unwrap()).unwrap();
        let back = open(&path).unwrap();
        let total: u32 = pic
            .data
            .iter()
            .zip(&back.data)
            .map(|(a, b)| u32::from(a.abs_diff(*b)))
            .sum();
        let mean = total as f32 / pic.data.len() as f32;
        assert!(mean < 3.0, "mean error {mean} is too coarse for quality 95");
    }

    /// A JPEG whose Exif orientation tag is `value`, 4 px wide and 2 px tall: the left half red, the right blue.
    fn oriented_jpeg(value: u8) -> Vec<u8> {
        let mut pic = rgb(4, 2, Format::Jpeg);
        for (i, px) in pic.data.chunks_mut(3).enumerate() {
            px.copy_from_slice(if i % 4 < 2 {
                &[250, 0, 0]
            } else {
                &[0, 0, 250]
            });
        }
        let plain = encode(&pic).unwrap();
        let mut exif = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        exif.extend([value, 0, 0, 0, 0, 0]);
        let mut out = plain[..2].to_vec();
        out.extend([0xFF, 0xE1]);
        out.extend(((exif.len() + 2) as u16).to_be_bytes());
        out.extend(exif);
        out.extend(&plain[2..]);
        out
    }

    #[test]
    fn a_jpeg_with_an_orientation_tag_opens_upright_and_saves_upright() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        // Tag 6: the stored picture must be turned 90 degrees clockwise to be upright, so 4x2 becomes 2x4 with
        // the red half on top.
        fs::write(&path, oriented_jpeg(6)).unwrap();
        let pic = open(&path).unwrap();
        assert_eq!((pic.width, pic.height), (2, 4));
        let top = &pic.data[..3];
        let bottom = &pic.data[pic.data.len() - 3..];
        assert!(top[0] > 200 && top[2] < 50, "top is red: {top:?}");
        assert!(
            bottom[2] > 200 && bottom[0] < 50,
            "bottom is blue: {bottom:?}"
        );
        fs::write(&path, encode(&pic).unwrap()).unwrap();
        let again = open(&path).unwrap();
        assert_eq!((again.width, again.height), (2, 4));
        // Tag 1 and no tag leave the picture as stored.
        fs::write(&path, oriented_jpeg(1)).unwrap();
        assert_eq!(
            (open(&path).unwrap().width, open(&path).unwrap().height),
            (4, 2)
        );
    }

    #[test]
    fn missing_and_non_picture_files_get_plain_messages() {
        let dir = tempfile::tempdir().unwrap();
        let e = open(&dir.path().join("none.png")).unwrap_err();
        assert!(matches!(e, OpenError::Missing));
        assert_eq!(
            e.to_string(),
            "This file is gone. It was moved or deleted. Open another picture."
        );
        let txt = dir.path().join("a.png");
        fs::write(&txt, "hello").unwrap();
        assert!(matches!(open(&txt).unwrap_err(), OpenError::NotAPicture));
        let cut = dir.path().join("cut.png");
        let good = encode(&rgb(8, 8, Format::Png)).unwrap();
        fs::write(&cut, &good[..good.len() / 2]).unwrap();
        assert!(matches!(open(&cut).unwrap_err(), OpenError::NotAPicture));
    }

    #[test]
    fn saving_replaces_the_file_and_leaves_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        fs::write(&path, b"old").unwrap();
        save_over(&path, b"new", true).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["a.png"]);
    }

    #[test]
    fn saving_a_vanished_file_is_refused_not_recreated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        assert_eq!(save_over(&path, b"new", true), Err(SaveError::Vanished));
        assert!(!path.exists());
    }

    #[test]
    fn a_read_only_folder_keeps_the_original_and_says_so() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let result = save_over(&path, b"new", true);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        if unsafe { libc::geteuid() } == 0 {
            return; // root ignores folder permissions; the check below needs a normal user
        }
        assert_eq!(result, Err(SaveError::ReadOnly));
        assert_eq!(fs::read(&path).unwrap(), b"old");
    }

    #[test]
    fn other_formats_go_to_the_first_free_png_name() {
        let taken = |p: &Path| p == Path::new("/x/a.png") || p == Path::new("/x/a (2).png");
        assert_eq!(
            unused_png_name(Path::new("/x/a.webp"), taken).unwrap(),
            Path::new("/x/a (3).png")
        );
        assert_eq!(
            unused_png_name(Path::new("/x/b.gif"), taken).unwrap(),
            Path::new("/x/b.png")
        );
        assert_eq!(unused_png_name(Path::new("/x/c.gif"), |_| true), None);
    }

    #[test]
    fn equal_bytes_have_equal_digests_and_different_bytes_do_not() {
        assert_eq!(digest(b"abc"), digest(b"abc"));
        assert_ne!(digest(b"abc"), digest(b"abd"));
        assert_ne!(digest(b""), digest(b"\0"));
    }

    #[test]
    fn the_name_decides_the_format() {
        assert_eq!(format_for_name(Path::new("a.PNG")), Some(Format::Png));
        assert_eq!(format_for_name(Path::new("a.jpeg")), Some(Format::Jpeg));
        assert_eq!(format_for_name(Path::new("a.jpg")), Some(Format::Jpeg));
        assert_eq!(format_for_name(Path::new("a.webp")), None);
        assert_eq!(format_for_name(Path::new("a")), None);
    }

    #[test]
    fn a_full_disk_says_to_free_space() {
        let full = map_write_error(&io::Error::from_raw_os_error(libc::ENOSPC), false);
        assert_eq!(full, SaveError::Full);
        assert!(full.to_string().contains("Free some space"));
    }
}
