//! The Kubernetes view's state (kubeview.KubeView), as both frontends draw it: the host's kubeconfig contexts, the one
//! shown and its namespaces, Freelens' categories in the sidebar (folded as remembered; a kind the cluster doesn't
//! serve dimmed, an optional one hidden, Nodes only on a cluster of more than one node), a kind's objects in a
//! [`Table`], Home's totals, an object's YAML beside the table, and a pod deleted (asked first). It does no I/O: each
//! step gives the `kube` request to send, and takes the host's reply (answer), dropped when it's from an older step.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::{
    copy::say,
    resources::{
        Act, Ask, Choice, Column, Confirm, Details, Fault, ResourceView, Row, RowButtons, Screen,
        SideRow, Step, Table,
    },
};

/// The column filters' setting (ColumnFilters' setting for the Kubernetes view).
pub const HIDDEN_SETTING: &str = "kube_hidden";
/// The list (and Home) read again this often while the view's open.
pub const REFRESH_S: u64 = 10;

/// A context of the host's kubeconfig.
#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    pub name: String,
    pub server: String,
    pub current: bool,
    /// Its API server is on the host itself.
    pub local: bool,
}

/// A kind's page.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub title: String,
    pub resource: String,
    pub crd: Option<String>,
    pub namespaced: bool,
    pub served: bool,
    /// Listed only on a cluster that serves it (KEDA's, cert-manager's…).
    pub optional: bool,
    pub source: String,
}

impl Page {
    pub fn from_wire(v: &Value) -> Self {
        Self {
            title: v["title"].as_str().unwrap_or_default().to_owned(),
            resource: v["resource"].as_str().unwrap_or_default().to_owned(),
            crd: v["crd"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            namespaced: v["namespaced"].as_bool().unwrap_or(false),
            served: v["served"].as_bool().unwrap_or(true),
            optional: v["optional"].as_bool().unwrap_or(false),
            source: v["source"].as_str().unwrap_or("kubectl").to_owned(),
        }
    }

    /// Home: the whole stack's CPU and memory (KUBE_HOME), the page the view opens on.
    pub fn home() -> Self {
        Self {
            title: "Home".into(),
            resource: "home".into(),
            crd: None,
            namespaced: true,
            served: true,
            optional: false,
            source: "summary".into(),
        }
    }

    pub fn pods() -> Self {
        Self {
            title: "Pods".into(),
            resource: "pods".into(),
            source: "kubectl".into(),
            ..Self::home()
        }
    }

    pub fn is_home(&self) -> bool {
        self.source == "summary"
    }

    pub fn is_pods(&self) -> bool {
        self.resource == "pods" && self.crd.is_none()
    }

    /// What it's known by in the sidebar: its definition, else its resource.
    pub fn key(&self) -> String {
        self.crd.clone().unwrap_or_else(|| self.resource.clone())
    }

    /// The same page (by its resource, or its definition).
    pub fn same(&self, other: &Page) -> bool {
        self.resource == other.resource && self.crd == other.crd
    }

    /// How the host's kube op knows the page: a custom resource by its definition, else by its resource.
    fn reference(&self, msg: &mut Value) {
        match &self.crd {
            Some(crd) => msg["crd"] = json!(crd),
            None => msg["page"] = json!(self.resource),
        }
    }

    /// What the status line calls its objects: the title in lower case (pods, deployments).
    pub fn what(&self) -> String {
        self.title.to_lowercase()
    }
}

/// A category of the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: String,
    pub icon: String,
    pub pages: Vec<Page>,
}

impl Section {
    /// A category of one kind of its own name (Nodes, Namespaces, Events, Home): that kind's row, with no heading.
    pub fn single(&self) -> bool {
        self.pages.len() == 1 && self.pages[0].title == self.title
    }
}

/// A namespace in the namespaces popover: ticked while it's shown (every one while all are: BaudeInternal#459).
#[derive(Clone, Debug, PartialEq)]
pub struct NamespaceCheck {
    pub name: String,
    pub on: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Kube {
    pub contexts: Vec<Context>,
    pub context: Option<String>,
    pub server: String,
    pub sections: Vec<Section>,
    pub folded: BTreeSet<String>,
    pub page: Option<Page>,
    pub namespaces: Vec<String>,
    /// The namespaces shown, in the order picked; none: all of them.
    pub ns_shown: Option<Vec<String>>,
    ns_by_context: BTreeMap<(String, String), Option<Vec<String>>>,
    pub node_count: usize,
    pub screen: Option<Screen>,
    pub status_reading: String,
    pub table: Table,
    /// The page the table's columns are of.
    table_page: Option<Page>,
    pub summary: Option<Value>,
    history: Vec<Value>,
    home_key: Option<(String, Option<Vec<String>>)>,
    pub details: Option<Details>,
    pub metrics_note: String,
    generation: u64,
    pub loading: bool,
}

fn kube(what: &str) -> Value {
    json!({"op": "kube", "what": what})
}

impl Kube {
    /// The view as the settings left it: the categories folded (kube_folded).
    pub fn new(settings: &Map<String, Value>) -> Self {
        let folded = settings
            .get("kube_folded")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            folded,
            page: Some(Page::home()),
            screen: Some(Screen::Reading),
            ..Self::default()
        }
    }

