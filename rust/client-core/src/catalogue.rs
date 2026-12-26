//! A folder's names as its host lists them (the wire's catalogue: its files, branches, pull requests and issues, what
//! runs in its clusters, its databases' tables): what @, ⌘K and Signal show.

use std::collections::BTreeMap;

use baude_wire::types::{Catalogue, CatalogueOp, CatalogueReply};
use serde::{Deserialize, Serialize};
// Wire schema-open `item` map decoded into RawCatalogueItem.
use serde_json::Value;

/// A GitHub pull request or issue attached to a commit/branch/pr ref.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RefPr {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<bool>,
}

/// A name the catalogue has: what it's looked up as, and where it's known from (its first source).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub kind: String,
    pub hint: Option<String>,
    pub sources: Vec<(String, String)>,
    pub path: Option<String>,
    pub line: Option<i64>,
    pub github: Option<RefPr>,
    /// Its logo and its dim line, as its host says them (a file's folder; never its kind: the logo says it).
    pub icon: Option<String>,
    pub summary: String,
    /// When it last changed (seconds since 1970), where its host knows.
    pub at: Option<f64>,
}

/// A name as a host's catalogue lists it: one its glossary had looked up (saved), or one only found there.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub surface: String,
    pub canonical: String,
    pub saved: bool,
    pub entry: Entry,
}

#[derive(Default, Deserialize)]
struct RawCatalogueItem {
    surface: Option<String>,
    canonical: Option<String>,
    icon: Option<String>,
    what: Option<String>,
    summary: Option<String>,
    kind: Option<String>,
    path: Option<String>,
    line: Option<i64>,
    entry: Option<RawCatalogueEntry>,
}

#[derive(Default, Deserialize)]
struct RawCatalogueEntry {
    kind: Option<String>,
    hint: Option<String>,
    #[serde(default)]
    sources: Vec<Vec<String>>,
    at: Option<f64>,
    github: Option<RefPr>,
}

/// What asks a host for a folder's names: those it has now, or (wait) once it has them all, or has waited a while.
pub fn catalogue_request(folder: &str, wait: bool) -> Catalogue {
    Catalogue { op: CatalogueOp::Value, req: None, trace: None, cwd: Some(folder.to_owned()), wait: wait.then_some(true) }
}

/// A catalogue reply's names as their host lists them, the glossary's own first.
pub fn catalogue_listed(reply: CatalogueReply) -> Vec<Listed> {
    // Wire schema `CatalogueReply.items` holds open JSON objects (`BTreeMap<String, Value>`).
    let read = |raw: BTreeMap<String, Value>| serde_json::from_value::<RawCatalogueItem>(Value::Object(raw.into_iter().collect())).ok();
    reply.items.unwrap_or_default().into_iter().filter_map(|raw| {
        let it = read(raw.into_iter().collect())?;
        let surface = it.surface.filter(|s| !s.is_empty())?;
        let saved = it.entry.is_none();
        let e = it.entry.unwrap_or_default();
        let mut sources: Vec<(String, String)> = e.sources.into_iter().filter_map(|s| {
            let mut s = s.into_iter();
            Some((s.next()?, s.next().unwrap_or_default()))
        }).collect();
        if sources.is_empty() {
            sources.extend(it.what.map(|what| (what, String::new())));
        }
        let updated = || e.github.as_ref()?.updated.as_deref()?.parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond() as f64 / 1000.);
        Some(Listed {
            canonical: it.canonical.unwrap_or_default(),
            saved,
            entry: Entry {
                kind: e.kind.or(it.kind).unwrap_or_else(|| "symbol".into()),
                hint: e.hint,
                sources,
                path: it.path,
                line: it.line,
                at: e.at.or_else(updated),
                github: e.github,
                icon: it.icon,
                summary: it.summary.unwrap_or_default(),
            },
            surface,
        })
    }).collect()
}

/// A catalogue reply's names by name, those its glossary had left out (the glossary's read here itself): each one's
/// kind and where it's known from. Signal's catalogue, and Record's # list (the folder's issues and pull requests).
pub fn catalogue_entries(reply: CatalogueReply) -> BTreeMap<String, Entry> {
    catalogue_listed(reply).into_iter().filter(|l| !l.saved).map(|l| (l.surface, l.entry)).collect()
}
