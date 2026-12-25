//! The Kubernetes view's reads: kubectl's lists (kube_list) and metrics, what a failure means (diagnose), an
//! object's references in its YAML, and Home's totals of the stack's CPU and memory. What a page shows of its objects
//! is in pages.rs.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, LazyLock, Mutex},
    time::Instant,
};

use baude_wire::types as wire;
use regex::Regex;
use serde::Deserialize;
use serde_json::json;

use super::{
    kubeconfig::{self as lk, KErr, kube_get, kube_run, kube_run_opt, loads},
    objects::{Definition, Listing, Object},
    pages::{Column, Columns, Page, crd_printer, printer_columns},
};
use crate::{given::{Each, Lenient}, jsonfields::{Said, said}, text::splitlines, wording::say};

pub(crate) const KUBE_REFRESH_S: u64 = 10;
pub(crate) const KUBE_LOG_TAIL: i64 = 500;

// ---------------------------------------------------------------- what a failure means
static KLOG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[EWIF]\d{4} [\d:.]+\s+\d+ [\w.]+:\d+\] ").unwrap());

/// How a context signs in, from the kubeconfig alone (kube_signin).
#[derive(Default, Clone)]
pub(crate) struct Signin {
    pub context: Option<String>,
    pub command: Option<String>,
    pub profile: Option<String>,
}

pub(crate) struct Diagnosis {
    pub title: String,
    pub why: String,
    pub fix: Option<String>,
}

fn rx(p: &str) -> Regex {
    Regex::new(&format!("(?i){p}")).unwrap()
}

/// What a kubectl failure means, from all it wrote.
pub(crate) fn kube_diagnose(said: &str, signin: Option<&Signin>) -> Diagnosis {
    let mut lines: Vec<String> = Vec::new();
    for line in splitlines(said) {
        let line = KLOG.replace(line, "").trim().to_string();
        if !line.is_empty() && !lines.contains(&line) {
            lines.push(line);
        }
    }
    let text = lines.join("\n");
    let none = Signin::default();
    let signin = signin.unwrap_or(&none);
    let d = |title: String, why: String, fix: Option<String>| Diagnosis { title, why, fix };
    static PROFILE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"The config profile \(([^)]+)\) could not be found").unwrap());
    if let Some(m) = PROFILE.captures(&text) {
        return d(
            say("kube.aws_profile_missing", &[("profile", json!(&m[1]))]),
            m[0].to_string(),
            Some(format!("aws configure sso --profile {}", &m[1])),
        );
    }
    let login = match &signin.profile {
        Some(p) if !p.is_empty() => format!("aws sso login --profile {p}"),
        _ => "aws sso login".to_string(),
    };
    let first = |pattern: &str, last: bool| -> Option<String> {
        let r = rx(pattern);
        let hits: Vec<String> = lines
            .iter()
            .filter(|l| r.is_match(l))
            .map(|l| {
                let l = l.strip_prefix("aws: [ERROR]: ").unwrap_or(l);
                l.strip_prefix("Unable to connect to the server: ")
                    .unwrap_or(l)
                    .to_string()
            })
            .collect();
        if last {
            hits.last().cloned()
        } else {
            hits.first().cloned()
        }
    };
    if let Some(why) = first(
        r"Token has expired and refresh failed|SSO session .*(expired|invalid)|Error loading SSO Token|UnauthorizedSSOTokenError|sso.*expired",
        false,
    ) {
        return d(say("kube.aws_expired", &[]), why, Some(login));
    }
    if let Some(why) = first(
        r"Unable to locate credentials|ExpiredToken|security token included in the request is (expired|invalid)",
        false,
    ) {
        return d(say("kube.aws_no_credentials", &[]), why, Some(login));
    }
    if let Some(why) = first(
        r"Reauthentication|gcloud auth login|problem refreshing your current auth tokens",
        false,
    ) {
        let why = why.rsplit(" (err: ").next().unwrap_or_default().to_string();
        return d(
            say("kube.gcloud_expired", &[]),
            why,
            Some("gcloud auth login".into()),
        );
    }
    if let Some(why) = first(r"AADSTS\d+|az login|kubelogin", false) {
        let why = why
            .find("AADSTS")
            .map_or(why.clone(), |i| why[i..].to_string());
        return d(say("kube.azure_expired", &[]), why, Some("az login".into()));
    }
    static NOT_FOUND: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"exec: executable (\S+) not found").unwrap());
    if let Some(m) = NOT_FOUND.captures(&text) {
        let path = std::env::var("PATH").unwrap_or_default();
        return d(
            say("kube.not_installed", &[("program", json!(&m[1]))]),
            say(
                "kube.not_on_path",
                &[("program", json!(&m[1])), ("path", json!(path))],
            ),
            None,
        );
    }
    if let Some(why) = first(
        r"cannot support interactive mode|standard input is not a terminal",
        false,
    ) {
        let fix = signin
            .context
            .as_ref()
            .filter(|c| !c.is_empty())
            .map(|c| format!("kubectl --context {c} get namespaces"));
        return d(say("kube.needs_terminal", &[]), why, fix);
    }
    if let Some(why) = first(
        r"must be logged in to the server|provide credentials|\(Unauthorized\)",
        true,
    ) {
        let fix = (signin.command.as_deref() == Some("aws")).then_some(login);
        return d(say("kube.credentials_refused", &[]), why, fix);
    }
    if let Some(why) = first(r"\(Forbidden\)|is forbidden:", true) {
        let why = why
            .strip_prefix("Error from server (Forbidden): ")
            .unwrap_or(&why)
            .to_string();
        return d(say("kube.not_allowed", &[]), why, None);
    }
    if let Some(why) = first(r"x509:|certificate", true) {
        return d(say("kube.untrusted_certificate", &[]), why, None);
    }
    if let Some(why) = first(r"was refused|connection refused", true) {
        static HERE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(127\.0\.0\.1|localhost|\[::1\]|host\.docker\.internal)[:/]").unwrap()
        });
        let title = if HERE.is_match(&why) {
            say("kube.not_running", &[])
        } else {
            say("kube.unreachable", &[])
        };
        return d(title, why, None);
    }
    if let Some(why) = first(
        r"no such host|i/o timeout|Unable to connect to the server|timed out|network is unreachable",
        true,
    ) {
        return d(say("kube.unreachable", &[]), why, None);
    }
    static PLUGIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"exec: executable (\S+) failed with exit code \d+").unwrap());
    if let Some(m) = PLUGIN.captures(&text) {
        let why = lines
            .iter()
            .find(|l| !l.contains("exec:"))
            .or(lines.last())
            .cloned()
            .unwrap_or_default();
        return d(
            say("kube.signin_failed", &[("program", json!(&m[1]))]),
            why,
            None,
        );
    }
    d(
        say("kube.kubectl_failed", &[]),
        lines.last().cloned().unwrap_or_default(),
        None,
    )
}

