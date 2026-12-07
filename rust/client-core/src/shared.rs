//! The Shared notebook (shareddocs.py, baudelib/shared.py): the docs every agent on every host is told of, no chat's
//! or Bot's, read through bot_docs on session "shared" of the host that keeps it (this machine's if its own has pages,
//! else the first host's that has; none has: this machine's). Its pages as a Bot's Memory page lists a Bot's
//! (botmemory.doc_pages). Read here; written through the Memory page (#595's editor) once it's there.

use std::{collections::BTreeSet, time::Duration};

use serde_json::{Value, json};

use crate::{connection::Client, feedback::ask};

/// What bot_docs is asked for it by, in place of a Bot's session.
pub const SESSION: &str = "shared";
/// Its name, as Record and Baude list it.
pub const NOTEBOOK: &str = "Shared";
pub const HOME: &str = "Home";
const WAIT: Duration = Duration::from_secs(20);

/// One of a docs listing's entries.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub directory: bool,
}

fn entries(reply: &Value) -> Vec<Entry> {
    reply["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            Some(Entry { path: e["path"].as_str()?.to_owned(), directory: e["directory"].as_bool().unwrap_or(false) })
        })
        .collect()
}

/// Has a notebook anything in it: a page besides Home, or Home with words in it (shared.has_pages).
pub fn has_pages(entries: &[Entry], home: &str) -> bool {
    entries.iter().any(|e| !e.directory && e.path.ends_with(".md") && e.path != "Home.md") || !home.trim().is_empty()
}

/// The pages a listing has (botmemory.doc_pages): each .md file's and each folder's, their parents too, sorted as
/// Record's are ("Work:Plans" for Work/Plans.md).
pub fn pages(entries: &[Entry]) -> Vec<String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for e in entries {
        let name = if e.directory {
            Some(e.path.replace('/', ":"))
        } else {
            e.path.strip_suffix(".md").map(|p| p.replace('/', ":"))
        };
        if let Some(mut n) = name {
            names.insert(n.clone());
            while let Some((parent, _)) = n.rsplit_once(':') {
                n = parent.to_owned();
                names.insert(n.clone());
            }
        }
    }
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort_by_key(|n| n.split(':').map(str::to_lowercase).collect::<Vec<_>>());
    names
}

/// A page's file in docs/ (Work:Plans: Work/Plans.md).
pub fn page_path(page: &str) -> String {
    format!("{}.md", page.replace(':', "/"))
}

async fn list(client: &Client) -> Result<Vec<Entry>, String> {
    ask(client, json!({"op": "bot_docs", "session": SESSION, "action": "list"}), WAIT).await.map(|r| entries(&r))
}

/// A page's words (empty: a folder with nothing written, or Home not written yet).
pub async fn read(client: &Client, page: &str) -> Result<String, String> {
    let asked = json!({"op": "bot_docs", "session": SESSION, "action": "read", "path": page_path(page)});
    match ask(client, asked, WAIT).await {
        Ok(reply) => Ok(reply["text"].as_str().unwrap_or("").to_owned()),
        Err(e) if e.contains("no such") || e.contains("not found") || e.contains("No such") => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// The notebook as the host that keeps it lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notebook {
    /// The host it's read from (its key).
    pub host: String,
    pub pages: Vec<String>,
}

/// Which host keeps it, and its pages: hosts in order (this machine's first); the first with pages, else the first.
pub async fn keeper(hosts: Vec<(String, Client)>) -> Option<Notebook> {
    let mut first = None;
    for (key, client) in hosts {
        let Ok(listed) = list(&client).await else { continue };
        let home = read(&client, HOME).await.unwrap_or_default();
        let notebook = Notebook { host: key, pages: pages(&listed) };
        if has_pages(&listed, &home) {
            return Some(notebook);
        }
        first.get_or_insert(notebook);
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_pages() {
        let e = |p: &str, d: bool| Entry { path: p.into(), directory: d };
        let listed = [e("Home.md", false), e("work", true), e("work/Plans.md", false), e("a/b/C.md", false)];
        assert_eq!(pages(&listed), ["a", "a:b", "a:b:C", "Home", "work", "work:Plans"]);
        assert!(has_pages(&listed, ""));
        assert!(!has_pages(&[e("Home.md", false)], " "));
        assert_eq!(page_path("work:Plans"), "work/Plans.md");
    }
}
