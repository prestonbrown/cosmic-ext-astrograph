//! What the thumbnail's buttons do to the file: open it in the editor, give it to another app, move it to the
//! trash.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use chrono::NaiveDateTime;

/// The path with every byte but letters, digits, `-._~` and `/` written as `%XX`.
pub fn percent_encode(path: &Path) -> String {
    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `file:///path`, as a `text/uri-list` line wants it.
pub fn file_uri(path: &Path) -> String {
    format!("file://{}", percent_encode(path))
}

/// The whole `text/uri-list` body for one file: the address and a CRLF.
pub fn uri_list(path: &Path) -> String {
    format!("{}\r\n", file_uri(path))
}

/// The command that opens `file` in the editor: this program's own `edit FILE`.
pub fn editor_argv(program: &Path, file: &Path) -> Vec<OsString> {
    vec![
        program.as_os_str().to_owned(),
        OsString::from("edit"),
        file.as_os_str().to_owned(),
    ]
}

/// The program that runs `edit`: `ASTROGRAPH_EDITOR_PROGRAM` when set (tests use it), else this program.
fn editor_program(over: Option<OsString>, own: io::Result<PathBuf>) -> io::Result<PathBuf> {
    match over.filter(|v| !v.is_empty()) {
        Some(v) => Ok(PathBuf::from(v)),
        None => own,
    }
}

/// Whether the file at `path` is no longer the one `was` describes: replaced, rewritten or removed.
pub fn replaced(path: &Path, was: Option<crate::editor::io::FileStamp>) -> bool {
    crate::editor::io::FileStamp::of(path) != was
}

/// Starts the editor for `file` and leaves it running on its own.
pub fn open_in_editor(file: &Path) -> io::Result<()> {
    let program = editor_program(
        std::env::var_os("ASTROGRAPH_EDITOR_PROGRAM"),
        std::env::current_exe(),
    )?;
    start(&editor_argv(&program, file))
}

/// Runs `argv` detached from this process's input and output.
pub fn start(argv: &[OsString]) -> io::Result<()> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty command"))?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Reaped on a thread so a finished editor leaves no zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Reads the text in the picture `file` and puts it on `clipboard`. `path` is where the OCR program is searched
/// for. Nothing is put on the clipboard when no text is found.
pub fn copy_text(
    file: &Path,
    path: Option<&std::ffi::OsStr>,
    cancel: &std::sync::atomic::AtomicBool,
    clipboard: &dyn crate::clipboard::ClipboardSink,
) -> Result<(), crate::ocr::Error> {
    let pic =
        crate::editor::io::open(file).map_err(|e| crate::ocr::Error::Failed(format!("{e:?}")))?;
    let text = crate::ocr::recognize_on(path, &pic, cancel)?;
    clipboard
        .set_text(std::sync::Arc::new(text.into_bytes()))
        .map_err(crate::ocr::Error::Failed)
}

/// Moves `file` into the user's trash folder under `data_home` (`~/.local/share`) as the freedesktop trash
/// specification says, with the `.trashinfo` that lets a file manager put it back. Returns where it went. When the
/// trash is on another file system the file is copied there, the copy is synced, and only then is the original
/// removed. The trash folders are private to the user.
pub fn move_to_trash(file: &Path, data_home: &Path, when: &NaiveDateTime) -> io::Result<PathBuf> {
    move_to_trash_with(file, data_home, when, &|from, to| fs::rename(from, to))
}

/// [`move_to_trash`] with the rename that moves the file within one file system given, so a move across file
/// systems can be tried without a second one.
fn move_to_trash_with(
    file: &Path,
    data_home: &Path,
    when: &NaiveDateTime,
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let files = data_home.join("Trash/files");
    let infos = data_home.join("Trash/info");
    let private = || {
        let mut b = fs::DirBuilder::new();
        b.recursive(true).mode(0o700);
        b
    };
    private().create(&files)?;
    private().create(&infos)?;
    let absolute = fs::canonicalize(file)?;
    let name = file
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?
        .to_string_lossy()
        .into_owned();
    let (stem, ext) = match name.rfind('.').filter(|&i| i > 0) {
        Some(i) => (name[..i].to_owned(), name[i..].to_owned()),
        None => (name.clone(), String::new()),
    };
    // The info file is the claim on a name: creating it fails if another file already holds it.
    let mut n = 1;
    let (target, mut info) = loop {
        let candidate = if n == 1 {
            name.clone()
        } else {
            format!("{stem} ({n}){ext}")
        };
        let info_path = infos.join(format!("{candidate}.trashinfo"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&info_path)
        {
            Ok(f) if !files.join(&candidate).exists() => break (files.join(&candidate), f),
            Ok(_) => {
                let _ = fs::remove_file(&info_path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        n += 1;
    };
    let text = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode(&absolute),
        when.format("%Y-%m-%dT%H:%M:%S")
    );
    let moved = info
        .write_all(text.as_bytes())
        .and_then(|()| match rename(file, &target) {
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => copy_then_remove(file, &target),
            other => other,
        });
    if let Err(e) = moved {
        let _ = fs::remove_file(infos.join(format!(
            "{}.trashinfo",
            target.file_name().unwrap().to_string_lossy()
        )));
        return Err(e);
    }
    Ok(target)
}

/// Takes a picture back out of the trash: `trashed`, which [`move_to_trash`] returned, becomes `file` again and its
/// `.trashinfo` goes. A file that has appeared at `file` meanwhile is left alone and nothing moves.
pub fn restore_from_trash(trashed: &Path, file: &Path) -> io::Result<()> {
    restore_with(trashed, file, &|from, to| fs::hard_link(from, to))
}

/// [`restore_from_trash`] with the link within one file system given.
fn restore_with(
    trashed: &Path,
    file: &Path,
    link: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let taken = || io::Error::from(io::ErrorKind::AlreadyExists);
    if file.symlink_metadata().is_ok() {
        return Err(taken());
    }
    // A link never replaces a file. Where there are none (another volume, FAT), the picture is copied.
    match link(trashed, file) {
        Ok(()) => fs::remove_file(trashed)?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
        Err(_) => copy_then_remove(trashed, file)?,
    }
    if let (Some(trash), Some(name)) =
        (trashed.parent().and_then(Path::parent), trashed.file_name())
    {
        let mut info = name.to_owned();
        info.push(".trashinfo");
        // The picture is back; a leftover info file without its file is ignored by file managers.
        let _ = fs::remove_file(trash.join("info").join(info));
    }
    Ok(())
}

/// Copies `file` to `target` through a partial file that is synced and renamed into place, then removes `file`.
/// `file` is never removed unless the whole copy is on disk; a failed copy leaves nothing at `target`.
fn copy_then_remove(file: &Path, target: &Path) -> io::Result<()> {
    let mut partial = target.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let copied = fs::File::open(file).and_then(|mut from| {
        let mut to = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&partial)?;
        io::copy(&mut from, &mut to)?;
        to.sync_all()
    });
    if let Err(e) = copied.and_then(|()| fs::rename(&partial, target)) {
        let _ = fs::remove_file(&partial);
        return Err(e);
    }
    fs::remove_file(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn when() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 19)
            .unwrap()
            .and_hms_opt(14, 5, 9)
            .unwrap()
    }

    #[derive(Default)]
    struct Sink(std::sync::Mutex<Vec<String>>);

    impl crate::clipboard::ClipboardSink for Sink {
        fn set_png(&self, _: std::sync::Arc<Vec<u8>>) -> Result<(), String> {
            Err("a picture was set".into())
        }
        fn set_text(&self, text: std::sync::Arc<Vec<u8>>) -> Result<(), String> {
            self.0
                .lock()
                .unwrap()
                .push(String::from_utf8(text.to_vec()).unwrap());
            Ok(())
        }
    }

    fn picture_file(d: &Path, lines: &[&str]) -> PathBuf {
        let pic = crate::ocr::tests::lines(600, lines, 32.0, 50.0);
        let file = d.join("shot.png");
        fs::write(&file, crate::editor::io::encode(&pic).unwrap()).unwrap();
        file
    }

    #[test]
    fn a_saved_picture_gives_its_text_to_the_clipboard() {
        let d = tempfile::tempdir().unwrap();
        let file = picture_file(d.path(), &["Meeting at noon"]);
        let sink = Sink::default();
        let never = std::sync::atomic::AtomicBool::new(false);
        let path = std::env::var_os("PATH");
        copy_text(&file, path.as_deref(), &never, &sink).unwrap();
        assert_eq!(*sink.0.lock().unwrap(), ["Meeting at noon"]);
    }

    #[test]
    fn without_tesseract_nothing_reaches_the_clipboard_and_the_error_says_so() {
        let d = tempfile::tempdir().unwrap();
        let file = picture_file(d.path(), &["Meeting at noon"]);
        let sink = Sink::default();
        let never = std::sync::atomic::AtomicBool::new(false);
        let got = copy_text(&file, Some(d.path().as_os_str()), &never, &sink);
        assert_eq!(got, Err(crate::ocr::Error::Missing));
        assert!(sink.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_picture_without_text_leaves_the_clipboard_alone() {
        let d = tempfile::tempdir().unwrap();
        let blank = crate::ocr::tests::lines(300, &[""], 32.0, 50.0);
        let file = d.path().join("blank.png");
        fs::write(&file, crate::editor::io::encode(&blank).unwrap()).unwrap();
        let sink = Sink::default();
        let never = std::sync::atomic::AtomicBool::new(false);
        let path = std::env::var_os("PATH");
        assert_eq!(
            copy_text(&file, path.as_deref(), &never, &sink),
            Err(crate::ocr::Error::NoText)
        );
        assert!(sink.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_file_replaced_or_removed_is_no_longer_the_one_a_card_was_made_from() {
        use crate::editor::io::FileStamp;
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a.png");
        fs::write(&file, b"old pixels").unwrap();
        let stamp = FileStamp::of(&file);
        assert!(!replaced(&file, stamp), "untouched");
        // The editor writes a new file and renames it over the original.
        let new = d.path().join("a.png.new");
        fs::write(&new, b"redacted").unwrap();
        fs::rename(&new, &file).unwrap();
        assert!(replaced(&file, stamp), "replaced by rename");
        let stamp = FileStamp::of(&file);
        fs::write(&file, b"a longer rewrite in place").unwrap();
        assert!(replaced(&file, stamp), "rewritten in place");
        let stamp = FileStamp::of(&file);
        fs::remove_file(&file).unwrap();
        assert!(replaced(&file, stamp), "removed");
        assert!(
            !replaced(&file, None),
            "a file that was never there stays absent"
        );
    }

    #[test]
    fn a_path_becomes_a_file_address_with_everything_odd_escaped() {
        assert_eq!(
            file_uri(Path::new(
                "/home/a/Pictures/Screenshot 2026-12-19 at 14.05.09.png"
            )),
            "file:///home/a/Pictures/Screenshot%202026-12-19%20at%2014.05.09.png"
        );
        assert_eq!(
            file_uri(Path::new("/x/a(1)&é")),
            "file:///x/a%281%29%26%C3%A9"
        );
        assert_eq!(uri_list(Path::new("/a")), "file:///a\r\n");
    }

    #[test]
    fn the_editor_is_this_program_with_edit_and_the_file() {
        let argv = editor_argv(
            Path::new("/usr/bin/cosmic-ext-astrograph"),
            Path::new("/p/a b.png"),
        );
        assert_eq!(
            argv,
            vec![
                OsString::from("/usr/bin/cosmic-ext-astrograph"),
                OsString::from("edit"),
                OsString::from("/p/a b.png"),
            ]
        );
    }

    #[test]
    fn the_editor_program_is_the_override_when_given_else_this_program() {
        let own = || Ok(PathBuf::from("/usr/bin/astro"));
        assert_eq!(
            editor_program(Some(OsString::from("/tmp/fake")), own()).unwrap(),
            PathBuf::from("/tmp/fake")
        );
        assert_eq!(
            editor_program(None, own()).unwrap(),
            PathBuf::from("/usr/bin/astro")
        );
        assert_eq!(
            editor_program(Some(OsString::new()), own()).unwrap(),
            PathBuf::from("/usr/bin/astro")
        );
    }

    #[test]
    fn start_runs_the_command_with_each_argument_whole() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out file");
        let argv: Vec<OsString> = [
            "/bin/sh",
            "-c",
            "printf '%s|%s' \"$1\" \"$2\" > \"$3\"",
            "sh",
            "one two",
            "three",
        ]
        .iter()
        .map(OsString::from)
        .chain([out.clone().into_os_string()])
        .collect();
        start(&argv).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline && fs::read(&out).map_or(true, |v| v.is_empty())
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(fs::read_to_string(&out).unwrap(), "one two|three");
        assert!(start(&[]).is_err());
        assert!(start(&[OsString::from("/nonexistent/program")]).is_err());
    }

    #[test]
    fn trashing_moves_the_file_and_writes_the_info_that_restores_it() {
        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("Screenshot 1.png");
        fs::write(&shot, b"picture").unwrap();
        let data = dir.path().join("data");
        let target = move_to_trash(&shot, &data, &when()).unwrap();
        assert_eq!(target, data.join("Trash/files/Screenshot 1.png"));
        assert_eq!(fs::read(&target).unwrap(), b"picture");
        assert!(!shot.exists());
        let info = fs::read_to_string(data.join("Trash/info/Screenshot 1.png.trashinfo")).unwrap();
        let canonical = fs::canonicalize(dir.path()).unwrap();
        assert_eq!(
            info,
            format!(
                "[Trash Info]\nPath={}/Screenshot%201.png\nDeletionDate=2026-12-19T14:05:09\n",
                percent_encode(&canonical)
            )
        );
    }

    #[test]
    fn a_second_file_with_the_same_name_gets_a_number_and_its_own_info() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        for body in ["first", "second", "third"] {
            let shot = dir.path().join("a.png");
            fs::write(&shot, body).unwrap();
            move_to_trash(&shot, &data, &when()).unwrap();
        }
        assert_eq!(
            fs::read_to_string(data.join("Trash/files/a.png")).unwrap(),
            "first"
        );
        assert_eq!(
            fs::read_to_string(data.join("Trash/files/a (2).png")).unwrap(),
            "second"
        );
        assert_eq!(
            fs::read_to_string(data.join("Trash/files/a (3).png")).unwrap(),
            "third"
        );
        assert!(data.join("Trash/info/a (3).png.trashinfo").exists());
    }

    #[test]
    fn restoring_puts_the_picture_back_and_empties_its_place_in_the_trash() {
        let dir = tempfile::tempdir().unwrap();
        let (data, shot) = (dir.path().join("data"), dir.path().join("Screenshot 1.png"));
        fs::write(&shot, b"picture").unwrap();
        let trashed = move_to_trash(&shot, &data, &when()).unwrap();
        restore_from_trash(&trashed, &shot).unwrap();
        assert_eq!(fs::read(&shot).unwrap(), b"picture");
        assert_eq!(fs::read_dir(data.join("Trash/files")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(data.join("Trash/info")).unwrap().count(), 0);
    }

    #[test]
    fn restoring_from_a_trash_on_another_volume_copies_the_picture_back() {
        let dir = tempfile::tempdir().unwrap();
        let (data, shot) = (dir.path().join("data"), dir.path().join("a.png"));
        fs::write(&shot, b"picture").unwrap();
        let trashed = move_to_trash(&shot, &data, &when()).unwrap();
        restore_with(&trashed, &shot, &|_, _| {
            Err(io::Error::from_raw_os_error(libc::EXDEV))
        })
        .unwrap();
        assert_eq!(fs::read(&shot).unwrap(), b"picture");
        assert!(!trashed.exists());
    }

    #[test]
    fn restoring_never_replaces_a_file_that_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let (data, shot) = (dir.path().join("data"), dir.path().join("a.png"));
        fs::write(&shot, b"old").unwrap();
        let trashed = move_to_trash(&shot, &data, &when()).unwrap();
        fs::write(&shot, b"new").unwrap();
        assert!(restore_from_trash(&trashed, &shot).is_err());
        assert_eq!(fs::read(&shot).unwrap(), b"new");
        assert_eq!(fs::read(&trashed).unwrap(), b"old");
        assert!(data.join("Trash/info/a.png.trashinfo").exists());
    }

    #[test]
    fn trashing_a_missing_file_fails_and_leaves_no_info_behind() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        assert!(move_to_trash(&dir.path().join("gone.png"), &data, &when()).is_err());
        let left = fs::read_dir(data.join("Trash/info"))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(left, 0);
    }

    fn across_volumes(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::EXDEV))
    }

    #[test]
    fn a_trash_on_another_volume_gets_a_full_copy_before_the_original_goes() {
        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("a.png");
        fs::write(&shot, b"picture").unwrap();
        let data = dir.path().join("data");
        let target = move_to_trash_with(&shot, &data, &when(), &across_volumes).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"picture");
        assert!(!shot.exists());
        assert_eq!(fs::read_dir(data.join("Trash/files")).unwrap().count(), 1);
    }

    #[test]
    fn a_copy_that_fails_keeps_the_original_and_leaves_nothing_in_the_trash() {
        let dir = tempfile::tempdir().unwrap();
        // A folder opens but cannot be read, so the copy fails after it has started.
        let shot = dir.path().join("a.png");
        fs::create_dir(&shot).unwrap();
        let data = dir.path().join("data");
        assert!(move_to_trash_with(&shot, &data, &when(), &across_volumes).is_err());
        assert!(shot.exists());
        assert_eq!(fs::read_dir(data.join("Trash/files")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(data.join("Trash/info")).unwrap().count(), 0);
    }

    #[test]
    fn a_file_already_in_the_trash_without_an_info_file_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        fs::create_dir_all(data.join("Trash/files")).unwrap();
        fs::write(data.join("Trash/files/a.png"), b"older").unwrap();
        let shot = dir.path().join("a.png");
        fs::write(&shot, b"newer").unwrap();
        move_to_trash(&shot, &data, &when()).unwrap();
        assert_eq!(fs::read(data.join("Trash/files/a.png")).unwrap(), b"older");
        assert_eq!(
            fs::read(data.join("Trash/files/a (2).png")).unwrap(),
            b"newer"
        );
        assert!(data.join("Trash/info/a (2).png.trashinfo").exists());
        assert!(!data.join("Trash/info/a.png.trashinfo").exists());
    }

    #[test]
    fn a_trash_folder_made_here_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("a.png");
        fs::write(&shot, b"x").unwrap();
        let data = dir.path().join("data");
        move_to_trash(&shot, &data, &when()).unwrap();
        for sub in ["Trash", "Trash/files", "Trash/info"] {
            let mode = fs::metadata(data.join(sub)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{sub}");
        }
    }
}
