//! The Memory page (schema/ui/Memory.panel.json): whose docs the open chat shows (botmemory.memory_of), drawn by the
//! docs view (crate::docs::DocsView) that any notebook of docs is shown in.

use crate::{
    docs::DocsTarget,
    state::{AppState, HostItem},
    wire::types::Session,
};

/// Whose docs the open chat (item, its listing chat) shows on its Memory page: a Bot's own; a Bot's chat's, its Bot's
/// (bot_of), on the Bot's host (another host of the network's, by its id; none named: the chat's own) (P687); None for
/// a chat of no Bot's, or one whose Bot's host isn't known here.
pub fn memory_of(app: &AppState, item: &HostItem, chat: &Session) -> Option<DocsTarget> {
    if matches!(chat.bot, Some(Some(_))) {
        return Some(DocsTarget {
            host: item.host.clone(),
            session: item.id.clone(),
        });
    }
    let Some(Some(of)) = &chat.bot_of else {
        return None;
    };
    if of.id.is_empty() {
        return None;
    }
    let host = match of.host.as_ref().and_then(Option::as_deref) {
        None => item.host.clone(),
        Some(id) => {
            let own = app.hosts.remotes.get(&item.host);
            if own.is_some_and(|r| r.key == id || r.id() == Some(id)) {
                item.host.clone()
            } else {
                app.hosts
                    .remotes
                    .values()
                    .find(|r| r.key == id || r.id() == Some(id))?
                    .key
                    .clone()
            }
        }
    };
    Some(DocsTarget {
        host,
        session: of.id.clone(),
    })
}

/// Whether a host is reached now (its memory read again; a gone one's kept greyed).
pub fn alive(app: &AppState, host: &str) -> bool {
    app.hosts.remotes.get(host).is_some_and(|r| r.alive())
}

/// Whether a chat's agent is at work: its docs are read again as its turn ends (the Memory and Tasks pages).
pub fn working(chat: &Session) -> bool {
    matches!(chat.state, Some(crate::wire::types::SessionState::Working))
}

/// Full-width text, as the Memory page has it (botmemory.fit_width: on unless it's been turned off).
pub fn full_width(settings: &crate::state::Settings) -> bool {
    settings
        .0
        .get("full_width")
        // Settings is free-form settings.json shared across extensions and pages.
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
}
