//! The Artifacts page (schema/ui/Artifacts.panel.json): every Claude artifact published (the Artifact tool's calls)
//! or linked (claude.ai/artifact links in replies, Claude Desktop's frame-link records) in the chat, newest first; a
//! new version of one replaces its row where it is (register_artifact, update_artifact, artifact_from_tool).

use std::sync::OnceLock;

use regex::Regex;
use serde::Deserialize;
// Raw Claude `tool_use.input` object passed from Transcript.live.
use serde_json::Value;

use crate::copy::say;

/// What's known of one artifact.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Artifact {
    pub url: String,
    pub title: Option<String>,
    pub path: Option<String>,
    /// The icon its publisher named (chart, calendar…).
    pub icon: Option<String>,
    pub version: Option<u64>,
    pub description: Option<String>,
}

impl Artifact {
    /// Its row's title: its own, else "Artifact".
    pub fn title(&self) -> String {
        self.title
            .clone()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| say("artifacts.untitled", &[]))
    }

    /// Its row's one line: which version, once there's more than one; else nothing.
    pub fn line(&self) -> String {
        match self.version {
            Some(v) if v > 1 => say("artifacts.link_version", &[("version", v.into())]),
            _ => String::new(),
        }
    }

    /// Its row's tooltip: what it's for, else its link.
    pub fn tooltip(&self) -> String {
        self.description
            .clone()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| self.url.clone())
    }

    /// Its icon by freedesktop name: the one its publisher named, else None (the globe: Page::Artifacts' icon).
    pub fn icon_name(&self) -> Option<&'static str> {
        Some(match self.icon.as_deref()? {
            "chart" | "dashboard" | "table" => "x-office-spreadsheet-symbolic",
            "calendar" => "x-office-calendar-symbolic",
            "map" => "baude-map-symbolic",
            "code" => "utilities-terminal-symbolic",
            "doc" | "document" => "x-office-document-symbolic",
            "slides" | "deck" => "x-office-presentation-symbolic",
            "image" => "image-x-generic-symbolic",
            "music" => "audio-x-generic-symbolic",
            "game" => "applications-games-symbolic",
            "mail" => "mail-unread-symbolic",
            _ => return None,
        })
    }
}

pub fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"https://claude\.ai/(?:code/)?artifact/[A-Za-z0-9_-]+").unwrap())
}

/// The artifacts of a chat, newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Artifacts {
    /// Newest first.
    pub list: Vec<Artifact>,
}

#[derive(Default, Deserialize)]
struct ArtifactToolInput {
    type_url: Option<String>,
    file_path: Option<String>,
    icon: Option<String>,
    title: Option<String>,
    description: Option<String>,
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.is_empty())
}

impl Artifacts {
    /// One seen (newer info wins, but a known title is never lost to the generic one): its row replaced where it is,
    /// or a new one at the top.
    pub fn add(&mut self, info: Artifact) {
        if info.url.is_empty() {
            return;
        }
        let url = info.url;
        let generic = say("references.claude_artifact", &[]);
        let new = Artifact {
            url: url.clone(),
            title: non_empty(info.title),
            path: non_empty(info.path),
            icon: non_empty(info.icon),
            version: info.version,
            description: non_empty(info.description),
        };
        match self.list.iter_mut().find(|a| a.url == url) {
            Some(old) => {
                let keep_title =
                    old.title.is_some() && new.title.as_deref() == Some(generic.as_str());
                let merged = Artifact {
                    url,
                    title: if keep_title {
                        old.title.clone()
                    } else {
                        new.title.or(old.title.take())
                    },
                    path: new.path.or(old.path.take()),
                    icon: new.icon.or(old.icon.take()),
                    version: new.version.or(old.version),
                    description: new.description.or(old.description.take()),
                };
                *old = merged;
            }
            None => {
                let mut new = new;
                if new.title.is_none() {
                    new.title = new.path.as_deref().and_then(html_title);
                }
                self.list.insert(0, new);
            }
        }
    }

    /// The artifact links in a reply, each listed (as "Claude artifact" if it's new).
    pub fn linked(&mut self, text: &str) {
        let urls: Vec<String> = url_re()
            .find_iter(text)
            .map(|m| m.as_str().to_owned())
            .collect();
        for url in urls {
            if !self.list.iter().any(|a| a.url == url) {
                self.add(Artifact {
                    url,
                    title: Some(say("references.claude_artifact", &[])),
                    ..Artifact::default()
                });
            }
        }
    }

