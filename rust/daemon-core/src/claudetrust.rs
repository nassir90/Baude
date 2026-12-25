//! A folder Claude Code hasn't been told to trust (BaudeInternal#545), trusted for a chat (the trust_folder op), as
//! the CLI keeps it: projects[folder].hasTrustDialogAccepted in one of this host's Claude
//! configs (its own .claude.json, or an account folder's), the rest of the file kept; read again if Claude writes it
//! meanwhile.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use baude_wire::types as wire;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    atomic,
    given::{self, Lenient, Object},
    server::Server,
    state::{os_text, real},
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
    write_trust(&path, folder, config)
}

/// projects[folder].hasTrustDialogAccepted set in the Claude config at path, the rest of it kept (written again if
/// Claude writes it meanwhile).
fn write_trust(path: &Path, folder: &str, config: &str) -> Result<(), String> {
    let stamp = |p: &Path| {
        fs::metadata(p)
            .ok()
            .map(|m| (crate::platform::mtime_ns(&m), m.len()))
    };
    for _ in 0..TRIES {
        let before = stamp(path);
        // (Claude's own file, any JSON: the rest of it is written back as it was)
        let mut data: Value = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(os_text(&e, Some(path))),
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
        if stamp(path) != before {
            continue;
        }
        atomic::write_json(
            path,
            &data,
            Some(2),
            atomic::Options {
                mode: Some(0o600),
                strict: true,
            },
        )
        .map_err(|e| os_text(&e, Some(path)))?;
        return Ok(());
    }
    Err(format!("{config} kept changing: try again"))
}

/// A Claude config, as far as it's read here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Config {
    #[serde(deserialize_with = "given::lenient")]
    projects: BTreeMap<String, Lenient<Object<Project>>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Project {
    #[serde(rename = "hasTrustDialogAccepted", deserialize_with = "given::only_true")]
    trusted: bool,
}

/// Whether the Claude config at path trusts folder.
fn trusts(path: &Path, folder: &str) -> bool {
    fs::read(path)
        .ok()
        .and_then(|bytes| given::parse::<Object<Config>>(&bytes))
        .is_some_and(|Object(config)| config.projects.get(folder).is_some_and(|project| project.0.0.trusted))
}

/// A chat another started trusted where that one is (BaudeInternal#636): its folder trusted in each of this host's
/// Claude configs that trusts its parent's, so its project's allow rules are taken as its parent's are.
pub(crate) fn inherit(parent: &str, child: &str) {
    if child.is_empty() || !Path::new(child).is_absolute() {
        return;
    }
    for path in configs() {
        if trusts(&path, parent) && !trusts(&path, child) {
            if let Err(error) = write_trust(&path, child, &path.display().to_string()) {
                eprintln!("baude-server: trusting {child} as {parent} is: {error}");
            }
        }
    }
}

/// The trust_folder op: the chat's folder trusted, its rules taken.
pub(crate) fn handle(server: &mut Server, asked: &wire::TrustFolder) -> baude_wire::Outgoing {
    let error = |issue: String| crate::server::failed(asked.req.clone(), issue).into();
    let sid = asked.session.as_str();
    let Some(s) = server.sessions.get(sid).filter(|_| crate::state::is_id(sid)) else {
        return error(format!("no session {sid}"));
    };
    if s.deleting.is_some() {
        return error(format!("session {sid} is being deleted"));
    }
    match trust(&asked.folder, &asked.config, Some(s.meta.cwd.as_str())) {
        Ok(()) => wire::Trusted { req: asked.req.clone(), session: sid.to_owned(), ..Default::default() }.into(),
        Err(e) => error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_trusted_only_where_its_config_says_true() {
        let path = std::env::temp_dir().join(format!("baude-trusts-{}.json", uuid::Uuid::new_v4()));
        let trusted = |config: &str| {
            fs::write(&path, config).unwrap();
            trusts(&path, "/p")
        };
        assert!(trusted(r#"{"n": 1.5, "projects": {"/other": 3, "/p": {"x": [], "hasTrustDialogAccepted": true}}}"#));
        for not in [
            r#"{"projects": {"/p": {"hasTrustDialogAccepted": 1}}}"#,
            r#"{"projects": {"/p": {}}}"#,
            r#"{"projects": {"/p": [true]}}"#,
            r#"{"projects": [{"/p": {"hasTrustDialogAccepted": true}}]}"#,
            r#"[{"/p": {"hasTrustDialogAccepted": true}}]"#,
            "",
        ] {
            assert!(!trusted(not), "{not}");
        }
        let _ = fs::remove_file(&path);
    }
}
