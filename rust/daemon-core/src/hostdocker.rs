//! Docker on this host, for every app's Docker view (baudelib/hostdocker.py): docker's contexts and Colima's and
//! Podman's sockets found besides (contexts); a category's objects as the view's table has them (list); an object
//! inspected as JSON or YAML (inspect); a log as it is (logs); a command run in a container (exec); a container or a
//! Compose project started, stopped, restarted or removed, an image, volume or network removed; and a log followed on
//! its connection (follow). The docker CLI does it all, with --format json, given only the arguments these build.

use std::{
    io::Read,
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use baude_wire::types as wire;
use regex::Regex;
use serde_json::{Value, json};

use crate::{
    deps,
    hostops::Answer,
    lookup::{fmt_age, full_time, tilde},
    procs,
    server::{Host, Sender, error, req_of},
    state::{encode, now, text, truthy},
    wording,
};

const BATCH: Duration = Duration::from_millis(100);
const LOG_TAIL: u32 = 1000;
const TIMEOUT_S: u64 = 30;
const SHELL: [&str; 3] = [
    "sh",
    "-c",
    "command -v bash >/dev/null 2>&1 && exec bash || exec sh",
];
const PREDEFINED: [&str; 3] = ["bridge", "host", "none"];
const CONTEXTS_TTL: Duration = Duration::from_secs(30);
const EXEC_S: f64 = 60.0;
const EXEC_MOST_S: f64 = 600.0;
const EXEC_BYTES: usize = 4 * 1024 * 1024;

type Page = (&'static str, &'static str, &'static str);
const SECTIONS: [(&str, &str, &[Page]); 5] = [
    (
        "Containers",
        "baude-kube-workloads-symbolic",
        &[
            ("Running", "running", "running containers"),
            ("All", "containers", "containers"),
        ],
    ),
    (
        "Images",
        "package-x-generic-symbolic",
        &[("Images", "images", "images")],
    ),
    (
        "Volumes",
        "baude-kube-storage-symbolic",
        &[("Volumes", "volumes", "volumes")],
    ),
    (
        "Networks",
        "baude-kube-network-symbolic",
        &[("Networks", "networks", "networks")],
    ),
    (
        "Compose Projects",
        "view-grid-symbolic",
        &[("Compose Projects", "compose", "Compose projects")],
    ),
];
const ACTIONS: [&str; 4] = ["start", "stop", "restart", "remove"];

macro_rules! regex {
    ($pattern:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($pattern).expect("pattern"))
    }};
}

fn pages() -> Vec<&'static str> {
    SECTIONS
        .iter()
        .flat_map(|(_, _, pages)| pages.iter().map(|p| p.1))
        .collect()
}

/// What went wrong running docker: what's said of it (str(e)), and what docker itself said (e.said), for diagnose.
struct Fault {
    text: String,
    said: String,
}

impl Fault {
    fn plain(text: String) -> Self {
        Fault {
            said: text.clone(),
            text,
        }
    }
}

fn docker() -> String {
    deps::program("docker").map_or("docker".to_owned(), |p| p.to_string_lossy().into_owned())
}

fn argv_of(args: &[String]) -> Vec<String> {
    std::iter::once(docker())
        .chain(args.iter().cloned())
        .collect()
}

/// docker's output for args, or a Fault with what it said (hostdocker._run: text=True, so strict UTF-8).
fn run(args: &[String], timeout: u64) -> Result<String, Fault> {
    let argv = argv_of(args);
    let out = procs::run(
        Command::new(&argv[0]).args(&argv[1..]),
        None,
        Some(Duration::from_secs(timeout)),
    )
    .map_err(|e| {
        let said = if e.kind() == std::io::ErrorKind::TimedOut {
            e.to_string()
        } else {
            crate::state::os_text(&e, Some(std::path::Path::new(&argv[0])))
        };
        Fault {
            text: format!("docker: {said}"),
            said,
        }
    })?;
    let stdout = crate::text::decode_text(&out.stdout).map_err(Fault::plain)?;
    if out.returncode() != 0 {
        let stderr = crate::text::decode_text(&out.stderr).map_err(Fault::plain)?;
        let said = str::trim(if !stderr.is_empty() { &stderr } else { &stdout }).to_owned();
        let said = if said.is_empty() {
            wording::say("docker.exited", &[("code", json!(out.returncode()))])
        } else {
            said
        };
        return Err(Fault::plain(said));
    }
    Ok(stdout)
}

fn strs(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

/// docker's --format json: an object a line (or one array of them).
fn objects(text: &str) -> Result<Vec<Value>, Fault> {
    let text = str::trim(text);
    if text.starts_with('[') {
        let got: Value = serde_json::from_str(text).map_err(|e| Fault::plain(e.to_string()))?;
        return Ok(got
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| o.is_object())
            .cloned()
            .collect());
    }
    Ok(crate::text::splitlines(text)
        .into_iter()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(Value::is_object)
        .collect())
}

fn quiet(program: &str, args: &[&str], timeout: u64) -> Option<String> {
    let exe = deps::which(program)?;
    let out = procs::run(
        Command::new(exe).args(args),
        None,
        Some(Duration::from_secs(timeout)),
    )
    .ok()?;
    crate::text::decode_text(&out.stdout).ok()
}

