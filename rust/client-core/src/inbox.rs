//! The Inbox's model, shared by both frontends: what's waiting on the person across every host
//! (inboxview.InboxPage's lists, baudelib/inbox.py's asks), and its actions on the wire.

use baude_wire::types::InboxAskStatus;

use crate::state::AppState;

/// How many asks wait on the person, on every host (the Inbox row's count).
pub fn waiting(app: &AppState) -> usize {
    app.hosts
        .remotes
        .values()
        .flat_map(|remote| remote.inbox.iter())
        .filter(|ask| ask.status == InboxAskStatus::Waiting)
        .count()
}
