//! Behavior of the public API against files on disk. Every expected file is
//! written out by hand.

use cosmic_shortcuts::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

struct Env {
    root: PathBuf,
    paths: Paths,
}

impl Env {
    fn new() -> Self {
        let root = std::env::temp_dir()
            .join("cosmic-shortcuts-tests")
            .join(format!(
                "it-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths {
            user: root.join("config/v1"),
            system: vec![root.join("data1/v1"), root.join("data2/v1")],
        };
        std::fs::create_dir_all(&root).unwrap();
        Self { root, paths }
    }

    fn custom(&self) -> PathBuf {
        self.paths.user.join("custom")
    }

    fn actions(&self) -> PathBuf {
        self.paths.user.join("system_actions")
    }

    fn put(&self, path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn custom_text(&self) -> String {
        std::fs::read_to_string(self.custom()).unwrap()
    }

    fn actions_text(&self) -> String {
        std::fs::read_to_string(self.actions()).unwrap()
    }

    fn defaults(&self, text: &str) {
        self.put(&self.paths.system[1].join("defaults"), text);
    }

    /// Files and folders left in the user's folder.
    fn leftovers(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.paths.user)
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn key(text: &str) -> Binding {
    Binding::parse(text).unwrap()
}

/// The shape of the real defaults file, trimmed.
const DEFAULTS: &str = r#"{
    (modifiers: [Super, Shift], key: "3"): MoveToWorkspace(3),
    (modifiers: [Super, Shift], key: "4"): MoveToWorkspace(4),
    (modifiers: [Super, Shift], key: "5"): MoveToWorkspace(5),
    (modifiers: [Super, Shift], key: "q"): Disable,
    (modifiers: [], key: "Print"): System(Screenshot),
    (modifiers: [Super], key: "q"): Close,
}
"#;

/// The author's real custom file: one key on a system action.
const ALT_SHIFT_4: &str = "{
    (
        modifiers: [
            Alt,
            Shift,
        ],
        key: \"4\",
    ): System(Screenshot),
}";

const MESSY: &str = r#"// my shortcuts
{
    // terminal
    (modifiers: [Super], key: "t"): Spawn("ghostty"),   // keep
    (modifiers: [Ctrl, Alt], key: "x", description: Some("future")): SomethingNew(Thing(3), "a\"b"),
    /* block */
    (modifiers: [Super, Shift], key: "q"): Disable
}
"#;

fn spawn(b: &str, command: &'static str) -> Request<'static> {
    Request {
        binding: key(b),
        command,
        description: None,
        owned: &[],
    }
}

// ---- files that are missing, empty or odd ----

#[test]
fn a_missing_file_is_created_with_the_one_entry() {
    let env = Env::new();
    let r = bind(
        &env.paths,
        &key("Super+Shift+S"),
        "astrograph",
        Some("Astrograph"),
        false,
    )
    .unwrap();
    assert_eq!(
        env.custom_text(),
        "{\n    (modifiers: [Super, Shift], key: \"s\", description: Some(\"Astrograph\")): Spawn(\"astrograph\"),\n}\n"
    );
    assert_eq!(r.keys.len(), 1);
    assert_eq!(env.leftovers(), vec!["custom"]);
}

#[test]
fn empty_and_blank_and_bare_map_files_get_the_entry_in_a_clean_layout() {
    for (before, after) in [
        (
            "",
            "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"a\"),\n}\n",
        ),
        (
            "  \n\n",
            "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"a\"),\n}\n",
        ),
        (
            "{}",
            "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"a\"),\n}",
        ),
        (
            "{\n}\n",
            "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"a\"),\n}\n",
        ),
    ] {
        let env = Env::new();
        env.put(&env.custom(), before);
        bind(&env.paths, &key("Super+Shift+s"), "a", None, false).unwrap();
        assert_eq!(env.custom_text(), after, "from {before:?}");
    }
}

#[test]
fn everything_not_ours_survives_byte_for_byte_and_undo_returns_the_original() {
    let env = Env::new();
    env.put(&env.custom(), MESSY);
    let r = bind(&env.paths, &key("Super+Shift+S"), "astrograph", None, false).unwrap();
    assert_eq!(
        env.custom_text(),
        r#"// my shortcuts
{
    // terminal
    (modifiers: [Super], key: "t"): Spawn("ghostty"),   // keep
    (modifiers: [Ctrl, Alt], key: "x", description: Some("future")): SomethingNew(Thing(3), "a\"b"),
    /* block */
    (modifiers: [Super, Shift], key: "q"): Disable,
    (modifiers: [Super, Shift], key: "s"): Spawn("astrograph"),
}
"#
    );
    let report = undo(&env.paths, &r).unwrap();
    assert_eq!(report.keys[0].1, Undone::Restored);
    // The missing comma after the last entry is the one difference: the entry
    // that was last gained a comma when ours was appended.
    assert_eq!(
        env.custom_text(),
        MESSY.replace("Disable\n}", "Disable,\n}")
    );
}

#[test]
fn a_file_that_does_not_parse_is_never_rewritten() {
    for broken in [
        "{ (modifiers: [Alt], key: ",
        "(modifiers: [Alt], key: \"x\"): Close",
        "{ \"a\" }",
        "{ (modifiers: [Alt], key: \"x\"): Close, ) }",
        "[1, 2]",
    ] {
        let env = Env::new();
        env.put(&env.custom(), broken);
        let err = bind(&env.paths, &key("Super+Shift+S"), "a", None, false).unwrap_err();
        assert!(
            matches!(err, Error::Unparseable { .. }),
            "{broken:?}: {err:?}"
        );
        assert_eq!(env.custom_text(), broken);
        let receipt = Receipt {
            keys: vec![KeyChange {
                binding: "Super+Shift+S".into(),
                ours: "Spawn(\"a\")".into(),
                ..KeyChange::default()
            }],
            actions: vec![],
        };
        assert!(undo(&env.paths, &receipt).is_err());
        assert!(lookup(&env.paths, &key("Super+q")).is_err());
        assert_eq!(env.custom_text(), broken);
        assert_eq!(env.leftovers(), vec!["custom"]);
    }
    let env = Env::new();
    env.put(&env.actions(), "( Launcher: \"x\" )");
    assert!(take_over(&env.paths, "Screenshot", "a", &[]).is_err());
    assert_eq!(env.actions_text(), "( Launcher: \"x\" )");
}

#[test]
fn a_file_that_is_not_utf8_is_left_alone() {
    let env = Env::new();
    std::fs::create_dir_all(&env.paths.user).unwrap();
    std::fs::write(env.custom(), [b'{', 0xff, 0xfe, b'}']).unwrap();
    assert!(bind(&env.paths, &key("Super+Shift+S"), "a", None, false).is_err());
    assert_eq!(
        std::fs::read(env.custom()).unwrap(),
        vec![b'{', 0xff, 0xfe, b'}']
    );
}

// ---- what a key does now ----

#[test]
fn lookup_finds_defaults_custom_and_free_keys() {
    let env = Env::new();
    env.defaults(DEFAULTS);
    env.put(&env.custom(), ALT_SHIFT_4);
    assert_eq!(
        lookup(&env.paths, &key("Super+Shift+3")).unwrap(),
        Lookup::Bound {
            source: Source::Default,
            action: "MoveToWorkspace(3)".into()
        }
    );
    assert_eq!(
        lookup(&env.paths, &key("Alt+Shift+4")).unwrap(),
        Lookup::Bound {
            source: Source::Custom,
            action: "System(Screenshot)".into()
        }
    );
    assert_eq!(
        lookup(&env.paths, &key("Super+Shift+s")).unwrap(),
        Lookup::Free
    );
    // A disabled default is free, and says what it was.
    assert_eq!(
        lookup(&env.paths, &key("Super+Shift+q")).unwrap(),
        Lookup::Free
    );
}

#[test]
fn modifier_order_and_key_case_do_not_hide_a_key() {
    let env = Env::new();
    env.put(
        &env.custom(),
        "{ (modifiers: [Shift, Alt], key: \"Q\"): Spawn(\"theirs\") }",
    );
    for text in ["alt+shift+q", "Shift+Alt+Q", "SHIFT+ALT+q"] {
        assert_eq!(
            lookup(&env.paths, &key(text)).unwrap(),
            Lookup::Bound {
                source: Source::Custom,
                action: "Spawn(\"theirs\")".into()
            },
            "{text}"
        );
    }
    assert!(matches!(
        bind(&env.paths, &key("Alt+Shift+Q"), "a", None, false),
        Err(Error::Taken(_))
    ));
}

#[test]
fn an_action_this_crate_does_not_know_still_counts_as_taken() {
    let env = Env::new();
    env.put(
        &env.custom(),
        "{ (modifiers: [Super], key: \"y\"): BrandNewAction(Deep(1, \"x\")) }",
    );
    assert_eq!(
        lookup(&env.paths, &key("Super+y")).unwrap(),
        Lookup::Bound {
            source: Source::Custom,
            action: "BrandNewAction(Deep(1, \"x\"))".into()
        }
    );
    let err = bind(&env.paths, &key("Super+y"), "a", None, false).unwrap_err();
    let Error::Taken(c) = err else { panic!() };
    assert_eq!(c[0].action, "BrandNewAction(Deep(1, \"x\"))");
}

#[test]
fn the_first_system_folder_with_a_defaults_file_wins() {
    let env = Env::new();
    env.put(
        &env.paths.system[0].join("defaults"),
        "{ (modifiers: [Super], key: \"w\"): Close }",
    );
    env.defaults("{ (modifiers: [Super], key: \"w\"): Maximize }");
    assert_eq!(
        lookup(&env.paths, &key("Super+w")).unwrap(),
        Lookup::Bound {
            source: Source::Default,
            action: "Close".into()
        }
    );
}

#[test]
fn keys_that_run_a_system_action_include_custom_ones_and_skip_overridden_defaults() {
    let env = Env::new();
    env.defaults(DEFAULTS);
    env.put(&env.custom(), ALT_SHIFT_4);
    let mut keys: Vec<String> = keys_running(&env.paths, "System(Screenshot)")
        .unwrap()
        .iter()
        .map(|(b, s)| format!("{b} {s:?}"))
        .collect();
    keys.sort();
    assert_eq!(keys, vec!["Alt+Shift+4 Custom", "Print Default"]);
    env.put(
        &env.custom(),
        "{ (modifiers: [], key: \"print\"): Disable, (modifiers: [Alt, Shift], key: \"4\"): System( Screenshot ) }",
    );
    let keys: Vec<String> = keys_running(&env.paths, "System(Screenshot)")
        .unwrap()
        .iter()
        .map(|(b, _)| b.to_string())
        .collect();
    assert_eq!(keys, vec!["Alt+Shift+4"]);
}

// ---- binding ----

#[test]
fn a_taken_key_is_refused_naming_what_has_it_and_nothing_is_written() {
    let env = Env::new();
    env.defaults(DEFAULTS);
    env.put(&env.custom(), ALT_SHIFT_4);
    let Error::Taken(c) = bind(&env.paths, &key("Shift+Alt+4"), "a", None, false).unwrap_err()
    else {
        panic!()
    };
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].source, Source::Custom);
    assert_eq!(c[0].action, "System(Screenshot)");
    let Error::Taken(c) = bind(&env.paths, &key("Super+Shift+3"), "a", None, false).unwrap_err()
    else {
        panic!()
    };
    assert_eq!(
        (c[0].source, c[0].action.as_str()),
        (Source::Default, "MoveToWorkspace(3)")
    );
    assert_eq!(env.custom_text(), ALT_SHIFT_4);
    assert_eq!(env.leftovers(), vec!["custom"]);
}

