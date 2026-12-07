//! Whether the open chat is read-only (WindowProc.apply_read_only): by choice (☰ → Read-only session, kept by its id
//! in settings.json's read_only_sessions) or forced (archived, or its host lets this head only read it: attach's
//! writes). A read-only chat has no text box at all, not a greyed one, as one another program writes hasn't
//! (banners::gates' composer_hidden, which this feeds); the status line stays.

use serde_json::{Map, Value};

use crate::{state::Settings, wire::types::Session};

/// The sessions read-only by choice (read_only_sessions).
pub fn chosen_ids(settings: &Settings) -> Vec<String> {
    settings
        .0
        .get("read_only_sessions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// Read-only whatever was chosen: archived, or its host lets this head only read it (writes false). The ☰ item is
/// checked and greyed then.
pub fn forced(chat: &Session, writes: bool) -> bool {
    chat.archived == Some(true) || !writes
}

/// Whether the ☰ item is checked: chosen, or forced.
pub fn read_only(settings: &Settings, chat: &Session, writes: bool) -> bool {
    forced(chat, writes) || chosen_ids(settings).iter().any(|id| *id == chat.id)
}

/// Whether the open chat (None: a new one, never) is read-only: banners' read_only.
pub fn open_read_only(settings: &Settings, chat: Option<&Session>, writes: bool) -> bool {
    chat.is_some_and(|chat| read_only(settings, chat, writes))
}

/// The change to settings.json that makes session read-only by choice, or not (set_read_only); None while it's forced.
pub fn choose(settings: &Settings, chat: &Session, writes: bool, on: bool) -> Option<Map<String, Value>> {
    if forced(chat, writes) {
        return None;
    }
    let mut ids: Vec<String> = chosen_ids(settings).into_iter().filter(|id| *id != chat.id).collect();
    if on {
        ids.push(chat.id.clone());
    }
    let mut change = Map::new();
    change.insert(
        "read_only_sessions".into(),
        if ids.is_empty() { Value::Null } else { ids.into() },
    );
    Some(change)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str) -> Session {
        serde_json::from_value(serde_json::json!({"id": id})).unwrap()
    }

    #[test]
    fn chosen_archived_and_read_only_access_are_read_only() {
        let none = Settings::default();
        let mut picked = Settings::default();
        picked.0.insert("read_only_sessions".into(), serde_json::json!(["a"]));
        assert!(!open_read_only(&none, Some(&chat("a")), true));
        assert!(open_read_only(&picked, Some(&chat("a")), true));
        assert!(!open_read_only(&picked, None, true));
        assert!(open_read_only(&none, Some(&chat("a")), false));
        let mut archived = chat("b");
        archived.archived = Some(true);
        assert!(open_read_only(&none, Some(&archived), true));
        assert!(choose(&none, &archived, true, false).is_none());
        let change = choose(&picked, &chat("a"), true, false).unwrap();
        assert_eq!(change["read_only_sessions"], Value::Null);
    }
}
