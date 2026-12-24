//! What Signal asks the chat's host (the Python host, over the wire, as the phone and other heads do): the running
//! databases' tables and columns (databases: signalrefs.db_named, db_locate, db_prefetch), and the name catalogue
//! (catalogue: lookup.items, what @ and ⌘K list: the folder's files, branches, Kubernetes objects, your contexts,
//! the workloads running in your clusters, the databases' tables, the GitHub pull requests and issues). Asked from
//! Signal's worker (blocking on the frontend's runtime), kept a while (CATALOGUE_TTL).

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use baude_wire::types::{
    Catalogue, CatalogueOp, CatalogueReply, Databases, DatabasesOp, DatabasesReply, DatabasesWhat,
};
use serde::Deserialize;
// Signal schema-open `item` map decoded into RawCatalogueItem.
use serde_json::Value;

use super::{
    Signal,
    refs::{Ref, RefDb, RefPr},
};
use crate::connection::Client;

/// How long what's running is kept before it's asked again (lookup.CATALOGUE_TTL).
pub const TTL: Duration = Duration::from_secs(120);

/// The host a Signal asks: its connection, and the runtime that drives it.
#[derive(Clone)]
pub struct Host {
    pub client: Client,
    pub runtime: tokio::runtime::Handle,
}

/// A table (or collection) of a running database.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub container: String,
    pub engine: String,
    pub database: String,
    pub schema: String,
    pub name: String,
    pub columns: Vec<String>,
}

impl Table {
    /// "Postgres" or "ArangoDB".
    pub fn engine_name(&self) -> &'static str {
        if self.engine == "arango" {
            "ArangoDB"
        } else {
            "Postgres"
        }
    }
}

/// A name the catalogue has: what it's looked up as, and where it's known from (its first source).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub kind: String,
    pub hint: Option<String>,
    pub sources: Vec<(String, String)>,
    pub path: Option<String>,
    pub github: Option<RefPr>,
}

#[derive(Default, Deserialize)]
struct RawCatalogueItem {
    surface: Option<String>,
    path: Option<String>,
    entry: Option<RawCatalogueEntry>,
}

#[derive(Default, Deserialize)]
struct RawCatalogueEntry {
    kind: Option<String>,
    hint: Option<String>,
    #[serde(default)]
    sources: Vec<Vec<String>>,
    github: Option<RefPr>,
}

#[derive(Default)]
pub struct Live {
    pub databases: Option<(Instant, Vec<Table>, Vec<(String, String, String)>)>,
    pub catalogue: Option<(Instant, BTreeMap<String, Entry>)>,
}

impl Signal {
    /// The host this Signal's chats run on: what it asks about databases and the catalogue (the frontend sets it as a
    /// chat opens).
    pub fn set_host(&self, host: Option<Host>) {
        *self.host.lock().unwrap() = host;
    }

    fn ask_wire<Q: baude_wire::Message + Sync, R: baude_wire::Message + Send>(
        &self,
        request: &Q,
    ) -> Option<R> {
        let host = self.host.lock().unwrap().clone()?;
        let client = host.client.clone();
        // (on Signal's worker, never the main loop: the reply waited for, a while at most)
        std::thread::scope(|s| {
            s.spawn(|| {
                host.runtime.block_on(async move {
                    tokio::time::timeout(Duration::from_secs(30), client.call::<Q, R>(request))
                        .await
                        .ok()?
                        .ok()
                })
            })
            .join()
            .ok()
            .flatten()
        })
    }

