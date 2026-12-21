use super::*;
use crate::editor::io::{self, Format, SaveError};

const NONE: Mods = Mods {
    ctrl: false,
    shift: false,
    alt: false,
};
const SHIFT: Mods = Mods {
    ctrl: false,
    shift: true,
    alt: false,
};
const CTRL: Mods = Mods {
    ctrl: true,
    shift: false,
    alt: false,
};

fn white(w: u32, h: u32) -> Picture {
    Picture {
        width: w,
        height: h,
        channels: 3,
        data: vec![255; (w * h * 3) as usize],
        format: Format::Png,
        color_chunks: vec![],
    }
}

/// A 200 x 100 picture in a 200 x 100 window: window pixels are picture pixels.
fn session() -> Session {
    let mut s = Session::new(
        white(200, 100),
        PathBuf::from("/nonexistent/a.png"),
        Text::load(None).expect("font"),
    );
    s.fit_margin = 0.0;
    s.resize(200.0, 100.0);
    s
}

fn drag(s: &mut Session, from: (f32, f32), to: (f32, f32), mods: Mods) {
    s.press(from.0, from.1, Button::Left);
    s.motion((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0, mods);
    s.release(to.0, to.1, mods);
}

fn ch(c: char) -> Key<'static> {
    Key::Char {
        typed: Box::leak(c.to_string().into_boxed_str()),
        letter: c,
    }
}

fn p(x: f32, y: f32) -> Pt {
    Pt::new(x, y)
}

#[test]
fn a_rectangle_is_drawn_by_dragging_and_one_undo_removes_it() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    drag(&mut s, (10.0, 10.0), (60.0, 40.0), NONE);
    assert_eq!(s.doc.marks.len(), 1);
    assert_eq!(
        s.doc.marks[0].shape,
        Shape::Rect {
            a: p(10.0, 10.0),
            b: p(60.0, 40.0)
        }
    );
    assert!(s.dirty());
    s.key(CTRL, ch('z'));
    assert!(s.doc.marks.is_empty());
    assert!(!s.dirty());
}

#[test]
fn shift_locks_a_line_to_45_degrees_and_a_box_to_a_square() {
    let mut s = session();
    s.set_tool(Tool::Line);
    drag(&mut s, (10.0, 10.0), (60.0, 14.0), SHIFT);
    let Shape::Line { to, .. } = s.doc.marks[0].shape else {
        panic!()
    };
    // length sqrt(50^2 + 4^2) = 50.16, flat
    assert!(
        (to.x - 60.16).abs() < 0.01 && (to.y - 10.0).abs() < 0.01,
        "{to:?}"
    );
    s.set_tool(Tool::Ellipse);
    drag(&mut s, (100.0, 20.0), (150.0, 30.0), SHIFT);
    assert_eq!(
        s.doc.marks[1].shape,
        Shape::Ellipse {
            a: p(100.0, 20.0),
            b: p(150.0, 70.0)
        }
    );
}

#[test]
fn a_click_without_a_drag_draws_nothing_and_leaves_no_undo_step() {
    let mut s = session();
    for tool in [
        Tool::Arrow,
        Tool::Line,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Pen,
        Tool::Highlighter,
        Tool::Redact,
    ] {
        s.set_tool(tool);
        s.press(30.0, 30.0, Button::Left);
        s.release(31.0, 30.0, NONE);
    }
    assert!(s.doc.marks.is_empty());
    assert!(!s.can_undo());
}

#[test]
fn the_pen_follows_the_pointer() {
    let mut s = session();
    s.set_tool(Tool::Pen);
    s.press(10.0, 10.0, Button::Left);
    for i in 1..=10 {
        s.motion(10.0 + i as f32 * 5.0, 10.0 + (i % 2) as f32 * 4.0, NONE);
    }
    s.release(60.0, 10.0, NONE);
    let Shape::Pen { pts } = &s.doc.marks[0].shape else {
        panic!()
    };
    assert_eq!(pts.first(), Some(&p(10.0, 10.0)));
    assert_eq!(pts.last(), Some(&p(60.0, 10.0)));
    assert!(pts.len() >= 10);
}

