//! ☰ → Kubernetes (kubeview.KubeView, GTK's resources::kube): a cluster's objects as Freelens lays them out, on the
//! frame Docker uses. The bar: the host's kubeconfig context and the namespaces shown (any set of them; a namespace
//! clicked shows only it). The sidebar: Freelens' categories, folded away by a click on their heading (remembered),
//! kinds the cluster doesn't serve dimmed, those only some clusters have listed only where they're served, Nodes only
//! on a cluster of more than one. The table: the kind's objects with Freelens' columns, kept live by a watch; a pod's
//! row ends with its logs, a shell and ⋮ (Delete, Force delete: asked first). Selecting a row shows its YAML, the names
//! in it of other objects links to them; Controlled By opens what controls it. The kubeconfig's contexts are followed
//! while it's open: the one shown going away (its cluster deleted) says so, and picks nothing else for you. Everything
//! is asked of the host picked in the window's host dropdown (the kube and kube_follow ops).

use std::{
    collections::{BTreeSet, HashMap},
    rc::Rc,
    time::Duration,
};

use client_core::{
    copy::say,
    kube_view::{self, Key},
    resources::{Column, Row},
    wire::types::{KubeContext, KubeContexts, KubeEnd, KubePage, KubeReply, KubeRow, KubeRows, KubeSection, KubeText},
};
use gpui::{AnyElement, Context, FontWeight, IntoElement, ParentElement, Styled, Window, div, px, svg};
use gpui_kit::ActiveTheme;

use super::{
    Body, Details, Frame, Link, RowAct, RowParts, Side, Square, Which,
    docker::{log_of, next_follow},
    dock::{Kind, Logs, Tab},
};
use super::{Item, OnPick, ResAsk, ResourcesHost};
use super::{DockerOps, KubeHomeOps, ResCore};

/// How often an unwatched list is read again while it's open (KUBE_REFRESH_S).
const REFRESH: Duration = Duration::from_secs(10);

/// The bar's lists: the contexts, the namespaces; the removed page's contexts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum KubeList {
    Context,
    Namespaces,
    Removed,
}

/// A scene's asks once the view's read (`--open kube:<context>[,<page resource>[,select|logs|shell|delete|owner]]`).
#[derive(Clone, Default)]
pub struct KubeScene {
    context: Option<String>,
    page: Option<String>,
    then: Option<String>,
    workload: Option<(String, String)>,
    namespace: Option<String>,
}

impl KubeScene {
    pub fn target(context: Option<String>, namespace: Option<String>, workload: Option<(String, String)>) -> Self {
        Self {
            context: context.filter(|s| !s.is_empty()),
            namespace: namespace.filter(|s| !s.is_empty()),
            page: workload.as_ref().map(|(resource, _)| resource.clone()),
            workload,
            ..Default::default()
        }
    }
}

pub struct KubeView {
    pub frame: Frame,
    pub host: Option<String>,
    host_name: String,
    contexts: Vec<KubeContext>,
    context: Option<String>,
    server: String,
    /// The context shown when it went from the kubeconfig: what the view says, till another's picked.
    removed: Option<String>,
    /// The kubeconfig had no context when it was read: the first one added is shown.
    none_yet: bool,
    sections: Vec<KubeSection>,
    /// Custom resources' pages opened from their definitions (after the definitions' row).
    custom: Vec<KubePage>,
    page: Option<KubePage>,
    namespaces: Vec<String>,
    /// The namespaces shown (None: all), and by cluster what each showed last.
    ns_shown: Option<Vec<String>>,
    ns_by_context: HashMap<Key, Option<Vec<String>>>,
    node_count: i64,
    /// The page's columns and rows as last read or watched, by id.
    columns: Vec<Column>,
    rows: HashMap<String, KubeRow>,
    /// The object shown beside the table (its id and version).
    pub inspected: Option<(String, String)>,
    /// By host: the cluster it showed last (this machine's is in the settings).
    last_context: HashMap<String, Key>,
    generation: u64,
    watch: Option<tokio::task::AbortHandle>,
    watch_fails: u32,
    contexts_follow: Option<tokio::task::AbortHandle>,
    /// Which contexts follow is the live one (an aborted one's queued answers aren't its).
    contexts_seq: u64,
    request_seq: u64,
    pub open_list: Option<KubeList>,
    scene: Option<KubeScene>,
    /// Home's samples, summary and what's drawn of it.
    pub home: super::kube_home::HomeState,
}

fn page_key(page: &KubePage) -> String {
    page.crd.clone().flatten().filter(|c| !c.is_empty()).unwrap_or_else(|| page.resource.clone())
}

fn is_home(page: &KubePage) -> bool {
    page.source.as_deref() == Some("summary")
}

pub trait KubeOps: ResCore {
    /// ☰ → Kubernetes (or its host caret): shown on host (else the one picked beside New session), on context (else the
    /// cluster shown there last, else the kubeconfig's current one); the contexts read again each time it opens.
    fn open_kube(&mut self, host: Option<String>, scene: Option<KubeScene>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = host.or_else(|| self.res_host_for_new()).or_else(|| self.res_local().clone()) else { return };
        if self.views().kube.is_none() {
            let mut frame = Self::res_frame(Which::Kube, window, cx);
            frame.folded = self.res_settings().kube_folded.clone().unwrap_or_default().into_iter().collect();
            self.views_mut().kube = Some(Box::new(KubeView {
                frame,
                host: None,
                host_name: String::new(),
                contexts: Vec::new(),
                context: None,
                server: String::new(),
                removed: None,
                none_yet: false,
                sections: Vec::new(),
                custom: Vec::new(),
                page: None,
                namespaces: Vec::new(),
                ns_shown: None,
                ns_by_context: HashMap::new(),
                node_count: 0,
                columns: Vec::new(),
                rows: HashMap::new(),
                inspected: None,
                last_context: HashMap::new(),
                generation: 0,
                watch: None,
                watch_fails: 0,
                contexts_follow: None,
                contexts_seq: 0,
                request_seq: 0,
                open_list: None,
                scene: None,
                home: Default::default(),
            }));
        }
        let name = self.res_host_name(&key);
        let asked = scene.as_ref().and_then(|s| s.context.clone());
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        k.scene = scene;
        if k.host.as_deref() != Some(key.as_str()) {
            k.leave_host();
            let terms = k.frame.forget();
            k.host = Some(key);
            k.host_name = name;
            self.res_close_terms(terms, cx);
        }
        self.res_present(Which::Kube, window, cx);
        self.kube_read_contexts(asked, cx);
        if self.views().kube.as_ref().is_some_and(|k| k.contexts_follow.is_none()) {
            self.kube_watch_contexts(cx);
        }
        cx.notify();
    }

    fn kube_closed(&mut self, _cx: &mut Context<Self>) {
        if let Some(k) = self.views_mut().kube.as_mut() {
            k.stop_all_watches();
            k.contexts_seq += 1;
            k.request_seq += 1;
            k.generation += 1;
            k.open_list = None;
            k.host = None;
        }
    }

    fn kube_reload(&mut self, quiet: bool, cx: &mut Context<Self>) {
        let Some(k) = self.views().kube.as_ref() else { return };
        // (the timer: only a list that isn't watched; the host's watch keeps a watched one live)
        if quiet && k.watch.is_some() {
            return;
        }
        // (Refresh: Home read now; a quiet tick leaves a Refresh still owed as it is)
        if !quiet && let Some(k) = self.views_mut().kube.as_mut() {
            k.home.fresh = true;
        }
        let Some(k) = self.views().kube.as_ref() else { return };
        if k.context.is_some() && k.page.is_some() {
            self.kube_load(quiet, false, cx);
        } else if !quiet {
            self.kube_read_contexts(None, cx);
        }
    }

