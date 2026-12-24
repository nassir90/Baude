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
    Catalogue, CatalogueOp, CatalogueReply, Databases, DatabasesReply,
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
    pub problem: Option<String>,
    pub catalogue: Option<(Instant, BTreeMap<String, Entry>)>,
}

type Database = (String, String, String);

#[derive(Clone, Copy)]
struct Lookup<'a> {
    table: Option<&'a str>,
    column: Option<&'a str>,
}

impl Lookup<'_> {
    fn matches(self, t: &Table) -> bool {
        match self.table {
            Some(name) => t.name == name || t.name.strip_prefix("e_") == Some(name),
            None => self.column.is_some_and(|c| t.columns.iter().any(|name| name == c)),
        }
    }
}

#[derive(Default)]
pub(super) struct Scan {
    pub(super) tables: Vec<Table>,
    pub(super) dbs: Vec<Database>,
    pub(super) problem: Option<String>,
}

const FAILURE_TTL: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Discovery {
    pub(super) live: std::sync::Mutex<Live>,
    cache: std::sync::Mutex<Cache>,
    changed: std::sync::Condvar,
}

#[derive(Default)]
struct Cache {
    started: Option<Instant>,
    servers: Option<(Instant, Result<Vec<Database>, String>)>,
    schemas: BTreeMap<Database, (Instant, Result<Vec<Table>, String>)>,
}

fn fresh<T>((at, reply): &(Instant, Result<T, String>)) -> bool {
    at.elapsed() < if reply.is_ok() { TTL } else { FAILURE_TTL }
}

impl Cache {
    fn ready(&self) -> bool {
        match &self.servers {
            Some(entry) if fresh(entry) => match &entry.1 {
                Err(_) => true,
                Ok(dbs) => dbs.iter().all(|key| self.schemas.get(key).is_some_and(fresh)),
            },
            _ => false,
        }
    }

