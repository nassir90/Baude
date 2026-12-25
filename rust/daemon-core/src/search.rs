//! search_chats: the messages of this host's chats a
//! connection may read (Bots' only, if asked) that match a query, the newest first, read on a thread of its own.

use std::{fs, path::PathBuf};

use baude_wire::types as wire;
use serde_json::Value;

use crate::access::Level;
use crate::filelines::FileLines;
use crate::{
    server::Server,
    wording::say,
};

const SNIPPET: usize = 160;

/// An ISO time as an epoch, None if it isn't one.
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
    /// Claude Code's own rows (a caveat, a reminder, the summary of a compaction; an image's scaling note beside a turn): nobody said them.
    #[serde(default, rename = "isMeta", deserialize_with = "crate::given::truthy")]
    is_meta: bool,
    #[serde(default, rename = "turnCompanion", deserialize_with = "crate::given::truthy")]
    turn_companion: bool,
    #[serde(default, rename = "isCompactSummary", deserialize_with = "crate::given::truthy")]
    is_compact_summary: bool,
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
        Value::String(s) if baude_wire::is_image_scale_note(&s) => String::new(),
        Value::String(s) => s,
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str().filter(|t| !t.is_empty() && !baude_wire::is_image_scale_note(t)))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    })
}

/// What a transcript record says: (who, its text, its ISO time); None for one that isn't a message.
fn said(rec: Rec) -> Option<(wire::SearchChatsReplyHitsItemWho, String, Option<String>)> {
    if rec.is_meta || rec.turn_companion || rec.is_compact_summary {
        return None;
    }
    let who = match rec.kind.as_deref()? {
        "user" => wire::SearchChatsReplyHitsItemWho::User,
        "assistant" => wire::SearchChatsReplyHitsItemWho::Assistant,
        _ => return None,
    };
    Some((who, rec.message.content, rec.timestamp))
}

/// A message of a transcript, as the index keeps it: where its line starts, when, who, its text.
struct Msg {
    offset: u64,
    at: Option<String>,
    epoch: f64,
    who: wire::SearchChatsReplyHitsItemWho,
    text: String,
}

/// A transcript's messages, read as far as len (only what's been written since is read the next time).
#[derive(Default)]
struct Indexed {
    len: u64,
    msgs: Vec<Msg>,
    /// Its first bytes as they were read: different now, the file's been rewritten (read again whole).
    head: Vec<u8>,
    /// Its last record, if it isn't ended with a line break yet: searched, read again the next time.
    tail: Option<Msg>,
}

impl Indexed {
    fn all(&self) -> impl DoubleEndedIterator<Item = &Msg> {
        self.msgs.iter().chain(self.tail.iter())
    }
}

/// A transcript line as a message, if it's one.
fn msg_of(raw: &[u8], offset: u64) -> Option<Msg> {
    let has = |needle: &[u8]| raw.windows(needle.len()).any(|w| w == needle);
    if !has(b"\"user\"") && !has(b"\"assistant\"") {
        return None;
    }
    let (who, text, when) = crate::given::parse::<Rec>(raw).and_then(said)?;
    if text.trim().is_empty() {
        return None;
    }
    let epoch = ref_epoch_str(when.as_deref()).unwrap_or(0.0);
    Some(Msg { offset, at: when, epoch, who, text })
}

/// A file's first 256 bytes.
fn head_of(path: &PathBuf) -> Vec<u8> {
    use std::io::Read;
    let mut head = vec![0; 256];
    let n = fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    head.truncate(n);
    head
}

/// Every transcript searched, by its path: read once, then only what's been added to it (a search across all of
/// them is the index's, not a read of every file again: owner, 2026-12-14, "super performant").
static INDEX: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, std::sync::Arc<std::sync::Mutex<Indexed>>>>> =
    std::sync::LazyLock::new(Default::default);

/// How long the index is kept with nothing searched: every message's text is tens of MB, and it's read again when
/// it's searched next.
const KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(20 * 60);

