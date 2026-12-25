//! The Kubernetes view's pages: each kind its sidebar lists, and that kind's columns, each reading its own typed
//! object (objects.rs); a custom resource's columns are its definition's printer columns, each a JSONPath
//! (jsonpath.rs).

use std::sync::{Arc, LazyLock};

use baude_wire::types as wire;
use regex::Regex;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{
    jsonpath::Path,
    kubeconfig::kube_seconds_at,
    kubedata::{Mctx, quantity},
    objects::*,
    pod::Pod,
};
use crate::{
    given,
    jsonfields::{Said, said},
    lookupkube::fmt_age,
    wording::say,
};

// ---------------------------------------------------------------- columns and cells
/// What a cell sorts by (none: nothing, last).
pub(super) type Key = Option<wire::KubeRowKeysItem>;

/// An object's cell in a column.
pub(super) struct Cell {
    pub text: String,
    pub key: Key,
}

fn number(n: f64) -> Key {
    Some(wire::KubeRowKeysItem::Number(crate::state::number(n)))
}

fn whole(n: i64) -> Key {
    Some(wire::KubeRowKeysItem::Number(n.into()))
}

impl Cell {
    /// A text, sorted by itself whatever its case.
    fn text(text: impl Into<String>) -> Cell {
        let text = text.into();
        Cell { key: Some(wire::KubeRowKeysItem::String(text.to_lowercase())), text }
    }

    fn said(text: &Text) -> Cell {
        Cell::text(said(text))
    }

    /// A number, or blank and sorted before every number.
    fn count(n: Option<i64>) -> Cell {
        Cell { text: n.map(|n| n.to_string()).unwrap_or_default(), key: whole(n.unwrap_or(-1)) }
    }

    /// How long ago an RFC 3339 time was.
    fn age(at: &Text, now: f64) -> Cell {
        let ago = kube_seconds_at(Some(said(at)), now);
        Cell { text: fmt_age(ago), key: ago.and_then(number) }
    }

    /// Bytes as the object writes them, sorted by how many they are.
    fn size(written: &str) -> Cell {
        Cell { text: written.to_owned(), key: number(quantity(written).unwrap_or(0.0)) }
    }
}

/// A column's heading, and how a status in it reads.
#[derive(Clone, Debug)]
pub(crate) struct Column {
    pub title: String,
    pub kind: Option<&'static str>,
    /// A condition's tones (its status → ok, warn, bad); None: kube_status_tone.
    pub tone: Option<&'static [(&'static str, &'static str)]>,
    /// Whether it's the object's own age (a page has one).
    age: bool,
}

/// A column of a page that lists Ts.
struct Col<T> {
    column: Column,
    cell: Box<dyn Fn(&T, &Object, &Mctx) -> Cell + Send + Sync>,
}

/// A page's columns, and the cells of an object in them.
#[derive(Clone)]
pub(crate) struct Columns {
    pub list: Arc<[Column]>,
    cells: Arc<dyn Fn(&Object, &Mctx) -> Vec<Cell> + Send + Sync>,
}

impl Columns {
    fn of<T: DeserializeOwned + Default + 'static>(cols: Vec<Col<T>>) -> Columns {
        let (list, cells): (Vec<_>, Vec<_>) = cols.into_iter().map(|c| (c.column, c.cell)).unzip();
        Columns {
            list: list.into(),
            cells: Arc::new(move |o, ctx| {
                let it: T = o.read();
                cells.iter().map(|cell| cell(&it, o, ctx)).collect()
            }),
        }
    }

    pub(super) fn cells(&self, o: &Object, ctx: &Mctx) -> Vec<Cell> {
        (self.cells)(o, ctx)
    }
}

fn col<T>(
    title: &str,
    kind: Option<&'static str>,
    cell: impl Fn(&T, &Object, &Mctx) -> Cell + Send + Sync + 'static,
) -> Col<T> {
    Col { column: Column { title: title.into(), kind, tone: None, age: false }, cell: Box::new(cell) }
}

/// A column of plain text.
fn text<T>(title: &str, read: impl Fn(&T) -> String + Send + Sync + 'static) -> Col<T> {
    col(title, None, move |it, _, _| Cell::text(read(it)))
}

/// A column that shows a text field as it is.
fn field<T>(title: &str, read: impl Fn(&T) -> &Text + Send + Sync + 'static) -> Col<T> {
    col(title, None, move |it, _, _| Cell::said(read(it)))
}

fn count<T>(title: &str, read: impl Fn(&T) -> Whole + Send + Sync + 'static) -> Col<T> {
    col(title, None, move |it, _, _| Cell::count(*read(it)))
}

fn status<T>(title: &str, read: impl Fn(&T) -> String + Send + Sync + 'static) -> Col<T> {
    col(title, Some("status"), move |it, _, _| Cell::text(read(it)))
}

fn since<T>(title: &str, read: impl Fn(&T) -> &Text + Send + Sync + 'static) -> Col<T> {
    col(title, Some("age"), move |it, _, ctx| Cell::age(read(it), ctx.now))
}

fn name<T>() -> Col<T> {
    col("Name", Some("name"), |_, o, _| Cell::text(o.name()))
}

fn namespace<T>() -> Col<T> {
    col("Namespace", Some("namespace"), |_, o, _| Cell::text(o.namespace()))
}

fn age<T>() -> Col<T> {
    let mut age = col("Age", Some("age"), |_, o, ctx| Cell::age(&o.meta().creation_timestamp, ctx.now));
    age.column.age = true;
    age
}

