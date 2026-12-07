//! The Glossary dialog (⌘K / Ctrl+K; refpopovers.RefPalette, baudemeta.ref_palette_items): every name Baude knows for
//! the open chat's folder (its host's catalogue: files, branches, Kubernetes objects, workloads, databases, pull
//! requests and issues) and every chat, searched as it's typed with the @ list's search (mentions::Space), each drawn
//! as the @ list draws it (boxed::ListRow), at most LIMIT shown, "<matched> out of <total>" under them; the picked one
//! opened as its link opens it (refpopovers.palette_open).

use serde_json::{Value, json};

use crate::{
    composer::{
        boxed::ListRow,
        mentions::{ChatRef, RefItem, Space, chat_item},
    },
    copy::say,
    state::{AppState, HostItem},
    transcript::Link,
};

/// Rows shown at most (Glossary.dialog: 400).
pub const LIMIT: usize = 400;

/// A name, and what opening it needs: a chat's place, a file's path and line on its host, a pull request's or issue's
/// page, its kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    pub item: RefItem,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub url: Option<String>,
}

/// What opening a name does.
#[derive(Clone, Debug, PartialEq)]
pub enum Opens {
    /// A chat, opened as the sidebar opens it.
    Chat(HostItem),
    /// A file at its line, or a page on GitHub: as its link opens.
    Link(Link),
    /// Anything else, said: "<name>: <kind> on <host>".
    Say(String),
}

impl Name {
    /// One of the catalogue's (lookup.items' dicts).
    pub fn from_catalogue(v: &Value) -> Option<Self> {
        let item = RefItem::from_catalogue(v)?;
        let entry = &v["entry"];
        let url = entry["github"]["url"].as_str().map(str::to_owned);
        // (shown from its host as a file: a file, or a Kubernetes object written in a file there, not one running)
        let first = &entry["sources"][0];
        let manifest = v["kind"] == "k8s"
            && entry["hint"] != "context"
            && !first[0].as_str().unwrap_or("").ends_with(" running")
            && first[1].as_str().is_some_and(|s| !s.is_empty());
        let shown = v["kind"] == "file" || manifest;
        Some(Self {
            item,
            path: v["path"].as_str().filter(|_| shown).map(str::to_owned),
            line: v["line"].as_u64().map(|l| l as u32),
            url,
        })
    }

    /// What opening it does (palette_open): a chat opened; a file shown at its line (this machine's, or the chat's
    /// host's: its link knows which); a pull request or issue's page; anything else said, with where it is.
    pub fn opens(&self, host_name: &str) -> Opens {
        if let Some((host, id)) = &self.item.chat {
            return Opens::Chat(HostItem { host: host.clone(), id: id.clone() });
        }
        if let Some(url) = &self.url {
            return Opens::Link(Link::Web(url.clone()));
        }
        if let Some(path) = &self.path {
            return Opens::Link(Link::File { path: path.clone(), line: self.line });
        }
        let what = if self.item.what.is_empty() { say("common.name", &[]) } else { self.item.what.clone() };
        Opens::Say(format!("{}: {} on {host_name}", self.item.surface, what.to_lowercase()))
    }
}