/// Colima's running profiles' Docker sockets, as Colima names their contexts.
fn colima_sockets() -> Vec<(String, String)> {
    let Some(listed) = quiet("colima", &["list", "--json"], 10) else {
        return vec![];
    };
    let home = std::env::var("COLIMA_HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| {
            crate::state::home()
                .join(".colima")
                .to_string_lossy()
                .into_owned()
        });
    objects(&listed)
        .unwrap_or_default()
        .iter()
        .filter(|p| {
            crate::text::str_of(&p["status"]).to_lowercase() == "running" && !p["status"].is_null()
        })
        .map(|p| {
            let name = if truthy(&p["name"]) {
                crate::text::str_of(&p["name"])
            } else {
                "default".into()
            };
            let context = if name == "default" {
                "colima".to_owned()
            } else {
                format!("colima-{name}")
            };
            (context, format!("{home}/{name}/docker.sock"))
        })
        .collect()
}

/// Podman's Docker-compatible socket, if Podman's here and it's there.
fn podman_socket() -> Option<String> {
    deps::which("podman")?;
    let path = if cfg!(target_os = "macos") {
        str::trim(&quiet(
            "podman",
            &[
                "machine",
                "inspect",
                "--format",
                "{{.ConnectionInfo.PodmanSocket.Path}}",
            ],
            10,
        )?)
        .to_owned()
    } else {
        let run = std::env::var("XDG_RUNTIME_DIR")
            .ok()
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| format!("/run/user/{}", crate::state::uid()));
        format!("{run}/podman/podman.sock")
    };
    let first = crate::text::splitlines(&path)
        .first()
        .map(|s| (*s).to_owned())
        .unwrap_or_default();
    (!path.is_empty() && std::path::Path::new(&first).exists()).then_some(path)
}

#[derive(Clone)]
struct Context {
    name: String,
    current: bool,
    args: Vec<String>,
}

fn read_contexts() -> Vec<Context> {
    let listed = run(&strs(&["context", "ls", "--format", "json"]), 10)
        .and_then(|t| objects(&t))
        .unwrap_or_default();
    let mut out: Vec<(Context, String)> = listed
        .iter()
        .filter(|c| truthy(&c["Name"]))
        .map(|c| {
            let name = crate::text::str_of(&c["Name"]);
            let endpoint = if truthy(&c["DockerEndpoint"]) {
                crate::text::str_of(&c["DockerEndpoint"])
            } else {
                String::new()
            };
            (
                Context {
                    name: name.clone(),
                    current: truthy(&c["Current"]),
                    args: vec!["--context".into(), name],
                },
                endpoint,
            )
        })
        .collect();
    if out.is_empty() {
        out.push((
            Context {
                name: "default".into(),
                current: true,
                args: vec![],
            },
            String::new(),
        ));
    }
    let have: Vec<String> = out
        .iter()
        .flat_map(|(c, e)| [c.name.clone(), e.clone()])
        .collect();
    let mut found = colima_sockets();
    if let Some(podman) = podman_socket() {
        found.push(("podman".into(), podman));
    }
    for (name, sock) in found {
        let endpoint = format!("unix://{sock}");
        if !have.contains(&name) && !have.contains(&endpoint) {
            out.push((
                Context {
                    name,
                    current: false,
                    args: vec!["--host".into(), endpoint.clone()],
                },
                endpoint,
            ));
        }
    }
    out.into_iter().map(|(c, _)| c).collect()
}

/// docker's contexts, kept 30 seconds (fresh: read again).
fn contexts(fresh: bool) -> Vec<Context> {
    static KEPT: Mutex<Option<(Instant, Vec<Context>)>> = Mutex::new(None);
    if !fresh
        && let Some((at, kept)) = KEPT.lock().unwrap().clone()
        && !kept.is_empty()
        && at.elapsed() < CONTEXTS_TTL
    {
        return kept;
    }
    let out = read_contexts();
    *KEPT.lock().unwrap() = Some((Instant::now(), out.clone()));
    out
}

/// The global arguments that reach context name, or a ValueError's text.
fn args_of(name: &str) -> Result<Vec<String>, String> {
    contexts(false)
        .into_iter()
        .find(|c| c.name == name)
        .map(|c| c.args)
        .ok_or_else(|| wording::say("docker.no_such_context", &[("context", json!(name))]))
}

/// Why Docker can't be reached, from what docker said: {title, why, fix, said}.
fn diagnose(said: &str, context: &str) -> Value {
    let low = said.to_lowercase();
    let lines: Vec<&str> = crate::text::splitlines(said)
        .into_iter()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let why = lines
        .iter()
        .find(|l| l.to_lowercase().contains("cannot connect") || l.to_lowercase().contains("error"))
        .or(lines.last())
        .copied()
        .unwrap_or("");
    let mac = cfg!(target_os = "macos");
    if low.contains("cannot connect to the docker daemon")
        || low.contains("is the docker daemon running")
        || low.contains("connection refused")
        || low.contains("no such file or directory") && low.contains(".sock")
    {
        let fix = if context.starts_with("colima") {
            if context == "colima" {
                "colima start".to_owned()
            } else {
                format!(
                    "colima start --profile {}",
                    &context["colima-".len().min(context.len())..]
                )
            }
        } else if context == "podman" {
            if mac {
                "podman machine start"
            } else {
                "systemctl --user start podman.socket"
            }
            .to_owned()
        } else if mac {
            "open -a Docker".to_owned()
        } else {
            "sudo systemctl start docker".to_owned()
        };
        return json!({"title": wording::say("docker.not_running", &[]), "why": why, "fix": fix, "said": said});
    }
    if low.contains("permission denied") {
        let fix = if mac {
            Value::Null
        } else {
            json!("sudo usermod -aG docker $USER")
        };
        return json!({"title": wording::say("docker.not_allowed", &[]), "why": why, "fix": fix, "said": said});
    }
    json!({"title": wording::say("docker.failed", &[]), "why": why, "fix": null, "said": said})
}