/// A namespaced kind's columns: its name and namespace, then its own.
fn spaced<T>(rest: impl IntoIterator<Item = Col<T>>) -> Vec<Col<T>> {
    [name(), namespace()].into_iter().chain(rest).collect()
}

/// A cluster's own kind's columns: its name, then its own.
fn unspaced<T>(rest: impl IntoIterator<Item = Col<T>>) -> Vec<Col<T>> {
    std::iter::once(name()).chain(rest).collect()
}

/// A kind only its age is shown of, or one whose columns read the object itself.
#[derive(Default, Deserialize)]
struct Plain {}

// ---------------------------------------------------------------- what the cells say
fn joined<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    items.into_iter().collect::<Vec<_>>().join(", ")
}

fn yes_no(b: bool) -> String {
    say(if b { "common.yes" } else { "common.no" }, &[])
}

fn cores(used: Option<f64>) -> Cell {
    match used {
        Some(n) => Cell { text: format!("{n:.3}"), key: number(n) },
        None => Cell { text: "N/A".into(), key: whole(-1) },
    }
}

fn bytes(used: Option<f64>) -> Cell {
    Cell { text: baude_units::iec(used), key: used.map_or(whole(-1), number) }
}

fn pod_use(o: &Object, ctx: &Mctx) -> Option<(f64, f64)> {
    let of = |name: &str| Some(name.to_owned()).filter(|n| !n.is_empty());
    ctx.metrics.as_ref()?.get(&(of(o.namespace()), of(o.name()))).copied()
}

fn node_use(o: &Object, ctx: &Mctx) -> Option<(f64, f64)> {
    ctx.node_metrics.as_ref()?.get(&Some(o.name().to_owned())).copied()
}

fn is_true(c: &Condition) -> bool {
    said(&c.status) == "True"
}

fn true_conditions(conditions: &[Condition]) -> String {
    joined(conditions.iter().filter(|c| is_true(c)).map(|c| said(&c.kind)))
}

fn node_roles(o: &Object) -> String {
    let labels = &o.meta().labels;
    let roles = joined(labels.keys().filter_map(|k| k.strip_prefix("node-role.kubernetes.io/")));
    if roles.is_empty() { "<none>".into() } else { roles }
}

fn node_ready(n: &Node) -> String {
    let ready = n.status.conditions.iter().find(|c| said(&c.kind) == "Ready").is_some_and(is_true);
    let state = if ready { "Ready" } else { "NotReady" };
    format!("{state}{}", if n.spec.unschedulable.0 { ", SchedulingDisabled" } else { "" })
}

fn job_status(job: &Job) -> String {
    let ended = job.status.conditions.iter().filter(|c| is_true(c)).map(|c| said(&c.kind));
    match ended.into_iter().find(|t| matches!(*t, "Complete" | "Failed" | "Suspended")) {
        Some(ended) => ended.into(),
        None if job.status.active.0 => "Running".into(),
        None => "Pending".into(),
    }
}

/// How long a job ran, or has been running.
fn job_took(job: &Job, now: f64) -> Cell {
    let ago = |at: &Text| kube_seconds_at(Some(said(at)), now);
    let took = ago(&job.status.start_time).map(|start| start - ago(&job.status.completion_time).unwrap_or(0.0));
    Cell { text: fmt_age(took), key: number(took.unwrap_or(0.0)) }
}

fn protocol(p: &Port) -> &str {
    p.protocol.as_ref().map_or("TCP", |t| t.0.as_str())
}

fn digits(n: Whole) -> String {
    n.map(|n| n.to_string()).unwrap_or_default()
}

fn service_ports(ports: &[Port]) -> String {
    let port = |p: &Port| {
        let node = p.node_port.filter(|n| *n != 0).map(|n| format!(":{n}")).unwrap_or_default();
        format!("{}{node}/{}", digits(p.port), protocol(p))
    };
    ports.iter().map(port).collect::<Vec<_>>().join(", ")
}

/// Where a load balancer is reached: its addresses, or their names.
fn reached(balancer: &LoadBalancer) -> String {
    joined(balancer.ingress.iter().map(|x| Some(said(&x.ip)).filter(|ip| !ip.is_empty()).unwrap_or(said(&x.hostname))))
}

fn service_reached(s: &Service) -> String {
    let balancer = reached(&s.status.load_balancer);
    if balancer.is_empty() { s.spec.external_ips.join(", ") } else { balancer }
}

fn and_more(items: &[String]) -> String {
    if items.len() <= 6 {
        return items.join(", ");
    }
    say("kube.list_and_more", &[("list", json!(items[..6].join(", "))), ("n", json!(items.len() - 6))])
}

fn endpoints(e: &Endpoints) -> String {
    let mut out = Vec::new();
    for subset in e.subsets.iter() {
        for address in subset.addresses.iter() {
            let ip = said(&address.ip);
            if subset.ports.is_empty() {
                out.push(ip.to_owned());
            }
            out.extend(subset.ports.iter().map(|p| format!("{ip}:{}", digits(p.port))));
        }
    }
    and_more(&out)
}

fn ingress_rules(i: &Ingress) -> String {
    let or = |t: &Text, none: &str| t.as_ref().map_or(none.to_owned(), |t| t.0.clone());
    let mut out = Vec::new();
    for rule in i.spec.rules.iter() {
        for path in rule.http.paths.iter() {
            let service = &path.backend.service;
            let port = service.port.number.map_or(said(&service.port.name).to_owned(), |n| n.to_string());
            out.push(format!("{}{} → {}:{port}", or(&rule.host, "*"), or(&path.path, "/"), said(&service.name)));
        }
    }
    out.join(", ")
}