/// kubectl config view -o json, as far as it says how a user signs in.
#[derive(Default, Deserialize)]
#[serde(default)]
struct ConfigView {
    users: Each<UserEntry>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct UserEntry {
    user: Lenient<User>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct User {
    exec: Lenient<Exec>,
}

/// The command that signs a user in.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Exec {
    command: Option<Said>,
    args: Each<String>,
    env: Each<EnvVar>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct EnvVar {
    name: Option<Said>,
    value: Option<Said>,
}

impl Exec {
    /// The AWS profile it signs in with: its environment's, else its --profile.
    fn profile(&self) -> Option<String> {
        let set = self.env.iter().rfind(|e| said(&e.name) == "AWS_PROFILE").map(|e| said(&e.value));
        let given = || Some(self.args.get(self.args.iter().position(|a| a == "--profile")? + 1)?.as_str());
        set.filter(|p| !p.is_empty()).or_else(given).map(str::to_owned)
    }
}

/// How a context signs in, from the kubeconfig alone (no cluster asked).
pub(crate) fn kube_signin(context: &str) -> Signin {
    let args = ["config", "view", "--minify", "--context", context, "-o", "json"].map(str::to_owned);
    let view: ConfigView = kube_run("kubectl", &args, 10.0, None).and_then(|t| loads(&t)).unwrap_or_default();
    let exec = view.users.first().map(|u| &*u.user.exec);
    let command = exec.map_or("", |e| said(&e.command)).rsplit('/').next().unwrap_or_default();
    Signin {
        context: Some(context.into()),
        command: Some(command.to_owned()).filter(|c| !c.is_empty()),
        profile: exec.and_then(Exec::profile),
    }
}

/// The resources the cluster serves, as kubectl names them.
pub(crate) fn kube_api_resources(context: &str) -> Result<Vec<String>, KErr> {
    let args: Vec<String> = ["--context", context, "api-resources", "-o", "name"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    Ok(kube_run("kubectl", &args, 30.0, None)?
        .split_whitespace()
        .map(str::to_owned)
        .collect())
}

/// Delete a pod, once it's confirmed: what to say of it.
pub(crate) fn kube_delete(
    context: &str,
    namespace: Option<&str>,
    name: Option<&str>,
    force: bool,
    server: Option<&str>,
) -> Result<String, KErr> {
    let target = lk::kube_target(context, server);
    let mut args: Vec<Option<&str>> = target.iter().map(|a| Some(a.as_str())).collect();
    args.extend([Some("delete"), Some("pod"), name, Some("-n"), namespace]);
    if force {
        args.extend([Some("--grace-period=0"), Some("--force")]);
    } else {
        args.push(Some("--wait=false"));
    }
    let shown = name.map_or(json!(null), |n| json!(n));
    match kube_run_opt("kubectl", &args, 60.0, None) {
        Ok(out) => {
            let out = out.trim().to_string();
            Ok(if out.is_empty() {
                say("kube.deleted", &[("name", shown)])
            } else {
                out
            })
        }
        Err(e) if e.is_kube => Ok(say(
            "kube.delete_failed",
            &[("name", shown), ("why", json!(e.last))],
        )),
        Err(e) => Err(e),
    }
}

/// What a Secret shows: only its keys' names.
pub(crate) fn kube_secret_yaml(namespace: &str, name: &str, kind: &str, keys: &[String]) -> String {
    format!(
        "# Secret {namespace}/{name} ({kind})\n# {}\nkeys:\n{}",
        say("kube.secret_values_hidden", &[]),
        keys.iter()
            .map(|k| format!("  - {k}\n"))
            .collect::<String>()
    )
}

// ---------------------------------------------------------------- quantities
static QUANTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^([+-]?(?:\d+\.?\d*|\.\d+))(?:[eE]([+-]?\d+)|(Ki|Mi|Gi|Ti|Pi|Ei|n|u|m|k|M|G|T|P|E))?$",
    )
    .unwrap()
});

/// A Kubernetes quantity ("250m", "64Mi", "2") as a number (None if it isn't one).
pub(crate) fn quantity(text: &str) -> Option<f64> {
    let m = QUANTITY.captures(text.trim())?;
    let n: f64 = m[1].parse().ok()?;
    if let Some(e) = m.get(2) {
        return Some(n * 10f64.powf(e.as_str().parse::<i64>().ok()? as f64));
    }
    let scale = match m.get(3).map(|x| x.as_str()) {
        Some("n") => 1e-9,
        Some("u") => 1e-6,
        Some("m") => 1e-3,
        Some("k") => 1e3,
        Some("M") => 1e6,
        Some("G") => 1e9,
        Some("T") => 1e12,
        Some("P") => 1e15,
        Some("E") => 1e18,
        Some("Ki") => 1024.0,
        Some("Mi") => 1024f64.powi(2),
        Some("Gi") => 1024f64.powi(3),
        Some("Ti") => 1024f64.powi(4),
        Some("Pi") => 1024f64.powi(5),
        Some("Ei") => 1024f64.powi(6),
        _ => 1.0,
    };
    Some(n * scale)
}

