//! Searching every chat's words on every host at once (⌘⇧F / Ctrl+Shift+F, owner 2026-12-14): each connected host's
//! own index searched by its daemon (search_chats, fuzzy: fzf's scoring), at the same time, the hits put in one
//! order (the best first, then the newest), each with where to open it and the characters to shade. Every head's
//! search page shows these.

use baude_wire::types as wire;

use crate::state::{AppState, HostItem};

/// A message found.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub chat: HostItem,
    /// Its chat's name (its Bot's, else its title) and its host's.
    pub title: String,
    pub host: String,
    /// Where its line starts in its transcript (read_chat's offset), when (epoch, 0 if not said), who said it.
    pub offset: u64,
    pub at: f64,
    pub user: bool,
    /// The text around the match, and the matched characters in it ([start, end) in characters).
    pub text: String,
    pub marks: Vec<(usize, usize)>,
    pub score: i64,
}

/// The hosts to ask: every one connected (key, name).
pub fn hosts(app: &AppState) -> Vec<(String, String)> {
    app.hosts
        .remotes
        .iter()
        .filter(|(_, r)| r.client.is_some() && !r.deactivated)
        .map(|(key, r)| (key.clone(), r.label().unwrap_or(key).to_owned()))
        .collect()
}

/// How far back the quick first pass looks (RECENT_S: the chats written in these two days), and how long it waits.
pub const RECENT_S: f64 = 2.0 * 24.0 * 3600.0;

/// query searched on every connected host at once (fuzzy), at most limit hits in all, the best first.
pub async fn search(network: &crate::network::Network, query: &str, limit: usize) -> Vec<Found> {
    search_since(network, query, limit, None).await
}

/// The quick first pass (BaudeInternal#670): only what's been written in the last RECENT_S (the chats in use), shown
/// while the whole search runs.
pub async fn search_recent(network: &crate::network::Network, query: &str, limit: usize) -> Vec<Found> {
    search_since(network, query, limit, Some(crate::rt::now() - RECENT_S)).await
}

/// What the search's pills narrow it to (BaudeInternal#629): which hosts (none: every one), from when (None: any
/// time), Bots' chats only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filters {
    pub hosts: Vec<String>,
    pub since: Option<f64>,
    pub bots: bool,
}

/// The time periods the search offers: (its words' key, how far back in seconds; None: any time).
pub const PERIODS: [(&str, Option<f64>); 3] =
    [("transcript_search.any_time", None), ("transcript_search.week", Some(7.0 * 86400.0)), ("transcript_search.month", Some(30.0 * 86400.0))];

/// query searched on every connected host at once, only messages from since on (None: all of them).
pub async fn search_since(network: &crate::network::Network, query: &str, limit: usize, since: Option<f64>) -> Vec<Found> {
    search_filtered(network, query, limit, &Filters { since, ..Default::default() }).await
}

/// query searched on the hosts filters pick (every connected one if none), from its since on, Bots' chats only if
/// its bots says.
pub async fn search_filtered(network: &crate::network::Network, query: &str, limit: usize, filters: &Filters) -> Vec<Found> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let since = filters.since;
    let targets: Vec<_> = network
        .read(|app| hosts(app))
        .into_iter()
        .filter(|(key, _)| filters.hosts.is_empty() || filters.hosts.contains(key))
        .filter_map(|(key, name)| Some((network.client(&key)?, key, name)))
        .collect();
    let asks = targets.into_iter().map(|(client, key, name)| {
        let request = wire::SearchChats {
            op: Default::default(),
            req: None,
            trace: None,
            query: query.to_owned(),
            regex: None,
            bots: filters.bots.then_some(true),
            since: since.and_then(serde_json::Number::from_f64),
            limit: Some((limit as i64).into()),
            fuzzy: Some(Some(true)),
        };
        async move {
            // (a host that doesn't answer soon left out: the others' hits not held up for it)
            let reply = tokio::time::timeout(std::time::Duration::from_secs(4), client.call::<_, wire::SearchChatsReply>(&request)).await;
            reply.ok()?.map(|r| (key, name, r.hits)).ok()
        }
    });
    let mut found: Vec<Found> = futures_util::future::join_all(asks)
        .await
        .into_iter()
        .flatten()
        .flat_map(|(key, name, hits)| {
            hits.into_iter().map(move |h| found_of(&key, &name, h))
        })
        .collect();
    found.sort_by(|a, b| b.score.cmp(&a.score).then(b.at.total_cmp(&a.at)));
    found.truncate(limit);
    found
}

fn found_of(host: &str, host_name: &str, hit: wire::SearchChatsReplyHitsItem) -> Found {
    let num = |n: &crate::wire::Integer| n.as_i64().unwrap_or(0);
    let at = hit.at.clone().flatten().and_then(|iso| iso.parse::<jiff::Timestamp>().ok()).map_or(0.0, |t| t.as_second() as f64);
    let title = hit.bot.clone().or_else(|| hit.title.clone().flatten()).unwrap_or_default();
    Found {
        chat: HostItem { host: host.to_owned(), id: hit.session.clone() },
        title,
        host: host_name.to_owned(),
        offset: num(&hit.offset).max(0) as u64,
        at,
        user: hit.who == wire::SearchChatsReplyHitsItemWho::User,
        marks: hit
            .marks
            .clone()
            .flatten()
            .unwrap_or_default()
            .iter()
            .filter_map(|m| Some((num(m.first()?).max(0) as usize, num(m.get(1)?).max(0) as usize)))
            .collect(),
        score: hit.score.clone().flatten().map_or(0, |s| num(&s)),
        text: hit.text,
    }
}

/// What a found message's chat is searched for once it's open (its find bar): the query, if the text has it as typed;
/// else the longest run of letters the fuzzy match picked out.
pub fn find_words(hit: &Found, query: &str) -> String {
    let query = query.trim();
    if hit.text.to_lowercase().contains(&query.to_lowercase()) {
        return query.to_owned();
    }
    let chars: Vec<char> = hit.text.chars().collect();
    hit.marks
        .iter()
        .max_by_key(|(a, b)| b.saturating_sub(*a))
        .map(|&(a, b)| chars[a.min(chars.len())..b.min(chars.len())].iter().collect::<String>())
        .filter(|w| !w.trim().is_empty())
        .unwrap_or_else(|| query.to_owned())
}

/// The marks (in characters) as byte ranges in text: what a head shades with its find tint (found.match), as every
/// find in the app is.
pub fn byte_marks(text: &str, marks: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len())).collect();
    let at = |c: usize| starts[c.min(starts.len() - 1)];
    marks.iter().filter(|(a, b)| a < b).map(|&(a, b)| (at(a), at(b))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_in_characters_are_byte_ranges() {
        assert_eq!(byte_marks("é auto", &[(2, 6)]), vec![(3, 7)]);
        assert_eq!(byte_marks("ab", &[(1, 9)]), vec![(1, 2)]);
    }
}