fn subjects(b: &RoleBinding) -> String {
    b.subjects.iter().map(|s| format!("{}/{}", said(&s.kind), said(&s.name))).collect::<Vec<_>>().join(", ")
}

fn config_keys(c: &ConfigMap) -> String {
    let mut keys: Vec<&str> = c.data.keys().chain(c.binary_data.keys()).map(String::as_str).collect();
    keys.sort_unstable();
    keys.join(", ")
}

fn pairs<'a>(texts: impl IntoIterator<Item = (&'a String, &'a Said)>) -> String {
    texts.into_iter().map(|(k, v)| format!("{k}={}", v.0)).collect::<Vec<_>>().join(", ")
}

/// The first of two texts that says something.
fn either<'a>(a: &'a Text, b: &'a Text) -> &'a str {
    Some(said(a)).filter(|a| !a.is_empty()).unwrap_or(said(b))
}

// ---------------------------------------------------------------- a custom resource's columns
/// A value as kubectl prints one in a column.
fn printed(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(x) if x.fract() == 0.0 && n.as_i64().is_none() && n.as_u64().is_none() => format!("{x:.0}"),
            _ => n.to_string(),
        },
        Value::Array(a) if a.iter().all(|x| !x.is_object() && !x.is_array()) => {
            a.iter().filter(|x| !x.is_null()).map(printed).collect::<Vec<_>>().join(", ")
        }
        _ => v.to_string(),
    }
}

fn printer_cell(values: &[&Value], kind: &str, now: f64) -> Cell {
    let all = || values.iter().map(|v| printed(v)).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
    match (kind, values.first()) {
        ("date", at) => {
            let ago = kube_seconds_at(at.and_then(|v| v.as_str()), now);
            Cell { text: at.map(|_| fmt_age(ago)).unwrap_or_default(), key: ago.and_then(number) }
        }
        ("integer" | "number", Some(v @ Value::Number(n))) => {
            Cell { text: printed(v), key: n.as_i64().map_or_else(|| n.as_f64().and_then(number), whole) }
        }
        ("integer" | "number", _) => Cell { text: all(), key: None },
        _ => Cell::text(all()),
    }
}

const MUST_HOLD: &[(&str, &str)] = &[("True", "ok"), ("False", "bad"), ("Unknown", "warn")];
const FAULT: &[(&str, &str)] = &[("True", "bad"), ("Unknown", "warn")];
const HOLD: &[(&str, &str)] = &[("True", "warn")];
const PLAIN: &[(&str, &str)] = &[("True", "ok"), ("Unknown", "warn")];

fn condition_tone(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind.to_lowercase().as_str() {
        "ready" | "available" | "synced" | "healthy" | "established" | "reconciled"
        | "accepted" | "programmed" | "resolvedrefs" | "valid" => MUST_HOLD,
        "degraded" | "failed" | "stalled" => FAULT,
        "paused" | "suspended" | "fallback" => HOLD,
        _ => PLAIN,
    }
}

/// A printer column's name in the view's words: ScaleTargetKind → Scale Target Kind, READY → Ready.
fn col_title(name: &str) -> String {
    let cased: Vec<char> = name
        .chars()
        .filter(|c| c.is_lowercase() || c.is_uppercase())
        .collect();
    let upper = !cased.is_empty() && cased.iter().all(|c| !c.is_lowercase());
    let name: String = if upper && name.chars().count() > 3 {
        let mut cs = name.chars();
        let first = cs
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default();
        first + &cs.as_str().to_lowercase()
    } else {
        name.to_string()
    };
    let c: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for i in 0..c.len() {
        if i > 0 {
            let (p, x) = (c[i - 1], c[i]);
            let next_lower = c.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if (p.is_ascii_lowercase() || p.is_ascii_digit()) && x.is_ascii_uppercase()
                || p.is_ascii_uppercase() && x.is_ascii_uppercase() && next_lower
            {
                out.push(' ');
            }
        }
        out.push(c[i]);
    }
    out
}

static CONDITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\.status\.conditions\[\?\(\s*@\.type\s*==\s*['"]([\w.-]+)['"]\s*\)\]\.status$"#)
        .unwrap()
});

/// One of a custom resource's printer columns (its definition's additionalPrinterColumns item, or one of Baude's own
/// for a kind it knows): its title, its type, the JSONPath its cells read, and its priority (above 0: not shown).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct PrinterColumn {
    #[serde(deserialize_with = "given::text")]
    pub name: Option<String>,
    #[serde(rename = "type", deserialize_with = "given::text")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "given::text")]
    pub json_path: Option<String>,
    #[serde(deserialize_with = "given::whole")]
    pub priority: Option<i64>,
}

impl PrinterColumn {
    /// Its JSONPath, trimmed ("" for none).
    fn path(&self) -> &str {
        self.json_path.as_deref().unwrap_or_default().trim()
    }
}

fn printer_col(p: &PrinterColumn) -> Col<Plain> {
    let kind = p.kind.clone().unwrap_or_else(|| "string".into());
    let path = Path::parse(p.path()).unwrap_or_default();
    let tone = CONDITION.captures(p.path()).map(|m| condition_tone(&m[1]));
    let named = p.name.as_deref().unwrap_or_default().to_lowercase();
    let is_status = tone.is_some()
        || kind == "string" && matches!(named.as_str(), "status" | "phase" | "state" | "health");
    let shown = match kind.as_str() {
        _ if is_status => Some("status"),
        "date" => Some("age"),
        _ => None,
    };
    let title = col_title(p.name.as_deref().unwrap_or(p.path()));
    let mut col = col(&title, shown, move |_, o: &Object, ctx| printer_cell(&path.find(o.raw()), &kind, ctx.now));
    col.column.tone = tone;
    col
}

