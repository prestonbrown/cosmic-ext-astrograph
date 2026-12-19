//! Reads and edits COSMIC's custom shortcuts and system actions.
//!
//! COSMIC keeps two user files in `cosmic/com.system76.CosmicSettings.Shortcuts/v1`:
//! `custom`, a RON map from key combination to action that overrides the
//! system `defaults`, and `system_actions`, a map from a system action such as
//! `Screenshot` to the command it runs. This crate changes only the entries it
//! is asked to change. Every other byte of the files, comments and actions it
//! does not know included, stays as it was; a file it cannot parse is never
//! written; writes are atomic, keep permissions and follow a symlinked file.
//!
//! Error messages name keys, never the commands bound to them; the commands are
//! in the returned data for the caller to show or not.
//!
//! Nothing here reads the environment (except [`Paths::from_env`]), keeps
//! global state, logs or draws UI. Changes come back as a [`Receipt`] that the
//! caller stores and later hands to [`undo`].

mod binding;
mod files;
mod scan;

pub use binding::{Binding, Modifier};

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The cosmic-config id of the shortcuts store.
pub const SHORTCUTS_ID: &str = "com.system76.CosmicSettings.Shortcuts";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The file exists but is not a map this crate understands; it was not touched.
    Unparseable {
        path: PathBuf,
        reason: String,
    },
    /// The file is read-only; it was not touched.
    ReadOnly(PathBuf),
    /// The file changed between reading and writing; nothing was written.
    ChangedMeanwhile(PathBuf),
    /// These keys already do something else; nothing was written.
    Taken(Vec<Conflict>),
    /// The key text cannot be used.
    BadKey(String),
    Io {
        path: PathBuf,
        reason: String,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unparseable { path, reason } => {
                write!(
                    f,
                    "{} cannot be read as shortcuts: {reason}",
                    path.display()
                )
            }
            Self::ReadOnly(p) => write!(f, "{} is read-only", p.display()),
            Self::ChangedMeanwhile(p) => write!(f, "{} changed while it was edited", p.display()),
            Self::Taken(list) => {
                let parts: Vec<String> = list
                    .iter()
                    .map(|c| format!("{} ({:?})", c.binding, c.source))
                    .collect();
                write!(f, "already bound to something else: {}", parts.join(", "))
            }
            Self::BadKey(why) => f.write_str(why),
            Self::Io { path, reason } => write!(f, "{}: {reason}", path.display()),
        }
    }
}

impl std::error::Error for Error {}

/// Where the files are. Both are the `.../cosmic/<id>/v1` folders themselves.
#[derive(Clone, Debug)]
pub struct Paths {
    /// The user's folder, holding `custom` and `system_actions`.
    pub user: PathBuf,
    /// Folders searched in order for the system `defaults` and `system_actions`.
    pub system: Vec<PathBuf>,
}

impl Paths {
    /// From the XDG config home and the data folders (data home first).
    pub fn from_xdg(config_home: &Path, data_dirs: &[PathBuf]) -> Self {
        let v1 = |base: &Path| base.join("cosmic").join(SHORTCUTS_ID).join("v1");
        Self {
            user: v1(config_home),
            system: data_dirs.iter().map(|d| v1(d)).collect(),
        }
    }

    /// From `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_DATA_DIRS` and `HOME`,
    /// with the usual fallbacks.
    pub fn from_env() -> Option<Self> {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        let home = var("HOME").map(PathBuf::from);
        let config = var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".config")))?;
        let mut data: Vec<PathBuf> = var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".local/share")))
            .into_iter()
            .collect();
        let dirs = var("XDG_DATA_DIRS")
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        data.extend(dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
        Some(Self::from_xdg(&config, &data))
    }

    fn custom(&self) -> PathBuf {
        self.user.join("custom")
    }

    fn actions(&self) -> PathBuf {
        self.user.join("system_actions")
    }

    /// The first system file of that name that exists.
    fn system_file(&self, name: &str) -> Option<PathBuf> {
        self.system
            .iter()
            .map(|d| d.join(name))
            .find(|p| p.is_file())
    }
}

pub(crate) fn ron_string(s: &str) -> String {
    ron::to_string(s).expect("a string always serializes")
}

