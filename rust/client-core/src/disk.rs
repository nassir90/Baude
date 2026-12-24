//! This machine's Claude Code chats as their transcripts on disk have them (transcripts.py's scan_session and
//! sessionlist.list_sessions): the terminal's, Claude Desktop's and the SDK's, which the host process doesn't list
//! until one is taken up. Both frontends list them under this machine, as the Python app does.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use baude_wire::types::Session;
use serde::Deserialize;

use crate::state::{Transcript, TranscriptChunk};

/// $CLAUDE_CONFIG_DIR/projects, else ~/.claude/projects: one folder per project, one JSONL per chat.
pub fn projects_dir() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".claude")))
        .map(|dir| dir.join("projects"))
}

fn epoch(stamp: &str) -> Option<f64> {
    let at: jiff::Timestamp = stamp.parse().ok()?;
    Some(at.as_millisecond() as f64 / 1000.0)
}

const UNTYPED: [&str; 6] = [
    "<system-reminder",
    "<local-command",
    "Caveat:",
    "<task-notification",
    "<ci-monitor-event",
    "[Request interrupted",
];

#[derive(Default, Deserialize)]
struct DiskRecord {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default, rename = "customTitle")]
    custom_title: Option<String>,
    #[serde(default, rename = "agentName")]
    agent_name: Option<String>,
    #[serde(default, rename = "relocatedCwd")]
    relocated_cwd: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default, rename = "isMeta")]
    is_meta: Option<bool>,
    /// Claude Code's own row beside a turn (an image's scaling note): never typed.
    #[serde(default, rename = "turnCompanion")]
    turn_companion: Option<bool>,
    #[serde(default, rename = "isSidechain")]
    is_sidechain: Option<bool>,
    #[serde(default, rename = "isCompactSummary")]
    is_compact_summary: Option<bool>,
    #[serde(default)]
    message: Option<DiskMessage>,
}

#[derive(Default, Deserialize)]
struct DiskMessage {
    #[serde(default)]
    content: Option<DiskContent>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum DiskContent {
    Text(String),
    Parts(Vec<DiskPart>),
}

#[derive(Default, Deserialize)]
struct DiskPart {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    text: Option<String>,
}

/// What was typed in a user record (none for tool results, meta records and injected text).
fn typed(record: &DiskRecord) -> Option<String> {
    if record.is_meta == Some(true)
        || record.turn_companion == Some(true)
        || record.is_sidechain == Some(true)
        || record.is_compact_summary == Some(true)
    {
        return None;
    }
    let text = match record.message.as_ref()?.content.as_ref()? {
        DiskContent::Text(text) => text.clone(),
        DiskContent::Parts(parts) => {
            if parts.iter().any(|part| part.kind == "tool_result") {
                return None;
            }
            parts
                .iter()
                .filter(|part| part.kind == "text")
                .filter_map(|part| part.text.as_deref())
                .filter(|text| !baude_wire::is_image_scale_note(text))
                .collect::<Vec<_>>()
                .join(" ")
        }
    };
    let text = text.trim();
    (!text.is_empty() && !baude_wire::is_image_scale_note(text) && !UNTYPED.iter().any(|start| text.starts_with(start)))
        .then(|| text.to_owned())
}

fn json_number(value: f64) -> Option<serde_json::Number> {
    serde_json::Number::from_f64(value)
}

/// A chat's listing from its transcript: None if it isn't worth listing (no prompts and no title).
pub fn scan(path: &Path) -> Option<Session> {
    let id = path.file_stem()?.to_str()?.to_owned();
    let mtime = fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0.0, |at| at.as_secs_f64());
    let file = BufReader::new(fs::File::open(path).ok()?);
    let (mut title, mut summary, mut agent, mut cwd, mut relocated) =
        (None, None, None, None, None);
    let (mut born, mut said, mut first, mut prompts) = (None::<String>, None::<String>, None, 0i64);
    for line in file.split(b'\n') {
        let Ok(line) = line else { break };
        let Ok(record) = serde_json::from_slice::<DiskRecord>(&line) else {
            continue;
        };
        if born.is_none() {
            born = record.timestamp.clone();
        }
        match record.kind.as_str() {
            "custom-title" => title = record.custom_title.or(title),
            "agent-name" => agent = record.agent_name.or(agent),
            "relocated" => relocated = record.relocated_cwd.or(relocated),
            "summary" => summary = record.summary.or(summary),
            "user" => {
                if cwd.is_none() {
                    cwd = record.cwd.clone();
                }
                if let Some(text) = typed(&record) {
                    prompts += 1;
                    first.get_or_insert(text);
                    if let Some(stamp) = record.timestamp
                        && said.as_deref().is_none_or(|said| stamp.as_str() > said)
                    {
                        said = Some(stamp);
                    }
                }
            }
            _ => {}
        }
    }
    let first = first.map(|text: String| {
        let plain: String = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace("**", "")
            .replace('`', "");
        let mut short: String = plain.chars().take(90).collect();
        if plain.chars().count() > 90 {
            short.push('…');
        }
        short
    });
    let title = title.or(agent).or(summary).or(first);
    if prompts == 0 && title.is_none() {
        return None;
    }
    let created = born.as_deref().and_then(epoch);
    let said_ts = said
        .as_deref()
        .and_then(epoch)
        .or(created)
        .unwrap_or(mtime);
    Some(Session {
        id,
        title: Some(title),
        cwd: Some(relocated.or(cwd)),
        model: None,
        fast: None,
        effort: None,
        mode: None,
        next_permission_mode: None,
        delivery_hold: None,
        group: None,
        created: Some(created.and_then(json_number)),
        said: Some(json_number(said_ts)),
        updated: Some(json_number(mtime)),
        size: None,
        state: None,
        prompts: Some(prompts.into()),
        cli_id: None,
        transcript: Some(Some(path.to_string_lossy().into_owned())),
        archived: None,
        draft: None,
        written: None,
        subagents: None,
        commands: None,
        running_tasks: None,
        cut: None,
        bot: None,
        rotated: None,
        autofix: None,
        peeks: None,
        doing: None,
        acting: None,
        context: None,
        on_phone: None,
        fork_from: None,
        browser: None,
        bot_of: None,
        spawned_by: None,
        bot_child_archive_at: None,
        task_runs: None,
        task_asks: None,
        task_run: None,
        desktop: None,
        taken_up: None,
        elsewhere: None,
        start_key: None,
        account: None,
        account_gone: None,
        account_disabled: None,
        account_exhausted: None,
        account_resets: None,
        resume_at: None,
        held: None,
        senders: None,
        always_allow: None,
        asks: None,
        ended: None,
        seen: None,
    })
}

