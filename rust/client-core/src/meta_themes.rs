//! Meta's theme tools: one made, or installed from this machine (its host checks and keeps it, for every app), and one
//! shown in the app's windows for a look, Settings left as it is.

use std::{collections::BTreeMap, io::Read, path::Path};

use baude_mcp::server::ToolResult;
use baude_wire::types as wire;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    copy::say,
    meta::{Env, Journal, error, text},
    network::Network,
    state::Settings,
};

pub const TOOLS: [&str; 3] = ["create_theme", "install_theme", "preview_theme"];

/// The most of a theme's CSS or tokens, as the host takes them.
const FILE_MOST: u64 = 256 * 1024;

/// A tokens.json: the design tokens' own format, any JSON in the schema, passed on for the host to check.
type Tokens = BTreeMap<String, Value>;

/// The tools' arguments, as Meta gave them.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Args {
    name: String,
    css: Option<String>,
    tokens: Option<Tokens>,
    path: String,
}

/// A theme's files.
#[derive(Clone, Debug, Default, PartialEq)]
struct Files {
    css: Option<String>,
    tokens: Option<Tokens>,
}

impl Files {
    /// These, and of what they leave out, was's.
    fn over(&self, was: &Self) -> Self {
        Self { css: self.css.clone().or_else(|| was.css.clone()), tokens: self.tokens.clone().or_else(|| was.tokens.clone()) }
    }
}

impl From<wire::ThemeFiles> for Files {
    fn from(files: wire::ThemeFiles) -> Self {
        Self { css: files.css.flatten(), tokens: files.tokens.flatten() }
    }
}

/// A theme saved: its files before (None: it's new) and after, on the host that keeps it.
#[derive(Clone, Debug)]
pub(crate) struct Saved {
    host: String,
    name: String,
    before: Option<Files>,
    after: Files,
    /// What undoing or redoing it leaves (None: no such theme).
    left: Option<Files>,
}

impl Saved {
    pub(crate) fn same(&self, other: &Self) -> bool {
        (&self.host, &self.name) == (&other.host, &other.name)
    }

    /// What's left, of every save of this theme, oldest first, each with whether it stands.
    pub(crate) fn settle(&mut self, saves: &[(bool, &Self)]) {
        self.left = match saves.iter().rev().find(|(stands, _)| *stands) {
            Some((_, last)) => Some(last.after.clone()),
            None => saves.first().and_then(|(_, first)| first.before.clone()),
        };
    }
}

fn save_msg(name: &str, files: &Files) -> wire::ThemeSave {
    wire::ThemeSave {
        op: wire::ThemeSaveOp::Value,
        req: None,
        trace: None,
        name: name.to_owned(),
        css: Some(files.css.clone()),
        tokens: Some(files.tokens.clone()),
    }
}

/// This machine's host, which keeps the themes the apps here draw.
fn here(network: &Network) -> Result<String, String> {
    network
        .read(|app| app.hosts.remotes.iter().find(|(_, r)| r.mine() && r.alive()).map(|(host, _)| host.clone()))
        .ok_or_else(away)
}

fn away() -> String {
    say("meta_prompt.host_away", &[("host", say("senders.local", &[]).into())])
}

async fn listed(network: &Network, host: &str) -> Result<Vec<wire::Theme>, String> {
    let client = network.client(host).ok_or_else(away)?;
    let reply: wire::ThemesReply = client.call(&crate::host_ask::themes_msg()).await.map_err(|e| e.to_string())?;
    Ok(reply.themes.unwrap_or_default())
}

async fn save(network: &Network, host: &str, name: &str, files: &Files) -> Result<wire::ThemeSaved, String> {
    let client = network.client(host).ok_or_else(away)?;
    client.call(&save_msg(name, files)).await.map_err(|e| e.to_string())
}

/// One of these tools, run.
pub(crate) async fn call(journal: &Journal, env: &dyn Env, network: &Network, settings: &Settings, key: Option<String>, tool: &str, a: Args) -> ToolResult {
    let done = match tool {
        "preview_theme" => preview(journal, env, network, settings, key, a.name.trim()).await,
        "install_theme" => match from_disk(&a.path, &a.name).await {
            Ok((name, files)) => keep(journal, env, network, key, name, files, false).await,
            Err(e) => Err(e),
        },
        _ => keep(journal, env, network, key, a.name.trim().to_owned(), Files { css: a.css, tokens: a.tokens }, true).await,
    };
    done.map_or_else(error, text)
}