fn spawn_value(command: &str) -> String {
    format!("Spawn({})", ron_string(command))
}

/// Raw RON text without the whitespace outside strings, for comparing two
/// spellings of one value.
fn squash(raw: &str) -> String {
    let mut out = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for c in raw.chars() {
        if in_string {
            out.push(c);
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if !c.is_whitespace() {
            out.push(c);
        }
    }
    out
}

fn same_ron(a: &str, b: &str) -> bool {
    squash(a) == squash(b)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// The user's `custom` file.
    Custom,
    /// The system `defaults` file.
    Default,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub binding: Binding,
    pub source: Source,
    /// The action as written in the file, such as `System(Screenshot)`.
    pub action: String,
}

/// What a key does now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    Free,
    Bound {
        source: Source,
        action: String,
    },
    /// A `Disable` entry in `custom` switches the key off. `default_action`
    /// is what the system default would do without it.
    Disabled {
        default_action: Option<String>,
    },
}

struct Parsed {
    text: String,
    map: scan::Map,
}

impl Parsed {
    fn key(&self, i: usize) -> &str {
        &self.text[self.map.entries[i].key.clone()]
    }

    fn value(&self, i: usize) -> &str {
        &self.text[self.map.entries[i].value.clone()]
    }

    fn entry_text(&self, i: usize) -> &str {
        let e = &self.map.entries[i];
        &self.text[e.key.start..e.value.end]
    }

    /// The last entry bound to `binding`, as COSMIC's map keeps the last.
    fn find_binding(&self, binding: &Binding) -> Option<usize> {
        (0..self.map.entries.len())
            .rev()
            .find(|&i| Binding::from_ron(self.key(i)).as_ref() == Some(binding))
    }

    fn find_name(&self, name: &str) -> Option<usize> {
        (0..self.map.entries.len())
            .rev()
            .find(|&i| self.key(i) == name)
    }

    fn replace_entry(&mut self, i: usize, new: &str) -> Result<(), String> {
        let e = &self.map.entries[i];
        self.text.replace_range(e.key.start..e.value.end, new);
        self.map = scan::scan(&self.text)?;
        Ok(())
    }

    fn replace_value(&mut self, i: usize, new: &str) -> Result<(), String> {
        let r = self.map.entries[i].value.clone();
        self.text.replace_range(r, new);
        self.map = scan::scan(&self.text)?;
        Ok(())
    }

    fn remove(&mut self, i: usize) -> Result<(), String> {
        self.text = scan::remove_entry(&self.text, &self.map, i);
        self.map = scan::scan(&self.text)?;
        Ok(())
    }

    fn append(&mut self, entry: &str) -> Result<(), String> {
        self.text = scan::append_entry(&self.text, &self.map, entry);
        self.map = scan::scan(&self.text)?;
        Ok(())
    }
}

/// Parses file text; a missing or blank file is an empty map.
fn parse(path: &Path, text: Option<&str>) -> Result<Parsed, Error> {
    let text = text.filter(|t| !t.trim().is_empty()).unwrap_or("{\n}\n");
    scan::scan(text)
        .map(|map| Parsed {
            text: text.to_string(),
            map,
        })
        .map_err(|reason| Error::Unparseable {
            path: path.to_path_buf(),
            reason,
        })
}

fn unparseable(path: &Path) -> impl Fn(String) -> Error + '_ {
    move |reason| Error::Unparseable {
        path: path.to_path_buf(),
        reason,
    }
}

/// Every effective binding: `custom` over `defaults`, last entry wins. An
/// unreadable `defaults` file counts as empty, as COSMIC treats it; an
/// unreadable `custom` file is an error.
fn effective(paths: &Paths) -> Result<Vec<(Binding, Source, String)>, Error> {
    let mut out: Vec<(Binding, Source, String)> = Vec::new();
    let mut add = |p: &Parsed, source: Source| {
        for i in 0..p.map.entries.len() {
            let Some(b) = Binding::from_ron(p.key(i)) else {
                continue;
            };
            let action = p.value(i).to_string();
            match out.iter_mut().find(|(o, s, _)| *o == b && *s == source) {
                Some(slot) => slot.2 = action,
                None => out.push((b, source, action)),
            }
        }
    };
    if let Some(path) = paths.system_file("defaults")
        && let Ok(Some(text)) = files::read(&path)
        && let Ok(p) = parse(&path, Some(&text))
    {
        add(&p, Source::Default);
    }
    let custom = paths.custom();
    let p = parse(&custom, files::read(&custom)?.as_deref())?;
    add(&p, Source::Custom);
    Ok(out)
}