#[test]
fn replacing_a_custom_entry_keeps_its_place_and_undo_brings_it_back_exactly() {
    let env = Env::new();
    env.put(&env.custom(), ALT_SHIFT_4);
    let r = bind(
        &env.paths,
        &key("Alt+Shift+4"),
        "astrograph --region",
        None,
        true,
    )
    .unwrap();
    assert_eq!(
        env.custom_text(),
        "{\n    (modifiers: [Alt, Shift], key: \"4\"): Spawn(\"astrograph --region\"),\n}"
    );
    assert_eq!(undo(&env.paths, &r).unwrap().keys[0].1, Undone::Restored);
    assert_eq!(env.custom_text(), ALT_SHIFT_4);
}

#[test]
fn replacing_a_default_adds_a_custom_entry_and_undo_removes_it_so_the_default_returns() {
    let env = Env::new();
    env.defaults(DEFAULTS);
    let r = bind(&env.paths, &key("Super+Shift+3"), "a", None, true).unwrap();
    assert_eq!(
        env.custom_text(),
        "{\n    (modifiers: [Super, Shift], key: \"3\"): Spawn(\"a\"),\n}\n"
    );
    undo(&env.paths, &r).unwrap();
    assert_eq!(env.custom_text(), "{\n}\n");
    assert_eq!(
        lookup(&env.paths, &key("Super+Shift+3")).unwrap(),
        Lookup::Bound {
            source: Source::Default,
            action: "MoveToWorkspace(3)".into()
        }
    );
}

