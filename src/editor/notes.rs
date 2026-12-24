//! The words shown after a save.

use std::path::Path;

use super::session::SaveOutcome;

const FIRST_SAVE: &str = "Saved over the original";
const CLIPBOARD_HISTORY: &str = ". Clipboard history may still have the original";
const OTHER_NAMES: &str = ". Another name for this file still has the old picture";

/// What the toast says after a save.
#[derive(Debug, PartialEq, Eq)]
pub struct SaveNote {
    pub text: String,
    /// Holds something the user must be able to read, so the toast stays longer.
    pub important: bool,
}

/// The note for a save. `name` is the file written. `first_save` and `first_redaction` are true until the user
/// has seen the note about their first save and their first redaction.
pub fn save_note(
    outcome: SaveOutcome,
    name: &str,
    redacted: bool,
    first_save: bool,
    first_redaction: bool,
) -> SaveNote {
    let mut text = if outcome.original_kept {
        let mut t = format!("Saved as {name}");
        if redacted {
            t.push_str(". The original is not redacted");
        }
        t
    } else if first_save {
        FIRST_SAVE.to_string()
    } else {
        "Saved".to_string()
    };
    let plain = text == "Saved" || (outcome.original_kept && !redacted);
    let mut important = !plain;
    if outcome.other_names {
        text.push_str(OTHER_NAMES);
        important = true;
    }
    if redacted && first_redaction {
        text.push_str(CLIPBOARD_HISTORY);
        important = true;
    }
    SaveNote { text, important }
}

/// What the question before closing says Save will do: the file `original` that was opened, the file `target`
/// that Save writes, and whether that is a new file beside it.
pub fn close_body(original: &Path, target: &Path, new_file: bool) -> String {
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let folder = target
        .parent()
        .map(name)
        .filter(|f| !f.is_empty())
        .map(|f| format!(" in {f}"))
        .unwrap_or_default();
    if new_file {
        format!(
            "Save makes {}{folder}. {} stays as it is.",
            name(target),
            name(original)
        )
    } else {
        format!("Save replaces {}{folder}.", name(target))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OVER: SaveOutcome = SaveOutcome {
        original_kept: false,
        other_names: false,
        replaced_original: true,
    };
    const BESIDE: SaveOutcome = SaveOutcome {
        original_kept: true,
        other_names: false,
        replaced_original: false,
    };

    #[test]
    fn a_save_over_the_original_says_so_only_the_first_time() {
        let first = save_note(OVER, "a.png", false, true, false);
        assert_eq!(first.text, "Saved over the original");
        assert!(first.important);
        let later = save_note(OVER, "a.png", false, false, false);
        assert_eq!(later.text, "Saved");
        assert!(!later.important);
    }

    #[test]
    fn a_save_to_another_name_says_what_the_original_still_shows() {
        for first in [true, false] {
            let n = save_note(BESIDE, "b.png", true, first, false);
            assert_eq!(n.text, "Saved as b.png. The original is not redacted");
            assert!(n.important);
        }
        let plain = save_note(BESIDE, "b.png", false, false, false);
        assert_eq!(plain.text, "Saved as b.png");
        assert!(!plain.important);
    }

    #[test]
    fn the_clipboard_warning_comes_with_the_first_redaction_even_after_the_first_save() {
        let n = save_note(OVER, "a.png", true, false, true);
        assert_eq!(
            n.text,
            "Saved. Clipboard history may still have the original"
        );
        assert!(n.important);
        let arrow_only = save_note(OVER, "a.png", false, true, true);
        assert!(!arrow_only.text.contains("lipboard"));
    }

    #[test]
    fn other_names_of_the_file_are_pointed_out() {
        let linked = SaveOutcome {
            other_names: true,
            ..OVER
        };
        let n = save_note(linked, "a.png", false, false, false);
        assert_eq!(
            n.text,
            "Saved. Another name for this file still has the old picture"
        );
        assert!(n.important);
    }

    #[test]
    fn the_close_question_names_the_file_save_writes_and_where() {
        assert_eq!(
            close_body(
                Path::new("/p/Screenshots/shot.png"),
                Path::new("/p/Screenshots/shot.png"),
                false
            ),
            "Save replaces shot.png in Screenshots."
        );
        assert_eq!(
            close_body(
                Path::new("/p/Trips/map.webp"),
                Path::new("/p/Trips/map.png"),
                true
            ),
            "Save makes map.png in Trips. map.webp stays as it is."
        );
        assert_eq!(
            close_body(Path::new("a.png"), Path::new("a.png"), false),
            "Save replaces a.png."
        );
    }
}
