//! What Signal asks the chat's host (over the wire, as the phone and other heads do): the running
//! databases' tables and columns (databases), and the name catalogue
//! (catalogue: what @ and ⌘K list: the folder's files, branches, Kubernetes objects, your contexts,
//! the workloads running in your clusters, the databases' tables, the GitHub pull requests and issues). Asked from
//! Signal's worker (blocking on the frontend's runtime), kept a while (CATALOGUE_TTL).

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use baude_wire::types::{Catalogue, CatalogueOp, CatalogueReply, Databases, DatabasesReply};
use serde::Deserialize;
// Signal schema-open `item` map decoded into RawCatalogueItem.
use serde_json::Value;

use super::{
    Job, Signal,
    databases::{Database, Found, Scan},
    refs::{Ref, RefDb, RefPr},
};
use crate::connection::{Client, Error};

/// How long what's running is kept before it's asked again.
pub const TTL: Duration = Duration::from_secs(120);
/// How long what's opened from a name waits for the databases, and a list of names before it shows those there are.
pub const PICK: Duration = Duration::from_secs(10);
const LISTED: Duration = Duration::from_secs(3);

/// The host a Signal asks: which it is, its connection (None: it's away), and the runtime that drives it.
#[derive(Clone)]
pub struct Host {
    pub key: String,
    pub client: Option<Client>,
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

#[derive(Default)]
pub struct Live {
    /// The host all this is of.
    host: Option<String>,
    pub databases: Arc<Scan>,
    /// The names its host listed (their databases' tables aren't among them: Live::names).
    pub catalogue: Option<(Instant, BTreeMap<String, Entry>)>,
    /// The catalogue kept isn't all of it yet: its host still looking.
    pub partial: bool,
    /// Its host answered: with none (not reached yet, as a chat opens), a list of names asks again.
    pub answered: bool,
}

impl Live {
    /// Still the host's whose databases these are (each has its own): what an earlier one answers late isn't kept.
    fn of(&self, databases: &Arc<Scan>) -> bool {
        Arc::ptr_eq(&self.databases, databases)
    }

    /// The names known, the running databases' tables with them.
    pub fn names(&self) -> BTreeMap<String, Entry> {
        let mut names = self.catalogue.as_ref().map(|c| c.1.clone()).unwrap_or_default();
        self.databases.found().tables().for_each(|t| add_table(&mut names, t));
        names
    }

    /// One of them.
    pub fn entry(&self, surface: &str) -> Option<Entry> {
        let mut name: BTreeMap<_, _> = self.catalogue.iter().filter_map(|(_, c)| c.get_key_value(surface)).map(|(k, v)| (k.clone(), v.clone())).collect();
        self.databases.found().tables().filter(|t| t.name == surface).for_each(|t| add_table(&mut name, t));
        name.remove(surface)
    }
}

/// What the running databases have of a name no code defines.
pub enum LiveName {
    /// It's one of theirs; for good, or only as far as they could be read.
    Is(Ref, bool),
    /// None has it, and what couldn't be read, if anything.
    Isnt(Option<String>),
    /// They're still being read.
    Coming,
}

impl Signal {
    /// The host this Signal's chats run on: what it asks about databases and the catalogue (the frontend sets it as a
    /// chat opens). What another host said isn't this one's.
    pub fn set_host(&self, host: Option<Host>) {
        let key = host.as_ref().map(|host| host.key.clone());
        *self.host.lock().unwrap() = host;
        let left = {
            let mut live = self.live.lock().unwrap();
            // (connected to again, or let go of for now, it's the same one)
            if key.is_none() || live.host == key {
                return;
            }
            if live.host.is_none() {
                live.host = key;
                return;
            }
            std::mem::replace(&mut *live, Live { host: key, ..Live::default() })
        };
        self.update(|st| {
            let theirs: Vec<_> = st.refs.iter().filter(|(_, r)| r.data.catalogue == Some(true) || r.data.db.is_some()).map(|(name, _)| name.clone()).collect();
            for name in theirs {
                st.refs.remove(&name);
                st.looked.remove(&name);
            }
        });
        left.databases.leave();
        if left.catalogue.is_some() {
            self.post(Job::Catalogue);
        }
    }

