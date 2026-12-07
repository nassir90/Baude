//! The Kubernetes and database names in the catalogue, as lookupkube.py reads them: what a folder's manifests and
//! Helm charts define (`manifest_objects`, `render`), the kubeconfig's contexts and the clusters k3d, kind and
//! minikube made (`contexts`, `made_as`), the workloads running in local clusters (`running`), and the Postgres and
//! ArangoDB databases running here, in Docker or a local cluster, with their tables (`db_names`). It reads files and
//! runs kubectl and docker (and psql or arangosh in a container); it never writes. Kept apart from the catalogue so
//! the kube and databases ports can share it.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock},
    time::Instant,
};

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{lookupgit::output, wording::say};

pub(crate) const KUBE_NAME: &str = r"[a-z0-9](?:[a-z0-9.-]{0,251}[a-z0-9])?";

fn re(pattern: &'static str) -> &'static Regex {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static Regex>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    cache
        .entry(pattern)
        .or_insert_with(|| Box::leak(Box::new(Regex::new(pattern).unwrap())))
}

/// re.fullmatch(KUBE_NAME, s)
pub(crate) fn is_kube_name(s: &str) -> bool {
    re(r"^[a-z0-9](?:[a-z0-9.-]{0,251}[a-z0-9])?$").is_match(s)
}

pub(crate) fn action() -> &'static Regex {
    re(r"\{\{-?\s*(.*?)\s*-?\}\}")
}

const VALUE_FLAGS: &[&str] = &[
    "-n",
    "--namespace",
    "--context",
    "--cluster",
    "--user",
    "-c",
    "--container",
    "-l",
    "--selector",
    "-f",
    "--filename",
    "-k",
    "--kustomize",
    "-o",
    "--output",
    "--kubeconfig",
    "--kube-context",
    "--type",
    "--since",
    "--tail",
    "--timeout",
    "--field-selector",
    "-p",
    "--patch",
    "--replicas",
    "--image",
    "-L",
    "--values",
    "--set",
    "--set-string",
    "--set-file",
    "--set-json",
    "--set-literal",
    "--version",
    "--repo",
    "--description",
    "--post-renderer",
    "--revision",
    "--port",
    "--address",
];

/// A kubectl or helm command's flags and its other words, after the program and up to a "--".
pub(crate) fn args(words: &[String]) -> (Vec<(String, String)>, Vec<String>) {
    let logs = words.iter().any(|w| w == "logs");
    let (mut opts, mut pos, mut i): (Vec<(String, String)>, Vec<String>, usize) =
        (vec![], vec![], 1);
    while i < words.len() && words[i] != "--" {
        let w = &words[i];
        if w.starts_with('-') && w.chars().count() > 1 {
            let (flag, eq, mut val) = match w.split_once('=') {
                Some((f, v)) => (f.to_owned(), true, v.to_owned()),
                None => (w.clone(), false, String::new()),
            };
            let takes = VALUE_FLAGS.contains(&flag.as_str()) && !(logs && flag == "-f");
            if !eq && takes && i + 1 < words.len() {
                val = words[i + 1].clone();
                i += 1;
            }
            if !opts.iter().any(|(f, _)| *f == flag) {
                opts.push((flag, val));
            }
        } else {
            pos.push(w.clone());
        }
        i += 1;
    }
    (opts, pos)
}

/// A YAML value as written, without a trailing comment or the quotes around it.
pub(crate) fn scalar(value: &str) -> String {
    let value = re(r"\s+#.*$")
        .replace(baude_wire::py::strip(value), "")
        .into_owned();
    let chars: Vec<char> = value.chars().collect();
    if chars.len() >= 2
        && chars[0] == chars[chars.len() - 1]
        && (chars[0] == '"' || chars[0] == '\'')
    {
        return chars[1..chars.len() - 1].iter().collect();
    }
    value
}

fn indent(s: &str) -> usize {
    s.chars().count() - s.trim_start_matches(char::is_whitespace).chars().count()
}

fn lstrip(s: &str) -> &str {
    s.trim_start_matches(|c: char| baude_wire::py::is_space(c))
}

fn rstrip(s: &str) -> &str {
    s.trim_end_matches(|c: char| baude_wire::py::is_space(c))
}

/// An object a manifest declares: kind, name, namespace, labels, line, ns_line.
#[derive(Clone, Debug, Default)]
pub(crate) struct Declared {
    pub kind: String,
    pub name: String,
    pub namespace: Option<String>,
    pub labels: Vec<(String, String)>,
    pub line: usize,
    pub ns_line: Option<usize>,
}

/// The objects a YAML file (a manifest, or a Helm template) declares, read line by line.
pub(crate) fn manifest_objects(text: &str) -> Vec<Declared> {
    #[derive(Default)]
    struct Doc {
        kind: Option<String>,
        name: Option<String>,
        line: usize,
        namespace: Option<String>,
        ns_line: Option<usize>,
        labels: Vec<(String, String)>,
        mind: Option<usize>,
    }
    enum Block {
        None,
        Metadata,
        Labels(usize, bool),
    }
    let mut out = Vec::new();
    let mut doc: Option<Doc> = None;
    let mut block = Block::None;
    let lines: Vec<&str> = baude_wire::py::splitlines(text)
        .into_iter()
        .chain(["---"])
        .collect();
    for (n, line) in lines.iter().enumerate() {
        let n = n + 1;
        if re(r"^---(\s|$)").is_match(line) {
            if let Some(d) = doc.take()
                && let (Some(kind), Some(name)) = (
                    d.kind.filter(|k| !k.is_empty()),
                    d.name.filter(|n| !n.is_empty()),
                )
            {
                out.push(Declared {
                    kind,
                    name,
                    namespace: d.namespace,
                    labels: d.labels,
                    line: d.line,
                    ns_line: d.ns_line,
                });
            }
            doc = Some(Doc::default());
            block = Block::None;
            continue;
        }
        let d = doc.get_or_insert_with(Doc::default);
        let s = rstrip(line);
        let st = baude_wire::py::strip(s);
        if st.is_empty() || st.starts_with('#') || st.starts_with("{{") {
            continue;
        }
        let ind = indent(s);
        if ind == 0 {
            let m = re(r"^(kind|metadata)\s*:\s*(.*)").captures(s);
            block = if m.as_ref().is_some_and(|m| &m[1] == "metadata") {
                Block::Metadata
            } else {
                Block::None
            };
            if let Some(m) = m
                && &m[1] == "kind"
                && d.kind.as_deref().is_none_or(str::is_empty)
            {
                d.kind = Some(scalar(&m[2]));
            }
            continue;
        }
        if let Block::Labels(at, in_meta) = block
            && ind <= at
        {
            block = if in_meta {
                Block::Metadata
            } else {
                Block::None
            };
        }
        let Some(m) = re(r"^(\s*)-?\s*([\w./-]+)\s*:\s*(.*)").captures(s) else {
            continue;
        };
        let (key, value) = (m[2].to_owned(), m[3].to_owned());
        if let Block::Labels(..) = block {
            if !value.is_empty()
                && !value.starts_with("{{")
                && !value.starts_with('|')
                && !value.starts_with('>')
                && !d.labels.iter().any(|(k, _)| *k == key)
            {
                d.labels.push((key, scalar(&value)));
            }
            continue;
        }
        if (key == "labels" || key == "matchLabels") && value.is_empty() {
            block = Block::Labels(ind, matches!(block, Block::Metadata));
            continue;
        }
        if let Block::Metadata = block {
            if d.mind.is_none() {
                d.mind = Some(ind);
            }
            if Some(ind) == d.mind && key == "name" && d.name.is_none() && !value.is_empty() {
                d.name = Some(scalar(&value));
                d.line = n;
            } else if Some(ind) == d.mind && key == "namespace" && !value.is_empty() {
                d.namespace = Some(scalar(&value));
                d.ns_line = Some(n);
            }
        }
    }
    out
}

