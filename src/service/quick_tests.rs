//! The desktop and active window captures through the whole service, with made-up screens.

use super::tests::*;
use super::*;
use crate::settings::Settings;
use std::time::Duration;

const PAST_SAME_PRESS: Duration = Duration::from_millis(700);

fn two_screens() -> Setup {
    Setup {
        screens: Some(vec![("A", 4, 2, 1.0), ("B", 2, 2, 1.0)]),
        origins: vec![(0.0, 0.0), (4.0, 0.0)],
        ..Setup::default()
    }
}

#[test]
fn the_desktop_is_every_screen_in_one_picture_arranged_as_the_screens_are() {
    let r = rig(two_screens());
    let reply = r.service.handle(Request::Desktop { copy: false });
    assert_eq!(reply, Reply::Ok(format!("saved {SHOT} and copied")));
    let (w, h, color, pixels) = decode(&r.file(SHOT));
    assert_eq!((w, h, color), (6, 2, png::ColorType::Rgb));
    #[rustfmt::skip]
    let want = [
        // Row 0: screen A's x = 0..3, then screen B's x = 0..1.
        0, 100, 200,  1, 101, 201,  2, 102, 202,  3, 103, 203,  0, 100, 200,  1, 101, 201,
        // Row 1.
        10, 110, 210,  11, 111, 211,  12, 112, 212,  13, 113, 213,  10, 110, 210,  11, 111, 211,
    ];
    assert_eq!(pixels, want);
    assert_eq!(r.copies(), vec![r.file(SHOT)]);
}

#[test]
fn what_no_screen_covers_is_transparent() {
    let mut setup = two_screens();
    setup.origins = vec![(0.0, 0.0), (4.0, 1.0)];
    let r = rig(setup);
    r.service.handle(Request::Desktop { copy: false });
    let (w, h, color, pixels) = decode(&r.file(SHOT));
    assert_eq!((w, h, color), (6, 3, png::ColorType::Rgba));
    let at = |x: usize, y: usize| pixels[(y * 6 + x) * 4..][..4].to_vec();
    assert_eq!(at(0, 0), [0, 100, 200, 255]);
    assert_eq!(at(4, 0), [0, 0, 0, 0], "above screen B");
    assert_eq!(at(0, 2), [0, 0, 0, 0], "below screen A");
    assert_eq!(at(4, 1), [0, 100, 200, 255], "screen B's first pixel");
    assert_eq!(at(5, 2), [11, 111, 211, 255]);
}

#[test]
fn a_screen_with_a_smaller_scale_is_enlarged_so_sizes_match_what_the_user_sees() {
    // A: 4x4 pixels at scale 1 (logical 4x4). B: 10x5 pixels at scale 2.5 (logical 4x2), to its right.
    let r = rig(Setup {
        screens: Some(vec![("A", 4, 4, 1.0), ("B", 10, 5, 2.5)]),
        origins: vec![(0.0, 0.0), (4.0, 0.0)],
        ..Setup::default()
    });
    r.service.handle(Request::Desktop { copy: false });
    let (w, h, color, pixels) = decode(&r.file(SHOT));
    // The largest scale is 2.5: A becomes 10x10, B stays 10x5 at x = 10.
    assert_eq!((w, h, color), (20, 10, png::ColorType::Rgba));
    let at = |x: usize, y: usize| pixels[(y * 20 + x) * 4..][..4].to_vec();
    assert_eq!(at(19, 4), [49, 149, 249, 255], "B's last pixel, untouched");
    assert_eq!(at(10, 0), [0, 100, 200, 255], "B's first pixel");
    assert_eq!(at(10, 5), [0, 0, 0, 0], "below B");
    assert_eq!(at(0, 9)[3], 255, "A fills its enlarged slot");
}

#[test]
fn one_screen_is_the_same_picture_as_screen() {
    let r = rig(Setup::default());
    r.service.handle(Request::Desktop { copy: false });
    let (w, h, color, pixels) = decode(&r.file(SHOT));
    assert_eq!((w, h, color), (6, 4, png::ColorType::Rgb));
    assert_eq!(pixels, expected_rgb(0, 0, 6, 4));
}

#[test]
fn copy_puts_the_desktop_on_the_clipboard_and_saves_no_file() {
    let r = rig(two_screens());
    let reply = r.service.handle(Request::Desktop { copy: true });
    assert_eq!(reply, Reply::Ok("copied".into()));
    assert!(r.shots().is_empty());
    assert_eq!(r.copies().len(), 1);
}

#[test]
fn the_thumbnail_goes_on_the_screen_with_the_focused_window() {
    let mut setup = two_screens();
    setup.active = Some("B");
    let r = rig(setup);
    r.service.handle(Request::Desktop { copy: false });
    let seen = r.events.lock().unwrap().clone();
    assert!(
        seen.contains(&format!("add {SHOT} B 1 2x2")),
        "events: {seen:?}"
    );
}

