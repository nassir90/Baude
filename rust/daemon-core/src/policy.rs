//! What an agent may do on its own account, and how its commands are contained.
//!
//! A chat's policy is a profile's, its own, or the host's default (Unrestricted: what every agent had before). A chat
//! started by somebody with less than Host Write is always contained, whatever it says: that's the whole difference
//! between Baude Write and Host Write. It's worked out again at every launch, from what they may do then.
//!
//! contained() says what the next agent will be. SandboxState says what the one running was really started with.

use std::path::{Path, PathBuf};

use baude_wire::{Outgoing, types as wire};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    access::Level,
    server::{Origin, Req, Server, failed},
    state::{Session, home, read_kept, real},
    wording::{say, say_with},
};

/// How an agent's commands are contained.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sandbox {
    #[default]
    None,
    Workspace,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Policy {
    pub sandbox: Sandbox,
    /// The most its mesh tools may do.
    pub level: Level,
}

const UNRESTRICTED: Policy = Policy { sandbox: Sandbox::None, level: Level::HostWrite };
const WORKSPACE: Policy = Policy { sandbox: Sandbox::Workspace, level: Level::BaudeWrite };
const READ_ONLY: Policy = Policy { sandbox: Sandbox::ReadOnly, level: Level::HostRead };

/// A profile's most characters, and how many a host keeps.
const NAME_MAX: usize = 40;
const PROFILES_MAX: usize = 64;

impl Policy {
    fn of(given: &wire::AgentPolicy) -> Self {
        let sandbox = serde_json::to_value(&given.sandbox).ok().and_then(|v| serde_json::from_value(v).ok());
        // (one this version doesn't know: the narrowest)
        Self { sandbox: sandbox.unwrap_or(Sandbox::ReadOnly), level: Level::of(&given.level) }
    }

    pub fn wire(self) -> wire::AgentPolicy {
        wire::AgentPolicy {
            sandbox: serde_json::from_value(json!(self.sandbox)).unwrap_or(wire::AgentPolicySandbox::None),
            level: self.level.wire().unwrap_or(wire::AgentPolicyLevel::None),
        }
    }

    /// Both of two policies at once.
    fn and(self, other: Policy) -> Policy {
        Policy { sandbox: self.sandbox.max(other.sandbox), level: self.level.min(other.level) }
    }
}

/// A chat's policy as its file has it (one that can't be read: the narrowest).
pub(crate) fn kept<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Policy>, D::Error> {
    let given = serde_json::Value::deserialize(d)?;
    Ok((!given.is_null()).then(|| serde_json::from_value(given).unwrap_or(READ_ONLY)))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Profile {
    name: String,
    policy: Policy,
}

/// The host's profiles: those every host has, and those made here (agent-profiles.json).
pub(crate) struct Profiles {
    path: PathBuf,
    made: Vec<Profile>,
}

fn built_in() -> [(String, Policy); 3] {
    [("unrestricted", UNRESTRICTED), ("workspace", WORKSPACE), ("read_only", READ_ONLY)]
        .map(|(key, policy)| (say(&format!("access.profile_{key}"), &[]), policy))
}

impl Profiles {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("agent-profiles.json");
        Self { made: read_kept(&path).unwrap_or_default(), path }
    }

    fn get(&self, name: &str) -> Option<Policy> {
        built_in()
            .into_iter()
            .find(|(n, _)| n == name)
            .map(|(_, p)| p)
            .or_else(|| self.made.iter().find(|p| p.name == name).map(|p| p.policy))
    }

    fn shown(&self) -> Vec<wire::AgentProfile> {
        let one = |name: &str, policy: Policy, built_in: bool| wire::AgentProfile {
            name: name.to_owned(),
            policy: policy.wire(),
            built_in: Some(built_in),
        };
        built_in()
            .iter()
            .map(|(name, policy)| one(name, *policy, true))
            .chain(self.made.iter().map(|p| one(&p.name, p.policy, false)))
            .collect()
    }

    fn save(&self) -> Result<(), String> {
        crate::state::write_json(&self.path, &self.made).map_err(|e| format!("agent-profiles.json: {e}"))
    }
}