/// What a kustomization does to names.
#[derive(Clone, Debug)]
pub(crate) struct Kustomization {
    pub prefix: String,
    pub suffix: String,
    pub namespace: Option<String>,
    pub resources: Vec<String>,
    pub generated: Vec<(String, String, usize)>,
    pub hash: bool,
    pub path: String,
}

pub(crate) fn kustomization(text: &str, path: &str) -> Kustomization {
    let mut out = Kustomization {
        prefix: String::new(),
        suffix: String::new(),
        namespace: None,
        resources: vec![],
        generated: vec![],
        hash: true,
        path: path.to_owned(),
    };
    let (mut section, mut item): (String, Option<Option<String>>) = (String::new(), None);
    for (n, line) in baude_wire::py::splitlines(text).into_iter().enumerate() {
        let n = n + 1;
        let st = baude_wire::py::strip(line);
        if st.is_empty() || lstrip(line).starts_with('#') {
            continue;
        }
        let first = line.chars().next().unwrap_or(' ');
        if !first.is_whitespace() && !line.starts_with('-') {
            let (key, value) = line.split_once(':').unwrap_or((line, ""));
            section = baude_wire::py::strip(key).to_owned();
            item = None;
            let value = scalar(value);
            if !value.is_empty() {
                match section.as_str() {
                    "namePrefix" => out.prefix = value,
                    "nameSuffix" => out.suffix = value,
                    "namespace" => out.namespace = Some(value),
                    _ => {}
                }
            }
            continue;
        }
        let mut s = st.to_owned();
        if matches!(section.as_str(), "resources" | "bases" | "components") && s.starts_with("- ") {
            out.resources.push(scalar(&s[2..]));
        } else if section == "configMapGenerator" || section == "secretGenerator" {
            if s.starts_with('-') {
                item = Some(None);
                s = baude_wire::py::strip(&s[1..]).to_owned();
            }
            if let Some(None) = item
                && let Some(m) = re(r"^name\s*:\s*(\S+)").captures(&s)
            {
                let name = scalar(&m[1]);
                item = Some(Some(name.clone()));
                let kind = if section == "configMapGenerator" {
                    "ConfigMap"
                } else {
                    "Secret"
                };
                out.generated.push((kind.to_owned(), name, n));
            }
        } else if section == "generatorOptions"
            && re(r"^disableNameSuffixHash\s*:\s*true\b").is_match(&s)
        {
            out.hash = false;
        }
    }
    out
}

/// The dotted key path of the YAML key on line i, from the keys above it by indentation.
fn yaml_path(lines: &[&str], i: usize) -> Vec<String> {
    let Some(m) = re(r"^(\s*)-?\s*([\w.-]+)\s*:").captures(lines[i]) else {
        return vec![];
    };
    let mut path = vec![m[2].to_owned()];
    let mut ind_at = m[1].chars().count();
    for j in (0..i).rev() {
        let s = lines[j];
        let ind = indent(s);
        let st = lstrip(s);
        if !baude_wire::py::strip(s).is_empty()
            && !st.starts_with('#')
            && !st.starts_with("{{")
            && ind < ind_at
        {
            if let Some(k) = re(r"^\s*-?\s*([\w.-]+)\s*:").captures(s) {
                path.insert(0, k[1].to_owned());
            }
            ind_at = ind;
            if ind == 0 {
                break;
            }
        }
    }
    path
}

/// A values file's scalars by their dotted key path.
pub(crate) fn yaml_scalars(text: &str) -> HashMap<String, String> {
    let lines = baude_wire::py::splitlines(text);
    let mut out = HashMap::new();
    for (i, s) in lines.iter().enumerate() {
        if let Some(m) = re(r"^\s*([\w.-]+)\s*:\s*(\S.*)$").captures(s)
            && !lstrip(s).starts_with('#')
            && !lstrip(s).starts_with('-')
        {
            let value = scalar(&m[2]);
            if !["|", ">", "{", "[", "&", "*"]
                .iter()
                .any(|p| value.starts_with(p))
            {
                out.insert(yaml_path(&lines, i).join("."), value);
            }
        }
    }
    out
}

/// A chart in a folder: its root, name and default values, and the releases installing it.
#[derive(Clone, Debug)]
pub(crate) struct Chart {
    pub root: String,
    pub name: String,
    pub values: HashMap<String, String>,
    pub releases: Vec<Release>,
}

#[derive(Clone, Debug)]
pub(crate) struct Release {
    pub release: String,
    pub chart: String,
    pub namespace: Option<String>,
    pub path: String,
    pub line: usize,
}

fn trunc63(s: &str) -> String {
    let t: String = s.chars().take(63).collect();
    t.trim_end_matches('-').to_owned()
}

/// The name Helm's standard fullname helper gives a release of a chart.
fn fullname(chart: &Chart, release: &str) -> String {
    if let Some(f) = chart
        .values
        .get("fullnameOverride")
        .filter(|f| !f.is_empty())
    {
        return trunc63(f);
    }
    let name = chart
        .values
        .get("nameOverride")
        .filter(|n| !n.is_empty())
        .unwrap_or(&chart.name);
    trunc63(&if release.contains(name.as_str()) {
        release.to_owned()
    } else {
        format!("{release}-{name}")
    })
}

