//! The menus, and the drawer that shows the list of keys or what this program is. All of them read the editor's
//! one table of keys.

use std::collections::HashMap;

use cosmic::iced::keyboard::Key as IcedKey;
use cosmic::widget::menu::key_bind::Modifier;
use cosmic::widget::menu::{self, ItemHeight, ItemWidth, KeyBind};
use cosmic::widget::{self, about::About};
use cosmic::{Application, Apply, Element};

use cosmic_ext_astrograph::editor::keys::{Cmd, OTHER_KEYS, Press, SHORTCUTS, Tool};

use crate::app::{App, Message};

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// The name people see, in the menu and in About.
const NAME: &str = "Astrograph";
/// The installed icon, shared by both programs.
const ICON: &str = "io.github.prestonbrown.cosmic-ext-astrograph";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawer {
    Keys,
    About,
}

/// A menu entry: a command from the table of keys, or About.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// An index into [`SHORTCUTS`].
    Run(usize),
    About,
}

impl menu::Action for Entry {
    type Message = Message;

    fn message(&self) -> Message {
        match self {
            Entry::Run(i) => Message::Run(SHORTCUTS[*i].cmd.clone()),
            Entry::About => Message::Show(Drawer::About),
        }
    }
}

pub fn about() -> About {
    About::default()
        .name(NAME)
        .icon(widget::icon::from_name(ICON))
        .version(env!("CARGO_PKG_VERSION"))
        .author("Preston Brown")
        .comments("Take and mark up screenshots on the COSMIC™ desktop")
        .license(env!("CARGO_PKG_LICENSE"))
        .license_url("https://spdx.org/licenses/GPL-3.0-or-later")
        .links([
            ("Source code", REPOSITORY),
            ("Support", concat!(env!("CARGO_PKG_REPOSITORY"), "/issues")),
        ])
}

/// The first table row of a command.
fn row_of(cmd: &Cmd) -> Option<usize> {
    SHORTCUTS.iter().position(|s| s.cmd == *cmd)
}

/// The keys the menus write beside their entries.
pub fn menu_keys() -> HashMap<KeyBind, Entry> {
    let mut keys = HashMap::new();
    for (i, s) in SHORTCUTS.iter().enumerate() {
        let Press::Letters(letters) = s.press else {
            continue;
        };
        if row_of(&s.cmd) != Some(i) {
            continue;
        }
        let mut modifiers = vec![Modifier::Ctrl];
        if s.shift == Some(true) {
            modifiers.push(Modifier::Shift);
        }
        keys.insert(
            KeyBind {
                modifiers,
                key: IcedKey::Character(letters[0].to_string().into()),
            },
            Entry::Run(i),
        );
    }
    keys
}

pub fn menu_bar<'a>(app: &App) -> Element<'a, Message> {
    let item = |label: &str, cmd: Cmd, enabled: bool| {
        let entry = Entry::Run(row_of(&cmd).expect("every menu command is in the table"));
        if enabled {
            menu::Item::Button(label.to_owned(), None, entry)
        } else {
            menu::Item::ButtonDisabled(label.to_owned(), None, entry)
        }
    };
    let s = app.session.as_ref();
    let open = s.is_some();
    let file = vec![
        item("Open…", Cmd::Open, true),
        item("Save", Cmd::Save, open),
        item("Save as…", Cmd::SaveAs, open),
        menu::Item::Divider,
        item("Close", Cmd::Close, true),
    ];
    let edit = vec![
        item("Undo", Cmd::Undo, s.is_some_and(|s| s.can_undo())),
        item("Redo", Cmd::Redo, s.is_some_and(|s| s.can_redo())),
        menu::Item::Divider,
        item("Copy the picture", Cmd::Copy, open),
        item("Copy text", Cmd::CopyText, open),
        item("Delete the selected mark", Cmd::DeleteSelected, open),
    ];
    let view = vec![
        item("Fit the window", Cmd::ZoomFit, open),
        item("Zoom in", Cmd::ZoomIn, open),
        item("Zoom out", Cmd::ZoomOut, open),
        menu::Item::Divider,
        item("Keyboard shortcuts…", Cmd::Shortcuts, true),
        menu::Item::Divider,
        menu::Item::Button(format!("About {NAME}…"), None, Entry::About),
    ];
    widget::responsive_menu_bar()
        .item_height(ItemHeight::Dynamic(40))
        .item_width(ItemWidth::Uniform(280))
        .into_element(
            app.core(),
            &app.menu_keys,
            widget::Id::new("astrograph-menu"),
            Message::Surface,
            vec![
                ("File".to_owned(), file),
                ("Edit".to_owned(), edit),
                ("View".to_owned(), view),
            ],
        )
}

/// The list of keys, by group.
pub fn keys_list<'a>() -> Element<'a, Message> {
    // One row per label, its keys joined: a command with two keys is listed once.
    let mut groups: Vec<(&str, Vec<(String, String)>)> = Vec::new();
    let mut add = |group: &'static str, label: String, keys: String| {
        let at = match groups.iter().position(|(g, _)| *g == group) {
            Some(at) => at,
            None => {
                groups.push((group, Vec::new()));
                groups.len() - 1
            }
        };
        match groups[at].1.iter_mut().find(|(l, _)| *l == label) {
            Some(row) => {
                row.1.push_str(", ");
                row.1.push_str(&keys);
            }
            None => groups[at].1.push((label, keys)),
        }
    };
    for s in SHORTCUTS {
        add(s.group, s.label.to_owned(), s.shown.to_owned());
    }
    for t in Tool::ALL {
        add(
            "Tools",
            t.name().to_owned(),
            t.key().to_ascii_uppercase().to_string(),
        );
    }
    for (group, label, keys) in OTHER_KEYS {
        add(group, (*label).to_owned(), (*keys).to_owned());
    }
    groups
        .into_iter()
        .fold(
            widget::settings::view_column(Vec::new()),
            |col, (name, rows)| {
                col.push(rows.into_iter().fold(
                    widget::settings::section().title(name),
                    |section, (label, keys)| {
                        section.add(widget::settings::item(label, widget::text::body(keys)))
                    },
                ))
            },
        )
        .apply(Element::from)
}
