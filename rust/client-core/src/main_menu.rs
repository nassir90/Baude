//! Baude's ☰ (baudewindow's menu, menufamily, subscriptionpage.MenuUsage): in sections as Record's — the chat's
//! (Open in Record, Copy Transcript for an Issue, Read-only session), the view's (Maximise the Chat, Full-width text,
//! Wrap long lines), the views over the window (Kubernetes, Docker, Databases, Terminal, Browser: each a split, its
//! name on the active host, a caret for another), the chat's subscription's usage, and the app's (Settings…,
//! Changelog, Mesh, Send Feedback…, Ongoing Feedback, Restart Baude, Restart Daemon, Quit Baude).

use baude_wire::types::{Accounts, AccountsOp, AccountsReply, AccountsWhat};

use crate::{
    copy::say,
    subscriptions::{self as subs, Lines, Read},
};

/// What a ☰ item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Record,
    CopyTranscript,
    ReadOnly,
    Maximise,
    FullWidth,
    CodeWrap,
    Kubernetes,
    Docker,
    Databases,
    Terminal,
    Browser,
    Settings,
    Changelog,
    Mesh,
    Feedback,
    OngoingFeedback,
    Restart,
    RestartDaemon,
    Quit,
}

impl Action {
    /// Its window action's name (win.<name>).
    pub fn name(self) -> &'static str {
        match self {
            Action::Record => "record",
            Action::CopyTranscript => "copyreport",
            Action::ReadOnly => "readonly",
            Action::Maximise => "maximise",
            Action::FullWidth => "fullwidth",
            Action::CodeWrap => "codewrap",
            Action::Kubernetes => "kube",
            Action::Docker => "docker",
            Action::Databases => "dbschema",
            Action::Terminal => "terminal",
            Action::Browser => "browser",
            Action::Settings => "settings",
            Action::Changelog => "changelog",
            Action::Mesh => "mesh",
            Action::Feedback => "feedback",
            Action::OngoingFeedback => "fixes",
            Action::Restart => "restart",
            Action::RestartDaemon => "restartdaemon",
            Action::Quit => "quitall",
        }
    }

    /// A check item (its state shown).
    pub fn checked(self) -> bool {
        matches!(
            self,
            Action::ReadOnly | Action::FullWidth | Action::CodeWrap
        )
    }

    /// One of the views over the window, which opens on a host.
    pub fn family(self) -> bool {
        matches!(
            self,
            Action::Kubernetes
                | Action::Docker
                | Action::Databases
                | Action::Terminal
                | Action::Browser
        )
    }

    pub fn label(self) -> String {
        match self {
            Action::Record => say("bot_memory.open_in_record", &[]),
            Action::CopyTranscript => say("window.copy_transcript", &[]),
            Action::ReadOnly => say("window.read_only", &[]),
            Action::Maximise => say("window.maximise", &[]),
            Action::FullWidth => say("meta_settings.full_width", &[]),
            Action::CodeWrap => say("code_view.wrap", &[]),
            Action::Kubernetes => say("window.kubernetes", &[]),
            Action::Docker => say("window.docker", &[]),
            Action::Databases => say("window.database_schemas", &[]),
            Action::Terminal => say("multiplex.terminal_menu", &[]),
            Action::Browser => say("bot_browser.title", &[]),
            Action::Settings => say("window.settings_title", &[]),
            Action::Changelog => say("changelog.title", &[]),
            Action::Mesh => say("mesh_versions.title", &[]),
            Action::Feedback => say("fixes.send_feedback", &[]),
            Action::OngoingFeedback => say("window.ongoing_feedback", &[]),
            Action::Restart => say("code_apart.restart_app", &[("app", "Baude".into())]),
            Action::RestartDaemon => say("code_apart.restart_daemon", &[]),
            Action::Quit => say("code_apart.quit_app", &[("app", "Baude".into())]),
        }
    }

    /// Its key, shown beside it: Settings' ⌘, / Ctrl+,, Send Feedback's ⌘. / Ctrl+., Maximise's Ctrl+Shift+Enter.
    pub fn accel(self) -> Option<&'static str> {
        match self {
            Action::Settings => Some("<Primary>comma"),
            Action::Feedback => Some("<Primary>period"),
            _ => None,
        }
    }
}

