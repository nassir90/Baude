//! A folder Claude Code hasn't been told to trust (BaudeInternal#545), trusted for a chat (the trust_folder op), as
//! Python's baudelib/claudetrust.py does it: projects[folder].hasTrustDialogAccepted in one of this host's Claude
//! configs (its own .claude.json, or an account folder's), the rest of the file kept; read again if Claude writes it
//! meanwhile.

use std::{
    fs,
    path::{Path, PathBuf},
};

use baude_wire::types as wire;
use serde_json::{Value, json};

use crate::{
    atomic,
    server::{Server, error, req_of},
    state::{encode, os_text, real},
};

const TRIES: usize = 5;

/// The .claude.json files a trust may be written to here: the host's own, and each account folder's.
fn configs() -> Vec<PathBuf> {
    let mut out = vec![real(&baude_accounts::host_claude_json())];
    let root = baude_accounts::root();
    for entry in fs::read_dir(&root).into_iter().flatten().flatten() {
        out.push(real(&root.join(entry.file_name()).join(".claude.json")));
    }
    out
}

fn trust(folder: &str, config: &str, cwd: Option<&str>) -> Result<(), String> {
    let path = real(Path::new(config));
    if path.file_name().is_none_or(|n| n != ".claude.json") || !configs().contains(&path) {
        return Err(format!("{config} isn't one of this host's Claude configs"));
    }
    let cwd = cwd.unwrap_or_default();
    if folder.is_empty()
        || cwd.is_empty()
        || !Path::new(folder).is_absolute()
        || !Path::new(cwd).is_absolute()
    {
        return Err(format!(
            "{} isn't this chat's folder",
            if folder.is_empty() { "?" } else { folder }
        ));
    }
    let real_folder = real(Path::new(folder));
    if real_folder != real(Path::new(cwd)) || real_folder.parent().is_none() {
        return Err(format!("{folder} isn't this chat's folder"));
    }
    let stamp = |p: &Path| {
        fs::metadata(p)
            .ok()
            .map(|m| (crate::platform::mtime_ns(&m), m.len()))
    };
    for _ in 0..TRIES {
        let before = stamp(&path);
        let mut data: Value = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(os_text(&e, Some(&path))),
        };
        if !data.is_object() {
            return Err(format!("{config} isn't a Claude config"));
        }
        if !data["projects"].is_object() {
            if data.get("projects").is_none() {
                data["projects"] = json!({});
            } else {
                return Err(format!("{config} isn't a Claude config"));
            }
        }
        if data["projects"].get(folder).is_none() {
            data["projects"][folder] = json!({});
        }
        data["projects"][folder]["hasTrustDialogAccepted"] = json!(true);
        if stamp(&path) != before {
            continue;
        }
        atomic::write_json(
            &path,
            &data,
            Some(2),
            atomic::Options {
                mode: Some(0o600),
                strict: true,
            },
        )
        .map_err(|e| os_text(&e, Some(&path)))?;
        return Ok(());
    }
    Err(format!("{config} kept changing: try again"))
}

/// The trust_folder op: the chat's folder trusted, its rules taken.
pub(crate) fn handle(server: &mut Server, msg: &Value) -> Value {
    let Some(sid) = crate::state::id(&msg["session"]) else {
        let shown = msg["session"]
            .as_str()
            .map_or_else(|| crate::text::json_str(&msg["session"]), str::to_owned);
        return error(msg, format!("no session {shown}"));
    };
    let Some(s) = server.sessions.get(sid) else {
        return error(msg, format!("no session {sid}"));
    };
    if s.deleting.is_some() {
        return error(msg, format!("session {sid} is being deleted"));
    }
    let folder = msg["folder"].as_str().unwrap_or_default();
    let config = msg["config"].as_str().unwrap_or_default();
    match trust(folder, config, Some(s.meta.cwd.as_str())) {
        Ok(()) => encode(wire::Trusted {
            req: req_of(msg),
            session: sid.to_owned(),
            ..Default::default()
        }),
        Err(e) => error(msg, e),
    }
}