fn contexts_reply() -> Value {
    let cs = contexts(true);
    json!({"contexts": cs.iter().map(|c| json!({"name": c.name, "current": c.current})).collect::<Vec<_>>(),
        "sections": SECTIONS.iter().map(|(t, icon, pages)| json!({"title": t, "icon": icon,
            "pages": pages.iter().map(|(p, k, w)| json!({"title": p, "key": k, "what": w})).collect::<Vec<_>>()})).collect::<Vec<_>>()})
}

/// docker's CreatedAt ("2026-11-26 13:00:00 +0000 UTC", or RFC 3339) as seconds since the epoch, or None.
fn when(value: &Value) -> Option<i64> {
    let text = value.as_str().filter(|t| !t.is_empty())?;
    let m = regex!(r"^(\d{4}-\d\d-\d\d)[ T](\d\d:\d\d:\d\d)(?:\.\d+)?\s*(Z|[+-]\d\d:?\d\d)?")
        .captures(text)?;
    let civil: jiff::civil::DateTime = format!("{}T{}", &m[1], &m[2]).parse().ok()?;
    let mut at = civil
        .to_zoned(jiff::tz::TimeZone::UTC)
        .ok()?
        .timestamp()
        .as_second();
    if let Some(off) = m.get(3).map(|o| o.as_str()).filter(|o| *o != "Z") {
        let sign = if off.starts_with('+') { 1 } else { -1 };
        let digits = off[1..].replace(':', "");
        at -= sign
            * (digits[..2].parse::<i64>().ok()? * 3600
                + digits[2..].parse::<i64>().unwrap_or(0) * 60);
    }
    Some(at)
}

/// A size docker writes (187MB, 1.2GB, 0B) as bytes, for sorting.
fn bytes_of(text: &str) -> Value {
    let Some(m) = regex!(r"^\s*([\d.]+)\s*([kKMGTP]?i?B)?").captures(text) else {
        return Value::Null;
    };
    let Ok(n) = m[1].parse::<f64>() else {
        return Value::Null;
    };
    let unit = m.get(2).map_or('B', |u| {
        u.as_str().chars().next().unwrap().to_ascii_uppercase()
    });
    serde_json::Value::from(n * 1000f64.powi("BKMGTP".find(unit).unwrap_or(0) as i32))
}

fn labels(value: &Value) -> Value {
    if value.is_object() {
        return value.clone();
    }
    let mut out = serde_json::Map::new();
    for part in value.as_str().unwrap_or_default().split(',') {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        if !k.is_empty() {
            out.insert(str::trim(k).to_owned(), json!(v));
        }
    }
    Value::Object(out)
}

fn tone(state: &str, status: &str) -> &'static str {
    let status = status.to_lowercase();
    if state == "running" {
        return if status.contains("unhealthy") {
            "bad"
        } else if status.contains("health: starting") {
            "warn"
        } else {
            "ok"
        };
    }
    if matches!(state, "restarting" | "paused" | "created" | "removing") {
        return "warn";
    }
    if state == "dead" || state == "exited" && !regex!(r"exited \(0\)").is_match(&status) {
        return "bad";
    }
    ""
}

fn state_text(state: &str, status: &str) -> String {
    let text = crate::text::capitalize(state);
    let status = status.to_lowercase();
    if state == "exited" {
        return match regex!(r"exited \((\d+)\)").captures(&status) {
            Some(m) => format!("{text} ({})", &m[1]),
            None => text,
        };
    }
    match regex!(r"\((healthy|unhealthy|health: starting)\)").captures(&status) {
        Some(m) => format!("{text} ({})", m[1].replace("health: ", "")),
        None => text,
    }
}

/// (age, its key: seconds, its tip: the time in full).
fn age(at: Option<i64>, t: f64) -> (Value, Value, Value) {
    match at {
        Some(at) => (
            json!(fmt_age(t - at as f64)),
            serde_json::Value::from(t - at as f64),
            json!(full_time(at as f64)),
        ),
        None => (json!(""), Value::Null, json!("")),
    }
}

type Cell = (Value, Value, &'static str, Value);

fn row(
    id: Value,
    name: Value,
    cells: Vec<Cell>,
    actions: &[&str],
    logs: bool,
    shell: Vec<String>,
    running: bool,
    filters: Option<Vec<String>>,
) -> Value {
    let mut out = json!({"id": id, "name": name,
        "cells": cells.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), "keys": cells.iter().map(|c| c.1.clone()).collect::<Vec<_>>(),
        "tones": cells.iter().map(|c| c.2).collect::<Vec<_>>(), "tips": cells.iter().map(|c| c.3.clone()).collect::<Vec<_>>(),
        "actions": actions, "logs": logs, "shell": shell, "running": running});
    if let Some(filters) = filters.filter(|f| !f.is_empty()) {
        out["filters"] = json!(filters);
    }
    out
}

fn plain(text: &str) -> Cell {
    (json!(text), json!(text), "", json!(""))
}

fn field(o: &Value, key: &str) -> String {
    if truthy(&o[key]) {
        crate::text::str_of(&o[key])
    } else {
        String::new()
    }
}

fn with(args: &[String], more: &[&str]) -> Vec<String> {
    args.iter()
        .cloned()
        .chain(more.iter().map(|m| (*m).to_owned()))
        .collect()
}

type Listed = Result<(Vec<(&'static str, Option<&'static str>)>, Vec<Value>), Fault>;