/// What `binding` does now, across the system defaults and the custom file.
pub fn lookup(paths: &Paths, binding: &Binding) -> Result<Lookup, Error> {
    let all = effective(paths)?;
    let find = |s| all.iter().find(|(b, src, _)| b == binding && *src == s);
    let default_action = find(Source::Default).map(|(_, _, a)| a.clone());
    Ok(match find(Source::Custom) {
        Some((_, _, a)) if same_ron(a, "Disable") => Lookup::Disabled { default_action },
        Some((_, _, a)) => Lookup::Bound {
            source: Source::Custom,
            action: a.clone(),
        },
        None => match default_action {
            Some(a) if !same_ron(&a, "Disable") => Lookup::Bound {
                source: Source::Default,
                action: a,
            },
            _ => Lookup::Free,
        },
    })
}

/// The keys that now run `action` (raw text such as `System(Screenshot)`),
/// custom keys included, disabled defaults left out.
pub fn keys_running(paths: &Paths, action: &str) -> Result<Vec<(Binding, Source)>, Error> {
    let all = effective(paths)?;
    Ok(all
        .iter()
        .filter(|(b, src, a)| {
            same_ron(a, action)
                && match src {
                    Source::Custom => true,
                    // A custom entry on the same key takes over.
                    Source::Default => !all.iter().any(|(o, s, _)| o == b && *s == Source::Custom),
                }
        })
        .map(|(b, s, _)| (b.clone(), *s))
        .collect())
}

/// One key to bind to a command.
#[derive(Clone, Debug)]
pub struct Request<'a> {
    pub binding: Binding,
    pub command: &'a str,
    /// Shown in COSMIC Settings next to the shortcut.
    pub description: Option<&'a str>,
    /// Commands that count as the caller's own on this key: replacing one
    /// is no conflict and not a user's binding to remember.
    pub owned: &'a [String],
}

/// A key this crate set, with what it replaced.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyChange {
    /// `Super+Shift+4`.
    pub binding: String,
    /// The action text written, `Spawn("...")`.
    pub ours: String,
    /// The custom entry this replaced, as `key: value` text; `None` when the
    /// key had no custom entry.
    pub previous: Option<String>,
    /// Earlier `ours` values of the same key, from installs that were replaced since.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub was_ours: Vec<String>,
    /// What this change replaced was the caller's own command, so `previous` is not the
    /// user's. Only on a fresh change; a stored receipt never has it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replaced_ours: bool,
}

impl KeyChange {
    /// Whether `value` (raw action text) is something the caller wrote on this key.
    fn is_ours(&self, value: &str) -> bool {
        same_ron(value, &self.ours) || self.was_ours.iter().any(|w| same_ron(value, w))
    }
}

/// A system action this crate pointed at its own command.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionChange {
    pub name: String,
    /// The command written.
    pub ours: String,
    /// The user's own override before; `None` when there was none.
    pub previous: Option<String>,
    /// Earlier `ours` commands of the same action.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub was_ours: Vec<String>,
    /// As [`KeyChange::replaced_ours`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replaced_ours: bool,
}

impl ActionChange {
    fn is_ours(&self, command: &str) -> bool {
        self.ours == command || self.was_ours.iter().any(|w| w == command)
    }
}

/// What a change did, enough to reverse it. The caller stores it
/// ([`Receipt::to_text`]) and passes it to [`undo`]. A run that changed
/// nothing returns an empty receipt: keep the earlier one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub keys: Vec<KeyChange>,
    pub actions: Vec<ActionChange>,
}

