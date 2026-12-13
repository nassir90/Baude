//! Origin storage transferred through Web APIs, including WKWebView's isolated world.
//! Browser-specific on-disk databases are never copied into WebKit.
use super::control::Web;
use serde::{Deserialize, Serialize};

const SCRIPT: &str = include_str!("../../../../vendor/playwright-storage/storage.js");

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OriginStorage {
    pub version: u32,
    pub origin: String,
    pub data: serde_json::Value,
}

fn origin(url: &str) -> Result<String, String> {
    let url = url::Url::parse(url).map_err(|_| "Invalid page address")?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        return Err("Site storage requires an HTTP or HTTPS page".into());
    }
    Ok(url.origin().ascii_serialization())
}

pub async fn export(page: &impl Web) -> Result<OriginStorage, String> {
    let expected = origin(&page.state().url)?;
    let argument = serde_json::to_string(&expected).map_err(|e| e.to_string())?;
    let code = format!(
        "{SCRIPT}\nconst expected = {argument};\nif (location.origin !== expected) throw new Error('Page changed before storage export');\nconst data = await new EmissionStorageScript('webkit').collect({{indexedDB:true,opfs:!!navigator.storage?.getDirectory}});\nif (location.origin !== expected) throw new Error('Page changed during storage export');\nreturn data;"
    );
    let json = page.run_js(code, false).await?;
    let data = serde_json::from_str(&json).map_err(|_| "Invalid browser storage response")?;
    if origin(&page.state().url)? != expected {
        return Err("Page changed during storage export".into());
    }
    Ok(OriginStorage {
        version: 1,
        origin: expected,
        data,
    })
}

pub async fn restore(page: &impl Web, snapshot: &OriginStorage) -> Result<(), String> {
    validate(snapshot, &page.state().url)?;
    let backup = export(page).await?;
    match apply(page, snapshot).await {
        Ok(()) => Ok(()),
        Err(error) => match apply(page, &backup).await {
            Ok(()) => Err(format!("{error}. Previous site storage restored")),
            Err(rollback) => Err(format!(
                "{error}. Could not restore previous site storage: {rollback}"
            )),
        },
    }
}

async fn apply(page: &impl Web, snapshot: &OriginStorage) -> Result<(), String> {
    validate(snapshot, &page.state().url)?;
    let expected = serde_json::to_string(&snapshot.origin).map_err(|e| e.to_string())?;
    let data = serde_json::to_string(&snapshot.data).map_err(|e| e.to_string())?;
    let code = format!(
        "{SCRIPT}\nif (location.origin !== {expected}) throw new Error('Page changed before storage restore');\nawait new EmissionStorageScript('webkit').restore({data}, true);\nreturn true;"
    );
    if page.run_js(code, false).await? != "true" {
        return Err("Site storage restore did not complete".into());
    }
    Ok(())
}

fn validate(snapshot: &OriginStorage, current: &str) -> Result<(), String> {
    if snapshot.version != 1 {
        return Err("Unsupported site storage format".into());
    }
    if origin(current)? != snapshot.origin || origin(&snapshot.origin)? != snapshot.origin {
        return Err("Open the original site's exact origin before restoring its storage".into());
    }
    let data = snapshot
        .data
        .as_object()
        .ok_or("Invalid site storage data")?;
    for key in data.keys() {
        if !matches!(key.as_str(), "localStorage" | "indexedDB" | "opfs") {
            return Err("Unknown site storage category".into());
        }
    }
    for category in ["localStorage", "indexedDB", "opfs"] {
        if let Some(value) = data.get(category) {
            let entries = value
                .as_array()
                .ok_or("Storage categories must be arrays")?;
            if category == "opfs" {
                for entry in entries {
                    let path = entry
                        .get("path")
                        .and_then(|v| v.as_str())
                        .ok_or("Invalid offline file path")?;
                    if path
                        .split('/')
                        .any(|part| matches!(part, "" | "." | "..") || part.contains(['\\', '\0']))
                    {
                        return Err("Invalid offline file path".into());
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prevents_cross_origin_and_path_traversal_restore() {
        let mut snapshot = OriginStorage {
            version: 1,
            origin: "https://example.test".into(),
            data: serde_json::json!({"localStorage":[]}),
        };
        assert!(validate(&snapshot, "https://example.test/page").is_ok());
        assert!(validate(&snapshot, "https://example.test:444/page").is_err());
        assert!(validate(&snapshot, "http://example.test/page").is_err());
        snapshot.data =
            serde_json::json!({"opfs":[{"path":"../escape","type":"file","base64":""}]});
        assert!(validate(&snapshot, "https://example.test").is_err());
    }
}