    fn ask_wire<Q: baude_wire::Message + Sync, R: baude_wire::Message + Send>(
        &self,
        request: &Q,
    ) -> Option<R> {
        let host = self.host.lock().unwrap().clone()?;
        ask(&host, request, Duration::from_secs(30)).ok()
    }

    /// The running databases, read (again) if it's time to: what's known of them now.
    pub fn databases(&self) -> Found {
        self.read_databases().found()
    }

    /// Theirs once that's enough, or all's read: PICK at most.
    pub fn databases_with(&self, enough: impl Fn(&Found) -> bool) -> Found {
        self.read_databases().wait(PICK, enough)
    }

    fn read_databases(&self) -> Arc<Scan> {
        let scan = self.live.lock().unwrap().databases.clone();
        if let Some(host) = self.host.lock().unwrap().clone().filter(|host| host.client.is_some()) {
            // (the names drawn meanwhile that turn out to be tables: linked once they're all here)
            let me = self.me.clone();
            let ask = Arc::new(move |request: &Databases, most| ask::<_, DatabasesReply>(&host, request, most));
            scan.start(ask, Instant::now(), move |changed| {
                if let Some(me) = me.upgrade().filter(|_| changed) {
                    me.post(Job::Tables);
                }
            });
        }
        scan
    }

    /// The running database table a click on a table or column would open (db_locate): (table, the column if one's
    /// asked for). Waits for the databases, as long as it takes to know (the hover's prefetch reads them ahead).
    pub fn locate_db(
        &self,
        table: Option<&str>,
        column: Option<&str>,
    ) -> Option<(Table, Option<String>)> {
        let named = |t: &Table| table.is_some_and(|name| t.name == name || t.name.strip_prefix("e_") == Some(name));
        let has = |t: &Table| column.is_some_and(|name| t.columns.iter().any(|c| c == name));
        let found = self.databases_with(|found| found.tables().any(|t| named(t) || (table.is_none() && has(t))));
        // (a column of a table that isn't here, only once it's known not to be)
        let hit = found.tables().find(|t| named(t)).or_else(|| found.tables().find(|t| (table.is_none() || !found.coming) && has(t)))?;
        Some((hit.clone(), column.map(str::to_owned)))
    }

    /// A table or column hovered: its running database looked for now, so a click opens it at once (db_prefetch).
    pub fn prefetch_db(&self) {
        self.read_databases();
    }

    /// What the running databases have of a name no code defines (_live_db_name): its table or collection, or its
    /// database. Clicked, it opens the database's diagram.
    pub fn live_db_name(&self, surface: &str) -> LiveName {
        let found = self.databases();
        if found.coming {
            return LiveName::Coming;
        }
        let Some((r, sure)) = db_name(&found, surface) else {
            let unread = found.unlisted.clone().or_else(|| {
                let unread: Vec<_> = found.unread().map(|(db, why)| match db.name.as_str() {
                    "" => format!("{}: {why}", db.container),
                    name => format!("{name} ({}): {why}", db.container),
                }).collect();
                (!unread.is_empty()).then(|| unread.join(", "))
            });
            return LiveName::Isnt(unread.map(|unread| crate::copy::say("lookup.databases_unread", &[("unread", unread.into())])));
        };
        LiveName::Is(r, sure)
    }

    /// The catalogue of the folder (made by the host: Catalogue) read again: its names and where each is known from.
    pub(super) fn read_catalogue(&self, wait: bool) {
        let asked = self.live.lock().unwrap().databases.clone();
        let reply = self.host_catalogue(wait);
        let mut live = self.live.lock().unwrap();
        if !live.of(&asked) {
            return;
        }
        live.answered = reply.is_some();
        live.partial = reply.as_ref().is_some_and(|(_, busy)| *busy);
        let names = reply.map(|(names, _)| names).or_else(|| Some(live.catalogue.take()?.1));
        live.catalogue = Some((Instant::now(), names.unwrap_or_default()));
    }