/// A custom resource's columns from its definition's printer columns, as kubectl get prints them by default.
pub(crate) fn printer_columns(namespaced: bool, printer: &[PrinterColumn]) -> Columns {
    const CREATED: &str = ".metadata.creationTimestamp";
    let mut cols = if namespaced { spaced([]) } else { unspaced([]) };
    for p in printer.iter().filter(|p| p.priority.unwrap_or(0) <= 0) {
        match p.path() {
            ".metadata.name" | ".metadata.namespace" => {}
            CREATED if cols.iter().any(|c| c.column.age) => {}
            CREATED => cols.push(age()),
            _ => cols.push(printer_col(p)),
        }
    }
    if !cols.iter().any(|c| c.column.age) {
        cols.push(age());
    }
    Columns::of(cols)
}

/// The printer columns a definition declares for a version; else its storage version's, if served.
pub(super) fn crd_printer(crd: &Definition, version: &str) -> Vec<PrinterColumn> {
    let served: Vec<_> = crd.spec.versions.iter().filter(|v| v.served.0).collect();
    let chosen = served
        .iter()
        .find(|v| !version.is_empty() && said(&v.name) == version)
        .or_else(|| served.iter().find(|v| v.storage.0))
        .or(served.first());
    chosen
        .and_then(|v| v.additional_printer_columns.as_ref())
        .unwrap_or(&crd.spec.additional_printer_columns)
        .to_vec()
}

// ---------------------------------------------------------------- pages
/// A kind the sidebar lists.
pub(crate) struct Page {
    pub title: String,
    pub resource: String,
    pub namespaced: bool,
    pub columns: Columns,
    pub api: String,
    pub source: &'static str,
    pub crd: Option<String>,
    pub known: bool,
}

/// A page kubectl lists. (api: the resource with its API's group, where it has one.)
fn page<T: DeserializeOwned + Default + 'static>(
    title: &str,
    resource: &str,
    namespaced: bool,
    columns: Vec<Col<T>>,
    api: &str,
) -> Page {
    Page {
        title: title.into(),
        resource: resource.into(),
        namespaced,
        columns: Columns::of(columns),
        api: if api.is_empty() { resource } else { api }.into(),
        source: "kubectl",
        crd: None,
        known: false,
    }
}

fn crd_page(title: &str, crd: &str, namespaced: bool, printer: Vec<PrinterColumn>, known: bool) -> Page {
    Page {
        title: title.into(),
        resource: crd.into(),
        namespaced,
        columns: printer_columns(namespaced, &printer),
        api: crd.into(),
        source: "kubectl",
        crd: Some(crd.into()),
        known,
    }
}

/// The page for a custom resource's objects (from its definition).
pub(super) fn custom_page(crd: &Definition) -> Page {
    let spec = &crd.spec;
    let plural = said(&spec.names.plural);
    let title = [said(&spec.names.kind), plural, "?"].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
    let resource = format!("{plural}.{}", said(&spec.group));
    crd_page(title, &resource, said(&spec.scope) == "Namespaced", crd_printer(crd, ""), false)
}

impl Page {
    /// Whether it's the page of the cluster's pods.
    pub(crate) fn is_pods(&self) -> bool {
        self.crd.is_none() && self.resource == "pods" && self.source == "kubectl"
    }
}

fn kp(name: &str, path: &str, kind: &str, priority: i64) -> PrinterColumn {
    PrinterColumn {
        name: Some(name.to_owned()).filter(|n| !n.is_empty()),
        kind: Some(kind.to_owned()).filter(|k| !k.is_empty()),
        json_path: Some(path.to_owned()).filter(|p| !p.is_empty()),
        priority: Some(priority),
    }
}

fn kp_s(name: &str, path: &str) -> PrinterColumn {
    kp(name, path, "string", 0)
}

fn kp_condition(kind: &str, field: &str) -> String {
    format!(".status.conditions[?(@.type==\"{kind}\")].{field}")
}

fn kp_age() -> PrinterColumn {
    kp("Age", ".metadata.creationTimestamp", "date", 0)
}

fn keda_scaled_object() -> Vec<PrinterColumn> {
    vec![
        kp_s("ScaleTargetKind", ".status.scaleTargetKind"),
        kp_s("ScaleTargetName", ".spec.scaleTargetRef.name"),
        kp("Min", ".spec.minReplicaCount", "integer", 0),
        kp("Max", ".spec.maxReplicaCount", "integer", 0),
        kp_s("Triggers", ".spec.triggers[*].type"),
        kp_s("Authentication", ".spec.triggers[*].authenticationRef.name"),
        kp_s("Ready", &kp_condition("Ready", "status")),
        kp_s("Active", &kp_condition("Active", "status")),
        kp_s("Fallback", &kp_condition("Fallback", "status")),
        kp_s("Paused", &kp_condition("Paused", "status")),
        kp_age(),
    ]
}

fn keda_scaled_job() -> Vec<PrinterColumn> {
    vec![
        kp("Min", ".spec.minReplicaCount", "integer", 0),
        kp("Max", ".spec.maxReplicaCount", "integer", 0),
        kp_s("Triggers", ".spec.triggers[*].type"),
        kp_s("Authentication", ".spec.triggers[*].authenticationRef.name"),
        kp_s("Ready", &kp_condition("Ready", "status")),
        kp_s("Active", &kp_condition("Active", "status")),
        kp_s("Paused", &kp_condition("Paused", "status")),
        kp_age(),
    ]
}

