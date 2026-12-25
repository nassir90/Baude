//! The running databases here, read for a head elsewhere:
//! the Postgres and ArangoDB servers Docker and the local clusters have, and their databases
//! (servers); a database's tables and foreign keys (schema); a table's first rows (rows); a query's rows (query). Read
//! with psql or arangosh inside each server's container (docker exec, kubectl exec), read-only, a secret-looking
//! column's values masked.

use std::{
    collections::{BTreeMap, HashMap},
    process::Command,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use baude_wire::{constants, types as wire};
use regex::Regex;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use crate::{
    deps,
    hostkube::kubeconfig::{kube_contexts, kube_get_t, kube_local, kube_tool, on_forget},
    jsonfields::{Loose, Said, Truthy, said},
    procs,
    server::Host,
    wording,
};

const PG_SCHEMA_SQL: &str = r#"select json_build_object(
 'columns', (select coalesce(json_agg(json_build_object('s', c.table_schema, 't', c.table_name, 'c', c.column_name,
     'type', case when c.data_type in ('USER-DEFINED', 'ARRAY') then c.udt_name else c.data_type end,
     'null', c.is_nullable = 'YES', 'def', c.column_default) order by c.table_schema, c.table_name,
     c.ordinal_position), '[]') from information_schema.columns c
   where c.table_schema not in ('pg_catalog', 'information_schema') and c.table_schema not like 'pg_toast%'),
 'pks', (select coalesce(json_agg(json_build_object('s', n.nspname, 't', r.relname, 'c', a.attname)), '[]')
   from pg_constraint k join pg_class r on r.oid = k.conrelid join pg_namespace n on n.oid = r.relnamespace
   join pg_attribute a on a.attrelid = k.conrelid and a.attnum = any(k.conkey)
   where k.contype = 'p' and n.nspname not in ('pg_catalog', 'information_schema')),
 'fks', (select coalesce(json_agg(json_build_object('s', n1.nspname, 't', c1.relname, 'c', a1.attname,
     'rs', n2.nspname, 'rt', c2.relname, 'rc', a2.attname)), '[]')
   from pg_constraint k join pg_class c1 on c1.oid = k.conrelid join pg_namespace n1 on n1.oid = c1.relnamespace
   join pg_class c2 on c2.oid = k.confrelid join pg_namespace n2 on n2.oid = c2.relnamespace
   cross join lateral unnest(k.conkey, k.confkey) as u(a, b)
   join pg_attribute a1 on a1.attrelid = k.conrelid and a1.attnum = u.a
   join pg_attribute a2 on a2.attrelid = k.confrelid and a2.attnum = u.b where k.contype = 'f'),
 'tables', (select coalesce(json_agg(json_build_object('s', n.nspname, 't', c.relname,
     'rows', greatest(c.reltuples, 0)::bigint, 'kind', c.relkind)), '[]')
   from pg_class c join pg_namespace n on n.oid = c.relnamespace where c.relkind in ('r', 'p', 'v', 'm', 'f')
   and n.nspname not in ('pg_catalog', 'information_schema') and n.nspname not like 'pg_toast%'))"#;

const ARANGO_SH: &str = "exec arangosh --quiet --console.history false --server.endpoint tcp://127.0.0.1:8529 \
--server.username \"${ARANGO_USER:-root}\" --server.password \"$ARANGO_ROOT_PASSWORD\" \
--javascript.execute-string \"$1\"";

/// The program that reads a database's collections (as it is).
const ARANGO_SCHEMA_JS: &str = include_str!("hostdb_arango.js");

/// Only the names of a database's tables, and of every collection: what a folder's names have of them.
const PG_NAMES_SQL: &str = "select table_name from information_schema.tables where table_schema not in \
('pg_catalog', 'information_schema') union all select matviewname from pg_matviews \
where schemaname not in ('pg_catalog', 'information_schema')";
const ARANGO_NAMES_JS: &str = "var out = {}; db._databases().forEach(n => { db._useDatabase(n); \
out[n] = db._collections().map(c => c.name()).filter(c => !c.startsWith('_')); }); print(JSON.stringify(out));";

const LISTS_S: f64 = 30.0;
const NAMES_S: f64 = 300.0;
const SCHEMA_S: f64 = 60.0;

macro_rules! regex {
    ($pattern:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($pattern).expect("pattern"))
    }};
}

/// What went wrong reading a database, said as it is.
type R<T> = Result<T, String>;

fn say(key: &str) -> String {
    wording::say(key, &[])
}

fn ran_said(e: &std::io::Error, program: &str) -> String {
    if e.kind() == std::io::ErrorKind::TimedOut {
        e.to_string()
    } else {
        crate::state::os_text(e, Some(std::path::Path::new(program)))
    }
}

fn last_line(said: &str) -> Option<String> {
    crate::text::splitlines(str::trim(said))
        .last()
        .map(|l| (*l).to_owned())
}

/// docker's output, or an error: the last line it said.
fn docker(args: &[&str], timeout: u64) -> R<String> {
    if deps::hidden_has("docker") {
        return Err("docker: not found".into());
    }
    let exe = deps::docker();
    let out = procs::run(
        Command::new(&exe).args(args),
        None,
        Some(Duration::from_secs(timeout)),
    )
    .map_err(|e| format!("docker: {}", ran_said(&e, &exe)))?;
    let stdout = crate::text::decode_text(&out.stdout)?;
    if out.returncode() != 0 {
        let stderr = crate::text::decode_text(&out.stderr)?;
        let said = if stderr.is_empty() { &stdout } else { &stderr };
        return Err(
            last_line(said).unwrap_or_else(|| format!("docker exited with {}", out.returncode()))
        );
    }
    Ok(stdout)
}

fn image_parts(image: &str) -> (String, String) {
    let last = image.rsplit('/').next().unwrap_or_default();
    let last = last.split('@').next().unwrap_or_default();
    let (repo, tag) = last.split_once(':').unwrap_or((last, ""));
    (repo.to_owned(), tag.to_owned())
}

/// A database server Baude can read: where it runs, what it is, and how it's reached.
#[derive(Clone, Debug, PartialEq)]
struct Server {
    /// Its container's name (Docker's), or context/namespace/pod (a local cluster's).
    container: String,
    engine: Engine,
    version: String,
    /// The command that runs a program in it (a cluster's kubectl exec); none: docker exec.
    exec: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
enum Engine {
    /// Postgres, read as this user.
    Postgres {
        user: String,
    },
    Arango,
}

impl Server {
    fn arango(&self) -> bool {
        self.engine == Engine::Arango
    }

