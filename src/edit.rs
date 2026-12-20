//! `edit FILE`: starts the editor window, which is a separate program so the service never loads libcosmic.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const EDITOR: &str = "cosmic-ext-astrograph-editor";

/// The editor program that sits beside `exe`.
pub fn editor_beside(exe: &Path) -> PathBuf {
    exe.with_file_name(EDITOR)
}

/// Replaces this process with the editor on `file`. Only returns, with the exit code, when it cannot start.
pub fn run(file: &str) -> i32 {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("cannot find this program: {e}");
            return 1;
        }
    };
    let editor = editor_beside(&exe);
    let program = if editor.exists() {
        editor
    } else {
        PathBuf::from(EDITOR)
    };
    let err = Command::new(&program).arg(file).exec();
    eprintln!("cannot start the editor ({}): {err}", program.display());
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_is_found_next_to_the_main_program() {
        assert_eq!(
            editor_beside(Path::new("/usr/bin/cosmic-ext-astrograph")),
            Path::new("/usr/bin/cosmic-ext-astrograph-editor")
        );
    }
}