fn keda_trigger_auth() -> Vec<PrinterColumn> {
    vec![
        kp_s("PodIdentity", ".spec.podIdentity.provider"),
        kp_s("Secret", ".spec.secretTargetRef[*].name"),
        kp_s("Env", ".spec.env[*].name"),
        kp_s("VaultAddress", ".spec.hashiCorpVault.address"),
        kp("ScaledObjects", ".status.scaledobjects", "string", 1),
        kp("ScaledJobs", ".status.scaledjobs", "string", 1),
    ]
}

fn cert_manager_certificate() -> Vec<PrinterColumn> {
    vec![
        kp_s("Ready", &kp_condition("Ready", "status")),
        kp_s("Secret", ".spec.secretName"),
        kp("Issuer", ".spec.issuerRef.name", "string", 1),
        kp("Status", &kp_condition("Ready", "message"), "string", 1),
        kp_age(),
    ]
}

fn cert_manager_issuer() -> Vec<PrinterColumn> {
    vec![
        kp_s("Ready", &kp_condition("Ready", "status")),
        kp("Status", &kp_condition("Ready", "message"), "string", 1),
        kp_age(),
    ]
}

/// Each category and its pages, as Freelens' sidebar has them.
pub(crate) static KUBE_SECTIONS: LazyLock<Vec<(&'static str, Vec<Arc<Page>>)>> = LazyLock::new(|| {
    let shared = |pages: Vec<Page>| pages.into_iter().map(Arc::new).collect();
    sections().into_iter().map(|(title, pages)| (title, shared(pages))).collect()
});

/// A page by its resource.
pub(crate) fn page_of(resource: &str) -> Option<Arc<Page>> {
    KUBE_SECTIONS.iter().flat_map(|(_, pages)| pages).rfind(|p| p.resource == resource).cloned()
}

/// Each category's icon.
pub(crate) fn section_icon(title: &str) -> &'static str {
    match title {
        "Home" => "baude-kube-home-symbolic",
        "Nodes" => "baude-kube-nodes-symbolic",
        "Workloads" => "baude-kube-workloads-symbolic",
        "Config" => "baude-kube-config-symbolic",
        "Network" => "baude-kube-network-symbolic",
        "Storage" => "baude-kube-storage-symbolic",
        "Namespaces" => "baude-kube-namespaces-symbolic",
        "Events" => "baude-kube-events-symbolic",
        "Helm" => "baude-kube-helm-symbolic",
        "User Management" => "baude-kube-users-symbolic",
        "Custom Resources" => "baude-kube-crds-symbolic",
        "KEDA" => "baude-kube-scaling-symbolic",
        "Certificates" => "baude-kube-certificates-symbolic",
        "Monitoring" => "baude-kube-monitoring-symbolic",
        _ => "",
    }
}

fn sections() -> Vec<(&'static str, Vec<Page>)> {
    vec![
        ("Home", vec![Page { source: "summary", ..page::<Plain>("Home", "home", true, vec![], "") }]),
        ("Nodes", vec![nodes()]),
        ("Workloads", workloads()),
        ("Config", config()),
        ("KEDA", keda()),
        ("Network", network()),
        ("Storage", storage()),
        ("Namespaces", vec![namespaces()]),
        ("Events", vec![events()]),
        ("Helm", vec![releases()]),
        ("User Management", users()),
        ("Certificates", certificates()),
        ("Monitoring", monitoring()),
        ("Custom Resources", vec![definitions()]),
    ]
}

fn nodes() -> Page {
    let columns = unspaced([
        col("CPU", None, |_: &Node, o, ctx| cores(node_use(o, ctx).map(|u| u.0))),
        col("Memory", None, |_: &Node, o, ctx| bytes(node_use(o, ctx).map(|u| u.1))),
        col("Roles", None, |_: &Node, o, _| Cell::text(node_roles(o))),
        field("Version", |n: &Node| &n.status.node_info.kubelet_version),
        text("Internal IP", |n: &Node| {
            let inside = n.status.addresses.iter().find(|a| said(&a.kind) == "InternalIP");
            inside.map_or("", |a| said(&a.address)).to_owned()
        }),
        age(),
        status("Conditions", node_ready),
    ]);
    page("Nodes", "nodes", false, columns, "")
}

fn pods() -> Page {
    let columns = spaced([
        col("Containers", Some("containers"), |p: &Pod, _, _| {
            let (ready, all) = p.ready();
            let key = wire::KubeRowKeysItem::Array(vec![ready.into(), all.into()]);
            Cell { text: format!("{ready}/{all}"), key: Some(key) }
        }),
        col("CPU", None, |_, o, ctx| cores(pod_use(o, ctx).map(|u| u.0))),
        col("Memory", None, |_, o, ctx| bytes(pod_use(o, ctx).map(|u| u.1))),
        col("Restarts", None, |p: &Pod, _, _| Cell::count(Some(p.restarts()))),
        col("Controlled By", Some("owner"), |_, o, _| {
            Cell::text(o.controller().map(|(kind, name)| format!("{kind}/{name}")).unwrap_or_default())
        }),
        field("Node", Pod::node),
        age(),
        status("Status", Pod::status_said),
    ]);
    page("Pods", "pods", true, columns, "")
}

