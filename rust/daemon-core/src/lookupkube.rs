//! The Kubernetes and database names in the catalogue: what a folder's manifests and
//! Helm charts define (`manifest_objects`, `render`), the kubeconfig's contexts and the clusters k3d, kind and
//! minikube made (`contexts`, `made_as`), the workloads running in local clusters (`running`), and the Postgres and
//! ArangoDB databases running here, in Docker or a local cluster, with their tables (`db_names`). It reads files and
//! runs kubectl and docker (and psql or arangosh in a container); it never writes. Kept apart from the catalogue so
//! the kube and databases ports can share it.

use std::{
    collections::HashMap,
    path::PathBuf,
    process::Command,
    sync::{Mutex, OnceLock},
    time::Instant,
};

use regex::Regex;
use serde::Deserialize;

use crate::{
    given,
    hostkube::kubeconfig::{KubeContext, kube_contexts},
    lookupgit::output,
    patterns::re,
    wording::say,
};

pub(crate) const KUBE_NAME: &str = r"[a-z0-9](?:[a-z0-9.-]{0,251}[a-z0-9])?";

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
    let value = re(r"\s+#.*$").replace(str::trim(value), "").into_owned();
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
    s.trim_start_matches(|c: char| char::is_whitespace(c))
}

fn rstrip(s: &str) -> &str {
    s.trim_end_matches(|c: char| char::is_whitespace(c))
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
    let lines: Vec<&str> = crate::text::splitlines(text)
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
        let st = str::trim(s);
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
    for (n, line) in crate::text::splitlines(text).into_iter().enumerate() {
        let n = n + 1;
        let st = str::trim(line);
        if st.is_empty() || lstrip(line).starts_with('#') {
            continue;
        }
        let first = line.chars().next().unwrap_or(' ');
        if !first.is_whitespace() && !line.starts_with('-') {
            let (key, value) = line.split_once(':').unwrap_or((line, ""));
            section = str::trim(key).to_owned();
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
                s = str::trim(&s[1..]).to_owned();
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
        if !str::trim(s).is_empty() && !st.starts_with('#') && !st.starts_with("{{") && ind < ind_at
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
    let lines = crate::text::splitlines(text);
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
        let t = str::trim(t);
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
        let stages: Vec<&str> = expr.split('|').map(str::trim).collect();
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
    let name = str::trim(&out)
        .trim_matches(|c| c == '"' || c == '\'')
        .to_owned();
    is_kube_name(&name).then_some(name)
}

/// A templated name as a pattern and how many characters of it are literal.
pub(crate) fn name_pattern(raw: &str) -> (String, usize) {
    let text = str::trim(raw)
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
    kubeconfig_named()
        .iter()
        .map(|p| match std::fs::metadata(p) {
            Ok(st) => format!(
                "{}:{}:{}:{}",
                p.display(),
                crate::platform::file_dev_ino(&st).1,
                st.len(),
                crate::platform::mtime_ns(&st)
            ),
            Err(_) => format!("{}:-", p.display()),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const MADE_BY: &[(&str, &str, &str)] = &[
    ("k3d", "k3d.cluster", "6443/tcp"),
    ("kind", "io.x-k8s.kind.cluster", "6443/tcp"),
    ("minikube", "name.minikube.sigs.k8s.io", "8443/tcp"),
];

/// docker's output, or Err with what it said.
pub(crate) fn docker(args: &[&str], timeout: u64) -> Result<String, String> {
    if crate::deps::hidden_has("docker") {
        return Err("docker: not found".into());
    }
    let program = crate::deps::docker();
    let Some((code, out, err)) = output(Command::new(&program).args(args), timeout) else {
        return Err("docker: could not run it".into());
    };
    let (out, err) = (
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    );
    if code != 0 {
        let said = if str::trim(&err).is_empty() {
            &out
        } else {
            &err
        };
        let said = str::trim(said);
        return Err(crate::text::splitlines(said)
            .last()
            .map_or_else(|| format!("docker exited with {code}"), |l| (*l).to_owned()));
    }
    Ok(out)
}

/// A container's ports ("6443/tcp"), each with where it's bound on this machine.
type Bindings = HashMap<String, given::Each<Binding>>;

#[derive(Deserialize)]
struct Binding {
    #[serde(rename = "HostPort", default, deserialize_with = "given::string")]
    host_port: Option<String>,
}

/// The ports of this machine a container's port is bound to.
fn bound(bindings: &Bindings, port: &str) -> impl Iterator<Item = u16> {
    bindings.get(port).into_iter().flat_map(|b| b.iter()).filter_map(|b| b.host_port.as_deref()?.parse().ok())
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
                let Some(bindings) = given::parse::<Bindings>(bindings.as_bytes()) else {
                    continue;
                };
                for ((tool, _, port), name) in MADE_BY.iter().zip(names) {
                    if name.is_empty() {
                        continue;
                    }
                    for p in bound(&bindings, port) {
                        ports.insert(p, ((*tool).to_owned(), (*name).to_owned()));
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
pub(crate) fn made_as(c: &KubeContext) -> Option<(String, String)> {
    let server = c.server.as_deref().unwrap_or("");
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
    for n in [c.cluster.as_deref(), Some(c.name.as_str())] {
        let n = n.unwrap_or("");
        if let Some(m) = re(r"^arn:aws[\w-]*:eks:([\w-]+):\d{12}:cluster/([\w.-]+)$").captures(n)
            && host.ends_with(&format!(".{}.eks.amazonaws.com", &m[1]))
        {
            return Some(("EKS".into(), m[2].to_owned()));
        }
    }
    None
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
        let said = str::trim(&said);
        return Err(crate::text::splitlines(said).last().map_or_else(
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
    kube_contexts()
        .iter()
        .filter(|c| !c.cluster_only && local(c.server.as_deref()))
        .map(|c| c.name.clone())
        .collect()
}

/// A workload as kubectl lists it (a Deployment, StatefulSet, DaemonSet or CronJob), as far as Baude reads it:
/// read leniently (a field that isn't what Kubernetes says it is: as if it weren't there).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Workload {
    /// Its kind (RUNS'), as it was asked for: kubectl's lists don't say it of each item.
    #[serde(skip)]
    kind: &'static str,
    #[serde(deserialize_with = "crate::given::lenient")]
    metadata: WorkloadMeta,
    #[serde(deserialize_with = "crate::given::lenient")]
    spec: WorkloadSpec,
    #[serde(deserialize_with = "crate::given::lenient")]
    status: WorkloadStatus,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct WorkloadMeta {
    #[serde(deserialize_with = "crate::given::string")]
    name: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    namespace: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct WorkloadSpec {
    #[serde(deserialize_with = "crate::given::whole")]
    replicas: Option<i64>,
    #[serde(deserialize_with = "crate::given::truthy")]
    suspend: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WorkloadStatus {
    #[serde(deserialize_with = "crate::given::whole")]
    ready_replicas: Option<i64>,
    #[serde(deserialize_with = "crate::given::whole")]
    desired_number_scheduled: Option<i64>,
    #[serde(deserialize_with = "crate::given::whole")]
    number_ready: Option<i64>,
    #[serde(deserialize_with = "crate::given::text")]
    last_schedule_time: Option<String>,
}

#[derive(Default, Deserialize)]
struct WorkloadList {
    #[serde(default, deserialize_with = "crate::given::every")]
    items: Vec<Workload>,
}

/// A workload running in one of your local clusters: where, what, its state in a few words, whether it's all up,
/// and (a CronJob's) when it last ran (seconds since 1970).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Running {
    pub context: String,
    pub namespace: String,
    pub kind: &'static str,
    pub resource: &'static str,
    pub name: String,
    pub state: String,
    pub ok: bool,
    pub at: Option<f64>,
}

/// Where workloads run in your local clusters (every one), each context's by kind, namespace and name.
pub(crate) fn running() -> Vec<Running> {
    static RUNNING: OnceLock<Mutex<HashMap<String, (Instant, Vec<Workload>)>>> = OnceLock::new();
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
    let fetched: Mutex<HashMap<String, Vec<Workload>>> =
        Mutex::new(stale.iter().map(|c| (c.clone(), vec![])).collect());
    std::thread::scope(|scope| {
        for c in &stale {
            for (_, kind, path) in RUNS {
                let fetched = &fetched;
                scope.spawn(move || {
                    let items = kube_get(c, &["--raw", path, "--request-timeout=5s"], 10)
                        .ok()
                        .and_then(|t| serde_json::from_str::<WorkloadList>(if t.is_empty() { "{}" } else { &t }).ok())
                        .map(|l| l.items)
                        .unwrap_or_default();
                    let mut f = fetched.lock().unwrap();
                    let mine = f.get_mut(c).unwrap();
                    mine.extend(items.into_iter().map(|o| Workload { kind, ..o }));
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
    let now = crate::state::now();
    let mut out = Vec::new();
    for c in &contexts {
        let mut mine: Vec<Running> = k
            .get(c)
            .map(|(_, items)| items.as_slice())
            .unwrap_or(&[])
            .iter()
            .map(|o| {
                let resource = RUNS.iter().find(|(_, kind, _)| o.kind == *kind).map_or("", |(r, _, _)| r);
                let (state, ok, at) = run_state(o, now);
                Running {
                    context: c.clone(),
                    namespace: o.metadata.namespace.clone().unwrap_or_default(),
                    kind: o.kind,
                    resource,
                    name: o.metadata.name.clone().unwrap_or_default(),
                    state,
                    ok,
                    at,
                }
            })
            .collect();
        let order = |r: &Running| RUNS.iter().position(|(n, _, _)| r.resource == *n).unwrap_or(9);
        mine.sort_by(|a, b| {
            order(a)
                .cmp(&order(b))
                .then(a.namespace.cmp(&b.namespace))
                .then(a.name.cmp(&b.name))
        });
        out.extend(mine);
    }
    out
}

/// Seconds since an RFC 3339 time, or None.
fn seconds_since(ts: Option<&str>, now: f64) -> Option<f64> {
    let ts: String = ts.filter(|t| !t.is_empty())?.chars().take(19).collect();
    let when = jiff::civil::DateTime::strptime("%Y-%m-%dT%H:%M:%S", &ts).ok()?;
    let when = when
        .to_zoned(jiff::tz::TimeZone::UTC)
        .ok()?
        .timestamp()
        .as_second() as f64;
    Some((now - when).max(0.0))
}

/// An age as kubectl writes one; none where there's none.
pub(crate) fn fmt_age(s: Option<f64>) -> String {
    s.map_or_else(String::new, baude_units::age)
}

/// A workload's state in a few words, whether it's all up, and (a CronJob's) when it last ran.
fn run_state(o: &Workload, now: f64) -> (String, bool, Option<f64>) {
    if o.kind == "CronJob" {
        if o.spec.suspend {
            return (say("lookup.kube_suspended", &[]), false, None);
        }
        return match seconds_since(o.status.last_schedule_time.as_deref(), now) {
            Some(last) => (say("lookup.kube_last_ran", &[("ago", fmt_age(Some(last)).into())]), true, Some(now - last)),
            None => (say("lookup.kube_not_run_yet", &[]), true, None),
        };
    }
    let (want, ready) = if o.kind == "DaemonSet" {
        (o.status.desired_number_scheduled.unwrap_or(0), o.status.number_ready.unwrap_or(0))
    } else {
        (o.spec.replicas.unwrap_or(1), o.status.ready_replicas.unwrap_or(0))
    };
    if want == 0 {
        return (say("lookup.kube_scaled_to_0", &[]), false, None);
    }
    (say("lookup.kube_ready", &[("ready", ready.into()), ("want", want.into())]), ready >= want, None)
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
    fn a_ports_bindings_are_read_past_one_that_has_none() {
        let read = r#"{"80/tcp": null, "6443/tcp": [{"HostIp": "", "HostPort": "4001"}, {"HostPort": ""}, 5, {"HostPort": "4002"}]}"#;
        let bindings: Bindings = given::parse(read.as_bytes()).unwrap();
        assert_eq!(bound(&bindings, "6443/tcp").collect::<Vec<_>>(), [4001, 4002]);
        assert_eq!(bound(&bindings, "80/tcp").count() + bound(&bindings, "22/tcp").count(), 0);
    }
}
