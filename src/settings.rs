//! The user's saved choices.
//!
//! Stored as RON in `$XDG_CONFIG_HOME/cosmic-ext-astrograph/settings.ron`. Each field is read on its own, so one
//! bad or missing field costs only that field.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

use crate::geometry::Rect;

pub const APP_DIR: &str = "cosmic-ext-astrograph";
pub const FILE_NAME: &str = "settings.ron";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveTo {
    /// `Screenshots` inside the user's Pictures folder.
    #[default]
    Screenshots,
    Desktop,
    Clipboard,
    Folder(PathBuf),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Timer {
    #[default]
    None,
    Secs5,
    Secs10,
}

impl Timer {
    pub fn seconds(self) -> u32 {
        match self {
            Timer::None => 0,
            Timer::Secs5 => 5,
            Timer::Secs10 => 10,
        }
    }
}

/// The last region taken, with the name of the screen it was on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RememberedRegion {
    pub screen: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// The screen's logical size when this was taken; a screen of another size no longer fits the rectangle.
    /// `(0, 0)` means unknown, which never matches.
    #[serde(default)]
    pub screen_size: (i32, i32),
}

impl RememberedRegion {
    pub fn new(screen: &str, rect: Rect) -> Self {
        Self {
            screen: screen.to_owned(),
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
            screen_size: (0, 0),
        }
    }

    /// The region with the logical size of the screen it was drawn on.
    pub fn on_screen_of_size(mut self, size: (i32, i32)) -> Self {
        self.screen_size = size;
        self
    }

    pub fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, self.h)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub save_to: SaveTo,
    pub timer: Timer,
    pub show_pointer: bool,
    pub remember_selection: bool,
    pub last_region: Option<RememberedRegion>,
    pub show_thumbnail: bool,
    pub copy_to_clipboard: bool,
    /// The first-run offer to set up the keys was answered (set up or declined).
    pub keys_offer_answered: bool,
    /// The magnifier beside the pointer during selection. Off by default; the Z key flips it for one selection.
    pub show_magnifier: bool,
    /// A shutter sound when a picture is taken.
    pub shutter_sound: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            save_to: SaveTo::default(),
            timer: Timer::default(),
            show_pointer: false,
            remember_selection: false,
            last_region: None,
            show_thumbnail: true,
            copy_to_clipboard: true,
            keys_offer_answered: false,
            show_magnifier: false,
            shutter_sound: true,
        }
    }
}

/// What loading found.
#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    /// Where an unreadable or partly broken file was moved to. The next [`Settings::save`] writes a fresh one.
    pub set_aside: Option<PathBuf>,
    /// Fields that were broken, or a note on why the whole file was.
    pub problems: Vec<String>,
    /// Why an existing file could not be read at all. The file is left as it is, so callers that write must
    /// not replace it.
    pub unreadable: Option<io::ErrorKind>,
}

pub fn settings_path(config_home: &Path) -> PathBuf {
    config_home.join(APP_DIR).join(FILE_NAME)
}