/// A Helm template's metadata.name as one release renders it, or None.
pub(crate) fn render(raw: &str, chart: &Chart, release: &str) -> Option<String> {
    fn term(t: &str, chart: &Chart, release: &str) -> Option<String> {
        let t = baude_wire::py::strip(t);
        if t.starts_with('(') && t.ends_with(')') && t.len() >= 2 {
            return pipeline(&t[1..t.len() - 1], chart, release);
        }
        if let Some(m) = re(r#"^"((?:[^"\\]|\\.)*)"$"#).captures(t) {
            return Some(m[1].to_owned());
        }
        if let Some(m) = re(r#"^(?:include|template)\s+"([\w.-]+)"\s+[.$]$"#).captures(t) {
            let helper = &m[1];
            if helper.ends_with(".fullname") {
                return Some(fullname(chart, release));
            }
            if helper.ends_with(".name") {
                let n = chart
                    .values
                    .get("nameOverride")
                    .filter(|n| !n.is_empty())
                    .unwrap_or(&chart.name);
                return Some(trunc63(n));
            }
            return None;
        }
        if t == ".Release.Name" || t == "$.Release.Name" {
            return Some(release.to_owned());
        }
        if t == ".Chart.Name" || t == "$.Chart.Name" {
            return Some(chart.name.clone());
        }
        if let Some(m) = re(r"^\$?\.Values\.([\w.-]+)$").captures(t) {
            return chart.values.get(&m[1]).filter(|v| !v.is_empty()).cloned();
        }
        if let Some(m) = re(r#"^printf\s+"((?:[^"\\]|\\.)*)"\s+(.*)$"#).captures(t) {
            let format = m[1].to_owned();
            let args: Vec<&str> = re(r#"\([^()]*\)|"(?:[^"\\]|\\.)*"|\S+"#)
                .find_iter(&m[2])
                .map(|x| x.as_str())
                .collect();
            let got: Vec<Option<String>> = args.iter().map(|a| term(a, chart, release)).collect();
            if got.iter().any(Option::is_none)
                || format.matches("%s").count() != got.len()
                || re(r"%[^s]").is_match(&format)
            {
                return None;
            }
            let mut out = String::new();
            let mut rest = format.as_str();
            for g in got.into_iter().flatten() {
                let at = rest.find("%s")?;
                out.push_str(&rest[..at]);
                out.push_str(&g);
                rest = &rest[at + 2..];
            }
            out.push_str(rest);
            return Some(out);
        }
        None
    }
    fn pipeline(expr: &str, chart: &Chart, release: &str) -> Option<String> {
        let stages: Vec<&str> = expr.split('|').map(baude_wire::py::strip).collect();
        let mut v = term(stages[0], chart, release);
        for s in &stages[1..] {
            let cur = v?;
            v = Some(if let Some(m) = re(r"^trunc\s+(\d+)$").captures(s) {
                cur.chars()
                    .take(m[1].parse().unwrap_or(usize::MAX))
                    .collect()
            } else if let Some(m) = re(r#"^trimSuffix\s+"([^"]*)"$"#).captures(s) {
                let suffix = &m[1];
                if !suffix.is_empty() && cur.ends_with(suffix) {
                    cur[..cur.len() - suffix.len()].to_owned()
                } else {
                    cur
                }
            } else if *s == "lower" {
                cur.to_lowercase()
            } else if let Some(m) = re(r#"^default\s+"([^"]*)"$"#).captures(s) {
                if cur.is_empty() { m[1].to_owned() } else { cur }
            } else if *s == "quote" {
                cur
            } else {
                return None;
            });
        }
        v
    }
    let mut out = String::new();
    let mut at = 0;
    for m in action().captures_iter(raw) {
        let whole = m.get(0).unwrap();
        out.push_str(&raw[at..whole.start()]);
        out.push_str(&pipeline(&m[1], chart, release)?);
        at = whole.end();
    }
    out.push_str(&raw[at..]);
    let name = baude_wire::py::strip(&out)
        .trim_matches(|c| c == '"' || c == '\'')
        .to_owned();
    is_kube_name(&name).then_some(name)
}

/// A templated name as a pattern and how many characters of it are literal.
pub(crate) fn name_pattern(raw: &str) -> (String, usize) {
    let text = baude_wire::py::strip(raw)
        .trim_matches(|c| c == '"' || c == '\'')
        .to_owned();
    let (mut regex, mut literal, mut at) = (String::new(), 0, 0);
    for m in action().captures_iter(&text) {
        let whole = m.get(0).unwrap();
        let part = &text[at..whole.start()];
        regex.push_str(&regex::escape(part));
        literal += part.chars().count();
        regex.push_str(r"[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?");
        at = whole.end();
    }
    let part = &text[at..];
    regex.push_str(&regex::escape(part));
    literal += part.chars().count();
    (regex, literal)
}

// ---- the kubeconfig

fn kubeconfig_named() -> Vec<PathBuf> {
    match std::env::var("KUBECONFIG") {
        Ok(env) if !env.is_empty() => env
            .split(':')
            .filter(|p| !p.is_empty())
            .map(crate::state::expand)
            .collect(),
        _ => vec![crate::state::home().join(".kube/config")],
    }
}

fn kubeconfig_paths() -> Vec<PathBuf> {
    kubeconfig_named()
        .into_iter()
        .filter(|p| p.is_file())
        .map(|p| crate::state::real(&p))
        .collect()
}

fn kubeconfig_stamp() -> String {
    use std::os::unix::fs::MetadataExt;
    kubeconfig_named()
        .iter()
        .map(|p| match std::fs::metadata(p) {
            Ok(st) => format!(
                "{}:{}:{}:{}",
                p.display(),
                st.ino(),
                st.size(),
                st.mtime_nsec() + st.mtime() * 1_000_000_000
            ),
            Err(_) => format!("{}:-", p.display()),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Default, Clone)]
struct Entries {
    contexts: Vec<Map<String, Value>>,
    clusters: Vec<Map<String, Value>>,
    current: Option<String>,
    partial: bool,
    unended: bool,
}

/// A kubeconfig's contexts and clusters by name, and its current context. Only those keys are read.
fn kubeconfig_entries(path: &Path) -> Entries {
    let mut out = Entries::default();
    let Ok(bytes) = std::fs::read(path) else {
        return out;
    };
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(2 * 1024 * 1024)]).into_owned();
    let keep = ["cluster", "namespace", "user", "server"];
    if baude_wire::py::strip(&text).is_empty() {
        out.partial = true;
    } else if !text.ends_with('\n') && !rstrip(&text).ends_with('}') {
        out.unended = true;
    }
    let mut users_seen = 0;
    if lstrip(&text).starts_with('{') {
        let Ok(doc) = serde_json::from_str::<Value>(&text) else {
            out.partial = true;
            return out;
        };
        for (section, inner) in [("contexts", "context"), ("clusters", "cluster")] {
            for e in doc[section].as_array().into_iter().flatten() {
                if let Some(name) = e["name"].as_str() {
                    let mut item = Map::new();
                    item.insert("name".into(), json!(name));
                    item.insert("line".into(), Value::Null);
                    for (k, v) in e[inner].as_object().into_iter().flatten() {
                        if keep.contains(&k.as_str()) && v.is_string() {
                            item.insert(k.clone(), v.clone());
                        }
                    }
                    if section == "contexts" {
                        out.contexts.push(item)
                    } else {
                        out.clusters.push(item)
                    }
                }
            }
        }
        out.current = doc["current-context"].as_str().map(str::to_owned);
    } else {
        let lines = baude_wire::py::splitlines(&text);
        let (mut section, mut item_indent, mut block): (
            Option<&str>,
            Option<usize>,
            Option<usize>,
        ) = (None, None, None);
        let mut has_item = false;
        for (n0, line) in lines.iter().enumerate() {
            let n = n0 + 1;
            if baude_wire::py::strip(line).is_empty() || lstrip(line).starts_with('#') {
                continue;
            }
            let ind = indent(line);
            if let Some(b) = block
                && ind > b
            {
                continue;
            }
            block = None;
            if ind == 0 && !line.starts_with('-') {
                let (key, value) = line.split_once(':').unwrap_or((line, ""));
                let key = baude_wire::py::strip(key);
                section = ["contexts", "clusters", "users"]
                    .into_iter()
                    .find(|s| *s == key);
                has_item = false;
                item_indent = None;
                if key == "current-context" {
                    let v = scalar(value);
                    out.current = (!v.is_empty()).then_some(v);
                }
                continue;
            }
            let Some(sec) = section else { continue };
            let (mut s, mut col) = (baude_wire::py::strip(line).to_owned(), ind);
            if s.starts_with('-') && item_indent.is_none_or(|i| ind <= i) {
                has_item = true;
                item_indent = Some(ind);
                let mut item = Map::new();
                item.insert("line".into(), json!(n));
                match sec {
                    "contexts" => out.contexts.push(item),
                    "clusters" => out.clusters.push(item),
                    _ => users_seen += 1,
                }
                s = baude_wire::py::strip(&s[1..]).to_owned();
                col = ind + 2;
            }
            let Some(m) = re(r"^([\w-]+)\s*:\s*(.*)$").captures(&s) else {
                continue;
            };
            if !has_item || m[2].is_empty() {
                continue;
            }
            let (key, raw) = (m[1].to_owned(), m[2].to_owned());
            let mut value = scalar(&raw);
            if raw.starts_with('|') || raw.starts_with('>') {
                block = Some(col);
                if !(key == "name" || keep.contains(&key.as_str()) && sec != "users") {
                    continue;
                }
                value = lines[n..]
                    .iter()
                    .take_while(|x| baude_wire::py::strip(x).is_empty() || indent(x) > col)
                    .map(|x| baude_wire::py::strip(x))
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            if sec == "users" {
                continue;
            }
            let item = if sec == "contexts" {
                out.contexts.last_mut()
            } else {
                out.clusters.last_mut()
            };
            let Some(item) = item else { continue };
            if key == "name" && col <= item_indent.unwrap_or(0) + 2 && !item.contains_key("name") {
                item.insert("name".into(), json!(value));
                item.insert("line".into(), json!(n));
            } else if keep.contains(&key.as_str()) && !item.contains_key(&key) {
                item.insert(key, json!(value));
            }
        }
    }
    let _ = users_seen;
    for c in &mut out.clusters {
        if let Some(server) = c
            .get("server")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let cleaned = re(r"//[^/@\s]*@").replace_all(server, "//").into_owned();
            c.insert("server".into(), json!(cleaned));
        }
    }
    out.contexts
        .retain(|e| e.get("name").is_some_and(crate::state::truthy));
    out.clusters
        .retain(|e| e.get("name").is_some_and(crate::state::truthy));
    out
}

