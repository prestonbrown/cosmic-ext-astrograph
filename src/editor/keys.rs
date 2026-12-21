//! What a key press means to the editor. Pure, so the rules about typing into a text mark can be tested.

use super::textedit::Motion;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Select,
    Arrow,
    Line,
    Rect,
    Ellipse,
    Pen,
    Highlighter,
    Text,
    Step,
    Redact,
    Crop,
    /// Drag an area to read its text.
    Grab,
}

impl Tool {
    pub const ALL: [Tool; 12] = [
        Tool::Select,
        Tool::Arrow,
        Tool::Line,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Pen,
        Tool::Highlighter,
        Tool::Text,
        Tool::Step,
        Tool::Redact,
        Tool::Crop,
        Tool::Grab,
    ];

    pub fn key(self) -> char {
        match self {
            Tool::Select => 's',
            Tool::Arrow => 'a',
            Tool::Line => 'l',
            Tool::Rect => 'r',
            Tool::Ellipse => 'e',
            Tool::Pen => 'p',
            Tool::Highlighter => 'h',
            Tool::Text => 't',
            Tool::Step => 'n',
            Tool::Redact => 'b',
            Tool::Crop => 'c',
            Tool::Grab => 'g',
        }
    }

    pub fn from_key(c: char) -> Option<Tool> {
        Tool::ALL
            .into_iter()
            .find(|t| t.key() == c.to_ascii_lowercase())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key<'a> {
    /// A key that types text: the text it types, and the letter on the key (lowercase).
    Char {
        typed: &'a str,
        letter: char,
    },
    Escape,
    Enter,
    Backspace,
    Delete,
    Arrow(Motion),
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    Tool(Tool),
    Undo,
    Redo,
    Copy,
    /// Read the text in the whole picture and copy it.
    CopyText,
    Save,
    SaveAs,
    DeleteSelected,
    /// Drop the selection, or the crop being drawn.
    Deselect,
    /// Text goes into the mark being edited.
    Type(String),
    Newline,
    EraseChar,
    /// Delete the character after the caret.
    DeleteChar,
    /// Move the caret; true grows the selection.
    Caret(Motion, bool),
    SelectAll,
    /// Type what the clipboard holds.
    Paste,
    /// Keep the text typed so far and stop editing.
    FinishText,
    /// Throw away what was typed since editing began.
    CancelText,
}

/// The commands for one key press, in the order to run them.
///
/// While a text mark is being edited every plain key goes into the text, so a tool letter never switches tools.
/// Ctrl+C and Ctrl+S then act on the picture, not on the text: they first finish the text, so what is copied or
/// saved includes it. Ctrl+Z undoes the typing of this edit only, and Escape or Ctrl+Enter finishes.
pub fn route(editing_text: bool, mods: Mods, key: Key) -> Vec<Cmd> {
    use Cmd::*;
    if editing_text {
        return match key {
            Key::Char { letter: 'z', .. } if mods.ctrl && !mods.shift => vec![CancelText],
            Key::Char { letter: 'z', .. } if mods.ctrl => vec![],
            Key::Char { letter: 'c', .. } if mods.ctrl && mods.shift => vec![FinishText, CopyText],
            Key::Char { letter: 'c', .. } if mods.ctrl => vec![FinishText, Copy],
            Key::Char { letter: 's', .. } if mods.ctrl && mods.shift => vec![FinishText, SaveAs],
            Key::Char { letter: 's', .. } if mods.ctrl => vec![FinishText, Save],
            Key::Enter if mods.ctrl => vec![FinishText],
            Key::Enter => vec![Newline],
            Key::Escape => vec![FinishText],
            Key::Backspace => vec![EraseChar],
            Key::Delete => vec![DeleteChar],
            Key::Arrow(m) if !mods.ctrl => vec![Caret(m, mods.shift)],
            Key::Char { letter: 'a', .. } if mods.ctrl => vec![SelectAll],
            Key::Char { letter: 'v', .. } if mods.ctrl => vec![Paste],
            Key::Char { typed, .. } if !mods.ctrl && !typed.is_empty() => vec![Type(typed.into())],
            _ => vec![],
        };
    }
    match key {
        Key::Char { letter: 'z', .. } if mods.ctrl && mods.shift => vec![Redo],
        Key::Char { letter: 'z', .. } if mods.ctrl => vec![Undo],
        Key::Char { letter: 'y', .. } if mods.ctrl => vec![Redo],
        Key::Char { letter: 'c', .. } if mods.ctrl && mods.shift => vec![CopyText],
        Key::Char { letter: 'c', .. } if mods.ctrl => vec![Copy],
        Key::Char { letter: 's', .. } if mods.ctrl && mods.shift => vec![SaveAs],
        Key::Char { letter: 's', .. } if mods.ctrl => vec![Save],
        Key::Char { letter, .. } if !mods.ctrl && !mods.alt => self::Tool::from_key(letter)
            .map(|t| vec![Cmd::Tool(t)])
            .unwrap_or_default(),
        Key::Delete | Key::Backspace => vec![DeleteSelected],
        Key::Escape => vec![Deselect],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: char) -> Key<'static> {
        // Leaks one tiny string per call; fine in tests.
        Key::Char {
            typed: Box::leak(c.to_string().into_boxed_str()),
            letter: c,
        }
    }

