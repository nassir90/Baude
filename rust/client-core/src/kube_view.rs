//! ☰ → Kubernetes with no toolkit: its asks of the host (the kube and kube_follow ops: contexts,
//! connect, list, yaml, owner, delete; contexts, watch and logs followed), a pod's row as the frame shows it, the
//! namespaces shown in a few words, the context it opens on, deleting a pod asked first, a shell's command.

use crate::{
    copy::say,
    resources::{Row, SortKey},
    wire::types::{Kube, KubeContext, KubeFollow, KubeFollowOp, KubeFollowWhat, KubeOp, KubePage, KubeRow, KubeRowKeysItem, KubeWhat},
};

/// A cluster: its context's name and its server (a context deleted and made again under the name is another).
pub type Key = (String, String);

pub fn key_of(c: &KubeContext) -> Key {
    (c.name.clone(), c.server.clone().unwrap_or_default())
}

fn kube(what: KubeWhat) -> Kube {
    Kube {
        op: KubeOp::Value,
        req: None,
        trace: None,
        what: Some(what),
        context: None,
        server: None,
        page: None,
        crd: None,
        selector: None,
        namespaces: None,
        since: None,
        fresh: None,
        namespace: None,
        name: None,
        kind: None,
        force: None,
        manifest: None,
        container: None,
        previous: None,
        tail: None,
        command: None,
        timeout: None,
    }
}

fn on(what: KubeWhat, context: &str, server: &str) -> Kube {
    Kube { context: Some(context.into()), server: Some(server.into()), ..kube(what) }
}

/// How the host knows a page: by its resource, a custom resource's by its definition.
pub fn page_ref(page: &KubePage) -> (Option<String>, Option<String>) {
    match page.crd.clone().flatten().filter(|c| !c.is_empty()) {
        Some(crd) => (None, Some(crd)),
        None => (Some(page.resource.clone()), None),
    }
}

pub fn contexts() -> Kube {
    kube(KubeWhat::Contexts)
}

/// A context's sidebar (each kind, served or not), namespaces and how many nodes.
pub fn connect(context: &str, server: &str) -> Kube {
    on(KubeWhat::Connect, context, server)
}

pub fn list(context: &str, server: &str, page: &KubePage) -> Kube {
    let (p, crd) = page_ref(page);
    Kube { page: p, crd, ..on(KubeWhat::List, context, server) }
}

pub fn yaml(context: &str, server: &str, page: &KubePage, namespace: &str, name: &str) -> Kube {
    let (p, crd) = page_ref(page);
    Kube {
        page: p,
        crd,
        namespace: (!namespace.is_empty()).then(|| namespace.into()),
        name: Some(name.into()),
        ..on(KubeWhat::Yaml, context, server)
    }
}

/// Home's totals for the namespaces shown (None: all), the history samples after since, read now if fresh.
pub fn summary(context: &str, server: &str, namespaces: Option<Vec<String>>, since: Option<f64>, fresh: bool) -> Kube {
    Kube {
        namespaces,
        since: since.and_then(serde_json::Number::from_f64),
        fresh: fresh.then_some(true),
        ..on(KubeWhat::Summary, context, server)
    }
}

/// What controls it, climbed up from a ReplicaSet or a Job.
pub fn owner(context: &str, server: &str, kind: &str, name: &str, namespace: &str) -> Kube {
    Kube {
        kind: Some(kind.into()),
        name: Some(name.into()),
        namespace: (!namespace.is_empty()).then(|| namespace.into()),
        ..on(KubeWhat::Owner, context, server)
    }
}

pub fn delete(context: &str, server: &str, namespace: &str, name: &str, force: bool) -> Kube {
    Kube {
        namespace: Some(namespace.into()),
        name: Some(name.into()),
        force: Some(force),
        ..on(KubeWhat::Delete, context, server)
    }
}

fn follow(what: KubeFollowWhat) -> KubeFollow {
    KubeFollow {
        op: KubeFollowOp::Value,
        req: None,
        trace: None,
        what: Some(what),
        context: None,
        server: None,
        page: None,
        crd: None,
        namespace: None,
        pod: None,
        container: None,
        previous: None,
    }
}

/// The kubeconfig's contexts, sent again each time tools add or delete clusters.
pub fn follow_contexts() -> KubeFollow {
    follow(KubeFollowWhat::Contexts)
}