impl Receipt {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.actions.is_empty()
    }

    /// Folds `later` into this receipt so that undoing it goes back to what the user had
    /// before the first change. A key or action seen before takes the new `ours` and keeps
    /// the old one in `was_ours`; its `previous` stays unless `later` replaced something that
    /// was not ours, which is then the user's latest state.
    pub fn merge(&mut self, later: Receipt) {
        for mut k in later.keys {
            let replaced_ours = std::mem::take(&mut k.replaced_ours);
            let Some(o) = self.keys.iter_mut().find(|o| o.binding == k.binding) else {
                if replaced_ours {
                    k.previous = None;
                }
                self.keys.push(k);
                continue;
            };
            let previous_was_ours = replaced_ours
                || k.previous
                    .as_deref()
                    .and_then(entry_value)
                    .is_some_and(|v| o.is_ours(&v));
            if !previous_was_ours {
                o.previous = k.previous;
            }
            remember(&mut o.was_ours, &o.ours, &k.ours, k.was_ours);
            o.ours = k.ours;
        }
        for mut a in later.actions {
            let replaced_ours = std::mem::take(&mut a.replaced_ours);
            let Some(o) = self.actions.iter_mut().find(|o| o.name == a.name) else {
                if replaced_ours {
                    a.previous = None;
                }
                self.actions.push(a);
                continue;
            };
            let previous_was_ours =
                replaced_ours || a.previous.as_deref().is_some_and(|p| o.is_ours(p));
            if !previous_was_ours {
                o.previous = a.previous;
            }
            remember(&mut o.was_ours, &o.ours, &a.ours, a.was_ours);
            o.ours = a.ours;
        }
    }

    /// The commands this receipt wrote on `binding`, as plain command text.
    pub fn key_commands(&self, binding: &str) -> Vec<String> {
        self.keys
            .iter()
            .filter(|k| k.binding == binding)
            .flat_map(|k| std::iter::once(&k.ours).chain(&k.was_ours))
            .filter_map(|v| spawn_command(v))
            .collect()
    }

    /// The commands this receipt wrote on the system action `name`.
    pub fn action_commands(&self, name: &str) -> Vec<String> {
        self.actions
            .iter()
            .filter(|a| a.name == name)
            .flat_map(|a| std::iter::once(&a.ours).chain(&a.was_ours))
            .cloned()
            .collect()
    }

    /// Keeps only what `report` says was left alone, so a record that still has work to do
    /// stays and one that is finished can be deleted.
    pub fn keep_left_alone(&mut self, report: &UndoReport) {
        let left = |list: &[(String, Undone)], name: &str| {
            list.iter()
                .any(|(n, u)| n == name && matches!(u, Undone::ChangedByOther { .. }))
        };
        self.keys.retain(|k| left(&report.keys, &k.binding));
        self.actions.retain(|a| left(&report.actions, &a.name));
    }

    pub fn to_text(&self) -> String {
        ron::to_string(self).expect("a receipt always serializes")
    }

    pub fn from_text(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|e| e.to_string())
    }
}

/// Moves `old` (the previous `ours`) into `was_ours` next to `carried`, leaving out `new`.
fn remember(was_ours: &mut Vec<String>, old: &str, new: &str, carried: Vec<String>) {
    for c in std::iter::once(old.to_string()).chain(carried) {
        if c != new && !was_ours.contains(&c) {
            was_ours.push(c);
        }
    }
    was_ours.retain(|c| c != new);
}

/// The command inside `Spawn("...")` action text.
pub fn spawn_command(action: &str) -> Option<String> {
    let inner = action
        .trim()
        .strip_prefix("Spawn")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    ron::from_str::<String>(inner.trim()).ok()
}

/// Binds every request in one write, or none of them. A key that already does
/// something else makes the call fail with [`Error::Taken`] naming each such
/// key and what it runs, unless `replace` is true, which overrides them in
/// `custom` (the default stays in the system file and comes back on undo).
/// A key the user disabled is free. A key already bound to the same command
/// is left alone.
pub fn bind_set(paths: &Paths, requests: &[Request], replace: bool) -> Result<Receipt, Error> {
    check_unique(requests)?;
    let defaults = effective_defaults(paths);
    let path = paths.custom();
    let mut receipt = Receipt::default();
    files::edit(&path, |text| {
        let (new, r) = bind_text(&path, text, &defaults, requests, replace)?;
        receipt = r;
        Ok(Some(new))
    })?;
    Ok(receipt)
}

