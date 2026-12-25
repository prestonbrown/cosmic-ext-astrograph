use super::*;
use crate::capture::{PixelFormat, Transform};
use crate::geometry::Rect;
use crate::notify::Recorder;
use crate::settings::SaveTo;
use crate::thumb::{NewShot, Thumbnails};
use chrono::NaiveDate;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::sync::Condvar;
use std::time::Duration;

fn fixed_time() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 18)
        .unwrap()
        .and_hms_opt(20, 42, 10)
        .unwrap()
}

/// The upright pixel at (x, y) of the test screens: (10y + x, 100 + 10y + x, 200 + 10y + x).
fn pixel(x: u32, y: u32) -> [u8; 3] {
    [
        (10 * y + x) as u8,
        (100 + 10 * y + x) as u8,
        (200 + 10 * y + x) as u8,
    ]
}

/// An Xrgb8888 picture (bytes B, G, R, unused) holding `pixel`.
pub(crate) fn picture(w: u32, h: u32) -> Picture {
    let mut bytes = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = pixel(x, y);
            bytes.extend_from_slice(&[b, g, r, 255]);
        }
    }
    Picture::from_bytes(
        &bytes,
        w,
        h,
        w * 4,
        PixelFormat::Xrgb8888,
        Transform::Normal,
    )
    .unwrap()
}

pub(crate) fn screen(name: &str, w: u32, h: u32, scale: f64) -> capture::Screen {
    capture::Screen {
        name: name.into(),
        picture: picture(w, h),
        logical: Rect::new(0.0, 0.0, w as f64 / scale, h as f64 / scale),
        scale,
    }
}

/// An Argb8888 window picture, 2 x 2: red, half green, clear, blue (straight alpha stored premultiplied).
pub(crate) fn window_picture() -> Picture {
    // Premultiplied: half-transparent green (0, 255, 0, 128) is stored as (0, 128, 0, 128).
    let px: [[u8; 4]; 4] = [
        [0, 0, 255, 255],
        [0, 128, 0, 128],
        [0, 0, 0, 0],
        [255, 0, 0, 255],
    ];
    let bytes: Vec<u8> = px.iter().flatten().copied().collect();
    Picture::from_bytes(&bytes, 2, 2, 8, PixelFormat::Argb8888, Transform::Normal).unwrap()
}

pub(crate) struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
}

impl Gate {
    fn new() -> Arc<Gate> {
        Arc::new(Gate {
            open: Mutex::new(false),
            cv: Condvar::new(),
        })
    }
    fn wait(&self) {
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.cv.wait(open).unwrap();
        }
    }
    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

/// What the service did, in order, as words: `hide`, `capture`, `select`, `add FILE SCREEN SCALE`, `show`.
pub(crate) type Events = Arc<Mutex<Vec<String>>>;

pub(crate) struct FakeThumbs(pub(crate) Events);

impl Thumbnails for FakeThumbs {
    fn add(&self, shot: NewShot) {
        let name = shot
            .file
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        self.0.lock().unwrap().push(format!(
            "add {name} {} {} {}x{}",
            shot.screen, shot.scale, shot.logical.0, shot.logical.1
        ));
    }
    fn hide(&self) {
        self.0.lock().unwrap().push("hide".into());
    }
    fn show(&self) {
        self.0.lock().unwrap().push("show".into());
    }
}

