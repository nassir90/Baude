//! search_chats (Python's ServerRunning.search_chats, with transcripts.search): the messages of this host's chats a
//! connection may read (Bots' only, if asked) that match a query, the newest first, read on a thread of its own.

use std::{fs, io::BufRead, path::PathBuf};

use serde_json::{Value, json};

use crate::{
    server::{Host, Server, error, reply},
    state::{text, truthy},
    wording::say,
};

const SNIPPET: usize = 160;

/// An ISO time as an epoch (transcripts.ref_epoch), None if it isn't one.
pub(crate) fn ref_epoch(iso: &Value) -> Option<f64> {
    let iso = iso.as_str().filter(|s| !s.is_empty())?;
    let at: jiff::Timestamp = iso.parse().ok()?;
    Some(at.as_microsecond() as f64 / 1e6)
}

/// What a transcript record says: (who, its text, its ISO time); None for one that isn't a message.
fn said(rec: &Value) -> Option<(String, String, Value)> {
    let who = rec["type"]
        .as_str()
        .filter(|t| matches!(*t, "user" | "assistant"))?;
    let content = &rec["message"]["content"];
    let text = match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str().filter(|t| !t.is_empty()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    Some((who.to_owned(), text, rec["timestamp"].clone()))
}

fn search(path: &PathBuf, pattern: &regex::Regex, limit: usize, since: Option<f64>) -> Vec<Value> {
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
                let Some((who, text, when)) = serde_json::from_slice::<Value>(&raw)
                    .ok()
                    .as_ref()
                    .and_then(said)
                else {
                    continue;
                };
                if str::trim(&text).is_empty() {
                    continue;
                }
                if since
                    .is_some_and(|since| since != 0.0 && ref_epoch(&when).unwrap_or(0.0) < since)
                {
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
                hits.push(json!({"offset": offset, "at": when, "who": who, "text": text}));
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

pub(crate) fn op(host: &Host, server: &Server, conn: u64, msg: &Value) -> Option<Value> {
    let query = text(&msg["query"]).unwrap_or_default().to_owned();
    let limit = msg["limit"]
        .as_i64()
        .filter(|n| *n != 0)
        .unwrap_or(20)
        .clamp(1, 200) as usize;
    let regex = truthy(&msg["regex"]);
    if regex
        && server
            .connections
            .get(&conn)
            .is_some_and(|c| c.origin.is_some())
    {
        return Some(error(msg, &say("host_errors.search_regex_here", &[])));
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
        Err(e) => return Some(error(msg, &format!("query: {e}"))),
    };
    let bots = truthy(&msg["bots"]);
    let found: Vec<_> = server
        .sessions
        .values()
        .filter(|s| {
            server.allowed(conn, "manage_read", Some(s)) && (s.meta.bot.is_some() || !bots)
        })
        .map(|s| {
            let bot = s.meta.bot_name().filter(|n| !n.is_empty())
                .filter(|b| !b.is_empty())
                .map(str::to_owned);
            (
                s.session_id().to_owned(),
                s.title(),
                bot,
                s.transcript_finder(&server.dir),
            )
        })
        .collect();
    let since = msg["since"].as_f64().filter(|s| *s != 0.0);
    let (host, msg) = (host.clone(), msg.clone());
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
        let mut hits = Vec::new();
        for (sid, title, bot, path, mtime) in &chats {
            if since.is_some_and(|since| (*mtime as f64) / 1e9 < since) {
                break;
            }
            for h in search(path, &pattern, limit, since) {
                let mut hit = json!({"session": sid, "title": title});
                if let Some(bot) = bot {
                    hit["bot"] = json!(bot);
                }
                for (k, v) in h.as_object().into_iter().flatten() {
                    hit[k] = v.clone();
                }
                hits.push(hit);
            }
        }
        hits.sort_by(|a, b| {
            ref_epoch(&b["at"])
                .unwrap_or(0.0)
                .total_cmp(&ref_epoch(&a["at"]).unwrap_or(0.0))
        });
        hits.truncate(limit);
        host.lock()
            .unwrap()
            .send(conn, reply(&msg, "search_chats", json!({"hits": hits})));
    });
    None
}