/// A theme saved on this machine's host. rest: what isn't given of the theme's that name has (its CSS, its tokens) kept.
async fn keep(journal: &Journal, env: &dyn Env, network: &Network, key: Option<String>, name: String, mut files: Files, rest: bool) -> Result<String, String> {
    let host = here(network)?;
    let mut reply = save(network, &host, &name, &files).await?;
    let before = reply.before.flatten().map(Files::from);
    if rest && let Some(was) = &before {
        // (the host says what it had as it's saved over: put with what's given)
        let whole = files.over(was);
        if whole != files {
            files = whole;
            reply = save(network, &host, &name, &files).await?;
        }
    }
    env.theme_written(&name);
    let label = say("meta_actions.theme_saved", &[("name", name.as_str().into())]);
    let css = files.css.is_some();
    let id = journal.saved_theme(key, label, Saved { host, name: name.clone(), before, after: files, left: None });
    let theme = reply.theme.unwrap_or_default();
    let count = |colours: &Option<BTreeMap<String, String>>| colours.as_ref().map_or(0, BTreeMap::len);
    Ok(format!(
        "{id}: saved the theme {name}: {} of Baude's colours changed in light, {} in dark{}. preview_theme shows it.",
        count(&theme.light),
        count(&theme.dark),
        if css { ", and its CSS" } else { "" }
    ))
}

async fn preview(journal: &Journal, env: &dyn Env, network: &Network, settings: &Settings, key: Option<String>, name: &str) -> Result<String, String> {
    let name = (!name.is_empty()).then_some(name);
    if let Some(name) = name {
        let names: Vec<String> = listed(network, &here(network)?).await?.into_iter().map(|t| t.name).collect();
        if !names.iter().any(|n| n == name) {
            return Err(format!("There's no theme {name}: they're {}.", names.join(", ")));
        }
    }
    let after = name.map(str::to_owned);
    let before = env.previewed();
    env.preview_theme(after.as_deref())?;
    env.show("setting:theme", &[]);
    let kept = crate::prefs::theme_label(settings.theme.as_deref().unwrap_or_default());
    let shown = after.clone().unwrap_or_else(|| kept.clone());
    if before == after {
        return Ok(format!("Showing {shown} already; Settings has {kept}."));
    }
    let id = journal.showed_theme(key, say("meta_actions.theme_previewed", &[("name", shown.as_str().into())]), before, after);
    Ok(format!("{id}: showing {shown}; Settings still has {kept}. The Theme row under your reply opens Settings, where the user picks it to keep it."))
}

/// A theme's files as an undo or a redo of saving it leaves them (Journal::settled): saved, or the theme taken away.
pub(crate) async fn put_back(env: &dyn Env, network: &Network, saved: &Saved) -> Result<(), String> {
    match &saved.left {
        Some(files) => drop(save(network, &saved.host, &saved.name, files).await?),
        None => {
            let client = network.client(&saved.host).ok_or_else(away)?;
            let msg = wire::ThemeRemove { op: wire::ThemeRemoveOp::Value, req: None, trace: None, name: saved.name.clone() };
            let _: wire::ThemeRemoved = client.call(&msg).await.map_err(|e| e.to_string())?;
        }
    }
    env.theme_written(&saved.name);
    Ok(())
}

/// A theme's folder's files, or a .css file, off the disk (which may be slow, or gone: on a thread of its own), and
/// the name it's listed by.
async fn from_disk(path: &str, name: &str) -> Result<(String, Files), String> {
    let (path, name) = (crate::terminal::link::expand_home(path.trim()), name.trim().to_owned());
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || tx.send(read_theme(Path::new(&path), &name)));
    rx.await.map_err(|e| e.to_string())?
}