#[test]
fn select_moves_a_mark_and_one_undo_puts_it_back() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    drag(&mut s, (20.0, 20.0), (80.0, 60.0), NONE);
    s.key(NONE, ch('s'));
    assert_eq!(s.tool, Tool::Select);
    drag(&mut s, (50.0, 20.0), (70.0, 35.0), NONE); // on the top edge
    assert_eq!(
        s.doc.marks[0].shape,
        Shape::Rect {
            a: p(40.0, 35.0),
            b: p(100.0, 75.0)
        }
    );
    assert_eq!(s.selected, Some(s.doc.marks[0].id));
    s.undo();
    assert_eq!(
        s.doc.marks[0].shape,
        Shape::Rect {
            a: p(20.0, 20.0),
            b: p(80.0, 60.0)
        }
    );
}

#[test]
fn clicking_empty_space_deselects_and_delete_removes_the_selected_mark() {
    let mut s = session();
    s.set_tool(Tool::Redact);
    drag(&mut s, (20.0, 20.0), (80.0, 60.0), NONE);
    s.set_tool(Tool::Select);
    s.press(40.0, 40.0, Button::Left);
    s.release(40.0, 40.0, NONE);
    assert!(s.selected.is_some());
    s.key(NONE, Key::Delete);
    assert!(s.doc.marks.is_empty());
    s.undo();
    assert_eq!(s.doc.marks.len(), 1);
    s.press(150.0, 90.0, Button::Left);
    s.release(150.0, 90.0, NONE);
    assert_eq!(s.selected, None);
}

#[test]
fn a_handle_resizes_the_selected_mark() {
    let mut s = session();
    s.set_tool(Tool::Redact);
    drag(&mut s, (20.0, 20.0), (80.0, 60.0), NONE);
    s.set_tool(Tool::Select);
    s.press(40.0, 40.0, Button::Left);
    s.release(40.0, 40.0, NONE);
    drag(&mut s, (80.0, 60.0), (120.0, 90.0), NONE);
    assert_eq!(
        s.doc.marks[0].shape,
        Shape::Redact {
            a: p(20.0, 20.0),
            b: p(120.0, 90.0)
        }
    );
}

#[test]
fn steps_number_themselves_and_renumber_when_one_is_deleted() {
    let mut s = session();
    s.set_tool(Tool::Step);
    for x in [30.0, 80.0, 130.0] {
        s.press(x, 50.0, Button::Left);
        s.release(x, 50.0, NONE);
    }
    let ids: Vec<u32> = s.doc.marks.iter().map(|m| m.id).collect();
    assert_eq!(
        ids.iter()
            .map(|i| s.doc.step_number(*i))
            .collect::<Vec<_>>(),
        [Some(1), Some(2), Some(3)]
    );
    s.set_tool(Tool::Select);
    s.press(80.0, 50.0, Button::Left);
    s.release(80.0, 50.0, NONE);
    s.key(NONE, Key::Delete);
    assert_eq!(s.doc.step_number(ids[2]), Some(2));
}

#[test]
fn typing_into_text_keeps_tool_letters_and_copy_and_save_act_on_the_picture() {
    let mut s = session();
    s.set_tool(Tool::Text);
    s.press(20.0, 20.0, Button::Left);
    s.release(20.0, 20.0, NONE);
    assert!(s.editing_text());
    for c in ['s', 'b', 'x'] {
        assert!(s.key(NONE, ch(c)).is_empty());
    }
    s.key(NONE, Key::Enter);
    s.key(NONE, ch('y'));
    s.key(NONE, Key::Backspace);
    s.key(NONE, ch('z'));
    assert_eq!(s.tool, Tool::Text, "typing never switches the tool");
    // Ctrl+C finishes the text and asks the interface to copy: the typed text is in the picture.
    assert_eq!(s.key(CTRL, ch('c')), vec![Cmd::Copy]);
    assert!(!s.editing_text());
    assert!(matches!(&s.doc.marks[0].shape, Shape::Text { text, .. } if text == "sbx\nz"));
    // The finished text is one undo step.
    s.undo();
    assert!(s.doc.marks.is_empty());
}

