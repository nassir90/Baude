//! search_chats (Python's ServerRunning.search_chats, with transcripts.search): the messages of this host's chats a
//! connection may read (Bots' only, if asked) that match a query, the newest first, read on a thread of its own.

use std::{fs, io::BufRead, path::PathBuf};

use baude_wire::types as wire;
use serde_json::Value;

use crate::{
    server::{Host, Server},
    wording::say,
};

const SNIPPET: usize = 160;

/// An ISO time as an epoch (transcripts.ref_epoch), None if it isn't one.
pub(crate) fn ref_epoch_str(iso: Option<&str>) -> Option<f64> {
    let iso = iso.filter(|s| !s.is_empty())?;
    let at: jiff::Timestamp = iso.parse().ok()?;
    Some(at.as_microsecond() as f64 / 1e6)
}

/// A record of a chat's transcript (its agent's), as far as search reads it: its kind, its message's text, its time.
#[derive(serde::Deserialize)]
struct Rec {
    #[serde(rename = "type", default, deserialize_with = "crate::given::string")]
    kind: Option<String>,
    #[serde(default, deserialize_with = "crate::given::lenient")]
    message: RecMessage,
    #[serde(default, deserialize_with = "crate::given::string")]
    timestamp: Option<String>,
}

#[derive(Default, serde::Deserialize)]
struct RecMessage {
    #[serde(default, deserialize_with = "text_of")]
    content: String,
}

/// A message's text: its content if that's a string, else its text blocks' texts, a line each.
fn text_of<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    use serde::Deserialize;
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str().filter(|t| !t.is_empty()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    })
}

/// What a transcript record says: (who, its text, its ISO time); None for one that isn't a message.
fn said(rec: Rec) -> Option<(wire::SearchChatsReplyHitsItemWho, String, Option<String>)> {
    let who = match rec.kind.as_deref()? {
        "user" => wire::SearchChatsReplyHitsItemWho::User,
        "assistant" => wire::SearchChatsReplyHitsItemWho::Assistant,
        _ => return None,
    };
    Some((who, rec.message.content, rec.timestamp))
}

struct Hit {
    offset: usize,
    at: Option<String>,
    who: wire::SearchChatsReplyHitsItemWho,
    text: String,
}

fn search(path: &PathBuf, pattern: &regex::Regex, limit: usize, since: Option<f64>) -> Vec<Hit> {
    let mut hits = Vec::new();
    let Ok(file) = fs::File::open(path) else {
        return hits;
    };
    let mut reader = std::io::BufReader::new(file);
    let (mut at, mut raw) = (0usize, Vec::new());
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let offset = at;
                at += n;
                let has = |needle: &[u8]| raw.windows(needle.len()).any(|w| w == needle);
                if !has(b"\"user\"") && !has(b"\"assistant\"") {
                    continue;
                }
                let Some((who, text, when)) = crate::given::parse::<Rec>(&raw).and_then(said) else {
                    continue;
                };
                if str::trim(&text).is_empty() {
                    continue;
                }
                if since.is_some_and(|since| {
                    since != 0.0 && ref_epoch_str(when.as_deref()).unwrap_or(0.0) < since
                }) {
                    continue;
                }
                let Some(m) = pattern.find(&text) else {
                    continue;
                };
                // (in characters, as Python counts them)
                let chars: Vec<char> = text.chars().collect();
                let (m0, m1) = (
                    text[..m.start()].chars().count(),
                    text[..m.end()].chars().count(),
                );
                let (start, end) = (m0.saturating_sub(SNIPPET), (m1 + SNIPPET).min(chars.len()));
                let snippet: String = chars[start..end].iter().collect();
                let text = format!(
                    "{}{snippet}{}",
                    if start > 0 { "…" } else { "" },
                    if end < chars.len() { "…" } else { "" }
                );
                hits.push(Hit {
                    offset,
                    at: when,
                    who,
                    text,
                });
            }
        }
    }
    hits.reverse();
    hits.truncate(limit);
    hits
}

fn mtime_ns(path: &PathBuf) -> Option<u128> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos())
}

