//! The programs a host's features need that aren't Baude's own (schema/deps), as baudelib/deps.py finds them:
//! `program` (where one is), `info` (the wire's Dep) and `missing` (its Dep if it isn't here). A way is an env var
//! (`decides`: set, even empty, it's the only answer), `which` (on PATH, but not `not`), a `glob`, a `run` that
//! succeeds (its answer kept 30 s), or a probe. A GObject typelib is found by its file, a Python module by python3's
//! import system. BAUDE_HIDE_DEPS hides some, as in Python.
#![allow(dead_code)] // (used as the area ports land)

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use baude_wire::types as wire;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{state::expand, wording};

const RUN_KEPT: Duration = Duration::from_secs(30);
const SYSTEM: &str = if cfg!(target_os = "macos") {
    "macos"
} else if cfg!(target_os = "windows") {
    "windows"
} else {
    "linux"
};

/// One of schema/deps: a program or library a feature needs (its fields read here).
#[derive(Deserialize)]
struct Entry {
    name: String,
    #[serde(rename = "where")]
    place: Option<wire::DepWhere>,
    group: Option<String>,
    link: Option<String>,
    /// A check's: the program it checks.
    of: Option<String>,
    /// What's said of it while it's there (a copy key; deps.installed if none).
    ready: Option<String>,
    /// Not needed where there's a display.
    #[serde(default)]
    no_display: bool,
    /// How it's found, by system.
    #[serde(default)]
    detect: HashMap<String, Vec<Way>>,
    /// How it's found installed but not running (one with start), by system.
    #[serde(default)]
    installed: HashMap<String, Vec<Way>>,
    /// The command that installs it, by platform.
    #[serde(default)]
    install: HashMap<String, String>,
    /// The command that starts it, by platform.
    start: Option<HashMap<String, String>>,
}

/// A way it's found: an env var, on PATH, a glob, a probe, a GObject typelib, a Python module, or a command that runs.
#[derive(Default, Deserialize)]
struct Way {
    env: Option<String>,
    /// Set (even empty), env's the only answer.
    #[serde(default)]
    decides: bool,
    which: Option<String>,
    /// which's, but not this one.
    not: Option<String>,
    glob: Option<String>,
    probe: Option<String>,
    gi: Option<String>,
    version: Option<String>,
    python: Option<String>,
    run: Option<Vec<String>>,
}

fn table() -> &'static HashMap<String, Entry> {
    static TABLE: OnceLock<HashMap<String, Entry>> = OnceLock::new();
    TABLE.get_or_init(|| {
        wording::DEPS
            .iter()
            .map(|(name, text)| ((*name).to_owned(), serde_json::from_str(text).expect("schema/deps JSON")))
            .collect()
    })
}

/// Its ways on this system.
fn detect(d: &Entry) -> &[Way] {
    d.detect.get(SYSTEM).map(Vec::as_slice).unwrap_or_default()
}

/// Python's shutil.which: a runnable file of that name on PATH (a path with a slash: itself, if runnable).
pub(crate) fn which(name: &str) -> Option<PathBuf> {
    which::which(name).ok()
}