    const CTRL: Mods = Mods {
        ctrl: true,
        shift: false,
        alt: false,
    };
    const NONE: Mods = Mods {
        ctrl: false,
        shift: false,
        alt: false,
    };

    #[test]
    fn every_tool_has_its_own_key_from_the_design() {
        let keys: String = Tool::ALL.iter().map(|t| t.key()).collect();
        assert_eq!(keys, "salrephtnbcg");
        assert_eq!(route(false, NONE, ch('b')), vec![Cmd::Tool(Tool::Redact)]);
        assert_eq!(route(false, NONE, ch('n')), vec![Cmd::Tool(Tool::Step)]);
    }

    #[test]
    fn the_command_keys() {
        assert_eq!(route(false, CTRL, ch('z')), vec![Cmd::Undo]);
        assert_eq!(
            route(
                false,
                Mods {
                    shift: true,
                    ..CTRL
                },
                ch('z')
            ),
            vec![Cmd::Redo]
        );
        assert_eq!(route(false, CTRL, ch('c')), vec![Cmd::Copy]);
        let ctrl_shift = Mods {
            shift: true,
            ..CTRL
        };
        assert_eq!(route(false, ctrl_shift, ch('c')), vec![Cmd::CopyText]);
        assert_eq!(
            route(true, ctrl_shift, ch('c')),
            vec![Cmd::FinishText, Cmd::CopyText]
        );
        assert_eq!(route(false, CTRL, ch('s')), vec![Cmd::Save]);
        assert_eq!(
            route(
                false,
                Mods {
                    shift: true,
                    ..CTRL
                },
                ch('s')
            ),
            vec![Cmd::SaveAs]
        );
        assert_eq!(route(false, NONE, Key::Delete), vec![Cmd::DeleteSelected]);
        assert_eq!(
            route(false, NONE, Key::Backspace),
            vec![Cmd::DeleteSelected]
        );
    }

    #[test]
    fn a_tool_letter_types_instead_of_switching_while_editing_text() {
        assert_eq!(route(true, NONE, ch('s')), vec![Cmd::Type("s".into())]);
        assert_eq!(route(true, NONE, ch('b')), vec![Cmd::Type("b".into())]);
        assert_eq!(
            route(
                true,
                Mods {
                    shift: true,
                    ..NONE
                },
                ch('a')
            ),
            vec![Cmd::Type("a".into())]
        );
    }

    #[test]
    fn copy_and_save_finish_the_text_first_and_then_act_on_the_picture() {
        assert_eq!(route(true, CTRL, ch('c')), vec![Cmd::FinishText, Cmd::Copy]);
        assert_eq!(route(true, CTRL, ch('s')), vec![Cmd::FinishText, Cmd::Save]);
        assert_eq!(
            route(
                true,
                Mods {
                    shift: true,
                    ..CTRL
                },
                ch('s')
            ),
            vec![Cmd::FinishText, Cmd::SaveAs]
        );
    }

    #[test]
    fn undo_while_typing_only_drops_this_edit() {
        assert_eq!(route(true, CTRL, ch('z')), vec![Cmd::CancelText]);
        assert_eq!(
            route(
                true,
                Mods {
                    shift: true,
                    ..CTRL
                },
                ch('z')
            ),
            vec![]
        );
    }

    #[test]
    fn enter_adds_a_line_and_escape_or_ctrl_enter_finish() {
        assert_eq!(route(true, NONE, Key::Enter), vec![Cmd::Newline]);
        assert_eq!(route(true, CTRL, Key::Enter), vec![Cmd::FinishText]);
        assert_eq!(route(true, NONE, Key::Escape), vec![Cmd::FinishText]);
        assert_eq!(route(true, NONE, Key::Backspace), vec![Cmd::EraseChar]);
        assert_eq!(route(true, NONE, Key::Delete), vec![Cmd::DeleteChar]);
    }

    #[test]
    fn editing_text_has_caret_keys_select_all_and_paste() {
        let shift = Mods {
            shift: true,
            ..NONE
        };
        assert_eq!(
            route(true, NONE, Key::Arrow(Motion::Left)),
            vec![Cmd::Caret(Motion::Left, false)]
        );
        assert_eq!(
            route(true, shift, Key::Arrow(Motion::End)),
            vec![Cmd::Caret(Motion::End, true)]
        );
        assert_eq!(route(true, CTRL, ch('a')), vec![Cmd::SelectAll]);
        assert_eq!(route(true, CTRL, ch('v')), vec![Cmd::Paste]);
        assert_eq!(route(false, NONE, Key::Arrow(Motion::Left)), vec![]);
        assert_eq!(route(false, CTRL, ch('v')), vec![]);
    }

    #[test]
    fn delete_does_not_fire_a_tool_or_command_with_ctrl_held_on_a_letter() {
        assert_eq!(route(false, CTRL, ch('a')), vec![]);
        assert_eq!(route(true, CTRL, ch('q')), vec![]);
    }
}