fn containers(args: &[String], everything: bool, t: f64) -> Listed {
    let cols = vec![
        ("Name", Some("name")),
        ("Image", None),
        ("Status", Some("status")),
        ("Ports", None),
        ("Project", None),
        ("Age", Some("age")),
    ];
    let mut more = vec!["ps", "--no-trunc", "--format", "json"];
    if everything {
        more.push("--all");
    }
    containers_of(&run(&with(args, &more), TIMEOUT_S)?, args, cols, t)
}

/// docker ps's output as the page's rows.
fn containers_of(out: &str, args: &[String], cols: Vec<(&'static str, Option<&'static str>)>, t: f64) -> Listed {
    let mut rows = Vec::new();
    for c in objects(out)? {
        let (cid, state, status) = (
            field(&c, "ID"),
            field(&c, "State").to_lowercase(),
            field(&c, "Status"),
        );
        let names = if truthy(&c["Names"]) {
            crate::text::str_of(&c["Names"])
        } else {
            cid.chars().take(12).collect()
        };
        let name = names.split(',').next().unwrap_or_default().to_owned();
        let (age, key, tip) = age(when(&c["CreatedAt"]), t);
        let ports = field(&c, "Ports")
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let project = labels(&c["Labels"])["com.docker.compose.project"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let running = state == "running";
        let shown = if state.is_empty() {
            status.clone()
        } else {
            state_text(&state, &status)
        };
        let actions: &[&str] = if running || state == "restarting" {
            &["stop", "restart", "remove"]
        } else if matches!(state.as_str(), "exited" | "created" | "dead") {
            &["start", "remove"]
        } else {
            &["stop", "remove"]
        };
        let image = field(&c, "Image");
        let shell = if running {
            std::iter::once(docker())
                .chain(args.iter().cloned())
                .chain(["exec", "-it", &cid].map(str::to_owned))
                .chain(SHELL.map(str::to_owned))
                .collect()
        } else {
            vec![]
        };
        let filters = vec![
            String::new(),
            String::new(),
            crate::text::capitalize(&state),
            String::new(),
            String::new(),
            String::new(),
        ];
        rows.push(row(
            json!(cid),
            json!(name),
            vec![
                plain(&name),
                plain(&image),
                (json!(shown), json!(shown), tone(&state, &status), json!("")),
                plain(&ports),
                plain(&project),
                (age, key, "", tip),
            ],
            actions,
            true,
            shell,
            running,
            Some(filters),
        ));
    }
    Ok((cols, rows))
}

fn images(args: &[String], t: f64) -> Listed {
    let cols = vec![
        ("Repository", Some("name")),
        ("Tag", None),
        ("ID", None),
        ("Size", None),
        ("Age", Some("age")),
    ];
    images_of(&run(&with(args, &["image", "ls", "--format", "json"]), TIMEOUT_S)?, cols, t)
}

fn images_of(out: &str, cols: Vec<(&'static str, Option<&'static str>)>, t: f64) -> Listed {
    let mut rows = Vec::new();
    for i in objects(out)? {
        let or_none = |k: &str| {
            if truthy(&i[k]) {
                crate::text::str_of(&i[k])
            } else {
                "<none>".into()
            }
        };
        let (repo, tag, iid) = (or_none("Repository"), or_none("Tag"), field(&i, "ID"));
        let name = if repo != "<none>" {
            format!("{repo}:{tag}")
        } else {
            iid.clone()
        };
        let (age, key, tip) = age(when(&i["CreatedAt"]), t);
        let size = field(&i, "Size");
        let id = if repo == "<none>" || tag == "<none>" {
            iid.clone()
        } else {
            name.clone()
        };
        let short: String = iid
            .strip_prefix("sha256:")
            .unwrap_or(&iid)
            .chars()
            .take(12)
            .collect();
        rows.push(row(
            json!(id),
            json!(name),
            vec![
                plain(&repo),
                plain(&tag),
                (json!(short), json!(iid), "", json!("")),
                (json!(size), bytes_of(&size), "", json!("")),
                (age, key, "", tip),
            ],
            &["remove"],
            false,
            vec![],
            false,
            None,
        ));
    }
    Ok((cols, rows))
}

fn volumes(args: &[String]) -> Listed {
    let cols = vec![
        ("Name", Some("name")),
        ("Driver", None),
        ("Project", None),
        ("Mountpoint", None),
    ];
    volumes_of(&run(&with(args, &["volume", "ls", "--format", "json"]), TIMEOUT_S)?, cols)
}

fn volumes_of(out: &str, cols: Vec<(&'static str, Option<&'static str>)>) -> Listed {
    let mut rows = Vec::new();
    for v in objects(out)? {
        let name = field(&v, "Name");
        let project = labels(&v["Labels"])["com.docker.compose.project"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        rows.push(row(
            json!(name),
            json!(name),
            vec![
                plain(&name),
                plain(&field(&v, "Driver")),
                plain(&project),
                plain(&field(&v, "Mountpoint")),
            ],
            &["remove"],
            false,
            vec![],
            false,
            None,
        ));
    }
    Ok((cols, rows))
}

fn networks(args: &[String], t: f64) -> Listed {
    let cols = vec![
        ("Name", Some("name")),
        ("Driver", None),
        ("Scope", None),
        ("ID", None),
        ("Age", Some("age")),
    ];
    networks_of(&run(&with(args, &["network", "ls", "--no-trunc", "--format", "json"]), TIMEOUT_S)?, cols, t)
}

fn networks_of(out: &str, cols: Vec<(&'static str, Option<&'static str>)>, t: f64) -> Listed {
    let mut rows = Vec::new();
    for n in objects(out)? {
        let (name, nid) = (field(&n, "Name"), field(&n, "ID"));
        let (age, key, tip) = age(when(&n["CreatedAt"]), t);
        let short: String = nid.chars().take(12).collect();
        let actions: &[&str] = if PREDEFINED.contains(&name.as_str()) {
            &[]
        } else {
            &["remove"]
        };
        let id = if nid.is_empty() {
            name.clone()
        } else {
            nid.clone()
        };
        rows.push(row(
            json!(id),
            json!(name),
            vec![
                plain(&name),
                plain(&field(&n, "Driver")),
                plain(&field(&n, "Scope")),
                (json!(short), json!(nid), "", json!("")),
                (age, key, "", tip),
            ],
            actions,
            false,
            vec![],
            false,
            None,
        ));
    }
    Ok((cols, rows))
}

fn compose(args: &[String]) -> Listed {
    let cols = vec![
        ("Name", Some("name")),
        ("Status", Some("status")),
        ("Config Files", None),
    ];
    compose_of(&run(&with(args, &["compose", "ls", "--all", "--format", "json"]), TIMEOUT_S)?, cols)
}

fn compose_of(out: &str, cols: Vec<(&'static str, Option<&'static str>)>) -> Listed {
    let mut rows = Vec::new();
    for p in objects(out)? {
        let (name, status) = (field(&p, "Name"), field(&p, "Status"));
        let running = status.contains("running");
        let tone = if running && status.contains('(') && !status.contains(',') {
            "ok"
        } else if running {
            "warn"
        } else {
            ""
        };
        let files = field(&p, "ConfigFiles")
            .split(',')
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(tilde)
            .collect::<Vec<_>>()
            .join(", ");
        let actions: &[&str] = if running {
            &["stop", "restart", "remove"]
        } else {
            &["start", "remove"]
        };
        rows.push(row(
            json!(name),
            json!(name),
            vec![
                plain(&name),
                (json!(status), json!(status), tone, json!("")),
                plain(&files),
            ],
            actions,
            true,
            vec![],
            running,
            None,
        ));
    }
    Ok((cols, rows))
}

fn list(args: &[String], page: &str) -> Result<Value, Fault> {
    let t = now();
    let listed = match page {
        "running" | "containers" => containers(args, page == "containers", t),
        "images" => images(args, t),
        "volumes" => volumes(args),
        "networks" => networks(args, t),
        _ => compose(args),
    };
    listed_reply(listed?)
}

fn listed_reply((cols, rows): (Vec<(&'static str, Option<&'static str>)>, Vec<Value>)) -> Result<Value, Fault> {
    Ok(
        json!({"columns": cols.iter().map(|(t, k)| json!({"title": t, "kind": k})).collect::<Vec<_>>(), "rows": rows}),
    )
}

fn scalar(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Number(_) => v.to_string(),
        _ => {
            let s = crate::text::str_of(v);
            let plain = regex!(r"^[A-Za-z0-9_./@][A-Za-z0-9_./@:+ -]*$").is_match(&s)
                && !s.ends_with(' ')
                && !["true", "false", "null", "yes", "no", "on", "off", "~"]
                    .contains(&s.to_lowercase().as_str())
                && !regex!(r"(?i)^[-+]?[\d.]+(e[-+]?\d+)?$").is_match(&s)
                && !s.contains(": ");
            if plain {
                s
            } else {
                serde_json::to_string(&s).unwrap_or_default()
            }
        }
    }
}

fn empty_or_scalar(x: &Value) -> String {
    match x {
        Value::Object(m) if m.is_empty() => "{}".into(),
        Value::Array(a) if a.is_empty() => "[]".into(),
        _ => scalar(x),
    }
}

fn filled(x: &Value) -> bool {
    matches!(x, Value::Object(m) if !m.is_empty()) || matches!(x, Value::Array(a) if !a.is_empty())
}

/// v (JSON's) as YAML, block style: what inspect's YAML is.
fn yaml(v: &Value, indent: usize) -> String {
    let pad = "  ".repeat(indent);
    match v {
        Value::Object(m) if m.is_empty() => format!("{pad}{{}}\n"),
        Value::Object(m) => m
            .iter()
            .map(|(k, x)| {
                let key = scalar(&json!(k));
                if filled(x) {
                    format!("{pad}{key}:\n{}", yaml(x, indent + 1))
                } else {
                    format!("{pad}{key}: {}\n", empty_or_scalar(x))
                }
            })
            .collect(),
        Value::Array(a) if a.is_empty() => format!("{pad}[]\n"),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                if filled(x) {
                    let inner = yaml(x, indent + 1);
                    format!("{pad}- {}", &inner[pad.len() + 2..])
                } else {
                    format!("{pad}- {}\n", empty_or_scalar(x))
                }
            })
            .collect(),
        _ => format!("{pad}{}\n", scalar(v)),
    }
}

