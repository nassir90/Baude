//! ☰ → Copy Transcript for an Issue (windowproc.report, meta.transcript_report): the open chat as text for an issue
//! — a header (app, session, model, effort, mode, host, account, folder, Claude Code's version, context, tools, when
//! copied), then each message and tool call with its input and result (each cut at 4000 characters), compactions
//! as their own headings; as many of the last as fit. Send Feedback attaches the same when asked.

use serde_json::Value;

use crate::{copy::say, state::Transcript};

/// Characters of each tool call's input, and of its result.
pub const REPORT_ITEM: usize = 4000;
/// How long a copied conversation is at most: what an issue's body holds, with room for the note.
pub const REPORT_MOST: usize = crate::feedback::ISSUE_BODY_MOST - 5000;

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
fn compact_text(meta: &Value) -> String {
    let first = match meta["trigger"].as_str() {
        Some("auto") => say("compaction.compacted_auto", &[]),
        Some("manual") => say("compaction.compacted_manual", &[]),
        _ => say("compaction.compacted", &[]),
    };
    let pre = meta["pre_tokens"]
        .as_u64()
        .or(meta["preTokens"].as_u64())
        .unwrap_or(0);
    let post = meta["post_tokens"]
        .as_u64()
        .or(meta["postTokens"].as_u64())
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

fn when(e: &Value) -> String {
    e["timestamp"]
        .as_str()
        .unwrap_or_default()
        .replace('T', " ")
        .chars()
        .take(19)
        .collect()
}

/// A Claude Code transcript's entries (its JSONL lines) as report parts.
pub fn parts(entries: impl IntoIterator<Item = Value>, limit: usize) -> Vec<String> {
    let mut parts: Vec<String> = vec![];
    let mut calls: std::collections::HashMap<String, String> = Default::default();
    for e in entries {
        let sidechain = e["isSidechain"].as_bool() == Some(true);
        if e["type"] == "system" && e["subtype"] == "compact_boundary" && !sidechain {
            let at = when(&e);
            parts.push(format!(
                "## {}{}",
                compact_text(&e["compactMetadata"]),
                if at.is_empty() {
                    String::new()
                } else {
                    format!(" · {at}")
                }
            ));
            continue;
        }
        let kind = e["type"].as_str().unwrap_or_default();
        if !matches!(kind, "user" | "assistant") || sidechain || e["isMeta"].as_bool() == Some(true)
        {
            continue;
        }
        let msg = &e["message"];
        if e["isCompactSummary"].as_bool() == Some(true) {
            let text = match &msg["content"] {
                Value::String(s) => s.clone(),
                Value::Array(blocks) => blocks
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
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
        let content = &msg["content"];
        let blocks: Vec<Value> = match content {
            Value::String(s) => vec![serde_json::json!({"type": "text", "text": s})],
            Value::Array(a) => a.clone(),
            _ => vec![],
        };
        let mut out = vec![];
        for c in &blocks {
            match c["type"].as_str() {
                Some("text") if c["text"].as_str().is_some_and(|t| !t.trim().is_empty()) => {
                    out.push(c["text"].as_str().unwrap_or_default().trim().to_owned());
                }
                Some("tool_use") => {
                    let name = c["name"].as_str().unwrap_or_default().to_owned();
                    calls.insert(
                        c["id"].as_str().unwrap_or_default().to_owned(),
                        name.clone(),
                    );
                    let input = serde_json::to_string_pretty(&c["input"]).unwrap_or_default();
                    out.push(format!(
                        "{}\n{}",
                        say("report.tool_call", &[("name", name.into())]),
                        trimmed(&input, limit)
                    ));
                }
                Some("tool_result") => {
                    let res = match &c["content"] {
                        Value::String(s) => s.clone(),
                        Value::Array(a) => a
                            .iter()
                            .map(|b| {
                                b["text"].as_str().map(str::to_owned).unwrap_or_else(|| {
                                    format!("[{}]", b["type"].as_str().unwrap_or_default())
                                })
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                        _ => String::new(),
                    };
                    let name = calls
                        .get(c["tool_use_id"].as_str().unwrap_or_default())
                        .cloned()
                        .unwrap_or_else(|| say("report.unknown_tool", &[]));
                    let key = if c["is_error"].as_bool() == Some(true) {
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
        let results = kind == "user"
            && !content.is_string()
            && blocks.iter().all(|c| c["type"] == "tool_result");
        let who = if results {
            say("report.tool_results", &[])
        } else if kind == "user" {
            say("report.user", &[])
        } else {
            let model = msg["model"].as_str().filter(|m| *m != "<synthetic>");
            let mut who = match model {
                Some(m) => say("report.claude_model", &[("model", m.into())]),
                None => say("report.claude", &[]),
            };
            if e["isApiErrorMessage"].as_bool() == Some(true) {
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
pub fn entries(transcript: &Transcript) -> Vec<Value> {
    let mut out = vec![];
    for chunk in transcript.chunks.values() {
        for line in chunk.bytes.split(|b| *b == b'\n') {
            if let Ok(v) = serde_json::from_slice::<Value>(line) {
                out.push(v);
            }
        }
    }
    out
}

/// The report: head, then the transcript's parts; "(nothing said yet)" where it has none.
pub fn report(head: &[(String, String)], entries: Vec<Value>, most: usize) -> String {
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
    vec![
        (say("report.app", &[]), "Baude".into()),
        (say("report.session", &[]), session.unwrap_or("new").into()),
        (say("common.model", &[]), model.into()),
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
    use serde_json::json;

    #[test]
    fn reports_say_who_said_what() {
        let entries = vec![
            json!({"type": "user", "message": {"content": "hi"}, "timestamp": "2026-12-06T10:00:00Z"}),
            json!({"type": "assistant", "message": {"model": "opus", "content": [
                {"type": "text", "text": "hello"},
                {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}]}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "a"}]}}),
        ];
        let text = report(&[("App".into(), "Baude".into())], entries, 60000);
        assert!(text.contains("## User · 2026-12-06 10:00:00\nhi"), "{text}");
        assert!(text.contains("[tool Bash]"));
        assert!(text.contains("[Bash result]\na"));
    }
}