/// What [`bind_set`] would change, without writing anything.
pub fn plan_bind_set(
    paths: &Paths,
    requests: &[Request],
    replace: bool,
) -> Result<Receipt, Error> {
    check_unique(requests)?;
    let path = paths.custom();
    let text = files::read(&path)?;
    bind_text(
        &path,
        text.as_deref(),
        &effective_defaults(paths),
        requests,
        replace,
    )
    .map(|(_, receipt)| receipt)
}

fn check_unique(requests: &[Request]) -> Result<(), Error> {
    for (i, r) in requests.iter().enumerate() {
        if requests[..i].iter().any(|o| o.binding == r.binding) {
            return Err(Error::BadKey(format!("{} is listed twice", r.binding)));
        }
    }
    Ok(())
}

fn is_owned(request: &Request, action: &str) -> bool {
    spawn_command(action).is_some_and(|c| request.owned.contains(&c))
}

/// The new text of `custom` with every request bound, and what that changed.
fn bind_text(
    path: &Path,
    text: Option<&str>,
    defaults: &[(Binding, String)],
    requests: &[Request],
    replace: bool,
) -> Result<(String, Receipt), Error> {
    let mut p = parse(path, text)?;
    let mut conflicts = Vec::new();
    for r in requests {
        let ours = spawn_value(r.command);
        let existing = p.find_binding(&r.binding);
        let current = match existing {
            Some(i) => Some((Source::Custom, p.value(i).to_string())),
            None => defaults
                .iter()
                .find(|(b, _)| *b == r.binding)
                .map(|(_, a)| (Source::Default, a.clone())),
        };
        if let Some((source, action)) = current
            && !same_ron(&action, "Disable")
            && !same_ron(&action, &ours)
            && !is_owned(r, &action)
            && !replace
        {
            conflicts.push(Conflict {
                binding: r.binding.clone(),
                source,
                action,
            });
        }
    }
    if !conflicts.is_empty() {
        return Err(Error::Taken(conflicts));
    }
    let mut receipt = Receipt::default();
    let bad = unparseable(path);
    for r in requests {
        let ours = spawn_value(r.command);
        let entry = format!("{}: {ours}", r.binding.to_ron(r.description));
        let (previous, replaced_ours) = match p.find_binding(&r.binding) {
            Some(i) if same_ron(p.value(i), &ours) => continue,
            Some(i) => {
                let previous = p.entry_text(i).to_string();
                let replaced_ours = is_owned(r, p.value(i));
                p.replace_entry(i, &entry).map_err(&bad)?;
                (Some(previous), replaced_ours)
            }
            None => {
                p.append(&entry).map_err(&bad)?;
                (None, false)
            }
        };
        receipt.keys.push(KeyChange {
            binding: r.binding.to_string(),
            ours,
            previous,
            was_ours: Vec::new(),
            replaced_ours,
        });
    }
    Ok((p.text, receipt))
}

/// The system defaults as (binding, action) pairs; unreadable means empty.
fn effective_defaults(paths: &Paths) -> Vec<(Binding, String)> {
    let Some(path) = paths.system_file("defaults") else {
        return Vec::new();
    };
    let Ok(Some(text)) = files::read(&path) else {
        return Vec::new();
    };
    let Ok(p) = parse(&path, Some(&text)) else {
        return Vec::new();
    };
    let mut out: Vec<(Binding, String)> = Vec::new();
    for i in 0..p.map.entries.len() {
        if let Some(b) = Binding::from_ron(p.key(i)) {
            match out.iter_mut().find(|(o, _)| *o == b) {
                Some(slot) => slot.1 = p.value(i).to_string(),
                None => out.push((b, p.value(i).to_string())),
            }
        }
    }
    out
}

/// Binds one key to a command; see [`bind_set`].
pub fn bind(
    paths: &Paths,
    binding: &Binding,
    command: &str,
    description: Option<&str>,
    replace: bool,
) -> Result<Receipt, Error> {
    let request = Request {
        binding: binding.clone(),
        command,
        description,
        owned: &[],
    };
    bind_set(paths, &[request], replace)
}

/// What [`undo`] did with one key or action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Undone {
    /// Ours was there and is now back to what it was before.
    Restored,
    /// Nothing of ours was there and it already matches what it was before.
    AlreadyRestored,
    /// Somebody else changed it since; it was left as `current`.
    ChangedByOther { current: Option<String> },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoReport {
    pub keys: Vec<(String, Undone)>,
    pub actions: Vec<(String, Undone)>,
}