#[test]
fn a_key_the_user_disabled_is_free_and_comes_back_disabled_after_undo() {
    let env = Env::new();
    env.defaults(DEFAULTS);
    let before =
        "{\n    // freed for me\n    (modifiers: [Super, Shift], key: \"4\"): Disable,\n}\n";
    env.put(&env.custom(), before);
    assert_eq!(
        lookup(&env.paths, &key("Super+Shift+4")).unwrap(),
        Lookup::Disabled {
            default_action: Some("MoveToWorkspace(4)".into())
        }
    );
    let r = bind(&env.paths, &key("Super+Shift+4"), "a", None, false).unwrap();
    assert_eq!(
        env.custom_text(),
        "{\n    // freed for me\n    (modifiers: [Super, Shift], key: \"4\"): Spawn(\"a\"),\n}\n"
    );
    undo(&env.paths, &r).unwrap();
    assert_eq!(env.custom_text(), before);
}

#[test]
fn a_second_bind_changes_nothing_and_returns_an_empty_receipt() {
    let env = Env::new();
    env.put(&env.custom(), MESSY);
    let first = bind(&env.paths, &key("Super+Shift+S"), "astro", Some("A"), false).unwrap();
    assert!(!first.is_empty());
    let after_first = env.custom_text();
    let meta = std::fs::metadata(env.custom()).unwrap().modified().unwrap();
    let second = bind(&env.paths, &key("shift+super+s"), "astro", Some("A"), false).unwrap();
    assert!(second.is_empty());
    assert_eq!(env.custom_text(), after_first);
    assert_eq!(
        std::fs::metadata(env.custom()).unwrap().modified().unwrap(),
        meta
    );
    assert_eq!(env.leftovers(), vec!["custom"]);
}