struct FakeScreens {
    events: Events,
    screens: Vec<(&'static str, u32, u32, f64)>,
    active: Option<&'static str>,
    last_active: Option<&'static str>,
    panic_once: bool,
    fail: Option<capture::Error>,
    gate: Option<Arc<Gate>>,
    pointer_asked: Arc<Mutex<Vec<bool>>>,
    origins: Vec<(f64, f64)>,
    /// The screen of the focused window, whose picture is `window_picture()`.
    window_on: Option<&'static str>,
    failing: Option<&'static str>,
    slow: Duration,
}

impl ScreenSource for FakeScreens {
    fn screens(&mut self, pointer: bool) -> Result<Vec<ScreenResult>, capture::Error> {
        self.pointer_asked.lock().unwrap().push(pointer);
        self.events.lock().unwrap().push("capture".into());
        if std::mem::take(&mut self.panic_once) {
            panic!("scripted panic");
        }
        if let Some(g) = &self.gate {
            g.wait();
        }
        std::thread::sleep(self.slow);
        if let Some(e) = self.fail.clone() {
            return Err(e);
        }
        Ok(self
            .screens
            .iter()
            .enumerate()
            .map(|(i, (n, w, h, s))| {
                let mut one = screen(n, *w, *h, *s);
                let (x, y) = self.origins.get(i).copied().unwrap_or((0.0, 0.0));
                one.logical.x = x;
                one.logical.y = y;
                if self.failing == Some(*n) {
                    return (n.to_string(), Err(capture::Error::Refused));
                }
                (n.to_string(), Ok(one))
            })
            .collect())
    }
    fn active_window(
        &mut self,
        pointer: bool,
    ) -> Result<Option<capture::ActiveWindow>, capture::Error> {
        self.pointer_asked.lock().unwrap().push(pointer);
        self.events.lock().unwrap().push("capture window".into());
        if let Some(e) = self.fail.clone() {
            return Err(e);
        }
        Ok(self.window_on.map(|on| capture::ActiveWindow {
            info: capture::WindowInfo {
                id: capture::WindowId("w".into()),
                screen: on.into(),
                rect: Rect::new(10.0, 10.0, 2.0, 2.0),
                active: true,
            },
            picture: window_picture(),
            screen: Rect::new(0.0, 0.0, 6.0, 4.0),
            scale: 1.0,
            screen_scale: 2.0,
        }))
    }
    fn active_screens(&mut self) -> capture::ActiveScreens {
        hints(self.active, self.last_active)
    }
}

#[derive(Default)]
struct FakeClipboard {
    got: Mutex<Vec<Vec<u8>>>,
    texts: Mutex<Vec<Vec<u8>>>,
    fail: bool,
}

impl ClipboardSink for FakeClipboard {
    fn set_png(&self, png: Arc<Vec<u8>>) -> Result<(), String> {
        if self.fail {
            return Err("no clipboard".into());
        }
        self.got.lock().unwrap().push(png.to_vec());
        Ok(())
    }