    fn kube_try_again(&mut self, cx: &mut Context<Self>) {
        let Some(k) = self.views().kube.as_ref() else { return };
        match (k.context.clone(), !k.sections.is_empty()) {
            (Some(c), false) => self.kube_switch_context(&c, None, cx),
            (Some(_), true) => self.kube_load(false, true, cx),
            (None, _) => self.kube_read_contexts(None, cx),
        }
    }

    fn kube_here(&self) -> bool {
        self.views().kube.as_ref().is_some_and(|k| k.host.is_some() && k.host == self.res_local())
    }

    fn kube_current(&self) -> (String, String) {
        self.views().kube.as_ref().map(|k| (k.context.clone().unwrap_or_default(), k.server.clone())).unwrap_or_default()
    }

    /// The host's kubeconfig contexts read, the one wanted then picked and read; without kubectl there, what's missing.
    fn kube_read_contexts(&mut self, asked: Option<String>, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let Some(host) = k.host.clone() else { return };
        let name = k.host_name.clone();
        k.frame.reading(false, false, &say("kube.connecting", &[("context", name.as_str().into())]));
        k.request_seq += 1;
        let seq = k.request_seq;
        let h = host.clone();
        self.res_call_host::<_, KubeReply>(&host, kube_view::contexts(), cx, move |this, reply, cx| {
            let Some(k) = this.views_mut().kube.as_mut() else { return };
            if k.host.as_deref() != Some(h.as_str()) || k.request_seq != seq {
                return;
            }
            match reply {
                Err(e) => k.frame.show_error(&name, &e, "", "", ""),
                Ok(r) if r.missing.is_some() => k.frame.show_missing(r.missing.as_ref().expect("missing")),
                Ok(r) => {
                    k.frame.read();
                    this.kube_got_contexts(r.contexts.unwrap_or_default(), r.r#where.unwrap_or_default(), asked, r.error, cx);
                }
            }
            cx.notify();
        });
    }

    fn kube_got_contexts(&mut self, contexts: Vec<KubeContext>, place: String, asked: Option<String>, error: Option<String>, cx: &mut Context<Self>) {
        self.kube_set_contexts(contexts);
        let here = self.kube_here();
        let (last_ctx, last_server) = (self.res_settings().kube_context.clone(), self.res_settings().kube_context_server.clone());
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let names = k.contexts.len();
        let error = error.filter(|e| !e.is_empty());
        k.none_yet = names == 0 && error.is_none();
        if let Some(e) = error {
            return k.frame.say(format!("{}: {e}", k.host_name));
        }
        match kube_view::context_issue(&k.contexts, asked.as_deref(), k.context.as_deref(), k.removed.as_deref(), &place, &mut k.rows) {
            Some(kube_view::ContextIssue::LostCurrent) => return self.kube_cluster_removed(cx),
            Some(kube_view::ContextIssue::RemovedPicker(status)) => {
                k.frame.body = Body::Own("removed");
                return k.frame.say(status);
            }
            Some(kube_view::ContextIssue::Unavailable(reason)) => {
                k.scene = None;
                if names == 0 && asked.is_none() && k.context.is_none() {
                    k.frame.body = Body::Empty;
                    return k.frame.say(reason);
                }
                return self.kube_clear_context(asked, reason, cx);
            }
            None => {}
        }
        let last = if here { last_ctx.map(|c| (c, last_server.unwrap_or_default())) } else { k.host.as_ref().and_then(|h| k.last_context.get(h).cloned()) };
        // (the context shown, if there is one and it's still there: kept)
        let shown = k.context.clone().filter(|c| asked.is_none() && k.contexts.iter().any(|x| &x.name == c));
        let want = shown.clone().or_else(|| kube_view::pick_context(&k.contexts, asked.as_deref(), last.as_ref(), true));
        match (want, shown) {
            (Some(w), Some(s)) if w == s => {
                if let Some(page) = k.scene.as_mut().and_then(|s| s.page.take()) {
                    if k.sections.is_empty() {
                        if let Some(scene) = &mut k.scene {
                            scene.page = Some(page);
                        }
                        self.kube_switch_context(&w, None, cx);
                    } else {
                        self.kube_pick_page(&page, cx);
                    }
                } else {
                    self.kube_load(true, false, cx);
                }
            }
            (Some(w), _) => self.kube_switch_context(&w, None, cx),
            _ => {}
        }
    }

    /// The host's contexts as they are now; what was kept of one that's gone let go of.
    fn kube_set_contexts(&mut self, contexts: Vec<KubeContext>) {
        let here = self.kube_here();
        let (last_ctx, last_server) = (self.res_settings().kube_context.clone(), self.res_settings().kube_context_server.clone());
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let keys: Vec<Key> = contexts.iter().map(kube_view::key_of).collect();
        let gone: Vec<Key> = k.contexts.iter().map(kube_view::key_of).filter(|x| !keys.contains(x)).collect();
        let mut forget_saved = false;
        for key in gone {
            k.ns_by_context.remove(&key);
            if here {
                forget_saved |= last_ctx.as_deref() == Some(key.0.as_str()) && last_server.clone().unwrap_or_default() == key.1;
            } else if let Some(h) = k.host.clone()
                && k.last_context.get(&h) == Some(&key)
            {
                k.last_context.remove(&h);
            }
        }
        k.contexts = contexts;
        if forget_saved {
            self.res_save_setting(|s| {
                s.kube_context = None;
                s.kube_context_server = None;
            });
        }
    }

    /// The host's kubeconfig followed while the view's open (tools add and delete clusters as they go): its host sends
    /// the contexts each time they change. The connection dropped: followed again in a while.
    fn kube_watch_contexts(&mut self, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let Some(host) = k.host.clone() else { return };
        k.contexts_seq += 1;
        let seq = k.contexts_seq;
        let h = host.clone();
        let handle = self.res_follow(&host, kube_view::follow_contexts(), cx, move |this, item, cx| {
            if this.views().kube.as_ref().is_none_or(|k| k.host.as_deref() != Some(h.as_str()) || k.contexts_seq != seq) {
                return false;
            }
            match item {
                Ok(frame) if frame.op == "kube_contexts" => {
                    if let Ok(c) = frame.decode::<KubeContexts>() {
                        this.kube_contexts_changed(c.contexts.unwrap_or_default(), c.r#where.unwrap_or_default(), cx);
                    }
                    cx.notify();
                    true
                }
                _ => {
                    if let Some(k) = this.views_mut().kube.as_mut() {
                        k.contexts_follow = None;
                    }
                    let h = h.clone();
                    cx.spawn(async move |weak, cx| {
                        cx.background_executor().timer(Duration::from_secs(5)).await;
                        let _ = weak.update(cx, |this, cx| {
                            if this.res_is_open(Which::Kube) && this.views().kube.as_ref().is_some_and(|k| k.host.as_deref() == Some(h.as_str()) && k.contexts_follow.is_none()) {
                                this.kube_watch_contexts(cx);
                            }
                        });
                    })
                    .detach();
                    false
                }
            }
        });
        if let Some(k) = self.views_mut().kube.as_mut() {
            k.contexts_follow = Some(handle);
        }
    }

    /// The contexts changed: the pickers keep up; the one shown gone, so is its cluster (removed). None shown yet, as
    /// there was none: the one wanted picked.
    fn kube_contexts_changed(&mut self, contexts: Vec<KubeContext>, place: String, cx: &mut Context<Self>) {
        if !self.res_is_open(Which::Kube) {
            return;
        }
        let before = self.kube_current();
        let Some(k) = self.views().kube.as_ref() else { return };
        let had = k.context.is_some();
        let gone = had && !contexts.iter().any(|c| kube_view::key_of(c) == before);
        let empty = contexts.is_empty();
        if !had && k.removed.is_none() && !empty && k.none_yet {
            return self.kube_got_contexts(contexts, place, None, None, cx);
        }
        let removed = k.removed.is_some();
        self.kube_set_contexts(contexts);
        if gone {
            self.kube_cluster_removed(cx);
        } else if empty && !removed {
            let place = if place.is_empty() { say("kube.no_kubeconfig", &[]) } else { place };
            if let Some(k) = self.views_mut().kube.as_mut() {
                k.frame.say(say("kube.no_context", &[("where", place.into())]));
            }
        }
    }

    /// The context shown went from the kubeconfig: everything read from it let go of; the view says it was removed,
    /// with the contexts there are to pick from. No other is picked for you.
    fn kube_cluster_removed(&mut self, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let Some(name) = k.context.clone() else { return };
        let reason = say("kube.removed_status", &[("context", name.as_str().into())]);
        self.kube_clear_context(Some(name), reason, cx);
    }

    fn kube_clear_context(&mut self, name: Option<String>, reason: String, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        k.stop_watch();
        k.page = None;
        k.custom.clear();
        k.namespaces.clear();
        let had_context = k.context.is_some();
        let previous = k.context.take().or_else(|| name.clone());
        let missing_config = k.none_yet && name.is_some() && !had_context;
        let heading = kube_view::context_heading(missing_config, name.is_some(), &reason);
        k.removed = if missing_config { None } else { name.or_else(|| previous.clone()) };
        k.server.clear();
        k.sections.clear();
        k.generation += 1;
        k.rows.clear();
        k.home.forget();
        k.frame.hide_details();
        k.frame.clear();
        // (its logs' and shells' tabs: what they ran is stopped, and they say so)
        let terms = previous.map(|old| k.frame.dock.gone(&old, &say("kube.removed_state", &[]))).unwrap_or_default();
        k.frame.read();
        k.frame.body = match heading {
            None => Body::Empty,
            Some(title) if missing_config => Body::Error { title, why: String::new(), fix: String::new(), said: String::new(), more: false },
            Some(_) => Body::Own("removed"),
        };
        k.frame.say(reason);
        self.res_close_terms(terms, cx);
        cx.notify();
    }

    /// A context's sidebar, namespaces and nodes read, then the page; the table fades meanwhile. It shows namespaces,
    /// else those it showed last time.
    fn kube_switch_context(&mut self, name: &str, namespaces: Option<Vec<String>>, cx: &mut Context<Self>) {
        let here = self.kube_here();
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        if !k.contexts.iter().any(|c| c.name == name) {
            return;
        }
        k.stop_watch();
        let server = k.contexts.iter().find(|c| c.name == name).and_then(|c| c.server.clone()).unwrap_or_default();
        k.context = Some(name.to_owned());
        k.server = server.clone();
        k.removed = None;
        k.sections.clear();
        k.custom.clear();
        k.namespaces.clear();
        let key = (name.to_owned(), server.clone());
        let shown = namespaces.or_else(|| k.ns_by_context.get(&key).cloned().flatten());
        k.ns_shown = shown.clone();
        k.ns_by_context.insert(key.clone(), shown);
        k.generation += 1;
        k.watch_fails = 0;
        let seq = k.generation;
        k.frame.clear();
        // (the last cluster's Home not shown while this one connects)
        k.home.forget();
        if matches!(k.frame.body, Body::Own("home")) {
            k.frame.body = Body::Empty;
        }
        k.sync_namespaces();
        if !here && let Some(h) = k.host.clone() {
            k.last_context.insert(h, key.clone());
        }
        k.frame.hide_details();
        let terms = k.frame.dock.close_all();
        k.frame.reading(false, true, &say("kube.connecting", &[("context", name.into())]));
        let host = k.host.clone().unwrap_or_default();
        self.res_close_terms(terms, cx);
        if here {
            self.res_save_setting(|s| {
                s.kube_context = Some(key.0.clone());
                s.kube_context_server = Some(key.1.clone());
            });
        }
        let name = name.to_owned();
        self.res_call_host::<_, KubeReply>(&host, kube_view::connect(&name, &server), cx, move |this, reply, cx| {
            let Some(k) = this.views_mut().kube.as_mut() else { return };
            if k.generation != seq {
                return;
            }
            match reply {
                Err(e) => k.frame.show_error(&name, &e, "", "", ""),
                Ok(r) => {
                    if let Some(dep) = &r.missing {
                        k.frame.show_missing(dep);
                    } else if r.removed == Some(true) {
                        this.kube_cluster_removed(cx);
                    } else if !k.failed(&name, r.fault.clone(), r.error.clone()) {
                        this.kube_connected(r.sections.unwrap_or_default(), r.namespaces.unwrap_or_default(), r.nodes.and_then(|n| n.as_i64()).unwrap_or(0), cx);
                    }
                }
            }
            cx.notify();
        });
    }

    fn kube_connected(&mut self, sections: Vec<KubeSection>, namespaces: Vec<String>, nodes: i64, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        k.sections = sections;
        k.namespaces = namespaces.into_iter().filter(|n| !n.is_empty()).collect();
        k.node_count = nodes;
        // (the page shown, if this cluster serves it, or a scene's; else Home, else its pods)
        let served = |p: &KubePage| p.served != Some(false);
        let all: Vec<KubePage> = k.sections.iter().flat_map(|x| x.pages.iter().flatten().cloned()).collect();
        let asked = k.scene.as_mut().and_then(|s| s.page.take());
        let keep = asked
            .and_then(|a| all.iter().find(|q| page_key(q) == a && served(q)).cloned())
            .or_else(|| k.page.as_ref().and_then(|p| all.iter().find(|q| page_key(q) == page_key(p) && served(q)).cloned()));
        k.page = keep.or_else(|| all.iter().find(|q| is_home(q)).cloned()).or_else(|| all.iter().find(|q| q.resource == "pods").cloned());
        k.fill_side();
        k.sync_namespaces();
        k.update_nodes();
        self.kube_load(false, true, cx);
    }

    fn kube_page(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let Some(page) = k.find_page(key) else { return };
        k.page = Some(page);
        k.frame.page = key.to_owned();
        k.update_nodes();
        self.kube_load(false, true, cx);
    }

    fn kube_pick_page(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(k) = self.views_mut().kube.as_mut() {
            k.frame.hide_details();
        }
        self.kube_page(key, cx);
    }

    // ---- namespaces

    /// These namespaces' objects shown (None: every namespace's): the list has them all already, so the table's
    /// filtered.
    fn kube_show_namespaces(&mut self, names: Option<Vec<String>>, cx: &mut Context<Self>) {
        let q = self.res_query(Which::Kube, cx);
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        k.ns_shown = names.clone();
        if let Some(c) = k.context.clone() {
            let key = (c, k.server.clone());
            k.ns_by_context.insert(key, names);
        }
        k.sync_namespaces();
        // (Home's totals are the host's to add up again)
        if k.page.as_ref().is_some_and(is_home) {
            return self.kube_load(false, true, cx);
        }
        k.frame.update_status(&q);
        cx.notify();
    }

    /// Only ns's objects (a namespace clicked or opened); None: every namespace's. From a kind that isn't in
    /// namespaces (the Namespaces page), its pods.
    fn kube_set_namespace(&mut self, ns: Option<String>, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let namespaced = k.page.as_ref().is_some_and(|p| p.namespaced == Some(true));
        if namespaced {
            return self.kube_show_namespaces(ns.map(|n| vec![n]), cx);
        }
        k.ns_shown = ns.map(|n| vec![n]);
        if let Some(c) = k.context.clone() {
            let key = (c, k.server.clone());
            let shown = k.ns_shown.clone();
            k.ns_by_context.insert(key, shown);
        }
        k.sync_namespaces();
        self.kube_pick_page("pods", cx);
    }

    // ---- a page's objects

    /// The page's objects read (switch: another kind or context, so the table fades till they're in).
    fn kube_load(&mut self, quiet: bool, switch: bool, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let (Some(context), Some(page), Some(host)) = (k.context.clone(), k.page.clone(), k.host.clone()) else {
            k.frame.pending = None;
            return;
        };
        k.generation += 1;
        k.watch_fails = 0;
        let seq = k.generation;
        let server = k.server.clone();
        k.stop_watch();
        if is_home(&page) {
            return self.kube_read_summary(quiet, switch, seq, cx);
        }
        k.home.clear_hover();
        k.frame.reading(quiet, switch, &say("kube.reading", &[("kind", page.title.to_lowercase().as_str().into()), ("context", context.as_str().into())]));
        cx.notify();
        self.res_call_host::<_, KubeReply>(&host, kube_view::list(&context, &server, &page), cx, move |this, reply, cx| {
            if this.views().kube.as_ref().is_none_or(|k| k.generation != seq) {
                return;
            }
            match reply {
                Err(e) => {
                    if let Some(k) = this.views_mut().kube.as_mut() {
                        k.frame.pending = None;
                        k.frame.show_error(&context, &e, "", "", "");
                    }
                }
                Ok(r) => this.kube_listed(&context, page, seq, r, cx),
            }
            cx.notify();
        });
    }

    fn kube_listed(&mut self, context: &str, mut page: KubePage, seq: u64, r: KubeReply, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        // (not read: an object asked to be picked once it's in isn't picked by a later read)
        if r.missing.is_some() || r.removed == Some(true) || r.fault.is_some() || r.error.as_ref().is_some_and(|e| !e.is_empty()) {
            k.frame.pending = None;
        }
        if let Some(dep) = &r.missing {
            return k.frame.show_missing(dep);
        }
        if r.removed == Some(true) {
            return self.kube_cluster_removed(cx);
        }
        if k.failed(context, r.fault.clone(), r.error.clone()) {
            return;
        }
        // (a custom resource's, as its definition names it there)
        if let Some(p) = &r.page
            && page.crd.clone().flatten().is_some()
        {
            page.title = p.title.clone();
            page.namespaced = p.namespaced;
            if let Some(c) = k.custom.iter_mut().find(|c| page_key(c) == page_key(&page)) {
                *c = page.clone();
            }
            k.page = Some(page.clone());
        }
        k.columns = r.columns.iter().flatten().map(|c| Column { title: c.title.clone(), kind: c.kind.clone().flatten() }).collect();
        let fresh = k.frame.table_page().as_deref() != Some(page_key(&page).as_str());
        self.kube_show(&page, r.rows.unwrap_or_default(), r.metrics.flatten(), cx);
        if let Some(k) = self.views_mut().kube.as_mut() {
            if page.resource == "events" && fresh {
                k.frame.sort_by("Last Seen");
            }
            k.update_nodes();
        }
        self.kube_watch_page(seq, page, cx);
    }

    /// Rows in the table (read or watched), the object selected kept selected (or the one an owner link asked for).
    fn kube_show(&mut self, page: &KubePage, rows: Vec<KubeRow>, metrics: Option<bool>, cx: &mut Context<Self>) {
        let q = self.res_query(Which::Kube, cx);
        let saved = self.res_settings().kube_filters.clone().and_then(|mut all| all.remove(&page_key(page)));
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let now = client_core::rt::now();
        let shown: Vec<Row> = rows.iter().map(|r| Row::kube(r, now)).collect();
        k.rows = rows.into_iter().map(|r| (kube_view::row_id(r.namespace.as_deref().unwrap_or(""), &r.name), r)).collect();
        let metered = page.resource == "pods" || page.resource == "nodes";
        k.frame.extra = if metered && metrics == Some(false) { say("kube.no_metrics", &[]) } else { String::new() };
        k.sync_namespaces();
        let pending = k.frame.pending.clone();
        let missed = k.frame.show_rows(&page_key(page), &page.title.to_lowercase(), k.columns.clone(), shown, saved.as_ref(), &q);
        if missed && let Some(id) = pending {
            let owner = id.rsplit('/').next().unwrap_or(&id).to_owned();
            let context = k.context.clone().unwrap_or_default();
            k.frame.set_note(&say("kube.owner_missing", &[("owner", owner.as_str().into()), ("kind", page.title.to_lowercase().as_str().into()), ("context", context.as_str().into())]), &q);
        } else if let Some(id) = k.frame.selected() {
            // (the one selected: its YAML read again if it changed (its version), gone with it if it's gone)
            if !k.rows.contains_key(&id) {
                k.frame.hide_details();
                k.inspected = None;
            } else if pending.is_some() || k.frame.details.is_some() {
                self.kube_select(&id, pending.is_none(), cx);
            }
        }
        // (a scene's ask, once its rows are in)
        let then = self.views_mut().kube.as_mut().and_then(|k| k.scene.as_mut().and_then(|s| s.then.take()));
        if let Some(then) = then {
            let first = self.views().kube.as_ref().and_then(|k| k.frame.first_id(&q));
            if let Some(id) = first {
                match then.as_str() {
                    "select" => self.res_select(Which::Kube, &id, cx),
                    "logs" => self.kube_logs(&id, cx),
                    "delete" => self.kube_ask_delete(&id, false, cx),
                    "owner" => self.kube_go_to_owner(&id, cx),
                    _ => {}
                }
            }
        }
    }

    /// The page's kind watched (not Secrets: their values would come with them; nor Helm's releases): its host sends
    /// the rows whole as they change. Ended: watched again after a second, after 5 s if it failed; after three
    /// failures in a row, read every so often instead (the timer), and said so.
    fn kube_watch_page(&mut self, seq: u64, page: KubePage, cx: &mut Context<Self>) {
        let open = self.res_is_open(Which::Kube);
        let Some(k) = self.views().kube.as_ref() else { return };
        if page.source.as_deref() != Some("kubectl") || k.generation != seq || !open {
            return;
        }
        let (context, server) = self.kube_current();
        let Some(host) = k.host.clone() else { return };
        let mut seen = false;
        let watched = page.clone();
        let handle = self.res_follow(&host, kube_view::watch(&context, &server, &page), cx, move |this, item, cx| {
            if this.views().kube.as_ref().is_none_or(|k| k.generation != seq) {
                return false;
            }
            match item {
                Ok(frame) if frame.op == "kube_rows" => {
                    seen = true;
                    if let Ok(r) = frame.decode::<KubeRows>() {
                        if let Some(k) = this.views_mut().kube.as_mut() {
                            k.watch_fails = 0;
                        }
                        this.kube_show(&watched, r.rows.unwrap_or_default(), r.metrics.flatten(), cx);
                        if let Some(note) = r.note.filter(|n| !n.is_empty()) {
                            this.res_note(Which::Kube, &note, cx);
                        }
                    }
                    cx.notify();
                    true
                }
                other => {
                    let end = match &other {
                        Ok(frame) if frame.op == "kube_end" => frame.decode::<KubeEnd>().ok(),
                        _ => None,
                    };
                    if let Some(k) = this.views_mut().kube.as_mut() {
                        k.watch = None;
                    }
                    if end.as_ref().is_some_and(|e| e.removed == Some(true)) {
                        this.kube_cluster_removed(cx);
                        return false;
                    }
                    let code = end.as_ref().and_then(|e| e.code.as_ref()).and_then(|c| c.as_i64()).unwrap_or(i64::from(other.is_err()));
                    let failed = code != 0 && !seen;
                    if failed {
                        let fails = this.views_mut().kube.as_mut().map_or(0, |k| {
                            k.watch_fails += 1;
                            k.watch_fails
                        });
                        if fails >= 3 {
                            let why = end.and_then(|e| e.fault.map(|f| f.title.to_lowercase())).unwrap_or_else(|| say("kube.kubectl_exited", &[("code", code.into())]));
                            this.res_note(
                                Which::Kube,
                                &say("kube.cant_watch", &[("kind", watched.title.to_lowercase().as_str().into()), ("why", why.into()), ("seconds", (REFRESH.as_secs() as i64).into())]),
                                cx,
                            );
                            return false;
                        }
                    }
                    let again = watched.clone();
                    cx.spawn(async move |weak, cx| {
                        cx.background_executor().timer(Duration::from_millis(if failed { 5000 } else { 1000 })).await;
                        let _ = weak.update(cx, |this, cx| {
                            if this.views().kube.as_ref().is_some_and(|k| k.watch.is_none()) {
                                this.kube_watch_page(seq, again, cx);
                            }
                        });
                    })
                    .detach();
                    false
                }
            }
        });
        if let Some(k) = self.views_mut().kube.as_mut() {
            k.watch = Some(handle);
        }
    }

    /// Home's totals, for the namespaces shown, as the host adds them up; only the samples since the newest here.
    fn kube_read_summary(&mut self, quiet: bool, switch: bool, seq: u64, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let (context, server, host) = (k.context.clone().unwrap_or_default(), k.server.clone(), k.host.clone().unwrap_or_default());
        let key = (k.host.clone(), context.clone(), k.ns_shown.clone());
        if k.home.key.as_ref() != Some(&key) {
            k.home.key = Some(key);
            k.home.history.clear();
        }
        let since = k.home.history.last().and_then(|h| h.at.as_ref()).and_then(serde_json::Number::as_f64);
        let (namespaces, fresh) = (k.ns_shown.clone(), std::mem::take(&mut k.home.fresh));
        k.frame.reading(quiet, switch, &say("kube.reading", &[("kind", "home".into()), ("context", context.as_str().into())]));
        cx.notify();
        let ctx = context.clone();
        self.res_call_host::<_, KubeReply>(&host, kube_view::summary(&context, &server, namespaces, since, fresh), cx, move |this, reply, cx| {
            let Some(k) = this.views_mut().kube.as_mut() else { return };
            if k.generation != seq {
                // (Refresh's read-now isn't lost with a dropped answer)
                if fresh {
                    k.home.fresh = true;
                }
                return;
            }
            let r = match reply {
                Err(e) => return k.frame.show_error(&ctx, &e, "", "", ""),
                Ok(r) => r,
            };
            if let Some(dep) = &r.missing {
                return k.frame.show_missing(dep);
            }
            if r.removed == Some(true) {
                return this.kube_cluster_removed(cx);
            }
            if k.failed(&ctx, r.fault.clone(), r.error.clone()) {
                return;
            }
            let summary = r.summary.unwrap_or_default();
            let at = |h: &client_core::wire::types::KubeSample| h.at.as_ref().and_then(serde_json::Number::as_f64).unwrap_or(0.);
            // (a sample from before this history began: another cluster's, the context's name reused)
            let began = summary.began.as_ref().and_then(serde_json::Number::as_f64).unwrap_or(0.);
            let mut held: Vec<_> = k.home.history.iter().filter(|h| at(h) >= began).cloned().collect();
            let last = held.last().map(at);
            held.extend(summary.history.iter().flatten().filter(|h| last.is_none_or(|l| at(h) > l)).cloned());
            let minutes = summary.minutes.as_ref().and_then(|m| m.as_i64()).filter(|m| *m > 0).unwrap_or(30) as f64;
            let edge = held.last().map_or(0., |h| at(h) - 60. * minutes);
            held.retain(|h| at(h) >= edge);
            let metrics = summary.metrics == Some(true);
            k.home.show(summary, held);
            k.frame.read();
            k.frame.body = Body::Own("home");
            k.frame.say(if metrics { String::new() } else { say("kube.no_metrics", &[]) });
            cx.notify();
        });
    }

    // ---- an object: its YAML

    /// A row selected: its YAML beside the table (the table read again, this object no different: its YAML stays).
    fn kube_select(&mut self, id: &str, _again: bool, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let (Some(row), Some(page), Some(host)) = (k.rows.get(id).cloned(), k.page.clone(), k.host.clone()) else { return };
        let ns = row.namespace.clone().unwrap_or_default();
        let title = kube_view::details_title(&page.title, &row.name, &ns);
        let version = row.version.clone().unwrap_or_default();
        if k.inspected.as_ref() == Some(&(id.to_owned(), version.clone())) && page.source.as_deref() == Some("kubectl") && k.frame.details.is_some() {
            return;
        }
        k.inspected = Some((id.to_owned(), version));
        match &mut k.frame.details {
            Some(d) => {
                d.title = title;
                d.reading = true;
            }
            None => k.frame.details = Some(Details { title, text: String::new(), file: String::new(), reading: true, links: Vec::new() }),
        }
        let (context, server) = (k.context.clone().unwrap_or_default(), k.server.clone());
        let (id, h) = (id.to_owned(), host.clone());
        cx.notify();
        self.res_call_host::<_, KubeReply>(&host, kube_view::yaml(&context, &server, &page, &ns, &row.name), cx, move |this, reply, cx| {
            let Some(k) = this.views_mut().kube.as_mut() else { return };
            if k.inspected.as_ref().map(|(i, _)| i.as_str()) != Some(id.as_str()) || k.context.as_deref() != Some(context.as_str()) || k.host.as_deref() != Some(h.as_str()) {
                return;
            }
            let r = match reply {
                Ok(r) if r.removed == Some(true) => return this.kube_cluster_removed(cx),
                Ok(r) => r,
                Err(e) => KubeReply { text: Some(format!("# {e}\n")), ..KubeReply::default() },
            };
            let file = r.file.clone().unwrap_or_else(|| "object.yaml".to_owned());
            let text = r.text.clone().unwrap_or_else(|| format!("# {}\n", r.error.clone().unwrap_or_default()));
            let links = r
                .refs
                .unwrap_or_default()
                .into_iter()
                .map(|f| Link {
                    line: f.line.as_i64().unwrap_or(0) as usize,
                    column: f.column.and_then(|c| c.as_i64()).unwrap_or(0) as usize,
                    length: f.length.and_then(|c| c.as_i64()).unwrap_or(0) as usize,
                    target: (f.kind.unwrap_or_default(), f.name.unwrap_or_default(), f.namespace.filter(|n| !n.is_empty()).unwrap_or_else(|| ns.clone())),
                })
                .collect();
            if let Some(d) = &mut k.frame.details {
                d.text = text;
                d.file = file;
                d.links = links;
                d.reading = false;
            }
            cx.notify();
        });
    }

    /// What controls an object (its Controlled By, clicked): a ReplicaSet's Deployment, a Job's CronJob, when it has
    /// one; its page, with it selected.
    fn kube_go_to_owner(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let Some(row) = k.rows.get(id).cloned() else { return };
        let (Some(kind), Some(name)) = (row.owner_kind.clone().filter(|x| !x.is_empty()), row.owner_name.clone().filter(|n| !n.is_empty())) else { return };
        let ns = row.namespace.clone().unwrap_or_default();
        k.frame.say(say("kube.finding", &[("kind", kind.as_str().into()), ("name", name.as_str().into())]));
        let (context, server, host) = (k.context.clone().unwrap_or_default(), k.server.clone(), k.host.clone().unwrap_or_default());
        let h = host.clone();
        self.res_call_host::<_, KubeReply>(&host, kube_view::owner(&context, &server, &kind, &name, &ns), cx, move |this, reply, cx| {
            if this.views().kube.as_ref().is_none_or(|k| k.host.as_deref() != Some(h.as_str()) || k.context.as_deref() != Some(context.as_str())) {
                return;
            }
            match reply {
                Ok(r) if r.removed == Some(true) => this.kube_cluster_removed(cx),
                Ok(r) => {
                    let k = r.kind.filter(|k| !k.is_empty()).unwrap_or(kind);
                    let n = r.name.filter(|n| !n.is_empty()).unwrap_or(name);
                    this.kube_go_to(&k, &n, &ns, r.resource.filter(|r| !r.is_empty()), cx);
                }
                Err(_) => this.kube_go_to(&kind, &name, &ns, None, cx),
            }
        });
    }

    /// An object's page (its kind's), with it selected once it's in.
    fn kube_go_to(&mut self, kind: &str, name: &str, ns: &str, resource: Option<String>, cx: &mut Context<Self>) {
        let resource = resource.unwrap_or_else(|| kube_view::resource_of(kind));
        let Some(k) = self.views().kube.as_ref() else { return };
        let page = k.sections.iter().flat_map(|x| x.pages.iter().flatten()).find(|p| p.resource.split('.').next() == Some(resource.as_str()) && p.served != Some(false)).cloned();
        let Some(page) = page else {
            return self.res_note(Which::Kube, &say("kube.no_page", &[("kind", kind.into()), ("name", name.into())]), cx);
        };
        let namespaced = page.namespaced == Some(true);
        let shown = k.ns_shown.clone();
        if namespaced && let Some(mut shown) = shown.filter(|s| !ns.is_empty() && !s.iter().any(|n| n == ns)) {
            shown.push(ns.to_owned());
            self.kube_show_namespaces(Some(shown), cx);
        }
        if let Some(k) = self.views_mut().kube.as_mut() {
            k.frame.clear_filter = true;
            k.frame.pending = Some(kube_view::row_id(if namespaced { ns } else { "" }, name));
        }
        self.kube_pick_page(&page_key(&page), cx);
    }

    /// A row activated: a namespace, its pods; a custom resource's definition, its objects (its page added after the
    /// definitions').
    fn kube_activated(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let (Some(page), Some(row)) = (k.page.clone(), k.rows.get(id).cloned()) else { return };
        match page.resource.as_str() {
            "namespaces" => self.kube_set_namespace(Some(row.name), cx),
            "customresourcedefinitions" => {
                let custom = KubePage {
                    title: row.name.clone(),
                    resource: row.name.clone(),
                    crd: Some(Some(row.name.clone())),
                    namespaced: Some(true),
                    served: Some(true),
                    optional: None,
                    source: Some("kubectl".to_owned()),
                };
                let key = page_key(&custom);
                if k.find_page(&key).is_none() {
                    k.custom.push(custom);
                    k.fill_side();
                }
                self.kube_pick_page(&key, cx);
            }
            _ => {}
        }
    }

    // ---- a pod: logs, a shell, deleting it

    /// A pod's logs in a tab of the dock (its tab again, if it has one): its default container's, followed; the
    /// container picked, or its previous run's, from the tab's controls.
    fn kube_logs(&mut self, id: &str, cx: &mut Context<Self>) {
        let wrap = self.res_settings().kube_log_wrap == Some(true);
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let Some(row) = k.rows.get(id).cloned() else { return };
        let (context, _) = (k.context.clone().unwrap_or_default(), ());
        let ns = row.namespace.clone().unwrap_or_default();
        let key = format!("logs\u{1}{context}\u{1}{id}");
        if let Some(at) = k.frame.dock.find(&key) {
            k.frame.dock.picked = at;
            return cx.notify();
        }
        let cs: Vec<(String, bool)> = row.containers.clone().unwrap_or_default().into_iter().map(|c| (c.name, c.init == Some(true))).collect();
        if cs.is_empty() {
            return self.res_note(Which::Kube, &say("kube.no_containers", &[("pod", row.name.as_str().into())]), cx);
        }
        let mut logs = Logs::new(wrap);
        logs.containers = cs.iter().map(|(n, init)| if *init { say("kube.init_container", &[("name", n.as_str().into())]) } else { n.clone() }).collect();
        logs.container = kube_view::log_container(&cs, row.default.as_deref().unwrap_or(""));
        logs.can_previous = true;
        k.frame.dock.add(Tab {
            key,
            context: context.clone(),
            icon: "baude/baude-logs-symbolic.svg",
            title: format!("{} · {ns}", row.name),
            tip: format!("{context} · {ns} · {}", row.name),
            kind: Kind::Logs(logs),
        });
        let at = k.frame.dock.picked;
        self.kube_log_restart(at, cx);
    }

    /// The log at dock tab `at` followed again, from its start, as its controls now say (its container, its previous
    /// run's or not).
    fn kube_log_restart(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let (context, server, host) = (k.context.clone().unwrap_or_default(), k.server.clone(), k.host.clone().unwrap_or_default());
        let Some(tab) = k.frame.dock.tabs.get_mut(at) else { return };
        let key = tab.key.clone();
        let Some(id) = key.rsplit('\u{1}').next().map(str::to_owned) else { return };
        let Kind::Logs(l) = &mut tab.kind else { return };
        let Some(row) = k.rows.get(&id).cloned() else { return };
        let cs: Vec<String> = row.containers.clone().unwrap_or_default().into_iter().map(|c| c.name).collect();
        let Some(name) = cs.get(l.container).cloned() else { return };
        let ns = row.namespace.clone().unwrap_or_default();
        let earlier = l.previous;
        l.restart();
        l.state = say(if earlier { "kube.previous_run" } else { "kube.following" }, &[]);
        let follow = next_follow();
        l.follow_id = follow;
        let k2 = key.clone();
        let handle = self.res_follow(&host, kube_view::logs(&context, &server, &ns, &row.name, &name, earlier), cx, move |this, item, cx| {
            let Some(l) = log_of(this, Which::Kube, &k2, follow) else { return false };
            let go = match item {
                Ok(frame) if frame.op == "kube_text" => {
                    if let Ok(t) = frame.decode::<KubeText>() {
                        l.text(&t.text.unwrap_or_default());
                    }
                    true
                }
                Ok(frame) if frame.op == "kube_end" => {
                    let end = frame.decode::<KubeEnd>().ok();
                    let code = end.as_ref().and_then(|e| e.code.as_ref()).and_then(|c| c.as_i64()).unwrap_or(0);
                    let said = end.as_ref().and_then(|e| e.said.clone()).unwrap_or_default();
                    l.ended();
                    l.state = if end.as_ref().is_some_and(|e| e.removed == Some(true)) {
                        say("kube.removed_state", &[])
                    } else if code != 0 && !said.is_empty() {
                        say("kube.kubectl_error", &[("error", said.as_str().into())])
                    } else if code != 0 {
                        say("kube.kubectl_exited", &[("code", code.into())])
                    } else if earlier {
                        say("kube.previous_run", &[])
                    } else {
                        say("kube.ended", &[])
                    };
                    false
                }
                Ok(frame) => {
                    let said = frame.decode_error().map(|e| e.error).unwrap_or(frame.op.clone());
                    l.ended();
                    l.state = say("kube.kubectl_error", &[("error", said.as_str().into())]);
                    false
                }
                Err(e) => {
                    l.ended();
                    l.state = say("kube.kubectl_error", &[("error", e.as_str().into())]);
                    false
                }
            };
            cx.notify();
            go
        });
        if let Some(l) = log_of(self, Which::Kube, &key, follow) {
            l.stop = Some(handle);
        }
        cx.notify();
    }

    /// A shell in a pod in a new tab of the dock (a terminal a Bot can reach), in its default container of its running
    /// ones; another picked, another shell. Run on the host, only on the cluster it was shown.
    fn kube_shell(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let Some(row) = k.rows.get(id).cloned() else { return };
        let names: Vec<String> = row.containers.clone().unwrap_or_default().into_iter().filter(|c| c.init != Some(true)).map(|c| c.name).collect();
        if names.is_empty() {
            return self.res_note(Which::Kube, &say("kube.no_containers", &[("pod", row.name.as_str().into())]), cx);
        }
        let context = k.context.clone().unwrap_or_default();
        let ns = row.namespace.clone().unwrap_or_default();
        let at = names.iter().position(|n| Some(n.as_str()) == row.default.as_deref()).unwrap_or(0);
        k.frame.dock.add(Tab {
            key: format!("shell\u{1}{}\u{1}{id}", crate::term_pane::next_id()),
            context: context.clone(),
            icon: "adwaita/utilities-terminal-symbolic.svg",
            title: format!("{} · {ns}", row.name),
            tip: format!("{} · {ns} · {context}", row.name),
            kind: Kind::Shell { term: None, names, at, state: String::new() },
        });
        let tab = k.frame.dock.picked;
        self.kube_shell_restart(tab, window, cx);
    }

    /// The shell at dock tab `at` started again in the container it now has picked (the one before closed).
    fn kube_shell_restart(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(k) = self.views_mut().kube.as_mut() else { return };
        let (context, server, host) = (k.context.clone().unwrap_or_default(), k.server.clone(), k.host.clone().unwrap_or_default());
        let Some(tab) = k.frame.dock.tabs.get_mut(at) else { return };
        let Some(id) = tab.key.rsplit('\u{1}').next().map(str::to_owned) else { return };
        let title = tab.tip.clone();
        let Kind::Shell { term, names, at: picked, state } = &mut tab.kind else { return };
        let (Some(name), Some(row)) = (names.get(*picked).cloned(), k.rows.get(&id).cloned()) else { return };
        let old = term.take();
        state.clear();
        let ns = row.namespace.clone().unwrap_or_default();
        self.res_close_terms(old.into_iter().collect(), cx);
        let argv = kube_view::shell_argv(&context, &server, &ns, &row.name, &name);
        let Some(t) = self.res_terminal(&host, argv, title, window, cx) else { return };
        if let Some(Tab { kind: Kind::Shell { term, .. }, .. }) = self.views_mut().kube.as_mut().and_then(|k| k.frame.dock.tabs.get_mut(at)) {
            *term = Some(t);
        }
        cx.notify();
    }

    /// Ask before deleting a pod (force: at once, not waiting for it to stop), naming it, its namespace and context,
    /// saying plainly when it's a remote cluster. Nothing runs unless you say Delete; only on that cluster.
    fn kube_ask_delete(&mut self, id: &str, force: bool, cx: &mut Context<Self>) {
        let Some(k) = self.views().kube.as_ref() else { return };
        let Some(row) = k.rows.get(id).cloned() else { return };
        let (context, server) = (k.context.clone().unwrap_or_default(), k.server.clone());
        let ns = row.namespace.clone().unwrap_or_default();
        let local = k.contexts.iter().find(|c| c.name == context).and_then(|c| c.local).unwrap_or(false);
        let owner = row.owner_kind.as_deref().filter(|x| !x.is_empty()).zip(row.owner_name.as_deref().filter(|n| !n.is_empty()));
        let (heading, body, response) = kube_view::delete_ask(&row.name, &ns, &context, local, force, owner);
        let host = k.host.clone().unwrap_or_default();
        let ask = ResAsk::KubeDelete { name: row.name.clone(), namespace: ns, context, server, host, force };
        self.res_ask("kube-delete", heading, body, response, ask, cx);
        cx.notify();
    }

    /// The delete asked about, answered Delete: done if it's still the cluster and host it was asked on.
    #[allow(clippy::too_many_arguments)]
    fn kube_delete(&mut self, name: &str, ns: &str, context: &str, server: &str, host: &str, force: bool, cx: &mut Context<Self>) {
        if self.kube_current() != (context.to_owned(), server.to_owned()) || self.views().kube.as_ref().and_then(|k| k.host.as_deref()) != Some(host) {
            return;
        }
        self.res_note(Which::Kube, &say(if force { "kube.force_deleting" } else { "kube.deleting" }, &[("name", name.into())]), cx);
        let (c, h) = (context.to_owned(), host.to_owned());
        self.res_call_host::<_, KubeReply>(host, kube_view::delete(context, server, ns, name, force), cx, move |this, reply, cx| {
            if this.views().kube.as_ref().is_none_or(|k| k.context.as_deref() != Some(c.as_str()) || k.host.as_deref() != Some(h.as_str())) {
                return;
            }
            match reply {
                Ok(r) if r.removed == Some(true) => this.kube_cluster_removed(cx),
                Ok(r) => {
                    this.res_note(Which::Kube, &r.said.filter(|s| !s.is_empty()).or(r.error).unwrap_or_default(), cx);
                    this.kube_load(true, false, cx);
                }
                Err(e) => this.res_note(Which::Kube, &e, cx),
            }
        });
    }

    // ---- drawing

    /// The view over the window, while it's open.
    fn kube_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.res_is_open(Which::Kube) {
            return None;
        }
        let theme = cx.theme().clone();
        // Apply the query only after the requested page is known to be served.
        let k = self.views_mut().kube.as_mut()?;
        if let Some(scene) = &mut k.scene
            && scene.page.is_none()
            && let Some((resource, name)) = scene.workload.take()
        {
            if k.page.as_ref().is_some_and(|p| page_key(p) == resource && p.served != Some(false)) {
                let namespace = scene.namespace.take();
                k.frame.clear_filter = false;
                k.frame.filter.update(cx, |input, cx| input.set_value(name, window, cx));
                let selected = kube_view::target_namespaces(namespace, k.ns_shown.clone());
                if selected != k.ns_shown { self.kube_show_namespaces(selected, cx); }
                self.res_refilter(Which::Kube, cx);
            } else {
                self.res_note(Which::Kube, &say("kube.no_page", &[("kind", resource.into()), ("name", name.into())]), cx);
            }
        }
        let k = self.views().kube.as_ref()?;
        let host = k.host_name.clone();
        let names: Vec<String> = k.contexts.iter().map(|c| c.name.clone()).collect();
        let picked: Vec<String> = k.context.iter().cloned().collect();
        let open = k.open_list;
        let contexts_list = |this: &mut Self, id: &'static str, cx: &mut Context<Self>| {
            let items = names.iter().map(|n| Item { faint: None, key: n.clone(), name: n.clone(), icon: None }).collect();
            let on_pick: OnPick<Self> = Rc::new(|this: &mut Self, key: String, _, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(k) = this.views_mut().kube.as_mut() {
                    k.open_list = None;
                }
                this.kube_switch_context(&key, None, cx);
            });
            super::popup(this.res_host_list(id, items, &picked, false, on_pick, cx), &theme, 260.).into_any_element()
        };
        let context_list = (open == Some(KubeList::Context)).then(|| contexts_list(self, "kube-contexts", cx));
        let removed_list = (open == Some(KubeList::Removed)).then(|| contexts_list(self, "kube-removed-contexts", cx));
        let k = self.views().kube.as_ref()?;
        let ns_list = (open == Some(KubeList::Namespaces)).then(|| {
            let mut all: BTreeSet<String> = k.namespaces.iter().cloned().collect();
            all.extend(k.ns_shown.iter().flatten().cloned());
            let shown = k.ns_shown.clone().unwrap_or_default();
            let items = all.into_iter().map(|n| Item { faint: None, key: n.clone(), name: n, icon: None }).collect();
            let on_pick: OnPick<Self> = Rc::new(|this: &mut Self, ns: String, additive: bool, _: &mut Window, cx: &mut Context<Self>| {
                let Some(k) = this.views_mut().kube.as_mut() else { return };
                let mut picks: BTreeSet<String> = k.ns_shown.iter().flatten().cloned().collect();
                client_core::desktop::pick_filter(&mut picks, &ns, additive);
                if !additive {
                    k.open_list = None;
                }
                this.kube_show_namespaces((!picks.is_empty()).then(|| picks.into_iter().collect()), cx);
            });
            super::popup(self.res_host_list("kube-namespaces", items, &shown, true, on_pick, cx), &theme, 260.).into_any_element()
        });
        let k = self.views().kube.as_ref()?;
        let toggle = |which: KubeList, id: &'static str| {
            let entity = cx.entity().downgrade();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                let _ = entity.update(cx, |this, cx| {
                    if this.res_list_just_closed(Which::Kube, id) {
                        return;
                    }
                    let open = this.views().kube.as_ref().is_some_and(|k| k.open_list != Some(which));
                    if open {
                        this.res_list_opened(&say("kube.filter", &[]), window, cx);
                    }
                    if let Some(k) = this.views_mut().kube.as_mut() {
                        k.open_list = open.then_some(which);
                    }
                    cx.notify();
                });
            }
        };
        let mut pickers = Vec::new();
        if !names.is_empty() {
            let words = k.context.clone().unwrap_or_else(|| say("kube.context_tip", &[]));
            pickers.push(super::bar_picker("kube-context", words, say("kube.context_tip", &[]), context_list, &theme, toggle(KubeList::Context, "kube-context"), self.res_list_out(Which::Kube, "kube-context", cx)));
        }
        if k.context.is_some() {
            let tip = match &k.ns_shown {
                Some(n) if n.len() > 2 => n.join(", "),
                _ => say("kube.namespaces_tip", &[]),
            };
            pickers.push(super::bar_picker("kube-namespaces", kube_view::ns_summary(k.ns_shown.as_deref()), tip, ns_list, &theme, toggle(KubeList::Namespaces, "kube-namespaces"), self.res_list_out(Which::Kube, "kube-namespaces", cx)));
        }
        // (the context shown went from the kubeconfig: that it was removed, and the contexts to pick another from)
        let own = matches!(k.frame.body, Body::Own("removed")).then(|| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .child(svg().path("adwaita/network-server-symbolic.svg").size(px(32.)).text_color(theme.muted_foreground))
                .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).text_center().child(say("kube.removed", &[])))
                .child(super::bar_picker("kube-removed-pick", say("kube.context_tip", &[]), say("kube.context_tip", &[]), removed_list, &theme, toggle(KubeList::Removed, "kube-removed-pick"), self.res_list_out(Which::Kube, "kube-removed-pick", cx)))
                .into_any_element()
        });
        let home = matches!(k.frame.body, Body::Own("home"));
        let own = if home { Some(self.kube_home(cx)) } else { own };
        let Some(k) = self.views().kube.as_ref() else { return None };
        let pods = k.page.as_ref().is_some_and(|p| p.resource == "pods");
        let delete = say("common.delete", &[]);
        let force = say("kube.force_delete", &[]);
        let parts = RowParts {
            buttons: if pods {
                k.rows
                    .keys()
                    .map(|id| (id.clone(), (true, true, vec![(delete.clone(), RowAct::Delete { force: false }), (force.clone(), RowAct::Delete { force: true })])))
                    .collect()
            } else {
                HashMap::new()
            },
            squares: k
                .rows
                .iter()
                .map(|(id, r)| {
                    let squares = r.containers.clone().unwrap_or_default().into_iter().map(|c| Square { name: c.name, look: c.look.unwrap_or_default(), words: c.words.unwrap_or_default(), init: c.init == Some(true) }).collect();
                    (id.clone(), squares)
                })
                .collect(),
            any_buttons: pods,
        };
        self.res_view(Which::Kube, say("window.kubernetes", &[]), host, pickers, own, None, parts, window, cx)
    }
}

