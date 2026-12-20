//! Names and folders for saved pictures.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;

use crate::settings::SaveTo;

/// How many " (n)" suffixes are tried before giving up.
const MAX_ATTEMPTS: u32 = 10_000;

/// `Screenshot 2026-12-18 at 20.42.10.png`, or with " (n)" before the extension when `n` is 2 or more.
pub fn file_name(time: &NaiveDateTime, n: u32) -> String {
    let stamp = time.format("%Y-%m-%d at %H.%M.%S");
    if n <= 1 {
        format!("Screenshot {stamp}.png")
    } else {
        format!("Screenshot {stamp} ({n}).png")
    }
}

/// Tries the names for `time` in `dir` in order until `make` succeeds on one. `make` must fail with
/// `AlreadyExists` when the path is taken and must claim it atomically on success, so two captures in the same
/// second never take the same name. Any other error ends the search.
pub fn claim(
    dir: &Path,
    time: &NaiveDateTime,
    mut make: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    for n in 1..=MAX_ATTEMPTS {
        let path = dir.join(file_name(time, n));
        match make(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free screenshot name",
    ))
}

/// Creates the file for `time` in `dir`, empty, never replacing an existing one.
pub fn create_new(dir: &Path, time: &NaiveDateTime) -> io::Result<(PathBuf, File)> {
    let mut file = None;
    let path = claim(dir, time, |p| {
        file = Some(OpenOptions::new().write(true).create_new(true).open(p)?);
        Ok(())
    })?;
    Ok((path, file.expect("claim succeeded")))
}

/// Where the user's folders are looked up.
#[derive(Clone, Debug)]
pub struct Dirs {
    pub home: PathBuf,
    /// `$XDG_CONFIG_HOME`, or `~/.config`.
    pub config_home: PathBuf,
}