// ---------------------------------------------------------------- pods (typed: pod.rs)
/// How a status reads: "ok", "warn" or "bad", or None.
pub(crate) fn kube_status_tone(text: &str) -> Option<&'static str> {
    let t = text.to_lowercase();
    let t = t.as_str();
    if matches!(
        t,
        "running"
            | "succeeded"
            | "active"
            | "bound"
            | "available"
            | "complete"
            | "ready"
            | "deployed"
            | "true"
            | "normal"
            | "superseded"
    ) {
        return Some("ok");
    }
    if matches!(
        t,
        "pending"
            | "terminating"
            | "finalizing"
            | "waiting"
            | "containercreating"
            | "released"
            | "suspended"
            | "pending-install"
            | "pending-upgrade"
            | "uninstalling"
    ) || t.starts_with("pending")
    {
        return Some("warn");
    }
    if matches!(
        t,
        "failed" | "evicted" | "error" | "notready" | "lost" | "warning" | "unknown"
    ) || t.contains("backoff")
        || t.contains("err")
        || t.contains("oom")
    {
        return Some("bad");
    }
    None
}

// ---------------------------------------------------------------- columns and pages
/// What a page's rows are made with: now, and the pods' or nodes' CPU and memory if it shows them.
#[derive(Clone)]
pub(crate) struct Mctx {
    pub now: f64,
    pub metrics: Option<Arc<PodMetrics>>,
    pub node_metrics: Option<Arc<NodeMetrics>>,
}

static KUBE_REF_FIELDS: &[(&[&str], &str, &str)] = &[
    (&["metadata"], "namespace", "Namespace"),
    (&["ownerReferences"], "name", "*"),
    (&["scaleTargetRef"], "name", "*"),
    (&["roleRef"], "name", "*"),
    (&["subjects"], "name", "*"),
    (&["involvedObject"], "name", "*"),
    (&["regarding"], "name", "*"),
    (&["targetRef"], "name", "*"),
    (&["related"], "name", "*"),
    (&["spec"], "nodeName", "Node"),
    (&["spec"], "serviceAccountName", "ServiceAccount"),
    (&["spec"], "priorityClassName", "PriorityClass"),
    (&["spec"], "runtimeClassName", "RuntimeClass"),
    (&["spec"], "volumeName", "PersistentVolume"),
    (&["spec"], "storageClassName", "StorageClass"),
    (&["spec"], "ingressClassName", "IngressClass"),
    (&["spec"], "serviceName", "Service"),
    (&["configMap"], "name", "ConfigMap"),
    (&["configMapRef"], "name", "ConfigMap"),
    (&["configMapKeyRef"], "name", "ConfigMap"),
    (&["secret"], "secretName", "Secret"),
    (&["secret"], "name", "Secret"),
    (&["secretRef"], "name", "Secret"),
    (&["secretKeyRef"], "name", "Secret"),
    (&["imagePullSecrets"], "name", "Secret"),
    (&["tls"], "secretName", "Secret"),
    (
        &["persistentVolumeClaim"],
        "claimName",
        "PersistentVolumeClaim",
    ),
    (&["claimRef"], "name", "*"),
    (&["backend", "service"], "name", "Service"),
    (&["defaultBackend", "service"], "name", "Service"),
];

const KUBE_CLUSTER_KINDS: &[&str] = &[
    "Node",
    "Namespace",
    "PersistentVolume",
    "StorageClass",
    "PriorityClass",
    "RuntimeClass",
    "IngressClass",
    "ClusterRole",
    "ClusterRoleBinding",
    "CustomResourceDefinition",
];

/// A reference in an object's YAML: (line, column, length, (kind, name, namespace)), 0-based.
pub(crate) type Ref = (usize, usize, usize, (String, String, Option<String>));

struct Frame {
    indent: usize,
    path: Vec<String>,
    keys: Vec<(String, (usize, usize, String))>,
    last: Option<String>,
}

fn key_of<'a>(f: &'a Frame, k: &str) -> Option<&'a (usize, usize, String)> {
    f.keys.iter().find(|(x, _)| x == k).map(|(_, v)| v)
}