#[test]
fn undo_after_unrelated_edits_removes_only_ours() {
    let env = Env::new();
    env.put(
        &env.custom(),
        "{\n    (modifiers: [Super], key: \"t\"): Spawn(\"ghostty\"),\n}\n",
    );
    let r = bind(&env.paths, &key("Super+Shift+S"), "astro", None, false).unwrap();
    // The user adds an entry and a comment, and reorders.
    env.put(
        &env.custom(),
        "{\n    // added later\n    (modifiers: [Super], key: \"e\"): Spawn(\"files\"),\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"astro\"),\n    (modifiers: [Super], key: \"t\"): Spawn(\"ghostty\"),\n}\n",
    );
    let report = undo(&env.paths, &r).unwrap();
    assert_eq!(report.keys[0].1, Undone::Restored);
    assert_eq!(
        env.custom_text(),
        "{\n    // added later\n    (modifiers: [Super], key: \"e\"): Spawn(\"files\"),\n    (modifiers: [Super], key: \"t\"): Spawn(\"ghostty\"),\n}\n"
    );
}

#[test]
fn undo_leaves_a_key_somebody_else_took_over_and_says_so() {
    let env = Env::new();
    let r = bind(&env.paths, &key("Super+Shift+S"), "astro", None, false).unwrap();
    let theirs = "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"flameshot gui\"),\n}\n";
    env.put(&env.custom(), theirs);
    let report = undo(&env.paths, &r).unwrap();
    assert_eq!(
        report.keys[0].1,
        Undone::ChangedByOther {
            current: Some("Spawn(\"flameshot gui\")".into())
        }
    );
    assert_eq!(env.custom_text(), theirs);
}

#[test]
fn undo_twice_reports_already_restored() {
    let env = Env::new();
    let r = bind(&env.paths, &key("Super+Shift+S"), "astro", None, false).unwrap();
    undo(&env.paths, &r).unwrap();
    assert_eq!(
        undo(&env.paths, &r).unwrap().keys[0].1,
        Undone::AlreadyRestored
    );
}

#[test]
fn unbind_removes_only_an_entry_that_still_runs_our_command() {
    let env = Env::new();
    env.put(&env.custom(), MESSY);
    bind(&env.paths, &key("Super+Shift+S"), "astro", None, false).unwrap();
    // Somebody repoints the key.
    let repointed = env
        .custom_text()
        .replace("Spawn(\"astro\")", "Spawn(\"other\")");
    env.put(&env.custom(), &repointed);
    assert!(matches!(
        unbind(&env.paths, &key("Super+Shift+S"), "astro").unwrap(),
        Undone::ChangedByOther { .. }
    ));
    assert_eq!(env.custom_text(), repointed);
    assert_eq!(
        unbind(&env.paths, &key("Super+Shift+S"), "other").unwrap(),
        Undone::Restored
    );
    assert!(!env.custom_text().contains("other"));
    assert_eq!(
        unbind(&env.paths, &key("Super+Shift+S"), "other").unwrap(),
        Undone::AlreadyRestored
    );
}

