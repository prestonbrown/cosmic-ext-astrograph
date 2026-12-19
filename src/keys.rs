//! `keys install | remove | status`: binds Super + Shift + S and takes over COSMIC's Screenshot action, through
//! `cosmic-shortcuts`, and remembers how to undo it.
//!
//! The undo record (a `Receipt`) is stored in the state folder. Later installs merge into it, so `remove` goes
//! back to what the user had before the first install.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use cosmic_shortcuts::{Binding, Error, Lookup, Paths, Receipt, Undone};

pub const BINARY: &str = env!("CARGO_PKG_NAME");
const RECEIPT_FILE: &str = "shortcuts-receipt";
const SCREENSHOT_ACTION: &str = "Screenshot";
const DESCRIPTION: &str = "Astrograph";

/// Directories every session's PATH has.
const SYSTEM_PATH: [&str; 3] = ["/usr/local/bin", "/usr/bin", "/bin"];

/// What one key should run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub key: &'static str,
    pub verb: &'static str,
}

/// Super + Shift + S, plus the Mac-style trio when asked.
pub fn wanted(mac: bool) -> Vec<Want> {
    let mut keys = vec![Want {
        key: "Super+Shift+S",
        verb: "region",
    }];
    if mac {
        keys.extend([
            Want {
                key: "Super+Shift+3",
                verb: "screen",
            },
            Want {
                key: "Super+Shift+4",
                verb: "region",
            },
            Want {
                key: "Super+Shift+5",
                verb: "region",
            },
        ]);
    }
    keys
}

/// The command to bind: the bare name when `exe` is the one a system PATH finds, else its absolute path.
pub fn command_base(exe: &Path, system_dirs: &[&str]) -> Result<String, String> {
    let canonical = exe
        .canonicalize()
        .map_err(|e| format!("cannot find the program: {e}"))?;
    let on_path = system_dirs.iter().any(|d| {
        Path::new(d)
            .join(BINARY)
            .canonicalize()
            .is_ok_and(|p| p == canonical)
    });
    if on_path {
        return Ok(BINARY.to_owned());
    }
    let text = canonical.to_string_lossy().into_owned();
    if text
        .chars()
        .any(|c| c.is_whitespace() || "\"'\\".contains(c))
    {
        return Err(format!(
            "the program's path has spaces or quotes in it, which a shortcut command cannot hold; install it in {} instead",
            SYSTEM_PATH[0]
        ));
    }
    Ok(text)
}

/// Where everything is, so tests can point it at a scratch folder.
pub struct Setup {
    pub paths: Paths,
    pub receipt: PathBuf,
    /// The command base from [`command_base`].
    pub program: String,
}

impl Setup {
    pub fn from_env() -> Result<Setup, String> {
        let paths = Paths::from_env().ok_or("no HOME or XDG_CONFIG_HOME")?;
        let dir = crate::log::state_dir().ok_or("no HOME or XDG_STATE_HOME")?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(Setup {
            paths,
            receipt: dir.join(RECEIPT_FILE),
            program: command_base(&exe, &SYSTEM_PATH)?,
        })
    }

    fn command(&self, verb: &str) -> String {
        format!("{} {verb}", self.program)
    }
}

fn read_receipt(path: &Path) -> Result<Option<Receipt>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Receipt::from_text(&text)
            .map(Some)
            .map_err(|e| format!("{} is damaged ({e}); it was left alone", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// Writes the receipt through a temp file, so a crash never leaves half of one.
fn write_receipt(path: &Path, receipt: &Receipt) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| io::Error::other("no folder"))?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".receipt-{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(receipt.to_text().as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// The lines `install` prints, and whether anything was refused.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub lines: Vec<String>,
    pub refused: bool,
}

