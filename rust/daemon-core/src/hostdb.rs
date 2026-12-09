//! The running databases here, read for a head elsewhere (baudelib/hostdb.py, with schemadata.py and lookupkube.py's
//! database finders): the Postgres and ArangoDB servers Docker and the local clusters have, and their databases
//! (servers); a database's tables and foreign keys (schema); a table's first rows (rows); a query's rows (query). Read
//! with psql or arangosh inside each server's container (docker exec, kubectl exec), read-only, a secret-looking
//! column's values masked.

use std::{
    collections::HashMap,
    process::Command,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use baude_wire::constants;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{
    deps,
    hostkube::kubeconfig::{kube_contexts, kube_get_t, kube_local, kube_tool, on_forget},
    hostops::Answer,
    procs,
    server::Host,
    state::{text, truthy},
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

/// The program that reads a database's collections (schemadata.ARANGO_SCHEMA_JS, as it is).
const ARANGO_SCHEMA_JS: &str = include_str!("hostdb_arango.js");

const LISTS_S: f64 = 30.0;
const SCHEMA_S: f64 = 60.0;

macro_rules! regex {
    ($pattern:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($pattern).expect("pattern"))
    }};
}

/// What went wrong reading a database: Python's RuntimeError (or ValueError), said as it is.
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

fn docker_exe() -> String {
    deps::program("docker").map_or("docker".to_owned(), |p| p.to_string_lossy().into_owned())
}

