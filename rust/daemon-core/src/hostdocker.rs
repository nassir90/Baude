//! Docker on this host, for every app's Docker view: docker's contexts and Colima's and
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
use serde::{Deserialize, Serialize, de::DeserializeOwned, de::IgnoredAny};
use serde_json::{Value, json};

use crate::{
    deps,
    jsonfields::{Loose, Said, Truthy, said},
    lookup::{full_time, tilde},
    procs,
    server::{Host, Sender},
    state::{encode, now},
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

fn argv_of(args: &[String]) -> Vec<String> {
    std::iter::once(deps::docker())
        .chain(args.iter().cloned())
        .collect()
}

/// docker's output for args, or a Fault with what it said (strict UTF-8).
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
            wording::say("docker.exited", &[("code", out.returncode().into())])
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

/// docker's (or colima's) --format json: an object a line, or one array of them; each that's a T (others passed
/// over).
fn objects<T: DeserializeOwned>(text: &str) -> Result<Vec<T>, Fault> {
    let text = str::trim(text);
    if text.starts_with('[') {
        let got: Vec<Loose<T>> =
            serde_json::from_str(text).map_err(|e| Fault::plain(e.to_string()))?;
        return Ok(got.into_iter().filter_map(Loose::into_is).collect());
    }
    Ok(crate::text::splitlines(text)
        .into_iter()
        .map(str::trim)
        // (a struct would take a JSON array as its fields in turn: only an object's one)
        .filter(|l| l.starts_with('{'))
        .filter_map(|l| serde_json::from_str::<T>(l).ok())
        .collect())
}

/// A field docker said, as its text ("" if it said none).
fn f(v: &Option<Said>) -> String {
    said(v).to_owned()
}

/// colima list --json's profiles.
#[derive(Deserialize)]
struct ColimaProfile {
    #[serde(default)]
    name: Option<Said>,
    #[serde(default)]
    status: Option<Said>,
}

/// docker context ls's contexts.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ContextLine {
    #[serde(default)]
    name: Option<Said>,
    #[serde(default)]
    docker_endpoint: Option<Said>,
    #[serde(default)]
    current: Option<Truthy>,
}

/// A container's, volume's or the like's labels: as a map, or as docker ps writes them (a=b,c=d).
#[derive(Deserialize)]
#[serde(untagged)]
enum Labels {
    Map(std::collections::BTreeMap<String, Loose<String>>),
    Text(String),
    Other(IgnoredAny),
}

/// The Compose project its labels say it's of ("" if none).
fn project_of(labels: &Option<Labels>) -> String {
    match labels {
        Some(Labels::Map(m)) => m
            .get("com.docker.compose.project")
            .and_then(Loose::get)
            .cloned()
            .unwrap_or_default(),
        Some(Labels::Text(t)) => t
            .split(',')
            .filter_map(|part| part.split_once('=').or(Some((part, ""))))
            .filter(|(k, _)| !k.is_empty())
            .find(|(k, _)| str::trim(k) == "com.docker.compose.project")
            .map(|(_, v)| v.to_owned())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// docker ps's containers.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ContainerLine {
    #[serde(rename = "ID", default)]
    id: Option<Said>,
    #[serde(default)]
    names: Option<Said>,
    #[serde(default)]
    image: Option<Said>,
    #[serde(default)]
    state: Option<Said>,
    #[serde(default)]
    status: Option<Said>,
    #[serde(default)]
    ports: Option<Said>,
    #[serde(default)]
    labels: Option<Labels>,
    #[serde(default)]
    created_at: Option<Loose<String>>,
}

/// docker image ls's images.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ImageLine {
    #[serde(default)]
    repository: Option<Said>,
    #[serde(default)]
    tag: Option<Said>,
    #[serde(rename = "ID", default)]
    id: Option<Said>,
    #[serde(default)]
    size: Option<Said>,
    #[serde(default)]
    created_at: Option<Loose<String>>,
}

/// docker volume ls's volumes.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct VolumeLine {
    #[serde(default)]
    name: Option<Said>,
    #[serde(default)]
    driver: Option<Said>,
    #[serde(default)]
    labels: Option<Labels>,
    #[serde(default)]
    mountpoint: Option<Said>,
}