const MADE_BY: &[(&str, &str, &str)] = &[
    ("k3d", "k3d.cluster", "6443/tcp"),
    ("kind", "io.x-k8s.kind.cluster", "6443/tcp"),
    ("minikube", "name.minikube.sigs.k8s.io", "8443/tcp"),
];

/// docker's output, or Err with what it said.
pub(crate) fn docker(args: &[&str], timeout: u64) -> Result<String, String> {
    if std::env::var("BAUDE_HIDE_DEPS").is_ok_and(|h| h.split(',').any(|d| d.trim() == "docker")) {
        return Err("docker: not found".into());
    }
    let program = crate::deps::program("docker")
        .map_or_else(|| "docker".to_owned(), |p| p.display().to_string());
    let Some((code, out, err)) = output(Command::new(&program).args(args), timeout) else {
        return Err("docker: could not run it".into());
    };
    let (out, err) = (
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    );
    if code != 0 {
        let said = if baude_wire::py::strip(&err).is_empty() {
            &out
        } else {
            &err
        };
        let said = baude_wire::py::strip(said);
        return Err(baude_wire::py::splitlines(said)
            .last()
            .map_or_else(|| format!("docker exited with {code}"), |l| (*l).to_owned()));
    }
    Ok(out)
}

/// The clusters k3d, kind and minikube made here, by their API server's host port: {port: (tool, name)}.
fn made_clusters() -> HashMap<u16, (String, String)> {
    static MADE: Mutex<Option<(Instant, HashMap<u16, (String, String)>)>> = Mutex::new(None);
    if let Some((at, ports)) = &*MADE.lock().unwrap()
        && at.elapsed().as_secs_f64() < 30.0
    {
        return ports.clone();
    }
    let mut ports = HashMap::new();
    let format = MADE_BY
        .iter()
        .map(|(_, label, _)| format!("{{{{index .Config.Labels \"{label}\"}}}}"))
        .collect::<Vec<_>>()
        .join("\t")
        + "\t{{json .HostConfig.PortBindings}}";
    if let Ok(ids) = docker(&["ps", "-aq"], 10) {
        let ids: Vec<&str> = ids.split_whitespace().collect();
        if !ids.is_empty() {
            let mut a = vec!["inspect", "--format", &format];
            a.extend(&ids);
            for line in docker(&a, 10).unwrap_or_default().lines() {
                let parts: Vec<&str> = line.split('\t').collect();
                let Some((bindings, names)) = parts.split_last() else {
                    continue;
                };
                let Ok(bindings) = serde_json::from_str::<Value>(bindings) else {
                    continue;
                };
                for ((tool, _, port), name) in MADE_BY.iter().zip(names) {
                    if name.is_empty() {
                        continue;
                    }
                    for b in bindings[*port].as_array().into_iter().flatten() {
                        if let Some(p) = b["HostPort"].as_str().and_then(|p| p.parse::<u16>().ok())
                        {
                            ports.insert(p, ((*tool).to_owned(), (*name).to_owned()));
                        }
                    }
                }
            }
        }
    }
    *MADE.lock().unwrap() = Some((Instant::now(), ports.clone()));
    ports
}