// ---- sets ----

const MAC_SET: [(&str, &str); 3] = [
    ("Super+Shift+3", "astro --screen"),
    ("Super+Shift+4", "astro --region"),
    ("Super+Shift+5", "astro --toolbar"),
];

fn mac_requests() -> Vec<Request<'static>> {
    MAC_SET.iter().map(|(k, c)| spawn(k, c)).collect()
}

#[test]
fn a_set_is_all_or_nothing_and_names_every_taken_key() {
    let env = Env::new();
    env.defaults(DEFAULTS);
    let before = "{\n    (modifiers: [Super, Shift], key: \"5\"): Spawn(\"mine\"),\n}\n";
    env.put(&env.custom(), before);
    let Error::Taken(c) = bind_set(&env.paths, &mac_requests(), false).unwrap_err() else {
        panic!()
    };
    let mut names: Vec<String> = c
        .iter()
        .map(|c| format!("{} {:?}", c.binding, c.source))
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "Super+Shift+3 Default",
            "Super+Shift+4 Default",
            "Super+Shift+5 Custom"
        ]
    );
    assert_eq!(env.custom_text(), before);
    assert_eq!(env.leftovers(), vec!["custom"]);
}

#[test]
fn a_confirmed_set_binds_all_in_one_write_and_restores_the_prior_state() {
    let env = Env::new();
    env.defaults(DEFAULTS);
    let before = "{\n    (modifiers: [Super, Shift], key: \"5\"): Spawn(\"mine\"), // old\n}\n";
    env.put(&env.custom(), before);
    let r = bind_set(&env.paths, &mac_requests(), true).unwrap();
    assert_eq!(
        env.custom_text(),
        "{\n    (modifiers: [Super, Shift], key: \"5\"): Spawn(\"astro --toolbar\"), // old\n    (modifiers: [Super, Shift], key: \"3\"): Spawn(\"astro --screen\"),\n    (modifiers: [Super, Shift], key: \"4\"): Spawn(\"astro --region\"),\n}\n"
    );
    assert_eq!(r.keys.len(), 3);
    let again = bind_set(&env.paths, &mac_requests(), true).unwrap();
    assert!(again.is_empty());
    // The receipt survives a round trip through text, as a caller stores it.
    let stored = Receipt::from_text(&r.to_text()).unwrap();
    assert_eq!(stored, r);
    let report = undo(&env.paths, &stored).unwrap();
    assert!(report.keys.iter().all(|(_, u)| *u == Undone::Restored));
    assert_eq!(env.custom_text(), before);
}

#[test]
fn a_set_with_a_key_listed_twice_is_refused() {
    let env = Env::new();
    let err = bind_set(
        &env.paths,
        &[spawn("Super+Shift+3", "a"), spawn("shift+super+3", "b")],
        false,
    )
    .unwrap_err();
    assert!(matches!(err, Error::BadKey(_)));
    assert!(!env.custom().exists());
}

// ---- system actions ----

const ACTIONS: &str = r#"{
    // my terminal
    Terminal: "/snap/bin/ghostty --gtk-single-instance=true",
    WindowSwitcher: "/usr/bin/faro show --next || cosmic-launcher alt-tab",
}
"#;

#[test]
fn taking_over_screenshot_appends_it_and_giving_back_restores_the_file() {
    let env = Env::new();
    env.put(&env.actions(), ACTIONS);
    let r = take_over(&env.paths, "Screenshot", "astro --toolbar", &[]).unwrap();
    assert_eq!(
        env.actions_text(),
        r#"{
    // my terminal
    Terminal: "/snap/bin/ghostty --gtk-single-instance=true",
    WindowSwitcher: "/usr/bin/faro show --next || cosmic-launcher alt-tab",
    Screenshot: "astro --toolbar",
}
"#
    );
    assert_eq!(r.actions[0].previous, None);
    assert_eq!(undo(&env.paths, &r).unwrap().actions[0].1, Undone::Restored);
    assert_eq!(env.actions_text(), ACTIONS);
}

#[test]
fn taking_over_replaces_an_existing_override_and_returns_it() {
    let env = Env::new();
    env.put(
        &env.actions(),
        "{\n    Screenshot: \"flameshot gui\", // mine\n    Terminal: \"kitty\",\n}\n",
    );
    let r = take_over(&env.paths, "Screenshot", "astro \"x\"\nfi", &[]).unwrap();
    assert_eq!(
        env.actions_text(),
        "{\n    Screenshot: \"astro \\\"x\\\"\\nfi\", // mine\n    Terminal: \"kitty\",\n}\n"
    );
    undo(&env.paths, &r).unwrap();
    assert_eq!(
        env.actions_text(),
        "{\n    Screenshot: \"flameshot gui\", // mine\n    Terminal: \"kitty\",\n}\n"
    );
}