pub(crate) fn op(host: &Host, server: &Server, conn: u64, asked: &wire::SearchChats) -> Option<baude_wire::Outgoing> {
    let req = asked.req.clone();
    let fail = |e: String| -> baude_wire::Outgoing { crate::server::failed(req.clone(), e).into() };
    let query = asked.query.clone();
    let limit = asked
        .limit
        .as_ref()
        .and_then(|n| n.as_i64())
        .filter(|n| *n != 0)
        .unwrap_or(20)
        .clamp(1, 200) as usize;
    let regex = asked.regex == Some(true);
    if regex
        && server
            .connections
            .get(&conn)
            .is_some_and(|c| c.origin.is_some())
    {
        return Some(fail(say("host_errors.search_regex_here", &[])));
    }
    let source = if regex {
        query.clone()
    } else {
        regex::escape(&query)
    };
    let pattern = match regex::RegexBuilder::new(&source)
        .case_insensitive(true)
        .build()
    {
        Ok(pattern) => pattern,
        Err(e) => return Some(fail(format!("query: {e}"))),
    };
    let bots = asked.bots == Some(true);
    let found: Vec<_> = server
        .sessions
        .values()
        .filter(|s| {
            server.allowed(conn, "manage_read", Some(s)) && (s.meta.bot.is_some() || !bots)
        })
        .map(|s| {
            let bot = s
                .meta
                .bot_name()
                .filter(|n| !n.is_empty())
                .map(str::to_owned);
            (
                s.session_id().to_owned(),
                s.title(),
                bot,
                s.transcript_finder(&server.dir),
            )
        })
        .collect();
    let since = asked
        .since
        .as_ref()
        .and_then(|n| n.as_f64())
        .filter(|s| *s != 0.0);
    let host = host.clone();
    tokio::task::spawn_blocking(move || {
        let mut chats: Vec<(String, Option<String>, Option<String>, PathBuf, u128)> = found
            .into_iter()
            .filter_map(|(sid, title, bot, finder)| {
                let path = finder.find()?;
                let mtime = mtime_ns(&path).unwrap_or(0);
                Some((sid, title, bot, path, mtime))
            })
            .collect();
        chats.sort_by(|a, b| b.4.cmp(&a.4));
        let mut hits: Vec<wire::SearchChatsReplyHitsItem> = Vec::new();
        for (sid, title, bot, path, mtime) in &chats {
            if since.is_some_and(|since| (*mtime as f64) / 1e9 < since) {
                break;
            }
            for h in search(path, &pattern, limit, since) {
                hits.push(wire::SearchChatsReplyHitsItem {
                    session: sid.clone(),
                    title: Some(title.clone()),
                    bot: bot.clone(),
                    offset: (h.offset as i64).into(),
                    at: Some(h.at),
                    who: h.who,
                    text: h.text,
                });
            }
        }
        hits.sort_by(|a, b| {
            let ea = ref_epoch_str(a.at.as_ref().and_then(|o| o.as_deref())).unwrap_or(0.0);
            let eb = ref_epoch_str(b.at.as_ref().and_then(|o| o.as_deref())).unwrap_or(0.0);
            eb.total_cmp(&ea)
        });
        hits.truncate(limit);
        host.lock().unwrap().send_out(conn, wire::SearchChatsReply { req, hits, ..Default::default() });
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transcripts_messages_are_read_for_their_text() {
        let read = |line: &str| crate::given::parse::<Rec>(line.as_bytes()).and_then(said);
        let (who, text, at) = read(
            r#"{"type":"assistant","timestamp":"2026-01-02T03:04:05Z","message":{"content":[{"type":"text","text":"one"},{"type":"tool_use","name":"x"},{"type":"text","text":""},{"type":"text","text":"two"}]}}"#,
        )
        .unwrap();
        assert_eq!((who, text.as_str(), at.as_deref()), (wire::SearchChatsReplyHitsItemWho::Assistant, "one\ntwo", Some("2026-01-02T03:04:05Z")));
        let (who, text, at) = read(r#"{"type":"user","message":{"content":"hi there"}}"#).unwrap();
        assert_eq!((who, text.as_str(), at), (wire::SearchChatsReplyHitsItemWho::User, "hi there", None));
        assert!(read(r#"{"type":"system","message":{"content":"x"}}"#).is_none());
        assert_eq!(read(r#"{"type":"user","message":5}"#).map(|s| s.1), Some(String::new()));
    }
}