fn inspect(args: &[String], page: &str, oid: &str, format: &str) -> Result<Value, String> {
    let got = if page == "compose" {
        json!(
            objects(
                &run(
                    &with(
                        args,
                        &["compose", "-p", oid, "ps", "--all", "--format", "json"]
                    ),
                    TIMEOUT_S
                )
                .map_err(|f| f.text)?
            )
            .map_err(|f| f.text)?
        )
    } else {
        let kind = match page {
            "running" | "containers" => "container",
            "images" => "image",
            "volumes" => "volume",
            _ => "network",
        };
        let out = run(&with(args, &[kind, "inspect", oid]), TIMEOUT_S).map_err(|f| f.text)?;
        if out.is_empty() {
            json!([])
        } else {
            serde_json::from_str(&out).map_err(|e| e.to_string())?
        }
    };
    if format == "yaml" {
        return Ok(json!({"text": yaml(&got, 0), "file": "inspect.yaml"}));
    }
    Ok(json!({
        "text": serde_json::to_string_pretty(&got).unwrap_or_default() + "\n",
        "file": "inspect.json",
    }))
}

fn log_argv(args: &[String], page: &str, oid: &str, follow: bool, tail: u64) -> Vec<String> {
    let mut argv = argv_of(args);
    if page == "compose" {
        argv.extend(["compose", "-p", oid, "logs", "--no-color"].map(str::to_owned));
    } else {
        argv.push("logs".into());
    }
    if follow {
        argv.push("-f".into());
    }
    argv.push(format!("--tail={tail}"));
    if page != "compose" {
        argv.push(oid.to_owned());
    }
    argv
}