/// A section of ☰.
#[derive(Clone, Debug, PartialEq)]
pub enum Section {
    Items(Vec<Action>),
    /// The chat's subscription's usage (a row of its own, out of the menu where the host has none).
    Usage,
}

/// Whether ☰'s row asks this machine's host to bring Emission up (host_ask::browser_open_msg): Browser picked on
/// this machine (host None: the row's name, the active host's) where no view's registered for it.
pub fn browser_here(action: Action, host: Option<&str>, here: Option<&str>) -> bool {
    action == Action::Browser && here.is_some() && (host.is_none() || host == here)
}

/// ☰'s sections, in order.
pub fn sections() -> Vec<Section> {
    use Action::*;
    vec![
        Section::Items(vec![Record, CopyTranscript, ReadOnly]),
        Section::Items(vec![Maximise, FullWidth, CodeWrap]),
        Section::Items(vec![Kubernetes, Docker, Databases, Terminal, Browser]),
        Section::Usage,
        Section::Items(vec![
            Settings,
            Changelog,
            Mesh,
            Feedback,
            OngoingFeedback,
            Restart,
            RestartDaemon,
            Quit,
        ]),
    ]
}

/// Whose usage ☰'s row shows: a host (its Network key), a provider, an account (None: the one a new chat takes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageTarget {
    pub host: String,
    pub provider: String,
    pub account: Option<String>,
}

/// What ☰'s usage row shows.
#[derive(Clone, Debug, PartialEq)]
pub enum UsageRow {
    /// Out of the menu: the host has no such subscription.
    None,
    /// Checking… over two empty limits, as high as two.
    Placeholder,
    /// The subscription's name, its usage lines, greyed while it's the host's last reading.
    Shown {
        name: String,
        lines: Lines,
        stale: bool,
        /// The usage read to send for it.
        read: Option<Accounts>,
        profile: String,
    },
}

/// The menu row's least width (subscriptions.menu-usage-width).
pub fn min_width() -> f64 {
    crate::prefs::token_px("subscriptions.menu-usage-width").max(220.0)
}

/// An accounts list answer for target: the subscription's name and the host's last reading (greyed), and the usage
/// read to send; None where the host has no such subscription.
pub fn listed(target: &UsageTarget, reply: Result<&AccountsReply, &str>) -> UsageRow {
    let reply = match reply {
        Ok(r) => r,
        Err(error) => {
            return UsageRow::Shown {
                name: String::new(),
                lines: Lines::Said(error.to_owned()),
                stale: false,
                read: None,
                profile: String::new(),
            };
        }
    };
    if let Some(error) = reply.error.as_deref() {
        return UsageRow::Shown {
            name: String::new(),
            lines: Lines::Said(error.to_owned()),
            stale: false,
            read: None,
            profile: String::new(),
        };
    }
    let Some(all_accounts) = reply.accounts.as_deref() else {
        return UsageRow::Shown {
            name: String::new(),
            lines: Lines::Said(say("host_status.no_answer", &[])),
            stale: false,
            read: None,
            profile: String::new(),
        };
    };
    let provider = target.provider.as_str();
    let accounts: Vec<_> = all_accounts
        .iter()
        .filter(|a| subs::provider_str(a.provider) == provider)
        .collect();
    let default_profile = reply
        .defaults
        .as_ref()
        .and_then(|d| match provider {
            "claude" => d.claude.as_deref(),
            "codex" => d.codex.as_deref(),
            "antigravity" => d.antigravity.as_deref(),
            _ => None,
        })
        .unwrap_or_default()
        .to_owned();
    let mut profile = target.account.clone().unwrap_or(default_profile);
    let account = accounts.iter().find(|a| a.id == profile).copied();
    if account.is_none() {
        profile = String::new();
    }
    let missing = reply
        .missing
        .as_ref()
        .is_some_and(|m| m.contains_key(provider));
    let cli = match provider {
        "claude" => reply.claude_cli.unwrap_or(true),
        "antigravity" => !missing && reply.antigravity_cli == Some(true),
        _ => !missing && reply.codex_usage == Some(true),
    };
    if account.is_none() && !cli {
        return UsageRow::None;
    }
    let name = account
        .map(|a| a.name.clone())
        .unwrap_or_else(|| say("subscriptions.cli_default", &[]));
    let key = match (provider, profile.is_empty()) {
        ("codex", true) => subs::CODEX_CLI.to_owned(),
        ("antigravity", true) => subs::ANTIGRAVITY_CLI.to_owned(),
        _ => profile.clone(),
    };
    let last = reply
        .last_usage
        .as_ref()
        .and_then(|u| u.get(&key))
        .map(|r| subs::limits_of(&r.usage))
        .filter(|l| !l.is_empty());
    let read = Accounts {
        op: AccountsOp::Value,
        req: None,
        trace: None,
        what: AccountsWhat::Usage,
        provider: Some(subs::accounts_provider(provider)),
        id: Some(profile.clone()),
        session: None,
        name: None,
        token: None,
        home: None,
        folder: None,
        on: None,
        code: None,
        method: None,
        url: None,
        cb: None,
    };
    UsageRow::Shown {
        name,
        lines: match last {
            Some(limits) => usage_lines(
                &Read::Limits {
                    limits,
                    tracked: None,
                },
                None,
            ),
            None => Lines::Bars {
                columns: 1,
                groups: vec![],
                notes: vec![],
            },
        },
        stale: true,
        read: Some(read),
        profile,
    }
}