impl Dirs {
    pub fn from_env() -> Option<Self> {
        let home = PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty())?);
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        Some(Self { home, config_home })
    }

    /// `$XDG_DATA_HOME`, or `~/.local/share`.
    pub fn data_home(&self) -> PathBuf {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| self.home.join(".local/share"))
    }

    /// A folder from `user-dirs.dirs` such as `XDG_PICTURES_DIR`, if set to an absolute path.
    pub fn user_dir(&self, key: &str) -> Option<PathBuf> {
        let text = std::fs::read_to_string(self.config_home.join("user-dirs.dirs")).ok()?;
        text.lines().find_map(|line| {
            let value = line
                .trim()
                .strip_prefix(key)?
                .trim_start()
                .strip_prefix('=')?;
            let value = value.trim().strip_prefix('"')?.strip_suffix('"')?;
            let path = match value.strip_prefix("$HOME") {
                Some(rest) => PathBuf::from(format!("{}{rest}", self.home.display())),
                None => PathBuf::from(value),
            };
            path.is_absolute().then_some(path)
        })
    }

    pub fn pictures(&self) -> PathBuf {
        self.user_dir("XDG_PICTURES_DIR")
            .unwrap_or_else(|| self.home.join("Pictures"))
    }

    pub fn desktop(&self) -> PathBuf {
        self.user_dir("XDG_DESKTOP_DIR")
            .unwrap_or_else(|| self.home.join("Desktop"))
    }

    /// The default save folder: `Screenshots` inside the Pictures folder.
    pub fn screenshots(&self) -> PathBuf {
        self.pictures().join("Screenshots")
    }

    /// The folder a save-to choice means, or `None` for clipboard only.
    pub fn folder_for(&self, save_to: &SaveTo) -> Option<PathBuf> {
        match save_to {
            SaveTo::Screenshots => Some(self.screenshots()),
            SaveTo::Desktop => Some(self.desktop()),
            SaveTo::Clipboard => None,
            SaveTo::Folder(p) => Some(p.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::fs;

    fn time(h: u32, m: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 18)
            .unwrap()
            .and_hms_opt(h, m, s)
            .unwrap()
    }

    fn dirs_with(user_dirs: Option<&str>) -> (tempfile::TempDir, Dirs) {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let config_home = home.join(".config");
        fs::create_dir_all(&config_home).unwrap();
        if let Some(text) = user_dirs {
            fs::write(config_home.join("user-dirs.dirs"), text).unwrap();
        }
        (tmp, Dirs { home, config_home })
    }

    #[test]
    fn name_from_a_local_time() {
        assert_eq!(
            file_name(&time(20, 42, 10), 1),
            "Screenshot 2026-12-18 at 20.42.10.png"
        );
        assert_eq!(
            file_name(&time(0, 5, 9), 1),
            "Screenshot 2026-12-18 at 00.05.09.png"
        );
    }

    #[test]
    fn repeats_get_a_number_from_two() {
        assert_eq!(
            file_name(&time(20, 42, 10), 2),
            "Screenshot 2026-12-18 at 20.42.10 (2).png"
        );
        assert_eq!(
            file_name(&time(20, 42, 10), 3),
            "Screenshot 2026-12-18 at 20.42.10 (3).png"
        );
        assert_eq!(
            file_name(&time(20, 42, 10), 0),
            "Screenshot 2026-12-18 at 20.42.10.png"
        );
    }

    #[test]
    fn create_new_skips_taken_names_and_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let t = time(20, 42, 10);
        let (first, _) = create_new(tmp.path(), &t).unwrap();
        fs::write(&first, b"keep me").unwrap();
        let (second, _) = create_new(tmp.path(), &t).unwrap();
        let (third, _) = create_new(tmp.path(), &t).unwrap();
        assert_eq!(
            first.file_name().unwrap(),
            "Screenshot 2026-12-18 at 20.42.10.png"
        );
        assert_eq!(
            second.file_name().unwrap(),
            "Screenshot 2026-12-18 at 20.42.10 (2).png"
        );
        assert_eq!(
            third.file_name().unwrap(),
            "Screenshot 2026-12-18 at 20.42.10 (3).png"
        );
        assert_eq!(fs::read(&first).unwrap(), b"keep me");
    }

    #[test]
    fn a_gap_in_the_numbers_is_not_refilled_before_the_first_free_name() {
        let tmp = tempfile::tempdir().unwrap();
        let t = time(1, 2, 3);
        fs::write(tmp.path().join(file_name(&t, 1)), b"").unwrap();
        fs::write(tmp.path().join(file_name(&t, 3)), b"").unwrap();
        let (path, _) = create_new(tmp.path(), &t).unwrap();
        assert_eq!(path, tmp.path().join(file_name(&t, 2)));
    }

    #[test]
    fn simultaneous_captures_all_get_different_files() {
        let tmp = tempfile::tempdir().unwrap();
        let t = time(20, 42, 10);
        let dir = tmp.path().to_path_buf();
        let handles: Vec<_> = (0..16)
            .map(|_| {
                let dir = dir.clone();
                std::thread::spawn(move || create_new(&dir, &t).unwrap().0)
            })
            .collect();
        let mut names: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 16);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 16);
    }

    #[test]
    fn claim_stops_on_other_errors() {
        let t = time(1, 1, 1);
        let mut calls = 0;
        let err = claim(Path::new("/x"), &t, |_| {
            calls += 1;
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(calls, 1);
    }

    #[test]
    fn claim_gives_up_when_every_name_is_taken() {
        let t = time(1, 1, 1);
        let mut calls = 0;
        let err = claim(Path::new("/x"), &t, |_| {
            calls += 1;
            Err(io::Error::from(io::ErrorKind::AlreadyExists))
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(calls, MAX_ATTEMPTS);
    }

    #[test]
    fn pictures_folder_comes_from_user_dirs() {
        let (_tmp, d) = dirs_with(Some(
            "# comment\nXDG_DESKTOP_DIR=\"$HOME/Skrivbord\"\nXDG_PICTURES_DIR=\"$HOME/Bilder\"\n",
        ));
        assert_eq!(d.pictures(), d.home.join("Bilder"));
        assert_eq!(d.screenshots(), d.home.join("Bilder").join("Screenshots"));
        assert_eq!(d.desktop(), d.home.join("Skrivbord"));
    }

    #[test]
    fn absolute_user_dirs_are_kept_as_written() {
        let (_tmp, d) = dirs_with(Some("XDG_PICTURES_DIR=\"/mnt/photos\"\n"));
        assert_eq!(d.pictures(), PathBuf::from("/mnt/photos"));
    }

    #[test]
    fn without_user_dirs_the_defaults_apply() {
        let (_tmp, d) = dirs_with(None);
        assert_eq!(d.screenshots(), d.home.join("Pictures").join("Screenshots"));
        assert_eq!(d.desktop(), d.home.join("Desktop"));
    }

    #[test]
    fn relative_or_malformed_user_dirs_are_ignored() {
        let (_tmp, d) = dirs_with(Some(
            "XDG_PICTURES_DIR=\"Bilder\"\nXDG_DESKTOP_DIR=nonsense\n",
        ));
        assert_eq!(d.pictures(), d.home.join("Pictures"));
        assert_eq!(d.desktop(), d.home.join("Desktop"));
    }

    #[test]
    fn a_key_that_only_starts_the_same_way_does_not_match() {
        let (_tmp, d) = dirs_with(Some("XDG_PICTURES_DIR_EXTRA=\"/x\"\n"));
        assert_eq!(d.pictures(), d.home.join("Pictures"));
    }

    #[test]
    fn save_choices_map_to_folders() {
        let (_tmp, d) = dirs_with(None);
        assert_eq!(
            d.folder_for(&SaveTo::Screenshots),
            Some(d.home.join("Pictures/Screenshots"))
        );
        assert_eq!(d.folder_for(&SaveTo::Desktop), Some(d.home.join("Desktop")));
        assert_eq!(d.folder_for(&SaveTo::Clipboard), None);
        assert_eq!(
            d.folder_for(&SaveTo::Folder("/tmp/x".into())),
            Some(PathBuf::from("/tmp/x"))
        );
    }
}