#[test]
fn taking_over_without_a_file_creates_one_and_a_second_take_is_a_no_op() {
    let env = Env::new();
    let r = take_over(&env.paths, "Screenshot", "astro", &[]).unwrap();
    assert_eq!(env.actions_text(), "{\n    Screenshot: \"astro\",\n}\n");
    let again = take_over(&env.paths, "Screenshot", "astro", &[]).unwrap();
    assert!(again.is_empty());
    assert_eq!(env.actions_text(), "{\n    Screenshot: \"astro\",\n}\n");
    // The first receipt still goes back to "no override".
    undo(&env.paths, &r).unwrap();
    assert_eq!(env.actions_text(), "{\n}\n");
    assert_eq!(system_action(&env.paths, "Screenshot").unwrap(), None);
}

#[test]
fn giving_back_leaves_a_value_somebody_changed_meanwhile() {
    let env = Env::new();
    env.put(&env.actions(), ACTIONS);
    let r = take_over(&env.paths, "Screenshot", "astro", &[]).unwrap();
    let theirs = env
        .actions_text()
        .replace("Screenshot: \"astro\"", "Screenshot: \"spectacle\"");
    env.put(&env.actions(), &theirs);
    let report = undo(&env.paths, &r).unwrap();
    assert_eq!(
        report.actions[0].1,
        Undone::ChangedByOther {
            current: Some("spectacle".into())
        }
    );
    assert_eq!(env.actions_text(), theirs);
    // Removed by somebody else: also theirs to keep.
    let r = take_over(&env.paths, "Terminal", "astro-term", &[]).unwrap();
    env.put(&env.actions(), "{\n}\n");
    assert_eq!(
        undo(&env.paths, &r).unwrap().actions[0].1,
        Undone::ChangedByOther { current: None }
    );
}

#[test]
fn the_system_action_in_effect_is_the_override_else_the_system_value() {
    let env = Env::new();
    env.put(
        &env.paths.system[1].join("system_actions"),
        "{\n    /// takes a screenshot\n    Screenshot: \"cosmic-screenshot\",\n    Terminal: \"cosmic-term\",\n}\n",
    );
    assert_eq!(
        system_action(&env.paths, "Screenshot").unwrap().as_deref(),
        Some("cosmic-screenshot")
    );
    env.put(&env.actions(), "{ Screenshot: \"mine\" }");
    assert_eq!(
        system_action(&env.paths, "Screenshot").unwrap().as_deref(),
        Some("mine")
    );
    assert_eq!(
        system_action(&env.paths, "Terminal").unwrap().as_deref(),
        Some("cosmic-term")
    );
    assert_eq!(system_action(&env.paths, "Nope").unwrap(), None);
}

#[test]
fn a_bad_action_name_is_refused() {
    let env = Env::new();
    for name in ["", "Screen shot", "A:B", "A\"}"] {
        assert!(
            matches!(take_over(&env.paths, name, "x", &[]), Err(Error::BadKey(_))),
            "{name:?}"
        );
    }
    assert!(!env.actions().exists());
}

// ---- file handling ----

#[test]
fn a_symlinked_file_is_edited_where_it_points_and_the_link_stays() {
    let env = Env::new();
    let real = env.root.join("dotfiles/custom");
    env.put(
        &real,
        "{\n    (modifiers: [Super], key: \"t\"): Spawn(\"g\"),\n}\n",
    );
    std::fs::create_dir_all(&env.paths.user).unwrap();
    std::os::unix::fs::symlink(&real, env.custom()).unwrap();
    bind(&env.paths, &key("Super+Shift+S"), "a", None, false).unwrap();
    assert!(
        std::fs::symlink_metadata(env.custom())
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_to_string(&real).unwrap(),
        "{\n    (modifiers: [Super], key: \"t\"): Spawn(\"g\"),\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"a\"),\n}\n"
    );
}

#[test]
fn a_read_only_file_is_refused_and_untouched() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    env.put(&env.custom(), MESSY);
    std::fs::set_permissions(env.custom(), std::fs::Permissions::from_mode(0o444)).unwrap();
    let err = bind(&env.paths, &key("Super+Shift+S"), "a", None, false).unwrap_err();
    assert_eq!(err, Error::ReadOnly(env.custom()));
    assert_eq!(env.custom_text(), MESSY);
    assert_eq!(env.leftovers(), vec!["custom"]);
}