/// The menu counts all windows before splitting them into provider families.
/// Both cached and live readings use this same layout.
pub fn usage_lines(read: &Read, as_of: Option<f64>) -> Lines {
    let columns = match read {
        Read::Limits { limits, .. } if limits.len() >= 4 => 2,
        _ => 1,
    };
    subs::limit_lines(Some(read), as_of, columns)
}

/// A usage answer for the menu.
pub fn read(reply: Result<&AccountsReply, &str>) -> Lines {
    let (read, as_of) = subs::read_of(reply);
    usage_lines(&read, as_of)
}

/// A terminal transcript can also appear in the Desktop group, but only
/// Claude Desktop's own chats can be locked by its writer.
pub fn active_elsewhere(chat: Option<&baude_wire::types::Session>) -> bool {
    chat.is_some_and(|c| c.desktop == Some(true) && c.elsewhere == Some(true))
}

#[test]
fn only_desktop_chats_can_be_active_elsewhere() {
    let mut chat = baude_wire::types::Session { elsewhere: Some(true), ..Default::default() };
    assert!(!active_elsewhere(Some(&chat)));
    chat.desktop = Some(false);
    assert!(!active_elsewhere(Some(&chat)));
    chat.desktop = Some(true);
    assert!(active_elsewhere(Some(&chat)));
    chat.elsewhere = Some(false);
    assert!(!active_elsewhere(Some(&chat)));
}

/// The chats kept read-only (settings.json's read_only_sessions).
pub fn read_only(settings: &crate::state::Settings, id: &str) -> bool {
    settings
        .read_only_sessions
        .as_ref()
        .is_some_and(|ids| ids.iter().any(|i| i == id))
}

/// The menu check and its lock. An archive must never overwrite the user's preference.
pub fn read_only_state(settings: &crate::state::Settings, id: &str, archived: bool) -> (bool, bool) {
    (archived || read_only(settings, id), archived)
}

#[test]
fn archive_locks_the_chat_without_changing_its_preference() {
    let mut settings = crate::state::Settings::default();
    settings.read_only_sessions = read_only_kept(&settings, "watch", true);
    for id in ["watch", "write"] {
        assert_eq!(read_only_state(&settings, id, true), (true, true));
    }
    assert_eq!(read_only_state(&settings, "write", false), (false, false));
    assert_eq!(read_only_state(&settings, "watch", false), (true, false));
}