impl<H: ResourcesHost> KubeOps for H {}

impl KubeView {
    /// Another host: the last one's watches and what was read let go of.
    fn leave_host(&mut self) {
        self.stop_watch();
        if let Some(f) = self.contexts_follow.take() {
            f.abort();
        }
        self.generation += 1;
        self.context = None;
        self.server.clear();
        self.removed = None;
        self.contexts.clear();
        self.sections.clear();
        self.custom.clear();
        self.rows.clear();
        self.inspected = None;
        self.ns_by_context.clear();
    }

    pub(super) fn stop_all_watches(&mut self) {
        self.stop_watch();
        if let Some(f) = self.contexts_follow.take() {
            f.abort();
        }
    }

    fn stop_watch(&mut self) {
        if let Some(w) = self.watch.take() {
            w.abort();
        }
    }

    /// Why it can't be read, in the table's place; whether it couldn't.
    fn failed(&mut self, context: &str, fault: Option<client_core::wire::types::KubeFault>, error: Option<String>) -> bool {
        if let Some(f) = fault {
            self.stop_watch();
            self.frame.show_error(context, &f.title, f.why.as_deref().unwrap_or(""), f.fix.flatten().as_deref().unwrap_or(""), f.said.as_deref().unwrap_or(""));
            return true;
        }
        if let Some(e) = error.filter(|e| !e.is_empty()) {
            self.stop_watch();
            self.frame.show_error(context, &e, "", "", "");
            return true;
        }
        false
    }

