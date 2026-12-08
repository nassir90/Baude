//! A box's draft, as its host keeps it (Python's drafts.py, ChatDraft): what's written in a box and not sent, the same
//! on every head that shows it. A chat's box keeps its in its session's meta (composer), an Inbox ask's box in the ask
//! (_draft); both written with draft_save and told the other heads as draft_changed. The last write wins; one written
//! before the draft's last send (its epoch less) isn't kept (stale_draft); one a send makes (sent) empties it and
//! starts the next epoch, once for each send.

use baude_wire::constants;
use serde_json::{Value, json};

use crate::state::{now, shorten};

/// (was: the draft kept now, Null if none; msg: a draft_save) -> (the reply's op, its fields (its key, session or ask,
/// the caller's to add), the draft to keep in was's place or None: nothing to keep).
pub(crate) fn save(was: &Value, msg: &Value) -> (&'static str, Value, Option<Value>) {
    let Some(text) = msg["text"]
        .as_str()
        .filter(|s| s.chars().count() <= constants::DRAFT_CHARS_MAX as usize)
    else {
        return (
            "error",
            json!({"error": "invalid data type", "code": "invalid_data_type"}),
            None,
        );
    };
    let empty = json!({});
    let was = if was.is_object() { was } else { &empty };
    let epoch = was["epoch"].as_i64().unwrap_or(0);
    let sent = msg["sent"].as_str();
    if sent.is_some() && msg["sent"] == was["sent"] {
        // (that send's own, made again: it's emptied it already)
        return ("draft_saved", json!({"draft": was}), None);
    }
    let Some(asked) = msg["epoch"]
        .as_i64()
        .filter(|&asked| asked >= epoch)
    else {
        return (
            "error",
            json!({"error": "written before the last send", "code": "stale_draft", "draft": was}),
            None,
        );
    };
    let draft = json!({
        "text": if sent.is_some() { "" } else { text },
        "rev": was["rev"].as_i64().unwrap_or(0).saturating_add(1),
        "epoch": asked.max(epoch).saturating_add(i64::from(sent.is_some())),
        "sent": sent.filter(|s| !s.is_empty()).map_or_else(|| was["sent"].clone(), |s| json!(s)),
        "head": msg["head"].as_str().map(|s| shorten(s, 64)),
        "at": now(),
    });
    ("draft_saved", json!({"draft": draft}), Some(draft))
}

/// fields with key (session or ask) first, where they carry a draft (Python's `{key: id, **fields}`).
pub(crate) fn keyed(key: &str, id: &str, fields: Value) -> Value {
    if fields.get("draft").is_none() {
        return fields;
    }
    let mut out = serde_json::Map::new();
    out.insert(key.to_owned(), json!(id));
    if let Value::Object(fields) = fields {
        out.extend(fields);
    }
    Value::Object(out)
}
