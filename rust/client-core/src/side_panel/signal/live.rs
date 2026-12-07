//! What Signal asks the chat's host (the Python host, over the wire, as the phone and other heads do): the running
//! databases' tables and columns (databases: signalrefs.db_named, db_locate, db_prefetch), and the name catalogue
//! (catalogue: lookup.items, what @ and ⌘K list: the folder's files, branches, Kubernetes objects, your contexts,
//! the workloads running in your clusters, the databases' tables, the GitHub pull requests and issues). Asked from
//! Signal's worker (blocking on the frontend's runtime), kept a while (CATALOGUE_TTL).

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use serde_json::{Map, Value, json};

use super::{Signal, refs::Ref};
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
    pub github: Option<Value>,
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

    fn ask(&self, request: Value) -> Option<Value> {
        let host = self.host.lock().unwrap().clone()?;
        let client = host.client.clone();
        // (on Signal's worker, never the main loop: the reply waited for, a while at most)
        let reply = std::thread::scope(|s| {
            s.spawn(|| {
                host.runtime.block_on(async move {
                    let mut replies = client.request(request).await.ok()?;
                    tokio::time::timeout(Duration::from_secs(30), replies.recv())
                        .await
                        .ok()?
                        .ok()
                })
            })
            .join()
            .ok()
            .flatten()
        })?;
        (reply.get("error").is_none()).then_some(reply)
    }

    /// The running databases' tables and their columns, and the databases with no table asked of them: (container,
    /// engine, database). Asked again after TTL.
    pub fn databases(&self) -> (Vec<Table>, Vec<(String, String, String)>) {
        if let Some((at, tables, dbs)) = &self.live.lock().unwrap().databases
            && at.elapsed() < TTL
        {
            return (tables.clone(), dbs.clone());
        }
        let mut tables = Vec::new();
        let mut dbs = Vec::new();
        if let Some(servers) = self.ask(json!({"op": "databases", "what": "servers"})) {
            let engines: BTreeMap<String, String> = servers["servers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| {
                    Some((
                        s["container"].as_str()?.to_owned(),
                        s["engine"].as_str().unwrap_or("postgres").to_owned(),
                    ))
                })
                .collect();
            for (container, names) in servers["databases"].as_object().into_iter().flatten() {
                let engine = engines
                    .get(container)
                    .cloned()
                    .unwrap_or_else(|| "postgres".into());
                for database in names
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    dbs.push((container.clone(), engine.clone(), database.to_owned()));
                    let Some(schema) =
                        self.ask(json!({"op": "databases", "what": "schema", "container": container, "database": database}))
                    else {
                        continue;
                    };
                    for t in schema["tables"].as_array().into_iter().flatten() {
                        tables.push(Table {
                            container: container.clone(),
                            engine: engine.clone(),
                            database: database.to_owned(),
                            schema: t["schema"].as_str().unwrap_or("").to_owned(),
                            name: t["name"].as_str().unwrap_or("").to_owned(),
                            columns: t["columns"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|c| c["name"].as_str().map(str::to_owned))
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
        let mut db = Map::new();
        db.insert(
            "table".into(),
            json!(table.as_ref().map(|t| t.name.clone())),
        );
        db.insert("database".into(), json!(database));
        db.insert("container".into(), json!(container));
        db.insert("engine".into(), json!(engine));
        r.data.insert("db".into(), Value::Object(db));
        r.data.insert("note".into(), json!(what));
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
        if let Some(reply) = self.ask(json!({"op": "catalogue", "cwd": self.folder})) {
            for it in reply["items"].as_array().into_iter().flatten() {
                let Some(e) = it.get("entry").filter(|e| e.is_object()) else {
                    continue;
                };
                let surface = it["surface"].as_str().unwrap_or("").to_owned();
                if surface.is_empty() {
                    continue;
                }
                let sources: Vec<(String, String)> = e["sources"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| {
                        Some((
                            s.get(0)?.as_str()?.to_owned(),
                            s.get(1).and_then(Value::as_str).unwrap_or("").to_owned(),
                        ))
                    })
                    .collect();
                cat.insert(
                    surface,
                    Entry {
                        kind: e["kind"].as_str().unwrap_or("symbol").to_owned(),
                        hint: e["hint"].as_str().map(str::to_owned),
                        sources,
                        path: it["path"].as_str().map(str::to_owned),
                        github: e.get("github").filter(|g| !g.is_null()).cloned(),
                    },
                );
            }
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
        r.data.insert("catalogue".into(), json!(true));
        if let Some(o) = gh.as_object() {
            r.data.extend(o.clone());
        }
        return r;
    }
    if let Some(t) = tables.iter().find(|t| t.name == surface) {
        let mut r = Ref::new(surface, "symbol", "resolved");
        r.canonical = t.name.clone();
        r.data.insert("catalogue".into(), json!(true));
        r.data.insert("db".into(), json!({"table": t.name, "database": t.database, "container": t.container, "engine": t.engine_name()}));
        r.data.insert(
            "note".into(),
            json!(crate::copy::say(
                "lookup.table_in",
                &[
                    ("table", t.name.clone().into()),
                    ("database", t.database.clone().into()),
                    ("engine", t.engine_name().into()),
                    ("container", t.container.clone().into())
                ],
            )),
        );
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
    r.data.insert("catalogue".into(), json!(true));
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
        r.data
            .insert("kind".into(), json!(w.trim_end_matches(" running")));
        r.data.insert("name".into(), json!(surface));
    }
    if kind == "branch" {
        r.data.insert("ref".into(), json!(surface));
    }
    let note = format!(
        "{what}{}",
        if !where_.is_empty() && locs.is_empty() {
            format!(" ({where_})")
        } else {
            String::new()
        }
    );
    r.data.insert("note".into(), json!(note));
    if locs.len() > 1 {
        r.status = "ambiguous".into();
        r.reason = crate::copy::say("lookup.catalogue_places", &[("n", locs.len().into())]);
    }
    r.locations = locs;
    r
}
