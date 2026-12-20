//! Saving never destroys or leaks a picture other than the one being edited.

mod editor_common;

use std::fs;

use cosmic_ext_astrograph::editor::io::{self, Format, SaveError};
use cosmic_ext_astrograph::editor::keys::Tool;
use editor_common::*;

#[test]
fn saving_through_a_symlink_replaces_the_real_file() {
    let d = tempfile::tempdir().unwrap();
    let real = d.path().join("real.png");
    let link = d.path().join("link.png");
    write_png(&real, 40, 20, [255, 255, 255]);
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let mut s = open(&link);
    redact_all(&mut s);
    s.save(None).unwrap();
    assert_eq!(
        io::open(&real).unwrap().data[0],
        0,
        "the real file is still unredacted"
    );
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
}

#[test]
fn saving_a_webp_does_not_destroy_an_unrelated_png() {
    let d = tempfile::tempdir().unwrap();
    let other = d.path().join("a.png");
    write_png(&other, 40, 20, [1, 2, 3]);
    let before = fs::read(&other).unwrap();
    let mut s = session(
        picture(40, 20, [255; 3], Format::Other),
        d.path().join("a.webp"),
    );
    redact_all(&mut s);
    let _ = s.save(None);
    assert_eq!(
        fs::read(&other).unwrap(),
        before,
        "a.png was someone else's picture"
    );
}

#[test]
fn save_notices_that_another_program_changed_the_file() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    write_png(&path, 40, 20, [255; 3]);
    let mut one = open(&path);
    let mut two = open(&path);
    one.set_tool(Tool::Redact);
    one.style.color = [0, 0, 0];
    drag(&mut one, (0.0, 0.0), (10.0, 10.0));
    one.save(None).unwrap();
    two.set_tool(Tool::Line);
    drag(&mut two, (20.0, 15.0), (38.0, 15.0));
    let r = two.save(None);
    let now = io::open(&path).unwrap();
    assert!(
        r.is_err() || now.data[0] == 0,
        "the second editor put back what the first one redacted"
    );
}

#[test]
fn a_read_only_file_is_not_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    write_png(&path, 40, 20, [255; 3]);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    let mut s = open(&path);
    redact_all(&mut s);
    assert_eq!(s.save(None), Err(SaveError::ReadOnly));
}

#[test]
fn save_as_uses_the_format_of_the_new_name() {
    let d = tempfile::tempdir().unwrap();
    let mut s = session(
        picture(40, 20, [200; 3], Format::Jpeg),
        d.path().join("a.jpg"),
    );
    redact_all(&mut s);
    let to = d.path().join("b.png");
    s.save(Some(to.clone())).unwrap();
    assert_eq!(&fs::read(&to).unwrap()[..4], b"\x89PNG");
}

#[test]
fn save_as_into_a_missing_folder_does_not_say_the_file_is_gone() {
    let d = tempfile::tempdir().unwrap();
    let mut s = session(
        picture(40, 20, [200; 3], Format::Png),
        d.path().join("a.png"),
    );
    redact_all(&mut s);
    assert_ne!(
        s.save(Some(d.path().join("nope/b.png"))),
        Err(SaveError::Vanished)
    );
}
