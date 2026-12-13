//! Chats in panes of their own (a window split into several, as tmux holds several Claude Codes): which chat a pane's
//! named for, and the chats its title's picker lists. Every head's tiles use these.

use crate::{
    copy::say,
    desktop::{chat_title, last_used},
    state::{AppState, HostItem},
};

/// The chat named (its session id or the start of one, else a title containing it, any case), else selected (the
/// window's own).
pub fn named(app: &AppState, selected: Option<&HostItem>, named: Option<&str>) -> Result<HostItem, String> {
    let Some(named) = named.map(str::trim).filter(|n| !n.is_empty()) else {
        return selected.cloned().ok_or_else(|| say("chat_tile.none_open", &[]));
    };
    let lower = named.to_lowercase();
    let all = || app.hosts.remotes.iter().flat_map(|(host, h)| h.chats.iter().map(move |c| (host, c)));
    all()
        .find(|(_, c)| c.id == named)
        // (a shortened id: the last used of those it starts, the same each time)
        .or_else(|| all().filter(|(_, c)| c.id.starts_with(named)).max_by(|a, b| last_used(a.1).total_cmp(&last_used(b.1))))
        .or_else(|| {
            let mut found: Vec<_> = all().filter(|(_, c)| chat_title(c).to_lowercase().contains(&lower)).collect();
            found.sort_by(|a, b| last_used(b.1).total_cmp(&last_used(a.1)));
            found.into_iter().next()
        })
        .map(|(host, c)| HostItem { host: host.clone(), id: c.id.clone() })
        .ok_or_else(|| say("chat_tile.not_found", &[("chat", named.into())]))
}

/// The chats a tile can show, last used first (archived ones left out), those whose title has filter in it (any
/// case), at most limit: each with its title.
pub fn pickable(app: &AppState, filter: &str, limit: usize) -> Vec<(HostItem, String)> {
    let lower = filter.trim().to_lowercase();
    let mut all: Vec<_> = app
        .hosts
        .remotes
        .iter()
        .flat_map(|(host, h)| h.chats.iter().map(move |c| (host, c)))
        .filter(|(_, c)| c.archived != Some(true))
        .map(|(host, c)| (HostItem { host: host.clone(), id: c.id.clone() }, chat_title(c), last_used(c)))
        .filter(|(_, title, _)| lower.is_empty() || title.to_lowercase().contains(&lower))
        .collect();
    all.sort_by(|a, b| b.2.total_cmp(&a.2));
    all.into_iter().take(limit).map(|(item, title, _)| (item, title)).collect()
}