/// Whether a cluster's API server is on this machine.
pub(crate) fn local(server: Option<&str>) -> bool {
    let host = server
        .and_then(|s| url::Url::parse(s).ok())
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    [
        "localhost",
        "127.0.0.1",
        "0.0.0.0",
        "::1",
        "host.docker.internal",
        "host.k3d.internal",
        "kubernetes.docker.internal",
        "host.minikube.internal",
    ]
    .contains(&host.as_str())
        || host.ends_with(".localhost")
        || host.starts_with("127.")
}

/// The name a kubeconfig context's cluster was made with, as the tool that made it records it: (tool, name).
pub(crate) fn made_as(c: &Map<String, Value>) -> Option<(String, String)> {
    let server = c.get("server").and_then(Value::as_str).unwrap_or("");
    let parts = url::Url::parse(server).ok();
    if local(Some(server)) {
        let port = parts
            .as_ref()
            .and_then(url::Url::port_or_known_default)
            .unwrap_or(443);
        return made_clusters().get(&port).cloned();
    }
    let host = parts
        .as_ref()
        .and_then(|p| p.host_str().map(str::to_owned))
        .unwrap_or_default();
    for n in [c.get("cluster"), c.get("name")] {
        let n = n.and_then(Value::as_str).unwrap_or("");
        if let Some(m) = re(r"^arn:aws[\w-]*:eks:([\w-]+):\d{12}:cluster/([\w.-]+)$").captures(n)
            && host.ends_with(&format!(".{}.eks.amazonaws.com", &m[1]))
        {
            return Some(("EKS".into(), m[2].to_owned()));
        }
    }
    None
}

fn changing(path: &Path) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().map_or(true, |e| e.as_secs_f64() < 1.0))
        .unwrap_or(true)
}

/// Every kubeconfig context kubectl would see, with its cluster's server; the clusters no context names too.
pub(crate) fn contexts() -> Vec<Map<String, Value>> {
    static KEPT: Mutex<Option<(String, Vec<Map<String, Value>>)>> = Mutex::new(None);
    static GOOD: OnceLock<Mutex<HashMap<PathBuf, Entries>>> = OnceLock::new();
    let good = GOOD.get_or_init(Default::default);
    let mut out = Vec::new();
    let mut key = String::new();
    let mut whole = true;
    for _ in 0..5 {
        key = kubeconfig_stamp();
        if let Some((k, v)) = &*KEPT.lock().unwrap()
            && *k == key
        {
            return v.clone();
        }
        out.clear();
        whole = true;
        let mut current: Option<String> = None;
        for p in kubeconfig_paths() {
            let mut got = None;
            for i in 0..10 {
                if i > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                let e = kubeconfig_entries(&p);
                if (e.partial || e.unended) && changing(&p) {
                    got = Some((e, false));
                    continue;
                }
                good.lock().unwrap().insert(p.clone(), e.clone());
                got = Some((e, true));
                break;
            }
            let (mut e, read) = got.unwrap_or_default();
            if !read && let Some(g) = good.lock().unwrap().get(&p) {
                e = g.clone();
            }
            whole &= read;
            current = current.or(e.current.clone());
            let servers: HashMap<String, Value> = e
                .clusters
                .iter()
                .map(|c| {
                    (
                        c["name"].as_str().unwrap_or("").to_owned(),
                        c.get("server").cloned().unwrap_or(Value::Null),
                    )
                })
                .collect();
            for c in &e.contexts {
                let mut c = c.clone();
                let server = c
                    .get("cluster")
                    .and_then(Value::as_str)
                    .and_then(|n| servers.get(n))
                    .cloned()
                    .unwrap_or(Value::Null);
                c.insert("server".into(), server);
                c.insert("kubeconfig".into(), json!(p.display().to_string()));
                out.push(c);
            }
            let named: Vec<&Value> = e.contexts.iter().filter_map(|c| c.get("cluster")).collect();
            for c in &e.clusters {
                if named.contains(&&c["name"]) {
                    continue;
                }
                let mut item = Map::new();
                item.insert("name".into(), c["name"].clone());
                item.insert("cluster".into(), c["name"].clone());
                item.insert(
                    "server".into(),
                    c.get("server").cloned().unwrap_or(Value::Null),
                );
                item.insert("kubeconfig".into(), json!(p.display().to_string()));
                item.insert("line".into(), c.get("line").cloned().unwrap_or(Value::Null));
                item.insert("cluster_only".into(), json!(true));
                out.push(item);
            }
            for c in &mut out {
                c.insert(
                    "current".into(),
                    json!(Some(c["name"].as_str().unwrap_or("")) == current.as_deref()),
                );
            }
        }
        if kubeconfig_stamp() == key {
            break;
        }
    }
    if whole && kubeconfig_stamp() == key {
        *KEPT.lock().unwrap() = Some((key, out.clone()));
    }
    out
}

/// kubectl or helm: $BAUDE_KUBECTL / $BAUDE_HELM, else the one on PATH.
pub(crate) fn tool(name: &str) -> String {
    std::env::var(format!("BAUDE_{}", name.to_uppercase()))
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| crate::deps::which(name).map(|p| p.display().to_string()))
        .unwrap_or_else(|| name.to_owned())
}