/// The searches made: the index is let go of if it's the same KEPT_FOR on.
static SEARCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Lets go of the index unless it's searched again within a time.
fn let_go_after(time: std::time::Duration) {
    use std::sync::atomic::Ordering::Relaxed;
    let this = SEARCHES.fetch_add(1, Relaxed) + 1;
    tokio::spawn(async move {
        tokio::time::sleep(time).await;
        if SEARCHES.load(Relaxed) == this {
            INDEX.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    });
}

/// path's index, brought up to its end (read again whole if it's shorter than it was: rewritten).
fn indexed(path: &PathBuf) -> std::sync::Arc<std::sync::Mutex<Indexed>> {
    let entry = std::sync::Arc::clone(INDEX.lock().unwrap_or_else(|e| e.into_inner()).entry(path.clone()).or_default());
    {
        let mut index = entry.lock().unwrap_or_else(|e| e.into_inner());
        let len = fs::metadata(path).map_or(0, |m| m.len());
        // (shorter than it was, or its start not what it was: rewritten, read again whole)
        if len < index.len || (index.len > 0 && !head_of(path).starts_with(&index.head[..index.head.len().min(len as usize)])) {
            *index = Indexed::default();
        }
        if len > index.len
            && let Ok(mut lines) = FileLines::open(path, index.len)
        {
            let (mut read, mut tail) = (Vec::new(), None);
            let mut at = index.len;
            while let Some(raw) = lines.next() {
                let msg = msg_of(raw, at);
                // (a record not ended with a line break yet: searched as it is, read again the next time)
                if raw.ends_with(b"\n") {
                    read.extend(msg);
                } else {
                    tail = msg;
                }
                at = lines.done;
            }
            // (what was read put in whole, with where it's read to: never half of it)
            index.msgs.extend(read);
            index.len = at;
            index.tail = tail;
            if index.head.is_empty() {
                index.head = head_of(path);
            }
        }
    }
    entry
}

/// A message found: its chat (an index into the chats searched), how well it matched, and the matched characters.
struct Hit {
    chat: usize,
    offset: u64,
    at: Option<String>,
    epoch: f64,
    who: wire::SearchChatsReplyHitsItemWho,
    score: u32,
    /// The text around the match, and its marks in it: [start, end) in characters.
    text: String,
    marks: Vec<(usize, usize)>,
}

/// text cut to about 2 SNIPPETs round its first matched character (matched: sorted, in characters), … where it's cut;
/// the marks in what's returned as runs (those past it left out).
fn snippet(text: &str, matched: &[usize]) -> (String, Vec<(usize, usize)>) {
    let chars: Vec<char> = text.chars().collect();
    let first = matched.first().copied().unwrap_or(0);
    let start = first.saturating_sub(SNIPPET / 2);
    let end = (start + SNIPPET * 2).min(chars.len());
    let lead = usize::from(start > 0);
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(&chars[start..end]);
    if end < chars.len() {
        out.push('…');
    }
    let mut marks: Vec<(usize, usize)> = Vec::new();
    for &i in matched.iter().filter(|i| **i >= start && **i < end) {
        let at = i - start + lead;
        match marks.last_mut() {
            Some(run) if run.1 == at => run.1 += 1,
            _ => marks.push((at, at + 1)),
        }
    }
    (out, marks)
}

/// How a query's matched: fuzzily (nucleo, fzf's scoring: word starts and runs of letters count most), or as a
/// pattern (the text as typed, or a regex).
enum Matching {
    /// Its words (each matched on its own), and the whole query in lower case (found as it is: ranked first).
    Fuzzy(nucleo_matcher::pattern::Pattern, String),
    Pattern(regex::Regex),
}

/// How far apart a word's letters may be in a match: its length again and a little (typed letters, not letters strewn
/// across a long message).
fn compact(len: usize, matched: &[u32]) -> bool {
    match (matched.iter().min(), matched.iter().max()) {
        (Some(a), Some(b)) => ((b - a) as usize) < len * 2 + 2,
        _ => false,
    }
}

/// The messages of one chat's index that match, the best (fuzzy) or the newest first, at most limit.
fn search(chat: usize, index: &Indexed, matching: &Matching, limit: usize, since: Option<f64>) -> Vec<Hit> {
    let mut hits = Vec::new();
    let fresh = |m: &Msg| since.is_none_or(|since| m.epoch >= since);
    match matching {
        Matching::Fuzzy(pattern, whole) => {
            let mut matcher = nucleo_matcher::Matcher::new(nucleo_matcher::Config::DEFAULT);
            let (mut buf, mut indices, mut word) = (Vec::new(), Vec::new(), Vec::new());
            // (scored first, the text round each cut only for those kept)
            let mut scored: Vec<(u32, &Msg, Vec<usize>)> = Vec::new();
            'messages: for m in index.all().filter(|m| fresh(m)) {
                indices.clear();
                let mut score = 0u32;
                // (every word found, each in a compact run of its letters)
                for atom in &pattern.atoms {
                    word.clear();
                    let hay = nucleo_matcher::Utf32Str::new(&m.text, &mut buf);
                    let Some(s) = atom.indices(hay, &mut matcher, &mut word) else { continue 'messages };
                    // (a word left out (!word) has no letters to place)
                    if !atom.negative && !compact(atom.needle_text().len(), &word) {
                        continue 'messages;
                    }
                    score += u32::from(s);
                    indices.extend_from_slice(&word);
                }
                if pattern.atoms.is_empty() {
                    continue;
                }
                // (the query as typed, found as it is: before every scattered match)
                if !whole.is_empty() && m.text.to_lowercase().contains(whole.as_str()) {
                    score += 1000;
                }
                let mut matched: Vec<usize> = indices.iter().map(|i| *i as usize).collect();
                matched.sort_unstable();
                matched.dedup();
                scored.push((score, m, matched));
            }
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.epoch.total_cmp(&a.1.epoch)));
            scored.truncate(limit);
            for (score, m, matched) in scored {
                let (text, marks) = snippet(&m.text, &matched);
                hits.push(Hit { chat, offset: m.offset, at: m.at.clone(), epoch: m.epoch, who: m.who, score, text, marks });
            }
        }
        Matching::Pattern(pattern) => {
            for m in index.all().rev().filter(|m| fresh(m)) {
                let Some(found) = pattern.find(&m.text) else { continue };
                let (from, to) = (m.text[..found.start()].chars().count(), m.text[..found.end()].chars().count());
                let matched: Vec<usize> = (from..to.max(from + 1)).collect();
                let (text, marks) = snippet(&m.text, &matched);
                hits.push(Hit { chat, offset: m.offset, at: m.at.clone(), epoch: m.epoch, who: m.who, score: 0, text, marks });
                if hits.len() >= limit {
                    break;
                }
            }
        }
    }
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