#[test]
fn ctrl_z_while_typing_drops_this_edit_and_empty_text_is_not_kept() {
    let mut s = session();
    s.set_tool(Tool::Text);
    s.press(20.0, 20.0, Button::Left);
    s.release(20.0, 20.0, NONE);
    s.key(NONE, ch('a'));
    s.key(CTRL, ch('z'));
    assert!(s.doc.marks.is_empty() && !s.editing_text() && !s.can_undo());
    s.press(20.0, 20.0, Button::Left);
    s.release(20.0, 20.0, NONE);
    s.key(NONE, Key::Escape);
    assert!(s.doc.marks.is_empty() && !s.can_undo(), "no text, no mark");
}

#[test]
fn clicking_existing_text_with_the_text_tool_edits_it() {
    let mut s = session();
    s.set_tool(Tool::Text);
    s.press(20.0, 20.0, Button::Left);
    s.release(20.0, 20.0, NONE);
    s.key(NONE, ch('a'));
    s.key(NONE, Key::Escape);
    // The click is 2 px into the text: the caret goes before the first letter.
    s.press(22.0, 30.0, Button::Left);
    s.release(22.0, 30.0, NONE);
    assert!(s.editing_text());
    s.key(NONE, ch('b'));
    s.key(NONE, Key::Escape);
    assert_eq!(s.doc.marks.len(), 1);
    assert!(matches!(&s.doc.marks[0].shape, Shape::Text { text, .. } if text == "ba"));
}

#[test]
fn crop_is_dragged_clamped_to_the_picture_and_undone() {
    let mut s = session();
    s.set_tool(Tool::Crop);
    drag(&mut s, (-20.0, 10.0), (120.0, 140.0), NONE);
    assert_eq!(
        s.doc.crop,
        Some(Rect {
            x0: 0.0,
            y0: 10.0,
            x1: 120.0,
            y1: 100.0
        })
    );
    // A stray click keeps the crop that was there.
    s.press(50.0, 50.0, Button::Left);
    s.release(51.0, 51.0, NONE);
    assert_eq!(
        s.doc.crop,
        Some(Rect {
            x0: 0.0,
            y0: 10.0,
            x1: 120.0,
            y1: 100.0
        })
    );
    s.key(NONE, Key::Escape);
    assert_eq!(s.doc.crop, None);
    s.undo();
    assert!(s.doc.crop.is_some());
}

#[test]
fn the_wheel_zooms_around_the_pointer_and_the_middle_button_pans() {
    let mut s = session();
    s.wheel(50.0, 25.0, 3.0);
    assert!(s.viewport.zoom > 1.4);
    let under = s.at(50.0, 25.0);
    assert!(
        (under.x - 50.0).abs() < 0.01 && (under.y - 25.0).abs() < 0.01,
        "{under:?}"
    );
    let center = s.viewport.center;
    s.press(100.0, 50.0, Button::Middle);
    s.motion(120.0, 50.0, NONE);
    s.release(120.0, 50.0, NONE);
    assert!(
        s.viewport.center.x < center.x,
        "dragging right moves the picture right"
    );
    assert!(s.doc.marks.is_empty());
}

#[test]
fn drawing_works_at_any_zoom() {
    let mut s = session();
    s.wheel(0.0, 0.0, 5.0); // zoom in on the top left corner
    let scale = s.viewport.scale(200, 100);
    assert!(scale > 1.9);
    s.set_tool(Tool::Redact);
    drag(&mut s, (10.0, 10.0), (50.0, 50.0), NONE);
    let a = s.at(10.0, 10.0);
    let b = s.at(50.0, 50.0);
    assert_eq!(s.doc.marks[0].shape, Shape::Redact { a, b });
    assert!((b.x - a.x - 40.0 / scale).abs() < 0.01);
}

