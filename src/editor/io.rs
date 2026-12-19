//! Opening a picture for editing and writing the result back.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::geometry::PixelRect;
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
    /// The PNG chunks that say how to read its colors (profile, gamma), copied back into every saved PNG.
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
            OpenError::Missing => f.write_str("This file is gone. It was moved or deleted."),
            OpenError::NotAPicture => {
                f.write_str("This file is not a picture the editor can open.")
            }
            OpenError::Unreadable(why) => write!(f, "This file cannot be read: {why}."),
        }
    }
}

/// Reads and decodes `path`.
pub fn open(path: &Path) -> Result<Picture, OpenError> {
    let bytes = std::fs::read(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => OpenError::Missing,
        _ => OpenError::Unreadable(plain(&e)),
    })?;
    let format = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => Format::Png,
        Ok(image::ImageFormat::Jpeg) => Format::Jpeg,
        Ok(_) => Format::Other,
        Err(_) => return Err(OpenError::NotAPicture),
    };
    let decoded = decode_upright(&bytes).ok_or(OpenError::NotAPicture)?;
    let (width, height) = (decoded.width(), decoded.height());
    let (channels, data) = if decoded.color().has_alpha() {
        (4, decoded.into_rgba8().into_raw())
    } else {
        (3, decoded.into_rgb8().into_raw())
    };
    let color_chunks = if format == Format::Png {
        png_color_chunks(&bytes)
    } else {
        Vec::new()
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
fn decode_upright(bytes: &[u8]) -> Option<image::DynamicImage> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Some(img)
}

fn plain(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "permission denied".into(),
        _ => e.to_string(),
    }
}

const COLOR_CHUNKS: [&[u8; 4]; 5] = [b"iCCP", b"sRGB", b"gAMA", b"cHRM", b"cICP"];
const PNG_HEADER_LEN: usize = 8;
const IHDR_CHUNK_LEN: usize = 25;

/// The raw bytes (length, type, data, CRC) of the chunks that say how to read a PNG's colors.
fn png_color_chunks(png: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = PNG_HEADER_LEN;
    while at + 12 <= png.len() {
        let len = u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]) as usize;
        let end = at + 12 + len;
        if end > png.len() {
            break;
        }
        if COLOR_CHUNKS.iter().any(|t| png[at + 4..at + 8] == t[..]) {
            out.extend_from_slice(&png[at..end]);
        }
        at = end;
    }
    out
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
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
                .encode(&rgb, pic.width, pic.height, image::ExtendedColorType::Rgb8)
                .map_err(io::Error::other)?;
            Ok(out)
        }
    }
}

/// Where a picture opened from `path` is saved: the same file, or a PNG beside it for formats that are not
/// written back.
pub fn target_for(path: &Path, format: Format) -> PathBuf {
    match format {
        Format::Other => path.with_extension("png"),
        _ => path.to_path_buf(),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SaveError {
    /// The file was moved or deleted since it was opened.
    Vanished,
    ReadOnly,
    Other(String),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::Vanished => f.write_str("The file is gone. Use Save as to keep your marks."),
            SaveError::ReadOnly => {
                f.write_str("This folder is read-only. Use Save as to pick another.")
            }
            SaveError::Other(why) => write!(f, "Saving failed: {why}. Your marks are still here."),
        }
    }
}

/// Replaces `path` with `bytes`. With `must_exist` a file that has gone away is an error instead of being made
/// again.
pub fn save_over(path: &Path, bytes: &[u8], must_exist: bool) -> Result<(), SaveError> {
    if must_exist && !path.exists() {
        return Err(SaveError::Vanished);
    }
    save::replace(path, bytes).map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => SaveError::ReadOnly,
        io::ErrorKind::NotFound => SaveError::Vanished,
        _ => SaveError::Other(plain(&e)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(e.to_string(), "This file is gone. It was moved or deleted.");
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
    fn other_formats_are_saved_as_a_png_beside_the_original() {
        assert_eq!(
            target_for(Path::new("/x/a.webp"), Format::Other),
            Path::new("/x/a.png")
        );
        assert_eq!(
            target_for(Path::new("/x/a.jpg"), Format::Jpeg),
            Path::new("/x/a.jpg")
        );
    }
}
