//! The small alerts a sidebar row and the groups ask with (RenameSession.dialog, MoveToTrash.dialog,
//! GroupName.dialog; sidebarmenu.ask_rename, ask_trash, trash; sessionsidebar.ask_group_name): what each says, its
//! responses, and what's done with the answer. The frontends draw each as their platform's alert (Adw.AlertDialog,
//! gpui-component's Dialog), text selectable, Esc the close response.

use std::path::{Path, PathBuf};

use crate::copy::say;

/// The most a chat's name keeps.
pub const NAME_MAX: usize = 80;

/// How a response button looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Look {
    Plain,
    /// Suggested (the accent).
    Suggested,
    /// Destructive (red).
    Destructive,
}

/// One of an alert's buttons.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Response {
    pub id: &'static str,
    pub label: String,
    pub look: Look,
}

/// An alert, as drawn.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Alert {
    pub heading: String,
    pub body: Option<String>,
    /// Its text field's text, if it has one (focused, Enter the default response).
    pub entry: Option<String>,
    pub responses: Vec<Response>,
    /// Enter's.
    pub default: &'static str,
    /// Esc's.
    pub close: &'static str,
}

fn response(id: &'static str, key: &str, look: Look) -> Response {
    Response {
        id,
        label: say(key, &[]),
        look,
    }
}

/// A name as it's kept: spaces tidied (runs collapsed, trimmed), cut to 80 characters.
pub fn tidy_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(NAME_MAX)
        .collect()
}

/// Rename session / Rename Bot (a Bot on a host), its name (a Bot's: its name) in the field.
pub fn rename(current: &str, bot: bool) -> Alert {
    Alert {
        heading: say(
            if bot {
                "sidebar.rename_bot"
            } else {
                "sidebar.rename_session"
            },
            &[],
        ),
        body: None,
        entry: Some(current.to_owned()),
        responses: vec![
            response("cancel", "common.cancel", Look::Plain),
            response("rename", "common.rename", Look::Suggested),
        ],
        default: "rename",
        close: "cancel",
    }
}

/// The name to rename to, if the answer renames: Rename, not blank, not unchanged.
pub fn renamed(response: &str, typed: &str, current: &str) -> Option<String> {
    let name = tidy_name(typed);
    (response == "rename" && !name.is_empty() && name != current).then_some(name)
}

/// What a chat to trash is, for its alert.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrashWhat {
    /// Its name (a Bot's name, else its title), if it has one.
    pub name: Option<String>,
    /// Its host's name; None for this machine's.
    pub host: Option<String>,
    /// Earlier copies folded into it.
    pub copies: usize,
    /// On Codex's model.
    pub codex: bool,
}

/// Move “<title>” to the trash?
pub fn trash(what: &TrashWhat) -> Alert {
    let title = what
        .name
        .clone()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| say("trash.this_session", &[]));
    let place = match &what.host {
        None => say("trash.yours", &[]),
        Some(host) => say("trash.on_host", &[("host", host.as_str().into())]),
    };
    let mut body = if what.copies > 0 {
        say(
            "trash.body_copies",
            &[("n", what.copies.into()), ("where", place.into())],
        )
    } else {
        say("trash.body", &[("where", place.into())])
    };
    if what.codex {
        body.push(' ');
        body.push_str(&say("trash.codex_copy", &[]));
    }
    Alert {
        heading: say("trash.heading", &[("title", title.into())]),
        body: Some(body),
        entry: None,
        responses: vec![
            response("cancel", "common.cancel", Look::Plain),
            response("trash", "trash.move", Look::Destructive),
        ],
        default: "cancel",
        close: "cancel",
    }
}

/// Move N chats to the Trash? (several picked).
pub fn trash_many(n: usize) -> Alert {
    Alert {
        heading: say("sidebar.trash_n_heading", &[("n", n.into())]),
        body: Some(say("sidebar.trash_n_body", &[])),
        entry: None,
        responses: vec![
            response("cancel", "common.cancel", Look::Plain),
            response("trash", "trash.move", Look::Destructive),
        ],
        default: "cancel",
        close: "cancel",
    }
}

/// Where a file went: the system trash, else Baude's own trash folder (said in a note).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trashed {
    System,
    /// No trash for that filesystem: kept in Baude's own folder.
    Kept(PathBuf),
    Failed(String),
}

/// This machine's transcript and its copies moved to the trash (SidebarMenu.trash): the system trash where there is
/// one, else Baude's own trash folder. trash_one: the system trash (the frontend's: gio's, the OS's).
pub fn trash_files(
    paths: &[PathBuf],
    trash_one: &dyn Fn(&Path) -> Result<(), String>,
) -> Vec<(PathBuf, Trashed)> {
    paths
        .iter()
        .map(|path| {
            let result = match trash_one(path) {
                Ok(()) => Trashed::System,
                Err(_) => keep(path),
            };
            (path.clone(), result)
        })
        .collect()
}