    /// An Artifact call and its result (artifact_from_tool): what it published, if it published anything.
    /// `input` is the raw tool-call JSON input (arbitrary JSON per tool).
    pub fn published(&mut self, input: &Value, result: &str) {
        if let Some(info) = Self::publication(input, result, true) {
            self.add(info);
        }
    }

    /// The chat reads only the supplied metadata. File titles are for the background index.
    pub fn publication(input: &Value, result: &str, read_file: bool) -> Option<Artifact> {
        let parsed: ArtifactToolInput = serde_json::from_value(input.clone()).unwrap_or_default();
        let re = format!(r"Published (\S+) at ({})", url_re().as_str());
        let caps = Regex::new(&re).ok().and_then(|re| re.captures(result));
        let url = caps.as_ref().map(|c| c[2].to_owned()).or_else(|| {
            parsed
                .type_url
                .as_deref()
                .and(url_re().find(result).map(|m| m.as_str().to_owned()))
        });
        let url = url?;
        let path = caps
            .as_ref()
            .map(|c| c[1].to_owned())
            .or(parsed.file_path);
        let version = Regex::new(r"\(Version (\d+)")
            .ok()
            .and_then(|re| re.captures(result))
            .and_then(|c| c[1].parse::<u64>().ok());
        let icon = Regex::new(r#"Icon: "([\w-]+)""#)
            .ok()
            .and_then(|re| re.captures(result))
            .map(|c| c[1].to_owned())
            .or(parsed.icon);
        let title = non_empty(parsed.title)
            .or_else(|| path.as_deref().filter(|_| read_file).and_then(html_title))
            .or_else(|| path.as_deref().map(file_title))
            .unwrap_or_else(|| say("artifacts.untitled", &[]));
        Some(Artifact {
            url,
            title: Some(title),
            path,
            icon,
            version,
            description: parsed.description,
        })
    }
}

/// The <title> of a local HTML file, or the first heading of a Markdown one (html_title); None if it can't be read
/// here.
pub fn html_title(path: &str) -> Option<String> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(200_000)
        .read_to_end(&mut head)
        .ok()?;
    let head = String::from_utf8_lossy(&head);
    if let Some(c) = Regex::new(r"(?is)<title[^>]*>(.*?)</title>")
        .ok()?
        .captures(&head)
    {
        let title = c[1].split_whitespace().collect::<Vec<_>>().join(" ");
        let title = title
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'");
        return (!title.is_empty()).then_some(title);
    }
    Regex::new(r"(?m)^#\s+(.+)$")
        .ok()?
        .captures(&head)
        .map(|c| c[1].trim().to_owned())
}

/// A file's name as a title (humanize(stem).capitalize()): "ops-dashboard.html" → "Ops dashboard".
fn file_title(path: &str) -> String {
    let stem = std::path::Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let words = stem.replace(['-', '_'], " ").to_lowercase();
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_a_new_version_in_place() {
        let mut list = Artifacts::default();
        list.published(
            &serde_json::from_str::<Value>(r#"{"title": "Ops", "icon": "chart"}"#).unwrap(),
            "Published /tmp/a.html at https://claude.ai/artifact/AAA (Version 1, version id x) Icon: \"chart\".",
        );
        list.linked("see https://claude.ai/artifact/BBB and https://claude.ai/artifact/AAA");
        assert_eq!(list.list.len(), 2);
        assert_eq!(list.list[0].url, "https://claude.ai/artifact/BBB");
        list.published(
            &serde_json::from_str::<Value>(r#"{"title": "Ops"}"#).unwrap(),
            "Published /tmp/a.html at https://claude.ai/artifact/AAA (Version 2, version id y)",
        );
        assert_eq!(list.list[1].version, Some(2));
        assert_eq!(
            list.list[1].icon_name(),
            Some("x-office-spreadsheet-symbolic")
        );
        assert!(!list.list[1].line().is_empty());
        list.linked("again https://claude.ai/artifact/AAA");
        assert_eq!(list.list[1].title.as_deref(), Some("Ops"));
        assert_eq!(file_title("/x/ops-dashboard.html"), "Ops dashboard");
    }
}