pub(crate) fn op(server: &Server, conn: u64, asked: &wire::SearchChats) -> Option<baude_wire::Outgoing> {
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
    let fuzzy = asked.fuzzy.flatten() == Some(true) && !regex;
    let matching = if fuzzy {
        use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
        let pattern = Pattern::parse(&query, CaseMatching::Ignore, Normalization::Smart);
        Matching::Fuzzy(pattern, query.trim().to_lowercase())
    } else {
        let source = if regex { query.clone() } else { regex::escape(&query) };
        match regex::RegexBuilder::new(&source).case_insensitive(true).build() {
            Ok(pattern) => Matching::Pattern(pattern),
            Err(e) => return Some(fail(format!("query: {e}"))),
        }
    };
    let bots = asked.bots == Some(true);
    let found: Vec<_> = server
        .sessions
        .values()
        .filter(|s| {
            server.allowed(conn, Level::BaudeRead, Some(s)) && (s.meta.bot.is_some() || !bots)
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
    // (and the chats this machine's Claude Code has that the host hasn't taken up (a terminal's, Claude Desktop's): every
    // chat searched, not only those taken up; not for Bots only)
    let plain: Vec<(String, Option<String>, Option<String>, PathBuf)> = if bots || !server.allowed(conn, Level::HostRead, None) {
        Vec::new()
    } else {
        crate::plain_chats::listed_all()
            .into_iter()
            .filter(|(l, _)| !server.sessions.contains_key(&l.id))
            .map(|(l, path)| (l.id.clone(), l.title.clone().flatten(), None, path))
            .collect()
    };
    let since = asked
        .since
        .as_ref()
        .and_then(|n| n.as_f64())
        .filter(|s| *s != 0.0);
    let answerer = server.connections.get(&conn)?.tx.answerer();
    let_go_after(KEPT_FOR);
    tokio::task::spawn_blocking(move || {
        use rayon::prelude::*;
        let chats: Vec<(String, Option<String>, Option<String>, PathBuf)> = found
            .into_iter()
            .filter_map(|(sid, title, bot, finder)| Some((sid, title, bot, finder.find()?)))
            .chain(plain)
            .collect();
        // (every chat's index brought up to date and searched at once, a thread each as there are cores)
        // (chats no longer here let go of: the index holds those searched now)
        {
            let here: std::collections::HashSet<&PathBuf> = chats.iter().map(|c| &c.3).collect();
            INDEX.lock().unwrap_or_else(|e| e.into_inner()).retain(|path, _| here.contains(path) || path.exists());
        }
        let mut hits: Vec<Hit> = chats
            .par_iter()
            .enumerate()
            .flat_map_iter(|(at, (_, _, _, path))| {
                let index = indexed(path);
                let index = index.lock().unwrap_or_else(|e| e.into_inner());
                search(at, &index, &matching, limit, since)
            })
            .collect();
        if fuzzy {
            hits.sort_by(|a, b| b.score.cmp(&a.score).then(b.epoch.total_cmp(&a.epoch)));
        } else {
            hits.sort_by(|a, b| b.epoch.total_cmp(&a.epoch));
        }
        hits.truncate(limit);
        let hits = hits
            .into_iter()
            .map(|h| {
                let (sid, title, bot, _) = &chats[h.chat];
                wire::SearchChatsReplyHitsItem {
                    session: sid.clone(),
                    title: Some(title.clone()),
                    bot: bot.clone(),
                    offset: (h.offset as i64).into(),
                    at: Some(h.at),
                    who: h.who,
                    text: h.text,
                    score: Some(Some((h.score as i64).into())),
                    marks: Some(Some(h.marks.into_iter().map(|(a, b)| vec![(a as i64).into(), (b as i64).into()]).collect())),
                }
            })
            .collect();
        let _ = answerer.send(wire::SearchChatsReply { req, hits, ..Default::default() });
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_index_goes_once_nothings_searched_for_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jsonl");
        fs::write(&path, "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n").unwrap();
        assert_eq!(indexed(&path).lock().unwrap().msgs.len(), 1);
        let kept = || INDEX.lock().unwrap().contains_key(&path);
        let ms = std::time::Duration::from_millis;
        let_go_after(ms(20));
        let_go_after(ms(400));
        tokio::time::sleep(ms(150)).await;
        assert!(kept(), "searched again meanwhile");
        tokio::time::sleep(ms(600)).await;
        assert!(!kept());
    }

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

    #[test]
    fn claude_codes_own_rows_and_image_notes_are_not_searched() {
        let read = |line: &str| msg_of(line.as_bytes(), 0).map(|m| m.text);
        let note = "[Image: original 1900x2269, displayed at 1758x2100. Multiply coordinates by 1.08 to map to original image.]";
        assert_eq!(read(&format!(r#"{{"type":"user","message":{{"content":"{note}"}}}}"#)), None);
        assert_eq!(read(&format!(r#"{{"type":"user","message":{{"content":[{{"type":"text","text":"{note}"}}]}}}}"#)), None);
        assert_eq!(read(r#"{"type":"user","turnCompanion":true,"message":{"content":"hidden"}}"#), None);
        assert_eq!(read(r#"{"type":"user","isCompactSummary":true,"message":{"content":"hidden"}}"#), None);
        assert_eq!(read(r#"{"type":"user","isMeta":true,"message":{"content":"hidden"}}"#), None);
        let asked = format!("Can I stop getting stuff like this: {note}");
        assert_eq!(read(&format!(r#"{{"type":"user","message":{{"content":"{asked}"}}}}"#)), Some(asked));
    }

    #[test]
    fn a_snippets_marks_are_its_matched_runs() {
        let (text, marks) = snippet("deploy the gtk release now", &[11, 12, 13]);
        assert_eq!(text, "deploy the gtk release now");
        assert_eq!(marks, vec![(11, 14)]);
        let long = format!("{}needle{}", "x".repeat(300), "y".repeat(300));
        let (text, marks) = snippet(&long, &(300..306).collect::<Vec<_>>());
        assert!(text.starts_with('…') && text.ends_with('…'));
        let picked: String = text.chars().skip(marks[0].0).take(marks[0].1 - marks[0].0).collect();
        assert_eq!(picked, "needle");
    }

    #[test]
    fn fuzzy_finds_letters_in_order_and_ranks_the_closest_first() {
        use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
        let msg = |text: &str, epoch: f64| Msg { offset: 0, at: None, epoch, who: wire::SearchChatsReplyHitsItemWho::User, text: text.into() };
        let index = Indexed { len: 0, head: Vec::new(), tail: None, msgs: vec![
            msg("the auto update button at the foot of the sidebar", 1.0),
            msg("autoupdate", 2.0),
            msg("nothing to see here at all", 3.0),
        ] };
        let pattern = Pattern::parse("autoupd", CaseMatching::Ignore, Normalization::Smart);
        let hits = search(0, &index, &Matching::Fuzzy(pattern, "autoupd".into()), 10, None);
        assert_eq!(hits.first().map(|h| h.text.as_str()), Some("autoupdate"));
        assert!(hits.iter().all(|h| !h.text.starts_with("nothing")));
    }

    /// Every transcript under ~/.claude/projects indexed and searched, timed (run by hand: --ignored --nocapture).
    #[test]
    #[ignore]
    fn the_whole_machines_transcripts_are_searched_fast() {
        use rayon::prelude::*;
        let root = std::env::home_dir().unwrap().join(".claude/projects");
        let paths: Vec<PathBuf> = fs::read_dir(&root).unwrap().flatten()
            .flat_map(|d| fs::read_dir(d.path()).into_iter().flatten().flatten())
            .map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect();
        let t = std::time::Instant::now();
        let count: usize = paths.par_iter().map(|p| indexed(p).lock().unwrap().msgs.len()).sum();
        let bytes: u64 = paths.iter().map(|p| fs::metadata(p).map_or(0, |m| m.len())).sum();
        eprintln!("indexed {} transcripts, {} messages, {} MB in {:?}", paths.len(), count, bytes / 1_000_000, t.elapsed());
        for q in ["auto update", "gpui wells", "sherpa onnx static", "cloudflare"] {
            use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
            let m = Matching::Fuzzy(Pattern::parse(q, CaseMatching::Ignore, Normalization::Smart), q.to_lowercase());
            let t = std::time::Instant::now();
            let mut hits: Vec<Hit> = paths.par_iter().enumerate().flat_map_iter(|(i, p)| { let ix = indexed(p); let ix = ix.lock().unwrap(); search(i, &ix, &m, 30, None) }).collect();
            hits.sort_by(|a, b| b.score.cmp(&a.score));
            eprintln!("{q:?}: {} hits in {:?}; best: {:?}", hits.len(), t.elapsed(), hits.first().map(|h| h.text.chars().take(80).collect::<String>()));
        }
    }
}