/// Who started a chat, as a connection of theirs would come (None: this machine's own user).
fn starter(server: &Server, session: &Session) -> Option<Origin> {
    let meta = &session.meta;
    let own = server.operators.own();
    match &meta.started_by {
        // (a member's: a grant to that machine counts too, and the operator it's known to act for by now)
        Some(by) => {
            let known = by.operator.clone().or_else(|| server.operators.of_member(&by.id).map(str::to_owned));
            let origin = Origin { operator: known, ..by.origin() };
            // (this machine's own user's, from any machine of theirs that may do it all here and no chat with less)
            let ours = by.ours || own.is_some() && server.access.who(&origin) == own;
            (!ours || server.access.level(Some(&origin)) < Level::HostWrite).then_some(origin)
        }
        None => meta.operator.as_deref().filter(|id| Some(*id) != own).map(|id| Origin {
            verified: true,
            operator: Some(id.to_owned()),
            ..Default::default()
        }),
    }
}

/// The policy a chat asks for: its own, its profile's, or none said.
fn asked(server: &Server, session: &Session) -> Policy {
    match (&session.meta.policy, &session.meta.profile) {
        (Some(own), _) => *own,
        // (a profile that's gone: contained, till somebody says otherwise. One moved here from a host that had more of
        // them is so too)
        (None, Some(name)) => server.profiles.get(name).unwrap_or(WORKSPACE),
        (None, None) => UNRESTRICTED,
    }
}

/// What a chat's agent may do: what it asks for, and no more than whoever started it may do now.
pub(crate) fn policy(server: &Server, session: &Session) -> Policy {
    let asked = asked(server, session);
    match starter(server, session) {
        None => asked,
        Some(origin) => match server.access.level(Some(&origin)) {
            Level::HostWrite => asked,
            level => asked.and(Policy { sandbox: Sandbox::Workspace, level }),
        },
    }
}

/// Is it contained because of who started it (so nobody but its host's own can loosen it)?
pub(crate) fn forced(server: &Server, session: &Session) -> bool {
    starter(server, session).is_some_and(|origin| server.access.level(Some(&origin)) < Level::HostWrite)
}

/// The program with a sandbox a chat's agent runs on, by its name (None: it has none).
fn sandboxed_program(session: &Session) -> Option<&'static str> {
    let model = session.meta.model.as_deref();
    // (one of another host's model has its tools here, run by Baude itself with nothing round them: proxied.rs)
    if crate::models::proxied(model).is_some() {
        return None;
    }
    match crate::sessions::program(model) {
        "claude" => Some("Claude Code"),
        "codex" => Some("Codex"),
        _ => None,
    }
}

/// Will a chat's commands be contained when its agent next runs?
pub(crate) fn contained(server: &Server, session: &Session) -> bool {
    session.meta.asks || policy(server, session).sandbox != Sandbox::None
}

/// The containment to launch a chat's agent with, or why it can't be launched: a program with no sandbox, or a folder
/// that would let its files out of one.
pub(crate) fn launch(server: &Server, session: &Session) -> Result<Sandbox, String> {
    let policy = policy(server, session);
    if policy.sandbox == Sandbox::None {
        return Ok(Sandbox::None);
    }
    let Some(program) = sandboxed_program(session) else {
        let program = session.meta.model.clone().unwrap_or_default();
        return Err(say_with("access.no_sandbox_program", &[("program", program.into())]));
    };
    // (Codex's keeps what's written in its folder, but reads the whole disk: this host's keys, and so its rights)
    if program == "Codex" && forced(server, session) {
        return Err(say_with("access.reads_keys", &[("program", program.into())]));
    }
    let folders = std::iter::once(session.meta.cwd.as_str()).chain(session.meta.options.add_dirs.iter().map(String::as_str));
    for folder in folders {
        if !holds(server, Path::new(folder)) {
            return Err(say("access.not_in_home", &[]));
        }
    }
    Ok(policy.sandbox)
}