/// A kind's list, its rows sent whole as they change.
pub fn watch(context: &str, server: &str, page: &KubePage) -> KubeFollow {
    let (p, crd) = page_ref(page);
    KubeFollow { context: Some(context.into()), server: Some(server.into()), page: p, crd, ..follow(KubeFollowWhat::Watch) }
}

/// A pod's container's log, followed (or its previous run's, not followed).
pub fn logs(context: &str, server: &str, namespace: &str, pod: &str, container: &str, previous: bool) -> KubeFollow {
    KubeFollow {
        context: Some(context.into()),
        server: Some(server.into()),
        namespace: Some(namespace.into()),
        pod: Some(pod.into()),
        container: Some(container.into()),
        previous: Some(previous),
        ..follow(KubeFollowWhat::Logs)
    }
}

/// A row's id: its namespace and name (a pod's key).
pub fn row_id(namespace: &str, name: &str) -> String {
    format!("{namespace}/{name}")
}

fn sort_key(key: Option<&KubeRowKeysItem>) -> SortKey {
    match key {
        Some(KubeRowKeysItem::Number(n)) => n.as_f64().map_or(SortKey::Nothing, SortKey::Number),
        Some(KubeRowKeysItem::Array(ns)) => SortKey::Numbers(ns.iter().filter_map(|n| n.as_i64()).map(|n| n as f64).collect()),
        Some(KubeRowKeysItem::String(s)) => SortKey::text(s),
        None => SortKey::Nothing,
    }
}

impl Row {
    pub fn kube(row: &KubeRow, now: f64) -> Self {
        Self {
            id: row_id(row.namespace.as_deref().unwrap_or(""), &row.name),
            name: row.name.clone(),
            cells: row.cells.clone().unwrap_or_default(),
            keys: row.keys.iter().flatten().map(|k| sort_key(k.as_ref())).collect(),
            tones: row.tones.clone().unwrap_or_default(),
            tips: row.tips.clone().unwrap_or_default(),
            filters: Vec::new(),
            now,
        }
    }
}

/// The namespaces shown, in a few words: All namespaces; shop; shop, jobs; 3 namespaces; 0 namespaces.
pub fn ns_summary(shown: Option<&[String]>) -> String {
    match shown {
        None => say("kube.all_namespaces", &[]),
        Some(n) if !n.is_empty() && n.len() <= 2 => n.join(", "),
        Some(n) => say("kube.n_namespaces", &[("n", (n.len() as i64).into())]),
    }
}

/// A refresh must not pick a different cluster while the user is
/// deciding what should replace the one that disappeared.
#[derive(Debug, PartialEq)]
pub enum ContextIssue {
    LostCurrent,
    RemovedPicker(String),
    Unavailable(String),
}

pub fn context_issue(
    contexts: &[KubeContext], asked: Option<&str>, current: Option<&str>, removed: Option<&str>, place: &str,
    rows: &mut std::collections::HashMap<String, KubeRow>,
) -> Option<ContextIssue> {
    if asked.is_none() && current.is_some() && contexts.is_empty() { return Some(ContextIssue::LostCurrent); }
    if asked.is_none() && let Some(gone) = removed {
        return Some(ContextIssue::RemovedPicker(say("kube.removed_status", &[("context", gone.into())])));
    }
    unavailable_context(contexts, asked, place, rows).map(ContextIssue::Unavailable)
}

/// The selected resource survives a missing context. The dock may still
/// belong to a live cluster while the missing-context picker is showing.
#[derive(Default)]
pub struct Navigation {
    pub page: Option<KubePage>,
    dock: Option<Key>,
}

#[derive(Debug, PartialEq)]
pub enum Visit {
    Reload,
    Page(String),
    Connect(String),
}

impl Navigation {
    pub fn visit(&self, contexts: &[KubeContext], asked: Option<&str>, current: Option<&str>,
        last: Option<&Key>, page: Option<&str>, loaded: bool) -> Option<Visit> {
        let shown = current.filter(|name| asked.is_none_or(|a| a == *name)
            && contexts.iter().any(|c| c.name == *name && self.dock.as_ref() == Some(&key_of(c))));
        if let Some(name) = shown {
            if !loaded { return Some(Visit::Connect(name.into())); }
            return Some(page.map_or(Visit::Reload, |p| Visit::Page(p.into())));
        }
        pick_context(contexts, asked, last, true).map(Visit::Connect)
    }