fn log(args: &[String], page: &str, oid: &str, tail: &Value) -> Result<String, String> {
    if !matches!(page, "running" | "containers" | "compose") {
        return Err("docker's logs are a container's or a Compose project's".into());
    }
    let tail = tail
        .as_u64()
        .filter(|t| *t > 0 && !tail.is_boolean())
        .unwrap_or(LOG_TAIL as u64);
    let argv = log_argv(args, page, oid, false, tail);
    let out = procs::run_merged(&argv, Duration::from_secs(TIMEOUT_S)).map_err(|e| {
        format!(
            "docker: {}",
            crate::state::os_text(&e, Some(std::path::Path::new(&argv[0])))
        )
    })?;
    if out.status.is_none() {
        return Err(format!(
            "docker: {}",
            procs::timed_out(&argv, Duration::from_secs(TIMEOUT_S))
        ));
    }
    let text = crate::text::decode_text(&out.output)?;
    if out.returncode() != 0 {
        let said = str::trim(&text);
        return Err(if said.is_empty() {
            wording::say("docker.exited", &[("code", json!(out.returncode()))])
        } else {
            said.to_owned()
        });
    }
    Ok(text)
}

/// {text, status} for argv run with nothing on its stdin, stdout and stderr together, stopped after timeout seconds.
pub(crate) fn run_command(argv: &[String], timeout: &Value) -> Value {
    let timeout = timeout
        .as_f64()
        .filter(|t| *t > 0.0 && !timeout.is_boolean())
        .map_or(EXEC_S, |t| t.min(EXEC_MOST_S));
    let tail = |out: &[u8]| {
        String::from_utf8_lossy(&out[out.len().saturating_sub(EXEC_BYTES)..]).into_owned()
    };
    match procs::run_merged(argv, Duration::from_secs_f64(timeout)) {
        Err(e) => {
            json!({"text": crate::state::os_text(&e, Some(std::path::Path::new(&argv[0]))), "status": 127})
        }
        Ok(out) if out.status.is_none() => {
            let seconds = timeout.round_ties_even() as i64;
            json!({"text": tail(&out.output) + &wording::say("docker.exec_timed_out", &[("seconds", json!(seconds))]), "status": -9})
        }
        Ok(out) => json!({"text": tail(&out.output), "status": out.returncode()}),
    }
}

fn act(args: &[String], page: &str, what: &str, oid: &str) -> Result<String, String> {
    let out = if page == "compose" {
        let verb = if what == "remove" { "down" } else { what };
        run(&with(args, &["compose", "-p", oid, verb]), 300).map_err(|f| f.text)?
    } else if matches!(page, "running" | "containers") {
        if what == "remove" {
            run(&with(args, &["stop", oid]), 120).map_err(|f| f.text)?;
            run(&with(args, &["rm", oid]), 120).map_err(|f| f.text)?
        } else {
            run(&with(args, &[what, oid]), 120).map_err(|f| f.text)?
        }
    } else if what == "remove" {
        let kind = match page {
            "images" => "image",
            "volumes" => "volume",
            _ => "network",
        };
        run(&with(args, &[kind, "rm", oid]), 120).map_err(|f| f.text)?
    } else {
        return Err(wording::say("docker.cant_do", &[("what", json!(what))]));
    };
    let said = str::trim(&out);
    if !said.is_empty() {
        return Ok(said.to_owned());
    }
    let name: String = if oid.chars().count() == 64 {
        oid.chars().take(12).collect()
    } else {
        oid.to_owned()
    };
    Ok(wording::say(
        "docker.done",
        &[("what", json!(what)), ("name", json!(name))],
    ))
}

/// The first name in a request that docker would take for an option (one that starts with -).
fn unsafe_field(msg: &Value) -> Option<&'static str> {
    ["context", "page", "id"]
        .into_iter()
        .find(|k| text(&msg[*k]).is_some_and(|v| v.starts_with('-')))
}