/// The names of other objects in an object's YAML as kubectl writes it, by KUBE_REF_FIELDS.
pub(crate) fn kube_yaml_refs(text: &str, namespace: Option<&str>) -> Vec<Ref> {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"^([\w./-]+|"[^"]*"):(?: (.*))?$"#).unwrap());
    let mut out: Vec<Ref> = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut skip: Option<usize> = None;
    let close = |f: Frame, out: &mut Vec<Ref>| {
        for (key, (line, col, value)) in &f.keys {
            let kind = KUBE_REF_FIELDS.iter().find(|(end, k_, _)| {
                *k_ == key.as_str() && {
                    let from = f.path.len().saturating_sub(end.len());
                    f.path[from..]
                        .iter()
                        .map(String::as_str)
                        .eq(end.iter().copied())
                }
            });
            let mut kind = kind.map(|(_, _, k)| k.to_string());
            if kind.as_deref() == Some("*") {
                kind = key_of(&f, "kind")
                    .map(|v| v.2.clone())
                    .filter(|k| !k.is_empty())
                    .or_else(|| {
                        (f.path.last().map(String::as_str) == Some("scaleTargetRef"))
                            .then(|| "Deployment".to_string())
                    });
            }
            let Some(kind) = kind.filter(|k| !k.is_empty() && k != "User" && k != "Group") else {
                continue;
            };
            if value.is_empty() {
                continue;
            }
            let ns = key_of(&f, "namespace")
                .map(|v| v.2.clone())
                .filter(|n| !n.is_empty())
                .or_else(|| {
                    if KUBE_CLUSTER_KINDS.contains(&kind.as_str()) || kind == "Namespace" {
                        None
                    } else {
                        namespace.map(str::to_owned)
                    }
                });
            out.push((
                *line,
                *col,
                value.chars().count(),
                (kind, value.clone(), ns),
            ));
        }
    };
    for (no, raw) in text.split('\n').enumerate() {
        let mut s = raw.trim_start_matches(' ');
        let mut n = raw.chars().count() - s.chars().count();
        if let Some(sk) = skip {
            if s.is_empty() || n > sk {
                continue;
            }
            skip = None;
        }
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        let mut dash = false;
        while s == "-" || s.starts_with("- ") {
            dash = true;
            n += 2;
            s = s.get(2..).unwrap_or("");
        }
        while frames
            .last()
            .is_some_and(|f| f.indent > n || dash && f.indent == n)
        {
            let f = frames.pop().unwrap();
            close(f, &mut out);
        }
        let Some(m) = KEY.captures(s) else { continue };
        if frames.last().is_none_or(|f| f.indent < n) {
            let path = match frames.last() {
                Some(up) => {
                    let mut p = up.path.clone();
                    p.push(up.last.clone().unwrap_or_default());
                    p
                }
                None => vec![],
            };
            frames.push(Frame {
                indent: n,
                path,
                keys: vec![],
                last: None,
            });
        }
        let key = m[1].trim_matches('"').to_string();
        let mut value = m.get(2).map_or("", |x| x.as_str()).trim().to_string();
        let lead = raw.chars().count() - s.chars().count();
        let mut col = lead
            + match m.get(2) {
                Some(g) => s[..g.start()].chars().count(),
                None => s.chars().count(),
            };
        let vc: Vec<char> = value.chars().collect();
        if vc.len() > 1 && vc[0] == vc[vc.len() - 1] && (vc[0] == '"' || vc[0] == '\'') {
            value = vc[1..vc.len() - 1].iter().collect();
            col += 1;
        }
        let f = frames.last_mut().unwrap();
        let entry = (no, col, value.clone());
        match f.keys.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = entry,
            None => f.keys.push((key.clone(), entry)),
        }
        f.last = Some(key);
        if !value.is_empty() {
            skip = Some(n);
        }
    }
    while let Some(f) = frames.pop() {
        close(f, &mut out);
    }
    out.sort_by(|a, b| {
        (a.0, a.1, a.2, &a.3.0, &a.3.1)
            .cmp(&(b.0, b.1, b.2, &b.3.0, &b.3.1))
            .then_with(|| a.3.2.cmp(&b.3.2))
    });
    out
}

/// The resource kubectl calls a kind by: Ingress → ingresses, NetworkPolicy → networkpolicies.
pub(crate) fn kube_resource(kind: &str) -> String {
    let k = kind.to_lowercase();
    if k.ends_with("endpoints") {
        k
    } else if k.ends_with('s') || k.ends_with('x') || k.ends_with("ch") || k.ends_with("sh") {
        k + "es"
    } else if k.ends_with('y')
        && !k.chars().rev().nth(1).is_some_and(|c| "aeiou".contains(c))
        && k.chars().count() > 1
    {
        format!("{}ies", &k[..k.len() - 1])
    } else if k == "y" {
        // ("y"[-2:-1] is "", which is in any string)
        "ys".into()
    } else {
        k + "s"
    }
}

pub(crate) fn kube_climb(kind: &str) -> Option<&'static str> {
    match kind {
        "ReplicaSet" => Some("replicasets"),
        "Job" => Some("jobs"),
        _ => None,
    }
}

/// Each context's definitions as they were last read: when, and what was read (none: it couldn't be).
type Definitions = HashMap<(String, String), (Instant, Option<Arc<Definition>>)>;
static DEFINITIONS: LazyLock<Mutex<Definitions>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// What's kept of a context's definitions let go of.
pub(crate) fn forget(context: &str) {
    DEFINITIONS.lock().unwrap().retain(|k, _| k.0 != context);
}

/// A page's columns on a context: a custom resource's are its definition's printer columns as this cluster has them.
pub(crate) fn kube_page_columns<'a>(
    context: &str,
    page: &Page,
    mut items: impl Iterator<Item = &'a Object>,
) -> Columns {
    let Some(crd) = page.crd.as_deref().filter(|c| !c.is_empty()) else {
        return page.columns.clone();
    };
    let version = items.find_map(|o| Some(o.api_version()).filter(|v| !v.is_empty())).unwrap_or_default();
    let printer = definition(context, crd).map(|c| crd_printer(&c, version)).unwrap_or_default();
    if printer.is_empty() { page.columns.clone() } else { printer_columns(page.namespaced, &printer) }
}

/// A context's definition of a custom resource, read again a minute after it was last.
fn definition(context: &str, crd: &str) -> Option<Arc<Definition>> {
    let key = (context.to_string(), crd.to_string());
    if let Some((when, got)) = DEFINITIONS.lock().unwrap().get(&key)
        && when.elapsed().as_secs_f64() < 60.0
    {
        return got.clone();
    }
    let read = kube_get(context, &["customresourcedefinitions", crd, "-o", "json"])
        .and_then(|text| loads::<Definition>(&text))
        .ok()
        .map(Arc::new);
    DEFINITIONS.lock().unwrap().insert(key, (Instant::now(), read.clone()));
    read
}

const SECRETS_TEMPLATE: &str = "{{range .items}}{{.metadata.namespace}}{{\"\\t\"}}{{.metadata.name}}{{\"\\t\"}}{{.type}}{{\"\\t\"}}{{.metadata.creationTimestamp}}{{\"\\t\"}}{{range $k, $v := .data}}{{$k}},{{end}}{{\"\\n\"}}{{end}}";

