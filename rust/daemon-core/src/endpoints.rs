//! A host's OpenAI-compatible endpoints added and taken out (endpoint_add, endpoint_remove; and an MLX model named,
//! model_setup's): settings.json's endpoints,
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

/// One of settings.json's lists changed by how, and written: the settings as they are now.
fn change(path: &std::path::Path, key: &str, how: impl FnOnce(&mut Vec<Value>) -> Result<(), Failure>) -> Result<Map<String, Value>, Failure> {
    // (one at a time: two calls at once would each write over the other's)
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut settings = read_settings(path)?;
    let mut list = match settings.remove(key) {
        Some(Value::Array(list)) => list,
        _ => Vec::new(),
    };
    how(&mut list)?;
    settings.insert(key.into(), Value::Array(list));
    write_settings(path, &settings)?;
    Ok(settings)
}

fn now(settings: &Map<String, Value>) -> wire::EndpointsReply {
    wire::EndpointsReply { endpoints: listed(settings), ..Default::default() }
}

/// What model_setup adds to settings.json: an endpoint, or an MLX model named among pi-claude's.
pub(crate) enum Entry {
    Server(crate::providers::EndpointConfig),
    Mlx { value: String, repo: String, name: String, vision: bool, thinking: bool },
}

/// An entry added, by its id or value if that's free (nor one of taken), else by the first of it-2, it-3… that is; as
/// it was: by that one or not at all. What it's in by.
pub(crate) fn put(as_it_was: bool, taken: &[String], entry: Entry) -> Result<String, Failure> {
    let id = put_at(&crate::models::settings_path(), as_it_was, taken, entry)?;
    look_again();
    Ok(id)
}

fn put_at(path: &std::path::Path, as_it_was: bool, taken: &[String], entry: Entry) -> Result<String, Failure> {
    let mut out = Map::new();
    let (key, by, base) = match entry {
        Entry::Server(ep) => {
            out.insert("id".into(), ep.id.clone().into());
            out.insert("url".into(), ep.url.into());
            out.insert("name".into(), ep.name.into());
            if let Some(key) = ep.key {
                out.insert("key".into(), key.into());
            }
            if let Some(window) = ep.window {
                out.insert("window".into(), window.into());
            }
            ("endpoints", "id", ep.id)
        }
        Entry::Mlx { value, repo, name, vision, thinking } => {
            out.insert("value".into(), value.clone().into());
            out.insert("repo".into(), repo.into());
            out.insert("displayName".into(), name.into());
            out.insert("input".into(), if vision { vec!["text", "image"] } else { vec!["text"] }.into());
            if thinking {
                out.insert("thinking".into(), true.into());
            }
            ("mlx_models", "value", value)
        }
    };
    let mut id = base.clone();
    change(path, key, |list| {
        let free = |v: &str| !taken.iter().any(|t| t == v) && !list.iter().any(|e| e[by] == v);
        if as_it_was && !free(&base) {
            return Err(Failure::value(format!("there's another {base} here now")));
        }
        id = std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}-{n}"))).find(|v| free(v)).expect("one that's free");
        out.insert(by.into(), id.clone().into());
        list.push(Value::Object(out));
        Ok(())
    })?;
    Ok(id)
}

fn replace(list: &mut Vec<Value>, by: &str, entry: Map<String, Value>) {
    let entry = Value::Object(entry);
    match list.iter_mut().find(|e| e[by] == entry[by]) {
        Some(kept) => *kept = entry,
        None => list.push(entry),
    }
}

/// An entry put adds taken out again: an endpoint by openai/<id>, an MLX model by its value.
pub(crate) fn take_out(id: &str) -> Result<(), Failure> {
    take_out_at(&crate::models::settings_path(), id)?;
    look_again();
    Ok(())
}

fn take_out_at(path: &std::path::Path, id: &str) -> Result<Map<String, Value>, Failure> {
    let (key, by, of) = match id.strip_prefix("openai/") {
        Some(id) => ("endpoints", "id", id),
        None => ("mlx_models", "value", id),
    };
    let there = read_settings(path)?.get(key).and_then(Value::as_array).is_some_and(|l| l.iter().any(|e| e[by] == of));
    if !there {
        return Err(Failure::value(format!("no {} called {of} here", if by == "id" { "endpoint" } else { "MLX model" })));
    }
    change(path, key, |list| {
        list.retain(|e| e[by] != of);
        Ok(())
    })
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
    change(path, "endpoints", |list| {
        replace(list, "id", entry);
        Ok(())
    })
    .map(|s| now(&s))
}

/// endpoint_remove: the one of its id taken out (none of that id: an error).
pub(crate) fn remove(asked: &wire::EndpointRemove) -> Result<wire::EndpointsReply, Failure> {
    remove_at(&crate::models::settings_path(), asked).inspect(|_| look_again())
}

fn remove_at(path: &std::path::Path, asked: &wire::EndpointRemove) -> Result<wire::EndpointsReply, Failure> {
    take_out_at(path, &format!("openai/{}", asked.id.trim())).map(|s| now(&s))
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

    #[test]
    fn many_added_at_once_are_all_kept_each_by_its_own_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut ids: Vec<String> = std::thread::scope(|threads| {
            let one = || {
                let ep = crate::providers::EndpointConfig {
                    id: "lab".into(), name: "Lab".into(), url: "http://lab/v1".into(), key: None, window: None,
                };
                super::put_at(&path, false, &[], super::Entry::Server(ep)).unwrap()
            };
            (0..8).map(|_| threads.spawn(one)).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect()
        });
        ids.sort();
        assert_eq!(ids, ["lab", "lab-2", "lab-3", "lab-4", "lab-5", "lab-6", "lab-7", "lab-8"]);
        let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(kept["endpoints"].as_array().unwrap().len(), 8);
    }

    #[test]
    fn an_mlx_model_is_named_and_taken_out_beside_the_endpoints() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"theme": "dark", "endpoints": [{"id": "lab", "url": "http://lab/v1"}]}"#).unwrap();
        let read = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
        let entry = |name: &str| super::Entry::Mlx {
            value: "mlx-tiny".into(), repo: "org/Tiny".into(), name: name.into(), vision: false, thinking: true,
        };
        assert_eq!(super::put_at(&path, false, &[], entry("Tiny")).unwrap(), "mlx-tiny");
        // (another by the same value: beside it, never in its place; one put back as it was: there or not at all)
        assert_eq!(super::put_at(&path, false, &["mlx-tiny-2".into()], entry("Other")).unwrap(), "mlx-tiny-3");
        assert!(super::put_at(&path, true, &[], entry("Again")).is_err());
        super::take_out_at(&path, "mlx-tiny-3").unwrap();
        let named = serde_json::json!([{"value": "mlx-tiny", "repo": "org/Tiny", "displayName": "Tiny", "input": ["text"], "thinking": true}]);
        assert_eq!((&read()["mlx_models"], &read()["theme"]), (&named, &"dark".into()));
        super::take_out_at(&path, "mlx-tiny").unwrap();
        assert!(super::take_out_at(&path, "mlx-tiny").is_err());
        assert_eq!(super::put_at(&path, true, &[], entry("Tiny")).unwrap(), "mlx-tiny");
        super::take_out_at(&path, "mlx-tiny").unwrap();
        super::take_out_at(&path, "openai/lab").unwrap();
        assert_eq!((&read()["mlx_models"], &read()["endpoints"]), (&serde_json::json!([]), &serde_json::json!([])));
    }
}