#[test]
fn the_pointer_setting_is_passed_on_and_the_timer_is_not_waited_for() {
    let r = rig(Setup {
        settings: Some(Settings {
            show_pointer: true,
            timer: crate::settings::Timer::Secs10,
            ..Settings::default()
        }),
        ..Setup::default()
    });
    let begun = Instant::now();
    r.service.handle(Request::Desktop { copy: false });
    assert!(begun.elapsed() < Duration::from_secs(5));
    assert_eq!(*r.pointer_asked.lock().unwrap(), vec![true]);
}

#[test]
fn a_failed_capture_saves_nothing_and_says_so() {
    let r = rig(Setup {
        capture_error: Some(capture::Error::Refused),
        ..two_screens()
    });
    assert!(matches!(
        r.service.handle(Request::Desktop { copy: false }),
        Reply::Error(_)
    ));
    assert!(r.shots().is_empty());
    assert_eq!(r.notices().len(), 1);
}

#[test]
fn a_key_pressed_twice_quickly_takes_one_picture() {
    let r = rig(Setup::default());
    r.service.handle(Request::Desktop { copy: false });
    let second = r.service.handle(Request::Desktop { copy: false });
    assert!(matches!(second, Reply::Ok(t) if t.starts_with("ignored")));
    assert_eq!(r.shots(), vec![SHOT]);
}

#[test]
fn a_key_held_down_takes_one_picture_however_long() {
    let r = rig(Setup::default());
    // A repeat every 100 ms for 1.5 s: each is within the gap of the one before.
    for _ in 0..15 {
        r.service.handle(Request::Desktop { copy: false });
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(r.shots(), vec![SHOT]);
}

#[test]
fn a_press_after_the_gap_takes_another_picture() {
    let r = rig(Setup::default());
    r.service.handle(Request::Desktop { copy: false });
    std::thread::sleep(PAST_SAME_PRESS);
    r.service.handle(Request::Desktop { copy: false });
    assert_eq!(r.shots().len(), 2);
}

#[test]
fn the_desktop_and_the_window_key_share_one_gap() {
    let r = rig(Setup {
        window_on: Some("DP-1"),
        ..Setup::default()
    });
    r.service.handle(Request::Desktop { copy: false });
    let reply = r.service.handle(Request::ActiveWindow { copy: false });
    assert!(matches!(reply, Reply::Ok(t) if t.starts_with("ignored")));
    assert_eq!(r.shots().len(), 1);
}

#[test]
fn the_active_window_is_saved_with_transparent_corners() {
    let r = rig(Setup {
        window_on: Some("DP-1"),
        ..Setup::default()
    });
    let reply = r.service.handle(Request::ActiveWindow { copy: false });
    assert_eq!(reply, Reply::Ok(format!("saved {SHOT} and copied")));
    let (w, h, color, pixels) = decode(&r.file(SHOT));
    assert_eq!((w, h, color), (2, 2, png::ColorType::Rgba));
    assert_eq!(
        pixels,
        vec![255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 0, 0, 0, 0, 255, 255]
    );
    let seen = r.events.lock().unwrap().clone();
    assert!(
        // The screen's scale of 2, although the window's picture is at 1: the card is drawn at the screen's.
        seen.contains(&format!("add {SHOT} DP-1 2 6x4")),
        "events: {seen:?}"
    );
}

#[test]
fn copy_puts_the_window_on_the_clipboard_and_saves_no_file() {
    let r = rig(Setup {
        window_on: Some("DP-1"),
        ..Setup::default()
    });
    let reply = r.service.handle(Request::ActiveWindow { copy: true });
    assert_eq!(reply, Reply::Ok("copied".into()));
    assert!(r.shots().is_empty());
    assert_eq!(r.copies().len(), 1);
}

#[test]
fn with_no_focused_window_nothing_is_saved_and_a_notification_says_so() {
    let r = rig(Setup::default());
    let reply = r.service.handle(Request::ActiveWindow { copy: false });
    assert_eq!(reply, Reply::Error("no window has the focus".into()));
    assert!(r.shots().is_empty());
    assert!(r.copies().is_empty());
    assert_eq!(
        r.notices(),
        vec![(
            "Nothing to capture".to_owned(),
            "No window has the focus. Click a window, then press the key again.".to_owned()
        )]
    );
}

#[test]
fn a_desktop_with_one_screen_failing_saves_nothing() {
    let r = rig(Setup {
        failing: Some("B"),
        ..two_screens()
    });
    let reply = r.service.handle(Request::Desktop { copy: false });
    assert!(matches!(reply, Reply::Error(_)), "{reply:?}");
    assert!(
        r.shots().is_empty(),
        "a picture with a screen missing would pass for the desktop"
    );
    assert!(r.copies().is_empty());
}

#[test]
fn a_press_just_after_a_slow_capture_is_the_same_press() {
    let r = rig(Setup {
        slow: Duration::from_millis(700),
        ..Setup::default()
    });
    r.service.handle(Request::Desktop { copy: false });
    // The key was held through the capture: the next repeat comes right after it.
    let second = r.service.handle(Request::Desktop { copy: false });
    assert!(matches!(second, Reply::Ok(t) if t.starts_with("ignored")));
    assert_eq!(r.shots().len(), 1);
}