/// The reply's fields for a docker request.
pub(crate) fn answer(_host: &Host, msg: &Value) -> Answer {
    let what = msg["what"].clone();
    let fail = |e: String| Ok(json!({"what": what, "error": e}));
    if let Some(bad) = unsafe_field(msg) {
        return fail(format!("{bad} can't start with -"));
    }
    if let Some(missing) = deps::missing("docker") {
        return Ok(json!({"what": what, "missing": missing}));
    }
    if what == "contexts" {
        let mut out = json!({"what": what});
        for (k, v) in contexts_reply().as_object().unwrap() {
            out[k] = v.clone();
        }
        return Ok(out);
    }
    let Some(context) = text(&msg["context"]).filter(|c| !c.is_empty()) else {
        return fail("docker needs a context".into());
    };
    let page = text(&msg["page"]).unwrap_or_default();
    let all = pages();
    if !msg["page"].is_string() || !all.contains(&page) {
        let mut sorted = all.clone();
        sorted.sort();
        return fail(format!("docker takes a page: {}", sorted.join(", ")));
    }
    let args = match args_of(context) {
        Ok(args) => args,
        Err(e) => return fail(e),
    };
    let merged = |extra: Value| {
        let mut out = json!({"what": what});
        for (k, v) in extra.as_object().into_iter().flatten() {
            out[k] = v.clone();
        }
        out
    };
    if what == "list" {
        return Ok(match list(&args, page) {
            Ok(listed) => merged(listed),
            Err(f) => json!({"what": what, "fault": diagnose(&f.said, context)}),
        });
    }
    let Some(oid) = text(&msg["id"]).filter(|i| !i.is_empty()) else {
        return fail(format!(
            "docker's {} needs an id",
            crate::text::str_of(&what)
        ));
    };
    let result = match what.as_str().unwrap_or_default() {
        "inspect" => {
            let format = if truthy(&msg["format"]) {
                crate::text::str_of(&msg["format"])
            } else {
                "json".into()
            };
            inspect(&args, page, oid, &format).map(merged)
        }
        "logs" => log(&args, page, oid, &msg["tail"]).map(|t| json!({"what": what, "text": t})),
        "exec" => {
            if !matches!(page, "running" | "containers") {
                Err("docker's exec is a container's".to_owned())
            } else {
                match msg["command"]
                    .as_array()
                    .filter(|c| !c.is_empty() && c.iter().all(Value::is_string))
                {
                    None => Err("docker's exec needs a command: its argv".to_owned()),
                    Some(command) => {
                        let mut argv = argv_of(&args);
                        argv.extend(["exec".to_owned(), oid.to_owned()]);
                        argv.extend(command.iter().filter_map(|c| c.as_str().map(str::to_owned)));
                        Ok(merged(run_command(&argv, &msg["timeout"])))
                    }
                }
            }
        }
        w if ACTIONS.contains(&w) => {
            act(&args, page, w, oid).map(|said| json!({"what": what, "said": said}))
        }
        _ => {
            return fail(
                "docker takes contexts, list, inspect, logs, exec, start, stop, restart or remove"
                    .into(),
            );
        }
    };
    Ok(result.unwrap_or_else(|e| json!({"what": what, "error": e})))
}

/// docker_follow: a container's or a Compose project's log followed on this connection till docker ends or the
/// connection goes (then docker's told to stop, and killed 3 s on if it lingers). Blocking.
pub(crate) fn follow(_host: &Host, msg: &Value, tx: &Sender) {
    let req = req_of(msg);
    let send_end = |code: i64, said: Option<String>| {
        let _ = tx.send(encode(wire::DockerEnd {
            req: req.clone(),
            code: Some(code.into()),
            said,
            ..Default::default()
        }));
    };
    if let Some(bad) = unsafe_field(msg) {
        send_end(1, Some(format!("{bad} can't start with -")));
        return;
    }
    if msg["what"] != "logs" {
        let _ = tx.send(error(msg, "docker_follow takes logs"));
        return;
    }
    if let Some(missing) = deps::missing("docker") {
        send_end(1, Some(deps::say(&missing, "window.docker")));
        return;
    }
    let page = text(&msg["page"]).unwrap_or_default();
    let started = (|| -> Result<(std::process::Child, std::io::PipeReader), String> {
        let args = args_of(text(&msg["context"]).unwrap_or_default())?;
        let Some(oid) = text(&msg["id"])
            .filter(|i| !i.is_empty() && matches!(page, "running" | "containers" | "compose"))
        else {
            return Err(
                "docker_follow's logs need a container's or a Compose project's page and id".into(),
            );
        };
        let argv = log_argv(&args, page, oid, true, LOG_TAIL as u64);
        let (reader, writer) = std::io::pipe().map_err(|e| e.to_string())?;
        let mut command = Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(writer.try_clone().map_err(|e| e.to_string())?)
            .stderr(writer);
        let child = command
            .spawn()
            .map_err(|e| crate::state::os_text(&e, Some(std::path::Path::new(&argv[0]))))?;
        drop(command);
        Ok((child, reader))
    })();
    let (mut child, mut reader) = match started {
        Ok(started) => started,
        Err(e) => {
            send_end(1, Some(e));
            return;
        }
    };
    let pending = std::sync::Arc::new(Mutex::new(String::new()));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let kept = pending.clone();
    std::thread::spawn(move || {
        let mut decoder = crate::text::Decoder::default();
        let mut buf = vec![0; 65536];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            kept.lock().unwrap().push_str(&decoder.decode(&buf[..n]));
        }
        let _ = done_tx.send(());
    });
    let pid = child.id() as i32;
    let mut stopping: Option<Instant> = None;
    loop {
        let finished = !matches!(
            done_rx.recv_timeout(BATCH),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        );
        let text = std::mem::take(&mut *pending.lock().unwrap());
        if !text.is_empty() {
            let _ = tx.send(encode(wire::DockerText {
                req: req.clone(),
                text: Some(text),
                ..Default::default()
            }));
        }
        if finished {
            break;
        }
        if tx.is_closed() {
            match stopping {
                None => {
                    crate::platform::terminate_pid(pid as u32);
                    stopping = Some(Instant::now());
                }
                Some(at) if at.elapsed() > Duration::from_secs(3) => {
                    crate::platform::kill_pid(pid as u32);
                    let _ = child.kill();
                }
                _ => {}
            }
        }
    }
    let code = child
        .wait()
        .ok()
        .and_then(crate::platform::exit_code)
        .unwrap_or(-1);
    send_end(i64::from(code), None);
}

#[cfg(test)]
mod pinned {
    use super::*;