    fn user(&self) -> &str {
        match &self.engine {
            Engine::Postgres { user } => user,
            Engine::Arango => "",
        }
    }
}

/// docker inspect's lines (name, image, env) as the database servers among them.
fn docker_servers_of(text: &str) -> Vec<Server> {
    let mut servers = Vec::new();
    for line in crate::text::splitlines(text) {
        let mut parts = line.splitn(3, ' ');
        let (Some(name), Some(image), Some(env)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(name), Ok(image), Ok(env)) = (
            serde_json::from_str::<String>(name),
            serde_json::from_str::<String>(image),
            serde_json::from_str::<Loose<Vec<Loose<String>>>>(env),
        ) else {
            continue;
        };
        let env: HashMap<String, String> = env
            .into_is()
            .into_iter()
            .flatten()
            .filter_map(Loose::into_is)
            .filter_map(|e| e.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
            .collect();
        let (repo, tag) = image_parts(&image);
        let container = name.trim_start_matches('/').to_owned();
        if repo == "arangodb" {
            servers.push(Server {
                container,
                engine: Engine::Arango,
                version: tag,
                exec: None,
            });
        } else if env.contains_key("PG_MAJOR") || env.contains_key("PGDATA") {
            let user = env
                .get("POSTGRES_USER")
                .filter(|u| !u.is_empty())
                .cloned()
                .unwrap_or_else(|| "postgres".into());
            let version = env.get("PG_MAJOR").cloned().unwrap_or_default();
            servers.push(Server {
                container,
                engine: Engine::Postgres { user },
                version,
                exec: None,
            });
        }
    }
    servers.sort_by(|a, b| a.container.cmp(&b.container));
    servers
}

/// The database servers in running containers (pg_docker_servers).
fn docker_servers() -> R<Vec<Server>> {
    let ids = docker(&["ps", "-q"], 30)?;
    let ids = crate::text::words(&ids);
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut args = vec![
        "inspect",
        "--format",
        "{{json .Name}} {{json .Config.Image}} {{json .Config.Env}}",
    ];
    args.extend(ids);
    Ok(docker_servers_of(&docker(&args, 30)?))
}

/// kubectl get pods -o json: the pods (what's read of them).
#[derive(Default, Deserialize)]
struct PodList {
    #[serde(default)]
    items: Vec<Loose<Pod>>,
}

#[derive(Default, Deserialize)]
struct Pod {
    #[serde(default)]
    metadata: PodMeta,
    #[serde(default)]
    status: PodStatus,
    #[serde(default)]
    spec: PodSpec,
}

#[derive(Default, Deserialize)]
struct PodMeta {
    #[serde(default)]
    namespace: Option<Loose<String>>,
    #[serde(default)]
    name: Option<Loose<String>>,
}

#[derive(Default, Deserialize)]
struct PodStatus {
    #[serde(default)]
    phase: Option<Loose<String>>,
}

#[derive(Default, Deserialize)]
struct PodSpec {
    #[serde(default)]
    containers: Vec<Loose<PodContainer>>,
}

#[derive(Default, Deserialize)]
struct PodContainer {
    #[serde(default)]
    name: Option<Loose<String>>,
    #[serde(default)]
    image: Option<Loose<String>>,
    #[serde(default)]
    env: Vec<Loose<EnvVar>>,
}

#[derive(Default, Deserialize)]
struct EnvVar {
    #[serde(default)]
    name: Option<Loose<String>>,
    #[serde(default)]
    value: Option<Loose<String>>,
}

/// A text field's text ("" if it's not a string).
fn text_of(v: &Option<Loose<String>>) -> &str {
    v.as_ref().and_then(Loose::get).map_or("", String::as_str)
}

/// A context's kubectl get pods -o json as the database servers in its running pods.
fn k8s_servers_of(context: &str, kubectl: &str, pods: &str) -> Vec<Server> {
    let pods: PodList =
        serde_json::from_str(if pods.is_empty() { "{}" } else { pods }).unwrap_or_default();
    let mut out = Vec::new();
    for p in pods.items.iter().filter_map(Loose::get) {
        if text_of(&p.status.phase) != "Running" {
            continue;
        }
        let (ns, pod) = (text_of(&p.metadata.namespace), text_of(&p.metadata.name));
        for ctr in p.spec.containers.iter().filter_map(Loose::get) {
            let (repo, tag) = image_parts(text_of(&ctr.image));
            let cname = text_of(&ctr.name);
            let exec = [
                kubectl,
                "--context",
                context,
                "exec",
                "-i",
                "-n",
                ns,
                pod,
                "-c",
                cname,
                "--",
            ]
            .map(str::to_owned)
            .to_vec();
            let container = format!("{context}/{ns}/{pod}");
            if repo == "arangodb" {
                out.push(Server {
                    container,
                    engine: Engine::Arango,
                    version: tag,
                    exec: Some(exec),
                });
                continue;
            }
            if !matches!(repo.as_str(), "postgres" | "postgresql" | "postgis") {
                continue;
            }
            let user = ctr
                .env
                .iter()
                .filter_map(Loose::get)
                .filter(|e| text_of(&e.name) == "POSTGRES_USER")
                .filter_map(|e| e.value.as_ref().and_then(Loose::get))
                .last()
                .filter(|u| !u.is_empty())
                .cloned()
                .unwrap_or_else(|| "postgres".into());
            let version = regex!(r"^\d+")
                .find(&tag)
                .map_or("", |m| m.as_str())
                .to_owned();
            out.push(Server {
                container,
                engine: Engine::Postgres { user },
                version,
                exec: Some(exec),
            });
        }
    }
    out
}

/// Postgres and ArangoDB in running pods of local Kubernetes clusters (pg_k8s_servers).
fn k8s_servers() -> Vec<Server> {
    let local: Vec<_> = kube_contexts()
        .iter()
        .filter(|c| !c.cluster_only && kube_local(c.server.as_deref()))
        .cloned()
        .collect();
    let pods: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = local
            .iter()
            .map(|c| {
                scope.spawn(move || {
                    kube_get_t(
                        &c.name,
                        &[
                            "pods",
                            "--all-namespaces",
                            "-o",
                            "json",
                            "--request-timeout=5s",
                        ],
                        10.0,
                    )
                    .unwrap_or_default()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let kubectl = kube_tool("kubectl");
    let mut out = Vec::new();
    for (c, pods) in local.iter().zip(pods) {
        out.extend(k8s_servers_of(&c.name, &kubectl, &pods));
    }
    out.sort_by(|a, b| a.container.cmp(&b.container));
    out
}

/// Every server Baude can read, Docker's and the local clusters' asked at once; an error only if there are none and
/// Docker couldn't be asked (pg_servers).
fn servers() -> R<Vec<Server>> {
    let (from_docker, from_k8s) = std::thread::scope(|scope| {
        let d = scope.spawn(docker_servers);
        let k = scope.spawn(k8s_servers);
        (
            d.join().unwrap_or_else(|_| Ok(vec![])),
            k.join().unwrap_or_default(),
        )
    });
    let (mut found, error) = match from_docker {
        Ok(found) => (found, None),
        Err(e) => (vec![], Some(e)),
    };
    found.extend(from_k8s);
    match error {
        Some(e) if found.is_empty() => Err(e),
        _ => Ok(found),
    }
}

/// The lists kept half a minute: the servers, and each server's databases.
#[derive(Default)]
struct Lists {
    servers: Option<(Instant, Vec<Server>)>,
    databases: HashMap<String, (Instant, Vec<String>)>,
}

fn lists() -> &'static Mutex<Lists> {
    static LISTS: OnceLock<Mutex<Lists>> = OnceLock::new();
    LISTS.get_or_init(|| {
        // (a local cluster gone from the kubeconfig: what's kept of its servers and databases let go of)
        on_forget(|_name, server| {
            if kube_local(Some(server)) {
                *lists().lock().unwrap() = Lists::default();
            }
        });
        Mutex::default()
    })
}

fn fresh<T: Clone>(kept: Option<&(Instant, T)>) -> Option<T> {
    kept.filter(|(at, _)| at.elapsed().as_secs_f64() < LISTS_S)
        .map(|(_, v)| v.clone())
}

fn servers_cached() -> R<Vec<Server>> {
    if let Some(servers) = fresh(lists().lock().unwrap().servers.as_ref()) {
        return Ok(servers);
    }
    let servers = servers()?;
    lists().lock().unwrap().servers = Some((Instant::now(), servers.clone()));
    Ok(servers)
}

fn databases_cached(server: &Server) -> R<Vec<String>> {
    if let Some(dbs) = fresh(lists().lock().unwrap().databases.get(&server.container)) {
        return Ok(dbs);
    }
    let dbs = databases(server)?;
    lists()
        .lock()
        .unwrap()
        .databases
        .insert(server.container.clone(), (Instant::now(), dbs.clone()));
    Ok(dbs)
}

/// How long a server's asked: for its databases (within what Signal waits for the whole list), a database for its
/// tables' names, and for anything else.
const LISTING_S: u64 = 20;
const TABLES_S: u64 = 8;
/// How long the list of every server's databases waits for the others once one has said its own.
const LISTED_S: u64 = 5;
const POSTGRES_S: u64 = 30;
const ARANGO_S: u64 = 90;

/// psql's answer (-At) to sql, run in the server's container as its own user, in a read-only transaction (pg_query).
fn pg_query(server: &Server, database: &str, sql: &str, wait: u64) -> R<String> {
    let user = server.user();
    let psql = [
        "psql",
        "-X",
        "-q",
        "-U",
        user,
        "-d",
        database,
        "-At",
        "-v",
        "ON_ERROR_STOP=1",
        "-c",
        "begin transaction read only",
        "-c",
        sql,
        "-c",
        "rollback",
    ];
    if let Some(exec) = server.exec.as_ref().filter(|e| !e.is_empty()) {
        let mut argv: Vec<String> = exec.clone();
        argv.extend([
            "env".into(),
            "PGOPTIONS=-c default_transaction_read_only=on".into(),
        ]);
        argv.extend(psql.iter().map(|a| (*a).to_owned()));
        let out = procs::run(
            Command::new(&argv[0]).args(&argv[1..]),
            Some(b""),
            Some(Duration::from_secs(wait)),
        )
        .map_err(|e| {
            wording::say(
                "kube.kubectl_error",
                &[("error", json!(ran_said(&e, &argv[0])))],
            )
        })?;
        let stdout = crate::text::decode_text(&out.stdout)?;
        if out.returncode() != 0 {
            let stderr = crate::text::decode_text(&out.stderr)?;
            let said = if stderr.is_empty() { &stdout } else { &stderr };
            return Err(last_line(said).unwrap_or_else(|| {
                wording::say("kube.kubectl_exited", &[("code", json!(out.returncode()))])
            }));
        }
        return Ok(stdout);
    }
    let mut args = vec![
        "exec",
        "-e",
        "PGOPTIONS=-c default_transaction_read_only=on",
        &server.container,
    ];
    args.extend(psql);
    docker(&args, wait)
}

/// What a read-only JavaScript program prints (JSON, as T), run by arangosh in the server's container (arango_eval).
fn arango_eval<T: DeserializeOwned>(server: &Server, js: &str, wait: u64) -> R<T> {
    let mut argv: Vec<String> = match server.exec.as_ref().filter(|e| !e.is_empty()) {
        Some(exec) => exec.clone(),
        None => vec![
            deps::docker(),
            "exec".into(),
            "-i".into(),
            server.container.clone(),
        ],
    };
    let program = format!("(function () {{{js}\n}})();").replace('@', "@@");
    argv.extend([
        "sh".into(),
        "-c".into(),
        ARANGO_SH.into(),
        "sh".into(),
        program,
    ]);
    let out = procs::run(
        Command::new(&argv[0]).args(&argv[1..]),
        None,
        Some(Duration::from_secs(wait)),
    )
    .map_err(|e| format!("arangosh: {}", ran_said(&e, &argv[0])))?;
    let stdout = crate::text::decode_text(&out.stdout)?;
    let stderr = crate::text::decode_text(&out.stderr)?;
    let text = str::trim(&stdout);
    let start = text.find(['[', '{']);
    if out.returncode() != 0 || start.is_none() {
        let both = format!("{stderr}\n{stdout}");
        let lines: Vec<&str> = crate::text::splitlines(str::trim(&both))
            .into_iter()
            .filter(|l| !str::trim(l).is_empty())
            .collect();
        return Err(match lines.last() {
            Some(last) => regex!(r"^\S+ \[\d+\] \w+ \[\w+\] \{\w+\} ")
                .replace(last, "")
                .into_owned(),
            None => format!("arangosh exited with {}", out.returncode()),
        });
    }
    serde_json::from_str(&text[start.unwrap()..]).map_err(|e| format!("arangosh: {e}"))
}

/// A server's databases (pg_databases): each of postgres, template1 and its user's tried in turn.
fn databases(server: &Server) -> R<Vec<String>> {
    if server.arango() {
        return arango_eval(server, "print(JSON.stringify(db._databases()));", LISTING_S);
    }
    let sql = "select datname from pg_database where not datistemplate and datallowconn order by 1";
    let (began, mut why) = (Instant::now(), String::new());
    for db in ["postgres", "template1", server.user()] {
        // (one that doesn't answer won't for another of its databases)
        if began.elapsed().as_secs() >= LISTING_S {
            break;
        }
        match pg_query(server, db, sql, LISTING_S) {
            Ok(out) => return Ok(crate::text::words(&out).into_iter().map(str::to_owned).collect()),
            Err(e) => why = e,
        }
    }
    Err(why)
}

fn server_of(container: &Option<String>) -> R<Server> {
    servers_cached()?
        .into_iter()
        .find(|s| Some(&s.container) == container.as_ref())
        .ok_or_else(|| say("databases.no_postgres"))
}

/// Each server's databases, all asked at once, and why one had none to say. One that hasn't answered a while after
/// another has goes by its last list, or is left out: its answer's kept for the next to ask.
fn each_list(servers: &[Server], most: Duration, read: impl Fn(&Server) -> R<Vec<String>> + Clone + Send + 'static) -> (BTreeMap<String, Vec<String>>, Option<String>) {
    let (tx, rx) = std::sync::mpsc::channel();
    for server in servers.iter().cloned() {
        let (tx, read) = (tx.clone(), read.clone());
        std::thread::spawn(move || {
            let list = read(&server);
            let _ = tx.send((server.container, list));
        });
    }
    drop(tx);
    let (until, mut dbs, mut why) = (Instant::now() + most, BTreeMap::new(), None);
    loop {
        let said = match dbs.is_empty() {
            true => rx.recv().ok(),
            false => rx.recv_timeout(until.saturating_duration_since(Instant::now())).ok(),
        };
        match said {
            Some((container, Ok(list))) => drop(dbs.insert(container, list)),
            Some((_, Err(e))) => why = why.or(Some(e)),
            None => break,
        }
    }
    let kept = lists().lock().unwrap();
    for server in servers {
        if !dbs.contains_key(&server.container) && let Some((_, list)) = kept.databases.get(&server.container) {
            dbs.insert(server.container.clone(), list.clone());
        }
    }
    (dbs, why)
}

fn servers_answer(reply: wire::DatabasesReply) -> wire::DatabasesReply {
    let read = || -> R<wire::DatabasesReply> {
        let servers = servers_cached()?;
        if servers.is_empty() {
            if let Some(missing) = deps::missing("docker") {
                return Ok(wire::DatabasesReply {
                    missing: Some(missing),
                    ..reply.clone()
                });
            }
            return Ok(wire::DatabasesReply {
                error: Some(say("databases.no_postgres")),
                ..reply.clone()
            });
        }
        let listed = servers
            .iter()
            .map(|s| wire::DbServer {
                container: s.container.clone(),
                engine: Some(if s.arango() { "arango" } else { "postgres" }.to_owned()),
                version: Some(s.version.clone()),
            })
            .collect();
        let (dbs, why) = each_list(&servers, Duration::from_secs(LISTED_S), databases_cached);
        Ok(wire::DatabasesReply {
            servers: Some(listed),
            // (none could say: why, with the servers there are)
            error: why.filter(|_| dbs.is_empty()).map(|why| wording::say("databases.docker_unreachable", &[("why", json!(why))])),
            databases: Some(dbs),
            ..reply.clone()
        })
    };
    read().unwrap_or_else(|e| match deps::missing("docker") {
        Some(missing) => wire::DatabasesReply {
            missing: Some(missing),
            ..reply.clone()
        },
        None => wire::DatabasesReply {
            error: Some(wording::say(
                "databases.docker_unreachable",
                &[("why", json!(e))],
            )),
            ..reply.clone()
        },
    })
}

/// A name a running database has: a table's or collection's, or a database's own.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Place {
    pub name: String,
    pub table: bool,
    pub database: String,
    pub container: String,
    pub engine: &'static str,
}

/// The names, kept: those had stay while they're read again.
#[derive(Default)]
struct Names {
    at: Option<Instant>,
    /// Every one was read (one that wasn't is tried again sooner).
    all: bool,
    reading: bool,
    places: Arc<Vec<Place>>,
}

/// Every table and collection (and database) not in a server's own postgres database, those read so far, and whether
/// the first read of them is still on. Never waits for one.
pub(crate) fn names() -> (Arc<Vec<Place>>, bool) {
    static NAMES: OnceLock<Arc<Mutex<Names>>> = OnceLock::new();
    names_read(NAMES.get_or_init(Default::default), read_names)
}

fn names_read(names: &Arc<Mutex<Names>>, read: impl FnOnce(&(dyn Fn(Vec<Place>) + Sync)) -> bool + Send + 'static) -> (Arc<Vec<Place>>, bool) {
    let mut kept = names.lock().unwrap();
    let keep = if kept.all { NAMES_S } else { LISTS_S };
    if !kept.reading && kept.at.is_none_or(|at| at.elapsed().as_secs_f64() >= keep) {
        kept.reading = true;
        let (names, first) = (names.clone(), kept.at.is_none());
        std::thread::spawn(move || {
            let last = Mutex::new(Vec::new());
            let all = read(&|places| {
                if first {
                    names.lock().unwrap().places = Arc::new(places.clone());
                }
                *last.lock().unwrap() = places;
            });
            *names.lock().unwrap() = Names { at: Some(Instant::now()), all, reading: false, places: Arc::new(last.into_inner().unwrap()) };
        });
    }
    (kept.places.clone(), kept.reading && kept.at.is_none())
}

/// Reads them, the servers side by side, telling of all there are, in the servers' order, as each database's come.
fn read_names(tell: &(dyn Fn(Vec<Place>) + Sync)) -> bool {
    let Ok(servers) = servers_cached() else { return false };
    let found = Mutex::new(vec![Vec::new(); servers.len()]);
    std::thread::scope(|scope| {
        let each: Vec<_> = servers.iter().enumerate().map(|(i, server)| {
            let found = &found;
            scope.spawn(move || {
                let add = |database: &str, tables: Vec<String>| {
                    let place = |name: &str, table| Place {
                        name: name.to_owned(),
                        table,
                        database: database.to_owned(),
                        container: server.container.clone(),
                        engine: if server.arango() { "ArangoDB" } else { "Postgres" },
                    };
                    let mut found = found.lock().unwrap();
                    found[i].push(place(database, false));
                    found[i].extend(tables.iter().map(|t| place(t, true)));
                    tell(found.concat());
                };
                if server.arango() {
                    let all = arango_eval::<BTreeMap<String, Vec<String>>>(server, ARANGO_NAMES_JS, LISTING_S);
                    return all.map(|all| all.into_iter().for_each(|(db, tables)| add(&db, tables))).is_ok();
                }
                let Ok(databases) = databases_cached(server) else { return false };
                databases.iter().filter(|db| *db != "postgres").fold(true, |all, db| {
                    let tables = pg_query(server, db, PG_NAMES_SQL, TABLES_S);
                    all & tables.map(|said| add(db, crate::text::words(&said).into_iter().map(str::to_owned).collect())).is_ok()
                })
            })
        }).collect();
        // (every one waited for, whatever the first says)
        each.into_iter().map(|h| h.join().unwrap_or(false)).fold(true, |all, one| all & one)
    })
}

type Tables = Vec<((String, String), wire::DbTable)>;
type Schema = (Tables, Vec<wire::DbLink>);

fn position(tables: &Tables, key: &(String, String)) -> Option<usize> {
    tables.iter().position(|(k, _)| k == key)
}

/// The column named name of the table at key: (its table's index, its own).
fn column_at(tables: &Tables, key: &(String, String), name: &str) -> Option<(usize, usize)> {
    let i = position(tables, key)?;
    let j = tables[i]
        .1
        .columns
        .as_ref()?
        .iter()
        .rposition(|c| c.name == name)?;
    Some((i, j))
}

fn column(tables: &mut Tables, (i, j): (usize, usize)) -> &mut wire::DbColumn {
    &mut tables[i].1.columns.as_mut().unwrap()[j]
}

/// PG_SCHEMA_SQL's answer.
#[derive(Default, Deserialize)]
struct PgRaw {
    #[serde(default)]
    tables: Vec<PgTable>,
    #[serde(default)]
    columns: Vec<PgColumn>,
    #[serde(default)]
    pks: Vec<PgKey>,
    #[serde(default)]
    fks: Vec<PgKey>,
}

#[derive(Default, Deserialize)]
struct PgTable {
    #[serde(default)]
    s: Option<Said>,
    #[serde(default)]
    t: Option<Said>,
    #[serde(default)]
    rows: Option<Loose<f64>>,
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Default, Deserialize)]
struct PgColumn {
    #[serde(default)]
    s: Option<Said>,
    #[serde(default)]
    t: Option<Said>,
    #[serde(default)]
    c: Option<Said>,
    #[serde(rename = "type", default)]
    kind: Option<Said>,
    #[serde(default)]
    null: Option<bool>,
}

/// A primary key's column (s, t, c), or a foreign key's and the column it refers to (rs, rt, rc).
#[derive(Default, Deserialize)]
struct PgKey {
    #[serde(default)]
    s: Option<Said>,
    #[serde(default)]
    t: Option<Said>,
    #[serde(default)]
    c: Option<Said>,
    #[serde(default)]
    rs: Option<Said>,
    #[serde(default)]
    rt: Option<Said>,
    #[serde(default)]
    rc: Option<Said>,
}

fn new_column(name: &str, kind: &str, null: Option<bool>, pk: bool) -> wire::DbColumn {
    wire::DbColumn {
        name: name.to_owned(),
        r#type: Some(kind.to_owned()),
        null,
        pk: Some(pk),
        fk: Some(None),
    }
}

/// A table's row count as said (0 if none).
fn rows_said(rows: &Option<Loose<f64>>) -> i64 {
    rows.as_ref().and_then(Loose::get).map_or(0, |r| *r as i64)
}

/// PG_SCHEMA_SQL's answer as tables (their columns, keys marked) and foreign-key links (pg_normalize).
fn pg_normalize(raw: &PgRaw) -> Schema {
    let mut tables: Tables = Vec::new();
    for t in &raw.tables {
        let key = (said(&t.s).to_owned(), said(&t.t).to_owned());
        let table = wire::DbTable {
            schema: key.0.clone(),
            name: key.1.clone(),
            kind: Some(t.kind.clone().unwrap_or_else(|| "r".into())),
            rows: Some(rows_said(&t.rows).into()),
            columns: Some(vec![]),
        };
        match position(&tables, &key) {
            Some(i) => tables[i].1 = table,
            None => tables.push((key, table)),
        }
    }
    for c in &raw.columns {
        if let Some(i) = position(&tables, &(said(&c.s).to_owned(), said(&c.t).to_owned())) {
            let col = new_column(said(&c.c), said(&c.kind), c.null, false);
            tables[i].1.columns.as_mut().unwrap().push(col);
        }
    }
    for k in &raw.pks {
        if let Some(at) = column_at(
            &tables,
            &(said(&k.s).to_owned(), said(&k.t).to_owned()),
            said(&k.c),
        ) {
            column(&mut tables, at).pk = Some(true);
        }
    }
    let mut links = Vec::new();
    for k in &raw.fks {
        let src = (said(&k.s).to_owned(), said(&k.t).to_owned());
        let dst = (said(&k.rs).to_owned(), said(&k.rt).to_owned());
        if position(&tables, &dst).is_some()
            && let Some(at) = column_at(&tables, &src, said(&k.c))
        {
            let fk = if k.rs != k.s {
                format!("{}.{}.{}", dst.0, dst.1, said(&k.rc))
            } else {
                format!("{}.{}", dst.1, said(&k.rc))
            };
            column(&mut tables, at).fk = Some(Some(fk));
            links.push(wire::DbLink {
                from_schema: Some(src.0),
                from_table: src.1,
                from_column: Some(said(&k.c).to_owned()),
                to_schema: Some(dst.0),
                to_table: dst.1,
                to_column: Some(said(&k.rc).to_owned()),
            });
        }
    }
    (tables, links)
}

/// CalendarEvent → CALENDAR_EVENT.
fn snake(name: &str) -> String {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in name.chars() {
        if c.is_uppercase() && prev.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit()) {
            out.push('_');
        }
        out.push(c);
        prev = Some(c);
    }
    out.to_uppercase()
}

/// A relation's ends from its name, when it has no documents to tell (arango_guess_ends).
fn guess_ends(rel: &str, names: &[String]) -> (Option<String>, Option<String>) {
    let mut spelt: Vec<(String, String)> = Vec::new();
    for n in names.iter().filter(|n| !n.starts_with("r_")) {
        let key = snake(n.strip_prefix("e_").unwrap_or(n));
        match spelt.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = n.clone(),
            None => spelt.push((key, n.clone())),
        }
    }
    let words = rel.strip_prefix("r_").unwrap_or(rel).to_uppercase();
    let longest = |pick: &dyn Fn(&str) -> bool| -> Option<String> {
        let mut best: Option<&(String, String)> = None;
        for s in spelt.iter().filter(|(s, _)| pick(s)) {
            if best.is_none_or(|b| s.0.len() > b.0.len()) {
                best = Some(s);
            }
        }
        best.map(|(_, n)| n.clone())
    };
    let start = longest(&|s| words.starts_with(&format!("{s}_")));
    let end = longest(&|s| words.ends_with(&format!("_{s}")) && words != s);
    (start, end)
}

/// The arangosh schema program's answer (hostdb_arango.js's).
#[derive(Default, Deserialize)]
struct ArangoRaw {
    #[serde(default)]
    tables: Vec<ArangoTable>,
    #[serde(default)]
    links: Vec<ArangoLink>,
}

#[derive(Default, Deserialize)]
struct ArangoTable {
    #[serde(default)]
    name: Option<Said>,
    #[serde(default)]
    attrs: Vec<ArangoAttr>,
    #[serde(default)]
    sampled: Option<Loose<i64>>,
    #[serde(default)]
    count: Option<Loose<f64>>,
    #[serde(default)]
    edge: Option<Truthy>,
}

#[derive(Default, Deserialize)]
struct ArangoAttr {
    #[serde(default)]
    name: Option<Said>,
    #[serde(rename = "type", default)]
    kind: Option<Said>,
    #[serde(default)]
    k: Option<Loose<i64>>,
}

#[derive(Default, Deserialize)]
struct ArangoLink {
    #[serde(default)]
    rel: Option<Said>,
    #[serde(default)]
    from: Option<Said>,
    #[serde(default)]
    to: Option<Said>,
    #[serde(default)]
    from_attr: Option<Said>,
    #[serde(default)]
    to_attr: Option<Said>,
}

/// arangosh's schema answer as tables and links (arango_normalize).
fn arango_normalize(raw: &ArangoRaw) -> Schema {
    let ns = "collections".to_owned();
    let mut tables: Tables = Vec::new();
    for t in &raw.tables {
        let mut cols = vec![new_column("_key", "key", Some(false), true)];
        let mut seen: Vec<(String, Vec<&ArangoAttr>)> = Vec::new();
        for a in &t.attrs {
            let name = said(&a.name).to_owned();
            match seen.iter_mut().find(|(n, _)| *n == name) {
                Some(entry) => entry.1.push(a),
                None => seen.push((name, vec![a])),
            }
        }
        seen.sort_by_cached_key(|(n, _)| (n.starts_with('_'), n.to_lowercase()));
        let sampled = t
            .sampled
            .as_ref()
            .and_then(Loose::get)
            .copied()
            .unwrap_or(0);
        for (name, attrs) in &seen {
            if matches!(name.as_str(), "_key" | "_id" | "_rev") {
                continue;
            }
            let kind = |a: &ArangoAttr| a.kind.as_ref().map_or("null".to_owned(), |k| k.0.clone());
            let mut types: Vec<String> = attrs
                .iter()
                .map(|a| kind(a))
                .filter(|t| t != "null")
                .collect();
            types.sort();
            types.dedup();
            if types.is_empty() {
                types.push("null".into());
            }
            let present: i64 = attrs
                .iter()
                .filter(|a| kind(a) != "null")
                .map(|a| a.k.as_ref().and_then(Loose::get).copied().unwrap_or(0))
                .sum();
            cols.push(new_column(
                name,
                &types.join("|"),
                Some(present < sampled),
                false,
            ));
        }
        let name = said(&t.name).to_owned();
        let table = wire::DbTable {
            schema: ns.clone(),
            name: name.clone(),
            kind: Some(
                if t.edge.is_some_and(|e| e.0) {
                    "e"
                } else {
                    "r"
                }
                .into(),
            ),
            rows: Some(rows_said(&t.count).into()),
            columns: Some(cols),
        };
        let key = (ns.clone(), name);
        match position(&tables, &key) {
            Some(i) => tables[i].1 = table,
            None => tables.push((key, table)),
        }
    }
    let names: Vec<String> = tables.iter().map(|((_, n), _)| n.clone()).collect();
    let mut links = Vec::new();
    for l in &raw.links {
        let rel = said(&l.rel).to_owned();
        let Some(ri) = position(&tables, &(ns.clone(), rel.clone())) else {
            continue;
        };
        let ends = if !said(&l.from).is_empty() && !said(&l.to).is_empty() {
            (Some(said(&l.from).to_owned()), Some(said(&l.to).to_owned()))
        } else {
            guess_ends(&rel, &names)
        };
        for (attr, target) in [(&l.from_attr, ends.0), (&l.to_attr, ends.1)] {
            let Some(target) = target else { continue };
            let Some(ti) = position(&tables, &(ns.clone(), target.clone())) else {
                continue;
            };
            let attr = attr.as_ref().map_or("null".to_owned(), |a| a.0.clone());
            let has_id = tables[ti]
                .1
                .columns
                .iter()
                .flatten()
                .any(|c| c.name == "id");
            let key = if has_id && !attr.starts_with('_') {
                "id"
            } else {
                "_key"
            };
            let cols = tables[ri].1.columns.as_mut().unwrap();
            let j = match cols.iter().position(|c| c.name == attr) {
                Some(j) => j,
                None => {
                    cols.push(new_column(&attr, "id", Some(false), false));
                    cols.len() - 1
                }
            };
            cols[j].fk = Some(Some(format!("{target}.{key}")));
            links.push(wire::DbLink {
                from_schema: Some(ns.clone()),
                from_table: rel.clone(),
                from_column: Some(attr),
                to_schema: Some(ns.clone()),
                to_table: target,
                to_column: Some(key.to_owned()),
            });
        }
    }
    (tables, links)
}

/// What's being read, by what it's of: asked for again meanwhile, it's the same read that's waited for.
type Reading<T> = Mutex<HashMap<(String, String), Arc<OnceLock<R<T>>>>>;

fn read_once<T: Clone>(reading: &Reading<T>, key: &(String, String), read: impl FnOnce() -> R<T>) -> R<T> {
    let one = reading.lock().unwrap().entry(key.clone()).or_default().clone();
    let got = one.get_or_init(|| {
        let got = read();
        reading.lock().unwrap().remove(key);
        got
    });
    got.clone()
}

/// A database's schema, kept a minute (pg_schema).
fn schema(server: &Server, database: &str) -> R<Arc<Schema>> {
    static KEPT: OnceLock<Mutex<HashMap<(String, String), (Instant, Arc<Schema>)>>> =
        OnceLock::new();
    static READING: OnceLock<Reading<Arc<Schema>>> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let key = (server.container.clone(), database.to_owned());
    if let Some((at, schema)) = kept.lock().unwrap().get(&key)
        && at.elapsed().as_secs_f64() < SCHEMA_S
    {
        return Ok(schema.clone());
    }
    read_once(READING.get_or_init(Default::default), &key, || {
        let got = Arc::new(schema_read(server, database)?);
        kept.lock().unwrap().insert(key.clone(), (Instant::now(), got.clone()));
        Ok(got)
    })
}

fn schema_read(server: &Server, database: &str) -> R<Schema> {
    if server.arango() {
        let js = format!(
            "var DATABASE = {};{ARANGO_SCHEMA_JS}",
            crate::text::json_str(&json!(database))
        );
        Ok(arango_normalize(&arango_eval(server, &js, ARANGO_S)?))
    } else {
        let out = pg_query(server, database, PG_SCHEMA_SQL, POSTGRES_S)?;
        let raw: PgRaw = serde_json::from_str(if out.is_empty() { "{}" } else { &out })
            .map_err(|e| e.to_string())?;
        Ok(pg_normalize(&raw))
    }
}

/// A row of a database's own: its columns' values, whatever they are (free form, the database's data).
type DbRow = Map<String, Value>;

/// Rows with the values of secret-looking columns hidden (pg_mask).
fn mask(rows: Vec<DbRow>) -> Vec<DbRow> {
    let secret =
        regex!(r"(?i)pass|secret|token|api_?key|private|hash|salt|otp|credential|session_key");
    rows.into_iter()
        .map(|row| {
            row.into_iter()
                .map(|(k, v)| {
                    let v = if secret.is_match(&k) && !v.is_null() {
                        json!("•••")
                    } else {
                        v
                    };
                    (k, v)
                })
                .collect()
        })
        .collect()
}

fn quote(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

/// A table's first rows, read-only (pg_rows, arango_rows).
fn rows_of(
    server: &Server,
    database: &str,
    schema: &Option<String>,
    table: &Option<String>,
) -> R<Vec<DbRow>> {
    if server.arango() {
        let js = format!(
            "db._useDatabase({}); print(JSON.stringify(db._query(\"FOR d IN @@c LIMIT 50 RETURN UNSET(d, '_id', '_rev')\", {{\"@c\": {}}}).toArray()));",
            crate::text::json_str(&json!(database)),
            crate::text::json_str(&json!(table))
        );
        let rows: Vec<Loose<DbRow>> = arango_eval(server, &js, ARANGO_S)?;
        let rows = rows
            .into_iter()
            .map(|r| {
                r.into_is()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(k, v)| {
                        let v = if v.is_object() || v.is_array() {
                            json!(crate::text::json_str(&v))
                        } else {
                            v
                        };
                        (k, v)
                    })
                    .collect()
            })
            .collect();
        return Ok(mask(rows));
    }
    let (Some(schema), Some(table)) = (schema, table) else {
        return Err("missing schema or table name".into());
    };
    let sql = format!(
        "select coalesce(json_agg(r), '[]') from (select * from {}.{} limit 50) r",
        quote(schema),
        quote(table)
    );
    let out = pg_query(server, database, &sql, POSTGRES_S)?;
    Ok(mask(pg_rows(&out)?))
}

/// json_agg's answer: the rows.
fn pg_rows(out: &str) -> R<Vec<DbRow>> {
    let rows: Vec<Loose<DbRow>> =
        serde_json::from_str(if out.is_empty() { "[]" } else { out }).map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|r| r.into_is().unwrap_or_default())
        .collect())
}