/// read_only_sessions with id on or off.
pub fn read_only_kept(settings: &crate::state::Settings, id: &str, on: bool) -> Option<Vec<String>> {
    let mut ids: Vec<String> = settings
        .read_only_sessions
        .iter()
        .flatten()
        .filter(|i| *i != id)
        .cloned()
        .collect();
    if on {
        ids.push(id.to_owned());
    }
    (!ids.is_empty()).then_some(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(keys: &[&str], expected: usize) -> Vec<(Option<String>, Vec<subs::Cell>)> {
        let limits = keys.iter().map(|key| subs::Limit {
            key: (*key).into(), name: (*key).into(), percent: 40., resets: None,
        }).collect();
        let Lines::Bars { columns, groups, .. } = usage_lines(&Read::Limits { limits, tracked: None }, None)
            else { panic!("expected usage bars") };
        assert_eq!(columns, expected);
        groups
    }

    #[test]
    fn antigravity_pairs_week_and_five_hours_in_each_family() {
        let groups = layout(&["gemini_5_hour", "gemini_7_day", "claude_gpt_5_hour", "claude_gpt_7_day"], 2);
        assert_eq!(groups.len(), 2);
        for ((title, cells), expected) in groups.iter().zip(["Neon", "Claude"]) {
            assert_eq!(title.as_deref(), Some(expected));
            assert_eq!(cells.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Week", "5h"]);
            assert!(cells.iter().all(|c| !c.lone));
        }
    }

    #[test]
    fn four_windows_in_one_group_pair_up_and_a_fifth_spans() {
        let keys = ["seven_day", "five_hour", "monthly", "daily", "extra"];
        let four = layout(&keys[..4], 2);
        assert_eq!(four.len(), 1);
        assert!(four[0].1.iter().all(|c| !c.lone));
        let five = layout(&keys, 2);
        assert!(five[0].1[4].lone);
    }

    #[test]
    fn claude_two_windows_stay_in_one_column() {
        let groups = layout(&["five_hour", "seven_day"], 1);
        assert_eq!(groups.len(), 1);
        assert!(groups[0].1[1].lone);
    }
}

#[test]
fn chat_actions_and_host_views_have_distinct_menu_sections() {
    use Action::*;
    let menu = sections();
    assert_eq!(menu[0], Section::Items(vec![Record, CopyTranscript, ReadOnly]));
    assert_eq!(Record.label(), say("bot_memory.open_in_record", &[]));
    assert!(!Record.label().ends_with(['…', '.']));
    let views = [Kubernetes, Docker, Databases, Terminal, Browser];
    assert_eq!(menu[2], Section::Items(views.to_vec()));
    assert!(views.into_iter().all(Action::family));
    assert!(browser_here(Browser, None, Some("local")));
    assert!(browser_here(Browser, Some("local"), Some("local")));
    assert!(!browser_here(Browser, Some("remote"), Some("local")));
    assert!(!browser_here(Terminal, Some("local"), Some("local")));
}

#[test]
fn read_only_and_custom_groups_persist_independently() {
    use crate::{row_menu, state::Settings};
    let mut settings = Settings::default();
    settings.read_only_sessions = read_only_kept(&settings, "watch", true);
    row_menu::create_group(&mut settings, "Empty".into(), None);
    for id in ["watch", "write"] {
        row_menu::create_group(&mut settings, "Active".into(), Some(id.into()));
    }
    row_menu::rename_group(&mut settings, "Active", "Review");
    let bytes = serde_json::to_vec(&settings).unwrap();
    let mut restored: Settings = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.group_names.as_ref().unwrap(), &["Empty", "Review"]);
    for id in ["watch", "write"] {
        assert_eq!(restored.chat_groups.as_ref().unwrap()[id], "Review");
    }
    row_menu::delete_group(&mut restored, "Review");
    assert_eq!(restored.group_names.as_ref().unwrap(), &["Empty"]);
    for id in ["watch", "write"] {
        assert!(restored.chat_groups.as_ref().unwrap()[id].is_empty());
    }
    assert!(read_only(&restored, "watch"));
    assert!(!read_only(&restored, "write"));
    restored.read_only_sessions = read_only_kept(&restored, "watch", false);
    assert!(!read_only(&restored, "watch"));
}