#[test]
fn style_changes_apply_to_the_selected_mark_and_to_what_comes_next() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    drag(&mut s, (20.0, 20.0), (80.0, 60.0), NONE);
    s.set_tool(Tool::Select);
    s.press(50.0, 20.0, Button::Left);
    s.release(50.0, 20.0, NONE);
    s.restyle(|st| st.color = [1, 2, 3]);
    assert_eq!(s.doc.marks[0].style.color, [1, 2, 3]);
    s.undo();
    assert_ne!(s.doc.marks[0].style.color, [1, 2, 3]);
    s.set_tool(Tool::Line);
    drag(&mut s, (5.0, 5.0), (50.0, 5.0), NONE);
    assert_eq!(s.doc.marks[1].style.color, crate::editor::marks::RED);
}

#[test]
fn each_tool_starts_with_its_own_color_and_keeps_the_last_choice() {
    use crate::editor::marks::{BLACK, RED, YELLOW};
    let mut s = session();
    let color_of = |s: &mut Session, t: Tool| {
        s.set_tool(t);
        s.style.color
    };
    assert_eq!(color_of(&mut s, Tool::Redact), BLACK);
    assert_eq!(color_of(&mut s, Tool::Highlighter), YELLOW);
    assert_eq!(color_of(&mut s, Tool::Rect), RED);
    s.restyle(|st| st.color = [1, 2, 3]);
    s.set_tool(Tool::Redact);
    assert_eq!(s.style.color, BLACK);
    s.set_tool(Tool::Rect);
    assert_eq!(s.style.color, [1, 2, 3]);
    assert_eq!(color_of(&mut s, Tool::Arrow), RED);
}

#[test]
fn starting_sizes_follow_the_pictures_long_side() {
    use crate::editor::marks::Style;
    let small = Style::starting(Tool::Arrow, 1200, 800);
    assert_eq!((small.thickness, small.text_size), (4.0, 28.0));
    let big = Style::starting(Tool::Arrow, 5120, 2160);
    assert_eq!((big.thickness, big.text_size), (17.0, 119.0));
    let tiny = Style::starting(Tool::Arrow, 100, 50);
    assert_eq!((tiny.thickness, tiny.text_size), (1.0, 10.0));
}

#[test]
fn saving_writes_flat_pixels_over_the_original_and_keeps_no_marks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    let mut pic = white(20, 10);
    pic.data[0..3].copy_from_slice(&[9, 8, 7]);
    std::fs::write(&path, io::encode(&pic).unwrap()).unwrap();
    let mut s = Session::new(
        io::open(&path).unwrap(),
        path.clone(),
        Text::load(None).expect("font"),
    );
    s.fit_margin = 0.0;
    s.resize(20.0, 10.0);
    s.set_tool(Tool::Redact);
    s.style.color = [1, 2, 3];
    drag(&mut s, (0.0, 0.0), (5.0, 5.0), NONE);
    assert!(s.has_redaction());
    assert_eq!(s.save(None).unwrap(), path);
    assert!(!s.dirty() && s.doc.marks.is_empty() && !s.can_undo());
    let back = io::open(&path).unwrap();
    assert_eq!(&back.data[0..3], &[1, 2, 3]);
    assert_eq!(&back.data[3 * 20..3 * 20 + 3], &[1, 2, 3]);
    assert_eq!(&back.data[5 * 3..5 * 3 + 3], &[255, 255, 255]);
    assert_eq!(
        s.picture().data,
        back.data,
        "the session holds exactly what was saved"
    );
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["a.png"]);
}

#[test]
fn a_failed_save_loses_nothing() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    drag(&mut s, (10.0, 10.0), (60.0, 40.0), NONE);
    let err = s.save(None).unwrap_err();
    assert_eq!(err, SaveError::Vanished);
    assert_eq!(s.doc.marks.len(), 1);
    assert!(s.dirty());
    assert!(s.can_undo());
}