/// A page's objects in a context: [object]; a Secret is {metadata, type, keys} only.
pub(crate) fn kube_list(
    context: &str,
    page: &Page,
    selector: Option<&str>,
) -> Result<Vec<Object>, KErr> {
    if page.source == "helm" {
        let args: Vec<String> = [
            "list",
            "--all-namespaces",
            "--output",
            "json",
            "--kube-context",
            context,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let text = kube_run("helm", &args, 30.0, None)?;
        return loads::<Each<Object>>(&text).map(|got| got.0);
    }
    if page.source == "secrets" {
        let fmt = format!("go-template={SECRETS_TEMPLATE}");
        let text = kube_get(context, &["secrets", "--all-namespaces", "-o", &fmt])?;
        let secrets = splitlines(&text).into_iter().filter_map(|line| {
            let [namespace, name, kind, created, keys] = line.split('\t').collect::<Vec<_>>()[..] else {
                return None;
            };
            let keys: Vec<&str> = keys.split(',').filter(|k| !k.is_empty()).collect();
            let metadata = json!({"namespace": namespace, "name": name, "creationTimestamp": created});
            serde_json::from_value(json!({"metadata": metadata, "type": kind, "keys": keys})).ok()
        });
        return Ok(secrets.collect());
    }
    let mut args = vec![page.resource.as_str(), "-o", "json"];
    if page.namespaced {
        args.push("--all-namespaces");
    }
    if let Some(sel) = selector.filter(|s| !s.is_empty()) {
        args.extend(["-l", sel]);
    }
    let text = kube_get(context, &args)?;
    loads::<Listing>(&text).map(|got| got.items.0)
}

/// What a page's rows are made with: now, and the pods' or nodes' CPU and memory if it shows them.
pub(crate) fn kube_metrics_ctx(context: &str, page: &Page) -> Mctx {
    let mut ctx = Mctx {
        now: crate::state::now(),
        metrics: None,
        node_metrics: None,
    };
    if page.is_pods() {
        ctx.metrics = kube_pod_metrics(context).map(Arc::new);
    } else if page.resource == "nodes" {
        ctx.node_metrics = kube_node_metrics(context).map(Arc::new);
    }
    ctx
}

/// The metrics API's answer: each pod's (its containers') or node's use.
#[derive(Default, Deserialize)]
struct MetricsList {
    #[serde(default)]
    items: Vec<MetricsItem>,
}

#[derive(Default, Deserialize)]
struct MetricsItem {
    #[serde(default)]
    metadata: MetricsMeta,
    #[serde(default)]
    containers: Vec<MetricsItem>,
    #[serde(default)]
    usage: Option<BTreeMap<String, Quantity>>,
}

#[derive(Default, Deserialize)]
struct MetricsMeta {
    #[serde(default)]
    namespace: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

impl MetricsItem {
    /// (cores, bytes) it's using (0 where it doesn't say).
    fn used(&self) -> (f64, f64) {
        let q = |k: &str| {
            self.usage
                .as_ref()
                .and_then(|u| u.get(k))
                .and_then(Quantity::value)
                .unwrap_or(0.0)
        };
        (q("cpu"), q("memory"))
    }
}

fn raw_metrics(context: &str, what: &str) -> Option<MetricsList> {
    let text = kube_get(
        context,
        &["--raw", &format!("/apis/metrics.k8s.io/v1beta1/{what}")],
    )
    .ok()?;
    serde_json::from_str(if text.is_empty() { "{}" } else { &text }).ok()
}

/// {(namespace, pod): (cores, bytes)} from the metrics API, the pod's containers summed; None without one.
pub(crate) fn kube_pod_metrics(context: &str) -> Option<PodMetrics> {
    let raw = raw_metrics(context, "pods")?;
    Some(
        raw.items
            .iter()
            .map(|p| {
                let used = p
                    .containers
                    .iter()
                    .map(MetricsItem::used)
                    .fold((0.0, 0.0), |a, u| (a.0 + u.0, a.1 + u.1));
                (
                    (p.metadata.namespace.clone(), p.metadata.name.clone()),
                    used,
                )
            })
            .collect(),
    )
}

pub(crate) fn kube_node_metrics(context: &str) -> Option<NodeMetrics> {
    let raw = raw_metrics(context, "nodes")?;
    Some(
        raw.items
            .iter()
            .map(|n| (n.metadata.name.clone(), n.used()))
            .collect(),
    )
}

/// A status cell's tone, from its text: the first of several, by the column's own reading or the common one.
pub(crate) fn kube_cell_tone(c: &Column, text: &str) -> Option<&'static str> {
    let first = text.split(',').next().unwrap_or_default().trim();
    match c.tone {
        Some(tones) => tones.iter().find(|(k, _)| *k == first).map(|(_, v)| *v),
        None => kube_status_tone(first),
    }
}

// ---------------------------------------------------------------- Home: the whole stack's CPU and memory
/// A container's (or a pod's overhead's) resources: its requests and limits, by resource, as quantities.
#[derive(Clone, Debug, Default, Deserialize)]
struct Resources {
    #[serde(default)]
    requests: Option<BTreeMap<String, Quantity>>,
    #[serde(default)]
    limits: Option<BTreeMap<String, Quantity>>,
}

/// A Kubernetes quantity as kubectl writes it: a text ("250m", "64Mi") or a number.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum Quantity {
    Text(String),
    Number(serde_json::Number), // (not an f64: untagged, that loses a number with a fraction)
    // (anything else: no quantity)
    Other(serde::de::IgnoredAny),
}

impl Quantity {
    pub(crate) fn value(&self) -> Option<f64> {
        match self {
            Quantity::Text(t) => quantity(t),
            Quantity::Number(n) if n.as_f64() != Some(0.0) => quantity(&n.to_string()),
            _ => None,
        }
    }
}

/// [cpu request, cpu limit, memory request, memory limit], None where it says none.
type Asks = [Option<f64>; 4];

impl Resources {
    fn asks(&self) -> Asks {
        let q = |m: &Option<BTreeMap<String, Quantity>>, k: &str| m.as_ref()?.get(k)?.value();
        [
            q(&self.requests, "cpu"),
            q(&self.limits, "cpu"),
            q(&self.requests, "memory"),
            q(&self.limits, "memory"),
        ]
    }
}

/// A pod's containers as KUBE_SUMMARY_PODS has them: each one's resources (an init container's, whether it's a
/// sidecar: restartPolicy Always), and its overhead.
#[derive(Default)]
struct PodAsks {
    overhead: Resources,
    containers: Vec<Resources>,
    init: Vec<(bool, Resources)>,
}