/// kubectl get …, in a context: its output, or Err with what it wrote.
pub(crate) fn kube_get(context: &str, args: &[&str], timeout: u64) -> Result<String, String> {
    let mut a = vec!["--context", context, "get"];
    a.extend(args);
    let Some((code, out, err)) = output(Command::new(tool("kubectl")).args(&a), timeout) else {
        return Err("kubectl: could not run it".into());
    };
    if code != 0 {
        let said = String::from_utf8_lossy(if err.is_empty() { &out } else { &err }).into_owned();
        let said = baude_wire::py::strip(&said);
        return Err(baude_wire::py::splitlines(said).last().map_or_else(
            || format!("kubectl exited with {code}"),
            |l| (*l).to_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

const RUNS: &[(&str, &str, &str)] = &[
    ("deployments", "Deployment", "/apis/apps/v1/deployments"),
    ("statefulsets", "StatefulSet", "/apis/apps/v1/statefulsets"),
    ("daemonsets", "DaemonSet", "/apis/apps/v1/daemonsets"),
    ("cronjobs", "CronJob", "/apis/batch/v1/cronjobs"),
];

fn local_contexts() -> Vec<String> {
    contexts()
        .into_iter()
        .filter(|c| {
            !c.get("cluster_only").is_some_and(crate::state::truthy)
                && local(c.get("server").and_then(Value::as_str))
        })
        .filter_map(|c| c["name"].as_str().map(str::to_owned))
        .collect()
}

/// Where workloads run in your local clusters (every one): [{context, namespace, kind, resource, name, state, ok}].
pub(crate) fn running() -> Vec<Value> {
    static RUNNING: OnceLock<Mutex<HashMap<String, (Instant, Vec<Value>)>>> = OnceLock::new();
    let kept = RUNNING.get_or_init(Default::default);
    let contexts = local_contexts();
    let stale: Vec<String> = {
        let k = kept.lock().unwrap();
        contexts
            .iter()
            .filter(|c| {
                k.get(*c)
                    .is_none_or(|(at, _)| at.elapsed().as_secs_f64() >= 15.0)
            })
            .cloned()
            .collect()
    };
    let fetched: Mutex<HashMap<String, Vec<Value>>> =
        Mutex::new(stale.iter().map(|c| (c.clone(), vec![])).collect());
    std::thread::scope(|scope| {
        for c in &stale {
            for (_, kind, path) in RUNS {
                let fetched = &fetched;
                scope.spawn(move || {
                    let items = kube_get(c, &["--raw", path, "--request-timeout=5s"], 10)
                        .ok()
                        .and_then(|t| {
                            serde_json::from_str::<Value>(if t.is_empty() { "{}" } else { &t }).ok()
                        })
                        .and_then(|v| v["items"].as_array().cloned())
                        .unwrap_or_default();
                    let mut f = fetched.lock().unwrap();
                    let mine = f.get_mut(c).unwrap();
                    for mut o in items {
                        o["kind"] = json!(kind);
                        mine.push(o);
                    }
                });
            }
        }
    });
    {
        let mut k = kept.lock().unwrap();
        for (c, items) in fetched.into_inner().unwrap() {
            k.insert(c, (Instant::now(), items));
        }
    }
    let k = kept.lock().unwrap();
    let mut out = Vec::new();
    for c in &contexts {
        let mut mine: Vec<Value> = k
            .get(c)
            .map(|(_, items)| items.as_slice())
            .unwrap_or(&[])
            .iter()
            .map(|o| {
                let resource = RUNS.iter().find(|(_, kind, _)| o["kind"] == *kind).map_or("", |(r, _, _)| r);
                let mut row = json!({"context": c, "namespace": o["metadata"]["namespace"].as_str().unwrap_or(""),
                                     "kind": o["kind"], "resource": resource, "name": o["metadata"]["name"]});
                for (key, v) in run_state(o) {
                    row[key] = v;
                }
                row
            })
            .collect();
        let order = |r: &Value| {
            RUNS.iter()
                .position(|(n, _, _)| r["resource"] == *n)
                .unwrap_or(9)
        };
        mine.sort_by(|a, b| {
            order(a)
                .cmp(&order(b))
                .then(a["namespace"].as_str().cmp(&b["namespace"].as_str()))
                .then(a["name"].as_str().cmp(&b["name"].as_str()))
        });
        out.extend(mine);
    }
    out
}

/// Seconds since an RFC 3339 time, or None.
fn seconds_since(ts: &Value, now: f64) -> Option<f64> {
    let ts: String = ts
        .as_str()
        .filter(|t| !t.is_empty())?
        .chars()
        .take(19)
        .collect();
    let when = jiff::civil::DateTime::strptime("%Y-%m-%dT%H:%M:%S", &ts).ok()?;
    let when = when
        .to_zoned(jiff::tz::TimeZone::UTC)
        .ok()?
        .timestamp()
        .as_second() as f64;
    Some((now - when).max(0.0))
}

/// An age, closer the younger it is: 45s, 3m05s, 42m, 5h07m, 3d.
pub(crate) fn fmt_age(s: Option<f64>) -> String {
    let Some(s) = s else { return String::new() };
    let s = s.max(0.0) as i64;
    match s {
        _ if s < 60 => format!("{s}s"),
        _ if s < 600 => format!("{}m{:02}s", s / 60, s % 60),
        _ if s < 3600 => format!("{}m", s / 60),
        _ if s < 86400 => format!("{}h{:02}m", s / 3600, s % 3600 / 60),
        _ => format!("{}d", s / 86400),
    }
}

/// A workload's state in a few words, and whether it's all up.
fn run_state(o: &Value) -> Vec<(&'static str, Value)> {
    let num = |v: &Value, default: i64| {
        if v.is_null() {
            default
        } else {
            v.as_i64().unwrap_or(default)
        }
    };
    if o["kind"] == "CronJob" {
        if crate::state::truthy(&o["spec"]["suspend"]) {
            return vec![
                ("state", json!(say("lookup.kube_suspended", &[]))),
                ("ok", json!(false)),
            ];
        }
        let now = crate::state::now();
        return match seconds_since(&o["status"]["lastScheduleTime"], now) {
            Some(last) => vec![
                (
                    "state",
                    json!(say(
                        "lookup.kube_last_ran",
                        &[("ago", json!(fmt_age(Some(last))))]
                    )),
                ),
                ("ok", json!(true)),
                ("at", json!(now - last)),
            ],
            None => vec![
                ("state", json!(say("lookup.kube_not_run_yet", &[]))),
                ("ok", json!(true)),
            ],
        };
    }
    let (want, ready) = if o["kind"] == "DaemonSet" {
        (
            num(&o["status"]["desiredNumberScheduled"], 0),
            num(&o["status"]["numberReady"], 0),
        )
    } else {
        (
            num(&o["spec"]["replicas"], 1),
            num(&o["status"]["readyReplicas"], 0),
        )
    };
    if want == 0 {
        return vec![
            ("state", json!(say("lookup.kube_scaled_to_0", &[]))),
            ("ok", json!(false)),
        ];
    }
    vec![
        (
            "state",
            json!(say(
                "lookup.kube_ready",
                &[("ready", json!(ready)), ("want", json!(want))]
            )),
        ),
        ("ok", json!(ready >= want)),
    ]
}

// ---- the databases running here

/// A database server Baude can read: its container (or context/namespace/pod), engine, user, and how it's exec'd.
#[derive(Clone, Debug)]
pub(crate) struct DbServer {
    pub container: String,
    pub arango: bool,
    pub user: String,
    pub exec: Option<Vec<String>>,
}

fn image_parts(image: &str) -> (String, String) {
    let last = image.rsplit('/').next().unwrap_or(image);
    let last = last.split('@').next().unwrap_or(last);
    let (repo, tag) = last.split_once(':').unwrap_or((last, ""));
    (repo.to_owned(), tag.to_owned())
}

fn pg_docker_servers() -> Result<Vec<DbServer>, String> {
    let ids = docker(&["ps", "-q"], 30)?;
    let ids: Vec<&str> = ids.split_whitespace().collect();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut a = vec![
        "inspect",
        "--format",
        "{{json .Name}} {{json .Config.Image}} {{json .Config.Env}}",
    ];
    a.extend(&ids);
    let mut servers = Vec::new();
    for line in docker(&a, 30)?.lines() {
        let mut parts = line.splitn(3, ' ');
        let (Some(name), Some(image), Some(env)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(Value::String(name)), Ok(Value::String(image)), Ok(env)) = (
            serde_json::from_str::<Value>(name),
            serde_json::from_str::<Value>(image),
            serde_json::from_str::<Value>(env),
        ) else {
            continue;
        };
        let env: HashMap<String, String> = env
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                e.as_str()?
                    .split_once('=')
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
            })
            .collect();
        let (repo, _) = image_parts(&image);
        let container = name.trim_start_matches('/').to_owned();
        if repo == "arangodb" {
            servers.push(DbServer {
                container,
                arango: true,
                user: String::new(),
                exec: None,
            });
        } else if env.contains_key("PG_MAJOR") || env.contains_key("PGDATA") {
            let user = env
                .get("POSTGRES_USER")
                .filter(|u| !u.is_empty())
                .cloned()
                .unwrap_or_else(|| "postgres".into());
            servers.push(DbServer {
                container,
                arango: false,
                user,
                exec: None,
            });
        }
    }
    servers.sort_by(|a, b| a.container.cmp(&b.container));
    Ok(servers)
}

fn pg_k8s_servers() -> Vec<DbServer> {
    let local = local_contexts();
    let pods: Vec<(String, Vec<Value>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = local
            .iter()
            .map(|c| {
                scope.spawn(move || {
                    let items = kube_get(
                        c,
                        &[
                            "pods",
                            "--all-namespaces",
                            "-o",
                            "json",
                            "--request-timeout=5s",
                        ],
                        10,
                    )
                    .ok()
                    .and_then(|t| {
                        serde_json::from_str::<Value>(if t.is_empty() { "{}" } else { &t }).ok()
                    })
                    .and_then(|v| v["items"].as_array().cloned())
                    .unwrap_or_default();
                    (c.clone(), items)
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut out = Vec::new();
    for (c, pods) in pods {
        for p in pods {
            if p["status"]["phase"] != "Running" {
                continue;
            }
            let ns = p["metadata"]["namespace"].as_str().unwrap_or("").to_owned();
            let pod = p["metadata"]["name"].as_str().unwrap_or("").to_owned();
            for ctr in p["spec"]["containers"].as_array().into_iter().flatten() {
                let (repo, _) = image_parts(ctr["image"].as_str().unwrap_or(""));
                let exec = vec![
                    tool("kubectl"),
                    "--context".into(),
                    c.clone(),
                    "exec".into(),
                    "-i".into(),
                    "-n".into(),
                    ns.clone(),
                    pod.clone(),
                    "-c".into(),
                    ctr["name"].as_str().unwrap_or("").to_owned(),
                    "--".into(),
                ];
                let container = format!("{c}/{ns}/{pod}");
                if repo == "arangodb" {
                    out.push(DbServer {
                        container,
                        arango: true,
                        user: String::new(),
                        exec: Some(exec),
                    });
                    continue;
                }
                if !["postgres", "postgresql", "postgis"].contains(&repo.as_str()) {
                    continue;
                }
                let user = ctr["env"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|e| e["name"] == "POSTGRES_USER" && e["value"].is_string())
                    .and_then(|e| e["value"].as_str())
                    .filter(|u| !u.is_empty())
                    .unwrap_or("postgres")
                    .to_owned();
                out.push(DbServer {
                    container,
                    arango: false,
                    user,
                    exec: Some(exec),
                });
            }
        }
    }
    out.sort_by(|a, b| a.container.cmp(&b.container));
    out
}

/// Postgres and ArangoDB servers Baude can read, in Docker and in local clusters' pods.
pub(crate) fn pg_servers() -> Result<Vec<DbServer>, String> {
    let (docker, k8s) = std::thread::scope(|scope| {
        let d = scope.spawn(pg_docker_servers);
        let k = scope.spawn(pg_k8s_servers);
        (
            d.join().unwrap_or_else(|_| Ok(vec![])),
            k.join().unwrap_or_default(),
        )
    });
    let (mut servers, error) = match docker {
        Ok(s) => (s, None),
        Err(e) => (vec![], Some(e)),
    };
    servers.extend(k8s);
    if servers.is_empty()
        && let Some(e) = error
    {
        return Err(e);
    }
    Ok(servers)
}

/// psql's answer to sql, in a read-only transaction, in the server's container.
pub(crate) fn pg_query(server: &DbServer, database: &str, sql: &str) -> Result<String, String> {
    let psql = [
        "psql",
        "-X",
        "-q",
        "-U",
        &server.user,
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
    if let Some(exec) = &server.exec {
        let mut cmd = Command::new(&exec[0]);
        cmd.args(&exec[1..])
            .args(["env", "PGOPTIONS=-c default_transaction_read_only=on"])
            .args(psql);
        let Some((code, out, err)) = output(&mut cmd, 30) else {
            return Err(say("kube.kubectl_error", &[("error", json!("timed out"))]));
        };
        if code != 0 {
            let said =
                String::from_utf8_lossy(if err.is_empty() { &out } else { &err }).into_owned();
            let said = baude_wire::py::strip(&said);
            return Err(baude_wire::py::splitlines(said).last().map_or_else(
                || say("kube.kubectl_exited", &[("code", json!(code))]),
                |l| (*l).to_owned(),
            ));
        }
        return Ok(String::from_utf8_lossy(&out).into_owned());
    }
    let mut a = vec![
        "exec",
        "-e",
        "PGOPTIONS=-c default_transaction_read_only=on",
        &server.container,
    ];
    a.extend(psql);
    docker(&a, 30)
}

const ARANGO_SH: &str = "exec arangosh --quiet --console.history false --server.endpoint tcp://127.0.0.1:8529 \
--server.username \"${ARANGO_USER:-root}\" --server.password \"$ARANGO_ROOT_PASSWORD\" \
--javascript.execute-string \"$1\"";

fn arango_eval(server: &DbServer, js: &str) -> Result<Value, String> {
    let prefix = server.exec.clone().unwrap_or_else(|| {
        vec![
            crate::deps::program("docker")
                .map_or_else(|| "docker".to_owned(), |p| p.display().to_string()),
            "exec".into(),
            "-i".into(),
            server.container.clone(),
        ]
    });
    let program = format!("(function () {{{js}\n}})();").replace('@', "@@");
    let mut cmd = Command::new(&prefix[0]);
    cmd.args(&prefix[1..])
        .args(["sh", "-c", ARANGO_SH, "sh", &program]);
    let Some((code, out, err)) = output(&mut cmd, 90) else {
        return Err("arangosh: timed out".into());
    };
    let text = String::from_utf8_lossy(&out);
    let text = baude_wire::py::strip(&text);
    let start = text.find(['[', '{']);
    if code != 0 || start.is_none() {
        let all = format!("{}\n{}", String::from_utf8_lossy(&err), text);
        let lines: Vec<&str> = baude_wire::py::splitlines(baude_wire::py::strip(&all))
            .into_iter()
            .filter(|l| !baude_wire::py::strip(l).is_empty())
            .collect();
        return Err(lines.last().map_or_else(
            || format!("arangosh exited with {code}"),
            |l| {
                re(r"^\S+ \[\d+\] \w+ \[\w+\] \{\w+\} ")
                    .replace(l, "")
                    .into_owned()
            },
        ));
    }
    serde_json::from_str(&text[start.unwrap()..]).map_err(|e| format!("arangosh: {e}"))
}

fn pg_databases(server: &DbServer) -> Vec<String> {
    if server.arango {
        return arango_eval(server, "print(JSON.stringify(db._databases()));")
            .ok()
            .and_then(|v| {
                v.as_array().map(|a| {
                    a.iter()
                        .filter_map(|d| d.as_str().map(str::to_owned))
                        .collect()
                })
            })
            .unwrap_or_default();
    }
    let sql = "select datname from pg_database where not datistemplate and datallowconn order by 1";
    for db in ["postgres", "template1", server.user.as_str()] {
        if let Ok(out) = pg_query(server, db, sql) {
            return out.split_whitespace().map(str::to_owned).collect();
        }
    }
    vec![]
}

/// Every table and collection (and database) not in a server's own postgres database, by name:
/// {name: [(container, database, table or None)]}, kept for 300 seconds.
pub(crate) fn db_names() -> Vec<(String, Vec<(String, String, Option<String>)>)> {
    type Index = Vec<(String, Vec<(String, String, Option<String>)>)>;
    static INDEX: Mutex<Option<(Instant, Index)>> = Mutex::new(None);
    let mut kept = INDEX.lock().unwrap();
    if let Some((at, index)) = &*kept
        && at.elapsed().as_secs_f64() < 300.0
    {
        return index.clone();
    }
    let servers = pg_servers().unwrap_or_default();
    let sql = "select table_name from information_schema.tables where table_schema not in \
('pg_catalog', 'information_schema') union all select matviewname from pg_matviews \
where schemaname not in ('pg_catalog', 'information_schema')";
    let found: Vec<Vec<(String, Vec<String>)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = servers
            .iter()
            .map(|s| {
                scope.spawn(move || {
                    if s.arango {
                        let js = "var out = {}; db._databases().forEach(n => { db._useDatabase(n); \
out[n] = db._collections().map(c => c.name()).filter(c => !c.startsWith('_')); }); print(JSON.stringify(out));";
                        return arango_eval(s, js)
                            .ok()
                            .and_then(|v| v.as_object().cloned())
                            .map(|o| {
                                o.into_iter()
                                    .map(|(db, names)| (db, names.as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_owned)).collect()))
                                    .collect()
                            })
                            .unwrap_or_default();
                    }
                    pg_databases(s)
                        .into_iter()
                        .filter_map(|db| pg_query(s, &db, sql).ok().map(|names| (db, names.split_whitespace().map(str::to_owned).collect())))
                        .collect()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let mut index: Index = Vec::new();
    let mut add = |name: &str, place: (String, String, Option<String>)| match index
        .iter_mut()
        .find(|(n, _)| n == name)
    {
        Some((_, places)) => places.push(place),
        None => index.push((name.to_owned(), vec![place])),
    };
    for (s, dbs) in servers.iter().zip(found) {
        for (db, names) in dbs {
            add(&db, (s.container.clone(), db.clone(), None));
            for n in names {
                add(&n, (s.container.clone(), db.clone(), Some(n.clone())));
            }
        }
    }
    let names: Index = index
        .into_iter()
        .filter_map(|(n, places)| {
            let kept: Vec<_> = places.into_iter().filter(|p| p.1 != "postgres").collect();
            (!kept.is_empty()).then_some((n, kept))
        })
        .collect();
    *kept = Some((Instant::now(), names.clone()));
    names
}

/// The engines of the servers running here, by container: ArangoDB or Postgres.
pub(crate) fn engines() -> HashMap<String, &'static str> {
    static SERVERS: Mutex<Option<(Instant, Vec<DbServer>)>> = Mutex::new(None);
    let mut kept = SERVERS.lock().unwrap();
    if kept
        .as_ref()
        .is_none_or(|(at, _)| at.elapsed().as_secs_f64() >= 30.0)
    {
        *kept = Some((Instant::now(), pg_servers().unwrap_or_default()));
    }
    kept.as_ref()
        .unwrap()
        .1
        .iter()
        .map(|s| {
            (
                s.container.clone(),
                if s.arango { "ArangoDB" } else { "Postgres" },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_and_names() {
        let objs = manifest_objects(
            "apiVersion: v1\nkind: Service\nmetadata:\n  name: web\n  namespace: shop\n  labels:\n    app: web\n---\nkind: Deployment\nmetadata:\n  name: api\n",
        );
        assert_eq!(objs.len(), 2);
        assert_eq!(objs[0].name, "web");
        assert_eq!(objs[0].namespace.as_deref(), Some("shop"));
        assert_eq!(objs[0].labels, vec![("app".to_owned(), "web".to_owned())]);
        let chart = Chart {
            root: "c".into(),
            name: "app".into(),
            values: HashMap::new(),
            releases: vec![],
        };
        assert_eq!(
            render("{{ include \"app.fullname\" . }}-runner", &chart, "prod").as_deref(),
            Some("prod-app-runner")
        );
        assert_eq!(name_pattern("{{ .Release.Name }}-x").1, 2);
        assert_eq!(fmt_age(Some(185.0)), "3m05s");
    }

    #[test]
    fn kubeconfig_read() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config");
        std::fs::write(&p, "apiVersion: v1\nclusters:\n- cluster:\n    server: https://u:p@127.0.0.1:6443\n  name: k3d-dev\ncontexts:\n- context:\n    cluster: k3d-dev\n    user: admin\n  name: k3d-dev\ncurrent-context: k3d-dev\n").unwrap();
        let e = kubeconfig_entries(&p);
        assert_eq!(e.contexts[0]["name"], "k3d-dev");
        assert_eq!(e.clusters[0]["server"], "https://127.0.0.1:6443");
        assert_eq!(e.current.as_deref(), Some("k3d-dev"));
    }
}