    /// Reconnecting the same cluster must not stop its terminals or logs.
    pub fn replace_dock(&mut self, next: &Key) -> bool {
        let close = self.dock.as_ref().is_some_and(|old| old != next);
        self.dock = Some(next.clone());
        close
    }

    pub fn detach(&mut self, current: &mut Option<String>, missing: Option<String>) -> Option<String> {
        let gone = missing.or(current.take());
        if self.dock.as_ref().is_some_and(|key| Some(&key.0) == gone.as_ref()) {
            self.dock = None;
        }
        gone
    }

    pub fn connected(&mut self, all: &[KubePage], asked: Option<String>) {
        self.page = connected_page(all, asked, self.page.as_ref());
    }
}

pub fn page_key(page: &KubePage) -> String {
    page.crd.clone().flatten().filter(|c| !c.is_empty()).unwrap_or_else(|| page.resource.clone())
}

/// Keep the last served resource across context loss and reconnection.
fn connected_page(all: &[KubePage], asked: Option<String>, previous: Option<&KubePage>) -> Option<KubePage> {
    let served = |key: String| all.iter().find(|q| q.served != Some(false) && page_key(q) == key);
    asked.and_then(served)
        .or_else(|| previous.and_then(|p| served(page_key(p))))
        .or_else(|| all.iter().find(|q| q.source.as_deref() == Some("summary")))
        .or_else(|| all.iter().find(|q| q.resource == "pods")).cloned()
}

/// The ordinary empty view only has a status line. Explicit requests
/// for inexistent contexts also explain what happened in the body.
pub fn context_heading(empty: bool, asked: bool, status: &str) -> Option<String> {
    if empty { asked.then(|| status.to_owned()) } else { Some(say("kube.removed", &[])) }
}

/// An unavailable target invalidates the old list, even if the entire
/// kubeconfig disappeared. Keep the two explanations distinct.
fn unavailable_context(
    contexts: &[KubeContext], asked: Option<&str>, place: &str, rows: &mut std::collections::HashMap<String, KubeRow>,
) -> Option<String> {
    let reason = if contexts.is_empty() {
        let path = if place.is_empty() { say("kube.no_kubeconfig", &[]) } else { place.to_owned() };
        say("kube.no_context", &[("where", path.into())])
    } else {
        let name = asked.filter(|name| !contexts.iter().any(|c| c.name == *name))?;
        say("kube.removed_status", &[("context", name.into())])
    };
    rows.clear();
    Some(reason)
}

/// A manifest without a namespace keeps the viewer's filter.
pub fn target_namespaces(namespace: Option<String>, shown: Option<Vec<String>>) -> Option<Vec<String>> {
    namespace.filter(|n| !n.is_empty()).map(|n| vec![n]).or(shown)
}

/// The context opened on: the one asked for, else the one shown last (only if it's still that cluster: its server
/// too), else the kubeconfig's current one, else the first.
pub fn pick_context(contexts: &[KubeContext], asked: Option<&str>, last: Option<&Key>, current_first: bool) -> Option<String> {
    let names: Vec<&str> = contexts.iter().map(|c| c.name.as_str()).collect();
    if let Some(a) = asked.filter(|a| names.contains(a)) {
        return Some(a.to_owned());
    }
    if let Some(last) = last.filter(|l| contexts.iter().any(|c| key_of(c) == **l)) {
        return Some(last.0.clone());
    }
    let current = current_first.then(|| contexts.iter().find(|c| c.current == Some(true))).flatten();
    current.or(contexts.first()).map(|c| c.name.clone())
}

/// What a page's selected object is called beside the table: "Pod web-1 · shop".
pub fn details_title(page_title: &str, name: &str, namespace: &str) -> String {
    let kind = page_title.strip_suffix('s').unwrap_or(page_title);
    if namespace.is_empty() { format!("{kind} {name}") } else { format!("{kind} {name} · {namespace}") }
}

/// The container a pod's log opens on: its default (its annotation's), else its first that isn't an init container.
pub fn log_container(containers: &[(String, bool)], default: &str) -> usize {
    containers
        .iter()
        .position(|(n, _)| !default.is_empty() && n == default)
        .or_else(|| containers.iter().position(|(_, init)| !init))
        .unwrap_or(0)
}