/// Reverses a receipt. An entry is put back only while it still holds a command this
/// crate wrote (the receipt's `ours` or any earlier one); anything the user changed
/// since is left alone and reported. Running it twice is harmless.
pub fn undo(paths: &Paths, receipt: &Receipt) -> Result<UndoReport, Error> {
    let mut report = UndoReport::default();
    if !receipt.keys.is_empty() {
        let path = paths.custom();
        files::edit(&path, |text| {
            let (new, outcomes) = undo_keys(&path, text, receipt)?;
            report.keys = outcomes;
            Ok(Some(new))
        })?;
    }
    if !receipt.actions.is_empty() {
        let path = paths.actions();
        files::edit(&path, |text| {
            let (new, outcomes) = undo_actions(&path, text, receipt)?;
            report.actions = outcomes;
            Ok(Some(new))
        })?;
    }
    Ok(report)
}

/// What [`undo`] would report, without writing anything.
pub fn undo_preview(paths: &Paths, receipt: &Receipt) -> Result<UndoReport, Error> {
    let mut report = UndoReport::default();
    if !receipt.keys.is_empty() {
        let path = paths.custom();
        report.keys = undo_keys(&path, files::read(&path)?.as_deref(), receipt)?.1;
    }
    if !receipt.actions.is_empty() {
        let path = paths.actions();
        report.actions = undo_actions(&path, files::read(&path)?.as_deref(), receipt)?.1;
    }
    Ok(report)
}

fn undo_keys(
    path: &Path,
    text: Option<&str>,
    receipt: &Receipt,
) -> Result<(String, Vec<(String, Undone)>), Error> {
    let mut p = parse(path, text)?;
    let bad = unparseable(path);
    let mut outcomes = Vec::new();
    for k in &receipt.keys {
        let binding = Binding::parse_stored(&k.binding)?;
        let found = p.find_binding(&binding);
        let current = found.map(|i| p.value(i).to_string());
        let previous_value = k.previous.as_deref().and_then(entry_value);
        let outcome = match (found, &current) {
            (Some(i), Some(c)) if k.is_ours(c) => {
                match &k.previous {
                    Some(prev) => p.replace_entry(i, prev),
                    None => p.remove(i),
                }
                .map_err(&bad)?;
                Undone::Restored
            }
            (_, c) if same_opt(c.as_deref(), previous_value.as_deref()) => Undone::AlreadyRestored,
            (_, c) => Undone::ChangedByOther { current: c.clone() },
        };
        outcomes.push((k.binding.clone(), outcome));
    }
    Ok((p.text, outcomes))
}

fn undo_actions(
    path: &Path,
    text: Option<&str>,
    receipt: &Receipt,
) -> Result<(String, Vec<(String, Undone)>), Error> {
    let mut p = parse(path, text)?;
    let bad = unparseable(path);
    let mut outcomes = Vec::new();
    for a in &receipt.actions {
        let found = p.find_name(&a.name);
        let current = match found {
            Some(i) => Some(action_string(path, p.value(i))?),
            None => None,
        };
        let outcome = match (found, &current) {
            (Some(i), Some(c)) if a.is_ours(c) => {
                match &a.previous {
                    Some(prev) => p.replace_value(i, &ron_string(prev)),
                    None => p.remove(i),
                }
                .map_err(&bad)?;
                Undone::Restored
            }
            (_, c) if *c == a.previous => Undone::AlreadyRestored,
            (_, c) => Undone::ChangedByOther { current: c.clone() },
        };
        outcomes.push((a.name.clone(), outcome));
    }
    Ok((p.text, outcomes))
}

