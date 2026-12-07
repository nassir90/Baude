//! The server's own words, from schema/copy/server.json: what it says when it closes a connection it couldn't
//! make. They have no placeholders.

use std::sync::OnceLock;

use serde_json::Value;

const SERVER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schema/copy/server.json"
));

pub fn say(key: &str) -> String {
    static MESSAGES: OnceLock<Value> = OnceLock::new();
    let messages = MESSAGES.get_or_init(|| {
        serde_json::from_str::<Value>(SERVER).expect("schema/copy/server.json")["messages"].take()
    });
    let name = key.strip_prefix("server.").unwrap_or(key);
    messages[name].as_str().unwrap_or(key).to_owned()
}