/// kubectl exec -it in a pod's container, bash if it has it, else sh; only on the cluster it was shown (its server).
pub fn shell_argv(context: &str, server: &str, namespace: &str, pod: &str, container: &str) -> Vec<String> {
    let mut argv = vec!["kubectl".to_owned(), "--context".to_owned(), context.to_owned()];
    if !server.is_empty() {
        argv.push(format!("--server={server}"));
    }
    argv.extend(["exec", "-it", "-n", namespace, pod, "-c", container, "--", "sh", "-c"].map(str::to_owned));
    argv.push("command -v bash >/dev/null 2>&1 && exec bash || exec sh".to_owned());
    argv
}

/// Deleting a pod, asked first: (heading, body, the Delete button's label). Its namespace and context, that the
/// cluster's remote (its API server isn't on this machine), what deleting does, and what controls it.
pub fn delete_ask(name: &str, namespace: &str, context: &str, local: bool, force: bool, owner: Option<(&str, &str)>) -> (String, String, String) {
    let mut body = vec![say("kube.in_namespace", &[("namespace", namespace.into()), ("context", context.into())])];
    if !local {
        body.push(say("kube.remote_cluster", &[("context", context.into())]));
    }
    body.push(say(if force { "kube.force_delete_body" } else { "kube.delete_body" }, &[]));
    body.push(match owner {
        Some((kind, owner)) => say("kube.controlled_by", &[("kind", kind.into()), ("name", owner.into())]),
        None => say("kube.no_controller", &[]),
    });
    let heading = say(if force { "kube.force_delete_heading" } else { "kube.delete_heading" }, &[("name", name.into())]);
    let response = if force { say("kube.force_delete_response", &[]) } else { say("common.delete", &[]) };
    (heading, body.join("\n\n"), response)
}

/// A kind's resource, as kubectl gets it (kube_resource): lowercase, plural. A ReplicaSet's Deployment and a Job's
/// CronJob are climbed to by the host's owner.
pub fn resource_of(kind: &str) -> String {
    let k = kind.to_lowercase();
    if k.ends_with("endpoints") {
        k
    } else if k.ends_with('s') || k.ends_with('x') || k.ends_with("ch") || k.ends_with("sh") {
        k + "es"
    } else if k.len() > 1 && k.ends_with('y') && !k.chars().rev().nth(1).is_some_and(|c| "aeiou".contains(c)) {
        format!("{}ies", &k[..k.len() - 1])
    } else {
        k + "s"
    }
}

// ---- Home: the stack's CPU and memory

use crate::wire::types::{KubeShare, KubeShareColumn, KubeShareColumnKind, KubeShareKeysItem};

/// A history sample's time, as its tooltip says it (14:02:31).
pub fn clock(at: f64) -> String {
    jiff::Timestamp::from_second(at as i64).map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%H:%M:%S").to_string()).unwrap_or_default()
}

/// Cores as Home shows them (0.00), N/A without a number.
pub fn fmt_cores(n: Option<f64>) -> String {
    n.map_or_else(|| "N/A".to_owned(), |n| format!("{n:.2}"))
}

/// A Home table's number as its column shows it: none where there's none (no limit set; N/A for what's used without
/// a metrics API).
pub fn fmt_cell(kind: &KubeShareColumnKind, n: Option<f64>, none: &str) -> String {
    match kind {
        KubeShareColumnKind::Share => n.map_or_else(|| "–".to_owned(), |n| format!("{}%", n.round())),
        KubeShareColumnKind::Count => format!("{}", n.unwrap_or(0.) as i64),
        _ if n.is_none() => none.to_owned(),
        KubeShareColumnKind::Bytes => crate::size::iec(n),
        _ => fmt_cores(n),
    }
}

fn share_key(r: &KubeShare, i: usize) -> Option<f64> {
    match r.keys.as_ref()?.get(i)?.as_ref()? {
        KubeShareKeysItem::Number(n) => n.as_f64(),
        KubeShareKeysItem::String(_) => None,
    }
}

