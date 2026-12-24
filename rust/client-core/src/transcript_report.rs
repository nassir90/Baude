//! ☰ → Copy Transcript for an Issue (windowproc.report, meta.transcript_report): the open chat as text for an issue
//! — a header (app, session, model, effort, mode, host, account, folder, Claude Code's version, context, tools, when
//! copied), then each message and tool call with its input and result (each cut at 4000 characters), compactions
//! as their own headings; as many of the last as fit. Send Feedback attaches the same when asked.

use serde::Deserialize;
// Raw Claude stream-json `tool_use.input` objects have per-tool schemas.
use serde_json::Value;

use crate::{copy::say, state::{LiveKind, Transcript}};

/// Characters of each tool call's input, and of its result.
pub const REPORT_ITEM: usize = 4000;
/// How long a copied conversation is at most: what an issue's body holds, with room for the note.
pub const REPORT_MOST: usize = crate::feedback::ISSUE_BODY_MOST - 5000;

/// One decoded Claude Code transcript JSONL entry for issue reports.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ReportEntry {
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub subtype: Option<String>,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default, rename = "isSidechain")]
    pub is_sidechain: Option<bool>,
    #[serde(default, rename = "isMeta")]
    pub is_meta: Option<bool>,
    /// Claude Code's own row beside a turn (an image's scaling note), not always marked isMeta.
    #[serde(default, rename = "turnCompanion")]
    pub turn_companion: Option<bool>,
    #[serde(default, rename = "isCompactSummary")]
    pub is_compact_summary: Option<bool>,
    #[serde(default, rename = "isApiErrorMessage")]
    pub is_api_error_message: Option<bool>,
    #[serde(default, rename = "compactMetadata")]
    pub compact_metadata: Option<CompactMetadata>,
    #[serde(default)]
    pub message: Option<ReportMessage>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CompactMetadata {
    #[serde(default)]
    pub trigger: Option<String>,
    #[serde(default)]
    pub pre_tokens: Option<u64>,
    #[serde(default, rename = "preTokens")]
    pub pre_tokens_camel: Option<u64>,
    #[serde(default)]
    pub post_tokens: Option<u64>,
    #[serde(default, rename = "postTokens")]
    pub post_tokens_camel: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ReportMessage {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub content: Option<ReportContent>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum ReportContent {
    Text(String),
    Blocks(Vec<ReportBlock>),
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ReportBlock {
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Arbitrary JSON tool input per tool schema.
    #[serde(default)]
    pub input: Value,
    #[serde(default)]
    pub tool_use_id: Option<String>,
    #[serde(default)]
    pub content: Option<ToolOutput>,
    #[serde(default)]
    pub is_error: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum ToolOutput {
    Text(String),
    Parts(Vec<ToolOutputPart>),
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ToolOutputPart {
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub text: Option<String>,
}

/// text, or its start as far as limit and what's left said.
pub fn trimmed(text: &str, limit: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return text.to_owned();
    }
    let more = chars.len() - limit;
    chars[..limit]
        .iter()
        .collect::<String>()
        .trim_end()
        .to_owned()
        + "\n"
        + &say("report.more_characters", &[("n", more.into())])
}

/// head as lines, the values in a column (those with none left out).
pub fn head_text(head: &[(String, String)]) -> String {
    let head: Vec<_> = head.iter().filter(|(_, v)| !v.is_empty()).collect();
    let width = head
        .iter()
        .map(|(k, _)| k.chars().count())
        .max()
        .unwrap_or(0);
    head.iter()
        .map(|(k, v)| format!("{:<w$} {v}", format!("{k}:"), w = width + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// head's lines, then as many of the last parts as fit in most, how many were left out said.
pub fn capped(head: &[(String, String)], parts: &[String], most: usize) -> String {
    let top = head_text(head);
    let mut kept: Vec<String> = vec![];
    let mut size = top.len();
    for part in parts.iter().rev() {
        if size + part.len() + 2 > most.saturating_sub(200) {
            if kept.is_empty() {
                let room = most.saturating_sub(200 + size);
                let start = part.len().saturating_sub(room);
                let start = (start..part.len())
                    .find(|i| part.is_char_boundary(*i))
                    .unwrap_or(part.len());
                kept.push(format!("[…]{}", &part[start..]));
            }
            break;
        }
        kept.push(part.clone());
        size += part.len() + 2;
    }
    let cut = parts.len() - kept.len();
    let mut out = vec![top];
    if cut > 0 {
        out.push(say("report.left_out", &[("n", cut.into())]));
    }
    out.extend(kept.into_iter().rev());
    out.join("\n\n").trim().to_owned() + "\n"
}

/// A compaction as its marker says it.
fn compact_text(meta: Option<&CompactMetadata>) -> String {
    let first = match meta.and_then(|m| m.trigger.as_deref()) {
        Some("auto") => say("compaction.compacted_auto", &[]),
        Some("manual") => say("compaction.compacted_manual", &[]),
        _ => say("compaction.compacted", &[]),
    };
    let pre = meta
        .and_then(|m| m.pre_tokens.or(m.pre_tokens_camel))
        .unwrap_or(0);
    let post = meta
        .and_then(|m| m.post_tokens.or(m.post_tokens_camel))
        .unwrap_or(0);
    let mut parts = vec![first];
    if pre > 0 {
        parts.push(if post > 0 {
            say(
                "compaction.tokens_before_after",
                &[
                    ("pre", crate::chat::fmt_tokens(pre).into()),
                    ("post", crate::chat::fmt_tokens(post).into()),
                ],
            )
        } else {
            crate::chat::fmt_tokens(pre)
        });
    }
    parts.join(" · ")
}

fn when(e: &ReportEntry) -> String {
    e.timestamp
        .as_deref()
        .unwrap_or_default()
        .replace('T', " ")
        .chars()
        .take(19)
        .collect()
}

/// A Claude Code transcript's entries (its JSONL lines) as report parts.
pub fn parts(entries: impl IntoIterator<Item = ReportEntry>, limit: usize) -> Vec<String> {
    let mut parts: Vec<String> = vec![];
    let mut calls: std::collections::HashMap<String, String> = Default::default();
    for e in entries {
        let sidechain = e.is_sidechain == Some(true);
        if e.kind == "system" && e.subtype.as_deref() == Some("compact_boundary") && !sidechain {
            let at = when(&e);
            parts.push(format!(
                "## {}{}",
                compact_text(e.compact_metadata.as_ref()),
                if at.is_empty() {
                    String::new()
                } else {
                    format!(" · {at}")
                }
            ));
            continue;
        }
        let kind = e.kind.as_str();
        if !matches!(kind, "user" | "assistant") || sidechain || e.is_meta == Some(true) || e.turn_companion == Some(true) {
            continue;
        }
        let msg = e.message.as_ref();
        if e.is_compact_summary == Some(true) {
            let text = match msg.and_then(|m| m.content.as_ref()) {
                Some(ReportContent::Text(s)) => s.clone(),
                Some(ReportContent::Blocks(blocks)) => blocks
                    .iter()
                    .filter(|b| b.kind == "text")
                    .filter_map(|b| b.text.as_deref())
                    .collect::<Vec<_>>()
                    .join("\n"),
                None => String::new(),
            };
            let said = format!(
                "{}\n{}",
                say("report.summary", &[]),
                trimmed(text.trim(), limit)
            );
            match parts.last_mut() {
                Some(last)
                    if last.starts_with("## Conversation compacted") && !last.contains('\n') =>
                {
                    last.push('\n');
                    last.push_str(&said);
                }
                _ => parts.push(format!("## {said}")),
            }
            continue;
        }
        let content = msg.and_then(|m| m.content.as_ref());
        let is_string_content = matches!(content, Some(ReportContent::Text(_)));
        let blocks: Vec<ReportBlock> = match content {
            Some(ReportContent::Text(s)) => vec![ReportBlock {
                kind: "text".into(),
                text: Some(s.clone()),
                ..ReportBlock::default()
            }],
            Some(ReportContent::Blocks(a)) => a.clone(),
            None => vec![],
        };
        let mut out = vec![];
        for c in &blocks {
            match c.kind.as_str() {
                "text" if c.text.as_deref().is_some_and(|t| !t.trim().is_empty() && !(kind == "user" && baude_wire::is_image_scale_note(t))) => {
                    out.push(c.text.as_deref().unwrap_or_default().trim().to_owned());
                }
                "tool_use" => {
                    let name = c.name.clone().unwrap_or_default();
                    calls.insert(c.id.clone().unwrap_or_default(), name.clone());
                    let input = serde_json::to_string_pretty(&c.input).unwrap_or_default();
                    out.push(format!(
                        "{}\n{}",
                        say("report.tool_call", &[("name", name.into())]),
                        trimmed(&input, limit)
                    ));
                }
                "tool_result" => {
                    let res = match c.content.as_ref() {
                        Some(ToolOutput::Text(s)) => s.clone(),
                        Some(ToolOutput::Parts(a)) => a
                            .iter()
                            .map(|b| {
                                b.text
                                    .clone()
                                    .unwrap_or_else(|| format!("[{}]", b.kind))
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                        None => String::new(),
                    };
                    let name = calls
                        .get(c.tool_use_id.as_deref().unwrap_or_default())
                        .cloned()
                        .unwrap_or_else(|| say("report.unknown_tool", &[]));
                    let key = if c.is_error == Some(true) {
                        "report.tool_error"
                    } else {
                        "report.tool_result"
                    };
                    out.push(format!(
                        "{}\n{}",
                        say(key, &[("name", name.into())]),
                        trimmed(&res, limit)
                    ));
                }
                _ => {}
            }
        }
        if out.is_empty() {
            continue;
        }
        let results =
            kind == "user" && !is_string_content && blocks.iter().all(|c| c.kind == "tool_result");
        let who = if results {
            say("report.tool_results", &[])
        } else if kind == "user" {
            say("report.user", &[])
        } else {
            let model = msg
                .and_then(|m| m.model.as_deref())
                .filter(|m| *m != "<synthetic>");
            let mut who = match model {
                Some(m) => say("report.claude_model", &[("model", m.into())]),
                None => say("report.claude", &[]),
            };
            if e.is_api_error_message == Some(true) {
                who.push(' ');
                who.push_str(&say("report.api_error", &[]));
            }
            who
        };
        let at = when(&e);
        parts.push(format!(
            "## {who}{}\n{}",
            if at.is_empty() {
                String::new()
            } else {
                format!(" · {at}")
            },
            out.join("\n")
        ));
    }
    parts
}

/// The entries a mirrored transcript holds (its JSONL lines, in order).
pub fn entries(transcript: &Transcript) -> Vec<ReportEntry> {
    read(transcript).0
}

/// A reattached chat may only have its initialization in persisted history.
pub fn read(transcript: &Transcript) -> (Vec<ReportEntry>, Init) {
    let mut saved = None;
    let mut out = vec![];
    for chunk in transcript.chunks.values() {
        for line in chunk.bytes.split(|b| *b == b'\n') {
            if let Ok(v) = serde_json::from_slice::<ReportEntry>(line) {
                if v.kind == "system" && v.subtype.as_deref() == Some("init")
                    && v.is_sidechain != Some(true)
                    && let Ok(init) = serde_json::from_slice::<Init>(line)
                {
                    saved = Some(init);
                }
                out.push(v);
            }
        }
    }
    (out, initialization(transcript).or(saved).unwrap_or_default())
}

/// Runtime details from the chat's own initialization, never another
/// session's cached host capabilities.
#[derive(Default, Deserialize)]
pub struct Init {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub claude_code_version: Option<String>,
    #[serde(default)]
    pub tools: Vec<String>,
}

fn initialization(transcript: &Transcript) -> Option<Init> {
    #[derive(Deserialize)]
    struct Which {
        subtype: Option<String>,
        #[serde(rename = "isSidechain")]
        sidechain: Option<bool>,
    }
    let init = |which: Which| which.subtype.as_deref() == Some("init") && which.sidechain != Some(true);
    transcript
        .live
        .iter()
        .rev()
        .filter(|message| message.kind == LiveKind::System && message.read().is_some_and(init))
        .find_map(|message| message.read())
}

/// The report: head, then the transcript's parts; "(nothing said yet)" where it has none.
pub fn report(head: &[(String, String)], entries: Vec<ReportEntry>, most: usize) -> String {
    let mut p = parts(entries, REPORT_ITEM);
    if p.is_empty() {
        p.push(say("report.nothing_said", &[]));
    }
    capped(head, &p, most)
}

/// The header's lines (windowproc.report).
#[allow(clippy::too_many_arguments)]
pub fn head(
    session: Option<&str>,
    model: &str,
    picked: Option<&str>,
    effort: Option<&str>,
    mode: &str,
    host: &str,
    account: Option<&str>,
    folder: &str,
    claude_code: &str,
    context: Option<&str>,
    tools: &[String],
) -> Vec<(String, String)> {
    let selected = picked.unwrap_or(model);
    let runner = match selected {
        "apple" => "programs.apple",
        s if s.starts_with("agent/") && s.ends_with("/apple") => "programs.apple",
        s if ["agent/", "ollama/", "openai/", "mlx-"].iter().any(|prefix| s.starts_with(prefix)) => "programs.pi",
        s if s.starts_with("codex/") => "programs.codex",
        s if s.starts_with("antigravity/") => "programs.antigravity",
        _ => "report.claude_code",
    };
    vec![
        (say("report.app", &[]), "Baude".into()),
        (say("report.session", &[]), session.unwrap_or("new").into()),
        (say("common.model", &[]), model.into()),
        (say("report.runner", &[]), say(runner, &[])),
        (
            say("report.picked", &[]),
            picked.filter(|p| *p != model).unwrap_or_default().into(),
        ),
        (
            say("meta_settings.effort", &[]),
            effort.unwrap_or("default").into(),
        ),
        (say("report.mode", &[]), mode.into()),
        (say("new_session.host", &[]), host.into()),
        (
            say("subscriptions.account", &[]),
            account.map_or_else(|| say("subscriptions.cli_default", &[]), str::to_owned),
        ),
        (say("common.folder", &[]), folder.into()),
        (say("report.claude_code", &[]), claude_code.into()),
        (
            say("report.context", &[]),
            context.map_or_else(|| say("report.not_said_yet", &[]), str::to_owned),
        ),
        (say("lookup.tools", &[]), tools.join(", ")),
        (
            say("report.copied", &[]),
            jiff::Zoned::now()
                .strftime("%Y-%m-%d %H:%M:%S %z")
                .to_string(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reattached_report_uses_the_last_persisted_main_initialization() {
        let bytes = br#"{"type":"system","subtype":"init","model":"old"}
{"type":"system","subtype":"init","model":"current","tools":["Read"]}
{"type":"system","subtype":"init","model":"child","isSidechain":true}
"#;
        let mut transcript = Transcript::default();
        let size = bytes.len() as u64;
        transcript.chunks.insert(0, crate::state::TranscriptChunk {
            offset: 0, next: size, size, bytes: bytes.as_slice().into(),
        });
        let (entries, init) = read(&transcript);
        assert_eq!(entries.len(), 3);
        assert_eq!(init.model.as_deref(), Some("current"));
        assert_eq!(init.tools, ["Read"]);
        transcript.push_live(serde_json::json!({"type":"system","subtype":"init","model":"live"}));
        assert_eq!(read(&transcript).1.model.as_deref(), Some("live"));
    }

    #[test]
    fn report_uses_the_captured_chats_latest_initialization() {
        let mut transcript = Transcript::default();
        for model in ["first", "latest"] {
            transcript.push_live(serde_json::json!({
                "type":"system", "subtype":"init", "model":model,
                "claude_code_version":"1.2.3", "tools":["Read", "Write"]
            }));
        }
        let snapshot = transcript.clone();
        transcript.push_live(serde_json::json!({"type":"system","subtype":"init","model":"later"}));
        let (_, init) = read(&snapshot);
        let header = head_text(&head(
            Some("chat"), init.model.as_deref().unwrap(), Some("picked-model"), Some("high"),
            "manual", "local", None, "/tmp", init.claude_code_version.as_deref().unwrap(),
            Some("12k of 100k"), &init.tools,
        ));
        for part in ["latest", "picked-model", "1.2.3", "12k of 100k", "Read, Write"] {
            assert!(header.contains(part), "{header}");
        }
        assert!(!header.contains("later"));
        let long = "é".repeat(REPORT_ITEM + 1);
        assert_eq!(trimmed(&long, REPORT_ITEM).lines().next().unwrap().chars().count(), 4000);
    }

    #[test]
    fn reports_say_who_said_what() {
        let entries: Vec<ReportEntry> = [
            r#"{"type":"user","message":{"content":"hi"},"timestamp":"2026-12-06T10:00:00Z"}"#,
            r#"{"type":"assistant","message":{"model":"opus","content":[{"type":"text","text":"hello"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"a"}]}}"#,
        ]
        .into_iter()
        .map(|raw| serde_json::from_str(raw).unwrap())
        .collect();
        let text = report(&[("App".into(), "Baude".into())], entries, 60000);
        assert!(text.contains("## User · 2026-12-06 10:00:00\nhi"), "{text}");
        assert!(text.contains("[tool Bash]"));
        assert!(text.contains("[Bash result]\na"));
    }
}