/// Every host's chats as names (MetaNames' chats): a chat by its title, a Bot by its name; another host's after its
/// host's name. here: the open chat's host's key. disk: this machine's chats on disk (disk::list), the local host's
/// as the sidebar lists them (desktop::sidebar_groups), for a frontend that reads them; none for one that doesn't.
pub fn chats(app: &AppState, disk: &[baude_wire::types::Session], now: f64) -> Vec<Name> {
    let mut out = Vec::new();
    for remote in app.hosts.remotes.values() {
        let host_name = (!remote.mine()).then(|| remote.label().unwrap_or_default().to_owned());
        let home = remote.info.as_ref().and_then(|i| i.home.clone());
        let on_disk = remote
            .is_local()
            .then_some(disk)
            .unwrap_or_default()
            .iter()
            .filter(|chat| !remote.chats.iter().any(|listed| listed.id == chat.id));
        for s in remote
            .chats
            .iter()
            .chain(on_disk)
            .filter(|s| s.archived != Some(true) && s.draft != Some(true))
        {
            let Some(title) = crate::ask_card::chat_name(s) else { continue };
            let folder = s.cwd.clone().flatten().map(|f| match &home {
                Some(h) if f.starts_with(h.as_str()) => format!("~{}", &f[h.len()..]),
                _ => f,
            });
            let at = crate::desktop::last_used(s);
            let item = chat_item(
                &ChatRef {
                    host: &remote.key,
                    host_name: host_name.as_deref(),
                    id: &s.id,
                    title: &title,
                    bot: s.bot.clone().flatten().is_some(),
                    folder,
                    at,
                },
                now,
            );
            out.push(Name { item, path: None, line: None, url: None });
        }
    }
    out
}

/// The dialog's state: the names, what's typed, what's shown, which is picked.
#[derive(Default)]
pub struct Glossary {
    names: Vec<Name>,
    space: Space,
    /// The shown rows' names (indices into names).
    shown: Vec<usize>,
    pub query: String,
    pub picked: Option<usize>,
    pub matched: usize,
    /// More of the catalogue is coming (the working dots).
    pub busy: bool,
}

impl Glossary {
    /// The names (chats, then the folder's catalogue), the open chat's host (its names before other hosts' chats).
    pub fn new(names: Vec<Name>, host: Option<String>, busy: bool, now: f64) -> Self {
        let space = Space::new(names.iter().map(|n| n.item.clone()).collect(), host, busy);
        let mut g = Self { names, space, busy, ..Self::default() };
        g.search("", now);
        g
    }

    /// The names again (the catalogue's come in), what's typed and picked kept.
    pub fn refill(&mut self, names: Vec<Name>, busy: bool, now: f64) {
        let host = self.space.host.clone();
        let picked = self.picked_name().map(|n| n.item.surface.clone());
        self.space = Space::new(names.iter().map(|n| n.item.clone()).collect(), host, busy);
        self.names = names;
        self.busy = busy;
        let q = self.query.clone();
        self.search(&q, now);
        if let Some(p) = picked
            && let Some(i) = self.shown.iter().position(|&n| self.names[n].item.surface == p)
        {
            self.picked = Some(i);
        }
    }

    /// What's typed: every word must match, in any order, best first (nothing typed: the latest touched first).
    pub fn search(&mut self, q: &str, now: f64) {
        self.query = q.to_owned();
        let (found, matched) = self.space.search(q, LIMIT, now);
        // (each found item's place in the space's items, which are names' in order)
        let base = self.space.items().as_ptr() as usize;
        let size = std::mem::size_of::<RefItem>().max(1);
        self.shown = found.iter().map(|it| (*it as *const RefItem as usize - base) / size).collect();
        self.matched = matched;
        self.picked = (!self.shown.is_empty()).then_some(0);
    }

    /// The rows shown, as the @ list draws them, what's typed lit.
    pub fn rows(&self) -> Vec<ListRow> {
        let words: Vec<String> = self.query.split_whitespace().map(str::to_owned).collect();
        self.shown
            .iter()
            .map(|&i| {
                let it = &self.names[i].item;
                ListRow {
                    icon: Some(it.icon.clone()).filter(|i| !i.is_empty()),
                    name: it.name().to_owned(),
                    about: it.summary.clone(),
                    tip: it.tip.clone(),
                    faint: it.faint,
                    words: words.clone(),
                    chat: it.chat.clone(),
                    bot: it.bot,
                }
            })
            .collect()
    }

    /// A shown row's name.
    pub fn name(&self, row: usize) -> Option<&Name> {
        self.shown.get(row).map(|&i| &self.names[i])
    }