#[test]
fn the_frame_shows_the_marks_and_the_selection_but_the_export_shows_only_marks() {
    let mut s = session();
    s.set_tool(Tool::Redact);
    s.style.color = [0, 0, 0];
    drag(&mut s, (20.0, 20.0), (80.0, 60.0), NONE);
    s.set_tool(Tool::Select);
    s.press(50.0, 40.0, Button::Left);
    s.release(50.0, 40.0, NONE);
    let (w, h, frame) = s.frame();
    assert_eq!((w, h, frame.len()), (200, 100, 200 * 100 * 4));
    let at = |x: usize, y: usize| frame[(y * 200 + x) * 4..(y * 200 + x) * 4 + 3].to_vec();
    assert_eq!(at(50, 40), vec![0, 0, 0]);
    assert_eq!(at(150, 80), vec![255, 255, 255]);
    // The selection's outline is drawn 5 pixels outside the redaction's edge, in the accent color.
    assert_ne!(at(50, 15), vec![255, 255, 255]);
    let out = s.export();
    assert_eq!(
        &out.data[(15 * 200 + 50) * 3..(15 * 200 + 50) * 3 + 3],
        &[255, 255, 255]
    );
}

#[test]
fn the_selection_outline_takes_the_accent_color() {
    for (accent, dominant) in [([255, 0, 0], 0usize), ([0, 255, 0], 1), ([0, 0, 255], 2)] {
        let mut s = session();
        s.accent = accent;
        s.set_tool(Tool::Redact);
        s.style.color = [0, 0, 0];
        drag(&mut s, (20.0, 20.0), (80.0, 60.0), NONE);
        s.set_tool(Tool::Select);
        s.press(50.0, 40.0, Button::Left);
        s.release(50.0, 40.0, NONE);
        let (_, _, frame) = s.frame();
        // Over white, a red, green or blue outline keeps its own channel at 255 and lowers the other two equally.
        let px = &frame[(15 * 200 + 50) * 4..(15 * 200 + 50) * 4 + 3];
        let others: Vec<u8> = (0..3).filter(|c| *c != dominant).map(|c| px[c]).collect();
        assert_eq!(px[dominant], 255, "{accent:?}");
        assert!(
            others[0] < 255 && others[0] == others[1],
            "{accent:?} {px:?}"
        );
    }
}

fn start_text(s: &mut Session, at: (f32, f32)) {
    s.set_tool(Tool::Text);
    s.press(at.0, at.1, Button::Left);
    s.release(at.0, at.1, NONE);
}

fn text_of(s: &Session) -> String {
    match &s.doc.marks[0].shape {
        Shape::Text { text, .. } => text.clone(),
        other => panic!("{other:?}"),
    }
}

fn typed(s: &mut Session, word: &str) {
    for c in word.chars() {
        s.key(NONE, ch(c));
    }
}

fn arrow(m: crate::editor::textedit::Motion) -> Key<'static> {
    Key::Arrow(m)
}

#[test]
fn the_caret_moves_and_typing_and_deleting_happen_at_it() {
    use crate::editor::textedit::Motion::*;
    let mut s = session();
    start_text(&mut s, (20.0, 20.0));
    typed(&mut s, "abc");
    s.key(NONE, arrow(Left));
    s.key(NONE, arrow(Left));
    typed(&mut s, "X");
    assert_eq!(text_of(&s), "aXbc");
    s.key(NONE, arrow(Home));
    s.key(NONE, Key::Delete);
    assert_eq!(text_of(&s), "Xbc");
    s.key(NONE, arrow(End));
    s.key(NONE, Key::Backspace);
    assert_eq!(text_of(&s), "Xb");
    s.key(NONE, arrow(Left));
    s.key(NONE, Key::Enter);
    assert_eq!(text_of(&s), "X\nb");
}

#[test]
fn a_selection_is_replaced_by_typing_and_select_all_covers_everything() {
    use crate::editor::textedit::Motion::*;
    let mut s = session();
    start_text(&mut s, (20.0, 20.0));
    typed(&mut s, "hello");
    let shift = Mods {
        shift: true,
        ..NONE
    };
    s.key(shift, arrow(Left));
    s.key(shift, arrow(Left));
    typed(&mut s, "p");
    assert_eq!(text_of(&s), "help");
    s.key(CTRL, ch('a'));
    typed(&mut s, "z");
    assert_eq!(text_of(&s), "z");
}

#[test]
fn paste_asks_the_interface_for_text_and_inserts_it_at_the_caret() {
    use crate::editor::textedit::Motion::*;
    let mut s = session();
    start_text(&mut s, (20.0, 20.0));
    typed(&mut s, "ad");
    s.key(NONE, arrow(Left));
    assert_eq!(s.key(CTRL, ch('v')), vec![Cmd::Paste]);
    s.paste("bc");
    assert_eq!(text_of(&s), "abcd");
}