/// docker network ls's networks.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NetworkLine {
    #[serde(default)]
    name: Option<Said>,
    #[serde(rename = "ID", default)]
    id: Option<Said>,
    #[serde(default)]
    driver: Option<Said>,
    #[serde(default)]
    scope: Option<Said>,
    #[serde(default)]
    created_at: Option<Loose<String>>,
}

/// docker compose ls's projects.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ComposeLine {
    #[serde(default)]
    name: Option<Said>,
    #[serde(default)]
    status: Option<Said>,
    #[serde(default)]
    config_files: Option<Said>,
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
    objects::<ColimaProfile>(&listed)
        .unwrap_or_default()
        .iter()
        .filter(|p| {
            p.status
                .as_ref()
                .is_some_and(|s| s.0.to_lowercase() == "running")
        })
        .map(|p| {
            let name = Some(f(&p.name))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "default".into());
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
    let listed: Vec<ContextLine> = run(&strs(&["context", "ls", "--format", "json"]), 10)
        .and_then(|t| objects(&t))
        .unwrap_or_default();
    let mut out: Vec<(Context, String)> = listed
        .iter()
        .filter(|c| !said(&c.name).is_empty())
        .map(|c| {
            let name = f(&c.name);
            (
                Context {
                    name: name.clone(),
                    current: c.current.is_some_and(|t| t.0),
                    args: vec!["--context".into(), name],
                },
                f(&c.docker_endpoint),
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
        .ok_or_else(|| wording::say("docker.no_such_context", &[("context", name.into())]))
}

/// Why Docker can't be reached, from what docker said.
fn diagnose(said: &str, context: &str) -> wire::DockerFault {
    diagnose_on(cfg!(target_os = "macos"), said, context)
}

/// (mac: what starts Docker there)
fn diagnose_on(mac: bool, said: &str, context: &str) -> wire::DockerFault {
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
    let fault = |title: &str, fix: Option<String>| wire::DockerFault {
        title: wording::say(title, &[]),
        why: Some(why.to_owned()),
        fix: Some(fix),
        said: Some(said.to_owned()),
    };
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
        return fault("docker.not_running", Some(fix));
    }
    if low.contains("permission denied") {
        return fault(
            "docker.not_allowed",
            (!mac).then(|| "sudo usermod -aG docker $USER".to_owned()),
        );
    }
    fault("docker.failed", None)
}

/// The contexts there are, and the view's sections.
fn contexts_reply() -> (Vec<wire::DockerContext>, Vec<wire::DockerSection>) {
    let contexts = contexts(true)
        .into_iter()
        .map(|c| wire::DockerContext {
            name: c.name,
            current: Some(c.current),
        })
        .collect();
    let sections = SECTIONS
        .iter()
        .map(|(t, icon, pages)| wire::DockerSection {
            title: (*t).to_owned(),
            icon: Some((*icon).to_owned()),
            pages: Some(
                pages
                    .iter()
                    .map(|(p, k, w)| wire::DockerPage {
                        title: (*p).to_owned(),
                        key: (*k).to_owned(),
                        what: Some((*w).to_owned()),
                    })
                    .collect(),
            ),
        })
        .collect();
    (contexts, sections)
}

/// docker's CreatedAt ("2026-11-26 13:00:00 +0000 UTC", or RFC 3339) as seconds since the epoch, or None.
fn when(value: &Option<Loose<String>>) -> Option<i64> {
    let text = value
        .as_ref()
        .and_then(Loose::get)
        .filter(|t| !t.is_empty())?;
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
fn bytes_of(text: &str) -> Option<f64> {
    let m = regex!(r"^\s*([\d.]+)\s*([kKMGTP]?i?B)?").captures(text)?;
    let n = m[1].parse::<f64>().ok()?;
    let unit = m.get(2).map_or('B', |u| {
        u.as_str().chars().next().unwrap().to_ascii_uppercase()
    });
    Some(n * 1000f64.powi("BKMGTP".find(unit).unwrap_or(0) as i32))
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

use wire::DockerRowKeysItem as Key;

fn number(n: f64) -> Option<Key> {
    serde_json::Number::from_f64(n).map(Key::Number)
}

fn worded(text: &str) -> Option<Key> {
    Some(Key::String(text.to_owned()))
}

/// One of a row's cells: what it shows, what it sorts by, its tone and its tip.
struct Cell {
    text: String,
    /// What it sorts by: a number, its text, or nothing.
    key: Option<Key>,
    tone: &'static str,
    tip: String,
}

/// (age, its key: seconds, its tip: the time in full).
fn age(at: Option<i64>, t: f64) -> Cell {
    match at {
        Some(at) => Cell {
            text: baude_units::age(t - at as f64),
            key: number(t - at as f64),
            tone: "",
            tip: full_time(at as f64),
        },
        None => Cell {
            text: String::new(),
            key: None,
            tone: "",
            tip: String::new(),
        },
    }
}

/// A row of the view's table.
struct Row<'a> {
    id: String,
    name: String,
    cells: Vec<Cell>,
    actions: &'a [&'a str],
    logs: bool,
    shell: Vec<String>,
    running: bool,
    filters: Option<Vec<String>>,
}

fn row(r: Row) -> wire::DockerRow {
    wire::DockerRow {
        id: r.id,
        name: r.name,
        tones: Some(r.cells.iter().map(|c| c.tone.to_owned()).collect()),
        tips: Some(r.cells.iter().map(|c| c.tip.clone()).collect()),
        keys: Some(r.cells.iter().map(|c| c.key.clone()).collect()),
        cells: Some(r.cells.into_iter().map(|c| c.text).collect()),
        filters: r.filters.filter(|f| !f.is_empty()),
        actions: Some(r.actions.iter().map(|a| (*a).to_owned()).collect()),
        logs: Some(r.logs),
        shell: Some(r.shell),
        running: Some(r.running),
    }
}

fn plain(text: &str) -> Cell {
    Cell {
        text: text.to_owned(),
        key: worded(text),
        tone: "",
        tip: String::new(),
    }
}

fn short(text: &str, key: &str) -> Cell {
    Cell {
        text: text.to_owned(),
        key: worded(key),
        tone: "",
        tip: String::new(),
    }
}

fn with(args: &[String], more: &[&str]) -> Vec<String> {
    args.iter()
        .cloned()
        .chain(more.iter().map(|m| (*m).to_owned()))
        .collect()
}

type Columns = Vec<(&'static str, Option<&'static str>)>;
type Listed = Result<(Columns, Vec<wire::DockerRow>), Fault>;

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
    containers_of(&run(&with(args, &more), TIMEOUT_S)?, args, cols, t, &deps::docker())
}

/// docker ps's output as the page's rows.
fn containers_of(out: &str, args: &[String], cols: Columns, t: f64, executable: &str) -> Listed {
    let mut rows = Vec::new();
    for c in objects::<ContainerLine>(out)? {
        let (cid, state, status) = (f(&c.id), f(&c.state).to_lowercase(), f(&c.status));
        let names = Some(f(&c.names))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| cid.chars().take(12).collect());
        let name = names.split(',').next().unwrap_or_default().to_owned();
        let ports = f(&c.ports)
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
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
        let shell = if running {
            std::iter::once(executable.to_owned())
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
        let status_cell = Cell {
            text: shown.clone(),
            key: worded(&shown),
            tone: tone(&state, &status),
            tip: String::new(),
        };
        rows.push(row(Row {
            id: cid.clone(),
            name: name.clone(),
            cells: vec![
                plain(&name),
                plain(&f(&c.image)),
                status_cell,
                plain(&ports),
                plain(&project_of(&c.labels)),
                age(when(&c.created_at), t),
            ],
            actions,
            logs: true,
            shell,
            running,
            filters: Some(filters),
        }));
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
    images_of(
        &run(&with(args, &["image", "ls", "--format", "json"]), TIMEOUT_S)?,
        cols,
        t,
    )
}

fn images_of(out: &str, cols: Columns, t: f64) -> Listed {
    let mut rows = Vec::new();
    for i in objects::<ImageLine>(out)? {
        let or_none = |v: &Option<Said>| {
            Some(f(v))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "<none>".into())
        };
        let (repo, tag, iid) = (or_none(&i.repository), or_none(&i.tag), f(&i.id));
        let name = if repo != "<none>" {
            format!("{repo}:{tag}")
        } else {
            iid.clone()
        };
        let size = f(&i.size);
        let id = if repo == "<none>" || tag == "<none>" {
            iid.clone()
        } else {
            name.clone()
        };
        let shown: String = iid
            .strip_prefix("sha256:")
            .unwrap_or(&iid)
            .chars()
            .take(12)
            .collect();
        let size_cell = Cell {
            text: size.clone(),
            key: bytes_of(&size).and_then(number),
            tone: "",
            tip: String::new(),
        };
        rows.push(row(Row {
            id,
            name,
            cells: vec![
                plain(&repo),
                plain(&tag),
                short(&shown, &iid),
                size_cell,
                age(when(&i.created_at), t),
            ],
            actions: &["remove"],
            logs: false,
            shell: vec![],
            running: false,
            filters: None,
        }));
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
    volumes_of(
        &run(
            &with(args, &["volume", "ls", "--format", "json"]),
            TIMEOUT_S,
        )?,
        cols,
    )
}

fn volumes_of(out: &str, cols: Columns) -> Listed {
    let mut rows = Vec::new();
    for v in objects::<VolumeLine>(out)? {
        let name = f(&v.name);
        rows.push(row(Row {
            id: name.clone(),
            name: name.clone(),
            cells: vec![
                plain(&name),
                plain(&f(&v.driver)),
                plain(&project_of(&v.labels)),
                plain(&f(&v.mountpoint)),
            ],
            actions: &["remove"],
            logs: false,
            shell: vec![],
            running: false,
            filters: None,
        }));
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
    networks_of(
        &run(
            &with(args, &["network", "ls", "--no-trunc", "--format", "json"]),
            TIMEOUT_S,
        )?,
        cols,
        t,
    )
}

fn networks_of(out: &str, cols: Columns, t: f64) -> Listed {
    let mut rows = Vec::new();
    for n in objects::<NetworkLine>(out)? {
        let (name, nid) = (f(&n.name), f(&n.id));
        let shown: String = nid.chars().take(12).collect();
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
        rows.push(row(Row {
            id,
            name: name.clone(),
            cells: vec![
                plain(&name),
                plain(&f(&n.driver)),
                plain(&f(&n.scope)),
                short(&shown, &nid),
                age(when(&n.created_at), t),
            ],
            actions,
            logs: false,
            shell: vec![],
            running: false,
            filters: None,
        }));
    }
    Ok((cols, rows))
}

fn compose(args: &[String]) -> Listed {
    let cols = vec![
        ("Name", Some("name")),
        ("Status", Some("status")),
        ("Config Files", None),
    ];
    compose_of(
        &run(
            &with(args, &["compose", "ls", "--all", "--format", "json"]),
            TIMEOUT_S,
        )?,
        cols,
    )
}

fn compose_of(out: &str, cols: Columns) -> Listed {
    let mut rows = Vec::new();
    for p in objects::<ComposeLine>(out)? {
        let (name, status) = (f(&p.name), f(&p.status));
        let running = status.contains("running");
        let tone = if running && status.contains('(') && !status.contains(',') {
            "ok"
        } else if running {
            "warn"
        } else {
            ""
        };
        let files = f(&p.config_files)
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
        let status_cell = Cell {
            text: status.clone(),
            key: worded(&status),
            tone,
            tip: String::new(),
        };
        rows.push(row(Row {
            id: name.clone(),
            name: name.clone(),
            cells: vec![plain(&name), status_cell, plain(&files)],
            actions,
            logs: true,
            shell: vec![],
            running,
            filters: None,
        }));
    }
    Ok((cols, rows))
}

/// A page's table: its columns and rows.
type Table = (Vec<wire::DockerColumn>, Vec<wire::DockerRow>);

fn list(args: &[String], page: &str) -> Result<Table, Fault> {
    let t = now();
    let listed = match page {
        "running" | "containers" => containers(args, page == "containers", t),
        "images" => images(args, t),
        "volumes" => volumes(args),
        "networks" => networks(args, t),
        _ => compose(args),
    };
    Ok(listed_reply(listed?))
}

fn listed_reply((cols, rows): (Columns, Vec<wire::DockerRow>)) -> Table {
    let cols = cols
        .iter()
        .map(|(t, k)| wire::DockerColumn {
            title: (*t).to_owned(),
            kind: Some(k.map(str::to_owned)),
        })
        .collect();
    (cols, rows)
}

// ---- inspect: docker's own JSON (another program's data, shown unread), as it is or as YAML

/// (any JSON: docker inspect's own, shown as it is)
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

/// (any JSON: docker inspect's own, shown as it is)
fn empty_or_scalar(x: &Value) -> String {
    match x {
        Value::Object(m) if m.is_empty() => "{}".into(),
        Value::Array(a) if a.is_empty() => "[]".into(),
        _ => scalar(x),
    }
}

/// (any JSON: docker inspect's own, shown as it is)
fn filled(x: &Value) -> bool {
    matches!(x, Value::Object(m) if !m.is_empty()) || matches!(x, Value::Array(a) if !a.is_empty())
}

/// v (JSON's) as YAML, block style: what inspect's YAML is.
/// (any JSON: docker inspect's own, shown as it is)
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

/// An object inspected: (its text, the file it's saved as).
fn inspect(
    args: &[String],
    page: &str,
    oid: &str,
    format: Option<wire::DockerFormat>,
) -> Result<(String, &'static str), String> {
    // (docker's own JSON: another program's data, shown unread)
    let got: Value = if page == "compose" {
        let out = run(
            &with(
                args,
                &["compose", "-p", oid, "ps", "--all", "--format", "json"],
            ),
            TIMEOUT_S,
        )
        .map_err(|f| f.text)?;
        json!(objects::<serde_json::Map<String, Value>>(&out).map_err(|f| f.text)?)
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
    if format == Some(wire::DockerFormat::Yaml) {
        return Ok((yaml(&got, 0), "inspect.yaml"));
    }
    Ok((
        serde_json::to_string_pretty(&got).unwrap_or_default() + "\n",
        "inspect.json",
    ))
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

fn log(args: &[String], page: &str, oid: &str, tail: Option<i64>) -> Result<String, String> {
    if !matches!(page, "running" | "containers" | "compose") {
        return Err("docker's logs are a container's or a Compose project's".into());
    }
    let tail = tail
        .filter(|t| *t > 0)
        .map_or(LOG_TAIL as u64, |t| t as u64);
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
            wording::say("docker.exited", &[("code", out.returncode().into())])
        } else {
            said.to_owned()
        });
    }
    Ok(text)
}

/// A command run: what it wrote (stdout and stderr together, its last EXEC_BYTES), and how it ended.
#[derive(Debug, Serialize)]
pub(crate) struct Ran {
    pub text: String,
    pub status: i64,
}

/// argv run with nothing on its stdin, stdout and stderr together, stopped after timeout seconds (EXEC_S if none).
pub(crate) fn run_command(argv: &[String], timeout: Option<f64>) -> Ran {
    let timeout = timeout
        .filter(|t| *t > 0.0)
        .map_or(EXEC_S, |t| t.min(EXEC_MOST_S));
    let tail = |out: &[u8]| {
        String::from_utf8_lossy(&out[out.len().saturating_sub(EXEC_BYTES)..]).into_owned()
    };
    match procs::run_merged(argv, Duration::from_secs_f64(timeout)) {
        Err(e) => Ran {
            text: crate::state::os_text(&e, Some(std::path::Path::new(&argv[0]))),
            status: 127,
        },
        Ok(out) if out.status.is_none() => {
            let seconds = timeout.round_ties_even() as i64;
            let text = tail(&out.output)
                + &wording::say("docker.exec_timed_out", &[("seconds", seconds.into())]);
            Ran { text, status: -9 }
        }
        Ok(out) => Ran {
            text: tail(&out.output),
            status: i64::from(out.returncode()),
        },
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
        return Err(wording::say("docker.cant_do", &[("what", what.into())]));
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
        &[("what", what.into()), ("name", name.into())],
    ))
}

/// The first name in a request that docker would take for an option (one that starts with -).
fn unsafe_field(
    context: &Option<String>,
    page: &Option<String>,
    id: &Option<String>,
) -> Option<&'static str> {
    [("context", context), ("page", page), ("id", id)]
        .into_iter()
        .find(|(_, v)| v.as_deref().is_some_and(|v| v.starts_with('-')))
        .map(|(k, _)| k)
}