    pub fn page(&self) -> Page {
        self.page.clone().unwrap_or_else(Page::home)
    }

    fn key(&self) -> (String, String) {
        (
            self.context.clone().unwrap_or_default(),
            self.server.clone(),
        )
    }

    fn ask(&self, mut request: Value, step: Step) -> Ask {
        if let Some(context) = &self.context {
            request["context"] = json!(context);
            request["server"] = json!(self.server);
        }
        Ask {
            generation: self.generation,
            step,
            request,
        }
    }

    fn next(&mut self, request: Value, step: Step) -> Ask {
        self.generation += 1;
        self.ask(request, step)
    }

    /// The contexts are in: the one wanted shown (the one shown last (kube_context), else the kubeconfig's current,
    /// else the first).
    fn got_contexts(&mut self, reply: &Value, last: Option<&str>) -> Option<Ask> {
        if let Some(dep) = reply.get("missing").filter(|d| d.is_object()) {
            self.screen = Some(Screen::Missing(dep.clone()));
            return None;
        }
        self.set_contexts(reply);
        if let Some(fault) = Fault::of(reply) {
            self.screen = Some(Screen::Fault(fault));
            return None;
        }
        if self.contexts.is_empty() {
            let place = reply["where"].as_str().unwrap_or_default();
            let said = say("kube.no_context", &[("where", place.into())]);
            self.status_reading = said.clone();
            self.screen = Some(Screen::Empty(said));
            return None;
        }
        let names: Vec<&str> = self.contexts.iter().map(|c| c.name.as_str()).collect();
        let want = last
            .filter(|l| names.contains(l))
            .or_else(|| {
                self.contexts
                    .iter()
                    .find(|c| c.current)
                    .map(|c| c.name.as_str())
            })
            .unwrap_or(names[0])
            .to_owned();
        Some(self.switch_to(&want, None))
    }