    /// What docker's own output (recorded) comes out as, kept in hostdocker_golden.json (written by the code before
    /// its typing, BaudeInternal#618) to be the same.
    fn golden() -> Value {
        const T: f64 = 1_900_000_000.0;
        let cols = || vec![("Name", Some("name")), ("Other", None)];
        let listed = |l: Listed| match l {
            Ok(l) => listed_reply(l).unwrap_or(Value::Null),
            Err(f) => json!({"fault": f.text, "said": f.said}),
        };
        let containers = [
            r#"{"ID":"aaaaaaaaaaaa1111","Names":"web,web-alias","Image":"nginx:1","State":"running","Status":"Up 2 hours (healthy)","Ports":"0.0.0.0:80->80/tcp, :::80->80/tcp","Labels":"com.docker.compose.project=site,a=b","CreatedAt":"2026-11-26 13:00:00 +0000 UTC"}"#,
            r#"{"ID":"bbbb","Names":"","Image":"x","State":"exited","Status":"Exited (1) 3 minutes ago","Labels":"","CreatedAt":"2026-11-26T13:00:00.5+01:00"}"#,
            r#"{"ID":"cccc","Names":"ok","State":"exited","Status":"Exited (0) 1 day ago","CreatedAt":"nonsense"}"#,
            r#"{"ID":"dddd","Names":"new","State":"created","Status":"Created"}"#,
            r#"{"ID":"eeee","Names":"loop","State":"restarting","Status":"Restarting (1) 5 seconds ago"}"#,
            r#"{"ID":"ffff","Names":"sick","State":"running","Status":"Up 1 minute (unhealthy)","Labels":{"com.docker.compose.project":"p2"}}"#,
            r#"{"ID":"gggg","Names":"warm","State":"running","Status":"Up 1 minute (health: starting)"}"#,
            "not json",
            r#"[1]"#,
        ]
        .join("\n");
        let images = r#"[{"Repository":"nginx","Tag":"1","ID":"sha256:0123456789abcdef0123","Size":"187MB","CreatedAt":"2026-11-20 10:00:00 +0000 UTC"},
            {"Repository":"<none>","Tag":"<none>","ID":"sha256:fedcba9876543210","Size":"1.2GB"},
            {"Repository":"","Tag":"","ID":"abc","Size":"0B"},
            {"Repository":"r","Tag":"t","ID":"id","Size":"weird"}, 5]"#;
        let volumes = "{\"Name\":\"v1\",\"Driver\":\"local\",\"Labels\":\"com.docker.compose.project=site\",\"Mountpoint\":\"/var/lib/docker/volumes/v1\"}\n{\"Name\":\"v2\"}";
        let networks = "{\"Name\":\"bridge\",\"ID\":\"0123456789abcdef0123\",\"Driver\":\"bridge\",\"Scope\":\"local\",\"CreatedAt\":\"2026-11-26 13:00:00.123 +0000 UTC\"}\n{\"Name\":\"mine\",\"ID\":\"\",\"Driver\":\"overlay\"}";
        let compose = r#"[{"Name":"site","Status":"running(2)","ConfigFiles":"/a/compose.yml, /b/c.yml"},{"Name":"half","Status":"running(1), exited(1)"},{"Name":"off","Status":"exited(2)"}]"#;
        let args = vec!["--context".to_owned(), "colima".to_owned()];
        let lists = json!([
            listed(containers_of(&containers, &args, cols(), T)),
            listed(images_of(images, cols(), T)),
            listed(volumes_of(volumes, cols())),
            listed(networks_of(networks, cols(), T)),
            listed(compose_of(compose, cols())),
            listed(compose_of("[not json", cols())),
        ]);
        let faults: Vec<Value> = [
            ("Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?", "default"),
            ("error during connect: connection refused", "colima"),
            ("dial unix /x/docker.sock: connect: no such file or directory", "colima-work"),
            ("dial unix: connect: connection refused", "podman"),
            ("Got permission denied while trying to connect", "default"),
            ("something\nelse happened", "default"),
            ("", "default"),
        ]
        .iter()
        .map(|(said, context)| diagnose(said, context))
        .collect();
        let inspected = json!([{"Id": "x", "Config": {"Env": ["A=1", "B: 2"], "Labels": {}, "Cmd": null, "Tty": false,
            "Port": 8080, "Empty": [], "Word": "yes", "Num": "1.5e3", "Nested": [{"a": [1, {"b": "c d"}]}, []]}}]);
        let commands: Vec<Value> = [
            (vec!["/bin/echo", "hi"], json!(5)),
            (vec!["/bin/sh", "-c", "echo out; echo err >&2; exit 3"], json!(null)),
            (vec!["/nonexistent/x"], json!(true)),
        ]
        .into_iter()
        .map(|(argv, t)| run_command(&argv.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>(), &t))
        .collect();
        let unsafe_fields: Vec<Value> = [json!({"context": "-x"}), json!({"page": "running", "id": "--rm"}), json!({"id": "ok"})]
            .iter()
            .map(|m| json!(unsafe_field(m)))
            .collect();
        json!({"lists": lists, "faults": faults, "yaml": yaml(&inspected, 0), "commands": commands,
            "unsafe": unsafe_fields, "objects": objects("[{\"a\":1}, 2, {\"b\":2}]").unwrap_or_default()})
    }

    #[test]
    fn what_docker_says_comes_out_as_it_did() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hostdocker_golden.json");
        let got = golden();
        if std::env::var_os("GOLDEN_WRITE").is_some() {
            std::fs::write(&path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
        }
        let want: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for k in ["lists", "faults", "yaml", "commands", "unsafe", "objects"] {
            assert_eq!(got[k], want[k], "{k}");
        }
    }
}