/// The folders nothing contained may read or write, and nobody below Host Write is given files of: what's in them makes
/// somebody Host Write here, or elsewhere.
pub(crate) fn secret_folders(dir: &Path) -> Vec<PathBuf> {
    let home = home();
    let mut all = vec![dir.to_owned(), crate::state::state_home().join("baude"), crate::state::runtime_dir()];
    all.extend(
        [
            ".ssh", ".aws", ".azure", ".gnupg", ".kube", ".docker", ".config/gcloud", ".config/gh", ".config/baude", ".netrc",
            ".git-credentials", ".local/share/keyrings", "Library/Keychains", ".codex/auth.json", ".claude/.credentials.json",
            ".claude.json", ".pi/agent/auth.json", ".gemini",
        ]
        .map(|p| home.join(p)),
    );
    all.iter().map(|p| real(p)).collect()
}

/// Is a path (resolved) in one of those folders?
pub(crate) fn secret(dir: &Path, path: &Path) -> bool {
    secret_folders(dir).iter().any(|f| path.starts_with(f))
}

/// May a contained agent work in a folder: not the home folder or one above it, nor where the programs' own settings and
/// Baude's are (files changed there run, or are read, outside any sandbox).
pub(crate) fn holds(server: &Server, folder: &Path) -> bool {
    let (folder, home) = (real(folder), real(&home()));
    let settings = [".claude", ".codex", ".config", "Library/LaunchAgents", ".local/bin", "bin"].map(|p| real(&home.join(p)));
    folder.is_absolute()
        && !home.starts_with(&folder)
        && !settings.iter().any(|s| folder.starts_with(s))
        && !secret_folders(&server.dir).iter().any(|s| folder.starts_with(s) || s.starts_with(&folder))
}

/// All there is in top but the way down to own, and what a host keeps there whether it's written yet or not.
fn beside(top: &Path, own: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = ["access.json", "access-log.jsonl", "operators.json", "operator-key", "operator-invites.json", "agent-profiles.json", "links.json", "sessions", "senders"]
        .map(|name| top.join(name))
        .into();
    for folder in own.ancestors().skip(1).take_while(|f| f.starts_with(top)) {
        all.extend(std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| !own.starts_with(p)));
    }
    all.sort();
    all.dedup();
    all
}

/// What Claude Code may have in its own environment that its commands aren't given.
const SECRET_VARS: [&str; 6] = [
    "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
    "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_MESSAGING_SOCKET",
];

/// Claude Code's settings for a contained agent (--settings: a project's own can't undo them).
///
/// Its sandbox holds the commands it runs; its own file tools go by its permissions, so what it may not read or change
/// is said to both. Without failIfUnavailable it would run with none, and say nothing.
///
/// own: a Bot's memory folder, in the host's state: everything beside it on the way there is kept from it instead.
pub(crate) fn claude_settings(dir: &Path, sandbox: Sandbox, cwd: &str, own: Option<&Path>) -> String {
    let mut secrets = secret_folders(dir);
    if let Some(own) = own.map(real) {
        let around: Vec<PathBuf> = secrets.iter().filter(|s| own.starts_with(s)).cloned().collect();
        secrets.retain(|s| !own.starts_with(s));
        secrets.extend(around.iter().flat_map(|top| beside(top, &own)));
    }
    let secrets: Vec<String> = secrets.iter().map(|p| p.display().to_string()).collect();
    let deny = secrets.iter().flat_map(|p| ["Read", "Edit"].map(|tool| [format!("{tool}(/{p})"), format!("{tool}(/{p}/**)")])).flatten();
    let mut deny: Vec<String> = if sandbox == Sandbox::ReadOnly {
        deny.chain(["Edit", "Write", "NotebookEdit"].map(str::to_owned)).collect()
    } else {
        deny.collect()
    };
    // (what git and the programs run by themselves later, outside any sandbox)
    let mut no_write: Vec<String> =
        [".git/config", ".git/config.worktree", ".git/hooks", ".mcp.json", ".claude", ".vscode", ".idea"]
            .iter()
            .map(|p| format!("{cwd}/{p}"))
            .collect();
    if sandbox == Sandbox::ReadOnly {
        no_write = vec![cwd.to_owned()];
    }
    // (its own file tools ask before they change some of these: whoever started it isn't who may say yes)
    deny.extend(no_write.iter().flat_map(|p| [format!("Edit(/{p})"), format!("Edit(/{p}/**)")]));
    no_write.extend(secrets.iter().cloned());
    json!({
        "sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "excludedCommands": [],
            "filesystem": {"denyRead": secrets, "denyWrite": no_write},
            "network": {"allowUnixSockets": [], "allowAllUnixSockets": false},
            // (its own sign-in, and the way to other chats of Claude Code's)
            "credentials": {"envVars": SECRET_VARS.map(|name| json!({"name": name, "mode": "deny"}))},
        },
        "permissions": {"deny": deny, "blockWritesOutsideWorkingDirectories": true},
    })
    .to_string()
}