/// Every chat in projects_dir, newest first. Unchanged files aren't read again.
pub fn list() -> Vec<Session> {
    static SEEN: Mutex<BTreeMap<PathBuf, (SystemTime, u64, Option<Session>)>> =
        Mutex::new(BTreeMap::new());
    let Some(root) = projects_dir() else {
        return Vec::new();
    };
    let mut seen = SEEN.lock().unwrap();
    let mut out = Vec::new();
    for folder in fs::read_dir(root).into_iter().flatten().flatten() {
        for file in fs::read_dir(folder.path()).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            let Ok(meta) = file.metadata() else { continue };
            let stamp = (
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                meta.len(),
            );
            let entry =
                seen.entry(path.clone())
                    .or_insert((SystemTime::UNIX_EPOCH, u64::MAX, None));
            if (entry.0, entry.1) != stamp {
                *entry = (stamp.0, stamp.1, scan(&path));
            }
            out.extend(entry.2.clone());
        }
    }
    out.sort_by(|a, b| crate::desktop::last_used(b).total_cmp(&crate::desktop::last_used(a)));
    out
}

/// A chat's transcript read whole from disk, for one the host process doesn't list.
pub fn transcript(path: &Path) -> Option<Transcript> {
    let bytes = fs::read(path).ok()?;
    let size = bytes.len() as u64;
    let mut transcript = Transcript::default();
    transcript.size = size;
    transcript.chunks.insert(
        0,
        TranscriptChunk {
            offset: 0,
            next: size,
            size,
            bytes: std::sync::Arc::from(bytes),
        },
    );
    Some(transcript)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transcript_is_listed_by_its_title_folder_and_last_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("aaaaaaaa-0000-4000-8000-000000000001.jsonl");
        fs::write(
            &path,
            [
                r#"{"type":"user","cwd":"/w/app","timestamp":"2026-12-06T10:00:00.000Z","message":{"role":"user","content":"list the **files**"}}"#,
                r#"{"type":"user","cwd":"/w/app","timestamp":"2026-12-06T10:01:00.000Z","message":{"role":"user","content":[{"type":"tool_result","content":"x"}]}}"#,
                r#"{"type":"user","cwd":"/w/app","timestamp":"2026-12-06T10:02:00.000Z","message":{"role":"user","content":"<system-reminder>x"}}"#,
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let chat = scan(&path).unwrap();
        assert_eq!(chat.title.flatten().as_deref(), Some("list the files"));
        assert_eq!(chat.cwd.flatten().as_deref(), Some("/w/app"));
        assert_eq!(chat.prompts, Some(1.into()));
        assert_eq!(
            chat.said.flatten().and_then(|n| n.as_f64()),
            epoch("2026-12-06T10:00:00Z")
        );
        fs::write(
            &path,
            r#"{"type":"custom-title","customTitle":"Named"}"#.to_owned() + "\n",
        )
        .unwrap();
        assert_eq!(
            scan(&path).unwrap().title.flatten().as_deref(),
            Some("Named")
        );
        fs::write(&path, "{}\n").unwrap();
        assert!(scan(&path).is_none());
    }
}