fn read_theme(path: &Path, name: &str) -> Result<(String, Files), String> {
    let lone = path.extension().is_some_and(|e| e == "css");
    let named = if lone { path.file_stem() } else { path.file_name() };
    let name = if name.is_empty() { named.unwrap_or_default().to_string_lossy().into_owned() } else { name.to_owned() };
    let files = if path.is_dir() {
        let tokens = read(&path.join("tokens.json"))?
            .map(|t| serde_json::from_str(&t).map_err(|e| format!("tokens.json isn't a JSON object: {e}")))
            .transpose()?;
        Files { css: read(&path.join("theme.css"))?, tokens }
    } else {
        Files { css: if lone { read(path)? } else { None }, tokens: None }
    };
    if files == Files::default() {
        return Err(format!("{}: a theme is a folder with a theme.css, a tokens.json or both, or a .css file.", path.display()));
    }
    Ok((name, files))
}

/// A file's text (None: it isn't there). Looked at before it's opened: a pipe or a device would hold the read for good.
fn read(path: &Path) -> Result<Option<String>, String> {
    let said = |e: std::io::Error| format!("{}: {e}", path.display());
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(said(e)),
    };
    if !meta.is_file() {
        return Err(format!("{} isn't a file.", path.display()));
    }
    let mut text = String::new();
    std::fs::File::open(path).and_then(|f| f.take(FILE_MOST + 1).read_to_string(&mut text)).map_err(said)?;
    if text.len() as u64 > FILE_MOST {
        return Err(format!("{} is over {} KB.", path.display(), FILE_MOST / 1024));
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_tools_are_listed() {
        let listed: Vec<String> = crate::meta::tools().into_iter().map(|t| t.name).collect();
        assert!(TOOLS.iter().all(|tool| listed.iter().any(|n| n == tool)));
    }

    #[test]
    fn a_theme_is_read_from_a_folder_or_a_css_file() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Sepia");
        std::fs::create_dir(&dir).unwrap();
        assert!(read_theme(&dir, "").unwrap_err().contains("a theme is a folder"));
        std::fs::write(dir.join("tokens.json"), "[]").unwrap();
        assert!(read_theme(&dir, "").unwrap_err().starts_with("tokens.json isn't a JSON object"));
        std::fs::write(dir.join("tokens.json"), r#"{"sets": {}}"#).unwrap();
        std::fs::write(dir.join("theme.css"), "a {}").unwrap();
        let (name, files) = read_theme(&dir, "").unwrap();
        assert_eq!((name.as_str(), files.css.as_deref(), files.tokens.unwrap().len()), ("Sepia", Some("a {}"), 1));
        let (name, files) = read_theme(&dir.join("theme.css"), "Mine").unwrap();
        assert_eq!((name.as_str(), files.css.as_deref(), files.tokens), ("Mine", Some("a {}"), None));
        // (not a theme's file, too big a one, and one that isn't there)
        assert!(read_theme(&dir.join("tokens.json"), "").is_err());
        std::fs::write(dir.join("theme.css"), "x".repeat(FILE_MOST as usize + 1)).unwrap();
        assert!(read_theme(&dir, "").unwrap_err().ends_with("is over 256 KB."));
        assert!(read_theme(&root.path().join("gone.css"), "").is_err());
    }

    #[test]
    fn whats_left_is_the_last_save_standing() {
        let css = |text: &str| Files { css: Some(text.into()), tokens: None };
        let made = |before: Option<Files>, after| Saved { host: "here".into(), name: "Sepia".into(), before, after, left: None };
        let (first, second) = (made(None, css("one")), made(Some(css("one")), css("two")));
        let left = |stands: [bool; 2]| {
            let mut undone = first.clone();
            undone.settle(&[(stands[0], &first), (stands[1], &second)]);
            undone.left
        };
        assert_eq!(left([false, true]), Some(css("two")));
        assert_eq!(left([true, false]), Some(css("one")));
        assert_eq!(left([false, false]), None);
        let coloured = Files { css: None, tokens: Some(Tokens::new()) };
        assert_eq!(coloured.over(&css("one")), Files { css: Some("one".into()), tokens: Some(Tokens::new()) });
        assert_eq!(css("two").over(&css("one")), css("two"));
    }

    #[test]
    fn what_was_there_before_is_what_undo_saves() {
        let before = wire::ThemeFiles { css: Some(None), tokens: Some(Some(Tokens::new())) };
        let msg = serde_json::to_value(save_msg("Sepia", &before.into())).unwrap();
        assert_eq!(msg, serde_json::json!({"op": "theme_save", "name": "Sepia", "css": null, "tokens": {}}));
    }
}