/// What an agent was started with, as it's said of it.
pub(crate) fn state(server: &Server, session: &Session) -> wire::SandboxState {
    let by = sandboxed_program(session);
    let Some(ran) = session.contained.filter(|_| session.process.is_some()) else {
        return wire::SandboxState { on: Some(None), by: Some(by.map(str::to_owned)), why: say("access.sandbox_unknown", &[]) };
    };
    match (ran, by) {
        (Sandbox::None, _) => wire::SandboxState {
            on: Some(Some(false)),
            by: Some(None),
            why: say_with("access.sandbox_off", &[("host", server.name().into())]),
        },
        (_, by) => wire::SandboxState {
            on: Some(Some(true)),
            by: Some(by.map(str::to_owned)),
            why: say_with("access.sandbox_on", &[("program", by.unwrap_or_default().into())]),
        },
    }
}

/// Those whose agents run with less round them than they now may (somebody's level lowered, a machine let go of):
/// stopped at once. Their next launch is contained as it should be.
pub(crate) fn hold(server: &mut Server) {
    let loose: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| s.process.as_ref().is_some_and(|p| !p.stopping) && outgrown(server, s))
        .map(|(id, _)| id.clone())
        .collect();
    for id in loose {
        if let Some(process) = server.sessions.get_mut(&id).and_then(|s| s.process.as_mut()) {
            process.stop(true, true);
        }
    }
}

/// Was a chat's agent started with less round it than it would be now?
pub(crate) fn outgrown(server: &Server, session: &Session) -> bool {
    session.contained.is_some_and(|had| had < policy(server, session).sandbox)
}

/// Who a chat's tools act for, and no more than its policy lets them (None: this machine's own user, with no limit). A
/// chat that isn't here is nobody's.
pub(crate) fn acting(server: &Server, sid: &str) -> Option<Origin> {
    let Some(session) = server.sessions.get(sid) else { return Some(Origin::default()) };
    let policy = policy(server, session);
    let who = starter(server, session);
    if who.is_none() && policy.level == Level::HostWrite {
        return None;
    }
    let ours = who.is_none();
    let (member, verified, operator) = who.map_or((server.id().to_owned(), true, None), |o| {
        let operator = server.access.who(&o).map(str::to_owned);
        (o.member, o.verified, operator)
    });
    Some(Origin {
        member,
        verified,
        acting: if ours { server.operators.own().map(str::to_owned) } else { operator },
        most: Some(policy.level),
        chat: true,
        ours,
        session: Some(sid.to_owned()),
        ..Default::default()
    })
}