impl PodAsks {
    /// What it asks of its node, as the scheduler reckons it.
    fn asks(&self) -> Asks {
        let running: Vec<Asks> = self.containers.iter().map(Resources::asks).collect();
        let init: Vec<(bool, Asks)> = self.init.iter().map(|(s, r)| (*s, r.asks())).collect();
        let overhead = Resources {
            requests: self.overhead.requests.clone(),
            limits: None,
        }
        .asks();
        let mut out = [None; 4];
        for (i, slot) in out.iter_mut().enumerate() {
            let extra = overhead[if i < 2 { 0 } else { 2 }];
            if running
                .iter()
                .chain(init.iter().map(|(_, a)| a))
                .all(|a| a[i].is_none())
            {
                *slot = if i == 0 || i == 2 { extra } else { None };
                continue;
            }
            let mut total: f64 = running.iter().map(|a| a[i].unwrap_or(0.0)).sum();
            let (mut sidecars, mut peak) = (0.0f64, 0.0f64);
            for (sidecar, a) in &init {
                let v = a[i].unwrap_or(0.0);
                if *sidecar {
                    total += v;
                    sidecars += v;
                    peak = peak.max(sidecars);
                } else {
                    peak = peak.max(v + sidecars);
                }
            }
            *slot = Some(total.max(peak) + extra.unwrap_or(0.0));
        }
        out
    }
}

/// A resources map kubectl's jsonpath wrote ("" or {} for none).
fn resources(text: &str) -> Resources {
    if text.trim().is_empty() {
        return Resources::default();
    }
    serde_json::from_str(text).unwrap_or_default()
}

/// A pod Home counts: namespace, name, node, what it asks.
pub(crate) type SummaryPod = (String, String, String, Asks);

/// KUBE_SUMMARY_PODS's lines as the pods they're of.
pub(crate) fn kube_summary_pods(text: &str) -> Vec<SummaryPod> {
    let mut pods: Vec<(String, String, String, PodAsks)> = Vec::new();
    for line in splitlines(text) {
        let (kind, rest) = line.split_once('\t').unwrap_or((line, ""));
        if kind == "pod" {
            let mut parts: Vec<String> = rest.splitn(4, '\t').map(str::to_owned).collect();
            parts.resize(4, String::new());
            // (its overhead: what the pod itself asks, as requests)
            let overhead: Option<BTreeMap<String, Quantity>> = Some(&parts[3])
                .filter(|t| !t.trim().is_empty())
                .and_then(|t| serde_json::from_str(t).ok());
            let pod = PodAsks {
                overhead: Resources {
                    requests: overhead,
                    limits: None,
                },
                ..Default::default()
            };
            pods.push((parts[0].clone(), parts[1].clone(), parts[2].clone(), pod));
        } else if (kind == "init" || kind == "container")
            && let Some(last) = pods.last_mut()
        {
            let (policy, text) = rest.split_once('\t').unwrap_or((rest, ""));
            let r = resources(text);
            if kind == "init" {
                last.3.init.push((policy == "Always", r));
            } else {
                last.3.containers.push(r);
            }
        }
    }
    pods.into_iter()
        .map(|(ns, name, node, p)| (ns, name, node, p.asks()))
        .collect()
}

/// The pods' CPU and memory in use, by (namespace, pod), or the nodes', by node: (cores, bytes).
pub(crate) type PodMetrics = HashMap<(Option<String>, Option<String>), (f64, f64)>;
pub(crate) type NodeMetrics = HashMap<Option<String>, (f64, f64)>;

/// What Home is made of: the pods that hold on to their node's CPU and memory, the nodes, the pods' use.
pub(crate) struct SummaryRead {
    pub pods: Vec<SummaryPod>,
    pub nodes: Option<Vec<(String, Option<f64>, Option<f64>)>>,
    pub metrics: Option<PodMetrics>,
}

const KUBE_SUMMARY_PODS: &str = r#"jsonpath={range .items[*]}{"pod\t"}{.metadata.namespace}{"\t"}{.metadata.name}{"\t"}{.spec.nodeName}{"\t"}{.spec.overhead}{"\n"}{range .spec.initContainers[*]}{"init\t"}{.restartPolicy}{"\t"}{.resources}{"\n"}{end}{range .spec.containers[*]}{"container\t\t"}{.resources}{"\n"}{end}{end}"#;

pub(crate) fn kube_summary_read(context: &str) -> Result<SummaryRead, KErr> {
    let pods = kube_summary_pods(&kube_get(
        context,
        &[
            "pods",
            "--all-namespaces",
            "--field-selector=status.phase!=Succeeded,status.phase!=Failed",
            "-o",
            KUBE_SUMMARY_PODS,
        ],
    )?);
    let nodes = kube_get(
        context,
        &["nodes", "-o", "custom-columns=NAME:.metadata.name,CPU:.status.allocatable.cpu,MEMORY:.status.allocatable.memory", "--no-headers"],
    )
    .ok()
    .map(|text| {
        splitlines(&text)
            .iter()
            .filter_map(|line| {
                let parts: Vec<&str> = line.split_whitespace().collect();
                (parts.len() == 3).then(|| (parts[0].to_string(), quantity(parts[1]), quantity(parts[2])))
            })
            .collect()
    });
    Ok(SummaryRead {
        pods,
        nodes,
        metrics: kube_pod_metrics(context),
    })
}

/// What a namespace's (or a node's, or all) pods add up to.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tally {
    pub cpu_requests: f64,
    /// None without metrics.
    pub cpu_used: Option<f64>,
    /// None where none says a limit.
    pub cpu_limits: Option<f64>,
    pub memory_requests: f64,
    pub memory_used: Option<f64>,
    pub memory_limits: Option<f64>,
    pub pods: i64,
}

impl Tally {
    fn blank(metrics: bool) -> Tally {
        let used = metrics.then_some(0.0);
        Tally {
            cpu_used: used,
            memory_used: used,
            ..Default::default()
        }
    }
}

pub(crate) struct Tallies {
    pub total: Tally,
    pub namespaces: Vec<(String, Tally)>,
    pub nodes: Vec<(String, Tally)>,
}