    pub fn picked_name(&self) -> Option<&Name> {
        self.picked.and_then(|r| self.name(r))
    }

    /// The pick moved (Down/Up: 1; Page Down/Page Up: 10), stopping at either end.
    pub fn step(&mut self, by: i32) {
        if self.shown.is_empty() {
            return;
        }
        let at = self.picked.map_or(0, |p| p as i32 + by);
        self.picked = Some(at.clamp(0, self.shown.len() as i32 - 1) as usize);
    }

    /// Its foot: "<matched> out of <total>".
    pub fn count(&self) -> String {
        say("glossary.count", &[("matched", self.matched.into()), ("total", self.names.len().into())])
    }
}

/// The open chat's folder's catalogue from its host (catalogue): its names, and whether more are coming (asked again
/// meanwhile, so the list fills in).
pub async fn catalogue(client: &crate::connection::Client, cwd: &str) -> Result<(Vec<Name>, bool), crate::connection::Error> {
    let mut replies = client.request(json!({"op": "catalogue", "cwd": cwd, "wait": false})).await?;
    let reply = replies.recv().await?;
    if reply["op"] == "error" {
        return Err(crate::connection::Error::Protocol(reply["error"].as_str().unwrap_or_default().to_owned()));
    }
    let names = reply["items"].as_array().into_iter().flatten().filter_map(Name::from_catalogue).collect();
    Ok((names, reply["busy"] == true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, path: &str) -> Name {
        Name::from_catalogue(&json!({"surface": name, "what": "File", "summary": "src", "icon": "file", "kind": "file",
            "path": path, "line": 4}))
        .unwrap()
    }

    #[test]
    fn every_word_matches_and_the_pick_opens_its_link() {
        let names = vec![file("app.py", "/p/src/app.py"), file("settings.py", "/p/src/settings.py"),
                         file("app_settings.json", "/p/app_settings.json")];
        let mut g = Glossary::new(names, None, false, 1.0e9);
        assert_eq!(g.matched, 3);
        g.search("settings app", 1.0e9);
        assert_eq!(g.rows().iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["app_settings.json"]);
        assert_eq!(g.count(), say("glossary.count", &[("matched", 1.into()), ("total", 3.into())]));
        assert_eq!(
            g.picked_name().unwrap().opens("fixture-host"),
            Opens::Link(Link::File { path: "/p/app_settings.json".into(), line: Some(4) })
        );
        g.search("py", 1.0e9);
        g.step(10);
        assert_eq!(g.picked, Some(1));
        g.step(-10);
        assert_eq!(g.picked, Some(0));
    }

    #[test]
    fn only_files_and_written_objects_open_as_files() {
        let name = |v: Value| Name::from_catalogue(&v).unwrap().opens("fixture-host");
        let file = json!({"surface": "queue.py", "kind": "file", "what": "File", "path": "/p/svc/queue.py", "line": 4});
        assert_eq!(name(file), Opens::Link(Link::File { path: "/p/svc/queue.py".into(), line: Some(4) }));
        let written = json!({"surface": "web", "kind": "k8s", "what": "Deployment", "path": "/p/k8s/web.yaml",
                             "entry": {"sources": [["k8s/web.yaml", "/p/k8s/web.yaml"]]}});
        assert!(matches!(name(written), Opens::Link(Link::File { .. })));
        let running = json!({"surface": "web", "kind": "k8s", "what": "Deployment", "path": "/p/k8s/web.yaml",
                             "entry": {"sources": [["prod running", "/p/k8s/web.yaml"]]}});
        assert_eq!(name(running), Opens::Say("web: deployment on fixture-host".into()));
        let symbol = json!({"surface": "claim", "kind": "symbol", "what": "Function", "path": "/p/svc/queue.py"});
        assert_eq!(name(symbol), Opens::Say("claim: function on fixture-host".into()));
    }

}