/// Why a query can't be run, if it can't: Postgres's only, one statement that reads, calling nothing that reaches
/// outside the database.
fn query_refused(server: &Server, sql: &str) -> Option<String> {
    if server.arango() {
        return Some(say("databases.query_postgres"));
    }
    if sql.is_empty() {
        return Some(say("databases.query_empty"));
    }
    if sql.contains(';') {
        return Some(say("databases.query_one"));
    }
    let refused = regex!(
        r#"(?i)\b(pg_read_\w*file|pg_ls_\w+|pg_stat_file|pg_file_\w+|pg_logdir_ls|lo_import|lo_export|pg_terminate_backend|pg_cancel_backend|pg_signal_backend|pg_log_backend_memory_contexts|pg_reload_conf|pg_rotate_logfile|pg_promote|pg_switch_wal|pg_wal_replay_\w+|pg_create_\w+|pg_drop_\w+|pg_copy_\w+|pg_replication_\w+|pg_logical_\w+|pg_backup_\w+|pg_start_backup|pg_stop_backup|pg_stat_reset\w*|pg_import_system_collations|binary_upgrade_\w+|set_config|dblink(?:_\w+)?|query_to_xml\w*|cursor_to_xml\w*|ts_stat|ts_rewrite)\b|\bu&""#
    );
    refused
        .find(sql)
        .map(|m| wording::say("databases.query_refused", &[("name", json!(m.as_str()))]))
}

