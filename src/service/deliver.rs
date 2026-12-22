//! From a captured picture to a file and clipboard bytes, and the sentences that describe what went wrong.

use std::io;
use std::path::PathBuf;

use chrono::NaiveDateTime;

use crate::capture;
use crate::geometry::PixelRect;
use crate::naming::Dirs;
use crate::save::{self, Pixels};
use crate::settings::Settings;

/// Where a picture goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The folder to save into, `None` for clipboard only.
    pub folder: Option<PathBuf>,
    pub copy: bool,
}

/// Copy-only and "clipboard only" always copy, because the clipboard is then the only place the picture goes.
pub fn plan(settings: &Settings, dirs: &Dirs, copy_only: bool) -> Plan {
    let folder = if copy_only {
        None
    } else {
        dirs.folder_for(&settings.save_to)
    };
    let copy = folder.is_none() || settings.copy_to_clipboard;
    Plan { folder, copy }
}

/// The result of encoding and saving.
#[derive(Debug)]
pub struct Delivered {
    pub file: Option<PathBuf>,
    pub png: Vec<u8>,
    /// Whether to put `png` on the clipboard. True whenever saving failed.
    pub copy: bool,
    pub save_error: Option<io::Error>,
}

/// Encodes the part of `pixels` inside `rect` and saves it as the plan says. When saving fails the picture is
/// still returned, marked for the clipboard. Only a failure to encode loses it.
pub fn deliver(
    pixels: Pixels,
    rect: PixelRect,
    plan: &Plan,
    time: &NaiveDateTime,
) -> io::Result<Delivered> {
    let Some(folder) = &plan.folder else {
        return Ok(Delivered {
            file: None,
            png: save::encode_png(pixels, rect)?,
            copy: true,
            save_error: None,
        });
    };
    let png = save::encode_png(pixels, rect)?;
    Ok(match save::save_encoded(&png, folder, time) {
        Ok(path) => Delivered {
            file: Some(path),
            png,
            copy: plan.copy,
            save_error: None,
        },
        Err(e) => Delivered {
            file: None,
            png,
            copy: true,
            save_error: Some(e),
        },
    })
}

/// A sentence saying why a write failed, without folders or file names.
pub fn describe_io(e: &io::Error) -> &'static str {
    match e.raw_os_error() {
        Some(libc::ENOSPC) | Some(libc::EDQUOT) => "there is no space left on the disk",
        Some(libc::EACCES) | Some(libc::EPERM) => "Astrograph has no permission to write there",
        Some(libc::EROFS) => "the folder is read-only",
        Some(libc::ENOENT) => "the folder does not exist",
        Some(libc::ENOTDIR) => "the folder is a file",
        Some(libc::EMFILE) | Some(libc::ENFILE) => "too many files are open",
        _ => match e.kind() {
            io::ErrorKind::PermissionDenied => "Astrograph has no permission to write there",
            io::ErrorKind::NotFound => "the folder does not exist",
            io::ErrorKind::StorageFull => "there is no space left on the disk",
            io::ErrorKind::ReadOnlyFilesystem => "the folder is read-only",
            _ => "the disk reported an error",
        },
    }
}

/// What to do about a write that failed.
pub fn io_advice(e: &io::Error) -> &'static str {
    if e.kind() == io::ErrorKind::StorageFull || e.raw_os_error() == Some(libc::EDQUOT) {
        "Free some space, or pick another folder under Options."
    } else {
        "Pick another folder under Options."
    }
}

/// A sentence for a capture failure.
pub fn describe_capture(e: &capture::Error) -> String {
    use capture::Error::*;
    match e {
        Connect(_) | Connection(_) => {
            "Astrograph could not reach the compositor. Try again, or log out and back in.".into()
        }
        MissingProtocol(p) => format!(
            "The compositor does not offer {p}, which screenshots need. Update COSMIC, then try again."
        ),
        Refused => {
            "The compositor refused to share the screen. Run Astrograph outside a sandbox.".into()
        }
        Stopped | Failed(_) => "The compositor stopped the capture. Try again.".into(),
        TimedOut => "The compositor did not answer in time. Try again.".into(),
        ScreenNotReady => "The screen was not ready. Try again.".into(),
        NoSuchWindow => "That window is gone. Pick another one.".into(),
        NoFormat | BadSize(_) | Memory(_) | BadTransform(_) | BadPicture(_) => {
            "The compositor sent a picture Astrograph cannot read. Try again after updating COSMIC."
                .into()
        }
    }
}