/// How many are ready of those it should have.
fn ready_col() -> Col<Workload> {
    col("Ready", None, |w: &Workload, _, _| {
        let ready = w.status.ready_replicas.unwrap_or(0);
        Cell { text: format!("{ready}/{}", w.spec.replicas.unwrap_or(0)), key: whole(ready) }
    })
}

fn replicas() -> Vec<Col<Workload>> {
    spaced([
        count("Desired", |w: &Workload| w.spec.replicas),
        count("Current", |w: &Workload| w.status.replicas),
        count("Ready", |w: &Workload| w.status.ready_replicas),
        age(),
    ])
}

fn workloads() -> Vec<Page> {
    let deployments = spaced([
        ready_col(),
        count("Desired", |w: &Workload| w.spec.replicas),
        count("Updated", |w: &Workload| w.status.updated_replicas),
        count("Available", |w: &Workload| w.status.available_replicas),
        age(),
        status("Conditions", |w: &Workload| true_conditions(&w.status.conditions)),
    ]);
    let daemon_sets = spaced([
        count("Desired", |d: &DaemonSet| d.status.desired_number_scheduled),
        count("Current", |d: &DaemonSet| d.status.current_number_scheduled),
        count("Ready", |d: &DaemonSet| d.status.number_ready),
        count("Updated", |d: &DaemonSet| d.status.updated_number_scheduled),
        count("Available", |d: &DaemonSet| d.status.number_available),
        text("Node Selector", |d: &DaemonSet| pairs(d.spec.template.spec.node_selector.iter())),
        age(),
    ]);
    let stateful_sets = spaced([ready_col(), count("Desired", |w: &Workload| w.spec.replicas), age()]);
    let jobs = spaced([
        status("Status", job_status),
        count("Succeeded", |j: &Job| j.status.succeeded),
        count("Completions", |j: &Job| j.spec.completions),
        count("Parallelism", |j: &Job| j.spec.parallelism),
        col("Duration", None, |j, _, ctx| job_took(j, ctx.now)),
        age(),
    ]);
    let cron_jobs = spaced([
        field("Schedule", |c: &CronJob| &c.spec.schedule),
        field("Timezone", |c: &CronJob| &c.spec.time_zone),
        text("Suspended", |c: &CronJob| yes_no(c.spec.suspend.0)),
        count("Active", |c: &CronJob| given::Lenient(Some(c.status.active.len() as i64))),
        since("Last schedule", |c: &CronJob| &c.status.last_schedule_time),
        age(),
    ]);
    let rollouts = vec![
        kp("Desired", ".spec.replicas", "integer", 0),
        kp("Current", ".status.replicas", "integer", 0),
        kp("Up-to-date", ".status.updatedReplicas", "integer", 0),
        kp("Available", ".status.availableReplicas", "integer", 0),
        kp_age(),
    ];
    vec![
        pods(),
        page("Deployments", "deployments", true, deployments, "deployments.apps"),
        page("DaemonSets", "daemonsets", true, daemon_sets, "daemonsets.apps"),
        page("StatefulSets", "statefulsets", true, stateful_sets, "statefulsets.apps"),
        page("ReplicaSets", "replicasets", true, replicas(), "replicasets.apps"),
        page("Replication Controllers", "replicationcontrollers", true, replicas(), ""),
        page("Jobs", "jobs", true, jobs, "jobs.batch"),
        page("CronJobs", "cronjobs", true, cron_jobs, "cronjobs.batch"),
        crd_page("Rollouts", "rollouts.argoproj.io", true, rollouts, true),
    ]
}

fn webhooks() -> Vec<Col<WebhookConfiguration>> {
    unspaced([count("Webhooks", |w: &WebhookConfiguration| given::Lenient(Some(w.webhooks.len() as i64))), age()])
}

fn config() -> Vec<Page> {
    let secrets = spaced([text("Keys", |s: &Secret| s.keys.join(", ")), field("Type", |s: &Secret| &s.kind), age()]);
    let autoscalers = spaced([
        count("Min Pods", |a: &Autoscaler| a.spec.min_replicas),
        count("Max Pods", |a: &Autoscaler| a.spec.max_replicas),
        count("Replicas", |a: &Autoscaler| a.status.current_replicas),
        age(),
    ]);
    let budgets = spaced([
        field("Min Available", |b: &DisruptionBudget| &b.spec.min_available),
        field("Max Unavailable", |b: &DisruptionBudget| &b.spec.max_unavailable),
        count("Current Healthy", |b: &DisruptionBudget| b.status.current_healthy),
        count("Desired Healthy", |b: &DisruptionBudget| b.status.desired_healthy),
        age(),
    ]);
    let priorities = unspaced([
        count("Value", |p: &PriorityClass| p.value),
        text("Global Default", |p: &PriorityClass| if p.global_default.0 { "True" } else { "False" }.into()),
        age(),
    ]);
    let leases = spaced([field("Holder", |l: &Lease| &l.spec.holder_identity), age()]);
    vec![
        page("ConfigMaps", "configmaps", true, spaced([text("Keys", config_keys), age()]), ""),
        Page { source: "secrets", ..page("Secrets", "secrets", true, secrets, "") },
        page("Resource Quotas", "resourcequotas", true, spaced([age::<Plain>()]), ""),
        page("Limit Ranges", "limitranges", true, spaced([age::<Plain>()]), ""),
        page(
            "Horizontal Pod Autoscalers",
            "horizontalpodautoscalers",
            true,
            autoscalers,
            "horizontalpodautoscalers.autoscaling",
        ),
        page(
            "Vertical Pod Autoscalers",
            "verticalpodautoscalers",
            true,
            spaced([age::<Plain>()]),
            "verticalpodautoscalers.autoscaling.k8s.io",
        ),
        page("Pod Disruption Budgets", "poddisruptionbudgets", true, budgets, "poddisruptionbudgets.policy"),
        page("Priority Classes", "priorityclasses", false, priorities, "priorityclasses.scheduling.k8s.io"),
        page(
            "Runtime Classes",
            "runtimeclasses",
            false,
            unspaced([field("Handler", |r: &RuntimeClass| &r.handler), age()]),
            "runtimeclasses.node.k8s.io",
        ),
        page("Leases", "leases", true, leases, "leases.coordination.k8s.io"),
        page(
            "Mutating Webhook Configurations",
            "mutatingwebhookconfigurations",
            false,
            webhooks(),
            "mutatingwebhookconfigurations.admissionregistration.k8s.io",
        ),
        page(
            "Validating Webhook Configurations",
            "validatingwebhookconfigurations",
            false,
            webhooks(),
            "validatingwebhookconfigurations.admissionregistration.k8s.io",
        ),
        page(
            "Validating Admission Policies",
            "validatingadmissionpolicies",
            false,
            unspaced([age::<Plain>()]),
            "validatingadmissionpolicies.admissionregistration.k8s.io",
        ),
        page(
            "Validating Admission Policy Bindings",
            "validatingadmissionpolicybindings",
            false,
            unspaced([age::<Plain>()]),
            "validatingadmissionpolicybindings.admissionregistration.k8s.io",
        ),
    ]
}

