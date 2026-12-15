//! A host's OpenAI-compatible endpoints added and taken out (endpoint_add, endpoint_remove): settings.json's endpoints,
//! the one list the providers read (providers::endpoints), and the providers looked for again at once, so their models
//! (pi's) come into the apps' pickers. For a one-click "Add OpenRouter" in the apps (BaudeInternal#655).

use baude_wire::types as wire;
use serde_json::{Map, Value};

use crate::hostops::Failure;

/// settings.json as it is: the apps' settings too, kept as they are (any JSON, read and written whole, only endpoints
/// changed here).
fn read_settings(path: &std::path::Path) -> Result<Map<String, Value>, Failure> {
    match std::fs::read(path) {
        Ok(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => Ok(Map::new()),
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(map)) => Ok(map),
            _ => Err(Failure::value(format!("{} isn't a settings file this host can change", path.display()))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(Failure::value(crate::state::os_text(&e, Some(path)))),
    }
}

fn write_settings(path: &std::path::Path, settings: &Map<String, Value>) -> Result<(), Failure> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Failure::value(crate::state::os_text(&e, Some(dir))))?;
    }
    crate::atomic::write_json(path, settings, Some(2), crate::atomic::Options { mode: Some(0o600), strict: true })
        .map_err(|e| Failure::value(crate::state::os_text(&e, Some(path))))?;
    Ok(())
}

fn good_id(id: &str) -> bool {
    let mut chars = id.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.len() <= 31
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// The endpoints as they're answered: settings.json's, their keys left out.
fn listed(settings: &Map<String, Value>) -> Vec<wire::EndpointListed> {
    let st: crate::models::Settings =
        serde_json::from_value(Value::Object(settings.clone())).unwrap_or_default();
    crate::providers::endpoints(&st)
        .into_iter()
        .map(|ep| wire::EndpointListed {
            key: match ep.key.as_deref().filter(|k| !k.is_empty()) {
                None => wire::EndpointListedKey::None,
                Some(k) if k.starts_with('$') => wire::EndpointListedKey::Environment,
                Some(_) => wire::EndpointListedKey::Given,
            },
            id: ep.id,
            url: ep.url,
            name: ep.name,
        })
        .collect()
}

/// The endpoints changed by how (on settings.json's endpoints list), and written.
fn change(path: &std::path::Path, how: impl FnOnce(&mut Vec<Value>)) -> Result<wire::EndpointsReply, Failure> {
    let mut settings = read_settings(path)?;
    let mut list = match settings.remove("endpoints") {
        Some(Value::Array(list)) => list,
        _ => Vec::new(),
    };
    how(&mut list);
    settings.insert("endpoints".into(), Value::Array(list));
    write_settings(path, &settings)?;
    Ok(wire::EndpointsReply { endpoints: listed(&settings), ..Default::default() })
}

/// endpoint_add: one added, or the one of its id replaced.
pub(crate) fn add(asked: &wire::EndpointAdd) -> Result<wire::EndpointsReply, Failure> {
    add_at(&crate::models::settings_path(), asked).inspect(|_| look_again())
}

/// The providers looked for again, off this thread: the apps hear of the endpoint's models with the host's info.
fn look_again() {
    crate::providers::found(false, std::time::Duration::ZERO);
}

fn add_at(path: &std::path::Path, asked: &wire::EndpointAdd) -> Result<wire::EndpointsReply, Failure> {
    let id = asked.id.trim();
    if !good_id(id) {
        return Err(Failure::value(
            "an endpoint's id is lowercase letters, digits, - and _, starting with a letter or digit, at most 31",
        ));
    }
    let url = asked.url.trim().trim_end_matches('/');
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.len() <= "https://".len() {
        return Err(Failure::value("an endpoint's URL starts with http:// or https://"));
    }
    let mut entry = Map::new();
    entry.insert("id".into(), id.into());
    entry.insert("url".into(), url.into());
    if let Some(name) = asked.name.clone().flatten().map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()) {
        entry.insert("name".into(), name.into());
    }
    if let Some(key) = asked.key.clone().flatten().map(|k| k.trim().to_owned()).filter(|k| !k.is_empty()) {
        entry.insert("key".into(), key.into());
    }
    if let Some(window) = asked.window.clone().flatten().and_then(|w| w.as_i64()).filter(|w| *w > 0) {
        entry.insert("window".into(), window.into());
    }
    let id = id.to_owned();
    change(path, move |list| {
        let entry = Value::Object(entry);
        match list.iter_mut().find(|e| e["id"] == id.as_str()) {
            Some(kept) => *kept = entry,
            None => list.push(entry),
        }
    })
}

/// endpoint_remove: the one of its id taken out (none of that id: an error).
pub(crate) fn remove(asked: &wire::EndpointRemove) -> Result<wire::EndpointsReply, Failure> {
    remove_at(&crate::models::settings_path(), asked).inspect(|_| look_again())
}

fn remove_at(path: &std::path::Path, asked: &wire::EndpointRemove) -> Result<wire::EndpointsReply, Failure> {
    let id = asked.id.trim().to_owned();
    let settings = read_settings(path)?;
    let there = settings.get("endpoints").and_then(Value::as_array).is_some_and(|l| l.iter().any(|e| e["id"] == id.as_str()));
    if !there {
        return Err(Failure::value(format!("no endpoint called {id} here")));
    }
    change(path, move |list| list.retain(|e| e["id"] != id.as_str()))
}

#[cfg(test)]
mod tests {
    use super::wire;

    #[test]
    fn an_endpoint_is_added_replaced_and_removed_keeping_the_other_settings() {
        let dir = std::env::temp_dir().join(format!("baude-endpoints-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"theme": "christmas", "endpoints": [{"id": "lab", "url": "http://lab:8080/v1"}]}"#)
            .unwrap();
        let add = |id: &str, key: Option<&str>| wire::EndpointAdd {
            id: id.into(),
            url: "https://openrouter.ai/api/v1/".into(),
            name: Some(Some("OpenRouter".into())),
            key: Some(key.map(str::to_owned)),
            ..Default::default()
        };
        let got = super::add_at(&path, &add("openrouter", Some("sk-or-secret"))).unwrap();
        assert_eq!(got.endpoints.len(), 2);
        let or = got.endpoints.iter().find(|e| e.id == "openrouter").unwrap();
        assert_eq!(or.url, "https://openrouter.ai/api/v1");
        assert_eq!(or.key, wire::EndpointListedKey::Given);
        let got = super::add_at(&path, &add("openrouter", Some("$OPENROUTER_API_KEY"))).unwrap();
        assert_eq!(got.endpoints.len(), 2);
        assert_eq!(got.endpoints[1].key, wire::EndpointListedKey::Environment);
        let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(kept["theme"], "christmas");
        assert!(super::add_at(&path, &add("Bad Id", None)).is_err());
        let got = super::remove_at(&path, &wire::EndpointRemove { id: "openrouter".into(), ..Default::default() }).unwrap();
        assert_eq!(got.endpoints.len(), 1);
        assert!(super::remove_at(&path, &wire::EndpointRemove { id: "openrouter".into(), ..Default::default() }).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