#[test]
fn permissions_are_kept() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    env.put(&env.custom(), MESSY);
    std::fs::set_permissions(env.custom(), std::fs::Permissions::from_mode(0o600)).unwrap();
    bind(&env.paths, &key("Super+Shift+S"), "a", None, false).unwrap();
    let mode = std::fs::metadata(env.custom())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn an_unwritable_folder_fails_cleanly() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    env.put(&env.custom(), MESSY);
    std::fs::set_permissions(&env.paths.user, std::fs::Permissions::from_mode(0o555)).unwrap();
    let result = bind(&env.paths, &key("Super+Shift+S"), "a", None, false);
    std::fs::set_permissions(&env.paths.user, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Running as root can write anyway; everyone else gets an error.
    if let Err(e) = result {
        assert!(matches!(e, Error::Io { .. }), "{e:?}");
        assert_eq!(env.custom_text(), MESSY);
    }
}

// ---- keys ----

#[test]
fn keys_that_would_be_taken_from_typing_are_refused() {
    for bad in [
        "s",
        "Shift+s",
        "Space",
        "Shift+Tab",
        "Return",
        "",
        "Super+",
        "Hyper+s",
        "Super+a b",
    ] {
        assert!(
            matches!(Binding::parse(bad), Err(Error::BadKey(_))),
            "{bad:?}"
        );
    }
    for good in [
        "Print",
        "F5",
        "Super+s",
        "Ctrl+Space",
        "Shift+Print",
        "XF86AudioMute",
    ] {
        assert!(Binding::parse(good).is_ok(), "{good:?}");
    }
}

#[test]
fn bindings_print_in_cosmics_modifier_order() {
    assert_eq!(
        key("shift+alt+super+ctrl+4").to_string(),
        "Super+Ctrl+Alt+Shift+4"
    );
    assert_eq!(key("Print").to_string(), "Print");
}

#[test]
fn a_keycode_or_unknown_field_entry_is_kept_and_never_matched() {
    let env = Env::new();
    let text = "{\n    (modifiers: [Super], keycode: Some(133)): Spawn(\"a\"),\n    (modifiers: [Super], key: \"z\", future: 1): Spawn(\"b\"),\n}\n";
    env.put(&env.custom(), text);
    let r = bind(&env.paths, &key("Super+z"), "c", None, false).unwrap();
    assert!(env.custom_text().starts_with(&text.replace("}\n", "")));
    undo(&env.paths, &r).unwrap();
    assert_eq!(env.custom_text(), text);
}

#[test]
fn when_a_key_is_listed_twice_the_last_entry_is_the_one_in_effect() {
    let env = Env::new();
    env.put(
        &env.custom(),
        "{\n    (modifiers: [Super], key: \"y\"): Spawn(\"first\"),\n    (modifiers: [Super], key: \"y\"): Spawn(\"second\"),\n}\n",
    );
    assert_eq!(
        lookup(&env.paths, &key("Super+y")).unwrap(),
        Lookup::Bound {
            source: Source::Custom,
            action: "Spawn(\"second\")".into()
        }
    );
    let Error::Taken(c) = bind(&env.paths, &key("Super+y"), "a", None, false).unwrap_err() else {
        panic!()
    };
    assert_eq!(c[0].action, "Spawn(\"second\")");
}

#[test]
fn giving_back_what_the_user_already_restored_changes_nothing() {
    let env = Env::new();
    env.put(&env.actions(), "{\n    Screenshot: \"flameshot gui\",\n}\n");
    let r = take_over(&env.paths, "Screenshot", "astro", &[]).unwrap();
    let restored = "{\n    Screenshot: \"flameshot  gui\",\n}\n".replace("  ", " ");
    env.put(&env.actions(), &restored);
    let report = undo(&env.paths, &r).unwrap();
    assert_eq!(report.actions[0].1, Undone::AlreadyRestored);
    assert_eq!(env.actions_text(), restored);
}

// ---- earlier commands of ours stay ours ----

