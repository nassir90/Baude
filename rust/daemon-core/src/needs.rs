//! What each request needs, in one place. The match has no other arm: a request added to the wire doesn't build here
//! till it's said what it needs, so none is ever let through for want of a rule.

use baude_wire::{Request as R, types as wire};

use crate::access::Level;

/// What a request needs of whoever sends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Need {
    /// Nothing: a greeting, or what's answered with only what its asker may see.
    Nothing,
    /// This machine's own user: nobody through the mesh, and no chat's tools for another.
    Here,
    /// A level on the host.
    Host(Level),
    /// Its chat: to read it or to write to it, by the host's level or a share; or a level on the host, whatever its
    /// shares.
    Chat(Level),
    /// Its chat's owner: whoever started it, while they've Baude Write here; or Host Write. No share is enough.
    Owner,
    /// Judged where it's answered, by what it's about (named there).
    Itself,
}

pub(crate) fn needs(request: &R) -> Need {
    use Level::{BaudeRead, BaudeWrite, HostRead, HostWrite};
    use Need::{Chat, Here, Host, Itself, Nothing, Owner};
    let tag = |t: Option<String>| t.unwrap_or_default();
    match request {
        // A connection: what it's then sent is filtered by what it may see.
        R::Hello(_) | R::Ping(_) | R::Subscribe(_) => Nothing,
        // Only the connection's own runs and relays, by their numbers and tokens.
        R::In(_) | R::Close(_) | R::Kill(_) | R::Mcp(_) | R::McpClose(_) | R::McpRelay(_) | R::McpLine(_) => Itself,
        R::TaskAsk(_) | R::TaskReport(_) => Itself,
        // A tunnel on from here (never one that came by the mesh), and a member's link.
        R::Relay(_) | R::Join(_) => Itself,

        // Operators.
        R::OperatorSet(_) | R::OperatorJoin(_) => Here,
        R::OperatorClaim(c) if c.card.is_some() => Host(HostWrite),
        R::OperatorClaim(_) => Here,
        R::OperatorInvite(_) => Host(HostWrite),
        R::OperatorPicture(_) | R::PresenceSet(_) => Nothing,
        R::Access(a) if a.session.clone().flatten().is_some() => Itself,
        R::AccessExplain(a) if a.session.clone().flatten().is_some() => Itself,
        R::Access(_) | R::AccessExplain(_) => Host(BaudeRead),
        R::AccessSet(_) => Itself,
        R::AgentProfiles(p) if p.set.is_some() || p.remove.is_some() => Host(HostWrite),
        R::AgentProfiles(_) => Host(BaudeRead),
        R::AgentPolicySet(_) => Chat(HostWrite),

        // The host itself.
        R::Activate(_) | R::Deactivate(_) | R::Link(_) | R::Unlink(_) => Host(HostWrite),
        R::Quit(_) | R::Restart(_) | R::UpdateNow(_) | R::Feedback(_) | R::HealthSeen(_) | R::UsageAlertDismiss(_) => Host(HostWrite),
        R::RestartStatus(_) | R::Deps(_) | R::Themes(_) | R::ThemeFile(_) => Host(BaudeRead),
        R::ThemeSave(_) | R::ThemeRemove(_) => Host(HostWrite),
        R::Fixes(f) if matches!(f.what, Some(wire::FixesWhat::List | wire::FixesWhat::Shot)) => Host(BaudeRead),
        R::Fixes(_) => Host(HostWrite),
        R::Telemetry(_) | R::TelemetryRead(_) => Itself,
        R::TelemetrySet(_) => Host(HostWrite),

        // Accounts, models and voice.
        R::Accounts(a) if matches!(a.what, wire::AccountsWhat::List | wire::AccountsWhat::Usage) => Host(BaudeRead),
        R::Accounts(_) | R::Login(_) | R::LoginCode(_) => Host(HostWrite),
        R::Deciders(d) if matches!(d.what, Some(wire::DecidersWhat::Add | wire::DecidersWhat::Remove | wire::DecidersWhat::Test)) => {
            Host(HostWrite)
        }
        R::Deciders(_) => Host(BaudeRead),
        R::Decide(_) | R::Infer(_) | R::Agent(_) | R::VoiceCall(_) | R::VoiceSpeak(_) => Host(BaudeWrite),
        R::VoiceSettings(s) if s.voice.is_some() => Host(HostWrite),
        R::VoiceSettings(_) => Host(BaudeRead),
        // (a key may name any of the host's environment variables, sent to the URL given; the MCP servers are commands
        // run here; a build runs swift)
        R::EndpointAdd(_) | R::EndpointRemove(_) | R::ModelSetup(_) | R::McpServers(_) | R::McpCall(_) => Host(HostWrite),

        // Files, Git, clusters, containers and databases.
        R::Files(_) | R::ListDir(_) | R::ReadFile(_) | R::SignalNames(_) | R::Catalogue(_) | R::Databases(_) => Host(HostRead),
        // (a fetch writes, with the host's credentials)
        R::Git(g) if g.fetch == Some(true) => Host(HostWrite),
        R::Git(_) => Host(HostRead),
        R::TrustFolder(_) => Host(HostWrite),
        R::Kube(k) => match tag(k.what.as_ref().map(crate::state::tag)).as_str() {
            "exec" | "delete" | "apply" => Host(HostWrite),
            _ => Host(HostRead),
        },
        R::Docker(d) => match tag(d.what.as_ref().map(crate::state::tag)).as_str() {
            "exec" | "start" | "stop" | "restart" | "remove" => Host(HostWrite),
            _ => Host(HostRead),
        },
        R::KubeFollow(_) | R::DockerFollow(_) => Host(HostRead),
        R::Terminal(_) | R::TerminalIn(_) | R::TerminalResize(_) | R::TerminalClose(_) | R::Terminals(_) | R::Multiplex(_) => {
            Host(HostWrite)
        }

        // Browsers: a page is navigated to the host's own files too, and answers a file picker with them.
        R::EmissionWatch(w) if w.default == Some(true) => Host(HostWrite),
        R::EmissionWatch(_) | R::EmissionWatchSay(_) => Host(BaudeRead),
        R::Emission(_) | R::EmissionServe(_) | R::EmissionAnswer(_) | R::BrowserOpen(_) => Host(HostWrite),

        // Chats. (start: a copy that only answers questions needs no more than a share)
        R::Start(_) | R::SearchChats(_) => Itself,
        R::Circumvent(_) => Host(BaudeWrite),
        R::Attach(_)
        | R::Detach(_)
        | R::Transcript(_)
        | R::Subagents(_)
        | R::SendersOp(_)
        | R::Peek(_)
        | R::ChatSize(_)
        | R::BotPicture(_)
        | R::Bookmarks(_)
        | R::Seen(_) => Chat(BaudeRead),
        R::Input(_)
        | R::AttachFile(_)
        | R::DraftSave(_)
        | R::Stop(_)
        | R::Rename(_)
        | R::Archive(_)
        | R::Unarchive(_)
        | R::HeldOp(_)
        | R::QueueOp(_)
        | R::WaitsOnOp(_)
        | R::ResumeCancel(_)
        | R::Persist(_)
        | R::Nest(_)
        | R::BookmarkAdd(_) => Chat(BaudeWrite),
        R::Rotate(_) => Chat(BaudeWrite),
        // (gone for everybody; and where its agent works. The other way to lose a conversation, rewinding it, is asked
        // for in an input: sessions::input)
        R::Delete(_) | R::SetCwd(_) => Owner,
        R::AlwaysAllow(_) => Chat(HostWrite),
        R::Autofix(a) if a.on.is_none() => Chat(BaudeRead),
        R::Autofix(_) => Chat(BaudeWrite),

        // Bots, their docs and tasks.
        R::Bot(b) if matches!(b.bot, Some(Some(_))) => Chat(HostWrite),
        R::Bot(_) => Chat(BaudeWrite),
        R::BotDocs(d) if matches!(d.action, wire::BotDocsAction::Write | wire::BotDocsAction::Review) => Chat(BaudeWrite),
        R::BotDocs(_) => Chat(BaudeRead),
        R::Memory(m) if m.text.is_some() || m.seen.is_some() => Chat(BaudeWrite),
        R::Memory(_) => Chat(BaudeRead),
        R::Notes(n) if n.action.as_deref() == Some("write") => Host(HostWrite),
        R::Notes(_) | R::Edits(_) => Host(HostRead),
        // (a proposal: somebody who may write accepts it, or doesn't)
        R::EditPropose(_) | R::EditRevise(_) | R::EditWithdraw(_) => Host(BaudeWrite),
        R::EditDecide(_) | R::EditAdopt(_) => Host(HostWrite),
        // (a script, run as the host's user)
        R::Tasks(t) if t.set.is_some() => Chat(HostWrite),
        R::Tasks(t) if t.delete.is_some() => Chat(BaudeWrite),
        R::RunTask(_) | R::TaskBind(_) => Chat(HostWrite),
        R::Tasks(_) | R::TaskGet(_) | R::TaskRunGet(_) => Chat(BaudeRead),
        R::TaskChoices(_) => Chat(HostRead),
        R::TaskStop(_) | R::AnswerTask(_) => Chat(BaudeWrite),
        R::TaskOutput(_) => Itself,

        // The Inbox: each ask by its chat.
        R::Inbox(_)
        | R::InboxPictureGet(_)
        | R::InboxPress(_)
        | R::InboxRoute(_)
        | R::InboxSay(_)
        | R::InboxDismiss(_)
        | R::InboxSendNow(_)
        | R::InboxRemove(_)
        | R::InboxRaise(_)
        | R::InboxRevise(_)
        | R::InboxWithdraw(_)
        | R::InboxWait(_)
        | R::InboxThreadReply(_) => Itself,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(request: serde_json::Value) -> Need {
        needs(&R::decode(&request).unwrap())
    }

    #[test]
    fn what_runs_as_the_hosts_user_needs_host_write() {
        let sid = "11111111-1111-4111-8111-111111111111";
        for request in [
            json!({"op": "terminal", "id": "t"}),
            json!({"op": "kube", "what": "apply"}),
            json!({"op": "docker", "what": "exec"}),
            json!({"op": "git", "what": "page", "fetch": true}),
            json!({"op": "restart", "do": "now"}),
        ] {
            assert_eq!(of(request.clone()), Need::Host(Level::HostWrite), "{request}");
        }
        for request in [
            json!({"op": "run_task", "session": sid, "id": "t1"}),
            json!({"op": "task_bind", "session": sid, "id": "t1", "name": "n"}),
            json!({"op": "tasks", "session": sid, "set": {"id": "t1", "name": "x"}}),
        ] {
            assert_eq!(of(request.clone()), Need::Chat(Level::HostWrite), "{request}");
        }
        assert_eq!(of(json!({"op": "tasks", "session": sid})), Need::Chat(Level::BaudeRead));
        assert_eq!(of(json!({"op": "set_cwd", "session": sid, "cwd": "/"})), Need::Owner);
        assert_eq!(of(json!({"op": "always_allow", "session": sid, "tool": "Bash"})), Need::Chat(Level::HostWrite));
    }

    #[test]
    fn reviewing_a_doc_is_writing_it() {
        let sid = "11111111-1111-4111-8111-111111111111";
        assert_eq!(of(json!({"op": "bot_docs", "session": sid, "action": "review"})), Need::Chat(Level::BaudeWrite));
        assert_eq!(of(json!({"op": "bot_docs", "session": sid, "action": "read"})), Need::Chat(Level::BaudeRead));
    }
}