/// A short, stable word for the log.
pub fn capture_code(e: &capture::Error) -> &'static str {
    use capture::Error::*;
    match e {
        Connect(_) => "connect",
        Connection(_) => "connection",
        MissingProtocol(_) => "missing-protocol",
        ScreenNotReady => "screen-not-ready",
        NoSuchWindow => "no-such-window",
        Refused => "refused",
        Stopped => "stopped",
        Failed(_) => "failed",
        TimedOut => "timed-out",
        NoFormat => "no-format",
        BadSize(_) => "bad-size",
        Memory(_) => "memory",
        BadTransform(_) => "bad-transform",
        BadPicture(_) => "bad-picture",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SaveTo;
    use chrono::NaiveDate;
    use std::fs;

    fn dirs() -> Dirs {
        Dirs {
            home: "/home/u".into(),
            config_home: "/nonexistent/config".into(),
        }
    }

    fn time() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 18)
            .unwrap()
            .and_hms_opt(20, 42, 10)
            .unwrap()
    }

    fn settings(save_to: SaveTo, copy: bool) -> Settings {
        Settings {
            save_to,
            copy_to_clipboard: copy,
            ..Settings::default()
        }
    }

    #[test]
    fn the_default_saves_to_screenshots_and_copies() {
        assert_eq!(
            plan(&Settings::default(), &dirs(), false),
            Plan {
                folder: Some("/home/u/Pictures/Screenshots".into()),
                copy: true
            }
        );
    }

    #[test]
    fn turning_copy_off_saves_without_copying() {
        let p = plan(&settings(SaveTo::Desktop, false), &dirs(), false);
        assert_eq!(p.folder, Some("/home/u/Desktop".into()));
        assert!(!p.copy);
    }

    #[test]
    fn copy_only_saves_nothing_and_copies_even_when_copying_is_off() {
        let p = plan(&settings(SaveTo::Desktop, false), &dirs(), true);
        assert_eq!(
            p,
            Plan {
                folder: None,
                copy: true
            }
        );
    }

    #[test]
    fn clipboard_only_copies_even_when_copying_is_off() {
        let p = plan(&settings(SaveTo::Clipboard, false), &dirs(), false);
        assert_eq!(
            p,
            Plan {
                folder: None,
                copy: true
            }
        );
    }

    #[test]
    fn a_chosen_folder_is_used_as_given() {
        let p = plan(
            &settings(SaveTo::Folder("/srv/shots".into()), true),
            &dirs(),
            false,
        );
        assert_eq!(p.folder, Some("/srv/shots".into()));
    }

    // A 2 x 2 RGBA picture: opaque red, half-transparent green, clear, opaque blue.
    const RGBA: [u8; 16] = [255, 0, 0, 255, 0, 255, 0, 128, 9, 9, 9, 0, 0, 0, 255, 255];

    fn rgba() -> Pixels<'static> {
        Pixels {
            width: 2,
            height: 2,
            channels: 4,
            data: &RGBA,
        }
    }

    fn decode(png_bytes: &[u8]) -> (png::ColorType, Vec<u8>) {
        let mut reader = png::Decoder::new(io::Cursor::new(png_bytes))
            .read_info()
            .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        buf.truncate(info.buffer_size());
        (info.color_type, buf)
    }

    #[test]
    fn an_rgba_picture_keeps_its_alpha_in_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Plan {
            folder: Some(tmp.path().join("shots")),
            copy: true,
        };
        let d = deliver(rgba(), PixelRect::new(0, 0, 2, 2), &p, &time()).unwrap();
        let file = d.file.unwrap();
        assert_eq!(
            file,
            tmp.path()
                .join("shots/Screenshot 2026-12-18 at 20.42.10.png")
        );
        let (color, pixels) = decode(&fs::read(&file).unwrap());
        assert_eq!(color, png::ColorType::Rgba);
        assert_eq!(pixels, RGBA.to_vec());
        assert_eq!(fs::read(&file).unwrap(), d.png);
    }

    #[test]
    fn a_crop_of_an_rgba_picture_has_the_right_pixels() {
        let d = deliver(
            rgba(),
            PixelRect::new(1, 0, 1, 2),
            &Plan {
                folder: None,
                copy: true,
            },
            &time(),
        )
        .unwrap();
        let (color, pixels) = decode(&d.png);
        assert_eq!(color, png::ColorType::Rgba);
        assert_eq!(pixels, vec![0, 255, 0, 128, 0, 0, 255, 255]);
    }

    #[test]
    fn a_failed_save_still_returns_the_picture_for_the_clipboard() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("not-a-folder");
        fs::write(&file, b"x").unwrap();
        let p = Plan {
            folder: Some(file.join("sub")),
            copy: false,
        };
        let d = deliver(rgba(), PixelRect::new(0, 0, 2, 2), &p, &time()).unwrap();
        assert!(d.save_error.is_some());
        assert!(d.copy, "copy is forced when saving fails");
        assert_eq!(d.file, None);
        assert_eq!(decode(&d.png).1, RGBA.to_vec());
    }

    #[test]
    fn a_read_only_folder_fails_the_save_but_not_the_picture() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ro");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        let p = Plan {
            folder: Some(dir.clone()),
            copy: false,
        };
        let d = deliver(rgba(), PixelRect::new(0, 0, 1, 1), &p, &time()).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        // Root can write anywhere, so the error is only expected for ordinary users.
        if d.save_error.is_some() {
            assert!(d.copy);
            assert!(d.file.is_none());
        }
    }

    #[test]
    fn a_region_outside_the_picture_is_an_error_not_a_file() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Plan {
            folder: Some(tmp.path().to_owned()),
            copy: true,
        };
        assert!(deliver(rgba(), PixelRect::new(1, 1, 2, 2), &p, &time()).is_err());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[test]
    fn write_errors_get_plain_sentences() {
        let os = |c| io::Error::from_raw_os_error(c);
        assert_eq!(
            describe_io(&os(libc::ENOSPC)),
            "there is no space left on the disk"
        );
        assert_eq!(
            describe_io(&os(libc::EACCES)),
            "Astrograph has no permission to write there"
        );
        assert_eq!(describe_io(&os(libc::EROFS)), "the folder is read-only");
        assert_eq!(describe_io(&os(libc::ENOENT)), "the folder does not exist");
        assert_eq!(describe_io(&os(libc::EIO)), "the disk reported an error");
        assert_eq!(
            describe_io(&io::Error::from(io::ErrorKind::PermissionDenied)),
            "Astrograph has no permission to write there"
        );
    }

    #[test]
    fn a_failed_write_says_what_to_do() {
        let os = |c| io::Error::from_raw_os_error(c);
        assert_eq!(
            io_advice(&os(libc::ENOSPC)),
            "Free some space, or pick another folder under Options."
        );
        for code in [
            libc::EACCES,
            libc::EROFS,
            libc::ENOENT,
            libc::ENOTDIR,
            libc::EIO,
        ] {
            assert_eq!(io_advice(&os(code)), "Pick another folder under Options.");
        }
    }

    #[test]
    fn capture_errors_name_the_missing_feature_without_internals() {
        assert_eq!(
            describe_capture(&capture::Error::MissingProtocol("ext-image-copy-capture")),
            "The compositor does not offer ext-image-copy-capture, which screenshots need. Update COSMIC, then try again."
        );
        assert_eq!(
            describe_capture(&capture::Error::Refused),
            "The compositor refused to share the screen. Run Astrograph outside a sandbox."
        );
        assert!(
            !describe_capture(&capture::Error::Failed("secret reason".into())).contains("secret")
        );
    }
}