impl Settings {
    /// Reads `path`. A missing file gives the defaults. A file with broken fields gives the good fields, the
    /// defaults for the rest, and is moved to a `.broken` name beside it.
    pub fn load(path: &Path) -> Loaded {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Loaded {
                    settings: Settings::default(),
                    set_aside: None,
                    problems: vec![],
                    unreadable: None,
                };
            }
            Err(e) => {
                let problems = vec![format!("cannot read {}: {e}", path.display())];
                return Loaded {
                    settings: Settings::default(),
                    set_aside: None,
                    problems,
                    unreadable: Some(e.kind()),
                };
            }
        };
        let (settings, problems) = match String::from_utf8(bytes) {
            Ok(text) => Settings::parse(&text),
            Err(_) => (
                Settings::default(),
                vec!["the file is not UTF-8 text".to_owned()],
            ),
        };
        let set_aside = if problems.is_empty() {
            None
        } else {
            set_aside(path).ok()
        };
        Loaded {
            settings,
            set_aside,
            problems,
            unreadable: None,
        }
    }

    /// Parses RON text field by field. Returns the settings and what was wrong.
    pub fn parse(text: &str) -> (Settings, Vec<String>) {
        let mut problems = Vec::new();
        let mut s = Settings::default();
        let text = strip_comments(text);
        let Some((fields, closed)) = split_fields(&text) else {
            problems.push("not a RON struct".to_owned());
            return (s, problems);
        };
        if !closed {
            problems.push("file ends early".to_owned());
        }
        let get = |name: &str| fields.get(name).copied();
        macro_rules! read {
            ($field:ident) => {
                if let Some(v) = get(stringify!($field)) {
                    match ron::from_str(v) {
                        Ok(parsed) => s.$field = parsed,
                        Err(e) => problems.push(format!("{}: {e}", stringify!($field))),
                    }
                }
            };
        }
        read!(save_to);
        read!(timer);
        read!(show_pointer);
        read!(remember_selection);
        read!(last_region);
        read!(show_thumbnail);
        read!(copy_to_clipboard);
        read!(keys_offer_answered);
        read!(show_magnifier);
        read!(shutter_sound);
        (s, problems)
    }

    /// Writes the file atomically: a temp file in the same folder, then a rename over the old one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("settings path has no folder"))?;
        fs::create_dir_all(dir)?;
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(io::Error::other)?;
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let tmp = dir.join(format!(
            ".{FILE_NAME}.{}-{}.tmp",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}

/// Reads the settings, applies `change` and writes them back, so a change to one field never loses the others.
///
/// Writers in this process take turns, so two threads changing different fields never overwrite each other.
pub fn update(path: &Path, change: impl FnOnce(&mut Settings)) -> io::Result<()> {
    static WRITERS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
    let loaded = Settings::load(path);
    if let Some(kind) = loaded.unreadable {
        return Err(io::Error::new(
            kind,
            "the settings file cannot be read and is left as it is",
        ));
    }
    let mut settings = loaded.settings;
    change(&mut settings);
    settings.save(path)
}

/// Moves `path` to `<path>.broken`, or `.broken-2` and so on, never replacing an earlier one.
fn set_aside(path: &Path) -> io::Result<PathBuf> {
    for n in 1..1000 {
        let mut name = path.as_os_str().to_owned();
        name.push(if n == 1 {
            ".broken".to_owned()
        } else {
            format!(".broken-{n}")
        });
        let aside = PathBuf::from(name);
        match fs::hard_link(path, &aside) {
            Ok(()) => {
                fs::remove_file(path)?;
                return Ok(aside);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// The text with `//` and `/* */` comments replaced by spaces; strings are left alone.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('"', _) => {
                out.push(c);
                while let Some(c) = chars.next() {
                    out.push(c);
                    if c == '\\' {
                        out.extend(chars.next());
                    } else if c == '"' {
                        break;
                    }
                }
            }
            ('/', Some('/')) => {
                while chars.next_if(|&c| c != '\n').is_some() {}
                out.push(' ');
            }
            ('/', Some('*')) => {
                chars.next();
                let mut prev = ' ';
                for c in chars.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// The top-level `name: value` pairs of a RON struct, as text, and whether the closing parenthesis was found.
/// `None` when the text is not a struct in parentheses. Strings, comments and nesting are skipped over; pairs
/// that cannot be read are left out, and so is the last pair of a file that ends early.
fn split_fields(text: &str) -> Option<(HashMap<&str, &str>, bool)> {
    let open = text.find('(')?;
    if !text[..open]
        .trim()
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_')
    {
        return None;
    }
    let body = &text[open + 1..];
    let bytes = body.as_bytes();
    let mut entries: Vec<&str> = Vec::new();
    let (mut depth, mut start, mut i) = (0usize, 0usize, 0usize);
    let mut closed = false;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    entries.push(&body[start..i]);
                    closed = true;
                    break;
                }
                depth -= 1;
            }
            b',' if depth == 0 => {
                entries.push(&body[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let mut fields = HashMap::new();
    for entry in entries {
        if let Some((name, value)) = entry.split_once(':') {
            let name = name.trim();
            if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                fields.insert(name, value.trim());
            }
        }
    }
    Some((fields, closed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom() -> Settings {
        Settings {
            save_to: SaveTo::Folder(PathBuf::from("/data/shots \"x\"")),
            timer: Timer::Secs10,
            show_pointer: true,
            remember_selection: true,
            last_region: Some(
                RememberedRegion::new("DP-1", Rect::new(10.5, 20.0, 300.0, 200.25))
                    .on_screen_of_size((3440, 1440)),
            ),
            show_thumbnail: false,
            copy_to_clipboard: false,
            keys_offer_answered: true,
            show_magnifier: true,
            shutter_sound: false,
        }
    }

    #[test]
    fn defaults_match_the_design() {
        let s = Settings::default();
        assert_eq!(s.save_to, SaveTo::Screenshots);
        assert_eq!(s.timer, Timer::None);
        assert!(!s.show_pointer);
        assert!(!s.remember_selection);
        assert_eq!(s.last_region, None);
        assert!(s.show_thumbnail);
        assert!(!s.keys_offer_answered);
        assert!(!s.show_magnifier);
        assert!(s.shutter_sound);
        assert!(s.copy_to_clipboard);
    }

    #[test]
    fn timer_seconds() {
        assert_eq!(Timer::None.seconds(), 0);
        assert_eq!(Timer::Secs5.seconds(), 5);
        assert_eq!(Timer::Secs10.seconds(), 10);
    }

    #[test]
    fn save_then_load_round_trips() {
        let tmp = tempfile::tempdir().unwrap();
        let path = settings_path(tmp.path());
        custom().save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.settings, custom());
        assert!(loaded.problems.is_empty());
        assert_eq!(loaded.set_aside, None);
    }

    #[test]
    fn every_save_choice_round_trips() {
        for save_to in [
            SaveTo::Screenshots,
            SaveTo::Desktop,
            SaveTo::Clipboard,
            SaveTo::Folder("/a b".into()),
        ] {
            let s = Settings {
                save_to,
                ..Settings::default()
            };
            let (back, problems) = Settings::parse(&ron::ser::to_string(&s).unwrap());
            assert_eq!(back, s);
            assert!(problems.is_empty());
        }
    }

    #[test]
    fn save_creates_the_folder_and_leaves_no_temp_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = settings_path(tmp.path());
        Settings::default().save(&path).unwrap();
        custom().save(&path).unwrap();
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(FILE_NAME)]);
        assert_eq!(Settings::load(&path).settings, custom());
    }

    #[test]
    fn a_failed_save_keeps_the_old_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = settings_path(tmp.path());
        custom().save(&path).unwrap();
        let before = fs::read(&path).unwrap();
        // A folder where the file should go makes the final rename fail.
        let blocked = tmp.path().join("blocked").join(FILE_NAME);
        fs::create_dir_all(&blocked).unwrap();
        assert!(Settings::default().save(&blocked).is_err());
        assert_eq!(fs::read_dir(blocked.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn a_missing_file_gives_defaults_and_touches_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let loaded = Settings::load(&settings_path(tmp.path()));
        assert_eq!(loaded.settings, Settings::default());
        assert!(loaded.problems.is_empty());
        assert!(!tmp.path().join(APP_DIR).exists());
    }

    #[test]
    fn missing_fields_take_their_defaults_without_complaint() {
        let (s, problems) = Settings::parse("(timer: Secs5, show_magnifier: true)");
        assert_eq!(
            s,
            Settings {
                timer: Timer::Secs5,
                show_magnifier: true,
                ..Settings::default()
            }
        );
        assert!(problems.is_empty());
    }

    #[test]
    fn unknown_fields_are_ignored_quietly() {
        let (s, problems) = Settings::parse("(future_option: Some((1, 2)), show_pointer: true)");
        assert!(s.show_pointer);
        assert!(problems.is_empty());
    }

    #[test]
    fn one_broken_field_loses_only_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let path = settings_path(tmp.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = "(\n    save_to: Desktop,\n    timer: Banana,\n    show_pointer: true,\n    show_thumbnail: 7,\n    show_magnifier: true,\n)";
        fs::write(&path, text).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(
            loaded.settings,
            Settings {
                save_to: SaveTo::Desktop,
                show_pointer: true,
                show_magnifier: true,
                ..Settings::default()
            }
        );
        assert_eq!(loaded.problems.len(), 2);
        let aside = loaded.set_aside.unwrap();
        assert_eq!(fs::read_to_string(&aside).unwrap(), text);
        assert!(!path.exists());
    }

    #[test]
    fn commas_and_colons_inside_values_do_not_split_fields() {
        let text = r#"(save_to: Folder("/odd, name: here)"), timer: Secs5, // note: x, y
            last_region: Some((screen: "A, B", x: 1.0, y: 2.0, w: 3.0, h: 4.0)), /* a, b: c */ show_magnifier: true)"#;
        let (s, problems) = Settings::parse(text);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(s.save_to, SaveTo::Folder("/odd, name: here)".into()));
        assert_eq!(s.timer, Timer::Secs5);
        assert_eq!(
            s.last_region,
            Some(RememberedRegion::new("A, B", Rect::new(1.0, 2.0, 3.0, 4.0)))
        );
        assert!(s.show_magnifier);
    }

    #[test]
    fn a_broken_region_loses_only_the_region() {
        let (s, problems) = Settings::parse("(last_region: Some((screen: 5)), timer: Secs5)");
        assert_eq!(s.last_region, None);
        assert_eq!(s.timer, Timer::Secs5);
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn garbage_gives_defaults_and_is_kept_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let path = settings_path(tmp.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "this is { not ron").unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.settings, Settings::default());
        assert!(!loaded.problems.is_empty());
        assert_eq!(
            fs::read_to_string(loaded.set_aside.unwrap()).unwrap(),
            "this is { not ron"
        );
    }

    #[test]
    fn a_file_cut_off_mid_write_keeps_its_complete_fields_only() {
        let (s, problems) = Settings::parse("(save_to: Desktop, show_pointer: true, timer: Se");
        assert_eq!(s.save_to, SaveTo::Desktop);
        assert!(s.show_pointer);
        assert_eq!(s.timer, Timer::None);
        assert_eq!(problems, vec!["file ends early".to_owned()]);
    }

    #[test]
    fn a_second_broken_file_does_not_replace_the_first_one_kept_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let path = settings_path(tmp.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "(timer: Banana)").unwrap();
        let first = Settings::load(&path).set_aside.unwrap();
        fs::write(&path, "(timer: Apple)").unwrap();
        let second = Settings::load(&path).set_aside.unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(first).unwrap(), "(timer: Banana)");
        assert_eq!(fs::read_to_string(second).unwrap(), "(timer: Apple)");
    }

    #[test]
    fn remembered_region_converts_to_a_rect() {
        let r = RememberedRegion::new("eDP-1", Rect::new(1.0, 2.0, 3.0, 4.0));
        assert_eq!(r.rect(), Rect::new(1.0, 2.0, 3.0, 4.0));
        assert_eq!(r.screen, "eDP-1");
    }

    #[test]
    fn update_changes_one_setting_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.ron");
        custom().save(&path).unwrap();
        update(&path, |s| s.timer = Timer::Secs5).unwrap();
        let got = Settings::load(&path).settings;
        assert_eq!(got.timer, Timer::Secs5);
        assert_eq!(got.save_to, custom().save_to);
        assert!(got.show_pointer && got.keys_offer_answered);
    }

    #[test]
    fn a_file_from_before_the_magnifier_setting_loads_with_it_off() {
        let (s, problems) = Settings::parse("(timer: Secs5, show_pointer: true)");
        assert!(problems.is_empty(), "{problems:?}");
        assert!(!s.show_magnifier);
        assert_eq!(s.timer, Timer::Secs5);
    }

    #[test]
    fn the_magnifier_setting_is_read_when_the_file_has_it() {
        let (s, problems) = Settings::parse("(show_magnifier: true)");
        assert!(problems.is_empty(), "{problems:?}");
        assert!(s.show_magnifier);
    }

    #[test]
    fn a_writer_waits_for_one_holding_its_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.ron");
        let (inside, wait) = std::sync::mpsc::channel::<()>();
        let a = path.clone();
        let t1 = std::thread::spawn(move || {
            update(&a, |s| {
                inside.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(300));
                s.timer = Timer::Secs5;
            })
            .unwrap();
        });
        wait.recv().unwrap();
        update(&path, |s| s.keys_offer_answered = true).unwrap();
        t1.join().unwrap();
        let got = Settings::load(&path).settings;
        assert_eq!((got.timer, got.keys_offer_answered), (Timer::Secs5, true));
    }

    #[test]
    fn update_starts_from_the_defaults_when_there_is_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.ron");
        update(&path, |s| s.keys_offer_answered = true).unwrap();
        let got = Settings::load(&path).settings;
        assert!(got.keys_offer_answered);
        assert_eq!(got.timer, Timer::None);
    }

    #[test]
    fn a_file_that_is_not_utf8_is_set_aside_with_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.ron");
        fs::write(&path, [b'(', 0xff, 0xfe, b')']).unwrap();
        let loaded = Settings::load(&path);
        let aside = loaded.set_aside.expect("set aside");
        assert_eq!(fs::read(aside).unwrap(), vec![b'(', 0xff, 0xfe, b')']);
        assert!(!path.exists());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_replaced_by_an_update() {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(
            unsafe { libc::geteuid() },
            0,
            "permissions do not bind root"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.ron");
        fs::write(&path, "(timer: Secs5)").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let err = update(&path, |s| s.show_pointer = true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "(timer: Secs5)");
        assert!(
            fs::read_dir(dir.path()).unwrap().count() == 1,
            "no temp file is left behind"
        );
    }
}