/// A query's rows, read-only, one statement that reads, run as a subquery (pg_select).
fn select(server: &Server, database: &str, sql: &Option<String>, limit: i64) -> R<Vec<DbRow>> {
    let sql = sql.as_deref().unwrap_or_default();
    let sql = str::trim(str::trim(sql).trim_end_matches(';'));
    if let Some(refused) = query_refused(server, sql) {
        return Err(refused);
    }
    let wrapped = format!(
        "select coalesce(json_agg(r), '[]') from (select * from (\n{sql}\n) q limit {limit}) r"
    );
    let out = pg_query(server, database, &wrapped, POSTGRES_S)?;
    Ok(mask(pg_rows(&out)?))
}

/// A row as the phone's table shows it: null, JSON for an object or a list, else its text.
/// (any JSON: a database row's values, the database's own; the wire's row is any JSON in the schema)
fn shown(row: &DbRow) -> BTreeMap<String, Value> {
    row.iter()
        .map(|(k, v)| {
            // (the reply's rows: the schema's any JSON, here a text or null)
            let v = match v {
                Value::Null => Value::Null,
                Value::Object(_) | Value::Array(_) => json!(crate::text::json_str(v)),
                other => json!(crate::text::str_of(other)),
            };
            (k.clone(), v)
        })
        .collect()
}