pub(crate) fn profiles(server: &mut Server, req: Req, asked: &wire::AgentProfiles) -> Outgoing {
    let made = (|| {
        if let Some(set) = &asked.set {
            let name = crate::state::tidy(&set.name, NAME_MAX).trim().to_owned();
            if name.is_empty() || built_in().iter().any(|(n, _)| *n == name) {
                return Err(say("access.bad_profile", &[]));
            }
            let policy = Policy::of(&set.policy);
            let many = server.profiles.made.len() >= PROFILES_MAX;
            match server.profiles.made.iter_mut().find(|p| p.name == name) {
                Some(had) => had.policy = policy,
                None if many => return Err(say("access.many_profiles", &[])),
                None => server.profiles.made.push(Profile { name, policy }),
            }
        }
        if let Some(name) = &asked.remove {
            if server.sessions.values().any(|s| s.meta.profile.as_ref() == Some(name)) {
                return Err(say("access.profile_used", &[]));
            }
            server.profiles.made.retain(|p| p.name != *name);
        }
        if asked.set.is_some() || asked.remove.is_some() { server.profiles.save() } else { Ok(()) }
    })();
    match made {
        Ok(()) => wire::AgentProfilesReply { req, profiles: server.profiles.shown(), ..Default::default() }.into(),
        Err(why) => failed(req, why).into(),
    }
}

/// agent_policy_set, for a chat its asker has Host Write for (needs::needs). Its agent has it from its next launch.
pub(crate) fn set(server: &Server, session: &mut Session, req: Req, asked: &wire::AgentPolicySet) -> Outgoing {
    let profile = asked.profile.clone().flatten();
    let own = asked.policy.clone().flatten().map(|p| Policy::of(&p));
    if let Some(name) = &profile
        && server.profiles.get(name).is_none()
    {
        return failed(req, say("access.no_profile", &[])).into();
    }
    let before = session.meta.clone();
    (session.meta.profile, session.meta.policy) = (profile.clone().filter(|_| own.is_none()), own);
    let said = launch(server, session).err();
    if let Some(why) = said {
        session.meta = before;
        return failed(req, why).into();
    }
    if let Err(issue) = session.save(&server.dir) {
        session.meta = before;
        return failed(req, issue.to_string()).into();
    }
    session.tools_changed = session.process.is_some();
    wire::AgentPolicyReply {
        req,
        session: session.session_id().to_owned(),
        profile: Some(session.meta.profile.clone()),
        policy: policy(server, session).wire(),
        sandbox: Some(state(server, session)),
        ..Default::default()
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_policies_at_once_are_the_narrowest_of_each() {
        let both = UNRESTRICTED.and(Policy { sandbox: Sandbox::Workspace, level: Level::BaudeWrite });
        assert_eq!(both, WORKSPACE);
        assert_eq!(READ_ONLY.and(WORKSPACE), READ_ONLY);
    }

    #[test]
    fn a_contained_claude_cannot_run_a_command_outside_or_read_the_keys() {
        let dir = tempfile::tempdir().unwrap();
        let settings: serde_json::Value =
            serde_json::from_str(&claude_settings(dir.path(), Sandbox::Workspace, "/work/app", None)).unwrap();
        let sandbox = &settings["sandbox"];
        assert_eq!(
            (&sandbox["enabled"], &sandbox["failIfUnavailable"], &sandbox["allowUnsandboxedCommands"]),
            (&json!(true), &json!(true), &json!(false))
        );
        let state = real(dir.path()).display().to_string();
        assert!(sandbox["filesystem"]["denyRead"].as_array().unwrap().contains(&json!(state)));
        assert!(settings["permissions"]["deny"].as_array().unwrap().contains(&json!(format!("Read(/{state}/**)"))));
        assert!(sandbox["filesystem"]["denyWrite"].as_array().unwrap().contains(&json!("/work/app/.git/hooks")));
        let read: serde_json::Value = serde_json::from_str(&claude_settings(dir.path(), Sandbox::ReadOnly, "/work/app", None)).unwrap();
        assert!(read["permissions"]["deny"].as_array().unwrap().contains(&json!("Write")));
    }
}