    fn snapshot(&self) -> Scan {
        let mut result = Scan::default();
        match self.servers.as_ref().filter(|entry| fresh(entry)) {
            None => result.problem = Some(crate::copy::say("references.no_server_list", &[])),
            Some((_, Err(reason))) => result.problem = Some(reason.clone()),
            Some((_, Ok(dbs))) => {
                result.dbs = dbs.clone();
                let mut errors = Vec::new();
                for key in dbs {
                    match self.schemas.get(key).filter(|entry| fresh(entry)) {
                        Some((_, Ok(tables))) => result.tables.extend_from_slice(tables),
                        Some((_, Err(message))) => errors.push(message.clone()),
                        None => errors.push(no_schema(key)),
                    }
                }
                result.problem = (!errors.is_empty()).then(|| errors.join("
"));
            }
        }
        result
    }

    fn needed(&mut self) -> Vec<Database> {
        let Some((_, Ok(dbs))) = &self.servers else { return Vec::new() };
        let present: std::collections::BTreeSet<_> = dbs.iter().collect();
        self.schemas.retain(|key, _| present.contains(key));
        let mut todo: Vec<_> = dbs.iter().filter(|key| !self.schemas.get(*key).is_some_and(fresh)).cloned().collect();
        // Untried databases precede expired successes and previously failed requests.
        todo.sort_by_key(|key| self.schemas.get(key).map(|(at, r)| (r.is_err(), *at)));
        todo
    }
}

const REQUEST_LIMIT: Duration = Duration::from_secs(30);
const PICK_LIMIT: Duration = Duration::from_secs(10);

// Release waiters even if the host runtime shuts down mid-scan.
struct Flight(std::sync::Arc<Discovery>);
impl Drop for Flight {
    fn drop(&mut self) {
        let mut cache = self.0.cache.lock().unwrap();
        cache.started = None;
        self.0.publish(&cache);
        self.0.changed.notify_all();
    }
}

impl Discovery {
    // Only the calling worker waits. All picks share one deadline, and the
    // host runtime keeps completing requests after the first partial answer.
    fn read<F, Fut>(self: &std::sync::Arc<Self>, runtime: &tokio::runtime::Handle,
        budget: Duration, request_limit: Duration, ask: F) -> Scan
    where
        F: Fn(Databases) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<DatabasesReply, String>> + Send + 'static,
    {
        let mut cache = self.cache.lock().unwrap();
        if cache.ready() { return cache.snapshot(); }
        if cache.started.is_none() {
            cache.started = Some(Instant::now());
            drop(cache);
            let flight = Flight(self.clone());
            runtime.spawn(async move {
                flight.0.scan(request_limit, ask).await;
                drop(flight);
            });
            cache = self.cache.lock().unwrap();
        }
        if let Some(started) = cache.started {
            let left = budget.saturating_sub(started.elapsed());
            cache = self.changed.wait_timeout_while(cache, left, |c| c.started == Some(started)).unwrap().0;
        }
        if cache.started.is_some() { self.publish(&cache) } else { cache.snapshot() }
    }

    fn publish(&self, cache: &Cache) -> Scan {
        let found = cache.snapshot();
        let mut view = self.live.lock().unwrap();
        view.problem = found.problem.clone();
        view.databases = cache.servers.as_ref().and_then(|(at, r)| r.as_ref().ok().map(|_| (*at, found.tables.clone(), found.dbs.clone())));
        if let Some((_, entries)) = &mut view.catalogue {
            add_tables(entries, &found.tables);
        }
        found
    }

    async fn scan<F, Fut>(&self, limit: Duration, ask: F)
    where
        F: Fn(Databases) -> Fut,
        Fut: std::future::Future<Output = Result<DatabasesReply, String>>,
    {
        use futures_util::{stream, StreamExt};
        use tokio::time::timeout;
        if !self.cache.lock().unwrap().servers.as_ref().is_some_and(fresh) {
            let reply = timeout(limit, ask(crate::db_view::servers())).await
                .unwrap_or_else(|_| Err(crate::copy::say("references.no_server_list", &[])))
                .and_then(database_order);
            self.cache.lock().unwrap().servers = Some((Instant::now(), reply));
        }
        let needed = self.cache.lock().unwrap().needed();
        let requests = stream::iter(needed).map(|key| {
            let req = ask(crate::db_view::schema(&key.0, &key.2));
            async move {
                let reply = timeout(limit, req).await;
                (key, reply)
            }
        }).buffer_unordered(3);
        futures_util::pin_mut!(requests);
        while let Some((key, reply)) = requests.next().await {
            let value = reply.map_err(|_| no_schema(&key)).and_then(|r| r.map_err(|e| format!("{}/{}: {e}", key.0, key.2))).and_then(|schema| {
                if let Some(reason) = schema.error.filter(|e| !e.is_empty()) {
                    return Err(format!("{}/{}: {reason}", key.0, key.2));
                }
                Ok(schema.tables.unwrap_or_default().into_iter().map(|t| Table {
                    container: key.0.clone(), engine: key.1.clone(), database: key.2.clone(),
                    schema: t.schema, name: t.name,
                    columns: t.columns.unwrap_or_default().into_iter().map(|c| c.name).collect(),
                }).collect())
            });
            self.cache.lock().unwrap().schemas.insert(key, (Instant::now(), value));
        }
    }
}

fn add_tables(cat: &mut BTreeMap<String, Entry>, tables: &[Table]) {
    for t in tables {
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
}

fn no_schema(key: &Database) -> String {
    crate::copy::say("references.no_schema", &[("servers", format!("{}/{}",key.0,key.2).into())])
}

fn database_order(reply: DatabasesReply) -> Result<Vec<Database>, String> {
    if let Some(reason) = reply.error.filter(|e| !e.is_empty()) { return Err(reason) }
    let servers = reply.servers.unwrap_or_default();
    let order: BTreeMap<_, _> = servers.iter().enumerate().map(|(i,s)| (&s.container, i)).collect();
    let mut dbs = Vec::new();
    for (container, names) in reply.databases.unwrap_or_default() {
        let engine = order.get(&container).and_then(|i| servers[*i].engine.as_deref()).unwrap_or("postgres");
        for database in names {
            dbs.push((container.clone(), engine.to_owned(), database));
        }
    }
    dbs.sort_by_cached_key(|key| (order.get(&key.0).copied().unwrap_or(usize::MAX), key.0.clone(), key.2.clone()));
    Ok(dbs)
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

    pub fn databases(&self) -> (Vec<Table>, Vec<Database>) {
        let found = self.read_databases();
        (found.tables, found.dbs)
    }

    pub(super) fn read_databases(&self) -> Scan {
        let Some(host) = self.host.lock().unwrap().clone() else {
            let state = self.discovery.live.lock().unwrap();
            let mut found = Scan { problem: state.problem.clone(), ..Default::default() };
            if let Some((at, tables, dbs)) = &state.databases && at.elapsed() < TTL {
                found.tables = tables.clone();
                found.dbs = dbs.clone();
            }
            return found;
        };
        self.discovery.read(&host.runtime, PICK_LIMIT, REQUEST_LIMIT, move |req| {
            let client = host.client.clone();
            async move { client.call::<_, DatabasesReply>(&req).await.map_err(|e| e.to_string()) }
        })
    }

    pub(super) fn find_table(&self, table: Option<&str>, column: Option<&str>) -> Result<Option<Table>, String> {
        let target = Lookup { table, column };
        let found = self.read_databases();
        if let Some(t) = found.tables.into_iter().find(|t| target.matches(t)) {
            return Ok(Some(t));
        }
        if let Some(reason) = found.problem { return Err(reason) }
        Ok(None)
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
    /// asked for). Looked up on click.
    pub fn locate_db(
        &self,
        table: Option<&str>,
        column: Option<&str>,
    ) -> Option<(Table, Option<String>)> {
        self.find_table(table, column).ok().flatten().map(|t| (t, column.map(str::to_owned)))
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
        if let Some((at, cat)) = &self.discovery.live.lock().unwrap().catalogue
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
        self.publish_catalogue(cat)
    }

    fn publish_catalogue(&self, cat: BTreeMap<String, Entry>) -> BTreeMap<String, Entry> {
        self.discovery.live.lock().unwrap().catalogue = Some((Instant::now(), cat));
        let found = self.read_databases();
        let mut state = self.discovery.live.lock().unwrap();
        let Some((_, entries)) = &mut state.catalogue else { return BTreeMap::new() };
        add_tables(entries, &found.tables);
        entries.clone()
    }

    /// Palette rows from the same cached snapshot used for picking. A running
    /// table needs its database coordinates as well as the catalogue entry.
    pub(crate) fn palette_refs(&self) -> Vec<Ref> {
        let state = self.discovery.live.lock().unwrap();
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
        self.discovery.live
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

#[cfg(test)]
mod scan_tests {
    use super::*;
    use std::cell::Cell;

    fn servers() -> DatabasesReply {
        serde_json::from_str(r#"{"op":"databases","databases":{"alpha":["a","b","c","d"],"other":["e"]}}"#).unwrap()
    }

    #[tokio::test]
    async fn database_order_survives_reversed_replies_and_partial_retry() {
        let discovery = Discovery::default();
        let calls = Cell::new(0);
        let schema = |req: Databases| {
            let count = &calls;
            async move {
                let Some(db) = req.database else { return Ok(servers()) };
                count.set(count.get()+1);
                if db == "a" { tokio::time::sleep(Duration::from_millis(5)).await; }
                if db == "e" { return Err("permission denied".into()); }
                serde_json::from_str(r#"{"op":"databases","tables":[{"name":"user","schema":"sales"}]}"#).map_err(|e| e.to_string())
            }
        };
        for _ in 0..2 {
            discovery.scan(Duration::from_secs(1), schema).await;
            let found = discovery.cache.lock().unwrap().snapshot();
            assert_eq!(found.tables[0].database, "a");
            assert!(found.problem.unwrap().contains("permission denied"));
        }
        assert_eq!(calls.get(), 5);
        let key = ("alpha".into(),"postgres".into(),"a".into());
        let original = {
            let mut cache = discovery.cache.lock().unwrap();
            for (at, result) in cache.schemas.values_mut() {
                if result.is_err() { *at -= FAILURE_TTL; }
            }
            cache.schemas[&key].0
        };
        discovery.scan(Duration::from_secs(1), schema).await;
        assert_eq!(calls.get(), 6);
        let mut cache = discovery.cache.lock().unwrap();
        assert_eq!(cache.schemas[&key].0, original);
        cache.schemas.get_mut(&key).unwrap().0 -= TTL;
        assert!(!cache.ready());
        assert_eq!(cache.needed(), vec![key]);
    }

    #[tokio::test]
    async fn failed_server_list_expires_without_publishing_an_empty_success() {
        let discovery = Discovery::default();
        for _ in 0..2 {
            discovery.scan(Duration::from_secs(1), |_| async { Err("no running databases".into()) }).await;
            assert_eq!(discovery.cache.lock().unwrap().snapshot().problem.as_deref(), Some("no running databases"));
            discovery.scan(Duration::from_secs(1), |_| async { panic!("retried while failure fresh") }).await;
            discovery.cache.lock().unwrap().servers.as_mut().unwrap().0 -= FAILURE_TTL;
        }
    }

    #[test]
    fn untried_schemas_precede_failed_retries() {
        let mut cache = Cache::default();
        let dbs = database_order(servers()).unwrap();
        cache.servers = Some((Instant::now(), Ok(dbs.clone())));
        for db in &dbs[..3] {
            cache.schemas.insert(db.clone(), (Instant::now() - FAILURE_TTL, Err(no_schema(db))));
        }
        assert_eq!(&cache.needed()[..2], &dbs[3..]);
    }

    #[test]
    fn overlapping_picks_share_work_and_late_schemas_survive_the_deadline() {
        use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
        let rt = tokio::runtime::Runtime::new().unwrap();
        let discovery = Arc::new(Discovery::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(tokio::sync::Notify::new());
        let ask = {
            let calls = calls.clone();
            let gate = gate.clone();
            move |req: Databases| {
                let gate = gate.clone();
                calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    match req.database.as_deref() {
                        None => return Ok(servers()),
                        Some("a") => gate.notified().await,
                        Some("b" | "c") => return std::future::pending().await,
                        _ => {}
                    }
                    serde_json::from_str(r#"{"op":"databases","tables":[{"name":"user","schema":"sales"}]}"#).map_err(|e| e.to_string())
                }
            }
        };
        let pick = || discovery.read(rt.handle(), Duration::from_millis(100), Duration::from_millis(500), ask.clone());
        std::thread::scope(|s| {
            let first = s.spawn(pick);
            let second = s.spawn(pick);
            for answer in [first.join().unwrap(), second.join().unwrap()] {
                assert!(answer.tables.is_empty());
                assert!(answer.problem.unwrap().contains("alpha"));
            }
        });
        assert_eq!(calls.load(Ordering::SeqCst),4);
        gate.notify_one();
        let (cache, _) = discovery.changed.wait_timeout_while(discovery.cache.lock().unwrap(),
            Duration::from_secs(3), |c| c.started.is_some()).unwrap();
        assert!(cache.started.is_none());
        drop(cache);
        let later = pick();
        assert_eq!(later.tables.iter().map(|t| t.database.as_str()).collect::<Vec<_>>(), ["a","d","e"]);
        assert_eq!(calls.load(Ordering::SeqCst),6);
    }

    #[test]
    fn catalogue_and_hover_work_without_a_database() {
        let dir = tempfile::tempdir().unwrap();
        let reader = Signal::for_folder(dir.path().to_str().unwrap(), true);
        {
            let mut cache = reader.discovery.cache.lock().unwrap();
            cache.servers = Some((Instant::now(), Err("no running databases".into())));
            reader.discovery.publish(&cache);
        }
        let entries = ["k8s","branch","issue"].into_iter().map(|kind| {
            (kind.to_owned(), Entry { kind: kind.into(), ..Default::default() })
        }).collect();
        reader.publish_catalogue(entries);
        assert!(reader.discovery.live.lock().unwrap().databases.is_none());
        assert_eq!(reader.palette_refs().len(),3);
        let _ = super::super::page::hover(&reader, "branch");
        assert!(reader.discovery.cache.lock().unwrap().started.is_none());
    }

}