/// A request's what, as it says it.
fn what_name(what: Option<wire::DockerWhat>) -> Option<String> {
    let what = serde_json::to_string(&what?).ok()?;
    Some(what.trim_matches('"').to_owned())
}

/// docker's answer to a request (but its req).
pub(crate) fn answer(_host: &Host, msg: &wire::Docker) -> wire::DockerReply {
    use wire::DockerWhat as What;
    let what = what_name(msg.what);
    let reply = || wire::DockerReply {
        what: what.clone(),
        ..Default::default()
    };
    let fail = |e: String| wire::DockerReply {
        error: Some(e),
        ..reply()
    };
    if let Some(bad) = unsafe_field(&msg.context, &msg.page, &msg.id) {
        return fail(format!("{bad} can't start with -"));
    }
    if let Some(missing) = deps::missing("docker") {
        return wire::DockerReply {
            missing: Some(missing),
            ..reply()
        };
    }
    if msg.what == Some(What::Contexts) {
        let (contexts, sections) = contexts_reply();
        return wire::DockerReply {
            contexts: Some(contexts),
            sections: Some(sections),
            ..reply()
        };
    }
    let Some(context) = msg.context.as_deref().filter(|c| !c.is_empty()) else {
        return fail("docker needs a context".into());
    };
    let all = pages();
    let Some(page) = msg.page.as_deref().filter(|p| all.contains(p)) else {
        let mut sorted = all.clone();
        sorted.sort();
        return fail(format!("docker takes a page: {}", sorted.join(", ")));
    };
    let args = match args_of(context) {
        Ok(args) => args,
        Err(e) => return fail(e),
    };
    if msg.what == Some(What::List) {
        return match list(&args, page) {
            Ok((columns, rows)) => wire::DockerReply {
                columns: Some(columns),
                rows: Some(rows),
                ..reply()
            },
            Err(f) => wire::DockerReply {
                fault: Some(diagnose(&f.said, context)),
                ..reply()
            },
        };
    }
    let Some(oid) = msg.id.as_deref().filter(|i| !i.is_empty()) else {
        return fail(format!(
            "docker's {} needs an id",
            what.as_deref().unwrap_or("null")
        ));
    };
    let result = match msg.what {
        Some(What::Inspect) => {
            inspect(&args, page, oid, msg.format).map(|(text, file)| wire::DockerReply {
                text: Some(text),
                file: Some(file.to_owned()),
                ..reply()
            })
        }
        Some(What::Logs) => {
            log(&args, page, oid, msg.tail.as_ref().and_then(|t| t.as_i64())).map(|text| {
                wire::DockerReply {
                    text: Some(text),
                    ..reply()
                }
            })
        }
        Some(What::Exec) => {
            if !matches!(page, "running" | "containers") {
                Err("docker's exec is a container's".to_owned())
            } else {
                match msg.command.as_ref().filter(|c| !c.is_empty()) {
                    None => Err("docker's exec needs a command: its argv".to_owned()),
                    Some(command) => {
                        let mut argv = argv_of(&args);
                        argv.extend(["exec".to_owned(), oid.to_owned()]);
                        argv.extend(command.iter().cloned());
                        let ran = run_command(&argv, msg.timeout.as_ref().and_then(|t| t.as_f64()));
                        Ok(wire::DockerReply {
                            text: Some(ran.text),
                            status: Some(ran.status.into()),
                            ..reply()
                        })
                    }
                }
            }
        }
        Some(w @ (What::Start | What::Stop | What::Restart | What::Remove)) => {
            let w = what_name(Some(w)).unwrap_or_default();
            act(&args, page, &w, oid).map(|said| wire::DockerReply {
                said: Some(said),
                ..reply()
            })
        }
        _ => {
            return fail(
                "docker takes contexts, list, inspect, logs, exec, start, stop, restart or remove"
                    .into(),
            );
        }
    };
    result.unwrap_or_else(fail)
}