fn keep(path: &Path) -> Trashed {
    let folder = etcetera::choose_base_strategy().map(|base| {
        etcetera::BaseStrategy::data_dir(&base)
            .join("baude")
            .join("trash")
    });
    let Ok(folder) = folder else {
        return Trashed::Failed("no data folder".into());
    };
    if let Err(error) = std::fs::create_dir_all(&folder) {
        return Trashed::Failed(error.to_string());
    }
    let to = folder.join(path.file_name().unwrap_or_default());
    match std::fs::rename(path, &to).or_else(|_| {
        std::fs::copy(path, &to)
            .and_then(|_| std::fs::remove_file(path))
            .map(|_| ())
    }) {
        Ok(()) => Trashed::Kept(folder),
        Err(error) => Trashed::Failed(error.to_string()),
    }
}

/// The note a file kept in Baude's trash, or not moved, leaves in the chat.
pub fn trashed_note(path: &Path, result: &Trashed) -> Option<String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match result {
        Trashed::System => None,
        Trashed::Kept(folder) => Some(say(
            "chat_notes.no_trash",
            &[
                ("name", name.into()),
                ("folder", folder.to_string_lossy().into_owned().into()),
            ],
        )),
        Trashed::Failed(why) => Some(say(
            "chat_notes.couldnt_move",
            &[("name", name.into()), ("why", why.as_str().into())],
        )),
    }
}

/// What a group-name alert's for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GroupAsk {
    /// New Group…; from Move to Group, the chat moved into it.
    New {
        move_chat: Option<String>,
    },
    Rename {
        old: String,
    },
}

/// New group / Rename group.
pub fn group_name(ask: &GroupAsk) -> Alert {
    let (heading, verb, text) = match ask {
        GroupAsk::New { .. } => ("new_session.new_group", "common.create", String::new()),
        GroupAsk::Rename { old } => ("new_session.rename_group", "common.rename", old.clone()),
    };
    Alert {
        heading: say(heading, &[]),
        body: None,
        entry: Some(text),
        responses: vec![
            response("cancel", "common.cancel", Look::Plain),
            response("ok", verb, Look::Suggested),
        ],
        default: "ok",
        close: "cancel",
    }
}

/// The group's name, if the answer makes or renames one (blank does nothing; a rename to the same name does nothing).
pub fn group_named(ask: &GroupAsk, response: &str, typed: &str) -> Option<String> {
    let name = crate::groups::tidy_group(typed)?;
    match ask {
        _ if response != "ok" => None,
        GroupAsk::Rename { old } if *old == name => None,
        _ => Some(name),
    }
}

/// Still Running in the Background: a rotate (or demote) refused while the Bot's listed running something.
pub fn rotate_anyway(what: &str) -> Alert {
    Alert {
        heading: say("sidebar.rotate_anyway_heading", &[]),
        body: Some(say("sidebar.rotate_anyway_body", &[("what", what.into())])),
        entry: None,
        responses: vec![
            response("cancel", "common.cancel", Look::Plain),
            response("go", "sidebar.rotate_anyway", Look::Destructive),
        ],
        default: "cancel",
        close: "cancel",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_tidies_and_cuts() {
        let alert = rename("old", false);
        assert_eq!(alert.heading, "Rename session");
        assert_eq!(rename("Neon", true).heading, "Rename Bot");
        assert_eq!(alert.responses[1].look, Look::Suggested);
        assert_eq!(alert.default, "rename");
        assert_eq!(
            renamed("rename", "  new   name ", "old"),
            Some("new name".into())
        );
        assert_eq!(renamed("rename", "   ", "old"), None);
        assert_eq!(renamed("rename", "old", "old"), None);
        assert_eq!(renamed("cancel", "x", "old"), None);
        assert_eq!(tidy_name(&"a".repeat(100)).len(), 80);
    }

    #[test]
    fn trash_says_where() {
        let alert = trash(&TrashWhat::default());
        assert_eq!(alert.heading, "Move “this session” to the trash?");
        assert_eq!(
            alert.body.as_deref(),
            Some("Its transcript will be moved to your trash, where you can restore it.")
        );
        assert_eq!(alert.default, "cancel");
        assert_eq!(alert.responses[1].look, Look::Destructive);
        let alert = trash(&TrashWhat {
            name: Some("Neon".into()),
            host: Some("box".into()),
            copies: 2,
            codex: true,
        });
        assert_eq!(
            alert.body.as_deref(),
            Some(
                "Its transcript and its 2 earlier copies will be moved to the trash on box, where you can restore it. \
                 Codex keeps its own copy of this session."
            )
        );
    }

    #[test]
    fn group_names() {
        let new = GroupAsk::New { move_chat: None };
        assert_eq!(group_name(&new).heading, "New group");
        assert_eq!(group_name(&new).responses[1].label, "Create");
        let rename = GroupAsk::Rename { old: "A".into() };
        assert_eq!(group_name(&rename).entry.as_deref(), Some("A"));
        assert_eq!(group_named(&rename, "ok", " A "), None);
        assert_eq!(group_named(&new, "ok", " B  c"), Some("B c".into()));
        assert_eq!(group_named(&new, "ok", "  "), None);
    }

    #[test]
    fn trash_falls_back_to_bautes_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("t.jsonl");
        std::fs::write(&file, "x").unwrap();
        let done = trash_files(&[file.clone()], &|_| Ok(()));
        assert_eq!(done[0].1, Trashed::System);
        assert!(trashed_note(&file, &Trashed::System).is_none());
    }
}