/// The answer to a databases request (but its req).
pub(crate) fn answer(_host: &Host, msg: &wire::Databases) -> wire::DatabasesReply {
    use wire::DatabasesWhat as What;
    let what = msg
        .what
        .and_then(|w| serde_json::to_string(&w).ok())
        .map(|w| w.trim_matches('"').to_owned());
    let reply = wire::DatabasesReply {
        what,
        ..Default::default()
    };
    let database = msg.database.as_deref().unwrap_or_default();
    let shown_rows = |rows: Vec<DbRow>| Some(rows.iter().map(shown).collect());
    let result = match msg.what {
        Some(What::Servers) => return servers_answer(reply),
        Some(What::Schema) => (|| -> R<wire::DatabasesReply> {
            let started = Instant::now();
            let got = schema(&server_of(&msg.container)?, database)?;
            let mut tables = got.0.clone();
            tables.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(wire::DatabasesReply {
                took: Some(crate::state::number(started.elapsed().as_secs_f64())),
                tables: Some(tables.into_iter().map(|(_, t)| t).collect()),
                links: Some(got.1.clone()),
                ..reply.clone()
            })
        })(),
        Some(What::Query) => server_of(&msg.container).and_then(|server| {
            let rows = select(
                &server,
                database,
                &msg.sql,
                constants::QUERY_ROWS_MAX as i64,
            )?;
            Ok(wire::DatabasesReply {
                rows: shown_rows(rows),
                ..reply.clone()
            })
        }),
        Some(What::Rows) => server_of(&msg.container).and_then(|server| {
            let rows = rows_of(&server, database, &msg.schema, &msg.table)?;
            Ok(wire::DatabasesReply {
                rows: shown_rows(rows),
                ..reply.clone()
            })
        }),
        None => Err("databases takes servers, schema, rows or query".to_owned()),
    };
    result.unwrap_or_else(|e| wire::DatabasesReply {
        error: Some(e),
        ..reply
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_asked_for_while_its_read_is_read_once() {
        let (reading, key, reads) = (Reading::<u32>::default(), ("pg".to_owned(), "shop".to_owned()), Mutex::new(0));
        let read = || {
            // (the other's asked by now: it holds what's being read too)
            while reading.lock().unwrap().get(&key).is_none_or(|one| Arc::strong_count(one) < 3) {
                std::thread::yield_now();
            }
            *reads.lock().unwrap() += 1;
            Ok(*reads.lock().unwrap())
        };
        let got: Vec<_> = std::thread::scope(|scope| {
            let each = [(); 2].map(|()| scope.spawn(|| read_once(&reading, &key, read)));
            each.map(|one| one.join().unwrap()).into()
        });
        assert_eq!(got, [Ok(1), Ok(1)]);
        assert_eq!(read_once(&reading, &key, || Err("gone".into())), Err("gone".into()), "read anew the next time");
    }

    #[test]
    fn a_server_that_doesnt_answer_holds_up_no_others_list() {
        let server = |container: &str| Server { container: container.into(), engine: Engine::Arango, version: String::new(), exec: None };
        let (servers, (tx, rx)) = ([server("t724-quick"), server("t724-hung"), server("t724-known")], std::sync::mpsc::channel::<()>());
        let rx = Arc::new(Mutex::new(rx));
        lists().lock().unwrap().databases.insert("t724-known".into(), (Instant::now(), vec!["shop".into()]));
        let hung = rx.clone();
        let read = move |server: &Server| match server.container.as_str() {
            "t724-quick" => Ok(vec!["books".to_owned()]),
            _ => {
                let _ = hung.lock().unwrap().recv();
                Err("no answer".to_owned())
            }
        };
        let (dbs, why) = each_list(&servers, Duration::from_millis(50), read);
        assert_eq!(dbs, BTreeMap::from([("t724-quick".into(), vec!["books".into()]), ("t724-known".into(), vec!["shop".into()])]), "one known goes by its last");
        assert_eq!(why, None);
        drop(tx);
        // (none has said: the first is waited for, and why there's none is said)
        let (dbs, why) = each_list(&servers[1..2], Duration::ZERO, |_: &Server| {
            std::thread::sleep(Duration::from_millis(50));
            Err("no answer".to_owned())
        });
        assert!(dbs.is_empty());
        assert_eq!(why.as_deref(), Some("no answer"));
    }

    #[test]
    fn a_database_that_doesnt_answer_holds_up_no_names() {
        let place = |name: &str| Place { name: name.into(), table: true, database: "shop".into(), container: "pg".into(), engine: "Postgres" };
        let (names, (tx, rx)) = (Arc::new(Mutex::new(Names::default())), std::sync::mpsc::channel::<Option<&str>>());
        let (told, tells) = std::sync::mpsc::channel();
        let slow = move |tell: &(dyn Fn(Vec<Place>) + Sync)| {
            for said in rx {
                let Some(name) = said else { return false };
                tell(vec![place(name)]);
                told.send(()).unwrap();
            }
            true
        };
        assert_eq!(names_read(&names, slow), (Arc::default(), true), "said at once, and that more's to come");
        tx.send(Some("orders")).unwrap();
        tells.recv().unwrap();
        let again = |_: &(dyn Fn(Vec<Place>) + Sync)| unreachable!();
        let (had, coming) = names_read(&names, again);
        assert!(coming && had[0].name == "orders", "each as it's read");
        // (one couldn't be read: those had stay, and it's not tried again at once)
        tx.send(None).unwrap();
        while names.lock().unwrap().reading {
            std::thread::yield_now();
        }
        let (had, coming) = names_read(&names, again);
        assert!(!coming && had.len() == 1);
    }

    /// What recorded docker and kubectl output, and queries, come out as: kept in hostdb_golden.json (written by the
    /// code before its typing, BaudeInternal#618) to be the same.
    #[test]
    fn what_docker_and_kubectl_say_comes_out_as_it_did() {
        let inspect = [
            r#""/pg" "postgres:16" ["PG_MAJOR=16","POSTGRES_USER=app","PATH=/bin"]"#,
            r#""/pg2" "registry.io/lib/postgis/postgis:15-3.4@sha256:abc" ["PGDATA=/var/lib/x","POSTGRES_USER="]"#,
            r#""/arango" "arangodb:3.11" null"#,
            r#""/web" "nginx" ["A=1"]"#,
            r#"bad line"#,
            r#""/x" 5 []"#,
        ]
        .join("\n");
        let pods = serde_json::to_string(&json!({"items": [
            {"metadata": {"namespace": "db", "name": "pg-0"}, "status": {"phase": "Running"}, "spec": {"containers": [
                {"name": "pg", "image": "postgres:16.2", "env": [{"name": "POSTGRES_USER", "value": "a"},
                    {"name": "POSTGRES_USER", "valueFrom": {}}, {"name": "POSTGRES_USER", "value": "b"}]},
                {"name": "side", "image": "busybox"}]}},
            {"metadata": {"namespace": "db", "name": "ar-0"}, "status": {"phase": "Running"},
                "spec": {"containers": [{"name": "ar", "image": "arangodb/arangodb:3.12"}]}},
            {"metadata": {"namespace": "db", "name": "old"}, "status": {"phase": "Pending"},
                "spec": {"containers": [{"name": "pg", "image": "postgres"}]}},
            5]}))
        .unwrap();
        let arango = Server {
            container: "a".into(),
            engine: Engine::Arango,
            version: String::new(),
            exec: None,
        };
        let pg = Server {
            container: "p".into(),
            engine: Engine::Postgres { user: "u".into() },
            version: String::new(),
            exec: None,
        };
        let sql = |s: &str| Some(s.to_owned());
        let selects: Vec<Value> = [
            (&arango, sql("select 1")),
            (&pg, sql("")),
            (&pg, None),
            (&pg, sql("select 1; select 2")),
            (&pg, sql("select pg_read_file('/etc/passwd')")),
            (&pg, sql("select U&\"x\"")),
        ]
        .iter()
        .map(|(server, sql)| json!(select(server, "d", sql, 10).err()))
        .collect();
        // (each server as the code before its typing kept it)
        let as_kept = |servers: Vec<Server>| -> Vec<Value> {
            servers
                .iter()
                .map(|s| {
                    let mut v = match &s.engine {
                        Engine::Arango => json!({"container": s.container, "engine": "arango", "version": s.version}),
                        Engine::Postgres { user } => json!({"container": s.container, "user": user, "version": s.version}),
                    };
                    if let Some(exec) = &s.exec {
                        v["exec"] = json!(exec);
                    }
                    v
                })
                .collect()
        };
        let got = json!({"docker": as_kept(docker_servers_of(&inspect)),
            "k8s": as_kept(k8s_servers_of("kind-dev", "kubectl", &pods)),
            "empty": as_kept(k8s_servers_of("c", "kubectl", "")), "selects": selects});
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hostdb_golden.json");
        if std::env::var_os("GOLDEN_WRITE").is_some() {
            std::fs::write(&path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
        }
        let want: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(got, want);
    }

    fn out((tables, links): Schema) -> Value {
        let mut tables = tables;
        tables.sort_by(|a, b| a.0.cmp(&b.0));
        json!({"tables": tables.iter().map(|(_, t)| t).collect::<Vec<_>>(), "links": links})
    }

    /// The schema and the masked rows made of recorded answers.
    #[test]
    fn normalized_as_expected() {
        let fixture: Value = serde_json::from_str(include_str!("hostdb_fixture.json")).unwrap();
        let raw: PgRaw = serde_json::from_value(fixture["raw"].clone()).unwrap();
        assert_eq!(out(pg_normalize(&raw)), fixture["pg"]);
        let raw: ArangoRaw = serde_json::from_value(fixture["araw"].clone()).unwrap();
        assert_eq!(out(arango_normalize(&raw)), fixture["arango"]);
        let rows: Vec<DbRow> = serde_json::from_value(fixture["rows"].clone()).unwrap();
        let masked: Vec<_> = mask(rows).iter().map(shown).collect();
        assert_eq!(json!(masked), fixture["masked"]);
    }
}
