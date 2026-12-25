//! The Memory page (schema/ui/Memory.panel.json): whose docs the open chat shows, drawn by the
//! docs view (crate::docs::DocsView) that any notebook of docs is shown in.

use crate::{
    docs::DocsTarget,
    state::{AppState, HostItem},
    wire::types::Session,
};

/// Whose docs the open chat (item, its listing chat) shows on its Memory page: its Bot's (hosts' bot_behind).
pub fn memory_of(app: &AppState, item: &HostItem, chat: &Session) -> Option<DocsTarget> {
    app.hosts.bot_behind(item, chat).map(|bot| DocsTarget { host: bot.host, session: bot.id })
}

/// Whether a host is reached now (its memory read again; a gone one's kept greyed).
pub fn alive(app: &AppState, host: &str) -> bool {
    app.hosts.remotes.get(host).is_some_and(|r| r.alive())
}

/// Whether a chat's agent is at work: its docs are read again as its turn ends (the Memory and Tasks pages).
pub fn working(chat: &Session) -> bool {
    matches!(chat.state, Some(crate::wire::types::SessionState::Working))
}

/// Full-width text, as the Memory page has it (on unless it's been turned off).
pub fn full_width(settings: &crate::state::Settings) -> bool {
    settings.full_width.unwrap_or(true)
}