/// read's pods in namespaces (None: every one) added up by namespace and by node.
pub(crate) fn kube_tally(read: &SummaryRead, namespaces: Option<&[String]>) -> Tallies {
    let metrics = read.metrics.as_ref();
    let blank = || Tally::blank(metrics.is_some());
    let add = |into: &mut Tally, ns: &str, name: &str, a: &Asks| {
        let used = metrics.and_then(|m| m.get(&(Some(ns.to_string()), Some(name.to_string()))));
        let plus = |to: &mut Option<f64>, v: Option<f64>| {
            if let Some(v) = v {
                *to = Some(to.unwrap_or(0.0) + v);
            }
        };
        into.cpu_requests += a[0].unwrap_or(0.0);
        plus(&mut into.cpu_used, used.map(|u| u.0));
        plus(&mut into.cpu_limits, a[1]);
        into.memory_requests += a[2].unwrap_or(0.0);
        plus(&mut into.memory_used, used.map(|u| u.1));
        plus(&mut into.memory_limits, a[3]);
        into.pods += 1;
    };
    let mut total = blank();
    let (mut by_ns, mut by_node): (Vec<(String, Tally)>, Vec<(String, Tally)>) = (vec![], vec![]);
    fn slot<'a>(
        v: &'a mut Vec<(String, Tally)>,
        k: &str,
        blank: impl Fn() -> Tally,
    ) -> &'a mut Tally {
        let i = match v.iter().position(|(x, _)| x == k) {
            Some(i) => i,
            None => {
                v.push((k.to_string(), blank()));
                v.len() - 1
            }
        };
        &mut v[i].1
    }
    for (ns, name, node, a) in &read.pods {
        if namespaces.is_some_and(|n| !n.contains(ns)) {
            continue;
        }
        add(&mut total, ns, name, a);
        add(slot(&mut by_ns, ns, blank), ns, name, a);
        add(slot(&mut by_node, node, blank), ns, name, a);
    }
    Tallies {
        total,
        namespaces: by_ns,
        nodes: by_node,
    }
}

fn fmt_cores(n: Option<f64>) -> String {
    match n {
        None => "N/A".into(),
        Some(n) => format!("{n:.2}"),
    }
}

fn share(n: Option<f64>, of: Option<f64>) -> String {
    match (n, of.filter(|o| *o != 0.0)) {
        (Some(n), Some(of)) => format!("{}%", (100.0 * n / of).round_ties_even()),
        _ => String::new(),
    }
}

/// x to 2 places, ties to even.
fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

fn num(n: f64) -> serde_json::Number {
    crate::state::number(n)
}

fn kube_use(
    title: &str,
    requests: f64,
    used: Option<f64>,
    limits: Option<f64>,
    allocatable: Option<f64>,
    memory: bool,
) -> wire::KubeUse {
    let fmt = |v: Option<f64>| if memory { baude_units::iec(v) } else { fmt_cores(v) };
    let alloc = match allocatable {
        None => String::new(),
        Some(a) if memory => baude_units::iec(Some(a)),
        Some(a) => {
            let n = if a % 1.0 != 0.0 {
                json!(round2(a))
            } else {
                json!(a as i64)
            };
            say("kube.cores", &[("n", n)])
        }
    };
    wire::KubeUse {
        title: Some(title.to_owned()),
        requests: Some(num(requests)),
        used: Some(used.map(num)),
        limits: Some(limits.map(num)),
        allocatable: Some(allocatable.map(num)),
        cells: Some(vec![
            fmt(Some(requests)),
            fmt(used),
            if limits.is_none() {
                "–".to_string()
            } else {
                fmt(limits)
            },
            alloc,
        ]),
        shares: Some(vec![
            share(Some(requests), allocatable),
            share(used, allocatable),
            share(limits, allocatable),
        ]),
    }
}

pub(crate) const KUBE_SHARES_SHOWN: i64 = 10;

fn kcol(
    title: &str,
    kind: wire::KubeShareColumnKind,
    of: Option<[i64; 2]>,
) -> wire::KubeShareColumn {
    wire::KubeShareColumn {
        title: title.to_owned(),
        kind,
        of: of.map(|of| of.iter().map(|i| (*i).into()).collect()),
    }
}

fn pct(n: Option<f64>, of: Option<f64>) -> Option<f64> {
    Some(100.0 * n? / of.filter(|o| *o != 0.0)?)
}

fn fmt_cell(kind: wire::KubeShareColumnKind, n: Option<f64>, none: &str) -> String {
    use wire::KubeShareColumnKind as K;
    match (kind, n) {
        (K::Share, None) => "–".into(),
        (K::Share, Some(n)) => format!("{}%", n.round_ties_even()),
        (K::Count, n) => format!("{}", n.unwrap_or(0.0) as i64),
        (_, None) => none.into(),
        (K::Bytes, n) => baude_units::iec(n),
        (_, n) => fmt_cores(n),
    }
}

fn none_text(column: &wire::KubeShareColumn, metrics: bool) -> &'static str {
    use wire::KubeShareColumnKind as K;
    if !metrics && matches!(column.kind, K::Cores | K::Bytes) && column.title.ends_with(" used") {
        "N/A"
    } else {
        "–"
    }
}

