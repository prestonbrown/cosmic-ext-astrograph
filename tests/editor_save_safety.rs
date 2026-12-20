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

#[test]
fn a_second_name_for_the_file_is_reported_and_keeps_the_old_picture() {
    let d = tempfile::tempdir().unwrap();
    let (path, other) = (d.path().join("a.png"), d.path().join("other.png"));
    write_png(&path, 40, 20, [255; 3]);
    fs::hard_link(&path, &other).unwrap();
    let mut s = open(&path);
    redact_all(&mut s);
    s.save(None).unwrap();
    assert!(s.outcome().other_names);
    assert_eq!(io::open(&other).unwrap().data[0], 255);
    assert_eq!(io::open(&path).unwrap().data[0], 0);

    let alone = d.path().join("b.png");
    write_png(&alone, 40, 20, [255; 3]);
    let mut s = open(&alone);
    redact_all(&mut s);
    s.save(None).unwrap();
    assert!(!s.outcome().other_names);
}

#[test]
fn the_outcome_says_whether_the_original_is_still_there_unredacted() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    write_png(&path, 40, 20, [255; 3]);
    let mut s = open(&path);
    redact_all(&mut s);
    s.save(Some(d.path().join("b.png"))).unwrap();
    assert!(s.outcome().original_kept && !s.outcome().replaced_original);
    assert_eq!(io::open(&path).unwrap().data[0], 255);

    let mut s = open(&path);
    redact_all(&mut s);
    s.save(None).unwrap();
    assert!(s.outcome().replaced_original && !s.outcome().original_kept);
}

#[test]
fn save_as_asks_before_replacing_another_file_and_never_replaces_without_a_yes() {
    let d = tempfile::tempdir().unwrap();
    let (path, taken) = (d.path().join("a.png"), d.path().join("taken.png"));
    write_png(&path, 40, 20, [255; 3]);
    write_png(&taken, 10, 10, [7; 3]);
    let before = fs::read(&taken).unwrap();
    let mut s = open(&path);
    redact_all(&mut s);
    assert!(s.would_replace(&taken));
    assert!(!s.would_replace(&path));
    assert_eq!(s.save(Some(taken.clone())), Err(SaveError::Exists));
    assert_eq!(fs::read(&taken).unwrap(), before);
    assert_eq!(s.save_replacing(taken.clone()).unwrap(), taken);
    assert_eq!(io::open(&taken).unwrap().width, 40);
}

#[test]
fn save_as_refuses_a_name_that_does_not_say_png_or_jpeg() {
    let d = tempfile::tempdir().unwrap();
    let mut s = session(
        picture(40, 20, [200; 3], Format::Png),
        d.path().join("a.png"),
    );
    redact_all(&mut s);
    assert_eq!(
        s.save(Some(d.path().join("b.txt"))),
        Err(SaveError::BadName)
    );
    assert_eq!(s.save(Some(d.path().join("b"))), Err(SaveError::BadName));
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0);
}

#[test]
fn a_webp_saved_twice_takes_the_next_free_name_each_time() {
    let d = tempfile::tempdir().unwrap();
    let webp = d.path().join("a.webp");
    let mut s = session(picture(40, 20, [255; 3], Format::Other), webp.clone());
    redact_all(&mut s);
    assert_eq!(s.save(None).unwrap(), d.path().join("a.png"));
    let mut s = session(picture(40, 20, [255; 3], Format::Other), webp);
    redact_all(&mut s);
    assert_eq!(s.save(None).unwrap(), d.path().join("a (2).png"));
}

#[test]
fn a_private_file_is_replaced_by_a_private_file() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    write_png(&path, 40, 20, [255; 3]);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let mut s = open(&path);
    redact_all(&mut s);
    s.save(None).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
