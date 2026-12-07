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

fn table() -> &'static HashMap<String, Value> {
    static TABLE: OnceLock<HashMap<String, Value>> = OnceLock::new();
    TABLE.get_or_init(|| {
        wording::DEPS
            .iter()
            .map(|(name, text)| {
                (
                    (*name).to_owned(),
                    serde_json::from_str(text).expect("schema/deps JSON"),
                )
            })
            .collect()
    })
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

fn path_of(way: &Value) -> Option<PathBuf> {
    if let Some(var) = way["env"].as_str() {
        let exe = env::var(var).ok().filter(|e| !e.is_empty())?;
        return which(&expand(&exe).to_string_lossy());
    }
    if let Some(name) = way["which"].as_str() {
        let exe = which(name)?;
        return (way["not"].as_str() != Some(&*exe.to_string_lossy())).then_some(exe);
    }
    if let Some(pattern) = way["glob"].as_str() {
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
fn found(way: &Value) -> Option<Option<i64>> {
    if way.get("env").is_some() || way.get("which").is_some() || way.get("glob").is_some() {
        return path_of(way).map(|_| None);
    }
    if let Some(name) = way["probe"].as_str() {
        return probe(name).map(Some);
    }
    if let (Some(namespace), Some(version)) = (way["gi"].as_str(), way["version"].as_str()) {
        return typelib(namespace, version).then_some(None);
    }
    if let Some(module) = way["python"].as_str() {
        // (a module the apps' Python can import, asked of python3 on PATH)
        let argv = [
            "python3",
            "-c",
            "import importlib.util, sys; sys.exit(importlib.util.find_spec(sys.argv[1]) is None)",
            module,
        ];
        return ran(&argv.map(str::to_owned)).then_some(None);
    }
    if let Some(argv) = way["run"].as_array() {
        let argv: Vec<String> = argv
            .iter()
            .filter_map(|a| a.as_str().map(str::to_owned))
            .collect();
        return ran(&argv).then_some(None);
    }
    None
}

fn finds(ways: &Value) -> Option<Option<i64>> {
    for way in ways.as_array().into_iter().flatten() {
        if way["decides"] == true
            && let Some(var) = way["env"].as_str()
            && env::var_os(var).is_some()
        {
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
    let ways = table().get(key)?["detect"][SYSTEM].as_array()?.clone();
    for way in &ways {
        if way["decides"] == true
            && let Some(var) = way["env"].as_str()
            && env::var_os(var).is_some()
        {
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

fn needed(d: &Value) -> bool {
    d["detect"].get(SYSTEM).is_some() && !(d["no_display"] == true && has_display())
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

/// What's said of it (the wire's Dep): {dep, name, where, present, fix, link, group, check, ready}.
pub(crate) fn info(key: &str) -> Value {
    let d = &table()[key];
    let mut out = json!({"dep": key, "name": d["name"], "where": d["where"], "present": false, "fix": null,
        "link": d.get("link").cloned().unwrap_or(Value::Null), "group": d.get("group").cloned().unwrap_or(Value::Null),
        "check": d.get("of").is_some(), "ready": null});
    let (there, n) = if hidden().iter().any(|h| h == key) {
        (false, None)
    } else if !needed(d) {
        (true, None)
    } else {
        match finds(&d["detect"][SYSTEM]) {
            Some(n) => (true, n),
            None => (false, None),
        }
    };
    let mut fix = platform().map_or(Value::Null, |p| d["install"][p].clone());
    if !there && d.get("start").is_some() && finds(&d["installed"][SYSTEM]).is_some() {
        fix = platform().map_or(Value::Null, |p| d["start"][p].clone());
    }
    out["present"] = json!(there);
    out["fix"] = fix.as_str().map_or(fix.clone(), |f| json!(filled(f)));
    if there {
        // (Ollama answered, wanting a key: its probe says so, deps.running_key)
        let ready = if n == Some(crate::providers::WANTS_KEY) {
            "deps.running_key"
        } else {
            d["ready"].as_str().unwrap_or("deps.installed")
        };
        out["ready"] = json!(wording::say(ready, &[("n", json!(n.unwrap_or(0)))]));
    }
    out
}

/// None if it's here; else what's said of it (info).
pub(crate) fn missing(key: &str) -> Option<Value> {
    let got = info(key);
    (got["present"] != true).then_some(got)
}

/// How long a program found stays found for missing_seen without a look again.
const SEEN_FRESH: Duration = Duration::from_secs(30);
/// How long a program not found stays not found for missing_seen (a chat's start after another's looks again).
const MISSING_FRESH: Duration = Duration::from_secs(5);

/// When each program was last looked for by missing_seen (and whether a look's under way), and what it found.
static SEEN: Mutex<Option<HashMap<String, (Instant, bool, Option<Value>)>>> = Mutex::new(None);

fn look_seen(key: &str) -> Option<Value> {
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
pub(crate) fn missing_seen(key: &str) -> Option<Value> {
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
pub(crate) fn say(dep: &Value, feature: &str) -> String {
    let name = wording::say(feature, &[]);
    let (depname, fix, link) = (
        dep["name"].as_str().unwrap_or_default(),
        &dep["fix"],
        &dep["link"],
    );
    let args = |extra: (&'static str, Value)| {
        vec![("feature", json!(name)), ("dep", json!(depname)), extra]
    };
    if let Some(fix) = fix.as_str().filter(|f| !f.is_empty()) {
        if depname.to_lowercase().contains(&name.to_lowercase()) {
            return wording::say(
                "deps.not_installed_fix",
                &[("dep", json!(depname)), ("fix", json!(fix))],
            );
        }
        return wording::say("deps.needs_fix", &args(("fix", json!(fix))));
    }
    if let Some(link) = link.as_str().filter(|l| !l.is_empty()) {
        return wording::say("deps.needs_link", &args(("link", json!(link))));
    }
    wording::say(
        "deps.needs",
        &[("feature", json!(name)), ("dep", json!(depname))],
    )
}

/// Settings → Dependencies' groups, in its order.
const GROUPS: [&str; 9] = [
    "deps.providers",
    "deps.git_github",
    "window.kubernetes",
    "window.docker",
    "window.database_schemas",
    "deps.multiplex",
    "mesh_versions.emission",
    "side_panel.signal",
    "telemetry.title",
];

/// Every dependency of this platform's (the deps op's answer), in Settings → Dependencies' order: by GROUPS, then by
/// name, each check after its program (a check of a program that isn't here left out), as deps.report.
pub(crate) fn report() -> Vec<Value> {
    let t = table();
    let group = |k: &str| {
        let g = t[k]["group"].as_str().unwrap_or_default();
        GROUPS.iter().position(|x| *x == g).unwrap_or(GROUPS.len())
    };
    let name = |k: &str| t[k]["name"].as_str().unwrap_or_default().to_lowercase();
    let mut keys: Vec<&String> = t
        .keys()
        .filter(|k| needed(&t[*k]) && t[*k].get("of").is_none())
        .collect();
    keys.sort_by_key(|k| (group(k), name(k)));
    let mut checks: Vec<&String> = t.keys().collect();
    checks.sort_by_key(|k| name(k));
    let mut out = vec![];
    for k in keys {
        let got = info(k);
        let present = got["present"] == true;
        out.push(got);
        if present {
            out.extend(
                checks
                    .iter()
                    .filter(|c| t[**c]["of"] == json!(k) && needed(&t[**c]))
                    .map(|c| info(c)),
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

/// Is it hidden (BAUDE_HIDE_DEPS: fault injection, as if it weren't there)?
pub(crate) fn hidden_has(key: &str) -> bool {
    hidden().iter().any(|h| h == key)
}