    /// The rest of the catalogue after catalogue_soon, its host waited for while it's looking, and the databases for a
    /// moment: whether there's more to come still. None: it didn't answer.
    pub fn catalogue_rest(&self) -> Option<bool> {
        if !self.has_catalogue() {
            self.read_catalogue(true);
        }
        let coming = self.read_databases().wait(LISTED, |_| false).coming;
        let live = self.live.lock().unwrap();
        live.answered.then_some(live.partial || coming)
    }

    /// The catalogue as its host has it now (a list's names come sooner), the databases' tables read meanwhile: whether
    /// there's more to come (catalogue_rest waits for it). None: its host didn't answer.
    pub fn catalogue_soon(&self) -> Option<bool> {
        let databases = self.read_databases();
        if self.has_catalogue() {
            return Some(databases.found().coming);
        }
        let (names, _) = self.host_catalogue(false)?;
        let mut live = self.live.lock().unwrap();
        if !live.of(&databases) {
            return Some(true);
        }
        live.catalogue = Some((Instant::now(), names));
        (live.partial, live.answered) = (true, true);
        Some(true)
    }

    /// All its host has, not long ago.
    fn has_catalogue(&self) -> bool {
        let live = self.live.lock().unwrap();
        !live.partial && live.answered && live.catalogue.as_ref().is_some_and(|(at, _)| at.elapsed() < TTL)
    }

    /// The folder's names from its host, and whether it's still looking. None: no answer.
    fn host_catalogue(&self, wait: bool) -> Option<(BTreeMap<String, Entry>, bool)> {
        let reply = self.ask_wire::<Catalogue, CatalogueReply>(&catalogue_request(&self.folder, wait)).filter(|r| r.error.is_none())?;
        let busy = reply.busy == Some(true);
        Some((catalogue_entries(reply), busy))
    }

    /// The names known now (nothing asked: the main loop's).
    pub fn catalogue_now(&self) -> BTreeMap<String, Entry> {
        self.live.lock().unwrap().names()
    }