    fn set_text(&self, text: Arc<Vec<u8>>) -> Result<(), String> {
        if self.fail {
            return Err("no clipboard".into());
        }
        self.texts.lock().unwrap().push(text.to_vec());
        Ok(())
    }
}

/// Returns scripted selections, or waits for an abort and returns a cancel.
#[derive(Default)]
pub(crate) struct FakeSelector {
    events: Events,
    script: Mutex<VecDeque<Result<Selected, SelectError>>>,
    wait_for_abort: bool,
    aborted: Mutex<bool>,
    cv: Condvar,
    aborts: Mutex<u32>,
    started: Mutex<u32>,
    modes: Mutex<Vec<Mode>>,
}

impl Selector for FakeSelector {
    fn select(&self, mode: Mode, _: &Settings) -> Result<Selected, SelectError> {
        *self.started.lock().unwrap() += 1;
        self.events.lock().unwrap().push("select".into());
        self.modes.lock().unwrap().push(mode);
        if self.wait_for_abort {
            let mut aborted = self.aborted.lock().unwrap();
            while !*aborted {
                aborted = self.cv.wait(aborted).unwrap();
            }
            *aborted = false;
            return Ok(Selected {
                outcome: Outcome::Cancel,
                screens: vec![],
                window: None,
            });
        }
        self.script.lock().unwrap().pop_front().expect("scripted")
    }
    fn abort(&self) {
        *self.aborts.lock().unwrap() += 1;
        *self.aborted.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

/// Counts shutter sounds.
#[derive(Default)]
pub(crate) struct Clicks(std::sync::atomic::AtomicUsize);

impl crate::sound::Shutter for Clicks {
    fn click(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

pub(crate) struct Rig {
    pub(crate) service: Service,
    dir: tempfile::TempDir,
    clipboard: Arc<FakeClipboard>,
    notices: Arc<Recorder>,
    shutter: Arc<Clicks>,
    selector: Option<Arc<FakeSelector>>,
    pub(crate) pointer_asked: Arc<Mutex<Vec<bool>>>,
    pub(crate) events: Events,
}

#[derive(Default)]
pub(crate) struct Setup {
    pub(crate) screens: Option<Vec<(&'static str, u32, u32, f64)>>,
    pub(crate) active: Option<&'static str>,
    pub(crate) last_active: Option<&'static str>,
    pub(crate) screens_panic_once: bool,
    pub(crate) capture_error: Option<capture::Error>,
    pub(crate) gate: Option<Arc<Gate>>,
    pub(crate) selector: Option<FakeSelector>,
    pub(crate) clipboard_fails: bool,
    pub(crate) settings: Option<Settings>,
    pub(crate) origins: Vec<(f64, f64)>,
    pub(crate) window_on: Option<&'static str>,
    /// The screen whose capture fails while the others succeed.
    pub(crate) failing: Option<&'static str>,
    /// How long a capture of the screens takes.
    pub(crate) slow: Duration,
}

impl Rig {
    /// Every picture the clipboard was given, in order.
    pub(crate) fn clipboard_got(&self) -> Vec<Vec<u8>> {
        self.clipboard.got.lock().unwrap().clone()
    }

    /// Every text the clipboard was given, in order.
    pub(crate) fn clipboard_texts(&self) -> Vec<Vec<u8>> {
        self.clipboard.texts.lock().unwrap().clone()
    }
}

pub(crate) fn rig(setup: Setup) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let clipboard = Arc::new(FakeClipboard {
        fail: setup.clipboard_fails,
        ..FakeClipboard::default()
    });
    let notices = Arc::new(Recorder::default());
    let shutter = Arc::new(Clicks::default());
    let events = Events::default();
    let selector = setup.selector.map(|mut s| {
        s.events = events.clone();
        Arc::new(s)
    });
    let pointer_asked = Arc::new(Mutex::new(Vec::new()));
    let dirs = Dirs {
        home: dir.path().join("home"),
        config_home: dir.path().join("config"),
    };
    let settings_path = Deps::default_settings_path(&dirs);
    let mut settings = setup.settings.unwrap_or_default();
    if settings.save_to == SaveTo::Screenshots {
        settings.save_to = SaveTo::Folder(dir.path().join("shots"));
    }
    settings.save(&settings_path).unwrap();
    let service = Service::new(Deps {
        selector: selector.clone().map(|s| s as Arc<dyn Selector>),
        screens: Box::new(FakeScreens {
            events: events.clone(),
            screens: setup.screens.unwrap_or_else(|| vec![("DP-1", 6, 4, 1.0)]),
            active: setup.active,
            last_active: setup.last_active,
            panic_once: setup.screens_panic_once,
            fail: setup.capture_error,
            gate: setup.gate,
            pointer_asked: pointer_asked.clone(),
            origins: setup.origins,
            window_on: setup.window_on,
            failing: setup.failing,
            slow: setup.slow,
        }),
        clipboard: clipboard.clone(),
        notifier: notices.clone(),
        shutter: shutter.clone(),
        thumbs: Arc::new(FakeThumbs(events.clone())),
        dirs,
        settings_path,
        clock: fixed_time,
    });
    Rig {
        service,
        dir,
        clipboard,
        notices,
        shutter,
        selector,
        pointer_asked,
        events,
    }
}

impl Rig {
    pub(crate) fn shots(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.dir.path().join("shots"))
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    pub(crate) fn file(&self, name: &str) -> Vec<u8> {
        fs::read(self.dir.path().join("shots").join(name)).unwrap()
    }

    pub(crate) fn notices(&self) -> Vec<(String, String)> {
        self.notices.0.lock().unwrap().clone()
    }

    pub(crate) fn copies(&self) -> Vec<Vec<u8>> {
        self.clipboard.got.lock().unwrap().clone()
    }

    /// How many shutter sounds were played.
    pub(crate) fn clicks(&self) -> usize {
        self.shutter.0.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn wait_idle(&self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.service.handle(Request::Status) != Reply::Ok("idle".into()) {
            assert!(Instant::now() < deadline, "the service never went idle");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

pub(crate) fn decode(png_bytes: &[u8]) -> (u32, u32, png::ColorType, Vec<u8>) {
    let mut reader = png::Decoder::new(io::Cursor::new(png_bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, info.color_type, buf)
}

pub(crate) fn expected_rgb(x0: u32, y0: u32, w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            out.extend_from_slice(&pixel(x, y));
        }
    }
    out
}

pub(crate) const SHOT: &str = "Screenshot 2026-12-18 at 20.42.10.png";

#[test]
fn a_screen_capture_saves_the_exact_pixels_and_copies_the_same_bytes() {
    let r = rig(Setup::default());
    let reply = r.service.handle(Request::Screen(None));
    assert_eq!(reply, Reply::Ok(format!("saved {SHOT} and copied")));
    assert_eq!(r.shots(), vec![SHOT]);
    let file = r.file(SHOT);
    assert_eq!(
        decode(&file),
        (6, 4, png::ColorType::Rgb, expected_rgb(0, 0, 6, 4))
    );
    assert_eq!(r.copies(), vec![file]);
    assert!(r.notices().is_empty(), "nothing is shown on success");
}

#[test]
fn two_captures_in_one_second_get_two_names() {
    let r = rig(Setup::default());
    r.service.handle(Request::Screen(None));
    r.service.handle(Request::Screen(None));
    assert_eq!(
        r.shots(),
        vec![
            "Screenshot 2026-12-18 at 20.42.10 (2).png".to_owned(),
            SHOT.to_owned()
        ]
    );
}

#[test]
fn the_screen_with_the_active_window_is_chosen_when_none_is_named() {
    let r = rig(Setup {
        screens: Some(vec![("A", 6, 4, 1.0), ("B", 3, 2, 1.0)]),
        active: Some("B"),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(None));
    assert_eq!(decode(&r.file(SHOT)).0, 3);
}

#[test]
fn a_named_screen_is_chosen_over_the_active_one() {
    let r = rig(Setup {
        screens: Some(vec![("A", 6, 4, 1.0), ("B", 3, 2, 1.0)]),
        active: Some("B"),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(Some("A".into())));
    assert_eq!(decode(&r.file(SHOT)).0, 6);
}

#[test]
fn without_a_hint_the_first_screen_is_taken() {
    let r = rig(Setup {
        screens: Some(vec![("A", 6, 4, 1.0), ("B", 3, 2, 1.0)]),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(None));
    assert_eq!(decode(&r.file(SHOT)).0, 6);
}

#[test]
fn an_unknown_screen_name_lists_the_real_ones_and_notifies() {
    let r = rig(Setup {
        screens: Some(vec![("A", 6, 4, 1.0), ("B", 3, 2, 1.0)]),
        ..Setup::default()
    });
    let reply = r.service.handle(Request::Screen(Some("C".into())));
    assert_eq!(
        reply,
        Reply::Error("no screen is named C; the screens are A, B".into())
    );
    assert!(r.shots().is_empty());
    assert_eq!(r.notices().len(), 1);
}

#[test]
fn the_pointer_setting_reaches_the_capture() {
    let r = rig(Setup {
        settings: Some(Settings {
            show_pointer: true,
            ..Settings::default()
        }),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(None));
    assert_eq!(*r.pointer_asked.lock().unwrap(), vec![true]);
}

#[test]
fn a_refused_capture_notifies_with_a_plain_sentence_and_saves_nothing() {
    let r = rig(Setup {
        capture_error: Some(capture::Error::Refused),
        ..Setup::default()
    });
    let reply = r.service.handle(Request::Screen(None));
    assert_eq!(
        reply,
        Reply::Error(
            "The compositor refused to share the screen. Run Astrograph outside a sandbox.".into()
        )
    );
    assert_eq!(
        r.notices(),
        vec![(
            "Could not take the screenshot".to_owned(),
            "The compositor refused to share the screen. Run Astrograph outside a sandbox."
                .to_owned()
        )]
    );
    assert!(r.shots().is_empty());
    assert!(r.copies().is_empty());
    r.wait_idle();
}

#[test]
fn a_missing_compositor_feature_is_named_in_the_notification() {
    let r = rig(Setup {
        capture_error: Some(capture::Error::MissingProtocol("ext-image-copy-capture")),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(None));
    assert_eq!(
        r.notices()[0].1,
        "The compositor does not offer ext-image-copy-capture, which screenshots need. Update COSMIC, then try again."
    );
}

#[test]
fn a_folder_that_cannot_be_written_still_copies_and_reports() {
    let r = rig(Setup::default());
    // A file where the folder should be.
    fs::write(r.dir.path().join("shots"), b"in the way").unwrap();
    let reply = r.service.handle(Request::Screen(None));
    let Reply::Error(text) = reply else {
        panic!("expected an error reply")
    };
    assert!(
        text.starts_with("Could not save the screenshot: "),
        "{text}"
    );
    assert!(
        text.contains("It is on the clipboard. Pick another folder under Options."),
        "{text}"
    );
    assert_eq!(r.copies().len(), 1);
    assert_eq!(decode(&r.copies()[0]).3, expected_rgb(0, 0, 6, 4));
    assert_eq!(r.notices().len(), 1);
    assert_eq!(fs::read(r.dir.path().join("shots")).unwrap(), b"in the way");
}

#[test]
fn a_missing_folder_is_created() {
    let r = rig(Setup::default());
    assert!(!r.dir.path().join("shots").exists());
    r.service.handle(Request::Screen(None));
    assert_eq!(r.shots(), vec![SHOT]);
}

#[test]
fn failing_to_save_and_to_copy_says_the_picture_was_lost() {
    let r = rig(Setup {
        clipboard_fails: true,
        ..Setup::default()
    });
    fs::write(r.dir.path().join("shots"), b"x").unwrap();
    let Reply::Error(text) = r.service.handle(Request::Screen(None)) else {
        panic!("expected an error reply")
    };
    assert!(text.contains("Could not save"), "{text}");
    assert!(text.contains("Could not copy"), "{text}");
    assert!(
        text.contains("The picture was lost. Take it again."),
        "{text}"
    );
    assert_eq!(r.notices().len(), 1);
}

#[test]
fn a_failed_copy_after_a_good_save_names_the_saved_file_as_safe() {
    let r = rig(Setup {
        clipboard_fails: true,
        ..Setup::default()
    });
    let Reply::Error(text) = r.service.handle(Request::Screen(None)) else {
        panic!("expected an error reply")
    };
    assert_eq!(
        text,
        "Could not copy the screenshot to the clipboard. It is saved in the folder."
    );
    assert_eq!(r.shots(), vec![SHOT]);
}

#[test]
fn with_copying_turned_off_the_clipboard_is_left_alone() {
    let r = rig(Setup {
        settings: Some(Settings {
            copy_to_clipboard: false,
            ..Settings::default()
        }),
        ..Setup::default()
    });
    let reply = r.service.handle(Request::Screen(None));
    assert_eq!(reply, Reply::Ok(format!("saved {SHOT}")));
    assert!(r.copies().is_empty());
}

#[test]
fn clipboard_only_saves_no_file_even_with_copying_turned_off() {
    let r = rig(Setup {
        settings: Some(Settings {
            save_to: SaveTo::Clipboard,
            copy_to_clipboard: false,
            ..Settings::default()
        }),
        ..Setup::default()
    });
    assert_eq!(
        r.service.handle(Request::Screen(None)),
        Reply::Ok("copied".into())
    );
    assert!(r.shots().is_empty());
    assert_eq!(decode(&r.copies()[0]).3, expected_rgb(0, 0, 6, 4));
}

pub(crate) fn region(
    screen: usize,
    rect: Rect,
    copy_only: bool,
    screens: Vec<capture::Screen>,
) -> Selected {
    Selected {
        outcome: Outcome::Region {
            screen,
            rect,
            copy_only,
        },
        screens,
        window: None,
    }
}

pub(crate) fn selector_with(items: Vec<Result<Selected, SelectError>>) -> FakeSelector {
    FakeSelector {
        script: Mutex::new(items.into()),
        ..FakeSelector::default()
    }
}

#[test]
fn a_region_is_cropped_to_its_pixels_and_saved() {
    // Scale 1.5 on a 12 x 6 picture: logical (2, 1, 4, 2) is pixels (3, 1.5 -> 1, 6, 3 -> 3 rows from 1 to 4.5 -> 5).
    // Left 2 * 1.5 = 3, top 1.5 rounds down to 1; right 6 * 1.5 = 9, bottom 3 * 1.5 = 4.5 rounds up to 5.
    let sel = selector_with(vec![Ok(region(
        0,
        Rect::new(2.0, 1.0, 4.0, 2.0),
        false,
        vec![screen("DP-1", 12, 6, 1.5)],
    ))]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    assert_eq!(
        r.service.handle(Request::Region),
        Reply::Ok("selecting".into())
    );
    r.wait_idle();
    let file = r.file(SHOT);
    assert_eq!(
        decode(&file),
        (6, 4, png::ColorType::Rgb, expected_rgb(3, 1, 6, 4))
    );
    assert_eq!(r.copies(), vec![file]);
    assert_eq!(
        *r.selector.as_ref().unwrap().modes.lock().unwrap(),
        vec![Mode::Region]
    );
}

#[test]
fn a_copy_only_region_saves_no_file() {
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
    r.wait_idle();
    assert!(r.shots().is_empty());
    assert_eq!(decode(&r.copies()[0]).3, expected_rgb(1, 1, 2, 2));
}

#[test]
fn a_whole_screen_outcome_takes_the_screen_it_names() {
    let sel = selector_with(vec![Ok(Selected {
        outcome: Outcome::Screen {
            screen: 1,
            copy_only: false,
        },
        screens: vec![screen("A", 6, 4, 1.0), screen("B", 3, 2, 1.0)],
        window: None,
    })]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Region);
    r.wait_idle();
    assert_eq!(decode(&r.file(SHOT)).3, expected_rgb(0, 0, 3, 2));
}

#[test]
fn a_window_with_alpha_is_saved_as_rgba_with_straight_alpha() {
    let sel = selector_with(vec![Ok(Selected {
        outcome: Outcome::Window {
            id: 1,
            screen: 0,
            rect: Rect::new(0.0, 0.0, 2.0, 2.0),
            copy_only: false,
        },
        screens: vec![],
        window: Some(window_picture()),
    })]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Window);
    r.wait_idle();
    let (w, h, color, pixels) = decode(&r.file(SHOT));
    assert_eq!((w, h, color), (2, 2, png::ColorType::Rgba));
    assert_eq!(
        pixels,
        vec![255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 0, 0, 0, 0, 255, 255]
    );
    assert_eq!(r.copies().len(), 1);
    assert_eq!(
        *r.selector.as_ref().unwrap().modes.lock().unwrap(),
        vec![Mode::Window]
    );
}

#[test]
fn a_window_without_alpha_is_saved_as_rgb() {
    let sel = selector_with(vec![Ok(Selected {
        outcome: Outcome::Window {
            id: 1,
            screen: 0,
            rect: Rect::new(0.0, 0.0, 6.0, 4.0),
            copy_only: false,
        },
        screens: vec![],
        window: Some(picture(6, 4)),
    })]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Window);
    r.wait_idle();
    let (_, _, color, pixels) = decode(&r.file(SHOT));
    assert_eq!(color, png::ColorType::Rgb);
    assert_eq!(pixels, expected_rgb(0, 0, 6, 4));
}

#[test]
fn a_cancel_outcome_saves_and_copies_nothing() {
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
    r.wait_idle();
    assert!(r.shots().is_empty());
    assert!(r.copies().is_empty());
    assert!(r.notices().is_empty());
}

#[test]
fn region_and_window_say_so_when_there_is_no_selection_screen() {
    let r = rig(Setup::default());
    for req in [Request::Region, Request::Window] {
        assert_eq!(
            r.service.handle(req),
            Reply::Error("not available in this build".into())
        );
    }
    assert_eq!(r.service.handle(Request::Status), Reply::Ok("idle".into()));
}

#[test]
fn the_same_request_again_closes_an_open_selection() {
    let sel = FakeSelector {
        wait_for_abort: true,
        ..FakeSelector::default()
    };
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    assert_eq!(
        r.service.handle(Request::Region),
        Reply::Ok("selecting".into())
    );
    assert_eq!(
        r.service.handle(Request::Status),
        Reply::Ok("selecting".into())
    );
    assert_eq!(
        r.service.handle(Request::Region),
        Reply::Ok("canceled".into())
    );
    r.wait_idle();
    let sel = r.selector.as_ref().unwrap();
    assert_eq!(*sel.aborts.lock().unwrap(), 1);
    assert_eq!(*sel.started.lock().unwrap(), 1);
    assert!(r.shots().is_empty());
}

#[test]
fn window_and_screen_requests_also_close_an_open_selection() {
    let sel = FakeSelector {
        wait_for_abort: true,
        ..FakeSelector::default()
    };
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    for req in [Request::Window, Request::Screen(None)] {
        r.service.handle(Request::Region);
        assert_eq!(r.service.handle(req), Reply::Ok("canceled".into()));
        r.wait_idle();
    }
    assert!(r.shots().is_empty(), "closing is not a capture");
}

#[test]
fn cancel_closes_an_open_selection_and_is_harmless_when_idle() {
    let sel = FakeSelector {
        wait_for_abort: true,
        ..FakeSelector::default()
    };
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    assert_eq!(
        r.service.handle(Request::Cancel),
        Reply::Ok("nothing to cancel".into())
    );
    r.service.handle(Request::Region);
    assert_eq!(
        r.service.handle(Request::Cancel),
        Reply::Ok("canceled".into())
    );
    r.wait_idle();
    assert_eq!(*r.selector.as_ref().unwrap().aborts.lock().unwrap(), 1);
}

#[test]
fn a_request_during_a_capture_is_refused_as_busy() {
    let gate = Gate::new();
    let r = rig(Setup {
        gate: Some(gate.clone()),
        ..Setup::default()
    });
    let service = r.service.clone();
    let first = std::thread::spawn(move || service.handle(Request::Screen(None)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while r.service.handle(Request::Status) != Reply::Ok("working".into()) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        r.service.handle(Request::Screen(None)),
        Reply::Error("busy with another capture".into())
    );
    // Cancel does not reach a capture that is not a selection.
    assert_eq!(
        r.service.handle(Request::Cancel),
        Reply::Ok("nothing to cancel".into())
    );
    gate.open();
    assert!(matches!(first.join().unwrap(), Reply::Ok(_)));
    assert_eq!(r.shots(), vec![SHOT]);
}

#[test]
fn a_failed_selection_notifies_and_the_service_keeps_working() {
    let sel = selector_with(vec![
        Err(SelectError::Capture(capture::Error::Refused)),
        Err(SelectError::Failed("window system said no".into())),
    ]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Region);
    r.wait_idle();
    r.service.handle(Request::Region);
    r.wait_idle();
    let n = r.notices();
    assert_eq!(n.len(), 2);
    assert_eq!(
        n[0].1,
        "The compositor refused to share the screen. Run Astrograph outside a sandbox."
    );
    assert_eq!(
        n[1].1,
        "The selection screen failed to open. Press the key again."
    );
    assert!(
        !n[1].1.contains("window system"),
        "internals stay in the log"
    );
    assert_eq!(
        r.service.handle(Request::Screen(None)),
        Reply::Ok(format!("saved {SHOT} and copied"))
    );
}

#[test]
fn the_service_reports_its_version_even_while_busy() {
    let r = rig(Setup::default());
    assert_eq!(
        r.service.handle(Request::Version),
        Reply::Ok(VERSION.into())
    );
}

#[test]
fn a_panic_during_a_selection_does_not_leave_the_service_busy() {
    // An empty script makes the fake selector panic.
    let r = rig(Setup {
        selector: Some(selector_with(vec![])),
        ..Setup::default()
    });
    r.service.handle(Request::Region);
    r.wait_idle();
    assert_eq!(
        r.service.handle(Request::Screen(None)),
        Reply::Ok(format!("saved {SHOT} and copied"))
    );
}

#[test]
fn a_panic_during_a_screen_capture_answers_with_an_error_and_frees_the_service() {
    let r = rig(Setup {
        screens_panic_once: true,
        ..Setup::default()
    });
    assert!(matches!(
        r.service.handle(Request::Screen(None)),
        Reply::Error(_)
    ));
    assert_eq!(r.service.handle(Request::Status), Reply::Ok("idle".into()));
    assert_eq!(
        r.service.handle(Request::Screen(None)),
        Reply::Ok(format!("saved {SHOT} and copied"))
    );
}

#[test]
fn an_outcome_that_names_a_missing_screen_is_reported_not_dropped_silently() {
    let sel = selector_with(vec![Ok(region(
        3,
        Rect::new(0.0, 0.0, 1.0, 1.0),
        false,
        vec![screen("DP-1", 6, 4, 1.0)],
    ))]);
    let r = rig(Setup {
        selector: Some(sel),
        ..Setup::default()
    });
    r.service.handle(Request::Region);
    r.wait_idle();
    assert_eq!(r.notices().len(), 1);
}

#[test]
fn settings_changed_on_disk_apply_to_the_next_capture() {
    let r = rig(Setup::default());
    r.service.handle(Request::Screen(None));
    let path = r
        .dir
        .path()
        .join("config/cosmic-ext-astrograph/settings.ron");
    let mut s = Settings::load(&path).settings;
    s.copy_to_clipboard = false;
    s.save(&path).unwrap();
    r.service.handle(Request::Screen(None));
    assert_eq!(r.copies().len(), 1, "the second capture was not copied");
    assert_eq!(r.shots().len(), 2);
}

fn named(n: &str, ok: bool) -> ScreenResult {
    (
        n.to_owned(),
        if ok {
            Ok(screen(n, 2, 2, 1.0))
        } else {
            Err(capture::Error::ScreenNotReady)
        },
    )
}

fn hints(active: Option<&str>, last: Option<&str>) -> capture::ActiveScreens {
    capture::ActiveScreens {
        active: active.map(str::to_owned),
        last: last.map(str::to_owned),
    }
}

fn picked(
    all: Vec<ScreenResult>,
    name: Option<&str>,
    pointer: Option<&str>,
    active: capture::ActiveScreens,
) -> (String, Rule) {
    let (screen, rule) = pick_screen(all, name, pointer, &active).unwrap();
    (screen.name, rule)
}

#[test]
fn pointer_beats_active_beats_last_active_beats_first() {
    let all = || vec![named("A", true), named("B", true), named("C", true)];
    let got = |name, pointer, active| picked(all(), name, pointer, active);
    assert_eq!(
        got(None, Some("C"), hints(Some("B"), Some("A"))),
        ("C".into(), Rule::Pointer)
    );
    assert_eq!(
        got(None, None, hints(Some("B"), Some("C"))),
        ("B".into(), Rule::ActiveWindow)
    );
    assert_eq!(
        got(None, None, hints(None, Some("C"))),
        ("C".into(), Rule::LastActiveWindow)
    );
    assert_eq!(
        got(None, None, hints(None, None)),
        ("A".into(), Rule::FirstScreen)
    );
    assert_eq!(
        got(Some("B"), Some("C"), hints(Some("A"), Some("A"))),
        ("B".into(), Rule::Named)
    );
}

#[test]
fn a_hint_naming_no_screen_falls_through() {
    let all = vec![named("A", true), named("B", true)];
    assert_eq!(
        picked(all, None, Some("Z"), hints(Some("Y"), Some("B"))),
        ("B".into(), Rule::LastActiveWindow)
    );
}

#[test]
fn the_first_screen_that_captured_wins_over_one_that_failed() {
    let all = vec![named("A", false), named("B", true)];
    assert_eq!(picked(all, None, None, hints(None, None)).0, "B");
}

#[test]
fn a_named_screen_that_failed_reports_its_failure() {
    let all = vec![named("A", false), named("B", true)];
    assert_eq!(
        pick_screen(all, Some("A"), None, &hints(None, None)).unwrap_err(),
        "A: The screen was not ready. Try again."
    );
}

#[test]
fn no_screens_is_an_error() {
    assert_eq!(
        pick_screen(vec![], None, None, &hints(None, None)).unwrap_err(),
        "no screens"
    );
}

#[test]
fn each_kind_of_picture_makes_one_shutter_sound() {
    let shots = vec![
        Ok(region(
            0,
            Rect::new(0.0, 0.0, 2.0, 2.0),
            false,
            vec![screen("DP-1", 6, 4, 1.0)],
        )),
        Ok(region(
            0,
            Rect::new(0.0, 0.0, 2.0, 2.0),
            true,
            vec![screen("DP-1", 6, 4, 1.0)],
        )),
    ];
    let r = rig(Setup {
        selector: Some(selector_with(shots)),
        window_on: Some("DP-1"),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(None));
    assert_eq!(r.clicks(), 1);
    r.service.handle(Request::Desktop { copy: false });
    assert_eq!(r.clicks(), 2);
    std::thread::sleep(Duration::from_millis(700));
    r.service.handle(Request::ActiveWindow { copy: false });
    assert_eq!(r.clicks(), 3);
    for want in [4, 5] {
        r.service.handle(Request::Region);
        r.wait_idle();
        assert_eq!(r.clicks(), want);
    }
}

#[test]
fn a_canceled_selection_and_a_failed_capture_are_silent() {
    let canceled = Selected {
        outcome: Outcome::Cancel,
        screens: vec![screen("DP-1", 6, 4, 1.0)],
        window: None,
    };
    let r = rig(Setup {
        selector: Some(selector_with(vec![Ok(canceled)])),
        failing: Some("DP-1"),
        ..Setup::default()
    });
    r.service.handle(Request::Region);
    r.wait_idle();
    assert!(matches!(
        r.service.handle(Request::Screen(None)),
        Reply::Error(_)
    ));
    assert!(matches!(
        r.service.handle(Request::Desktop { copy: false }),
        Reply::Error(_)
    ));
    assert_eq!(r.clicks(), 0);
}

#[test]
fn the_shutter_sound_can_be_turned_off() {
    let r = rig(Setup {
        settings: Some(Settings {
            shutter_sound: false,
            ..Settings::default()
        }),
        ..Setup::default()
    });
    r.service.handle(Request::Screen(None));
    r.service.handle(Request::Desktop { copy: false });
    assert_eq!(r.shots().len(), 2);
    assert_eq!(r.clicks(), 0);
}
