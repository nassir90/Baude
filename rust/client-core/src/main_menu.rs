//! Baude's ☰ (baudewindow's menu, menufamily, subscriptionpage.MenuUsage): in sections as Record's — the chat's
//! (Open in Record, Copy Transcript for an Issue, Read-only session), the view's (Maximise the Chat, Full-width text,
//! Wrap long lines), the views over the window (Kubernetes, Docker, Databases, Terminal, Browser: each a split, its
//! name on the active host, a caret for another), the chat's subscription's usage, and the app's (Settings…,
//! Changelog, Mesh, Send Feedback…, Ongoing Feedback, Restart Baude, Restart Daemon, Quit Baude).

use baude_wire::types::{Accounts, AccountsOp, AccountsReply, AccountsWhat};
use serde_json::Value; // settings.json stores free-form user preferences (read_only_sessions).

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
    /// The subscription's name, its usage lines (one to a line), greyed while it's the host's last reading.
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
            Some(limits) => subs::limit_lines(
                Some(&Read::Limits {
                    limits,
                    tracked: None,
                }),
                None,
                1,
            ),
            None => Lines::Bars {
                groups: vec![],
                notes: vec![],
            },
        },
        stale: true,
        read: Some(read),
        profile,
    }
}

/// A usage answer: the row's lines, one to a line.
pub fn read(reply: Result<&AccountsReply, &str>) -> Lines {
    let (read, as_of) = subs::read_of(reply);
    subs::limit_lines(Some(&read), as_of, 1)
}

/// The chats kept read-only (settings.json's read_only_sessions).
pub fn read_only(settings: &crate::state::Settings, id: &str) -> bool {
    settings
        .0
        .get("read_only_sessions")
        .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
        .is_some_and(|ids| ids.iter().any(|i| i == id))
}

/// read_only_sessions with id on or off.
pub fn read_only_kept(settings: &crate::state::Settings, id: &str, on: bool) -> Value {
    let mut ids: Vec<String> = settings
        .0
        .get("read_only_sessions")
        .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i != id)
        .collect();
    if on {
        ids.push(id.to_owned());
    }
    if ids.is_empty() {
        Value::Null
    } else {
        serde_json::to_value(ids).unwrap_or(Value::Null)
    }
}