    /// The namespaces shown, as the table keeps rows and the status line counts them.
    fn sync_namespaces(&mut self) {
        let namespaced = self.page.as_ref().is_some_and(|p| p.namespaced == Some(true));
        let shown = self.ns_shown.clone().filter(|_| namespaced);
        self.frame.count_in = shown.as_deref().map(|s| kube_view::ns_summary(Some(s)));
        self.frame.only_namespaces = shown;
    }

    /// Freelens' categories: a category of one kind is that kind's row (Nodes, Events…); a category of several a
    /// heading that folds them away. Kinds the cluster doesn't serve are dimmed; those only some clusters have are
    /// listed only where they're served.
    fn fill_side(&mut self) {
        let context = self.context.clone().unwrap_or_default();
        let mut rows = Vec::new();
        for section in &self.sections {
            let pages: Vec<&KubePage> = section.pages.iter().flatten().filter(|p| p.optional != Some(true) || p.served == Some(true)).collect();
            if pages.is_empty() {
                continue;
            }
            let icon = section.icon.clone().unwrap_or_default();
            let single = pages.len() == 1 && pages[0].title == section.title;
            if !single {
                rows.push(Side::Head { title: section.title.clone(), icon: icon.clone(), folds: Some(self.frame.folded.contains(&section.title)) });
            }
            for page in pages {
                let off = (page.served == Some(false)).then(|| say("kube.not_served", &[("context", context.as_str().into()), ("kind", page.title.as_str().into())]));
                rows.push(Side::Page { key: page_key(page), title: page.title.clone(), icon: single.then(|| icon.clone()), nested: !single, section: (!single).then(|| section.title.clone()), off });
                // (custom resources opened from their definitions: after the definitions' row)
                if page.resource == "customresourcedefinitions" {
                    for custom in &self.custom {
                        rows.push(Side::Page { key: page_key(custom), title: custom.title.clone(), icon: None, nested: true, section: Some(section.title.clone()), off: None });
                    }
                }
            }
        }
        self.frame.page = self.page.as_ref().map(page_key).unwrap_or_default();
        self.frame.side = rows;
    }

    fn find_page(&self, key: &str) -> Option<KubePage> {
        self.sections.iter().flat_map(|x| x.pages.iter().flatten()).chain(self.custom.iter()).find(|p| page_key(p) == key).cloned()
    }

    /// Nodes in the sidebar, and the Node column, only on a cluster of more than one node (or while it's shown).
    fn update_nodes(&mut self) {
        let many = self.node_count > 1;
        let on_nodes = self.page.as_ref().is_some_and(|p| p.resource == "nodes");
        if many || on_nodes {
            self.frame.hidden_pages.remove("nodes");
        } else {
            self.frame.hidden_pages.insert("nodes".to_owned());
        }
        if many {
            self.frame.hidden_columns.remove("Node");
        } else {
            self.frame.hidden_columns.insert("Node".to_owned());
        }
    }
}

/// The scene's asks from `kube[:<context>[,<page resource>[,<then>]]]`'s argument.
pub fn scene_ask(arg: Option<&str>) -> KubeScene {
    let mut parts = arg.unwrap_or_default().split(',').map(str::to_owned);
    KubeScene { context: parts.next().filter(|c| !c.is_empty()), page: parts.next().filter(|p| !p.is_empty()), then: parts.next(), ..Default::default() }
}