#[test]
fn a_key_rebound_three_times_by_us_still_undoes_from_any_of_its_commands() {
    let env = Env::new();
    env.put(
        &env.custom(),
        "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"theirs\"),\n}\n",
    );
    let mut record = Receipt::default();
    let mut owned: Vec<String> = Vec::new();
    for command in ["a", "b", "c"] {
        let request = Request {
            binding: key("Super+Shift+S"),
            command,
            description: None,
            owned: &owned,
        };
        record.merge(bind_set(&env.paths, &[request], true).unwrap());
        owned.push(command.to_string());
    }
    assert_eq!(record.keys.len(), 1);
    assert_eq!(record.keys[0].ours, "Spawn(\"c\")");
    assert_eq!(
        record.keys[0].was_ours,
        vec!["Spawn(\"a\")", "Spawn(\"b\")"]
    );
    assert_eq!(
        record.keys[0].previous.as_deref(),
        Some("(modifiers: [Super, Shift], key: \"s\"): Spawn(\"theirs\")")
    );
    for left_behind in ["a", "b", "c"] {
        env.put(
            &env.custom(),
            &format!(
                "{{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"{left_behind}\"),\n}}\n"
            ),
        );
        let report = undo(&env.paths, &record).unwrap();
        assert_eq!(report.keys[0].1, Undone::Restored, "{left_behind}");
        assert_eq!(
            env.custom_text(),
            "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"theirs\"),\n}\n"
        );
    }
}

#[test]
fn an_action_rewritten_three_times_by_us_still_undoes_from_any_of_its_commands() {
    let env = Env::new();
    env.put(&env.actions(), "{\n    Screenshot: \"theirs\",\n}\n");
    let mut record = Receipt::default();
    let mut owned: Vec<String> = Vec::new();
    for command in ["a", "b", "c"] {
        record.merge(take_over(&env.paths, "Screenshot", command, &owned).unwrap());
        owned.push(command.to_string());
    }
    assert_eq!(record.actions.len(), 1);
    assert_eq!(record.actions[0].was_ours, vec!["a", "b"]);
    assert_eq!(record.actions[0].previous.as_deref(), Some("theirs"));
    for left_behind in ["a", "b", "c"] {
        env.put(
            &env.actions(),
            &format!("{{\n    Screenshot: \"{left_behind}\",\n}}\n"),
        );
        let report = undo(&env.paths, &record).unwrap();
        assert_eq!(report.actions[0].1, Undone::Restored, "{left_behind}");
        assert_eq!(env.actions_text(), "{\n    Screenshot: \"theirs\",\n}\n");
    }
}

#[test]
fn replacing_a_command_marked_as_ours_keeps_the_users_command_that_was_recorded_first() {
    let env = Env::new();
    env.put(&env.actions(), "{\n    Screenshot: \"theirs\",\n}\n");
    let mut record = take_over(&env.paths, "Screenshot", "a", &[]).unwrap();
    // "x" is the caller's, but the record has never heard of it.
    env.put(&env.actions(), "{\n    Screenshot: \"x\",\n}\n");
    let later = take_over(&env.paths, "Screenshot", "b", &["x".to_string()]).unwrap();
    assert!(later.actions[0].replaced_ours);
    record.merge(later);
    assert_eq!(record.actions[0].previous.as_deref(), Some("theirs"));
    assert!(!record.actions[0].replaced_ours);

    env.put(
        &env.custom(),
        "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"theirs\"),\n}\n",
    );
    let mut keys = bind_set(&env.paths, &[spawn("Super+Shift+S", "a")], true).unwrap();
    env.put(
        &env.custom(),
        "{\n    (modifiers: [Super, Shift], key: \"s\"): Spawn(\"x\"),\n}\n",
    );
    let owned = ["x".to_string()];
    let request = Request {
        owned: &owned,
        ..spawn("Super+Shift+S", "b")
    };
    let later = bind_set(&env.paths, &[request], false).unwrap();
    assert!(later.keys[0].replaced_ours);
    keys.merge(later);
    assert_eq!(
        keys.keys[0].previous.as_deref(),
        Some("(modifiers: [Super, Shift], key: \"s\"): Spawn(\"theirs\")")
    );
}

#[test]
fn a_record_from_before_earlier_commands_were_tracked_still_reads() {
    let record = Receipt::from_text(
        "(keys:[(binding:\"Super+Shift+s\",ours:\"Spawn(\\\"a\\\")\",previous:None)],actions:[])",
    )
    .unwrap();
    assert_eq!(record.keys[0].was_ours, Vec::<String>::new());
    assert_eq!(Receipt::from_text(&record.to_text()).unwrap(), record);
}

#[test]
fn spawn_command_reads_the_command_out_of_an_action() {
    assert_eq!(
        spawn_command("Spawn(\"a b\\nc\")").as_deref(),
        Some("a b\nc")
    );
    assert_eq!(spawn_command(" Spawn( \"x\" ) ").as_deref(), Some("x"));
    assert_eq!(spawn_command("System(Screenshot)"), None);
}
