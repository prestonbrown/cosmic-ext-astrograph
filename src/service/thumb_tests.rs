//! What the service asks of the thumbnails, and when.

use super::tests::*;
use super::*;
use crate::geometry::Rect;
use crate::settings::SaveTo;
use std::time::Duration;

fn events(r: &Rig) -> Vec<String> {
    r.events.lock().unwrap().clone()
}

/// The job runs `show` after it frees the phase, so wait for the last event.
fn wait_for(r: &Rig, last: &str) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let e = events(r);
        if e.last().is_some_and(|l| l == last) {
            return e;
        }
        assert!(Instant::now() < deadline, "never saw {last:?}: {e:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn add(screen: &str, scale: &str, size: &str) -> String {
    format!("add {SHOT} {screen} {scale} {size}")
}

#[test]
fn a_screen_capture_hides_the_thumbnails_first_and_adds_one_for_the_saved_file() {
    let r = rig(Setup::default());
    r.service.handle(Request::Screen(None));
    assert_eq!(
        wait_for(&r, "show"),
        vec!["hide", "capture", &add("DP-1", "1", "6x4"), "show"]
    );
}

#[test]
fn a_selection_hides_the_thumbnails_before_it_opens() {
    let sel = selector_with(vec![Ok(region(
        0,
        Rect::new(0.0, 0.0, 3.0, 2.0),
        false,
        vec![screen("DP-1", 12, 8, 2.0)],
    ))]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Region);
    assert_eq!(
        wait_for(&r, "show"),
        vec!["hide", "select", &add("DP-1", "2", "6x4"), "show"]
    );
}

#[test]
fn the_thumbnail_goes_to_the_screen_that_was_captured() {
    let sel = selector_with(vec![Ok(Selected {
        outcome: Outcome::Screen {
            screen: 1,
            copy_only: false,
        },
        screens: vec![screen("A", 6, 4, 1.0), screen("B", 30, 20, 1.5)],
        window: None,
    })]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Region);
    assert_eq!(
        wait_for(&r, "show"),
        vec!["hide", "select", &add("B", "1.5", "20x13"), "show"]
    );
}

#[test]
fn a_window_capture_gets_a_thumbnail_on_its_screen() {
    let sel = selector_with(vec![Ok(Selected {
        outcome: Outcome::Window {
            id: 1,
            screen: 1,
            rect: Rect::new(0.0, 0.0, 2.0, 2.0),
            copy_only: false,
        },
        screens: vec![screen("A", 6, 4, 1.0), screen("B", 8, 6, 2.0)],
        window: Some(picture(6, 4)),
    })]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Window);
    assert_eq!(
        wait_for(&r, "show"),
        vec!["hide", "select", &add("B", "2", "4x3"), "show"]
    );
}

#[test]
fn a_canceled_selection_brings_the_thumbnails_back_and_adds_none() {
    let sel = selector_with(vec![Ok(Selected {
        outcome: Outcome::Cancel,
        screens: vec![screen("DP-1", 6, 4, 1.0)],
        window: None,
    })]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Region);
    assert_eq!(wait_for(&r, "show"), vec!["hide", "select", "show"]);
}

#[test]
fn a_copy_only_capture_has_no_file_and_so_no_thumbnail() {
    let sel = selector_with(vec![Ok(region(
        0,
        Rect::new(1.0, 1.0, 2.0, 2.0),
        true,
        vec![screen("DP-1", 6, 4, 1.0)],
    ))]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Region);
    assert_eq!(wait_for(&r, "show"), vec!["hide", "select", "show"]);
}

#[test]
fn clipboard_only_saving_has_no_thumbnail() {
    let r = rig(Setup {
        settings: Some(Settings {
            save_to: SaveTo::Clipboard,
            ..Settings::default()
        }),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(None));
    assert_eq!(wait_for(&r, "show"), vec!["hide", "capture", "show"]);
}

#[test]
fn the_setting_turns_thumbnails_off_but_the_hiding_stays() {
    let r = rig(Setup {
        settings: Some(Settings {
            show_thumbnail: false,
            show_magnifier: false,
            copy_to_clipboard: true,
            shutter_sound: true,
            ..Settings::default()
        }),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(None));
    assert_eq!(wait_for(&r, "show"), vec!["hide", "capture", "show"]);
    assert_eq!(r.shots().len(), 1, "the file is still saved");
}

#[test]
fn a_failed_capture_brings_the_thumbnails_back() {
    let r = rig(Setup {
        capture_error: Some(capture::Error::Refused),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(None));
    assert_eq!(wait_for(&r, "show"), vec!["hide", "capture", "show"]);
}