/// docker's output, or a RuntimeError's text: the last line it said (lookupkube._docker).
fn docker(args: &[&str], timeout: u64) -> R<String> {
    if deps::hidden_has("docker") {
        return Err("docker: not found".into());
    }
    let exe = docker_exe();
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

/// The database servers in running containers (pg_docker_servers).
fn docker_servers() -> R<Vec<Value>> {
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

/// docker inspect's lines (name, image, env) as the database servers among them.
fn docker_servers_of(text: &str) -> Vec<Value> {
    let mut servers = Vec::new();
    for line in crate::text::splitlines(text) {
        let mut parts = line.splitn(3, ' ');
        let (Some(name), Some(image), Some(env)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(Value::String(name)), Ok(Value::String(image)), Ok(env)) = (
            serde_json::from_str(name),
            serde_json::from_str(image),
            serde_json::from_str::<Value>(env),
        ) else {
            continue;
        };
        let env: HashMap<String, String> = env
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|e| e.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
            .collect();
        let (repo, tag) = image_parts(&image);
        let name = name.trim_start_matches('/');
        if repo == "arangodb" {
            servers.push(json!({"container": name, "engine": "arango", "version": tag}));
        } else if env.contains_key("PG_MAJOR") || env.contains_key("PGDATA") {
            let user = env
                .get("POSTGRES_USER")
                .filter(|u| !u.is_empty())
                .cloned()
                .unwrap_or_else(|| "postgres".into());
            let version = env.get("PG_MAJOR").cloned().unwrap_or_default();
            servers.push(json!({"container": name, "user": user, "version": version}));
        }
    }
    servers.sort_by(|a, b| a["container"].as_str().cmp(&b["container"].as_str()));
    servers
}

/// Postgres and ArangoDB in running pods of local Kubernetes clusters (pg_k8s_servers).
fn k8s_servers() -> Vec<Value> {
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
    out.sort_by(|a, b| a["container"].as_str().cmp(&b["container"].as_str()));
    out
}

/// A context's kubectl get pods -o json as the database servers in its running pods.
fn k8s_servers_of(context: &str, kubectl: &str, pods: &str) -> Vec<Value> {
    let pods = serde_json::from_str::<Value>(if pods.is_empty() { "{}" } else { pods })
        .ok()
        .and_then(|v| v["items"].as_array().cloned())
        .unwrap_or_default();
    let c = (context,);
    let mut out = Vec::new();
    {
        for p in pods {
            if p["status"]["phase"] != "Running" {
                continue;
            }
            let ns = p["metadata"]["namespace"].as_str().unwrap_or_default();
            let pod = p["metadata"]["name"].as_str().unwrap_or_default();
            for ctr in p["spec"]["containers"].as_array().into_iter().flatten() {
                let (repo, tag) = image_parts(ctr["image"].as_str().unwrap_or_default());
                let cname = ctr["name"].as_str().unwrap_or_default();
                let exec = json!([
                    kubectl,
                    "--context",
                    c.0,
                    "exec",
                    "-i",
                    "-n",
                    ns,
                    pod,
                    "-c",
                    cname,
                    "--"
                ]);
                let container = format!("{}/{ns}/{pod}", c.0);
                if repo == "arangodb" {
                    out.push(json!({"container": container, "engine": "arango", "version": tag, "exec": exec}));
                    continue;
                }
                if !matches!(repo.as_str(), "postgres" | "postgresql" | "postgis") {
                    continue;
                }
                let user = ctr["env"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| e["value"].is_string() && e["name"] == "POSTGRES_USER")
                    .last()
                    .and_then(|e| e["value"].as_str())
                    .filter(|u| !u.is_empty())
                    .unwrap_or("postgres")
                    .to_owned();
                let version = regex!(r"^\d+")
                    .find(&tag)
                    .map_or("", |m| m.as_str())
                    .to_owned();
                out.push(
                    json!({"container": container, "user": user, "version": version, "exec": exec}),
                );
            }
        }
    }
    out
}

/// Every server Baude can read, Docker's and the local clusters' asked at once; an error only if there are none and
/// Docker couldn't be asked (pg_servers).
fn servers() -> R<Vec<Value>> {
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

/// The lists kept half a minute (lookupkube.PG_LISTS): "servers", and each server's databases.
fn lists() -> &'static Mutex<HashMap<String, (Instant, Value)>> {
    static LISTS: OnceLock<Mutex<HashMap<String, (Instant, Value)>>> = OnceLock::new();
    LISTS.get_or_init(|| {
        // (a local cluster gone from the kubeconfig: what's kept of its servers and databases let go of)
        on_forget(|_name, server| {
            if kube_local(Some(server)) {
                lists().lock().unwrap().clear();
            }
        });
        Mutex::default()
    })
}

fn kept(key: &str, read: impl Fn() -> R<Value>) -> R<Value> {
    if let Some((at, value)) = lists().lock().unwrap().get(key)
        && at.elapsed().as_secs_f64() < LISTS_S
    {
        return Ok(value.clone());
    }
    let value = read()?;
    lists()
        .lock()
        .unwrap()
        .insert(key.to_owned(), (Instant::now(), value.clone()));
    Ok(value)
}

fn servers_cached() -> R<Vec<Value>> {
    Ok(kept("servers", || servers().map(Value::Array))?
        .as_array()
        .cloned()
        .unwrap_or_default())
}

/// psql's answer (-At) to sql, run in the server's container as its own user, in a read-only transaction (pg_query).
fn pg_query(server: &Value, database: &str, sql: &str) -> R<String> {
    let user = server["user"].as_str().unwrap_or_default();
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
    if let Some(exec) = server["exec"].as_array().filter(|e| !e.is_empty()) {
        let mut argv: Vec<String> = exec
            .iter()
            .filter_map(|a| a.as_str().map(str::to_owned))
            .collect();
        argv.extend([
            "env".into(),
            "PGOPTIONS=-c default_transaction_read_only=on".into(),
        ]);
        argv.extend(psql.iter().map(|a| (*a).to_owned()));
        let out = procs::run(
            Command::new(&argv[0]).args(&argv[1..]),
            Some(b""),
            Some(Duration::from_secs(30)),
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
    let container = server["container"].as_str().unwrap_or_default();
    let mut args = vec![
        "exec",
        "-e",
        "PGOPTIONS=-c default_transaction_read_only=on",
        container,
    ];
    args.extend(psql);
    docker(&args, 30)
}

/// What a read-only JavaScript program prints (JSON), run by arangosh in the server's container (arango_eval).
fn arango_eval(server: &Value, js: &str) -> R<Value> {
    let mut argv: Vec<String> = match server["exec"].as_array().filter(|e| !e.is_empty()) {
        Some(exec) => exec
            .iter()
            .filter_map(|a| a.as_str().map(str::to_owned))
            .collect(),
        None => vec![
            docker_exe(),
            "exec".into(),
            "-i".into(),
            server["container"].as_str().unwrap_or_default().to_owned(),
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
        Some(Duration::from_secs(90)),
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
fn databases(server: &Value) -> R<Value> {
    if server["engine"] == "arango" {
        return arango_eval(server, "print(JSON.stringify(db._databases()));");
    }
    let sql = "select datname from pg_database where not datistemplate and datallowconn order by 1";
    for db in [
        "postgres",
        "template1",
        server["user"].as_str().unwrap_or_default(),
    ] {
        if let Ok(out) = pg_query(server, db, sql) {
            return Ok(json!(crate::text::words(&out)));
        }
    }
    Ok(json!([]))
}

fn server_of(container: &Value) -> R<Value> {
    servers_cached()?
        .into_iter()
        .find(|s| s["container"] == *container)
        .ok_or_else(|| say("databases.no_postgres"))
}

fn servers_answer() -> Value {
    let read = || -> R<Value> {
        let servers = servers_cached()?;
        if servers.is_empty() {
            if let Some(missing) = deps::missing("docker") {
                return Ok(json!({"missing": missing}));
            }
            return Ok(json!({"error": say("databases.no_postgres")}));
        }
        let listed: Vec<Value> = servers
            .iter()
            .map(|s| {
                json!({"container": s["container"],
                    "engine": if truthy(&s["engine"]) { s["engine"].clone() } else { json!("postgres") },
                    "version": if truthy(&s["version"]) { s["version"].clone() } else { json!("") }})
            })
            .collect();
        let mut dbs = Map::new();
        for s in &servers {
            let key = format!("databases\0{}", crate::text::str_of(&s["container"]));
            dbs.insert(
                crate::text::str_of(&s["container"]),
                kept(&key, || databases(s))?,
            );
        }
        Ok(json!({"servers": listed, "databases": dbs}))
    };
    read().unwrap_or_else(|e| match deps::missing("docker") {
        Some(missing) => json!({"missing": missing}),
        None => {
            json!({"error": wording::say("databases.docker_unreachable", &[("why", json!(e))])})
        }
    })
}

type Tables = Vec<((String, String), Value)>;
type Schema = (Tables, Vec<Value>);

fn position(tables: &Tables, key: &(String, String)) -> Option<usize> {
    tables.iter().position(|(k, _)| k == key)
}

/// PG_SCHEMA_SQL's answer as tables (their columns, keys marked) and foreign-key links (pg_normalize).
fn pg_normalize(raw: &Value) -> Schema {
    let mut tables: Tables = Vec::new();
    for t in raw["tables"].as_array().into_iter().flatten() {
        let key = (crate::text::str_of(&t["s"]), crate::text::str_of(&t["t"]));
        let rows = if truthy(&t["rows"]) {
            t["rows"].clone()
        } else {
            json!(0)
        };
        let kind = t.get("kind").cloned().unwrap_or(json!("r"));
        let table =
            json!({"schema": t["s"], "name": t["t"], "kind": kind, "rows": rows, "columns": []});
        match position(&tables, &key) {
            Some(i) => tables[i].1 = table,
            None => tables.push((key, table)),
        }
    }
    for c in raw["columns"].as_array().into_iter().flatten() {
        if let Some(i) = position(
            &tables,
            &(crate::text::str_of(&c["s"]), crate::text::str_of(&c["t"])),
        ) {
            let ty = if truthy(&c["type"]) {
                c["type"].clone()
            } else {
                json!("")
            };
            let nullable = c.get("null").cloned().unwrap_or(Value::Null);
            let default = c.get("def").cloned().unwrap_or(Value::Null);
            tables[i].1["columns"].as_array_mut().unwrap().push(
                json!({"name": c["c"], "type": ty, "null": nullable, "default": default, "pk": false, "fk": null}),
            );
        }
    }
    let column =
        |tables: &Tables, key: &(String, String), name: &Value| -> Option<(usize, usize)> {
            let i = position(tables, key)?;
            let j = tables[i].1["columns"]
                .as_array()?
                .iter()
                .rposition(|c| c["name"] == *name)?;
            Some((i, j))
        };
    for k in raw["pks"].as_array().into_iter().flatten() {
        if let Some((i, j)) = column(
            &tables,
            &(crate::text::str_of(&k["s"]), crate::text::str_of(&k["t"])),
            &k["c"],
        ) {
            tables[i].1["columns"][j]["pk"] = json!(true);
        }
    }
    let mut links = Vec::new();
    for k in raw["fks"].as_array().into_iter().flatten() {
        let src = (crate::text::str_of(&k["s"]), crate::text::str_of(&k["t"]));
        let dst = (crate::text::str_of(&k["rs"]), crate::text::str_of(&k["rt"]));
        if position(&tables, &dst).is_some()
            && let Some((i, j)) = column(&tables, &src, &k["c"])
        {
            let fk = if k["rs"] != k["s"] {
                format!("{}.{}.{}", dst.0, dst.1, crate::text::str_of(&k["rc"]))
            } else {
                format!("{}.{}", dst.1, crate::text::str_of(&k["rc"]))
            };
            tables[i].1["columns"][j]["fk"] = json!(fk);
            links.push(
                json!({"from_schema": src.0, "from_table": src.1, "from_column": k["c"],
                "to_schema": dst.0, "to_table": dst.1, "to_column": k["rc"]}),
            );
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

/// arangosh's schema answer as tables and links (arango_normalize).
fn arango_normalize(raw: &Value) -> Schema {
    let ns = "collections".to_owned();
    let mut tables: Tables = Vec::new();
    for t in raw["tables"].as_array().into_iter().flatten() {
        let mut cols = vec![
            json!({"name": "_key", "type": "key", "null": false, "default": null, "pk": true, "fk": null}),
        ];
        let mut seen: Vec<(String, Vec<&Value>)> = Vec::new();
        for a in t["attrs"].as_array().into_iter().flatten() {
            let name = crate::text::str_of(&a["name"]);
            match seen.iter_mut().find(|(n, _)| *n == name) {
                Some(entry) => entry.1.push(a),
                None => seen.push((name, vec![a])),
            }
        }
        seen.sort_by_cached_key(|(n, _)| (n.starts_with('_'), n.to_lowercase()));
        let sampled = t["sampled"].as_i64().unwrap_or(0);
        for (name, attrs) in &seen {
            if matches!(name.as_str(), "_key" | "_id" | "_rev") {
                continue;
            }
            let mut types: Vec<String> = attrs
                .iter()
                .map(|a| crate::text::str_of(&a["type"]))
                .filter(|t| t != "null")
                .collect();
            types.sort();
            types.dedup();
            if types.is_empty() {
                types.push("null".into());
            }
            let present: i64 = attrs
                .iter()
                .filter(|a| a["type"] != "null")
                .map(|a| a["k"].as_i64().unwrap_or(0))
                .sum();
            cols.push(json!({"name": name, "type": types.join("|"), "null": present < sampled, "default": null,
                "pk": false, "fk": null}));
        }
        let name = crate::text::str_of(&t["name"]);
        let rows = if truthy(&t["count"]) {
            t["count"].clone()
        } else {
            json!(0)
        };
        let kind = if truthy(&t["edge"]) { "e" } else { "r" };
        let table =
            json!({"schema": ns, "name": name, "kind": kind, "rows": rows, "columns": cols});
        let key = (ns.clone(), name);
        match position(&tables, &key) {
            Some(i) => tables[i].1 = table,
            None => tables.push((key, table)),
        }
    }
    let names: Vec<String> = tables.iter().map(|((_, n), _)| n.clone()).collect();
    let mut links = Vec::new();
    for l in raw["links"].as_array().into_iter().flatten() {
        let rel = crate::text::str_of(&l["rel"]);
        let Some(ri) = position(&tables, &(ns.clone(), rel.clone())) else {
            continue;
        };
        let ends = if truthy(&l["from"]) && truthy(&l["to"]) {
            (
                Some(crate::text::str_of(&l["from"])),
                Some(crate::text::str_of(&l["to"])),
            )
        } else {
            guess_ends(&rel, &names)
        };
        for (attr, target) in [(&l["from_attr"], ends.0), (&l["to_attr"], ends.1)] {
            let Some(target) = target else { continue };
            let Some(ti) = position(&tables, &(ns.clone(), target.clone())) else {
                continue;
            };
            let attr = crate::text::str_of(attr);
            let has_id = tables[ti].1["columns"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["name"] == "id");
            let key = if has_id && !attr.starts_with('_') {
                "id"
            } else {
                "_key"
            };
            let cols = tables[ri].1["columns"].as_array_mut().unwrap();
            let j = match cols.iter().position(|c| c["name"] == attr.as_str()) {
                Some(j) => j,
                None => {
                    cols.push(json!({"name": attr, "type": "id", "null": false, "default": null, "pk": false, "fk": null}));
                    cols.len() - 1
                }
            };
            cols[j]["fk"] = json!(format!("{target}.{key}"));
            links.push(
                json!({"from_schema": ns, "from_table": rel, "from_column": attr, "to_schema": ns,
                "to_table": target, "to_column": key}),
            );
        }
    }
    (tables, links)
}

/// A database's schema, kept a minute (pg_schema).
fn schema(server: &Value, database: &str) -> R<Arc<Schema>> {
    static KEPT: OnceLock<Mutex<HashMap<(String, String), (Instant, Arc<Schema>)>>> =
        OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let key = (
        crate::text::str_of(&server["container"]),
        database.to_owned(),
    );
    if let Some((at, schema)) = kept.lock().unwrap().get(&key)
        && at.elapsed().as_secs_f64() < SCHEMA_S
    {
        return Ok(schema.clone());
    }
    let got = if server["engine"] == "arango" {
        let js = format!(
            "var DATABASE = {};{ARANGO_SCHEMA_JS}",
            crate::text::json_str(&json!(database))
        );
        arango_normalize(&arango_eval(server, &js)?)
    } else {
        let out = pg_query(server, database, PG_SCHEMA_SQL)?;
        let raw: Value = serde_json::from_str(if out.is_empty() { "{}" } else { &out })
            .map_err(|e| e.to_string())?;
        pg_normalize(&raw)
    };
    let got = Arc::new(got);
    kept.lock()
        .unwrap()
        .insert(key, (Instant::now(), got.clone()));
    Ok(got)
}

/// Rows with the values of secret-looking columns hidden (pg_mask).
fn mask(rows: Value) -> Vec<Value> {
    let secret =
        regex!(r"(?i)pass|secret|token|api_?key|private|hash|salt|otp|credential|session_key");
    rows.as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            Value::Object(
                row.as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| {
                        (
                            k.clone(),
                            if secret.is_match(k) && !v.is_null() {
                                json!("•••")
                            } else {
                                v.clone()
                            },
                        )
                    })
                    .collect(),
            )
        })
        .collect()
}

fn quote(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

/// A table's first rows, read-only (pg_rows, arango_rows).
fn rows_of(server: &Value, database: &str, schema: &Value, table: &Value) -> R<Vec<Value>> {
    if server["engine"] == "arango" {
        let js = format!(
            "db._useDatabase({}); print(JSON.stringify(db._query(\"FOR d IN @@c LIMIT 50 RETURN UNSET(d, '_id', '_rev')\", {{\"@c\": {}}}).toArray()));",
            crate::text::json_str(&json!(database)),
            crate::text::json_str(table)
        );
        let rows = arango_eval(server, &js)?;
        let rows: Vec<Value> = rows
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                Value::Object(
                    r.as_object()
                        .into_iter()
                        .flatten()
                        .map(|(k, v)| {
                            (
                                k.clone(),
                                if v.is_object() || v.is_array() {
                                    json!(crate::text::json_str(v))
                                } else {
                                    v.clone()
                                },
                            )
                        })
                        .collect(),
                )
            })
            .collect();
        return Ok(mask(json!(rows)));
    }
    let (Some(schema), Some(table)) = (schema.as_str(), table.as_str()) else {
        return Err("missing schema or table name".into());
    };
    let sql = format!(
        "select coalesce(json_agg(r), '[]') from (select * from {}.{} limit 50) r",
        quote(schema),
        quote(table)
    );
    let out = pg_query(server, database, &sql)?;
    Ok(mask(
        serde_json::from_str(if out.is_empty() { "[]" } else { &out })
            .map_err(|e| e.to_string())?,
    ))
}

/// A query's rows, read-only, one statement that reads, run as a subquery (pg_select).
fn select(server: &Value, database: &str, sql: &Value, limit: i64) -> R<Vec<Value>> {
    if server["engine"] == "arango" {
        return Err(say("databases.query_postgres"));
    }
    let sql = if truthy(sql) {
        crate::text::str_of(sql)
    } else {
        String::new()
    };
    let sql = str::trim(str::trim(&sql).trim_end_matches(';'));
    if sql.is_empty() {
        return Err(say("databases.query_empty"));
    }
    if sql.contains(';') {
        return Err(say("databases.query_one"));
    }
    let refused = regex!(
        r#"(?i)\b(pg_read_\w*file|pg_ls_\w+|pg_stat_file|pg_file_\w+|pg_logdir_ls|lo_import|lo_export|pg_terminate_backend|pg_cancel_backend|pg_signal_backend|pg_log_backend_memory_contexts|pg_reload_conf|pg_rotate_logfile|pg_promote|pg_switch_wal|pg_wal_replay_\w+|pg_create_\w+|pg_drop_\w+|pg_copy_\w+|pg_replication_\w+|pg_logical_\w+|pg_backup_\w+|pg_start_backup|pg_stop_backup|pg_stat_reset\w*|pg_import_system_collations|binary_upgrade_\w+|set_config|dblink(?:_\w+)?|query_to_xml\w*|cursor_to_xml\w*|ts_stat|ts_rewrite)\b|\bu&""#
    );
    if let Some(m) = refused.find(sql) {
        return Err(wording::say(
            "databases.query_refused",
            &[("name", json!(m.as_str()))],
        ));
    }
    let wrapped = format!(
        "select coalesce(json_agg(r), '[]') from (select * from (\n{sql}\n) q limit {limit}) r"
    );
    let out = pg_query(server, database, &wrapped)?;
    Ok(mask(
        serde_json::from_str(if out.is_empty() { "[]" } else { &out })
            .map_err(|e| e.to_string())?,
    ))
}

/// A row as the phone's table shows it (hostdb._text): null, JSON for an object or a list, else str().
fn shown(row: &Value) -> Value {
    Value::Object(
        row.as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| {
                let v = match v {
                    Value::Null => Value::Null,
                    Value::Object(_) | Value::Array(_) => json!(crate::text::json_str(v)),
                    other => json!(crate::text::str_of(other)),
                };
                (k.clone(), v)
            })
            .collect(),
    )
}

/// The reply's fields for a databases request.
pub(crate) fn answer(_host: &Host, msg: &Value) -> Answer {
    let what = msg["what"].clone();
    let database = text(&msg["database"]).unwrap_or_default();
    let result = match what.as_str() {
        Some("servers") => {
            let mut out = json!({"what": what});
            for (k, v) in servers_answer().as_object().unwrap() {
                out[k] = v.clone();
            }
            return Ok(out);
        }
        Some("schema") => (|| -> R<Value> {
            let started = Instant::now();
            let got = schema(&server_of(&msg["container"])?, database)?;
            let mut tables = got.0.clone();
            tables.sort_by(|a, b| a.0.cmp(&b.0));
            let tables: Vec<Value> = tables
                .iter()
                .map(|(_, t)| {
                    let columns: Vec<Value> = t["columns"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|c| json!({"name": c["name"], "type": c["type"], "null": c["null"], "pk": c["pk"], "fk": c["fk"]}))
                        .collect();
                    let rows = t["rows"].as_i64().or_else(|| t["rows"].as_f64().map(|f| f as i64)).unwrap_or(0);
                    json!({"schema": t["schema"], "name": t["name"], "kind": t["kind"], "rows": rows, "columns": columns})
                })
                .collect();
            Ok(
                json!({"what": what, "took": serde_json::Value::from(started.elapsed().as_secs_f64()), "tables": tables, "links": got.1}),
            )
        })(),
        Some("query") => server_of(&msg["container"]).and_then(|server| {
            let rows = select(
                &server,
                database,
                &msg["sql"],
                constants::QUERY_ROWS_MAX as i64,
            )?;
            Ok(json!({"what": what, "rows": rows.iter().map(shown).collect::<Vec<_>>()}))
        }),
        Some("rows") => server_of(&msg["container"]).and_then(|server| {
            let rows = rows_of(&server, database, &msg["schema"], &msg["table"])?;
            Ok(json!({"what": what, "rows": rows.iter().map(shown).collect::<Vec<_>>()}))
        }),
        _ => {
            return Ok(
                json!({"what": what, "error": "databases takes servers, schema, rows or query"}),
            );
        }
    };
    match result {
        Ok(v) => Ok(v),
        Err(e) => Ok(json!({"what": what, "error": e})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let arango = json!({"container": "a", "engine": "arango"});
        let pg = json!({"container": "p", "user": "u"});
        let selects: Vec<Value> = [
            (&arango, json!("select 1")),
            (&pg, json!("")),
            (&pg, json!(null)),
            (&pg, json!("select 1; select 2")),
            (&pg, json!("select pg_read_file('/etc/passwd')")),
            (&pg, json!("select U&\"x\"")),
        ]
        .iter()
        .map(|(server, sql)| json!(select(server, "d", sql, 10).err()))
        .collect();
        let got = json!({"docker": docker_servers_of(&inspect), "k8s": k8s_servers_of("kind-dev", "kubectl", &pods),
            "empty": k8s_servers_of("c", "kubectl", ""), "selects": selects});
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
        json!({"tables": tables.iter().map(|(_, t)| json!({"schema": t["schema"], "name": t["name"], "kind": t["kind"],
            "rows": t["rows"].as_i64().unwrap_or(0),
            "columns": t["columns"].as_array().unwrap().iter().map(|c| json!({"name": c["name"], "type": c["type"],
                "null": c["null"], "pk": c["pk"], "fk": c["fk"]})).collect::<Vec<_>>()})).collect::<Vec<_>>(), "links": links})
    }

    /// The schema and the masked rows as Python's schemadata makes them of the same answers (written by Python).
    #[test]
    fn normalized_as_expected() {
        let fixture: Value = serde_json::from_str(include_str!("hostdb_fixture.json")).unwrap();
        assert_eq!(out(pg_normalize(&fixture["raw"])), fixture["pg"]);
        assert_eq!(out(arango_normalize(&fixture["araw"])), fixture["arango"]);
        let masked: Vec<Value> = mask(fixture["rows"].clone()).iter().map(shown).collect();
        assert_eq!(json!(masked), fixture["masked"]);
    }
}