    /// Where the catalogue knows a name from, when that's more than one kind of source (ref_known_text): "Known as:
    /// Branch · Database table (relay, postgres)".
    pub fn known_as(&self, surface: &str) -> Option<String> {
        let entry = self.live.lock().unwrap().entry(surface)?;
        let mut kinds: Vec<&str> = entry.sources.iter().map(|(w, _)| w.as_str()).collect();
        kinds.dedup();
        if kinds.len() < 2 {
            return None;
        }
        Some(
            crate::copy::say("signal.known_as", &[]) + " "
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

/// Where the databases have a name written in a reply (db_named): a table or collection of that name (or an entity's
/// e_<name>, a relation's r_<name>), else a database of that name. The first of them, and whether it's that for good.
fn db_name(found: &Found, surface: &str) -> Option<(Ref, bool)> {
    let named = |name: String| found.tables().filter(|t| t.name == name).collect::<Vec<_>>();
    let mut tables = named(surface.to_owned());
    for prefix in ["e_", "r_"] {
        if tables.is_empty() {
            tables = named(format!("{prefix}{surface}"));
        }
    }
    let databases = || found.databases.iter().map(|known| &known.db).filter(|db| db.name == surface);
    let (Database { container, engine, name: database }, n) = match tables.first() {
        Some(t) => (Database { container: t.container.clone(), engine: t.engine.clone(), name: t.database.clone() }, tables.len()),
        None => (databases().next()?.clone(), databases().count()),
    };
    let table = tables.first().copied().cloned();
    // (any that wasn't read may have the table; a database's name is in its server's list)
    let sure = found.sure_of(&container, &database) && (table.as_ref().is_some_and(|t| t.name == surface) || found.unread().next().is_none());
    let engine = if engine == "arango" {
        "ArangoDB"
    } else {
        "Postgres"
    };
    let more = if n > 1 {
        crate::copy::say("lookup.and_more", &[("n", (n - 1).into())])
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
    Some((r, sure))
}

/// A link for a name the catalogue has, made from what it says, nothing looked up (catalogue_ref): a running
/// database's table, a file, a manifest's object, a running workload, a branch, a context; a pull request or issue
/// from GitHub's list. Marked catalogue: once Signal runs, it's looked up as any name.
pub fn catalogue_ref(surface: &str, entry: &Entry, table: Option<&Table>) -> Ref {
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
    if entry.kind == "symbol" && let Some(t) = table {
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

/// A question put to the host: its answer, waited for that long at most (on Signal's threads, never the main loop).
fn ask<Q: baude_wire::Message + Sync, R: baude_wire::Message + Send>(host: &Host, request: &Q, most: Duration) -> Result<R, Error> {
    let client = host.client.clone().ok_or(Error::Closed)?.answered_within(most);
    std::thread::scope(|s| s.spawn(|| host.runtime.block_on(client.call::<Q, R>(request))).join()).unwrap_or(Err(Error::Closed))
}

/// What asks a host for a folder's names: those it has now, or (wait) once it has them all, or has waited a while.
pub fn catalogue_request(folder: &str, wait: bool) -> Catalogue {
    Catalogue { op: CatalogueOp::Value, req: None, trace: None, cwd: Some(folder.to_owned()), wait: wait.then_some(true) }
}

/// A running database's table among the names (a name also known as something else keeps that, and gains this).
fn add_table(cat: &mut BTreeMap<String, Entry>, t: &Table) {
    let arango = t.engine == "arango";
    let what = if arango { "Database collection" } else { "Database table" };
    let where_ = format!("{}, {}", t.database, t.engine);
    let entry = cat.entry(t.name.clone()).or_insert_with(|| Entry {
        kind: "symbol".into(),
        icon: Some("db".into()),
        summary: format!("{} ({})", t.database, t.container),
        ..Entry::default()
    });
    if arango && entry.icon.as_deref() == Some("db") {
        entry.icon = Some("arango".into());
    }
    if !entry.sources.iter().any(|(w, _)| w == what) {
        entry.sources.push((what.into(), where_));
    }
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

#[cfg(test)]
mod tests {
    use super::{super::{State, databases::tests::Slow, glossary::{Glossary, place}}, *};

    fn until(signal: &Signal, is: impl Fn(&State) -> bool) {
        let mut changed = signal.changed.subscribe();
        while !signal.with(&is) {
            tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(changed.changed()).unwrap();
        }
    }

    fn look_up(signal: &Signal, name: &str) {
        signal.post(Job::Resolve { names: vec![(name.into(), "symbol", false)], mention: None, touched: Vec::new(), keep: true });
    }

    #[test]
    fn a_name_no_code_has_waits_for_the_databases_and_isnt_missing_till_theyre_read() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        let signal = Signal::for_folder(folder, false);
        let host = Arc::new(Slow::default());
        let scan = signal.live.lock().unwrap().databases.clone();
        scan.start(host.ask(), Instant::now(), |_| ());
        host.list(&["attic", "shop", "yard"]);
        host.tables("shop", &["ledger_rows"]);
        look_up(&signal, "ledger_rows");
        look_up(&signal, "ledger_columns");
        // (one that asks nothing of them, looked up after)
        signal.post(Job::Resolve { names: vec![("no/such/file.rs".into(), "file", false)], mention: None, touched: Vec::new(), keep: true });
        until(&signal, |st| st.refs.contains_key("no/such/file.rs"));
        signal.with(|st| assert!(!st.refs.contains_key("ledger_rows") && !st.refs.contains_key("ledger_columns"), "neither found nor missing yet"));
        host.tables("attic", &["boxes"]);
        host.say("yard", Err(Error::Timeout));
        until(&signal, |st| st.refs.contains_key("ledger_rows") && st.refs.contains_key("ledger_columns"));
        signal.with(|st| {
            assert_eq!(st.refs["ledger_rows"].data.db.as_ref().unwrap().database, "shop");
            let missing = &st.refs["ledger_columns"];
            assert_eq!(missing.status, "not_found");
            assert!(missing.reason.contains("yard (pg): the host did not answer in time"), "{}", missing.reason);
        });
        assert!(Glossary::new(place(folder)).load("ledger_rows").is_some(), "yard is after shop: it's shop's whatever yard has");
    }

    #[test]
    fn a_name_missing_till_a_slow_database_answered_is_a_link_once_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let signal = Signal::for_folder(dir.path().to_str().unwrap(), false);
        let host = Arc::new(Slow::default());
        let scan = signal.live.lock().unwrap().databases.clone();
        let me = signal.me.clone();
        scan.start(host.ask(), Instant::now(), move |changed| {
            if let Some(me) = me.upgrade().filter(|_| changed) {
                me.post(Job::Tables);
            }
        });
        signal.update(|st| st.shown_texts.push("The totals are in `ledger_rows`.".into()));
        host.list(&["yard"]);
        host.say("yard", Err(Error::Timeout));
        look_up(&signal, "ledger_rows");
        until(&signal, |st| st.refs.get("ledger_rows").is_some_and(|r| r.status == "not_found"));
        host.list(&["yard"]);
        host.tables("yard", &["ledger_rows"]);
        until(&signal, |st| st.refs["ledger_rows"].found());
        signal.with(|st| assert_eq!(st.refs["ledger_rows"].data.db.as_ref().unwrap().database, "yard"));
    }

    #[test]
    fn what_a_database_before_it_might_change_isnt_kept() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        let signal = Signal::for_folder(folder, false);
        let table = Table { container: "pg".into(), engine: "postgres".into(), database: "shop".into(), schema: "public".into(), name: "ledger_rows".into(), columns: Vec::new() };
        signal.live.lock().unwrap().databases = Scan::of([("pg", "attic", Some(Err("no answer"))), ("pg", "shop", Some(Ok(vec![table])))]);
        look_up(&signal, "ledger_rows");
        until(&signal, |st| st.refs.get("ledger_rows").is_some_and(Ref::found));
        look_up(&signal, "no_such_rows");
        until(&signal, |st| st.refs.contains_key("no_such_rows"));
        assert!(Glossary::new(place(folder)).load("ledger_rows").is_none());
    }

    #[test]
    fn another_hosts_names_go_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let signal = Signal::for_folder(dir.path().to_str().unwrap(), true);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let host = |key: &str| Some(Host { key: key.into(), client: (key != "away").then(Client::to_nobody), runtime: runtime.handle().clone() });
        signal.set_host(host("shed"));
        let table = Table { container: "pg".into(), engine: "postgres".into(), database: "shop".into(), schema: "public".into(), name: "orders".into(), columns: Vec::new() };
        {
            let mut live = signal.live.lock().unwrap();
            live.databases = Scan::of([("pg", "shop", Some(Ok(vec![table.clone()])))]);
            live.catalogue = Some((Instant::now(), [("main".into(), Entry { kind: "branch".into(), ..Entry::default() })].into()));
        }
        signal.update(|st| {
            st.refs.insert("orders".into(), catalogue_ref("orders", &Entry { kind: "symbol".into(), ..Entry::default() }, Some(&table)));
        });
        let db = |surface: &str| {
            let mut r = catalogue_ref("orders", &Entry { kind: "symbol".into(), ..Entry::default() }, Some(&table));
            (r.surface, r.data.catalogue) = (surface.to_owned(), None);
            r
        };
        signal.update(|st| {
            st.refs.insert("old_orders".into(), db("old_orders"));
            st.refs.insert("beds.rs".into(), Ref::new("beds.rs", "file", "resolved"));
            st.looked.extend(["old_orders".to_owned(), "beds.rs".to_owned()]);
        });
        // (connected to again: another connection, the same host)
        signal.set_host(Some(Host { client: None, ..host("shed").unwrap() }));
        signal.set_host(None);
        signal.set_host(host("shed"));
        assert_eq!(signal.catalogue_now().keys().collect::<Vec<_>>(), ["main", "orders"]);
        signal.set_host(host("away"));
        assert!(!signal.databases().coming, "out of reach, it isn't asked");
        assert!(signal.catalogue_now().is_empty());
        signal.with(|st| {
            assert_eq!(st.refs.keys().collect::<Vec<_>>(), ["beds.rs"], "looked up here, not there");
            assert_eq!(st.looked.iter().collect::<Vec<_>>(), ["beds.rs"], "looked up again when it's next named");
        });
    }
}