/// An "Other (n)" row (kube_shares_other): rows added up under columns, each number's sum (none where none has one),
/// a share the share of the sums over the rows that have what it's a share of.
pub fn shares_other(columns: &[KubeShareColumn], rows: &[KubeShare], title: &str, metrics: bool) -> KubeShare {
    let add = |i: usize, among: &[&KubeShare]| -> Option<f64> {
        let vals: Vec<f64> = among.iter().filter_map(|r| share_key(r, i)).collect();
        (!vals.is_empty()).then(|| vals.iter().sum())
    };
    let all: Vec<&KubeShare> = rows.iter().collect();
    let mut keys: Vec<Option<f64>> = columns.iter().enumerate().map(|(i, c)| if i == 0 || c.kind == KubeShareColumnKind::Share { None } else { add(i, &all) }).collect();
    for (i, c) in columns.iter().enumerate() {
        let of: Vec<usize> = c.of.iter().flatten().filter_map(|n| n.as_i64()).map(|n| n as usize).collect();
        if c.kind == KubeShareColumnKind::Share && of.len() == 2 {
            let among: Vec<&KubeShare> = rows.iter().filter(|r| share_key(r, of[1]).is_some_and(|v| v != 0.)).collect();
            keys[i] = match (add(of[0], &among), add(of[1], &among)) {
                (Some(n), Some(d)) if d != 0. => Some(100. * n / d),
                _ => None,
            };
        }
    }
    let cells = std::iter::once(title.to_owned())
        .chain(columns.iter().zip(&keys).skip(1).map(|(c, n)| {
            let none = if !metrics && matches!(c.kind, KubeShareColumnKind::Cores | KubeShareColumnKind::Bytes) && c.title.ends_with(" used") { "N/A" } else { "–" };
            fmt_cell(&c.kind, *n, none)
        }))
        .collect();
    let mut key_values = vec![Some(KubeShareKeysItem::String(title.to_lowercase()))];
    key_values.extend(keys.iter().skip(1).map(|k| k.and_then(serde_json::Number::from_f64).map(KubeShareKeysItem::Number)));
    KubeShare { name: Some(String::new()), cells: Some(cells), keys: Some(key_values) }
}