    /// The contexts as the host said them (contexts, and kube_follow's contexts as they change).
    pub fn set_contexts(&mut self, reply: &Value) {
        self.contexts = reply["contexts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| Context {
                name: c["name"].as_str().unwrap_or_default().to_owned(),
                server: c["server"].as_str().unwrap_or_default().to_owned(),
                current: c["current"].as_bool().unwrap_or(false),
                local: c["local"].as_bool().unwrap_or(false),
            })
            .collect();
    }

    /// The contexts changed (kube_follow): the one shown gone (or made again on another server) is "removed",
    /// nothing switched for you (BaudeInternal#486).
    pub fn contexts_changed(&mut self, reply: &Value) {
        self.set_contexts(reply);
        let (name, server) = self.key();
        if !name.is_empty()
            && !self
                .contexts
                .iter()
                .any(|c| c.name == name && c.server == server)
        {
            self.removed();
        }
    }

    fn removed(&mut self) {
        self.generation += 1;
        self.screen = Some(Screen::Removed);
        self.details = None;
        self.table.set_rows(vec![]);
        self.status_reading = say(
            "kube.removed_status",
            &[("context", self.context.clone().unwrap_or_default().into())],
        );
    }

    /// A context shown: its namespaces and the kinds it serves read (connect), then the page. It shows namespaces,
    /// else those it showed last.
    pub fn switch_to(&mut self, name: &str, namespaces: Option<Vec<String>>) -> Ask {
        self.context = Some(name.to_owned());
        self.server = self
            .contexts
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.server.clone())
            .unwrap_or_default();
        self.namespaces.clear();
        self.ns_shown =
            namespaces.or_else(|| self.ns_by_context.get(&self.key()).cloned().flatten());
        self.ns_by_context.insert(self.key(), self.ns_shown.clone());
        self.status_reading = say("kube.connecting", &[("context", name.into())]);
        self.details = None;
        self.loading = true;
        self.screen = Some(Screen::Reading);
        self.next(kube("connect"), Step::Connect)
    }

    /// connect's answer: the categories, namespaces and nodes; then the page read (pods instead of a kind the
    /// cluster doesn't serve).
    fn connected(&mut self, reply: &Value) -> Option<Ask> {
        if let Some(stop) = self.failed(reply) {
            return stop;
        }
        self.sections = reply["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| Section {
                title: s["title"].as_str().unwrap_or_default().to_owned(),
                icon: s["icon"].as_str().unwrap_or_default().to_owned(),
                pages: s["pages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(Page::from_wire)
                    .collect(),
            })
            .collect();
        self.namespaces = reply["namespaces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str().filter(|n| !n.is_empty()).map(str::to_owned))
            .collect();
        self.node_count = reply["nodes"].as_u64().unwrap_or(0) as usize;
        let page = self.page();
        let served = self
            .find_page(&page)
            .map(|p| p.served)
            .unwrap_or(page.is_home());
        if !served {
            self.page = Some(
                self.find_page(&Page::pods())
                    .cloned()
                    .unwrap_or_else(Page::pods),
            );
        } else if let Some(p) = self.find_page(&page) {
            self.page = Some(p.clone());
        }
        Some(self.load(false))
    }

    fn find_page(&self, page: &Page) -> Option<&Page> {
        self.sections
            .iter()
            .flat_map(|s| &s.pages)
            .find(|p| p.same(page))
    }

    /// A reply that says the view can't go on: what's missing, the cluster removed, or why it can't be read.
    fn failed(&mut self, reply: &Value) -> Option<Option<Ask>> {
        if let Some(dep) = reply.get("missing").filter(|d| d.is_object()) {
            self.loading = false;
            self.screen = Some(Screen::Missing(dep.clone()));
            return Some(None);
        }
        if reply["removed"].as_bool() == Some(true) {
            self.removed();
            return Some(None);
        }
        if let Some(fault) = Fault::of(reply) {
            self.loading = false;
            self.table.set_rows(vec![]);
            self.screen = Some(Screen::Fault(fault));
            return Some(None);
        }
        None
    }

    /// The page's objects read (Home: its totals); fresh (Refresh): read now, not from what the host kept.
    pub fn load(&mut self, fresh: bool) -> Ask {
        let page = self.page();
        if page.is_home() {
            let mut msg = kube("summary");
            if fresh {
                msg["fresh"] = json!(true);
            }
            if let Some(ns) = &self.ns_shown {
                msg["namespaces"] = json!(ns);
            }
            let key = (
                self.context.clone().unwrap_or_default(),
                self.ns_shown.clone(),
            );
            if self.home_key.as_ref() != Some(&key) {
                self.home_key = Some(key);
                self.history.clear();
            }
            if let Some(at) = self.history.last().and_then(|h| h["at"].as_f64()) {
                msg["since"] = json!(at);
            }
            return self.next(msg, Step::Summary);
        }
        let mut msg = kube("list");
        page.reference(&mut msg);
        self.next(msg, Step::List)
    }

    /// list's answer: the rows, and whether the metrics API answered.
    fn listed(&mut self, reply: &Value, settings: &Map<String, Value>) {
        if self.failed(reply).is_some() {
            return;
        }
        self.loading = false;
        let mut page = self.page();
        if page.crd.is_some()
            && let Some(p) = reply.get("page").filter(|p| p.is_object())
        {
            page.title = p["title"].as_str().unwrap_or(&page.title).to_owned();
            page.namespaced = p["namespaced"].as_bool().unwrap_or(page.namespaced);
            self.page = Some(page.clone());
        }
        let columns: Vec<Column> = reply["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Column::from_wire)
            .collect();
        if self.table_page.as_ref() != Some(&page) || self.table.columns != columns {
            let mut table = Table::new(&page.resource, columns, settings, HIDDEN_SETTING);
            if page.resource == "events" {
                // (the latest first: the age column, ascending)
                table.sort = table
                    .columns
                    .iter()
                    .position(|c| c.kind.as_deref() == Some("age"))
                    .map(|i| (i, false));
            }
            table.selected = self
                .table
                .selected
                .take()
                .filter(|_| self.table_page.as_ref() == Some(&page));
            self.table = table;
            self.table_page = Some(page.clone());
        }
        self.set_rows(reply);
        self.screen = Some(Screen::Table);
    }

    /// kube_follow watch's rows, as they change (and why it's read, not watched).
    pub fn watched(&mut self, reply: &Value) {
        self.set_rows(reply);
        if let Some(note) = reply["note"].as_str().filter(|n| !n.is_empty()) {
            self.table.set_note(note.to_owned());
        }
    }

    fn set_rows(&mut self, reply: &Value) {
        let rows = reply["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .cloned()
            .map(Row::from_wire)
            .collect();
        self.table.set_rows(rows);
        let page = self.page();
        self.metrics_note = if (page.is_pods() || page.resource == "nodes")
            && reply["metrics"] == Value::Bool(false)
        {
            say("kube.no_metrics", &[])
        } else {
            String::new()
        };
    }

    /// The watch for the page's objects (kube_follow watch), started once they're listed.
    pub fn watch_request(&self) -> Option<Value> {
        let page = self.page();
        if page.is_home() || self.context.is_none() {
            return None;
        }
        let mut msg = json!({"op": "kube_follow", "what": "watch", "context": self.context, "server": self.server});
        page.reference(&mut msg);
        Some(msg)
    }

    /// The kubeconfig's contexts followed (kube_follow contexts), while the view's open.
    pub fn contexts_follow() -> Value {
        json!({"op": "kube_follow", "what": "contexts"})
    }

    /// summary's answer: Home's totals, its history kept and added to.
    fn summarized(&mut self, reply: &Value) {
        if self.failed(reply).is_some() {
            return;
        }
        self.loading = false;
        let mut summary = reply["summary"].clone();
        let began = summary["began"].as_f64().unwrap_or(0.);
        let mut history: Vec<Value> = self
            .history
            .iter()
            .filter(|h| h["at"].as_f64().unwrap_or(0.) >= began)
            .cloned()
            .collect();
        let last = history.last().and_then(|h| h["at"].as_f64());
        history.extend(
            summary["history"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|h| last.is_none_or(|l| h["at"].as_f64().unwrap_or(0.) > l))
                .cloned(),
        );
        let minutes = summary["minutes"].as_f64().unwrap_or(0.);
        if let Some(edge) = history
            .last()
            .and_then(|h| h["at"].as_f64())
            .map(|at| at - 60. * minutes)
        {
            history.retain(|h| h["at"].as_f64().unwrap_or(0.) >= edge);
        }
        self.history = history.clone();
        if summary.is_object() {
            summary["history"] = Value::Array(history);
        }
        self.metrics_note = if summary["metrics"].as_bool() == Some(true) {
            String::new()
        } else {
            say("kube.no_metrics", &[])
        };
        self.summary = Some(summary);
        self.screen = Some(Screen::Home);
    }

    /// The namespaces shown, in a few words: All namespaces; shop; shop, jobs; 3 namespaces.
    pub fn ns_summary(&self) -> String {
        match &self.ns_shown {
            None => say("kube.all_namespaces", &[]),
            Some(n) if !n.is_empty() && n.len() <= 2 => n.join(", "),
            Some(n) => say("kube.n_namespaces", &[("n", n.len().into())]),
        }
    }

    /// The namespaces button's tooltip: the names, past two; else what it does.
    pub fn ns_tip(&self) -> String {
        match &self.ns_shown {
            Some(n) if n.len() > 2 => n.join(", "),
            _ => say("kube.namespaces_tip", &[]),
        }
    }

    /// The namespaces popover: All namespaces (ticked while all are), then a check per namespace sorted by name,
    /// every one ticked while all are shown (BaudeInternal#112, #459).
    pub fn ns_checks(&self) -> (bool, Vec<NamespaceCheck>) {
        let mut names: BTreeSet<String> = self.namespaces.iter().cloned().collect();
        names.extend(self.ns_shown.iter().flatten().cloned());
        let checks = names
            .into_iter()
            .map(|name| NamespaceCheck {
                on: self.ns_shown.as_ref().is_none_or(|s| s.contains(&name)),
                name,
            })
            .collect();
        (self.ns_shown.is_none(), checks)
    }

    /// The All box clicked: all shown, or none (a normal select-all).
    pub fn ns_all(&mut self, on: bool) -> Option<Ask> {
        self.show_namespaces(if on { None } else { Some(vec![]) })
    }

    /// A namespace's box clicked: added to those shown, or taken out (every one ticked: all).
    pub fn ns_toggle(&mut self, name: &str, on: bool) -> Option<Ask> {
        let (_, checks) = self.ns_checks();
        let mut shown: Vec<String> = checks
            .iter()
            .filter(|c| c.on)
            .map(|c| c.name.clone())
            .collect();
        if on {
            if !shown.iter().any(|n| n == name) {
                shown.push(name.to_owned());
            }
        } else {
            shown.retain(|n| n != name);
        }
        let all = checks.len() == shown.len() && !checks.is_empty();
        self.show_namespaces(if all { None } else { Some(shown) })
    }

    /// A namespace clicked in the namespaces list, as the Git branch list picks (BaudeInternal#598): a click shows
    /// only it (again, on the only one shown: all); add (Shift or Ctrl/⌘ held) adds it or takes it out. None picked
    /// is all of them.
    pub fn ns_pick(&mut self, name: &str, add: bool) -> Option<Ask> {
        let mut picked = self.ns_shown.clone().unwrap_or_default();
        if add {
            if let Some(at) = picked.iter().position(|n| n == name) {
                picked.remove(at);
            } else {
                picked.push(name.to_owned());
            }
        } else if picked == [name] {
            picked.clear();
        } else {
            picked = vec![name.to_owned()];
        }
        self.show_namespaces((!picked.is_empty()).then_some(picked))
    }

    /// Show these namespaces' objects (None: every one's). Home's totals are read again for them; a table is only
    /// filtered.
    pub fn show_namespaces(&mut self, names: Option<Vec<String>>) -> Option<Ask> {
        self.ns_shown = names.map(|n| {
            let mut seen = BTreeSet::new();
            n.into_iter().filter(|x| seen.insert(x.clone())).collect()
        });
        if self.context.is_some() {
            self.ns_by_context.insert(self.key(), self.ns_shown.clone());
        }
        (self.page().is_home() && self.context.is_some()).then(|| self.load(false))
    }

    /// A namespace link clicked (a pod's namespace, a Namespaces row): only its objects; from a page that isn't
    /// namespaced, its pods.
    pub fn set_namespace(&mut self, ns: &str) -> Option<Ask> {
        let page = self.page();
        if page.namespaced {
            return self.show_namespaces(Some(vec![ns.to_owned()]));
        }
        self.ns_shown = Some(vec![ns.to_owned()]);
        self.ns_by_context.insert(self.key(), self.ns_shown.clone());
        self.page = Some(
            self.find_page(&Page::pods())
                .cloned()
                .unwrap_or_else(Page::pods),
        );
        Some(self.load(false))
    }

    fn ns_keeps(&self, row: &Row) -> bool {
        let page = self.page();
        match &self.ns_shown {
            Some(shown) if page.namespaced => shown.iter().any(|n| n == row.text("namespace")),
            _ => true,
        }
    }

    /// A pod's row's ⋮ → Delete or Force delete: what's asked first (its name, namespace and context, a remote
    /// cluster said plainly, what controls it).
    pub fn ask_delete(&self, row: usize, force: bool) -> Option<Confirm> {
        let row = self.table.rows.get(row)?;
        let (ns, name) = (row.text("namespace"), row.text("name"));
        let context = self.context.clone().unwrap_or_default();
        let local = self
            .contexts
            .iter()
            .find(|c| c.name == context)
            .is_some_and(|c| c.local);
        let mut body = vec![say(
            "kube.in_namespace",
            &[
                ("namespace", ns.into()),
                ("context", context.as_str().into()),
            ],
        )];
        if !local {
            body.push(say(
                "kube.remote_cluster",
                &[("context", context.as_str().into())],
            ));
        }
        body.push(say(
            if force {
                "kube.force_delete_body"
            } else {
                "kube.delete_body"
            },
            &[],
        ));
        let (kind, owner) = (row.text("owner_kind"), row.text("owner_name"));
        body.push(if !kind.is_empty() && !owner.is_empty() {
            say(
                "kube.controlled_by",
                &[("kind", kind.into()), ("name", owner.into())],
            )
        } else {
            say("kube.no_controller", &[])
        });
        Some(Confirm {
            heading: say(
                if force {
                    "kube.force_delete_heading"
                } else {
                    "kube.delete_heading"
                },
                &[("name", name.into())],
            ),
            body: body.join("\n\n"),
            response: say(
                if force {
                    "kube.force_delete_response"
                } else {
                    "common.delete"
                },
                &[],
            ),
            ask: Ask {
                generation: self.generation,
                step: Step::Act(context.clone()),
                request: json!({"op": "kube", "what": "delete", "context": context, "server": self.server,
                                "namespace": ns, "name": name, "force": force}),
            },
            doing: say(
                if force {
                    "kube.force_deleting"
                } else {
                    "kube.deleting"
                },
                &[("name", name.into())],
            ),
        })
    }

    /// A pod's log followed in the dock (kube_follow logs): its default container's, else its first not an init one.
    pub fn logs_request(&self, row: usize, previous: bool) -> Option<(String, Value)> {
        let row = self.table.rows.get(row)?;
        let containers: Vec<(&str, bool)> = row.obj["containers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                (
                    c["name"].as_str().unwrap_or_default(),
                    c["init"].as_bool().unwrap_or(false),
                )
            })
            .collect();
        let default = row.text("default");
        let container = containers
            .iter()
            .find(|(n, _)| *n == default)
            .or_else(|| containers.iter().find(|(_, init)| !init))
            .or(containers.first())?
            .0;
        Some((
            row.text("name").to_owned(),
            json!({"op": "kube_follow", "what": "logs", "context": self.context, "server": self.server,
                   "namespace": row.text("namespace"), "pod": row.text("name"), "container": container,
                   "previous": previous}),
        ))
    }

    /// The pod's running containers' shell, as the dock opens one (kubectl exec -it, run by the host's terminal op).
    pub fn shell_request(&self, row: usize) -> Option<(String, Value)> {
        let row = self.table.rows.get(row)?;
        let container = row.obj["containers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["init"].as_bool() != Some(true))
            .map(|c| c["name"].as_str().unwrap_or_default())
            .find(|n| *n == row.text("default"))
            .or_else(|| {
                row.obj["containers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|c| c["init"].as_bool() != Some(true))
                    .and_then(|c| c["name"].as_str())
            })?
            .to_owned();
        Some((
            row.text("name").to_owned(),
            json!({"op": "kube", "what": "exec", "context": self.context, "server": self.server,
                   "namespace": row.text("namespace"), "name": row.text("name"), "container": container}),
        ))
    }
}

impl ResourceView for Kube {
    fn title(&self) -> String {
        say("window.kubernetes", &[])
    }

    fn hidden_setting(&self) -> &'static str {
        HIDDEN_SETTING
    }

    fn contexts(&self) -> (Vec<String>, Option<String>) {
        (
            self.contexts.iter().map(|c| c.name.clone()).collect(),
            self.context.clone(),
        )
    }

    fn context_tip(&self) -> String {
        say("kube.context_tip", &[])
    }

    fn read_contexts(&mut self, host: &str) -> Ask {
        self.status_reading = say("kube.connecting", &[("context", host.into())]);
        self.next(kube("contexts"), Step::Contexts)
    }

    fn switch(&mut self, name: &str) -> (Ask, Map<String, Value>) {
        let ask = self.switch_to(name, None);
        let change = Map::from_iter([
            ("kube_context".into(), json!(self.context)),
            ("kube_context_server".into(), json!(self.server)),
        ]);
        (ask, change)
    }

    fn reload(&mut self) -> Option<Ask> {
        match self.screen {
            Some(Screen::Table | Screen::Home | Screen::Fault(_)) if self.context.is_some() => {
                if matches!(self.screen, Some(Screen::Fault(_))) && self.sections.is_empty() {
                    let name = self.context.clone()?;
                    return Some(self.switch_to(&name, self.ns_shown.clone()));
                }
                Some(self.load(true))
            }
            _ => None,
        }
    }

    fn answer(&mut self, ask: &Ask, reply: &Value, settings: &Map<String, Value>) -> Option<Ask> {
        match &ask.step {
            Step::Act(context) => {
                if reply["removed"].as_bool() == Some(true) {
                    self.removed();
                    return None;
                }
                if self.context.as_deref() != Some(context) {
                    return None;
                }
                let said = reply["said"]
                    .as_str()
                    .or(reply["error"].as_str())
                    .unwrap_or_default();
                self.table.set_note(said.to_owned());
                Some(self.load(false))
            }
            Step::Details(key) => {
                if reply["removed"].as_bool() == Some(true) {
                    self.removed();
                    return None;
                }
                if let Some(d) = self.details.as_mut().filter(|d| &d.key == key) {
                    d.text = Some(
                        reply["text"]
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| {
                                format!("# {}\n", reply["error"].as_str().unwrap_or_default())
                            }),
                    );
                    d.file = reply["file"].as_str().unwrap_or("object.yaml").to_owned();
                }
                None
            }
            _ if ask.generation != self.generation => None,
            Step::Contexts => {
                let last = settings
                    .get("kube_context")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                self.got_contexts(reply, last.as_deref())
            }
            Step::Connect => self.connected(reply),
            Step::List => {
                self.listed(reply, settings);
                None
            }
            Step::Summary => {
                self.summarized(reply);
                None
            }
        }
    }

    fn side_rows(&self) -> Vec<SideRow> {
        let page = self.page();
        let mut out = vec![];
        let sections: Vec<Section> = if self.sections.is_empty() {
            vec![Section {
                title: "Home".into(),
                icon: String::new(),
                pages: vec![Page::home()],
            }]
        } else {
            self.sections.clone()
        };
        for s in &sections {
            let listed: Vec<&Page> = s
                .pages
                .iter()
                .filter(|p| !p.optional || p.served)
                .filter(|p| p.resource != "nodes" || self.node_count > 1 || page.same(p))
                .collect();
            if listed.is_empty() {
                continue;
            }
            let row = |p: &Page, nested: bool, icon: Option<String>| SideRow::Page {
                key: p.key(),
                title: p.title.clone(),
                enabled: p.served,
                tip: (!p.served).then(|| {
                    say(
                        "kube.not_served",
                        &[
                            ("context", self.context.clone().unwrap_or_default().into()),
                            ("kind", p.title.clone().into()),
                        ],
                    )
                }),
                selected: page.same(p),
                nested,
                icon,
            };
            if s.single() {
                out.push(row(
                    listed[0],
                    false,
                    Some(s.icon.clone()).filter(|i| !i.is_empty()),
                ));
                continue;
            }
            let folded = self.folded.contains(&s.title);
            out.push(SideRow::Head {
                title: s.title.clone(),
                icon: s.icon.clone(),
                folded: Some(folded),
            });
            if !folded {
                out.extend(listed.into_iter().map(|p| row(p, true, None)));
            }
        }
        out
    }

    fn pick_page(&mut self, key: &str) -> Option<Ask> {
        let page = self
            .sections
            .iter()
            .flat_map(|s| &s.pages)
            .find(|p| p.key() == key)
            .cloned()?;
        if self.page.as_ref().is_some_and(|p| p.same(&page)) || !page.served {
            return None;
        }
        self.page = Some(page);
        self.details = None;
        self.table.selected = None;
        self.context.as_ref()?;
        Some(self.load(false))
    }

    fn fold(&mut self, title: &str) -> Option<Map<String, Value>> {
        if !self.folded.remove(title) {
            self.folded.insert(title.to_owned());
        }
        Some(Map::from_iter([("kube_folded".into(), json!(self.folded))]))
    }

    fn screen(&self) -> Screen {
        self.screen.clone().unwrap_or(Screen::Reading)
    }

    fn table(&self) -> &Table {
        &self.table
    }

    fn table_mut(&mut self) -> &mut Table {
        &mut self.table
    }

    fn shown(&self) -> Vec<usize> {
        self.table.shown(|r| self.ns_keeps(r))
    }

    fn choices(&self, column: usize) -> Vec<Choice> {
        self.table.choices(column, |r| self.ns_keeps(r))
    }

    /// The Node column only on a cluster of more than one node.
    fn column_shown(&self, column: usize) -> bool {
        self.table
            .columns
            .get(column)
            .is_none_or(|c| c.title != "Node" || self.node_count > 1)
    }

    fn status(&self) -> String {
        match &self.screen {
            Some(Screen::Table) => {
                let shown = self.shown().len();
                let page = self.page();
                self.table.status(
                    shown,
                    self.table.rows.len(),
                    &page.what(),
                    |count| {
                        if self.ns_shown.is_some() && page.namespaced {
                            say(
                                "kube.in_namespaces",
                                &[
                                    ("shown", count.into()),
                                    ("namespaces", self.ns_summary().into()),
                                ],
                            )
                        } else {
                            count
                        }
                    },
                    &self.metrics_note,
                )
            }
            Some(Screen::Home) => [
                self.table.noted().unwrap_or_default(),
                self.metrics_note.as_str(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
            _ => self.status_reading.clone(),
        }
    }

    fn details(&self) -> Option<&Details> {
        self.details.as_ref()
    }

    /// A row picked: shown beside the table, its YAML asked of the host (a Secret's: its keys' names only).
    fn select(&mut self, row: usize) -> Option<Ask> {
        let row = self.table.rows.get(row)?.clone();
        let page = self.page();
        let (name, ns) = (
            row.text("name").to_owned(),
            row.text("namespace").to_owned(),
        );
        let kind = page
            .title
            .strip_suffix('s')
            .unwrap_or(&page.title)
            .to_owned();
        let key = format!("{ns}/{name}");
        self.table.selected = Some(key.clone());
        if self.details.as_ref().is_some_and(|d| d.key == key) {
            return None;
        }
        self.details = Some(Details {
            key: key.clone(),
            title: if ns.is_empty() {
                format!("{kind} {name}")
            } else {
                format!("{kind} {name} · {ns}")
            },
            text: None,
            file: "object.yaml".into(),
        });
        let mut msg = kube("yaml");
        page.reference(&mut msg);
        msg["name"] = json!(name);
        msg["namespace"] = if ns.is_empty() {
            Value::Null
        } else {
            json!(ns)
        };
        Some(self.ask(msg, Step::Details(key)))
    }

    fn selected_row(&self) -> Option<usize> {
        let picked = self.table.selected.as_ref()?;
        self.table
            .rows
            .iter()
            .position(|r| &format!("{}/{}", r.text("namespace"), r.text("name")) == picked)
    }

    fn hide_details(&mut self) {
        self.details = None;
        self.table.selected = None;
    }

    /// A pod's row ends with its logs, a shell, and ⋮ (Delete, Force delete); no other kind's has buttons.
    fn row_buttons(&self, _row: usize) -> RowButtons {
        if !self.page().is_pods() {
            return RowButtons::default();
        }
        RowButtons {
            logs: true,
            shell: true,
            menu: vec![
                ("delete".into(), say("common.delete", &[])),
                ("force-delete".into(), say("kube.force_delete", &[])),
            ],
        }
    }

    fn act(&mut self, row: usize, action: &str) -> Act {
        match action {
            "logs" => self
                .logs_request(row, false)
                .map_or(Act::Nothing, |(t, r)| Act::Logs(t, r)),
            "shell" => self
                .shell_request(row)
                .map_or(Act::Nothing, |(t, r)| Act::Shell(t, r)),
            "delete" | "force-delete" => self
                .ask_delete(row, action == "force-delete")
                .map_or(Act::Nothing, Act::Confirm),
            _ => Act::Nothing,
        }
    }

    fn cell_link(&self, column: usize) -> bool {
        self.table
            .columns
            .get(column)
            .is_some_and(|c| c.kind.as_deref() == Some("namespace"))
    }

    fn link(&mut self, row: usize, column: usize) -> Option<Ask> {
        let ns = self.table.rows.get(row)?.cell(column).to_owned();
        (!ns.is_empty()).then(|| self.set_namespace(&ns)).flatten()
    }
}

/// A pod's containers as its Containers cell draws them (KubeSquares): each one's look (ok, starting, restarted, bad,
/// done), init containers first; the tooltip naming each and its state.
pub fn squares(row: &Row) -> (Vec<String>, String) {
    let list: Vec<&Value> = row.obj["containers"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let looks = list
        .iter()
        .map(|c| c["look"].as_str().unwrap_or("done").to_owned())
        .collect();
    let tip = list
        .iter()
        .map(|c| {
            let name = c["name"].as_str().unwrap_or_default();
            let name = if c["init"].as_bool() == Some(true) {
                say("kube.init_container", &[("name", name.into())])
            } else {
                name.to_owned()
            };
            format!("{name}: {}", c["words"].as_str().unwrap_or_default())
        })
        .collect::<Vec<_>>()
        .join("\n");
    (looks, tip)
}

/// Cores as Home says them (kube_fmt_cores).
pub fn fmt_cores(n: Option<f64>) -> String {
    n.map_or("N/A".into(), |n| format!("{n:.2}"))
}

/// Bytes as IEC (1.2GiB), as wording.format_bytes(n, "iec") says them.
pub fn fmt_bytes(n: Option<f64>) -> String {
    let Some(n) = n else {
        return "N/A".into();
    };
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n.max(0.);
    let mut i = 0;
    while v >= 1024. && i < units.len() - 1 {
        v /= 1024.;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0}B")
    } else {
        format!("{v:.1}{}", units[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connected_view() -> Kube {
        let mut k = Kube::new(&Map::new());
        let ask = k.read_contexts("local");
        let ask = k
            .answer(&ask, &json!({"contexts": [
                {"name": "kind-a", "server": "https://127.0.0.1:1", "current": false, "local": true},
                {"name": "prod", "server": "https://p", "current": true, "local": false}]}), &Map::new())
            .unwrap();
        assert_eq!(ask.request["what"], "connect");
        assert_eq!(k.context.as_deref(), Some("prod"));
        let next = k
            .answer(&ask, &json!({"namespaces": ["shop", "jobs", "kube-system"], "nodes": 1,
                "sections": [
                    {"title": "Home", "icon": "h", "pages": [{"title": "Home", "resource": "home", "source": "summary", "namespaced": true, "served": true}]},
                    {"title": "Nodes", "icon": "n", "pages": [{"title": "Nodes", "resource": "nodes", "namespaced": false, "served": true}]},
                    {"title": "Workloads", "icon": "w", "pages": [
                        {"title": "Pods", "resource": "pods", "namespaced": true, "served": true},
                        {"title": "ScaledObjects", "resource": "scaledobjects", "namespaced": true, "served": false, "optional": true},
                        {"title": "CronJobs", "resource": "cronjobs", "namespaced": true, "served": false}]}]}), &Map::new())
            .unwrap();
        assert_eq!(next.request["what"], "summary");
        k
    }

    #[test]
    fn the_sidebar_hides_one_node_and_unserved_optional_kinds() {
        let k = connected_view();
        let titles: Vec<String> = k
            .side_rows()
            .iter()
            .map(|r| match r {
                SideRow::Head { title, .. } => format!("#{title}"),
                SideRow::Page { title, enabled, .. } => {
                    format!("{title}{}", if *enabled { "" } else { "~" })
                }
            })
            .collect();
        assert_eq!(titles, ["Home", "#Workloads", "Pods", "CronJobs~"]);
    }

    #[test]
    fn namespaces_tick_all_while_all_are_shown() {
        let mut k = connected_view();
        let (all, checks) = k.ns_checks();
        assert!(all && checks.iter().all(|c| c.on));
        assert_eq!(checks[0].name, "jobs");
        k.ns_toggle("kube-system", false);
        assert_eq!(k.ns_summary(), "jobs, shop");
        k.ns_toggle("kube-system", true);
        assert_eq!(k.ns_shown, None);
        k.ns_all(false);
        assert_eq!(k.ns_summary(), "0 namespaces");
    }

    #[test]
    fn a_pod_delete_names_its_remote_cluster_and_controller() {
        let mut k = connected_view();
        let ask = k.pick_page("pods").unwrap();
        let none = k.answer(
            &ask,
            &json!({"columns": [{"title": "Name", "kind": "name"}],
            "rows": [{"cells": ["web-1"], "keys": ["web-1"], "name": "web-1", "namespace": "shop",
                      "owner_kind": "ReplicaSet", "owner_name": "web-7f"}]}),
            &Map::new(),
        );
        assert!(none.is_none());
        let Act::Confirm(c) = k.act(0, "force-delete") else {
            panic!()
        };
        assert_eq!(c.heading, "Force delete pod web-1?");
        assert!(c.body.contains("remote cluster") && c.body.contains("ReplicaSet web-7f"));
        assert_eq!(c.ask.request["force"], true);
        assert_eq!(k.status(), "1 pods");
        let sent = k.confirmed(&c);
        let again = k
            .answer(
                &sent,
                &json!({"said": "pod \"web-1\" deleted"}),
                &Map::new(),
            )
            .unwrap();
        assert_eq!(again.request["what"], "list");
        assert!(k.status().starts_with("pod \"web-1\" deleted"));
    }

    #[test]
    fn a_removed_context_stops_the_view() {
        let mut k = connected_view();
        k.contexts_changed(&json!({"contexts": [{"name": "kind-a", "server": "x"}]}));
        assert_eq!(k.screen, Some(Screen::Removed));
    }

    #[test]
    fn bytes_are_iec() {
        assert_eq!(fmt_bytes(Some(1288490188.8)), "1.2GiB");
        assert_eq!(fmt_bytes(Some(512.)), "512B");
        assert_eq!(fmt_cores(None), "N/A");
    }
}