fn same_opt(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_ron(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The value of a stored `key: value` entry text.
fn entry_value(entry: &str) -> Option<String> {
    let text = format!("{{\n{entry},\n}}");
    let map = scan::scan(&text).ok()?;
    map.entries
        .first()
        .map(|e| text[e.value.clone()].to_string())
}

impl Binding {
    /// Reads a binding this crate wrote into a receipt.
    fn parse_stored(text: &str) -> Result<Self, Error> {
        let words: Vec<&str> = text.split('+').collect();
        let key = words.last().copied().unwrap_or("");
        let ron = format!(
            "(modifiers: [{}], key: {})",
            words[..words.len() - 1].join(", "),
            ron_string(key)
        );
        Self::from_ron(&ron).ok_or_else(|| Error::BadKey(format!("receipt key {text:?}")))
    }
}

/// Unbinds `binding` only while it still runs `command` (an entry we
/// wrote). Returns [`Undone::Restored`] when removed,
/// [`Undone::AlreadyRestored`] when no custom entry exists and
/// [`Undone::ChangedByOther`] when the key now does something else.
pub fn unbind(paths: &Paths, binding: &Binding, command: &str) -> Result<Undone, Error> {
    let receipt = Receipt {
        keys: vec![KeyChange {
            binding: binding.to_string(),
            ours: spawn_value(command),
            ..KeyChange::default()
        }],
        actions: Vec::new(),
    };
    let mut report = undo(paths, &receipt)?;
    Ok(report.keys.remove(0).1)
}

fn valid_action_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A `system_actions` value as a string.
fn action_string(path: &Path, raw: &str) -> Result<String, Error> {
    ron::from_str::<String>(raw).map_err(|e| Error::Unparseable {
        path: path.to_path_buf(),
        reason: format!("a system action is not a string: {e}"),
    })
}

/// The command a system action runs now: the user's override, else the
/// system's, else `None`.
pub fn system_action(paths: &Paths, name: &str) -> Result<Option<String>, Error> {
    let find = |path: &Path| -> Result<Option<String>, Error> {
        let p = parse(path, files::read(path)?.as_deref())?;
        p.find_name(name)
            .map(|i| action_string(path, p.value(i)))
            .transpose()
    };
    if let Some(v) = find(&paths.actions())? {
        return Ok(Some(v));
    }
    Ok(paths
        .system_file("system_actions")
        .and_then(|p| find(&p).ok().flatten()))
}

/// Points the system action `name` (such as `Screenshot`) at `command`,
/// keeping the user's other entries. The receipt holds the user's earlier
/// override. Already pointing at `command` is a no-op with an empty receipt.
/// `owned` lists commands that count as the caller's own: replacing one is
/// not the user's override to remember.
pub fn take_over(
    paths: &Paths,
    name: &str,
    command: &str,
    owned: &[String],
) -> Result<Receipt, Error> {
    let path = paths.actions();
    let mut receipt = Receipt::default();
    files::edit(&path, |text| {
        let (new, r) = take_over_text(&path, text, name, command, owned)?;
        receipt = r;
        Ok(new)
    })?;
    Ok(receipt)
}

/// What [`take_over`] would change, without writing anything.
pub fn plan_take_over(
    paths: &Paths,
    name: &str,
    command: &str,
    owned: &[String],
) -> Result<Receipt, Error> {
    let path = paths.actions();
    let text = files::read(&path)?;
    take_over_text(&path, text.as_deref(), name, command, owned).map(|(_, r)| r)
}

fn take_over_text(
    path: &Path,
    text: Option<&str>,
    name: &str,
    command: &str,
    owned: &[String],
) -> Result<(Option<String>, Receipt), Error> {
    if !valid_action_name(name) {
        return Err(Error::BadKey(format!(
            "{name:?} is not a system action name"
        )));
    }
    let mut p = parse(path, text)?;
    let bad = unparseable(path);
    let found = p.find_name(name);
    let previous = match found {
        Some(i) => Some(action_string(path, p.value(i))?),
        None => None,
    };
    if previous.as_deref() == Some(command) {
        return Ok((None, Receipt::default()));
    }
    let value = ron_string(command);
    match found {
        Some(i) => p.replace_value(i, &value).map_err(&bad)?,
        None => p.append(&format!("{name}: {value}")).map_err(&bad)?,
    }
    let replaced_ours = previous.as_ref().is_some_and(|c| owned.contains(c));
    let receipt = Receipt {
        keys: Vec::new(),
        actions: vec![ActionChange {
            name: name.to_string(),
            ours: command.to_string(),
            previous,
            was_ours: Vec::new(),
            replaced_ours,
        }],
    };
    Ok((Some(p.text), receipt))
}
