//! The words shown after a save.

use super::session::SaveOutcome;

const FIRST_SAVE: &str = "Saved over the original. Marks are now part of the picture and no copy of what was under them is kept.";
const CLIPBOARD_HISTORY: &str =
    " A clipboard history may still hold the original if it was copied earlier.";
const OTHER_NAMES: &str = " Another name for this file still holds the old picture.";

/// What the banner says after a save, and whether the copy that follows may replace it.
#[derive(Debug, PartialEq, Eq)]
pub struct SaveNote {
    pub text: String,
    /// Holds something the user must be able to read, so "Copied." does not replace it.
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
        let mut t = format!("Saved as {name}. The original is unchanged");
        t.push_str(if redacted {
            " and still shows what is under your marks."
        } else {
            "."
        });
        t
    } else if first_save {
        FIRST_SAVE.to_string()
    } else {
        "Saved.".to_string()
    };
    if outcome.other_names {
        text.push_str(OTHER_NAMES);
    }
    if redacted && first_redaction {
        text.push_str(CLIPBOARD_HISTORY);
    }
    let important = text != "Saved.";
    SaveNote { text, important }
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
    fn a_save_over_the_original_says_nothing_is_kept_only_the_first_time() {
        let first = save_note(OVER, "a.png", false, true, false);
        assert!(first.text.starts_with("Saved over the original."));
        assert!(first.important);
        let later = save_note(OVER, "a.png", false, false, false);
        assert_eq!(later.text, "Saved.");
        assert!(!later.important);
    }

    #[test]
    fn a_save_to_another_name_never_claims_the_original_is_gone() {
        for first in [true, false] {
            let n = save_note(BESIDE, "b.png", true, first, false);
            assert_eq!(
                n.text,
                "Saved as b.png. The original is unchanged and still shows what is under your marks."
            );
            assert!(n.important);
        }
        let plain = save_note(BESIDE, "b.png", false, false, false);
        assert_eq!(plain.text, "Saved as b.png. The original is unchanged.");
    }

    #[test]
    fn the_clipboard_warning_comes_with_the_first_redaction_even_after_the_first_save() {
        let n = save_note(OVER, "a.png", true, false, true);
        assert_eq!(
            n.text,
            "Saved. A clipboard history may still hold the original if it was copied earlier."
        );
        assert!(n.important);
        let arrow_only = save_note(OVER, "a.png", false, true, true);
        assert!(!arrow_only.text.contains("clipboard"));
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
            "Saved. Another name for this file still holds the old picture."
        );
        assert!(n.important);
    }
}
