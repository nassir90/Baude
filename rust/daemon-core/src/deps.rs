//! The programs a host's features need that aren't Baude's own (schema/deps), as baudelib/deps.py finds them:
//! `program` (where one is), `info` (the wire's Dep) and `missing` (its Dep if it isn't here). A way is an env var
//! (`decides`: set, even empty, it's the only answer), `which` (on PATH, but not `not`), a `glob`, a `run` that
//! succeeds (its answer kept 30 s), or a probe. GObject typelibs and Python modules are the apps' (no Python here):
//! they count as not found. BAUDE_HIDE_DEPS hides some, as in Python.
#![allow(dead_code)] // (used as the area ports land)

use std::{
    collections::HashMap,
    env,
    os::unix::fs::PermissionsExt,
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
    let runnable = |p: &Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        let p = PathBuf::from(name);
        return runnable(&p).then_some(p);
    }
    env::split_paths(&env::var_os("PATH")?)
        .map(|dir| {
            if dir.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                dir
            }
            .join(name)
        })
        .find(|p| runnable(p))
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

fn glob_first(pattern: &str) -> Option<PathBuf> {
    // (the table's globs have their pattern only in the last part, if at all)
    let path = expand(pattern);
    let (dir, name) = (
        path.parent()?,
        path.file_name()?.to_string_lossy().into_owned(),
    );
    if !name.contains(['*', '?', '[']) {
        return path
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0 && !m.is_dir())
            .then_some(path.clone());
    }
    let (head, tail) = name.split_once('*').unwrap_or((&name, ""));
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap_or_default().to_string_lossy();
            n.starts_with(head) && n.ends_with(tail) && n.len() >= head.len() + tail.len()
        })
        .collect();
    found.sort();
    found.into_iter().find(|p| {
        p.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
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
        _ => None,
    }
}

/// What a way gives: Some(None) found, Some(Some(n)) a probe's count, None not found.
fn found(way: &Value) -> Option<Option<i64>> {
    if way.get("env").is_some() || way.get("which").is_some() || way.get("glob").is_some() {
        return path_of(way).map(|_| None);
    }
    if let Some(name) = way["probe"].as_str() {
        return probe(name).map(Some);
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
    out["fix"] = fix;
    if there {
        let ready = d["ready"].as_str().unwrap_or("deps.installed");
        out["ready"] = json!(wording::say(ready, &[("n", json!(n.unwrap_or(0)))]));
    }
    out
}

/// None if it's here; else what's said of it (info).
pub(crate) fn missing(key: &str) -> Option<Value> {
    let got = info(key);
    (got["present"] != true).then_some(got)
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

/// Is it hidden (BAUDE_HIDE_DEPS: fault injection, as if it weren't there)?
pub(crate) fn hidden_has(key: &str) -> bool {
    hidden().iter().any(|h| h == key)
}