/// Home's numbers (KubeSummary, its history aside).
pub(crate) fn kube_summary(read: &SummaryRead, namespaces: Option<&[String]>) -> wire::KubeSummary {
    use wire::KubeShareColumnKind as K;
    let tally = kube_tally(read, namespaces);
    let nodes = read.nodes.as_ref().filter(|n| !n.is_empty());
    let alloc_cpu = nodes.map(|ns| ns.iter().map(|n| n.1.unwrap_or(0.0)).sum::<f64>());
    let alloc_mem = nodes.map(|ns| ns.iter().map(|n| n.2.unwrap_or(0.0)).sum::<f64>());
    let metrics = read.metrics.is_some();
    let t = &tally.total;
    let ns_columns = vec![
        kcol("Namespace", K::Name, None),
        kcol("Pods", K::Count, None),
        kcol("CPU requested", K::Cores, None),
        kcol("CPU used", K::Cores, None),
        kcol("CPU limits", K::Cores, None),
        kcol("CPU % of requests", K::Share, Some([3, 2])),
        kcol("CPU % of limits", K::Share, Some([3, 4])),
        kcol("Memory requested", K::Bytes, None),
        kcol("Memory used", K::Bytes, None),
        kcol("Memory limits", K::Bytes, None),
        kcol("Memory % of requests", K::Share, Some([8, 7])),
        kcol("Memory % of limits", K::Share, Some([8, 9])),
    ];
    let node_columns = vec![
        kcol("Node", K::Name, None),
        kcol("Pods", K::Count, None),
        kcol("CPU requested", K::Cores, None),
        kcol("CPU used", K::Cores, None),
        kcol("CPU limits", K::Cores, None),
        kcol("CPU allocatable", K::Cores, None),
        kcol("Memory requested", K::Bytes, None),
        kcol("Memory used", K::Bytes, None),
        kcol("Memory limits", K::Bytes, None),
        kcol("Memory allocatable", K::Bytes, None),
    ];
    // (a row, and its numbers: what it's sorted by)
    let share_row =
        |name: &str, title: &str, numbers: Vec<Option<f64>>, columns: &[wire::KubeShareColumn]| {
            let mut keys = vec![Some(wire::KubeShareKeysItem::String(title.to_lowercase()))];
            keys.extend(numbers.iter().map(|n| n.map(|n| wire::KubeShareKeysItem::Number(num(n)))));
            let mut cells = vec![title.to_owned()];
            cells.extend(
                columns[1..]
                    .iter()
                    .zip(&numbers)
                    .map(|(c, n)| fmt_cell(c.kind, *n, none_text(c, metrics))),
            );
            let row = wire::KubeShare {
                name: Some(name.to_owned()),
                cells: Some(cells),
                keys: Some(keys),
            };
            (row, numbers, title.to_lowercase())
        };
    let ns_numbers = |v: &Tally| {
        let cpu_req = Some(v.cpu_requests).filter(|r| *r != 0.0);
        let mem_req = Some(v.memory_requests).filter(|r| *r != 0.0);
        vec![
            Some(v.pods as f64),
            Some(v.cpu_requests),
            v.cpu_used,
            v.cpu_limits,
            pct(v.cpu_used, cpu_req),
            pct(v.cpu_used, v.cpu_limits),
            Some(v.memory_requests),
            v.memory_used,
            v.memory_limits,
            pct(v.memory_used, mem_req),
            pct(v.memory_used, v.memory_limits),
        ]
    };
    // (the most CPU used first, then the most requested, then by name)
    let busiest = |mut rows: Vec<(wire::KubeShare, Vec<Option<f64>>, String)>| {
        let k = |(_, n, title): &(wire::KubeShare, Vec<Option<f64>>, String)| {
            (
                -n[2].unwrap_or(-1.0),
                -n[1].filter(|r| *r != 0.0).unwrap_or(0.0),
                title.clone(),
            )
        };
        rows.sort_by(|a, b| {
            let (x, y) = (k(a), k(b));
            x.0.total_cmp(&y.0)
                .then(x.1.total_cmp(&y.1))
                .then(x.2.cmp(&y.2))
        });
        rows.into_iter().map(|(r, ..)| r).collect::<Vec<_>>()
    };
    let ns_rows = tally
        .namespaces
        .iter()
        .map(|(ns, v)| share_row(ns, ns, ns_numbers(v), &ns_columns))
        .collect();
    let mut node_rows: Vec<(String, String, Option<f64>, Option<f64>)> = read
        .nodes
        .iter()
        .flatten()
        .map(|(n, cpu, mem)| (n.clone(), n.clone(), *cpu, *mem))
        .collect();
    if tally.nodes.iter().any(|(n, _)| n.is_empty()) {
        node_rows.push((String::new(), say("kube.unscheduled", &[]), None, None));
    }
    let empty = Tally::blank(metrics);
    let node_shares = node_rows
        .iter()
        .map(|(name, title, cpu, mem)| {
            let v = tally
                .nodes
                .iter()
                .find(|(n, _)| n == name)
                .map_or(&empty, |(_, v)| v);
            let numbers = vec![
                Some(v.pods as f64),
                Some(v.cpu_requests),
                v.cpu_used,
                v.cpu_limits,
                *cpu,
                Some(v.memory_requests),
                v.memory_used,
                v.memory_limits,
                *mem,
            ];
            share_row(name, title, numbers, &node_columns)
        })
        .collect();
    wire::KubeSummary {
        cpu: Some(kube_use(
            "CPU",
            t.cpu_requests,
            t.cpu_used,
            t.cpu_limits,
            alloc_cpu,
            false,
        )),
        memory: Some(kube_use(
            "Memory",
            t.memory_requests,
            t.memory_used,
            t.memory_limits,
            alloc_mem,
            true,
        )),
        metrics: Some(metrics),
        pods: Some(t.pods.into()),
        sorted_by: Some(3.into()),
        shown: Some(KUBE_SHARES_SHOWN.into()),
        namespace_columns: Some(ns_columns),
        namespaces: Some(busiest(ns_rows)),
        node_columns: Some(node_columns),
        nodes: Some(busiest(node_shares)),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_things() {
        assert_eq!(kube_resource("Ingress"), "ingresses");
        assert_eq!(kube_resource("NetworkPolicy"), "networkpolicies");
        assert_eq!(kube_resource("Gateway"), "gateways");
        assert_eq!(quantity("250m"), Some(0.25));
        assert_eq!(quantity("1Ki"), Some(1024.0));
        assert_eq!(baude_units::iec(Some(134217728.0)), "128.0MiB");
        let refs = kube_yaml_refs(
            "metadata:\n  name: a\n  namespace: shop\nspec:\n  nodeName: node-1\n",
            Some("shop"),
        );
        assert_eq!(
            refs[0],
            (
                2,
                13,
                4,
                ("Namespace".into(), "shop".into(), Some("shop".into()))
            )
        );
        assert_eq!(refs[1], (4, 12, 6, ("Node".into(), "node-1".into(), None)));
    }
}