fn keda() -> Vec<Page> {
    vec![
        crd_page("Scaled Objects", "scaledobjects.keda.sh", true, keda_scaled_object(), true),
        crd_page("Scaled Jobs", "scaledjobs.keda.sh", true, keda_scaled_job(), true),
        crd_page("Trigger Authentications", "triggerauthentications.keda.sh", true, keda_trigger_auth(), true),
        crd_page(
            "Cluster Trigger Authentications",
            "clustertriggerauthentications.keda.sh",
            false,
            keda_trigger_auth(),
            true,
        ),
    ]
}

fn network() -> Vec<Page> {
    let services = spaced([
        field("Type", |s: &Service| &s.spec.kind),
        field("Cluster IP", |s: &Service| &s.spec.cluster_ip),
        text("External IP", service_reached),
        text("Ports", |s: &Service| service_ports(&s.spec.ports)),
        age(),
        status("Status", |s: &Service| {
            let waits = said(&s.spec.kind) == "LoadBalancer" && service_reached(s).is_empty();
            if waits { "Pending" } else { "Active" }.into()
        }),
    ]);
    let slices = spaced([
        field("Address Type", |e: &EndpointSlice| &e.address_type),
        text("Ports", |e: &EndpointSlice| {
            let ports = e.ports.iter().map(|p| format!("{}/{}", digits(p.port), protocol(p)));
            ports.collect::<Vec<_>>().join(", ")
        }),
        text("Endpoints", |e: &EndpointSlice| and_more(&e.endpoints.iter().flat_map(|e| e.addresses.to_vec()).collect::<Vec<_>>())),
        age(),
    ]);
    let ingresses = spaced([
        text("LoadBalancers", |i: &Ingress| reached(&i.status.load_balancer)),
        text("Rules", ingress_rules),
        age(),
    ]);
    let classes = unspaced([field("Controller", |c: &IngressClass| &c.spec.controller), age()]);
    let policies = spaced([text("Policy Types", |p: &NetworkPolicy| p.spec.policy_types.join(", ")), age()]);
    let ingress_routes = vec![
        kp_s("Entry Points", ".spec.entryPoints"),
        kp_s("Match", ".spec.routes[*].match"),
        kp_s("Services", ".spec.routes[*].services[*].name"),
    ];
    let virtual_services = vec![kp_s("Gateways", ".spec.gateways"), kp_s("Hosts", ".spec.hosts"), kp_age()];
    vec![
        page("Services", "services", true, services, ""),
        page("Endpoints", "endpoints", true, spaced([text("Endpoints", endpoints), age()]), ""),
        page("Endpoint Slices", "endpointslices", true, slices, "endpointslices.discovery.k8s.io"),
        page("Ingresses", "ingresses", true, ingresses, "ingresses.networking.k8s.io"),
        page("Ingress Classes", "ingressclasses", false, classes, "ingressclasses.networking.k8s.io"),
        page("Network Policies", "networkpolicies", true, policies, "networkpolicies.networking.k8s.io"),
        crd_page(
            "HTTP Routes",
            "httproutes.gateway.networking.k8s.io",
            true,
            vec![kp_s("Hostnames", ".spec.hostnames"), kp_age()],
            true,
        ),
        crd_page("Ingress Routes", "ingressroutes.traefik.io", true, ingress_routes, true),
        crd_page("Virtual Services", "virtualservices.networking.istio.io", true, virtual_services, true),
    ]
}