pub fn install(setup: &Setup, replace: bool, mac: bool) -> Result<Report, String> {
    let mut report = Report::default();
    let mut receipt = Receipt::default();
    for want in wanted(mac) {
        let binding = Binding::parse(want.key).map_err(|e| e.to_string())?;
        let command = setup.command(want.verb);
        match cosmic_shortcuts::bind(&setup.paths, &binding, &command, Some(DESCRIPTION), replace) {
            Ok(r) => {
                report.lines.push(if r.keys.is_empty() {
                    format!("{} already runs `{command}`", want.key)
                } else {
                    format!("{} now runs `{command}`", want.key)
                });
                receipt.merge(r);
            }
            Err(Error::Taken(conflicts)) => {
                report.refused = true;
                for c in conflicts {
                    report.lines.push(format!(
                        "{} is already bound to {} ({}); not replaced, use --replace to take it",
                        c.binding,
                        c.action,
                        match c.source {
                            cosmic_shortcuts::Source::Custom => "your shortcuts",
                            cosmic_shortcuts::Source::Default => "COSMIC's defaults",
                        }
                    ));
                }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let command = setup.command("region");
    let previous = cosmic_shortcuts::system_action(&setup.paths, SCREENSHOT_ACTION)
        .map_err(|e| e.to_string())?;
    match cosmic_shortcuts::take_over(&setup.paths, SCREENSHOT_ACTION, &command) {
        Ok(r) => {
            report.lines.push(if r.is_empty() {
                format!("The Screenshot action (Print Screen) already runs `{command}`")
            } else {
                format!(
                    "The Screenshot action (Print Screen) now runs `{command}`{}",
                    previous
                        .map(|p| format!(" instead of `{p}`"))
                        .unwrap_or_default()
                )
            });
            receipt.merge(r);
        }
        Err(e) => return Err(e.to_string()),
    }
    if !receipt.is_empty() {
        let mut stored = read_receipt(&setup.receipt)?.unwrap_or_default();
        stored.merge(receipt);
        write_receipt(&setup.receipt, &stored)
            .map_err(|e| format!("cannot store the undo record: {e}"))?;
    }
    Ok(report)
}

pub fn remove(setup: &Setup) -> Result<Vec<String>, String> {
    let Some(receipt) = read_receipt(&setup.receipt)? else {
        return Ok(vec![
            "Nothing to remove: Astrograph has not changed any shortcuts.".into(),
        ]);
    };
    let report = cosmic_shortcuts::undo(&setup.paths, &receipt).map_err(|e| e.to_string())?;
    let mut lines = Vec::new();
    let mut left = false;
    for (what, done) in report.keys.iter().map(|(k, u)| (k.clone(), u)).chain(
        report
            .actions
            .iter()
            .map(|(a, u)| (format!("the {a} action"), u)),
    ) {
        match done {
            Undone::Restored => lines.push(format!("{what}: put back")),
            Undone::AlreadyRestored => lines.push(format!("{what}: already as it was")),
            Undone::ChangedByOther { .. } => {
                left = true;
                lines.push(format!("{what}: changed by you since, left alone"));
            }
        }
    }
    fs::remove_file(&setup.receipt).map_err(|e| format!("cannot delete the undo record: {e}"))?;
    if left {
        lines.push("Entries you changed since were left as they are.".into());
    }
    Ok(lines)
}

pub fn status(setup: &Setup, mac: bool) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    for want in wanted(mac) {
        let binding = Binding::parse(want.key).map_err(|e| e.to_string())?;
        let ours = setup.command(want.verb);
        let state = match cosmic_shortcuts::lookup(&setup.paths, &binding)
            .map_err(|e| e.to_string())?
        {
            Lookup::Free => "free".to_owned(),
            Lookup::Bound { action, .. } if action.contains(&ours) => "runs Astrograph".to_owned(),
            Lookup::Bound { action, .. } => format!("bound to {action}"),
            Lookup::Disabled { .. } => "switched off".to_owned(),
        };
        lines.push(format!("{}: {state}", want.key));
    }
    let action = cosmic_shortcuts::system_action(&setup.paths, SCREENSHOT_ACTION)
        .map_err(|e| e.to_string())?;
    lines.push(format!(
        "Screenshot action (Print Screen): {}",
        match action {
            Some(c) if c == setup.command("region") => "runs Astrograph".to_owned(),
            Some(c) => format!("runs `{c}`"),
            None => "not set".to_owned(),
        }
    ));
    lines.push(match read_receipt(&setup.receipt)? {
        Some(r) => format!(
            "Undo record: {} keys and {} actions stored",
            r.keys.len(),
            r.actions.len()
        ),
        None => "Undo record: none".to_owned(),
    });
    Ok(lines)
}

/// Whether Super + Shift + S and the Print Screen action already start Astrograph.
pub fn is_set_up(setup: &Setup) -> bool {
    let ours = setup.command("region");
    let Ok(binding) = Binding::parse(wanted(false)[0].key) else {
        return false;
    };
    let key_ok = matches!(
        cosmic_shortcuts::lookup(&setup.paths, &binding),
        Ok(Lookup::Bound { action, .. }) if action.contains(&ours)
    );
    let action_ok = matches!(
        cosmic_shortcuts::system_action(&setup.paths, SCREENSHOT_ACTION),
        Ok(Some(c)) if c == ours
    );
    key_ok && action_ok
}

/// The `keys` subcommand. Returns the exit code.
pub fn run(args: &[&str]) -> i32 {
    let setup = match Setup::from_env() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cosmic-ext-astrograph: {e}");
            return 1;
        }
    };
    let flag = |name: &str| args.iter().skip(1).any(|a| *a == name);
    let known = |allowed: &[&str]| args.iter().skip(1).all(|a| allowed.contains(a));
    let result = match args.first().copied() {
        Some("install") if known(&["--replace", "--mac"]) => {
            install(&setup, flag("--replace"), flag("--mac")).map(|r| {
                let code = i32::from(r.refused);
                (r.lines, code)
            })
        }
        Some("remove") if known(&[]) => remove(&setup).map(|l| (l, 0)),
        Some("status") if known(&["--mac"]) => status(&setup, flag("--mac")).map(|l| (l, 0)),
        _ => {
            eprintln!(
                "usage: cosmic-ext-astrograph keys install [--replace] [--mac] | remove | status"
            );
            return 2;
        }
    };
    match result {
        Ok((lines, code)) => {
            for l in lines {
                println!("{l}");
            }
            code
        }
        Err(e) => {
            eprintln!("cosmic-ext-astrograph: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env {
        _dir: tempfile::TempDir,
        setup: Setup,
    }

    fn env() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let setup = Setup {
            paths: Paths {
                user: dir.path().join("config/v1"),
                system: vec![dir.path().join("data/v1")],
            },
            receipt: dir.path().join("state/receipt"),
            program: "cosmic-ext-astrograph".into(),
        };
        Env { _dir: dir, setup }
    }

    impl Env {
        fn put(&self, path: &Path, text: &str) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fn custom(&self) -> String {
            fs::read_to_string(self.setup.paths.user.join("custom")).unwrap_or_default()
        }
        fn actions(&self) -> String {
            fs::read_to_string(self.setup.paths.user.join("system_actions")).unwrap_or_default()
        }
    }

    const OTHER_S: &str =
        "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"someone-else\"),\n}\n";

    #[test]
    fn install_binds_super_shift_s_and_takes_over_the_screenshot_action() {
        let e = env();
        let report = install(&e.setup, false, false).unwrap();
        assert_eq!(
            e.custom(),
            "{\n    (modifiers: [Super, Shift], key: \"s\", description: Some(\"Astrograph\")): Spawn(\"cosmic-ext-astrograph region\"),\n}\n"
        );
        assert_eq!(
            e.actions(),
            "{\n    Screenshot: \"cosmic-ext-astrograph region\",\n}\n"
        );
        assert!(!report.refused);
        assert_eq!(
            report.lines,
            vec![
                "Super+Shift+S now runs `cosmic-ext-astrograph region`",
                "The Screenshot action (Print Screen) now runs `cosmic-ext-astrograph region`"
            ]
        );
        assert!(e.setup.receipt.exists());
    }

    #[test]
    fn the_mac_option_adds_the_three_number_keys() {
        let e = env();
        install(&e.setup, false, true).unwrap();
        assert_eq!(
            e.custom(),
            "{\n    (modifiers: [Super, Shift], key: \"s\", description: Some(\"Astrograph\")): Spawn(\"cosmic-ext-astrograph region\"),\n    (modifiers: [Super, Shift], key: \"3\", description: Some(\"Astrograph\")): Spawn(\"cosmic-ext-astrograph screen\"),\n    (modifiers: [Super, Shift], key: \"4\", description: Some(\"Astrograph\")): Spawn(\"cosmic-ext-astrograph region\"),\n    (modifiers: [Super, Shift], key: \"5\", description: Some(\"Astrograph\")): Spawn(\"cosmic-ext-astrograph region\"),\n}\n"
        );
    }

    #[test]
    fn a_taken_key_is_reported_and_left_alone_but_the_action_is_still_taken_over() {
        let e = env();
        e.put(&e.setup.paths.user.join("custom"), OTHER_S);
        let report = install(&e.setup, false, false).unwrap();
        assert!(report.refused);
        assert_eq!(e.custom(), OTHER_S);
        assert_eq!(
            report.lines[0],
            "Super+Shift+s is already bound to Spawn(\"someone-else\") (your shortcuts); not replaced, use --replace to take it"
        );
        assert_eq!(
            e.actions(),
            "{\n    Screenshot: \"cosmic-ext-astrograph region\",\n}\n"
        );
    }

    #[test]
    fn replace_takes_a_taken_key_and_remove_gives_it_back() {
        let e = env();
        e.put(&e.setup.paths.user.join("custom"), OTHER_S);
        let report = install(&e.setup, true, false).unwrap();
        assert!(!report.refused);
        assert!(e.custom().contains("cosmic-ext-astrograph region"));
        assert!(!e.custom().contains("someone-else"));
        let lines = remove(&e.setup).unwrap();
        assert_eq!(e.custom(), OTHER_S);
        assert_eq!(lines[0], "Super+Shift+s: put back");
        assert!(!e.setup.receipt.exists());
    }

    #[test]
    fn remove_restores_the_users_own_screenshot_command() {
        let e = env();
        e.put(
            &e.setup.paths.user.join("system_actions"),
            "{\n    Screenshot: \"flameshot gui\",\n}\n",
        );
        let report = install(&e.setup, false, false).unwrap();
        assert!(report.lines[1].ends_with("instead of `flameshot gui`"));
        remove(&e.setup).unwrap();
        assert_eq!(e.actions(), "{\n    Screenshot: \"flameshot gui\",\n}\n");
    }

    #[test]
    fn a_later_install_merges_into_the_stored_undo_record() {
        let e = env();
        e.put(&e.setup.paths.user.join("custom"), "{\n}\n");
        install(&e.setup, false, false).unwrap();
        install(&e.setup, false, true).unwrap();
        let stored = read_receipt(&e.setup.receipt).unwrap().unwrap();
        let keys: Vec<&str> = stored.keys.iter().map(|k| k.binding.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                "Super+Shift+s",
                "Super+Shift+3",
                "Super+Shift+4",
                "Super+Shift+5"
            ]
        );
        assert_eq!(stored.actions.len(), 1);
        assert_eq!(stored.actions[0].previous, None);
        remove(&e.setup).unwrap();
        assert!(!e.custom().contains("Spawn"), "{}", e.custom());
        assert!(!e.actions().contains("Screenshot"), "{}", e.actions());
    }

    #[test]
    fn installing_twice_changes_nothing_the_second_time() {
        let e = env();
        install(&e.setup, false, false).unwrap();
        let (custom, actions) = (e.custom(), e.actions());
        let again = install(&e.setup, false, false).unwrap();
        assert_eq!((e.custom(), e.actions()), (custom, actions));
        assert!(again.lines[0].contains("already runs"), "{:?}", again.lines);
        assert!(again.lines[1].contains("already runs"), "{:?}", again.lines);
        assert!(!again.refused);
        // The record from the first run still undoes everything.
        remove(&e.setup).unwrap();
        assert!(!e.custom().contains("Spawn"));
    }

    #[test]
    fn a_key_the_user_changed_after_install_is_left_alone_on_remove_and_said_so() {
        let e = env();
        install(&e.setup, false, false).unwrap();
        e.put(&e.setup.paths.user.join("custom"), OTHER_S);
        let lines = remove(&e.setup).unwrap();
        assert_eq!(e.custom(), OTHER_S);
        assert_eq!(lines[0], "Super+Shift+s: changed by you since, left alone");
        assert_eq!(
            lines.last().unwrap(),
            "Entries you changed since were left as they are."
        );
        assert!(
            !e.actions().contains("Screenshot"),
            "the action was ours and is given back"
        );
    }

    #[test]
    fn remove_without_a_record_says_there_is_nothing_to_do() {
        let e = env();
        assert_eq!(
            remove(&e.setup).unwrap(),
            vec!["Nothing to remove: Astrograph has not changed any shortcuts."]
        );
    }

    #[test]
    fn a_damaged_undo_record_is_never_overwritten_or_deleted() {
        let e = env();
        e.put(&e.setup.receipt, "not a receipt");
        assert!(
            install(&e.setup, false, false)
                .unwrap_err()
                .contains("damaged")
        );
        assert!(remove(&e.setup).unwrap_err().contains("damaged"));
        assert_eq!(
            fs::read_to_string(&e.setup.receipt).unwrap(),
            "not a receipt"
        );
    }

    #[test]
    fn status_tells_each_key_apart() {
        let e = env();
        assert_eq!(
            status(&e.setup, false).unwrap(),
            vec![
                "Super+Shift+S: free",
                "Screenshot action (Print Screen): not set",
                "Undo record: none"
            ]
        );
        install(&e.setup, false, false).unwrap();
        assert_eq!(
            status(&e.setup, false).unwrap(),
            vec![
                "Super+Shift+S: runs Astrograph",
                "Screenshot action (Print Screen): runs Astrograph",
                "Undo record: 1 keys and 1 actions stored"
            ]
        );
        e.put(&e.setup.paths.user.join("custom"), OTHER_S);
        assert_eq!(
            status(&e.setup, false).unwrap()[0],
            "Super+Shift+S: bound to Spawn(\"someone-else\")"
        );
    }

    #[test]
    fn a_program_found_on_the_system_path_is_named_bare() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("usr-bin");
        fs::create_dir(&bin).unwrap();
        let exe = bin.join(BINARY);
        fs::write(&exe, b"").unwrap();
        let sys = [bin.to_str().unwrap()];
        assert_eq!(command_base(&exe, &sys).unwrap(), BINARY);
    }

    #[test]
    fn a_program_elsewhere_is_named_by_its_absolute_path() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(BINARY);
        fs::write(&exe, b"").unwrap();
        let empty = dir.path().join("empty");
        fs::create_dir(&empty).unwrap();
        let got = command_base(&exe, &[empty.to_str().unwrap()]).unwrap();
        assert_eq!(got, exe.canonicalize().unwrap().to_str().unwrap());
        assert!(got.starts_with('/'));
    }

    #[test]
    fn a_path_with_a_space_cannot_be_a_shortcut_command() {
        let dir = tempfile::tempdir().unwrap();
        let odd = dir.path().join("my programs");
        fs::create_dir(&odd).unwrap();
        let exe = odd.join(BINARY);
        fs::write(&exe, b"").unwrap();
        assert!(
            command_base(&exe, &[])
                .unwrap_err()
                .contains("spaces or quotes")
        );
    }

    #[test]
    fn an_unparseable_shortcuts_file_is_an_error_and_untouched() {
        let e = env();
        e.put(&e.setup.paths.user.join("custom"), "this is ( not a map");
        assert!(install(&e.setup, false, false).is_err());
        assert_eq!(e.custom(), "this is ( not a map");
        assert!(!e.setup.receipt.exists());
    }

    #[test]
    fn the_keys_count_as_set_up_only_when_both_the_chord_and_the_action_are_ours() {
        let e = env();
        assert!(!is_set_up(&e.setup));
        install(&e.setup, false, false).unwrap();
        assert!(is_set_up(&e.setup));
        fs::remove_file(e.setup.paths.user.join("system_actions")).unwrap();
        assert!(
            !is_set_up(&e.setup),
            "the Print Screen action is not ours any more"
        );
    }

    #[test]
    fn keys_taken_by_another_program_are_not_set_up() {
        let e = env();
        e.put(&e.setup.paths.user.join("custom"), OTHER_S);
        assert!(!is_set_up(&e.setup));
    }
}
