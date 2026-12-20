//! Pointer drags, saving, undo and text typing interleave without losing or doubling marks.

mod editor_common;

use cosmic_ext_astrograph::editor::io::Format;
use cosmic_ext_astrograph::editor::keys::{Cmd, Key, Tool};
use cosmic_ext_astrograph::editor::marks::Shape;
use cosmic_ext_astrograph::editor::session::Button;
use editor_common::*;

#[test]
fn a_middle_click_while_drawing_leaves_the_mark_undoable() {
    let mut s = session(picture(200, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Rect);
    s.press(10.0, 10.0, Button::Left);
    s.motion(60.0, 60.0, NONE);
    s.press(60.0, 60.0, Button::Middle);
    s.release(60.0, 60.0, NONE);
    assert!(
        s.doc.marks.is_empty() || s.can_undo(),
        "a mark undo cannot remove"
    );
}

#[test]
fn saving_in_the_middle_of_a_drag_leaves_nothing_to_undo() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    write_png(&path, 200, 100, [255; 3]);
    let mut s = open(&path);
    s.set_tool(Tool::Redact);
    drag(&mut s, (20.0, 20.0), (80.0, 60.0));
    s.set_tool(Tool::Select);
    s.press(50.0, 40.0, Button::Left);
    s.motion(60.0, 40.0, NONE);
    s.save(None).unwrap();
    s.release(60.0, 40.0, NONE);
    assert!(
        !s.can_undo(),
        "undo brings the old marks back over the saved picture"
    );
}

#[test]
fn saving_in_the_middle_of_a_crop_does_not_crop_twice() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    write_png(&path, 200, 100, [255; 3]);
    let mut s = open(&path);
    s.set_tool(Tool::Crop);
    s.press(20.0, 20.0, Button::Left);
    s.motion(120.0, 80.0, NONE);
    s.save(None).unwrap();
    s.release(120.0, 80.0, NONE);
    assert_eq!(s.doc.crop, None);
}

#[test]
fn undo_in_the_middle_of_a_drag_takes_back_only_that_drag() {
    let mut s = session(picture(200, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Rect);
    drag(&mut s, (10.0, 10.0), (60.0, 60.0));
    s.press(100.0, 10.0, Button::Left);
    s.motion(150.0, 60.0, NONE);
    s.undo();
    s.release(150.0, 60.0, NONE);
    assert_eq!(s.doc.marks.len(), 1, "the finished rectangle went too");
}

#[test]
fn a_style_change_while_typing_reaches_the_text_being_typed() {
    let mut s = session(picture(200, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Text);
    s.press(10.0, 10.0, Button::Left);
    s.release(10.0, 10.0, NONE);
    s.apply(Cmd::Type("a".into()));
    s.restyle(|st| st.color = [1, 2, 3]);
    assert_eq!(s.doc.marks[0].style.color, [1, 2, 3]);
}

#[test]
fn deleting_all_the_text_of_a_mark_can_be_undone() {
    let mut s = session(picture(200, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Text);
    s.press(10.0, 10.0, Button::Left);
    s.release(10.0, 10.0, NONE);
    s.apply(Cmd::Type("a".into()));
    s.key(NONE, Key::Escape);
    s.press(14.0, 20.0, Button::Left);
    s.release(14.0, 20.0, NONE);
    assert!(s.editing_text());
    s.key(NONE, Key::Backspace);
    s.key(NONE, Key::Escape);
    assert!(s.doc.marks.is_empty());
    s.undo();
    assert!(matches!(&s.doc.marks[0].shape, Shape::Text { text, .. } if text == "a"));
}

#[test]
fn only_the_button_that_began_a_drag_ends_it() {
    let mut s = session(picture(200, 100, [255; 3], Format::Png), "/x/a.png".into());
    s.set_tool(Tool::Rect);
    s.press(10.0, 10.0, Button::Left);
    s.motion(60.0, 60.0, NONE);
    s.release_button(60.0, 60.0, NONE, Button::Middle);
    s.motion(90.0, 80.0, NONE);
    s.release_button(90.0, 80.0, NONE, Button::Left);
    // The rectangle followed the pointer to the left button's release.
    assert!(matches!(
        s.doc.marks[0].shape,
        Shape::Rect { b, .. } if b.x == 90.0 && b.y == 80.0
    ));
}

#[test]
fn a_pan_ends_with_the_middle_button_only() {
    let mut s = session(picture(1000, 500, [255; 3], Format::Png), "/x/a.png".into());
    s.resize(200.0, 100.0);
    s.wheel(100.0, 50.0, 5.0);
    let center = |s: &cosmic_ext_astrograph::editor::session::Session| s.viewport.center;
    s.press(100.0, 50.0, Button::Middle);
    s.release_button(100.0, 50.0, NONE, Button::Left);
    let before = center(&s);
    s.motion(120.0, 50.0, NONE);
    assert_ne!(center(&s), before, "still panning");
    s.release_button(120.0, 50.0, NONE, Button::Middle);
    let after = center(&s);
    s.motion(160.0, 50.0, NONE);
    assert_eq!(center(&s), after, "the pan ended");
}
