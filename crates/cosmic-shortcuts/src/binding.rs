//! A key combination as COSMIC's shortcut files spell it.

use crate::Error;
use serde::Deserialize;
use std::collections::BTreeSet;

/// COSMIC writes modifiers in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub enum Modifier {
    Super,
    Ctrl,
    Alt,
    Shift,
}

impl Modifier {
    fn parse(word: &str) -> Option<Self> {
        match word.to_ascii_lowercase().as_str() {
            "super" | "logo" | "meta" | "win" => Some(Self::Super),
            "ctrl" | "control" => Some(Self::Ctrl),
            "alt" => Some(Self::Alt),
            "shift" => Some(Self::Shift),
            _ => None,
        }
    }
}

/// Modifiers plus a key name (an xkb keysym name such as `4`, `Print` or
/// `space`). Modifier order and the case of the key do not matter when
/// comparing: a key that differs only in case counts as the same key, so a
/// possible clash is never missed.
#[derive(Clone, Debug)]
pub struct Binding {
    modifiers: BTreeSet<Modifier>,
    key: Option<String>,
    keycode: Option<u32>,
}

impl PartialEq for Binding {
    fn eq(&self, other: &Self) -> bool {
        self.modifiers == other.modifiers
            && self.keycode == other.keycode
            && match (&self.key, &other.key) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Eq for Binding {}

/// Keys that would be taken from typing when bound without a real modifier.
const TYPING_KEYS: &[&str] = &[
    "space",
    "tab",
    "return",
    "iso_left_tab",
    "kp_enter",
    "kp_tab",
];

impl Binding {
    /// Parses text such as `Super+Shift+4` or `alt+shift+Print`. Refuses a
    /// binding without a key, a key the file format cannot spell, and a
    /// typing key bound alone or with Shift alone.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let bad = |why: String| Error::BadKey(why);
        let words: Vec<&str> = text.split('+').map(str::trim).collect();
        let (key, mods) = words.split_last().expect("split yields one word");
        let mut modifiers = BTreeSet::new();
        for m in mods {
            let m = Modifier::parse(m)
                .ok_or_else(|| bad(format!("unknown modifier {m:?} in {text:?}")))?;
            modifiers.insert(m);
        }
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(bad(format!("{text:?} has no usable key name")));
        }
        let lower = key.to_ascii_lowercase();
        let typing = key.chars().count() == 1 || TYPING_KEYS.contains(&lower.as_str());
        let plain = modifiers.is_empty() || modifiers == BTreeSet::from([Modifier::Shift]);
        if typing && plain {
            return Err(bad(format!(
                "{text:?} would be taken from typing; add Super, Ctrl or Alt"
            )));
        }
        // COSMIC's own files write a letter in lower case, even with Shift.
        let key = if key.chars().count() == 1 {
            lower
        } else {
            (*key).to_string()
        };
        Ok(Self {
            modifiers,
            key: Some(key),
            keycode: None,
        })
    }

    /// Reads a key as written in a shortcuts file, such as
    /// `(modifiers: [Alt], key: "space")`. Text this crate cannot read
    /// (unknown fields, odd shapes) is `None`; such entries are never edited.
    pub(crate) fn from_ron(raw: &str) -> Option<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            #[serde(default)]
            modifiers: Vec<Modifier>,
            #[serde(default, deserialize_with = "bare_some")]
            key: Option<String>,
            #[serde(default)]
            keycode: Option<u32>,
            #[serde(default)]
            #[allow(dead_code)]
            description: Option<String>,
        }
        /// `key: "space"` is a bare string in the files, not `Some("space")`.
        fn bare_some<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
            <String as Deserialize>::deserialize(d).map(Some)
        }
        let raw: Raw = ron::from_str(raw).ok()?;
        Some(Self {
            modifiers: raw.modifiers.into_iter().collect(),
            key: raw.key.filter(|k| k != "None"),
            keycode: raw.keycode,
        })
    }

    /// The text of a file key for this binding, with an optional description.
    pub(crate) fn to_ron(&self, description: Option<&str>) -> String {
        let mods: Vec<String> = self.modifiers.iter().map(|m| format!("{m:?}")).collect();
        let mut out = format!("(modifiers: [{}]", mods.join(", "));
        if let Some(key) = &self.key {
            out.push_str(&format!(", key: {}", crate::ron_string(key)));
        }
        if let Some(code) = self.keycode {
            out.push_str(&format!(", keycode: Some({code})"));
        }
        if let Some(d) = description {
            out.push_str(&format!(", description: Some({})", crate::ron_string(d)));
        }
        out.push(')');
        out
    }
}

impl std::fmt::Display for Binding {
    /// `Super+Shift+4`: modifiers in COSMIC's order, then the key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for m in &self.modifiers {
            write!(f, "{m:?}+")?;
        }
        match (&self.key, self.keycode) {
            (Some(k), _) => f.write_str(k),
            (None, Some(code)) => write!(f, "code{code}"),
            (None, None) => f.write_str("(Super alone)"),
        }
    }
}