fn storage() -> Vec<Page> {
    let claims = spaced([
        field("Storage class", |c: &VolumeClaim| &c.spec.storage_class_name),
        // (what it has, else what it asks for)
        col("Size", None, |c: &VolumeClaim, _, _| {
            Cell::size(either(&c.status.capacity.storage, &c.spec.resources.requests.storage))
        }),
        age(),
        status("Status", |c: &VolumeClaim| said(&c.status.phase).to_owned()),
    ]);
    let volumes = unspaced([
        field("Storage Class", |v: &Volume| &v.spec.storage_class_name),
        col("Capacity", None, |v: &Volume, _, _| Cell::size(said(&v.spec.capacity.storage))),
        text("Claim", |v: &Volume| {
            let claim = &v.spec.claim_ref;
            let parts = [said(&claim.namespace), said(&claim.name)];
            parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/")
        }),
        age(),
        status("Status", |v: &Volume| said(&v.status.phase).to_owned()),
    ]);
    let classes = unspaced([
        field("Provisioner", |c: &StorageClass| &c.provisioner),
        field("Reclaim Policy", |c: &StorageClass| &c.reclaim_policy),
        col("Default", None, |_: &StorageClass, o, _| {
            let default = o.annotation("storageclass.kubernetes.io/is-default-class") == "true";
            Cell::text(if default { say("common.yes", &[]) } else { String::new() })
        }),
        age(),
    ]);
    vec![
        page("Persistent Volume Claims", "persistentvolumeclaims", true, claims, ""),
        page("Persistent Volumes", "persistentvolumes", false, volumes, ""),
        page("Storage Classes", "storageclasses", false, classes, "storageclasses.storage.k8s.io"),
    ]
}

fn namespaces() -> Page {
    let columns = unspaced([
        col("Labels", None, |_: &Namespace, o, _| {
            let labels = &o.meta().labels;
            Cell::text(pairs(labels.iter().filter(|(k, _)| !k.starts_with("kubernetes.io/metadata"))))
        }),
        age(),
        status("Status", |n: &Namespace| said(&n.status.phase).to_owned()),
    ]);
    page("Namespaces", "namespaces", false, columns, "")
}

fn events() -> Page {
    let columns = vec![
        status("Type", |e: &Event| said(&e.kind).to_owned()),
        field("Message", |e: &Event| &e.message),
        namespace(),
        text("Involved Object", |e: &Event| format!("{}/{}", said(&e.involved_object.kind), said(&e.involved_object.name))),
        text("Source", |e: &Event| either(&e.source.component, &e.reporting_component).to_owned()),
        count("Count", |e: &Event| e.count),
        age(),
        since("Last Seen", |e: &Event| if said(&e.last_timestamp).is_empty() { &e.event_time } else { &e.last_timestamp }),
    ];
    page("Events", "events", true, columns, "")
}

fn releases() -> Page {
    let columns = spaced([
        field("Chart", |r: &Release| &r.chart),
        col("Revision", None, |r: &Release, _, _| {
            let written = said(&r.revision);
            Cell { text: written.into(), key: whole(written.trim().parse().unwrap_or(0)) }
        }),
        field("App Version", |r: &Release| &r.app_version),
        status("Status", |r: &Release| said(&r.status).to_owned()),
        // (to the second, without the zone Helm adds)
        text("Updated", |r: &Release| said(&r.updated).chars().take(19).collect()),
    ]);
    Page { source: "helm", ..page("Releases", "releases", true, columns, "") }
}

fn users() -> Vec<Page> {
    let api = |resource: &str| format!("{resource}.rbac.authorization.k8s.io");
    let bound = || text("Bindings", subjects);
    vec![
        page("Service Accounts", "serviceaccounts", true, spaced([age::<Plain>()]), ""),
        page("Cluster Roles", "clusterroles", false, unspaced([age::<Plain>()]), &api("clusterroles")),
        page("Roles", "roles", true, spaced([age::<Plain>()]), &api("roles")),
        page(
            "Cluster Role Bindings",
            "clusterrolebindings",
            false,
            unspaced([bound(), age()]),
            &api("clusterrolebindings"),
        ),
        page("Role Bindings", "rolebindings", true, spaced([bound(), age()]), &api("rolebindings")),
    ]
}

fn certificates() -> Vec<Page> {
    vec![
        crd_page("Certificates", "certificates.cert-manager.io", true, cert_manager_certificate(), true),
        crd_page("Issuers", "issuers.cert-manager.io", true, cert_manager_issuer(), true),
        crd_page("Cluster Issuers", "clusterissuers.cert-manager.io", false, cert_manager_issuer(), true),
    ]
}

fn monitoring() -> Vec<Page> {
    let monitor = |ports: &str| vec![kp_s("Ports", ports), kp_s("Job Label", ".spec.jobLabel")];
    vec![
        crd_page(
            "Service Monitors",
            "servicemonitors.monitoring.coreos.com",
            true,
            monitor(".spec.endpoints[*].port"),
            true,
        ),
        crd_page(
            "Pod Monitors",
            "podmonitors.monitoring.coreos.com",
            true,
            monitor(".spec.podMetricsEndpoints[*].port"),
            true,
        ),
        crd_page(
            "Prometheus Rules",
            "prometheusrules.monitoring.coreos.com",
            true,
            vec![kp_s("Groups", ".spec.groups[*].name")],
            true,
        ),
    ]
}

fn definitions() -> Page {
    let columns = vec![
        col("Resource", Some("name"), |d: &Definition, _, _| Cell::said(&d.spec.names.kind)),
        field("Group", |d: &Definition| &d.spec.group),
        text("Version", |d: &Definition| {
            let stored = d.spec.versions.iter().find(|v| v.storage.0);
            stored.map_or("", |v| said(&v.name)).to_owned()
        }),
        field("Scope", |d: &Definition| &d.spec.scope),
        age(),
    ];
    page(
        "Definitions",
        "customresourcedefinitions",
        false,
        columns,
        "customresourcedefinitions.apiextensions.k8s.io",
    )
}