fn hidden() -> Vec<String> {
    env::var("BAUDE_HIDE_DEPS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The first runnable path (sorted, os.access X_OK, as Python's: a folder counts) that pattern, its ~ expanded, names.
fn glob_first(pattern: &str) -> Option<PathBuf> {
    let path = expand(pattern);
    let mut found: Vec<PathBuf> = glob::glob(&path.to_string_lossy())
        .ok()?
        .filter_map(Result::ok)
        .collect();
    found.sort();
    found.into_iter().find(|p| {
        #[cfg(unix)]
        {
            p.metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        {
            p.exists()
        }
    })
}

fn path_of(way: &Way) -> Option<PathBuf> {
    if let Some(var) = &way.env {
        let exe = env::var(var).ok().filter(|e| !e.is_empty())?;
        return which(&expand(&exe).to_string_lossy());
    }
    if let Some(name) = &way.which {
        let exe = which(name)?;
        return (way.not.as_deref() != Some(&*exe.to_string_lossy())).then_some(exe);
    }
    if let Some(pattern) = &way.glob {
        return glob_first(pattern);
    }
    None
}

fn ran(argv: &[String]) -> bool {
    static RUNS: OnceLock<Mutex<HashMap<Vec<String>, (Instant, bool)>>> = OnceLock::new();
    let runs = RUNS.get_or_init(Default::default);
    if let Some((at, ok)) = runs.lock().unwrap().get(argv)
        && at.elapsed() < RUN_KEPT
    {
        return *ok;
    }
    let ok = argv.first().is_some_and(|exe| {
        crate::procs::run(
            Command::new(exe)
                .args(&argv[1..])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
            None,
            Some(Duration::from_secs(10)),
        )
        .is_ok_and(|out| out.code == Some(0))
    });
    runs.lock()
        .unwrap()
        .insert(argv.to_vec(), (Instant::now(), ok));
    ok
}

/// A probe's count (kube_contexts, gh_signed_in), None for not ready.
fn probe(name: &str) -> Option<i64> {
    match name {
        "kube_contexts" => crate::hostkube::context_count(),
        "gh_signed_in" => {
            let exe = program("gh")?;
            ran(&[
                exe.to_string_lossy().into_owned(),
                "auth".into(),
                "token".into(),
            ])
            .then_some(1)
        }
        // (Ollama's and MLX's: the providers' own looks, BaudeInternal#603)
        "ollama" | "mlx" => crate::providers::probe(name),
        _ => None,
    }
}

/// Is a GObject typelib of namespace and version here (GI_TYPELIB_PATH's, then the system's folders)? The apps load
/// it with PyGObject; the host only looks for its file.
fn typelib(namespace: &str, version: &str) -> bool {
    let file = format!("{namespace}-{version}.typelib");
    let mut dirs: Vec<PathBuf> = env::var_os("GI_TYPELIB_PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    for dir in [
        "/opt/homebrew/lib",
        "/usr/local/lib",
        "/usr/lib",
        "/usr/lib64",
    ] {
        dirs.push(Path::new(dir).join("girepository-1.0"));
    }
    if let Ok(entries) = std::fs::read_dir("/usr/lib") {
        dirs.extend(entries.flatten().map(|e| e.path().join("girepository-1.0")));
    }
    dirs.iter().any(|d| d.join(&file).is_file())
}

/// What a way gives: Some(None) found, Some(Some(n)) a probe's count, None not found.
fn found(way: &Way) -> Option<Option<i64>> {
    if way.env.is_some() || way.which.is_some() || way.glob.is_some() {
        return path_of(way).map(|_| None);
    }
    if let Some(name) = &way.probe {
        return probe(name).map(Some);
    }
    if let (Some(namespace), Some(version)) = (&way.gi, &way.version) {
        return typelib(namespace, version).then_some(None);
    }
    if let Some(module) = &way.python {
        // (a module the apps' Python can import, asked of python3 on PATH)
        let argv = [
            "python3",
            "-c",
            "import importlib.util, sys; sys.exit(importlib.util.find_spec(sys.argv[1]) is None)",
            module,
        ];
        return ran(&argv.map(str::to_owned)).then_some(None);
    }
    if let Some(argv) = &way.run {
        return ran(argv).then_some(None);
    }
    None
}

/// Whether one decides: its env var's set.
fn decides(way: &Way) -> bool {
    way.decides && way.env.as_ref().is_some_and(|var| env::var_os(var).is_some())
}

fn finds(ways: &[Way]) -> Option<Option<i64>> {
    for way in ways {
        if decides(way) {
            return found(way);
        }
        if let Some(got) = found(way) {
            return Some(got);
        }
    }
    None
}

/// Where a program's found (its first env, which or glob way that finds it), or None.
pub(crate) fn program(key: &str) -> Option<PathBuf> {
    for way in detect(table().get(key)?) {
        if decides(way) {
            return path_of(way);
        }
        if let Some(path) = path_of(way) {
            return Some(path);
        }
    }
    None
}

fn has_display() -> bool {
    SYSTEM == "macos"
        || env::var("DISPLAY").is_ok_and(|d| !d.is_empty())
        || env::var("WAYLAND_DISPLAY").is_ok_and(|d| !d.is_empty())
}

fn needed(d: &Entry) -> bool {
    d.detect.contains_key(SYSTEM) && !(d.no_display && has_display())
}

/// Which install command is this machine's (by /etc/os-release on Linux), as deps.platform.
fn platform() -> Option<&'static str> {
    if SYSTEM == "macos" {
        return Some("macos");
    }
    let text = std::fs::read_to_string("/etc/os-release").ok()?;
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{name}=")))
            .unwrap_or_default()
            .replace('"', "")
    };
    for name in format!("{} {}", field("ID"), field("ID_LIKE")).split_whitespace() {
        let got = match name {
            "debian" | "ubuntu" | "linuxmint" | "pop" => "debian",
            "fedora" | "rhel" | "centos" => "fedora",
            "arch" | "manjaro" | "endeavouros" => "arch",
            _ => continue,
        };
        return Some(got);
    }
    None
}

/// What's said of it (the wire's Dep).
pub(crate) fn info(key: &str) -> wire::Dep {
    let d = &table()[key];
    let (there, n) = if hidden().iter().any(|h| h == key) {
        (false, None)
    } else if !needed(d) {
        (true, None)
    } else {
        match finds(detect(d)) {
            Some(n) => (true, n),
            None => (false, None),
        }
    };
    let mut fix = platform().and_then(|p| d.install.get(p));
    if !there
        && let Some(start) = &d.start
        && finds(d.installed.get(SYSTEM).map(Vec::as_slice).unwrap_or_default()).is_some()
    {
        fix = platform().and_then(|p| start.get(p));
    }
    // (Ollama answered, wanting a key: its probe says so, deps.running_key)
    let ready = there.then(|| {
        let ready = if n == Some(crate::providers::WANTS_KEY) {
            "deps.running_key"
        } else {
            d.ready.as_deref().unwrap_or("deps.installed")
        };
        wording::say_with(ready, &[("n", (n.unwrap_or(0)).into())])
    });
    wire::Dep {
        dep: key.to_owned(),
        name: d.name.clone(),
        r#where: d.place,
        present: there,
        fix: Some(fix.map(|f| filled(f))),
        link: Some(d.link.clone()),
        group: Some(d.group.clone()),
        check: Some(d.of.is_some()),
        ready: Some(ready),
        // (where it was found, so Settings and Meta can say which binary it is: BaudeInternal#633)
        // (found some other way, a command that succeeds: the program its which way names, wherever it is)
        path: Some(
            there
                .then(|| {
                    program(key).or_else(|| {
                        detect(d).iter().find_map(|w| w.which.as_deref().and_then(which))
                    })
                })
                .flatten()
                .map(|p| p.to_string_lossy().into_owned()),
        ),
    }
}

/// None if it's here; else what's said of it (info).
pub(crate) fn missing(key: &str) -> Option<wire::Dep> {
    Some(info(key)).filter(|got| !got.present)
}

/// How long a program found stays found for missing_seen without a look again.
const SEEN_FRESH: Duration = Duration::from_secs(30);
/// How long a program not found stays not found for missing_seen (a chat's start after another's looks again).
const MISSING_FRESH: Duration = Duration::from_secs(5);

/// When each program was last looked for by missing_seen (and whether a look's under way), and what it found.
static SEEN: Mutex<Option<HashMap<String, (Instant, bool, Option<wire::Dep>)>>> = Mutex::new(None);

fn look_seen(key: &str) -> Option<wire::Dep> {
    let got = missing(key);
    SEEN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_default()
        .insert(key.to_owned(), (Instant::now(), false, got.clone()));
    got
}

/// missing, for callers under the server's lock (a chat's start): a program found before is taken as still there
/// (its search, a walk of the places it's installed, done again on a thread once it's SEEN_FRESH old); one not found
/// (or never looked for) is looked for now, unless it was MISSING_FRESH ago, so one just installed is found at once.
pub(crate) fn missing_seen(key: &str) -> Option<wire::Dep> {
    let mut seen = SEEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match seen.get_or_insert_default().get_mut(key) {
        Some((at, looking, None)) => {
            if at.elapsed() >= SEEN_FRESH && !*looking {
                *looking = true;
                let key = key.to_owned();
                let spawned =
                    std::thread::Builder::new()
                        .name("deps-seen".into())
                        .spawn(move || {
                            // (a look that panics is taken as done: looked for again SEEN_FRESH on)
                            if std::panic::catch_unwind(|| look_seen(&key)).is_err()
                                && let Some(entry) = SEEN
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .get_or_insert_default()
                                    .get_mut(&key)
                            {
                                *entry = (Instant::now(), false, None);
                            }
                        });
                if spawned.is_err() {
                    *looking = false;
                }
            }
            return None;
        }
        Some((at, _, Some(said))) if at.elapsed() < MISSING_FRESH => return Some(said.clone()),
        _ => {}
    }
    drop(seen);
    look_seen(key)
}

/// The programs a chat's start looks for, looked for now (off the server's lock: at its start).
pub(crate) fn look_for_programs() {
    for key in ["claude", "codex", "antigravity"] {
        look_seen(key);
    }
}

/// What a feature can't do without it, in a line (deps.say): what's missing and how it's installed.
pub(crate) fn say(dep: &wire::Dep, feature: &str) -> String {
    let name = wording::say(feature, &[]);
    let depname = dep.name.as_str();
    let given = |v: &Option<Option<String>>| v.clone().flatten().filter(|t| !t.is_empty());
    let args = |extra: (&'static str, Value)| vec![("feature", json!(name)), ("dep", json!(depname)), extra];
    if let Some(fix) = given(&dep.fix) {
        if depname.to_lowercase().contains(&name.to_lowercase()) {
            return wording::say_with("deps.not_installed_fix", &[("dep", depname.into()), ("fix", fix.into())]);
        }
        return wording::say("deps.needs_fix", &args(("fix", json!(fix))));
    }
    if let Some(link) = given(&dep.link) {
        return wording::say("deps.needs_link", &args(("link", json!(link))));
    }
    wording::say_with("deps.needs", &[("feature", name.into()), ("dep", depname.into())])
}

/// Settings → Dependencies' groups, in its order.
const GROUPS: [&str; 8] = [
    "deps.providers",
    "deps.git_github",
    "window.kubernetes",
    "window.docker",
    "window.database_schemas",
    "deps.multiplex",
    "mesh_versions.emission",
    "side_panel.signal",
];

/// Every dependency of this platform's (the deps op's answer), in Settings → Dependencies' order: by GROUPS, then by
/// name, each check after its program (a check of a program that isn't here left out), as deps.report.
pub(crate) fn report() -> Vec<wire::Dep> {
    let t = table();
    let group = |k: &str| {
        let g = t[k].group.as_deref().unwrap_or_default();
        GROUPS.iter().position(|x| *x == g).unwrap_or(GROUPS.len())
    };
    let name = |k: &str| t[k].name.to_lowercase();
    let mut keys: Vec<&String> = t.keys().filter(|k| needed(&t[*k]) && t[*k].of.is_none()).collect();
    keys.sort_by_key(|k| (group(k), name(k)));
    let mut checks: Vec<&String> = t.keys().collect();
    checks.sort_by_key(|k| name(k));
    let mut out = vec![];
    for k in keys {
        let got = info(k);
        let present = got.present;
        out.push(got);
        if present {
            out.extend(
                checks.iter().filter(|c| t[**c].of.as_deref() == Some(k.as_str()) && needed(&t[**c])).map(|c| info(c)),
            );
        }
    }
    out
}

/// An install command with the apps' Python put in, as deps._filled: {python} its executable, {managed}
/// --break-system-packages where it's externally managed (PEP 668's marker, outside a venv). Asked of python3 once.
fn filled(fix: &str) -> String {
    static PYTHON: OnceLock<(String, bool)> = OnceLock::new();
    if !fix.contains('{') {
        return fix.to_owned();
    }
    let (python, managed) = PYTHON.get_or_init(|| {
        let code = "import os, shlex, sys, sysconfig; print(shlex.quote(sys.executable)); \
print(int(sys.prefix == sys.base_prefix and os.path.exists(os.path.join(sysconfig.get_path('stdlib'), 'EXTERNALLY-MANAGED'))))";
        let out = Command::new("python3").args(["-c", code]).stdin(Stdio::null()).output();
        let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let mut lines = text.lines();
        (lines.next().unwrap_or("python3").to_owned(), lines.next() == Some("1"))
    });
    fix.replace("{python}", python).replace(
        "{managed}",
        if *managed {
            "--break-system-packages "
        } else {
            ""
        },
    )
}

/// docker as it's run here: where it was found, else by its name.
pub(crate) fn docker() -> String {
    program("docker").map_or("docker".to_owned(), |p| p.to_string_lossy().into_owned())
}

/// Is it hidden (BAUDE_HIDE_DEPS: fault injection, as if it weren't there)?
pub(crate) fn hidden_has(key: &str) -> bool {
    hidden().iter().any(|h| h == key)
}

#[cfg(test)]
mod docker_found {
    use super::*;

    /// P497: Docker found outside PATH, in where its installers put it (Docker Desktop, OrbStack, Rancher Desktop),
    /// and Homebrew's folder put after PATH's own as the host starts (state::widened_path).
    #[test]
    fn docker_is_looked_for_where_its_installers_put_it() {
        let globs: Vec<&str> = table()["docker"].detect["macos"].iter().filter_map(|w| w.glob.as_deref()).collect();
        for place in ["/Applications/Docker.app/Contents/Resources/bin/docker", "~/.docker/bin/docker", "~/.orbstack/bin/docker", "~/.rd/bin/docker"] {
            assert!(globs.contains(&place), "{place} not in {globs:?}");
        }
        assert!(table()["docker"].detect["macos"].iter().any(|w| w.env.as_deref() == Some("BAUDE_DOCKER")));
        // (Homebrew's folder, where there is one)
        #[cfg(target_os = "macos")]
        if Path::new("/opt/homebrew/bin").is_dir() {
            // (None: PATH has every folder already)
            let path = crate::state::widened_path().or_else(|| std::env::var_os("PATH")).unwrap_or_default();
            assert!(std::env::split_paths(&path).any(|p| p == Path::new("/opt/homebrew/bin")), "Homebrew's folder");
        }
        // (a glob's ~ expanded, its first runnable match taken)
        let dir = tempfile::tempdir().unwrap();
        let docker = dir.path().join("docker");
        std::fs::write(&docker, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(glob_first(&docker.to_string_lossy()), Some(docker));
    }
}