    /// The running databases' tables and their columns, and the databases with no table asked of them: (container,
    /// engine, database). Asked again after TTL.
    pub fn databases(&self) -> (Vec<Table>, Vec<(String, String, String)>) {
        if let Some((at, tables, dbs)) = &self.live.lock().unwrap().databases
            && at.elapsed() < TTL
        {
            return (tables.clone(), dbs.clone());
        }
        // An offline lookup is not evidence that the host has no tables.
        if self.host.lock().unwrap().is_none() {
            return (Vec::new(), Vec::new());
        }
        let mut tables = Vec::new();
        let mut dbs = Vec::new();
        let servers_req = Databases {
            op: DatabasesOp::Value,
            req: None,
            trace: None,
            what: Some(DatabasesWhat::Servers),
            container: None,
            database: None,
            schema: None,
            table: None,
            sql: None,
        };
        if let Some(servers) = self
            .ask_wire::<Databases, DatabasesReply>(&servers_req)
            .filter(|r| r.error.is_none())
        {
            let engines: BTreeMap<String, String> = servers
                .servers
                .unwrap_or_default()
                .into_iter()
                .map(|s| (s.container, s.engine.unwrap_or_else(|| "postgres".into())))
                .collect();
            for (container, names) in servers.databases.unwrap_or_default() {
                let engine = engines
                    .get(&container)
                    .cloned()
                    .unwrap_or_else(|| "postgres".into());
                for database in names {
                    dbs.push((container.clone(), engine.clone(), database.clone()));
                    let schema_req = Databases {
                        op: DatabasesOp::Value,
                        req: None,
                        trace: None,
                        what: Some(DatabasesWhat::Schema),
                        container: Some(container.clone()),
                        database: Some(database.clone()),
                        schema: None,
                        table: None,
                        sql: None,
                    };
                    let Some(schema) = self
                        .ask_wire::<Databases, DatabasesReply>(&schema_req)
                        .filter(|r| r.error.is_none())
                    else {
                        continue;
                    };
                    for t in schema.tables.unwrap_or_default() {
                        tables.push(Table {
                            container: container.clone(),
                            engine: engine.clone(),
                            database: database.clone(),
                            schema: t.schema,
                            name: t.name,
                            columns: t
                                .columns
                                .unwrap_or_default()
                                .into_iter()
                                .map(|c| c.name)
                                .collect(),
                        });
                    }
                }
            }
        }
        self.live.lock().unwrap().databases = Some((Instant::now(), tables.clone(), dbs.clone()));
        (tables, dbs)
    }

    /// Where the running databases have a name written in a reply (db_named): a table or collection of that name (or
    /// an entity's e_<name>, a relation's r_<name>), else a database of that name: [(table, if it's one)], or none.
    pub fn db_named(&self, surface: &str) -> Vec<(Option<Table>, (String, String, String))> {
        let (tables, dbs) = self.databases();
        for name in [
            surface.to_owned(),
            format!("e_{surface}"),
            format!("r_{surface}"),
        ] {
            let hits: Vec<_> = tables
                .iter()
                .filter(|t| t.name == name)
                .map(|t| {
                    (
                        Some(t.clone()),
                        (t.container.clone(), t.engine.clone(), t.database.clone()),
                    )
                })
                .collect();
            if !hits.is_empty() {
                return hits;
            }
        }
        dbs.into_iter()
            .filter(|d| d.2 == surface)
            .map(|d| (None, d))
            .collect()
    }

    /// The running database table a click on a table or column would open (db_locate): (table, the column if one's
    /// asked for). Looked up now (the hover's prefetch fills it ahead).
    pub fn locate_db(
        &self,
        table: Option<&str>,
        column: Option<&str>,
    ) -> Option<(Table, Option<String>)> {
        let (tables, _) = self.databases();
        if let Some(t) = table
            && let Some(hit) = tables
                .iter()
                .find(|x| x.name == t || x.name == format!("e_{t}"))
        {
            return Some((hit.clone(), column.map(str::to_owned)));
        }
        let column = column?;
        tables
            .iter()
            .find(|x| x.columns.iter().any(|c| c == column))
            .map(|t| (t.clone(), Some(column.to_owned())))
    }