/// rows sorted by column col's number, most first when desc; a row without one last either way, rows alike kept in
/// the host's order (share_order).
pub fn share_order(rows: Vec<KubeShare>, col: usize, desc: bool) -> Vec<KubeShare> {
    let key = |r: &KubeShare| r.keys.as_ref()?.get(col)?.clone();
    let text = |k: Option<KubeShareKeysItem>| match k {
        Some(KubeShareKeysItem::String(s)) => s,
        _ => String::new(),
    };
    let (mut have, none): (Vec<KubeShare>, Vec<KubeShare>) = rows.into_iter().partition(|r| key(r).is_some());
    have.sort_by(|a, b| {
        let o = match (share_key(a, col), share_key(b, col)) {
            (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
            _ => text(key(a)).cmp(&text(key(b))),
        };
        if desc { o.reverse() } else { o }
    });
    have.extend(none);
    have
}

/// The value a history's top stands for, and whether that's allocatable (spark_top): allocatable (and a little) while
/// what's used or requested reaches a quarter of it (once it has, till it falls under a fifth); else the most they
/// reached (and a little).
pub fn spark_top(peak: f64, allocatable: Option<f64>, full: bool) -> (f64, bool) {
    if let Some(a) = allocatable.filter(|a| *a > 0.)
        && peak >= a * if full { 0.2 } else { 0.25 }
    {
        return (peak.max(a) * 1.08, true);
    }
    (if peak > 0. { peak * 1.15 } else { 1. }, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(name: &str, server: &str, current: bool) -> KubeContext {
        KubeContext { name: name.into(), server: Some(server.into()), current: Some(current), local: None }
    }

    #[test]
    fn missing_pick_detaches_only_its_own_dock_and_keeps_deployments() {
        let page = |name: &str| KubePage {
            title: name.into(), resource: name.into(), served: Some(true), source: None,
            namespaced: None, optional: None, crd: None,
        };
        let pages = [page("pods"), page("deployments")];
        let contexts = [ctx("A", "first", true), ctx("C", "second", false)];
        let mut nav = Navigation::default();
        nav.replace_dock(&key_of(&contexts[0]));
        nav.connected(&pages, Some("deployments".into()));
        let mut current = Some("A".to_owned());
        assert_eq!(nav.detach(&mut current, Some("B".into())).as_deref(), Some("B"));
        assert!(current.is_none());
        assert!(!nav.replace_dock(&key_of(&contexts[0])));
        current = Some("A".into());
        assert_eq!(nav.detach(&mut current, None).as_deref(), Some("A"));
        assert_eq!(nav.page.as_ref().unwrap().resource, "deployments");
        nav.replace_dock(&key_of(&contexts[1]));
        nav.connected(&pages, None);
        assert_eq!(nav.page.unwrap().resource, "deployments");
    }

    #[test]
    fn current_cluster_picks_preserve_the_dock_and_other_clusters_switch() {
        let contexts = [ctx("A", "first", true), ctx("B", "second", false)];
        let mut nav = Navigation::default();
        nav.replace_dock(&key_of(&contexts[0]));
        let pick = |name, page| nav.visit(&contexts, Some(name), Some("A"), None, page, true);
        assert_eq!(pick("A", Some("deployments")), Some(Visit::Page("deployments".into())));
        assert_eq!(pick("A", None), Some(Visit::Reload));
        assert_eq!(pick("B", None), Some(Visit::Connect("B".into())));
        assert!(!nav.replace_dock(&key_of(&contexts[0])));
        assert!(nav.replace_dock(&key_of(&contexts[1])));
        assert!(nav.replace_dock(&("B".into(), "replacement".into())));
    }

    #[test]
    fn refresh_keeps_the_removed_picker_until_a_context_is_chosen() {
        let restored = [ctx("studio", "localhost", true)];
        let mut rows = std::collections::HashMap::new();
        assert!(matches!(context_issue(&[], None, None, None, "", &mut rows), Some(ContextIssue::Unavailable(_))));
        assert_eq!(context_issue(&[], None, Some("lab"), None, "", &mut rows), Some(ContextIssue::LostCurrent));
        for contexts in [&[][..], &restored[..]] {
            let issue = context_issue(contexts, None, None, Some("lab"), "", &mut rows);
            assert!(matches!(issue, Some(ContextIssue::RemovedPicker(status)) if status.contains("lab")));
        }
        assert_eq!(context_issue(&restored, Some("studio"), None, Some("lab"), "", &mut rows), None);
    }

    #[test]
    fn unavailable_cluster_clears_the_previous_list_and_explains_why() {
        let row = || serde_json::from_str::<KubeRow>(r#"{"name":"old"}"#).unwrap();
        let mut rows = std::collections::HashMap::from([("old".into(), row())]);
        let contexts = [ctx("shop", "localhost", true)];
        assert!(unavailable_context(&contexts, Some("shop"), "", &mut rows).is_none());
        assert_eq!(rows.len(), 1);
        let gone = unavailable_context(&contexts, Some("lab"), "", &mut rows).unwrap();
        assert!(rows.is_empty());
        assert!(gone.contains("lab"));
        rows.insert("old".into(), row());
        let none = unavailable_context(&[], Some("lab"), "", &mut rows).unwrap();
        assert!(rows.is_empty());
        assert!(none.contains(&say("kube.no_kubeconfig", &[])));
        assert!(!none.contains("removed"));
        assert_eq!(context_heading(true, true, &none), Some(none));
        let plain = unavailable_context(&[], None, "", &mut rows).unwrap();
        assert_eq!(context_heading(true, false, &plain), None);
        assert_eq!(context_heading(false, true, &gone), Some(say("kube.removed", &[])));
    }

    #[test]
    fn a_rows_keys_sort_as_the_host_means_them() {
        let row: KubeRow = serde_json::from_str(r#"{"name":"web","keys":["web",[1,2],0.25,-1,"",null]}"#).unwrap();
        let keys = Row::kube(&row, 0.).keys;
        let text = SortKey::Text("web".into());
        let numbers = SortKey::Numbers(vec![1., 2.]);
        assert_eq!(keys, [text, numbers, SortKey::Number(0.25), SortKey::Number(-1.), SortKey::Nothing, SortKey::Nothing]);
    }

    #[test]
    fn unqualified_manifest_keeps_the_namespace_filter() {
        let picked = Some(vec!["shop".into(), "staging".into()]);
        assert_eq!(target_namespaces(None, picked.clone()), picked);
        assert_eq!(target_namespaces(Some(String::new()), picked.clone()), picked);
        assert_eq!(target_namespaces(Some("dev".into()), picked), Some(vec!["dev".into()]));
    }

    #[test]
    fn namespace_picks_sort_and_return_to_all_when_cleared() {
        let mut selected = std::collections::BTreeSet::new();
        let mut choose = |name, additive| {
            crate::desktop::pick_filter(&mut selected, name, additive);
            let shown: Vec<_> = selected.iter().cloned().collect();
            ns_summary((!shown.is_empty()).then_some(shown.as_slice()))
        };
        assert_eq!(choose("web", false), "web");
        assert_eq!(choose("api", true), "api, web");
        assert_eq!(choose("web", true), "api");
        assert_eq!(choose("api", false), ns_summary(None));
    }

    #[test]
    fn namespaces_in_a_few_words() {
        assert_eq!(ns_summary(None), "All namespaces");
        assert_eq!(ns_summary(Some(&["shop".into()])), "shop");
        assert_eq!(ns_summary(Some(&["a".into(), "b".into(), "c".into()])), "3 namespaces");
        assert_eq!(ns_summary(Some(&[])), "0 namespaces");
    }

    #[test]
    fn opens_on_the_asked_then_the_last_cluster_then_the_current() {
        let all = [ctx("a", "s1", false), ctx("b", "s2", true)];
        assert_eq!(pick_context(&all, Some("a"), None, true).as_deref(), Some("a"));
        assert_eq!(pick_context(&all, None, Some(&("a".into(), "s1".into())), true).as_deref(), Some("a"));
        assert_eq!(pick_context(&all, None, Some(&("a".into(), "other".into())), true).as_deref(), Some("b"), "made again: another cluster");
        assert_eq!(pick_context(&all, None, None, true).as_deref(), Some("b"));
    }

    #[test]
    fn kinds_to_resources_and_logs_open_on_the_default_container() {
        assert_eq!(resource_of("Deployment"), "deployments");
        assert_eq!(resource_of("Ingress"), "ingresses");
        assert_eq!(resource_of("NetworkPolicy"), "networkpolicies");
        assert_eq!(resource_of("Endpoints"), "endpoints");
        let cs = vec![("init".to_owned(), true), ("app".to_owned(), false), ("side".to_owned(), false)];
        assert_eq!(log_container(&cs, "side"), 2);
        assert_eq!(log_container(&cs, ""), 1);
        assert_eq!(details_title("Pods", "web-1", "shop"), "Pod web-1 · shop");
    }

    #[test]
    fn home_numbers_as_shown() {
        assert_eq!(fmt_cores(Some(0.5)), "0.50");
        assert_eq!(fmt_cell(&KubeShareColumnKind::Share, Some(82.4), "–"), "82%");
        assert_eq!(spark_top(10., Some(100.), false), (11.5, false));
        assert_eq!(spark_top(30., Some(100.), false).1, true);
        assert_eq!(spark_top(22., Some(100.), true).1, true, "once full, till under a fifth");
    }

    #[test]
    fn pod_confirmation_and_request_agree_on_target_and_force() {
        for force in [false, true] {
            let (heading, body, button) = delete_ask("web-1", "demo", "east", false, force, Some(("Deployment", "web-owner")));
            assert!(heading.contains("web-1"));
            assert_eq!(button, if force { "Force Delete" } else { "Delete" });
            for part in ["demo", "east", "remote cluster", "Deployment", "web-owner"] {
                assert!(body.contains(part), "{part} missing in {body}");
            }
            let req = delete("east", "https://east", "demo", "web-1", force);
            assert_eq!(req.force, Some(force));
            assert_eq!(req.server.as_deref(), Some("https://east"));
            assert_eq!(req.namespace.as_deref(), Some("demo"));
            assert_eq!(req.name.as_deref(), Some("web-1"));
        }
        let (_, local, _) = delete_ask("web-1", "demo", "local", true, false, None);
        assert!(!local.contains("remote cluster"));
    }

    #[test]
    fn logs_and_shell_target_the_same_pod_container_and_server() {
        let log = logs("demo", "https://api", "sample", "web-1", "sidecar", false);
        assert_eq!(log.previous, Some(false));
        assert_eq!(log.server.as_deref(), Some("https://api"));
        let argv = shell_argv("demo", "https://api", "sample", "web-1", "sidecar");
        assert_eq!(&argv[..11], ["kubectl", "--context", "demo", "--server=https://api", "exec", "-it", "-n", "sample", "web-1", "-c", "sidecar"]);
        for v in [log.context, log.namespace, log.pod, log.container] {
            assert!(argv.contains(&v.unwrap()));
        }
    }

    #[test]
    fn home_scale_stays_stable_near_threshold_and_fits_overcommit() {
        assert!(!spark_top(24., Some(100.), false).1);
        assert!(spark_top(25., Some(100.), false).1);
        assert!(spark_top(21., Some(100.), true).1);
        assert!(!spark_top(19., Some(100.), true).1);
        assert!(spark_top(140., Some(100.), true).0 > 140.);
    }

}
