//! Shell scripts that tests run in place of real programs.

use std::path::Path;
use std::process::Command;

/// Writes an executable shell script to `path`.
///
/// `install` makes the file, so this process never has it open for writing. A program started by another test at
/// that moment would inherit the open file, and running the script would fail with "text file busy".
pub(crate) fn write(path: &Path, body: &str) {
    let mut text = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut text, format!("#!/bin/sh\n{body}\n").as_bytes()).unwrap();
    let made = Command::new("install")
        .args(["-m", "755", "--"])
        .args([text.path(), path])
        .status()
        .unwrap();
    assert!(made.success());
}