    /// A table or column hovered: its running database looked for now, so a click opens it at once (db_prefetch).
    pub fn prefetch_db(self: &std::sync::Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            me.databases();
        });
    }

    /// A Ref for a name no code defines that a running database has (_live_db_name): its table or collection, or its
    /// database. Clicked, it opens the database's diagram.
    pub fn live_db_name(&self, surface: &str) -> Option<Ref> {
        let hits = self.db_named(surface);
        let (table, (container, engine, database)) = hits.first()?.clone();
        let engine = if engine == "arango" {
            "ArangoDB"
        } else {
            "Postgres"
        };
        let more = if hits.len() > 1 {
            crate::copy::say("lookup.and_more", &[("n", (hits.len() - 1).into())])
        } else {
            String::new()
        };
        let what = match &table {
            Some(t) if engine == "ArangoDB" => crate::copy::say(
                "lookup.collection_in",
                &[
                    ("table", t.name.clone().into()),
                    ("database", database.clone().into()),
                    ("engine", engine.into()),
                    ("container", container.clone().into()),
                ],
            ),
            Some(t) => crate::copy::say(
                "lookup.table_in",
                &[
                    ("table", t.name.clone().into()),
                    ("database", database.clone().into()),
                    ("engine", engine.into()),
                    ("container", container.clone().into()),
                ],
            ),
            None => crate::copy::say(
                "lookup.database_in",
                &[
                    ("database", database.clone().into()),
                    ("engine", engine.into()),
                    ("container", container.clone().into()),
                ],
            ),
        } + &more;
        let mut r = Ref::new(surface, "symbol", "resolved");
        r.canonical = table.as_ref().map_or(database.clone(), |t| t.name.clone());
        r.data.db = Some(RefDb {
            table: table.as_ref().map(|t| t.name.clone()),
            database,
            container,
            engine: engine.into(),
        });
        r.data.note = Some(what);
        Some(r)
    }

    /// The catalogue of the folder (lookup.items, made by the host: Catalogue): its names and where each is known from,
    /// and the running databases' tables. Asked again after TTL.
    pub fn catalogue(&self) -> BTreeMap<String, Entry> {
        if let Some((at, cat)) = &self.live.lock().unwrap().catalogue
            && at.elapsed() < TTL
        {
            return cat.clone();
        }
        let mut cat: BTreeMap<String, Entry> = BTreeMap::new();
        let req = Catalogue {
            op: CatalogueOp::Value,
            req: None,
            trace: None,
            cwd: Some(self.folder.clone()),
            wait: None,
        };
        if let Some(reply) = self
            .ask_wire::<Catalogue, CatalogueReply>(&req)
            .filter(|r| r.error.is_none())
        {
            cat = catalogue_entries(reply);
        }
        for t in self.databases().0 {
            let entry = cat.entry(t.name.clone()).or_insert_with(|| Entry {
                kind: "symbol".into(),
                ..Entry::default()
            });
            let what = if t.engine == "arango" {
                "Database collection"
            } else {
                "Database table"
            };
            if !entry.sources.iter().any(|(w, _)| w == what) {
                entry
                    .sources
                    .push((what.into(), format!("{}, {}", t.database, t.engine)));
            }
        }
        self.live.lock().unwrap().catalogue = Some((Instant::now(), cat.clone()));
        cat
    }

    /// Palette rows from the same cached snapshot used for picking. A running
    /// table needs its database coordinates as well as the catalogue entry.
    pub(crate) fn palette_refs(&self) -> Vec<Ref> {
        let state = self.live.lock().unwrap();
        let Some((_, entries)) = &state.catalogue else { return Vec::new() };
        let tables = state.databases.as_ref().map_or(&[][..], |(_, tables, _)| tables.as_slice());
        let by_name: BTreeMap<_, _> = tables.iter().rev().map(|t| (t.name.as_str(), t)).collect();
        entries.iter().filter_map(|(name, entry)| {
            let table = by_name.get(name.as_str()).map_or(&[][..], |t| std::slice::from_ref(*t));
            (!table.is_empty() || matches!(entry.kind.as_str(), "k8s" | "file" | "branch" | "issue" | "pr"))
                .then(|| catalogue_ref(name, entry, table))
        }).collect()
    }

    /// The catalogue as it was last read (nothing asked: the main loop's).
    pub fn catalogue_now(&self) -> BTreeMap<String, Entry> {
        self.live
            .lock()
            .unwrap()
            .catalogue
            .as_ref()
            .map(|c| c.1.clone())
            .unwrap_or_default()
    }

    /// Where the catalogue knows a name from, when that's more than one kind of source (ref_known_text): "Known as:
    /// Branch · Database table (relay, postgres)".
    pub fn known_as(&self, surface: &str) -> Option<String> {
        let cat = self.catalogue_now();
        let entry = cat.get(surface)?;
        let mut kinds: Vec<&str> = entry.sources.iter().map(|(w, _)| w.as_str()).collect();
        kinds.dedup();
        if kinds.len() < 2 {
            return None;
        }
        Some(
            "Known as: ".to_owned()
                + &entry
                    .sources
                    .iter()
                    .map(|(what, where_)| {
                        if where_.is_empty() {
                            what.clone()
                        } else {
                            format!("{what} ({where_})")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" · "),
        )
    }
}

/// A link for a name the catalogue has, made from what it says, nothing looked up (catalogue_ref): a running
/// database's table, a file, a manifest's object, a running workload, a branch, a context; a pull request or issue
/// from GitHub's list. Marked catalogue: once Signal runs, it's looked up as any name.
pub fn catalogue_ref(surface: &str, entry: &Entry, tables: &[Table]) -> Ref {
    if let Some(gh) = &entry.github {
        let mut r = Ref::new(surface, "pr", "resolved");
        r.data.catalogue = Some(true);
        r.data.number = gh.number;
        r.data.title = gh.title.clone();
        r.data.state = gh.state.clone();
        r.data.url = gh.url.clone();
        r.data.repo = gh.repo.clone();
        r.data.issue = gh.issue;
        return r;
    }
    if entry.kind == "symbol" && let Some(t) = tables.iter().find(|t| t.name == surface) {
        let mut r = Ref::new(surface, "symbol", "resolved");
        r.canonical = t.name.clone();
        r.data.catalogue = Some(true);
        r.data.db = Some(RefDb {
            table: Some(t.name.clone()),
            database: t.database.clone(),
            container: t.container.clone(),
            engine: t.engine_name().into(),
        });
        r.data.note = Some(crate::copy::say(
            "lookup.table_in",
            &[
                ("table", t.name.clone().into()),
                ("database", t.database.clone().into()),
                ("engine", t.engine_name().into()),
                ("container", t.container.clone().into()),
            ],
        ));
        return r;
    }
    let kind = match entry.kind.as_str() {
        "k8s" => "k8s",
        "branch" => "branch",
        "file" => "file",
        _ => "symbol",
    };
    let (what, where_) = entry
        .sources
        .first()
        .cloned()
        .unwrap_or_else(|| (crate::copy::say("common.name", &[]), String::new()));
    let mut r = Ref::new(surface, kind, "resolved");
    r.data.catalogue = Some(true);
    let mut locs = Vec::new();
    for (w, at) in &entry.sources {
        if kind == "file" && !at.is_empty() && !at.ends_with(" files") {
            locs.push(super::refs::Loc::new("file", at, None));
        } else if kind == "k8s"
            && [".yaml", ".yml", ".json", ".tpl"]
                .iter()
                .any(|e| at.ends_with(e))
        {
            locs.push(super::refs::Loc::new("definition", at, None).note(w));
        }
    }
    if let Some((w, _)) = entry
        .sources
        .iter()
        .find(|(w, _)| w.ends_with(" running"))
        .filter(|_| kind == "k8s")
    {
        r.data.kind = Some(w.trim_end_matches(" running").to_owned());
        r.data.name = Some(surface.to_owned());
    }
    if kind == "file" && locs.is_empty() && let Some(path) = entry.path.as_deref().filter(|s| !s.is_empty()) {
        locs.push(super::refs::Loc::new("file", path, None));
    }
    if kind == "branch" {
        r.data.git_ref = Some(surface.to_owned());
    }
    let note = format!(
        "{what}{}",
        if !where_.is_empty() && locs.is_empty() {
            format!(" ({where_})")
        } else {
            String::new()
        }
    );
    r.data.note = Some(note);
    if locs.len() > 1 {
        r.status = "ambiguous".into();
        r.reason = crate::copy::say("lookup.catalogue_places", &[("n", locs.len().into())]);
    }
    r.locations = locs;
    r
}

/// A catalogue reply's names (lookup.items): each name, its kind and where it's known from (its sources, its path, its
/// GitHub issue or pull request). Signal's catalogue, and Record's # list (the folder's issues and pull requests).
pub fn catalogue_entries(reply: CatalogueReply) -> BTreeMap<String, Entry> {
    let mut cat: BTreeMap<String, Entry> = BTreeMap::new();
    for raw in reply.items.unwrap_or_default() {
        // Wire schema `CatalogueReply.items` holds open JSON objects (`BTreeMap<String, Value>`).
        let Ok(it) = serde_json::from_value::<RawCatalogueItem>(Value::Object(
            raw.into_iter().collect(),
        )) else {
            continue;
        };
        let Some(e) = it.entry else { continue };
        let surface = it.surface.unwrap_or_default();
        if surface.is_empty() {
            continue;
        }
        let sources: Vec<(String, String)> = e
            .sources
            .into_iter()
            .filter_map(|mut s| {
                let first = s.first().cloned()?;
                let second = s.get(1).cloned().unwrap_or_default();
                s.clear();
                Some((first, second))
            })
            .collect();
        cat.insert(
            surface,
            Entry {
                kind: e.kind.unwrap_or_else(|| "symbol".into()),
                hint: e.hint,
                sources,
                path: it.path,
                github: e.github,
            },
        );
    }
    cat
}
