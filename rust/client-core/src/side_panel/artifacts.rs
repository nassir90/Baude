//! The Artifacts page (schema/ui/Artifacts.panel.json): every Claude artifact and ChatGPT Site published (the Artifact
//! tool's calls, Codex's Sites calls) or linked (their addresses in replies, Claude Desktop's frame-link records) in the
//! chat, newest first; a new version of one replaces its row where it is (register_artifact, update_artifact,
//! artifact_from_tool).

use std::{collections::HashMap, ops::Range, sync::OnceLock};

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
    /// Its row's title: its own, else "Artifact" ("ChatGPT Site" for one).
    pub fn title(&self) -> String {
        self.title
            .clone()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| {
                if is_site(&self.url) {
                    unnamed(&self.url)
                } else {
                    say("artifacts.untitled", &[])
                }
            })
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

fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"https://(?:claude\.ai/(?:code/)?artifact/[A-Za-z0-9_-]+",
            r"|(?:[a-z0-9-]+\.)+chatgpt(?:-team)?\.site)"
        ))
        .unwrap()
    })
}

/// Whether text may name an artifact's address: a quick look before links reads it.
pub fn may_link(text: &str) -> bool {
    text.contains("claude.ai/") || text.contains(".chatgpt")
}

fn is_site(url: &str) -> bool {
    !url.starts_with("https://claude.ai/")
}

/// The artifacts' addresses in text, and where each is. A Site's is its host's alone, whichever of its pages is linked (a
/// Site is one artifact): where it is takes in the slash that closes its front page's, and no page's name.
pub fn links(text: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
    url_re().find_iter(text).filter_map(|m| {
        let (mut range, rest) = (m.range(), &text[m.end()..]);
        if is_site(m.as_str()) {
            // (another site's address that only starts as a Site's: x.chatgpt.site.example.com, x.chatgpt.site@example.com)
            if !rest.starts_with(['/', '?', '#']) && !ends(rest) {
                return None;
            }
            if rest.strip_prefix('/').is_some_and(ends) {
                range.end += 1;
            }
        }
        Some((range, m.as_str()))
    })
}

/// Whether an address in prose ends before rest: only punctuation left of its word, or something no address goes on with.
fn ends(rest: &str) -> bool {
    rest.chars()
        .find(|c| !".:!?_".contains(*c))
        .is_none_or(|c| !c.is_ascii_alphanumeric() && !"/#-@&=+$%~\\".contains(c))
}

/// The artifact url is the address of, whole: none for a page within a Site.
pub fn address(url: &str) -> Option<&str> {
    links(url).next().filter(|(range, _)| *range == (0..url.len())).map(|(_, found)| found)
}

/// What a link to an artifact whose title isn't known reads as.
pub fn unnamed(url: &str) -> String {
    if is_site(url) {
        say("references.chatgpt_site", &[])
    } else {
        say("references.claude_artifact", &[])
    }
}

/// What a call to Codex's Sites app does (create_site, get_deployment_status…); None for any other tool.
fn site_action(tool: &str) -> Option<&str> {
    tool.strip_prefix("mcp__codex_apps__sites.")
}

/// Whether a tool can publish an artifact: Claude's Artifact, or one of Sites' that deploys or tells how a deployment
/// stands (the last one names the address when it took a while).
pub fn publishes(tool: &str) -> bool {
    match site_action(tool) {
        Some(action) => action.contains("deploy"),
        None => tool.rsplit("__").next() == Some("Artifact"),
    }
}

/// The titles the chat gave the Sites it made, by slug (the first part of their addresses): the call that makes one is
/// the only one that says it, where the host didn't pass on the title Sites answers with ("Site title: ").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiteTitles(HashMap<String, String>);

#[derive(Deserialize)]
struct CreateSiteInput {
    slug: String,
    title: String,
}

impl SiteTitles {
    /// A call the chat made: a Site's title kept if it's one's making.
    pub fn called(&mut self, tool: &str, input: &Value) {
        if site_action(tool) == Some("create_site")
            && let Ok(made) = CreateSiteInput::deserialize(input)
        {
            self.0.insert(made.slug, made.title);
        }
    }

    fn of(&self, url: &str) -> Option<String> {
        let slug = url.strip_prefix("https://")?.split('.').next()?;
        self.0.get(slug).cloned()
    }
}