/// docker_follow: a container's or a Compose project's log followed on this connection till docker ends or the
/// connection goes (then docker's told to stop, and killed 3 s on if it lingers). Blocking.
pub(crate) fn follow(_host: &Host, msg: &wire::DockerFollow, tx: &Sender) {
    let req = Some(msg.req.clone().flatten());
    let send_end = |code: i64, said: Option<String>| {
        let _ = tx.send(encode(wire::DockerEnd {
            req: req.clone(),
            code: Some(code.into()),
            said,
            ..Default::default()
        }));
    };
    if let Some(bad) = unsafe_field(&msg.context, &msg.page, &msg.id) {
        send_end(1, Some(format!("{bad} can't start with -")));
        return;
    }
    if msg.what.is_none() {
        let error = wire::Error {
            req: req.clone(),
            error: "docker_follow takes logs".into(),
            ..Default::default()
        };
        let _ = tx.send(encode(error));
        return;
    }
    if let Some(missing) = deps::missing("docker") {
        send_end(1, Some(deps::say(&missing, "window.docker")));
        return;
    }
    let page = msg.page.as_deref().unwrap_or_default();
    let started = (|| -> Result<(std::process::Child, std::io::PipeReader), String> {
        let args = args_of(msg.context.as_deref().unwrap_or_default())?;
        let Some(oid) = msg
            .id
            .as_deref()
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
            Ok(l) => {
                let (columns, rows) = listed_reply(l);
                json!({"columns": columns, "rows": rows})
            }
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
            listed(containers_of(&containers, &args, cols(), T, "docker")),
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
        .map(|(said, context)| json!(diagnose_on(true, said, context)))
        .collect();
        let inspected = json!([{"Id": "x", "Config": {"Env": ["A=1", "B: 2"], "Labels": {}, "Cmd": null, "Tty": false,
            "Port": 8080, "Empty": [], "Word": "yes", "Num": "1.5e3", "Nested": [{"a": [1, {"b": "c d"}]}, []]}}]);
        let commands: Vec<Value> = [
            (vec!["/bin/echo", "hi"], Some(5.0)),
            (
                vec!["/bin/sh", "-c", "echo out; echo err >&2; exit 3"],
                None,
            ),
            (vec!["/nonexistent/x"], None),
        ]
        .into_iter()
        .map(|(argv, t)| {
            json!(run_command(
                &argv.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>(),
                t
            ))
        })
        .collect();
        let s = |v: &str| Some(v.to_owned());
        let unsafe_fields: Vec<Value> = [
            (s("-x"), None, None),
            (None, s("running"), s("--rm")),
            (None, None, s("ok")),
        ]
        .iter()
        .map(|(c, p, i)| json!(unsafe_field(c, p, i)))
        .collect();
        json!({"lists": lists, "faults": faults, "yaml": yaml(&inspected, 0), "commands": commands,
            "unsafe": unsafe_fields, "objects": objects::<serde_json::Map<String, Value>>("[{\"a\":1}, 2, {\"b\":2}]").unwrap_or_default()})
    }

    #[test]
    fn status_keeps_health_and_exit_codes_while_filters_use_the_state() {
        let output = r#"{"ID":"one","State":"running","Status":"Up 2 hours (healthy)"}
{"ID":"two","State":"exited","Status":"Exited (12) a minute ago"}"#;
        let (_, rows) = containers_of(output, &[], vec![], 0., "/test/bin/docker").ok().unwrap();
        for (row, label, filter) in [(&rows[0], "Running (healthy)", "Running"), (&rows[1], "Exited (12)", "Exited")] {
            assert_eq!(row.cells.as_ref().unwrap()[2], label);
            assert_eq!(row.filters.as_ref().unwrap()[2], filter);
        }
        assert_eq!(rows[0].shell.as_ref().unwrap()[0], "/test/bin/docker");
        assert!(rows[1].shell.as_ref().unwrap().is_empty());
    }

    #[test]
    fn linux_starts_docker_its_own_way() {
        let fix = |said: &str, context: &str| diagnose_on(false, said, context).fix.flatten();
        assert_eq!(fix("Is the docker daemon running?", "default").as_deref(), Some("sudo systemctl start docker"));
        assert_eq!(fix("connection refused", "podman").as_deref(), Some("systemctl --user start podman.socket"));
        assert_eq!(fix("connection refused", "colima").as_deref(), Some("colima start"));
        assert_eq!(fix("permission denied", "default").as_deref(), Some("sudo usermod -aG docker $USER"));
    }

    #[test]
    fn what_docker_says_comes_out_as_it_did() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hostdocker_golden.json");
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