#[test]
fn clicking_in_the_text_places_the_caret_and_dragging_selects() {
    let mut s = session();
    start_text(&mut s, (20.0, 20.0));
    typed(&mut s, "abcdef");
    let b = s.doc.marks[0].bounds(&Text::load(None).unwrap());
    // Click at the far left of the text: the caret goes to the start.
    s.press(b.x0 + 0.5, 30.0, Button::Left);
    s.release(b.x0 + 0.5, 30.0, NONE);
    assert!(s.editing_text());
    typed(&mut s, "X");
    assert_eq!(text_of(&s), "Xabcdef");
    // Drag from the start to the end: everything is selected and typing replaces it.
    s.press(b.x0 + 0.5, 30.0, Button::Left);
    s.motion(b.x1 + 40.0, 30.0, NONE);
    s.release(b.x1 + 40.0, 30.0, NONE);
    typed(&mut s, "Y");
    assert_eq!(text_of(&s), "Y");
}

#[test]
fn a_double_click_on_a_text_mark_edits_it_again_with_any_tool() {
    let mut s = session();
    start_text(&mut s, (20.0, 20.0));
    typed(&mut s, "ab");
    s.key(NONE, Key::Escape);
    assert!(!s.editing_text());
    for tool in [Tool::Select, Tool::Arrow] {
        s.set_tool(tool);
        s.press(24.0, 30.0, Button::Left);
        s.release(24.0, 30.0, NONE);
        s.press(24.0, 30.0, Button::Left);
        s.release(24.0, 30.0, NONE);
        assert!(s.editing_text(), "{tool:?}");
        typed(&mut s, "c");
        s.key(NONE, Key::Escape);
    }
    assert_eq!(s.doc.marks.len(), 1, "no stray arrow was drawn");
    assert!(text_of(&s).contains("cc"));
}

#[test]
fn clicking_away_from_the_text_being_edited_finishes_it() {
    let mut s = session();
    start_text(&mut s, (20.0, 20.0));
    typed(&mut s, "ab");
    s.set_tool(Tool::Text);
    s.press(150.0, 80.0, Button::Left);
    s.release(150.0, 80.0, NONE);
    assert_eq!(
        s.doc.marks.len(),
        2,
        "the old text stays, a new empty one starts"
    );
    assert!(s.editing_text());
}

#[test]
fn at_a_fractional_scale_the_frame_has_device_pixels_and_input_stays_logical() {
    let mut s = session(); // 200x100 picture in a 200x100 area
    s.set_scale(1.5);
    let (w, h, _) = s.frame();
    assert_eq!((w, h), (300, 150));
    // The picture is shown at actual size, 200 device pixels wide in a 300 wide frame, so its left edge is at
    // device x 50 and top at 25. Logical (50,30)-(100,60) is device (75,45)-(150,90): picture (25,20)-(100,65).
    s.set_tool(Tool::Rect);
    drag(&mut s, (50.0, 30.0), (100.0, 60.0), NONE);
    let Shape::Rect { a, b } = s.doc.marks[0].shape.clone() else {
        panic!("{:?}", s.doc.marks)
    };
    assert_eq!((a.x, a.y, b.x, b.y), (25.0, 20.0, 100.0, 65.0));
}

#[test]
fn a_fitted_picture_keeps_a_margin_to_the_window_edge() {
    let mut s = session();
    s.fit_margin = 24.0;
    s.resize(200.0, 100.0);
    // 152 x 52 is free; the 200 x 100 picture is shrunk to the tighter 0.52, so it is 104 x 52 and starts at x 48.
    let (w, h, f) = s.frame();
    let at = |x: u32, y: u32| f[((y * w + x) * 4) as usize..][..3].to_vec();
    assert_eq!((w, h), (200, 100));
    assert_eq!(at(10, 50), s.background.to_vec());
    assert_eq!(at(100, 50), vec![255, 255, 255]);
    assert_eq!(at(100, 10), s.background.to_vec());
}
