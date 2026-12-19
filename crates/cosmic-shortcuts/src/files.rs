//! Reading and atomically replacing the files.

use crate::Error;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

fn io(path: &Path, e: std::io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        reason: e.to_string(),
    }
}

/// The file's text, or `None` when it does not exist.
pub fn read(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| Error::Unparseable {
                path: path.to_path_buf(),
                reason: "the file is not UTF-8 text".into(),
            }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(path, e)),
    }
}

/// A symlinked file is edited where it points, so the link survives.
fn resolve(path: &Path) -> Result<PathBuf, Error> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => std::fs::canonicalize(path).map_err(|e| io(path, e)),
        _ => Ok(path.to_path_buf()),
    }
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// How often an edit starts over after somebody else wrote the file in the middle of it.
const ATTEMPTS: u32 = 5;

/// Reads `path`, lets `edit` turn its text into new text (`None`: leave it),
/// and replaces the file through a temp file in the same directory, keeping
/// its permissions. The file is read again right before the swap; when it
/// changed meanwhile (COSMIC Settings writes the same files), the edit starts
/// over from what is there now, and after [`ATTEMPTS`] tries fails with
/// [`Error::ChangedMeanwhile`]. What can still be lost is a write landing
/// between that last read and the rename, a few microseconds wide. Returns
/// whether it wrote.
pub fn edit(
    path: &Path,
    mut edit: impl FnMut(Option<&str>) -> Result<Option<String>, Error>,
) -> Result<bool, Error> {
    let mut tries = 1;
    loop {
        match edit_once(path, &mut edit) {
            Err(Error::ChangedMeanwhile(_)) if tries < ATTEMPTS => tries += 1,
            other => return other,
        }
    }
}

fn edit_once(
    path: &Path,
    edit: &mut impl FnMut(Option<&str>) -> Result<Option<String>, Error>,
) -> Result<bool, Error> {
    let target = resolve(path)?;
    let old = read(&target)?;
    let Some(new) = edit(old.as_deref())? else {
        return Ok(false);
    };
    if old.as_deref() == Some(new.as_str()) {
        return Ok(false);
    }
    let meta = std::fs::metadata(&target).ok();
    if meta.as_ref().is_some_and(|m| m.permissions().readonly()) {
        return Err(Error::ReadOnly(target));
    }
    let dir = target.parent().ok_or_else(|| Error::Io {
        path: target.clone(),
        reason: "the path has no directory".into(),
    })?;
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(
        ".{}.{}.{}.tmp",
        name.unwrap_or_default(),
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> Result<(), Error> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| io(&tmp, e))?;
        f.write_all(new.as_bytes()).map_err(|e| io(&tmp, e))?;
        if let Some(m) = &meta {
            f.set_permissions(m.permissions())
                .map_err(|e| io(&tmp, e))?;
        }
        f.sync_all().map_err(|e| io(&tmp, e))?;
        // Last look before the swap: somebody else may have written meanwhile.
        if read(&target)? != old {
            return Err(Error::ChangedMeanwhile(target.clone()));
        }
        std::fs::rename(&tmp, &target).map_err(|e| io(&target, e))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return result.map(|()| false);
    }
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("cosmic-shortcuts-tests")
            .join(format!("files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_write_by_somebody_else_between_read_and_replace_is_not_overwritten() {
        let dir = scratch("race");
        let path = dir.join("custom");
        std::fs::write(&path, "{ A: 1 }").unwrap();
        let mut writes = 0;
        let result = edit(&path, |_| {
            writes += 1;
            std::fs::write(&path, format!("{{ A: {} }}", writes + 1)).unwrap();
            Ok(Some("{ A: 99 }".to_string()))
        });
        assert_eq!(result, Err(Error::ChangedMeanwhile(path.clone())));
        assert_eq!(writes, ATTEMPTS);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ A: 6 }");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(left.len(), 1, "temp file left behind: {left:?}");
    }

    #[test]
    fn a_file_created_by_somebody_else_in_the_meantime_is_read_on_the_retry() {
        let dir = scratch("race-new");
        let path = dir.join("custom");
        let mut first = true;
        let result = edit(&path, |old| {
            if first {
                assert_eq!(old, None);
                std::fs::write(&path, "{ B: 1 }").unwrap();
                first = false;
            }
            Ok(Some(format!("{{ A: 1 }} after {old:?}")))
        });
        assert_eq!(result, Ok(true));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{ A: 1 } after Some(\"{ B: 1 }\")"
        );
    }

    #[test]
    fn an_edit_that_lost_the_race_starts_over_from_what_the_other_writer_left() {
        let dir = scratch("retry");
        let path = dir.join("custom");
        std::fs::write(&path, "{ A: 1 }").unwrap();
        let mut seen = Vec::new();
        let result = edit(&path, |old| {
            let old = old.unwrap().to_string();
            if seen.is_empty() {
                std::fs::write(&path, "{ A: 1, B: 2 }").unwrap();
            }
            seen.push(old.clone());
            Ok(Some(old.replace("A: 1", "A: 7")))
        });
        assert_eq!(result, Ok(true));
        assert_eq!(seen, vec!["{ A: 1 }", "{ A: 1, B: 2 }"]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ A: 7, B: 2 }");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(left.len(), 1, "temp file left behind: {left:?}");
    }

    #[test]
    fn a_failed_edit_leaves_no_file_and_no_directory_entry_behind() {
        let dir = scratch("none");
        let path = dir.join("custom");
        let result = edit(&path, |_| Ok(None));
        assert_eq!(result, Ok(false));
        assert!(!path.exists());
    }
}