/// The artifacts of a chat, newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Artifacts {
    /// Newest first.
    pub list: Vec<Artifact>,
    sites: SiteTitles,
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
        let generic = unnamed(&url);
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

    /// The artifact links in a reply, each listed (as "Claude artifact" or "ChatGPT Site" if it's new).
    pub fn linked(&mut self, text: &str) {
        for (_, url) in links(text) {
            if !self.list.iter().any(|a| a.url == url) {
                self.add(Artifact {
                    url: url.to_owned(),
                    title: Some(self.sites.of(url).unwrap_or_else(|| unnamed(url))),
                    ..Artifact::default()
                });
            }
        }
    }

    /// A call the chat made (SiteTitles::called).
    pub fn called(&mut self, tool: &str, input: &Value) {
        self.sites.called(tool, input);
    }

    /// A call and its result (artifact_from_tool): what it published, if it published anything.
    /// `input` is the raw tool-call JSON input (arbitrary JSON per tool).
    pub fn published(&mut self, tool: &str, input: &Value, result: &str) {
        if let Some(info) = Self::publication(tool, input, result, true, &self.sites) {
            self.add(info);
        }
    }

    /// The chat reads only the supplied metadata. File titles are for the background index.
    pub fn publication(tool: &str, input: &Value, result: &str, read_file: bool, sites: &SiteTitles) -> Option<Artifact> {
        if !publishes(tool) {
            return None;
        }
        if site_action(tool).is_some() {
            return Self::site(result, sites);
        }
        let parsed: ArtifactToolInput = serde_json::from_value(input.clone()).unwrap_or_default();
        static PUBLISHED: OnceLock<Regex> = OnceLock::new();
        let caps = PUBLISHED
            .get_or_init(|| Regex::new(&format!(r"Published (\S+) at ({})", url_re().as_str())).unwrap())
            .captures(result);
        let url = caps.as_ref().map(|c| c[2].to_owned()).or_else(|| {
            parsed
                .type_url
                .as_deref()
                .and(links(result).next().map(|(_, url)| url.to_owned()))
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

    /// The Site a Sites call says is up: "Site URL: <address>", its title under it where the host passed it on
    /// (daemon-core's codex.rs). One still being deployed names no address.
    fn site(result: &str, sites: &SiteTitles) -> Option<Artifact> {
        let says = |what: &str| result.lines().find_map(|line| line.strip_prefix(what)).map(str::trim);
        let url = address(says("Site URL: ")?)?;
        Some(Artifact {
            url: url.to_owned(),
            title: says("Site title: ").map(str::to_owned).filter(|t| !t.is_empty()).or_else(|| sites.of(url)),
            ..Artifact::default()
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
            "Artifact",
            &serde_json::from_str::<Value>(r#"{"title": "Ops", "icon": "chart"}"#).unwrap(),
            "Published /tmp/a.html at https://claude.ai/artifact/AAA (Version 1, version id x) Icon: \"chart\".",
        );
        list.linked("see https://claude.ai/artifact/BBB and https://claude.ai/artifact/AAA");
        assert_eq!(list.list.len(), 2);
        assert_eq!(list.list[0].url, "https://claude.ai/artifact/BBB");
        list.published(
            "Artifact",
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

    const DEPLOY: &str = "mcp__codex_apps__sites.save_version_and_deploy_private";
    const STATUS: &str = "mcp__codex_apps__sites.get_deployment_status";
    const GARDEN: &str = "https://garden-planner-12.example-0001.chatgpt.site";

    #[test]
    fn a_site_is_listed_as_an_artifact_is() {
        let none = Value::Null;
        let mut list = Artifacts::default();
        list.called(
            "mcp__codex_apps__sites.create_site",
            &serde_json::json!({"title": "Garden planner", "slug": "garden-planner-12"}),
        );
        // (not up yet: not listed)
        list.published(DEPLOY, &none, "Deployment pending.");
        assert!(list.list.is_empty());
        list.published(STATUS, &none, &format!("Site URL: {GARDEN}"));
        assert_eq!((list.list[0].url.as_str(), list.list[0].title().as_str()), (GARDEN, "Garden planner"));
        // (another beside a Claude artifact, then the first deployed again: in its place)
        list.linked("https://claude.ai/artifact/AAA");
        list.published(DEPLOY, &none, &format!("Site URL: {GARDEN}"));
        list.linked(&format!("[the beds]({GARDEN}/beds.html), or {GARDEN}/."));
        assert_eq!(list.list.iter().map(Artifact::title).collect::<Vec<_>>(), ["Claude artifact", "Garden planner"]);
        // (made in another chat: the title its host passed on; till one's known, what it is)
        let mut later = Artifacts::default();
        later.linked(&format!("See {GARDEN}."));
        assert_eq!(later.list[0].title(), "ChatGPT Site");
        later.published(DEPLOY, &none, &format!("Site URL: {GARDEN}\nSite title: Garden planner"));
        later.published(STATUS, &none, &format!("Site URL: {GARDEN}"));
        assert_eq!((later.list.len(), later.list[0].title().as_str()), (1, "Garden planner"));
        // (only a Sites call that deploys publishes)
        let mut other = Artifacts::default();
        for tool in ["Bash", "mcp__codex_apps__sites.get_site", "mcp__other__sites.deploy_site_version"] {
            other.published(tool, &none, &format!("Site URL: {GARDEN}"));
        }
        assert!(other.list.is_empty());
    }

    #[test]
    fn only_a_sites_own_address_is_one() {
        assert_eq!(address(&format!("{GARDEN}/")), Some(GARDEN));
        for page in ["/beds.html", "/@ana", "/?week=2", "#beds"] {
            let page = format!("{GARDEN}{page}");
            assert_eq!(address(&page), None);
            assert_eq!(links(&page).map(|l| l.1).collect::<Vec<_>>(), [GARDEN]);
        }
        for prose in ["**{}/**", "({}).", "{}で公開", "[{}](x)"] {
            assert_eq!(links(&prose.replace("{}", GARDEN)).map(|l| l.1).collect::<Vec<_>>(), [GARDEN], "{prose}");
        }
        assert_eq!(links("https://a.chatgpt-team.site/x").next().map(|l| l.1), Some("https://a.chatgpt-team.site"));
        for no in [
            "https://chatgpt.site",
            "http://a.chatgpt.site",
            "https://a.chatgpt.site.example.com",
            "https://a.chatgpt.site@example.com",
            "https://a.chatgpt.site:x@example.com",
            "https://a.chatgpt.site:@example.com",
            "https://a.chatgpt.site&x@example.com",
            "https://a.chatgpt.sites",
            "https://example.com/a.chatgpt.site",
        ] {
            assert_eq!(links(no).next(), None, "{no}");
        }
    }
}
