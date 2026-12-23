//! Claude's list for new chats. The saved list is a startup/offline fallback. Ask the selected
//! account directly even if no Claude chat is started, and publish changes through normal Info.
use std::{
    io,
    path::PathBuf,
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

use crate::server::{ClaudeModel, Host, Identity, Server};

/// Never offer the previous account's list after switching. Older snapshots have no owner,
/// so keep those as a fallback until the first successful lookup.
pub(crate) fn select(identity: &mut Identity, profile: &str) {
    if identity
        .claude_profile
        .as_deref()
        .is_some_and(|p| p != profile)
    {
        identity.claude_models = None;
        if let Some(init) = &mut identity.init {
            init.remove("models");
        }
    }
    identity.claude_profile = Some(profile.to_owned());
}

fn models(value: &Value) -> Option<Vec<ClaudeModel>> {
    let mut list: Vec<ClaudeModel> = crate::given::read_as(value).ok()?;
    if !list.iter().any(|m| m.value != "default")
        || list.iter().any(|m| {
            m.value.trim().is_empty() || crate::sessions::program(Some(&m.value)) != "claude"
        })
    {
        return None;
    }
    for m in &mut list {
        // Some editions of the CLI say only "Opus". Keep the alias for launching, but show
        // the version it actually resolves to. Leave custom labels and opaque IDs alone.
        if let Some(label) = &mut m.display_name
            && label.eq_ignore_ascii_case(&m.value)
            && let Some(id) = m.rest.get("resolvedModel").and_then(Value::as_str)
            && let Some(version) = id.strip_prefix(&format!("claude-{}-", m.value))
        {
            let version = version.trim_end_matches("[1m]");
            let mut numbers = version.split('-');
            if let Some(major) = numbers.next().and_then(|n| n.parse::<u16>().ok()) {
                let minor = numbers.next();
                if let Some(minor) = minor.and_then(|n| n.parse::<u16>().ok()) {
                    label.push_str(&format!(" {major}.{minor}"));
                } else if minor.is_none() {
                    label.push_str(&format!(" {major}"));
                }
            }
        }
    }
    Some(list)
}

/// Both forms reach clients. Update them together, preserving commands and other init fields.
fn install(identity: &mut Identity, list: Vec<ClaudeModel>) {
    identity
        .init
        .get_or_insert_default()
        .insert("models".into(), json!(list));
    identity.claude_models = Some(list);
}

fn save(server: &mut Server) {
    server.info_dirty = true;
    if let Err(e) =
        crate::state::write_json_indented(&server.dir.join("server.json"), &server.identity)
    {
        eprintln!("baude-server: saving Claude models: {e}");
    }
}

/// A chat kept on another Claude subscription retains that subscription's own initialize
/// response. It neither consumes nor replaces the selected account's model list.
pub(crate) fn other_account(identity: &Identity, meta: &crate::meta::SessionMeta) -> bool {
    let profile = meta.profiles.get("claude").map_or("", String::as_str);
    identity
        .claude_profile
        .as_deref()
        .is_some_and(|p| p != profile)
        && crate::sessions::program(meta.model.as_deref()) == "claude"
}

/// A real chat also supplies commands and output styles, and works on CLIs without safe mode.
pub(crate) fn learn(server: &mut Server, given: &Value) {
    let init = server.identity.init.get_or_insert_default();
    for field in ["commands", "output_style", "available_output_styles"] {
        if let Some(value) = given.get(field) {
            init.insert(field.into(), value.clone());
        }
    }
    if let Some(list) = models(&given["models"]) {
        install(&mut server.identity, list);
    }
    save(server);
}

pub(crate) fn selected(server: &mut Server, profile: &str) {
    if server.identity.claude_profile.as_deref() != Some(profile) {
        select(&mut server.identity, profile);
        save(server);
    }
}

#[derive(PartialEq, Eq)]
struct Source {
    profile: String,
    exe: PathBuf,
    modified: Option<SystemTime>,
}

fn source() -> Option<Source> {
    let exe = crate::agent::claude()?;
    let profile = baude_accounts::selected("claude");
    if baude_accounts::disabled(&baude_accounts::usage_key("claude", &profile)) {
        return None;
    }
    let modified = std::fs::metadata(&exe).ok()?.modified().ok();
    Some(Source {
        profile,
        exe,
        modified,
    })
}

fn reply(output: &[u8]) -> Option<Vec<ClaudeModel>> {
    output.split(|b| *b == b'\n').find_map(|line| {
        let msg: crate::agentmsg::Said = serde_json::from_slice(line).ok()?;
        let response = msg.response?;
        if msg.kind.as_deref() != Some("control_response")
            || response.request_id.as_deref() != Some("models")
            || !response.succeeded()
        {
            return None;
        }
        models(&response.response?["models"])
    })
}

/// No prompt, project, tools, or persistent session. Close stdin and let Claude finish updating
/// its own account cache. Bound both the output and the lifetime of a misbehaving CLI.
async fn probe(source: &Source) -> io::Result<Vec<ClaudeModel>> {
    let mut cmd = Command::new(&source.exe);
    cmd.args([
        "-p",
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--safe-mode",
        "--strict-mcp-config",
        "--setting-sources",
        "user",
        "--no-session-persistence",
    ])
    .current_dir(crate::state::home())
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    let token = crate::accounts::claude_profile(&source.profile, &mut cmd)?;
    let mut child = cmd.spawn()?;
    drop(token);
    child.stdin.take().unwrap().write_all(
        b"{\"type\":\"control_request\",\"request_id\":\"models\",\"request\":{\"subtype\":\"initialize\"}}\n"
    ).await?;
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .take(4 * 1024 * 1024)
        .read_to_end(&mut output)
        .await?;
    if !child.wait().await?.success() {
        return Err(io::Error::other("Claude discovery exited unsuccessfully"));
    }
    reply(&output).ok_or_else(|| io::Error::other("no usable Claude model list"))
}

pub(crate) fn start(host: &Host) {
    let wake = host.lock().unwrap().setup.claude_lookup.clone();
    let weak = Arc::downgrade(host);
    tokio::spawn(async move {
        let mut last = None;
        let mut due = Instant::now();
        // One worker per daemon. Wake on subscribe/account selection. While connected,
        // check for CLI upgrades once a minute, without spawning it on every check.
        let minute = Duration::from_secs(60);
        let mut wait = minute;
        loop {
            let _ = tokio::time::timeout(wait, wake.notified()).await;
            wait = minute;
            let Some(host) = weak.upgrade() else { return };
            if !host
                .lock()
                .unwrap()
                .connections
                .values()
                .any(|c| c.subscribed)
            {
                continue;
            }
            let Ok(Some(current)) = tokio::task::spawn_blocking(source).await else {
                last = None;
                continue;
            };
            let changed = last.as_ref() != Some(&current);
            if !changed && Instant::now() < due {
                wait = minute.min(due.saturating_duration_since(Instant::now()));
                continue;
            }
            let before = {
                let mut server = host.lock().unwrap();
                selected(&mut server, &current.profile);
                server.identity.claude_models.clone()
            };
            let found = tokio::time::timeout(Duration::from_secs(15), probe(&current)).await;
            // A sign-in, account switch or CLI upgrade can race with the lookup.
            let now = tokio::task::spawn_blocking(source).await.ok().flatten();
            if now.as_ref() != Some(&current) {
                last = None;
                continue;
            }
            let Ok(Ok(list)) = found else {
                // Leave the last successful list alone and retry on the next minute tick.
                due = Instant::now() + minute;
                last = Some(current);
                continue;
            };
            let mut server = host.lock().unwrap();
            if server.identity.claude_profile.as_deref() != Some(&current.profile) {
                continue;
            }
            let raced = server.identity.claude_models != before;
            if !raced && before.as_ref() != Some(&list) {
                install(&mut server.identity, list);
                save(&mut server);
            }
            // The first initialize after an upgrade can return the previous list while
            // refreshing Claude's cache. Read again once after it exits.
            if changed || raced {
                wait = Duration::from_secs(3);
                due = Instant::now() + wait;
            } else {
                due = Instant::now() + Duration::from_secs(900);
            }
            last = Some(current);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_partial_and_unrelated_replies() {
        for input in [
            json!([]),
            json!([{"value":"default"}]),
            json!([{"value":"opus"},{}]),
            json!([{"value":" "}]),
            json!([{"value":"codex/default"}]),
        ] {
            assert!(models(&input).is_none());
        }
        let other = json!({"type":"control_response","response":{"request_id":"other","subtype":"success",
            "response":{"models":[{"value":"opus"}]}}});
        assert!(reply(other.to_string().as_bytes()).is_none());
    }

    #[test]
    fn refresh_preserves_metadata_and_account_switch_drops_the_old_list() {
        let mut identity = Identity::default();
        select(&mut identity, "a");
        identity
            .init
            .get_or_insert_default()
            .insert("commands".into(), json!(["help"]));
        let list = models(&json!([
            {"value":"opus","displayName":"Opus","resolvedModel":"claude-opus-5-6[1m]","supportsFastMode":true},
            {"value":"sonnet","displayName":"Custom","resolvedModel":"claude-sonnet-5-6"}
        ])).unwrap();
        install(&mut identity, list);
        select(&mut identity, "a");
        let init = identity.init.as_ref().unwrap();
        assert_eq!(init["commands"], json!(["help"]));
        assert_eq!(init["models"], json!(identity.claude_models));
        assert_eq!(init["models"][0]["displayName"], "Opus 5.6");
        assert_eq!(init["models"][0]["supportsFastMode"], true);
        assert_eq!(init["models"][1]["displayName"], "Custom");
        let mut chat = crate::meta::SessionMeta::default();
        chat.profiles.insert("claude".into(), "a".into());
        assert!(!other_account(&identity, &chat));
        select(&mut identity, "b");
        assert!(other_account(&identity, &chat));
        assert!(identity.claude_models.is_none());
        assert!(!identity.init.unwrap().contains_key("models"));
    }
}
