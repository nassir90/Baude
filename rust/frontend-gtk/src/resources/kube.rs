//! ☰ → Kubernetes (kubeview.KubeView): a cluster's objects as Freelens lays them out, on the frame Docker uses. The
//! bar: the host's kubeconfig context and the namespaces shown (any set of them; a namespace clicked shows only it).
//! The sidebar: Freelens' categories, folded away by a click on their heading (remembered), kinds the cluster doesn't
//! serve dimmed, those only some clusters have (KEDA's, cert-manager's) listed only where they're served, Nodes only on
//! a cluster of more than one. The table: the kind's objects with Freelens' columns, kept live by a watch; a pod's row
//! ends with its logs, a shell and ⋮ (Delete, Force delete: asked first). Selecting a row shows its YAML (a Secret's
//! keys only), the names in it of other objects links to them; Controlled By opens what controls it. The kubeconfig's
//! contexts are followed while it's open: the one shown going away (its cluster deleted) says so, and picks nothing
//! else for you. Everything is asked of the host picked in the window's host dropdown (the kube and kube_follow ops).

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    rc::Rc,
    time::Duration,
};

use adw::prelude::*;
use gtk::{glib, pango};
use gtk4 as gtk;
use libadwaita as adw;

use client_core::{
    copy::say,
    kube_view::{self, Key},
    resources::{Column, Row},
    wire::types::{KubeContext, KubeContexts, KubeEnd, KubePage, KubeReply, KubeRow, KubeRows, KubeSection, KubeText},
};

use super::{
    code_view::Link,
    dock::{LogsTab, Tab},
    Frame, Side, Square,
};
use super::ResourceHost;
use crate::{app::Shell, settings::tokio_call};

/// How often an unwatched list is read again while it's open (KUBE_REFRESH_S).
const REFRESH: Duration = Duration::from_secs(10);

#[derive(Default)]
struct State {
    host: Option<String>,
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
    inspected: Option<(String, String)>,
    /// By host: the cluster it showed last (this machine's is in the settings).
    last_context: HashMap<String, Key>,
    generation: u64,
    watch: Option<tokio::task::AbortHandle>,
    watch_fails: u32,
    contexts_follow: Option<tokio::task::AbortHandle>,
    folded: BTreeSet<String>,
    /// Home's samples so far, and whose (host, context, namespaces): another's is read whole.
    home_key: Option<(Option<String>, String, Option<Vec<String>>)>,
    home_history: Vec<client_core::wire::types::KubeSample>,
    /// The next read is Refresh's: Home read now.
    fresh: bool,
}

pub struct KubeView {
    pub(super) frame: Rc<Frame>,
    /// The window it's shown in (Baude's, or Record's: B-67).
    app: Rc<dyn ResourceHost>,
    /// Its own handle on settings.json (the clusters shown last, folded sections, filters, log wrap).
    settings: Option<client_core::state::SettingsFile>,
    context_dd: gtk::DropDown,
    removed_dd: gtk::DropDown,
    ns_label: gtk::Label,
    ns_button: gtk::MenuButton,
    home: super::kube_home::Home,
    state: RefCell<State>,
    syncing: Cell<bool>,
}

thread_local! {
    static VIEW: RefCell<Option<Rc<KubeView>>> = const { RefCell::new(None) };
}

/// ☰ → Kubernetes (and its host caret) opens the view on this window.
pub fn register(shell: &Rc<Shell>) {
    let view = KubeView::new(&super::shell_resources(shell), false);
    shell.host.add_overlay(&view.frame.root);
    VIEW.with(|v| *v.borrow_mut() = Some(Rc::clone(&view)));
    let weak = Rc::downgrade(&view);
    crate::main_menu::register_view(
        client_core::main_menu::Action::Kubernetes,
        Rc::new(move |_, host| {
            if let Some(view) = weak.upgrade() {
                view.open(host, None);
            }
        }),
    );
}

pub fn view() -> Option<Rc<KubeView>> {
    VIEW.with(|v| v.borrow().clone())
}

/// The scenes': the view opened on this machine's host; arg "<context>[,<page resource>[,select|logs|delete|owner]]".
pub fn scene(arg: Option<&str>) {
    let Some(view) = view() else { return };
    let mut parts = arg.unwrap_or_default().split(',').map(str::to_owned);
    let context = parts.next().filter(|c| !c.is_empty());
    let page = parts.next().filter(|p| !p.is_empty());
    let then = parts.next();
    view.open(None, context);
    // (once it's connected: the page, then once its rows are in, the first row's)
    let tries = Cell::new(0);
    let weak = Rc::downgrade(&view);
    let page = RefCell::new(page);
    glib::timeout_add_local(Duration::from_millis(500), move || {
        let Some(view) = weak.upgrade() else { return glib::ControlFlow::Break };
        tries.set(tries.get() + 1);
        if tries.get() > 60 {
            return glib::ControlFlow::Break;
        }
        if view.state.borrow().sections.is_empty() {
            return glib::ControlFlow::Continue;
        }
        if let Some(p) = page.borrow_mut().take() {
            view.pick_page(&p);
            return glib::ControlFlow::Continue;
        }
        let Some(id) = view.frame.first_id() else { return glib::ControlFlow::Continue };
        match then.as_deref() {
            Some("select") => view.frame.select_first(),
            Some("logs") => view.show_logs(&id),
            Some("shell") => view.show_shell(&id),
            Some("delete") => view.ask_delete(&id, false),
            Some("owner") => view.go_to_owner(&id),
            _ => {}
        }
        glib::ControlFlow::Break
    });
}

fn page_key(page: &KubePage) -> String {
    page.crd.clone().flatten().filter(|c| !c.is_empty()).unwrap_or_else(|| page.resource.clone())
}

fn searchable_dropdown(tip: &str) -> gtk::DropDown {
    let dd = gtk::DropDown::from_strings(&[]);
    dd.set_tooltip_text(Some(tip));
    dd.set_enable_search(true);
    dd.set_expression(Some(gtk::PropertyExpression::new(gtk::StringObject::static_type(), None::<&gtk::Expression>, "string")));
    dd
}

impl KubeView {
    pub fn new(app: &Rc<dyn ResourceHost>, embedded: bool) -> Rc<Self> {
        let settings = super::settings_file();
        let frame = Frame::new("window.kubernetes", "kube.kubectl_output", false, embedded);
        let context_dd = searchable_dropdown(&say("kube.context_tip", &[]));
        frame.add_picker(&context_dd);
        let ns_label = gtk::Label::builder().label(say("kube.all_namespaces", &[])).ellipsize(pango::EllipsizeMode::End).max_width_chars(24).build();
        let ns_button = gtk::MenuButton::builder()
            .child(&ns_label)
            .always_show_arrow(true)
            .popover(&crate::host_list::popover())
            .tooltip_text(say("kube.namespaces_tip", &[]))
            .build();
        frame.add_picker(&ns_button);
        // (the context shown went from the kubeconfig: that it was removed, and the contexts to pick another from)
        let removed_dd = searchable_dropdown(&say("kube.context_tip", &[]));
        removed_dd.set_halign(gtk::Align::Center);
        let removed = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .margin_top(24)
            .margin_bottom(24)
            .build();
        removed.append(&gtk::Image::builder().icon_name("network-server-symbolic").pixel_size(32).css_classes(["dim-label"]).build());
        removed.append(&gtk::Label::builder().label(say("kube.removed", &[])).wrap(true).justify(gtk::Justification::Center).css_classes(["title-3"]).build());
        removed.append(&removed_dd);
        frame.add_page("removed", &removed);
        let folded = settings.as_ref().and_then(|f| f.current().kube_folded).unwrap_or_default().into_iter().collect();
        let on_namespace: Rc<RefCell<Option<Rc<dyn Fn(String)>>>> = Rc::new(RefCell::new(None));
        let opener = Rc::clone(&on_namespace);
        let home = super::kube_home::Home::new(Rc::new(move |ns| {
            let open = opener.borrow().clone();
            if let Some(open) = open {
                open(ns);
            }
        }));
        frame.add_page("home", &home.root);
        let view = Rc::new(Self {
            home,
            frame,
            app: Rc::clone(app),
            settings,
            context_dd,
            removed_dd,
            ns_label,
            ns_button,
            state: RefCell::new(State { folded, ..State::default() }),
            syncing: Cell::new(false),
        });
        view.frame.show_out(app.can_pop_out());
        let app = Rc::clone(app);
        view.frame.on_close(move || app.focus_back());
        for dd in [&view.context_dd, &view.removed_dd] {
            let weak = Rc::downgrade(&view);
            dd.connect_selected_notify(move |dd| {
                let Some(view) = weak.upgrade() else { return };
                if view.syncing.get() {
                    return;
                }
                let name = dd.selected_item().and_downcast::<gtk::StringObject>().map(|s| s.string().to_string());
                if let Some(name) = name {
                    // (not from inside the picker's own signal)
                    glib::idle_add_local_once(move || view.switch_context(&name, None));
                }
            });
        }
        let weak = Rc::downgrade(&view);
        view.ns_button.popover().expect("a popover").connect_show(move |pop| {
            if let Some(view) = weak.upgrade() {
                view.fill_namespace_list(pop);
            }
        });
        let weak = Rc::downgrade(&view);
        *on_namespace.borrow_mut() = Some(Rc::new(move |ns| {
            if let Some(view) = weak.upgrade() {
                view.set_namespace(Some(ns));
            }
        }));
        let weak = Rc::downgrade(&view);
        view.frame.search.connect_search_changed(move |e| {
            if let Some(view) = weak.upgrade() {
                view.home.refilter(&e.text());
            }
        });
        view.hook();
        view
    }

    fn hook(self: &Rc<Self>) {
        let hooks = &self.frame.hooks;
        let weak = Rc::downgrade(self);
        *hooks.out.borrow_mut() = Some(Rc::new(move |()| {
            let Some(view) = weak.upgrade() else { return };
            let host = view.state.borrow().host.clone();
            // (the same view, on the same host, in a frame window of its own; then this one closed)
            match view.app.pop_out("kubernetes", host) {
                Some(Ok(())) => view.frame.close(),
                Some(Err(e)) => view.app.toast(&e),
                None => {}
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.page.borrow_mut() = Some(Rc::new(move |key: String| {
            if let Some(view) = weak.upgrade() {
                let page = view.find_page(&key);
                view.state.borrow_mut().page = page;
                view.update_nodes();
                view.load(false, true);
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.select.borrow_mut() = Some(Rc::new(move |id: String| {
            if let Some(view) = weak.upgrade() {
                view.inspect(&id);
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.hidden.borrow_mut() = Some(Rc::new(move |()| {
            if let Some(view) = weak.upgrade() {
                view.state.borrow_mut().inspected = None;
                view.frame.details.root.set_opacity(1.);
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.reload.borrow_mut() = Some(Rc::new(move |quiet| {
            let Some(view) = weak.upgrade() else { return };
            // (the timer: only a list that isn't watched; the host's watch keeps a watched one live)
            if quiet && view.state.borrow().watch.is_some() {
                return;
            }
            // (Refresh owed: kept till it's read, not wiped by a quiet tick meanwhile)
            if !quiet {
                view.state.borrow_mut().fresh = true;
            }
            let connected = view.state.borrow().context.is_some() && view.state.borrow().page.is_some();
            if connected {
                view.load(quiet, false);
            } else if !quiet {
                view.read_contexts(None);
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.try_again.borrow_mut() = Some(Rc::new(move |()| {
            let Some(view) = weak.upgrade() else { return };
            let (context, connected) = {
                let s = view.state.borrow();
                (s.context.clone(), !s.sections.is_empty())
            };
            match context {
                Some(c) if !connected => view.switch_context(&c, None),
                Some(_) => view.load(false, true),
                None => view.read_contexts(None),
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.filters.borrow_mut() = Some(Rc::new(move |(page, saved)| {
            let Some(view) = weak.upgrade() else { return };
            view.update_settings(|s| {
                let all = s.kube_filters.get_or_insert_default();
                if saved.is_empty() {
                    all.remove(&page);
                } else {
                    all.insert(page, saved);
                }
            });
        }));
        let weak = Rc::downgrade(self);
        *hooks.folded.borrow_mut() = Some(Rc::new(move |(section, folded)| {
            let Some(view) = weak.upgrade() else { return };
            let all: Vec<String> = {
                let mut s = view.state.borrow_mut();
                if folded {
                    s.folded.insert(section);
                } else {
                    s.folded.remove(&section);
                }
                s.folded.iter().cloned().collect()
            };
            view.update_settings(|s| s.kube_folded = Some(all));
        }));
        let weak = Rc::downgrade(self);
        *hooks.namespace.borrow_mut() = Some(Rc::new(move |ns: String| {
            if let Some(view) = weak.upgrade() {
                view.set_namespace(Some(ns));
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.owner.borrow_mut() = Some(Rc::new(move |id: String| {
            if let Some(view) = weak.upgrade() {
                view.go_to_owner(&id);
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.activate.borrow_mut() = Some(Rc::new(move |id: String| {
            if let Some(view) = weak.upgrade() {
                view.activated(&id);
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.squares.borrow_mut() = Some(Rc::new(move |id: &str| {
            let Some(view) = weak.upgrade() else { return Vec::new() };
            let state = view.state.borrow();
            state.rows.get(id).and_then(|r| r.containers.clone()).unwrap_or_default().into_iter().map(|c| Square {
                name: c.name,
                look: c.look.unwrap_or_default(),
                words: c.words.unwrap_or_default(),
                init: c.init == Some(true),
            }).collect()
        }));
        let weak = Rc::downgrade(self);
        *hooks.keeps.borrow_mut() = Some(Rc::new(move |row: &Row| {
            let Some(view) = weak.upgrade() else { return true };
            let state = view.state.borrow();
            let namespaced = state.page.as_ref().is_some_and(|p| p.namespaced == Some(true));
            match (&state.ns_shown, namespaced) {
                (Some(shown), true) => {
                    let ns = state.rows.get(&row.id).and_then(|r| r.namespace.clone()).unwrap_or_default();
                    shown.contains(&ns)
                }
                _ => true,
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.counted.borrow_mut() = Some(Rc::new(move |count: String| {
            let Some(view) = weak.upgrade() else { return count };
            let state = view.state.borrow();
            let namespaced = state.page.as_ref().is_some_and(|p| p.namespaced == Some(true));
            match (&state.ns_shown, namespaced) {
                (Some(shown), true) => say("kube.in_namespaces", &[("shown", count.as_str().into()), ("namespaces", kube_view::ns_summary(Some(shown)).into())]),
                _ => count,
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.buttons.borrow_mut() = Some(Rc::new(move |cell: &gtk::Box, row: &Row| {
            if let Some(view) = weak.upgrade() {
                view.pod_buttons(cell, &row.id);
            }
        }));
        let weak = Rc::downgrade(self);
        *hooks.closed.borrow_mut() = Some(Rc::new(move |()| {
            if let Some(view) = weak.upgrade() {
                view.stop_watch();
                if let Some(f) = view.state.borrow_mut().contexts_follow.take() {
                    f.abort();
                }
            }
        }));
    }

    /// What's put over the window it's shown in (its frame).
    pub fn root(&self) -> gtk::Widget {
        self.frame.root.clone().upcast()
    }

    /// settings.json as it is now (the defaults where it couldn't be read).
    fn settings(&self) -> client_core::state::Settings {
        self.settings.as_ref().map(|f| f.current()).unwrap_or_default()
    }

    /// A change to settings.json.
    fn update_settings(&self, change: impl FnOnce(&mut client_core::state::Settings)) {
        if let Some(f) = &self.settings {
            let _ = f.update(change);
        }
    }

    fn client(&self) -> Option<client_core::connection::Client> {
        let key = self.state.borrow().host.clone()?;
        self.app.network()?.client(&key)
    }

    fn here(&self) -> bool {
        self.app.here().is_some_and(|here| Some(here) == self.state.borrow().host)
    }

    fn current(&self) -> (String, String) {
        let s = self.state.borrow();
        (s.context.clone().unwrap_or_default(), s.server.clone())
    }

    /// Shown, on host (else the one picked in the window's host dropdown), on context (else the cluster shown there
    /// last, else the kubeconfig's current one); the contexts read again each time it opens.
    pub fn open(self: &Rc<Self>, host: Option<String>, context: Option<String>) {
        let Some(key) = host.or_else(|| self.app.picked_host()) else { return };
        if self.state.borrow().host.as_deref() != Some(key.as_str()) {
            self.leave_host();
            let name = self.app.network().map_or_else(|| key.clone(), |n| super::host_name_on(&n, &key));
            self.frame.host_label.set_label(&name);
            let mut state = self.state.borrow_mut();
            state.host = Some(key);
            state.host_name = name;
        }
        self.frame.present(REFRESH);
        self.read_contexts(context);
        if self.state.borrow().contexts_follow.is_none() {
            self.watch_contexts();
        }
    }

    /// Another host: the last one's watches, logs, shells, table and contexts let go of.
    fn leave_host(&self) {
        self.stop_watch();
        if let Some(f) = self.state.borrow_mut().contexts_follow.take() {
            f.abort();
        }
        self.frame.forget();
        {
            let mut s = self.state.borrow_mut();
            s.generation += 1;
            s.context = None;
            s.server.clear();
            s.removed = None;
            s.contexts.clear();
            s.sections.clear();
            s.custom.clear();
            s.rows.clear();
            s.inspected = None;
            s.ns_by_context.clear();
        }
        self.set_pickers(&[], None);
    }

    fn stop_watch(&self) {
        if let Some(w) = self.state.borrow_mut().watch.take() {
            w.abort();
        }
    }

    /// The host's kubeconfig contexts read, the one wanted then picked and read; without kubectl there, what's missing.
    fn read_contexts(self: &Rc<Self>, asked: Option<String>) {
        let host_name = self.state.borrow().host_name.clone();
        self.frame.reading(false, false, &say("kube.connecting", &[("context", host_name.as_str().into())]));
        let (client, host) = (self.client(), self.state.borrow().host.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, KubeReply>(client, kube_view::contexts()).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().host != host {
                return;
            }
            match reply {
                Err(e) => view.frame.show_error(&host_name, &e, "", "", ""),
                Ok(r) if r.missing.is_some() => view.frame.show_missing(r.missing.as_ref().expect("missing"), "window.kubernetes"),
                Ok(r) => {
                    view.frame.read();
                    view.got_contexts(r.contexts.unwrap_or_default(), r.r#where.unwrap_or_default(), asked, r.error);
                }
            }
        });
    }

    fn got_contexts(self: &Rc<Self>, contexts: Vec<KubeContext>, place: String, asked: Option<String>, error: Option<String>) {
        self.set_contexts(contexts);
        let names = self.state.borrow().contexts.len();
        let error = error.filter(|e| !e.is_empty());
        self.state.borrow_mut().none_yet = names == 0 && error.is_none();
        let host_name = self.state.borrow().host_name.clone();
        if let Some(e) = error {
            return self.frame.say(&format!("{host_name}: {e}"));
        }
        if names == 0 {
            let place = if place.is_empty() { say("kube.no_kubeconfig", &[]) } else { place };
            return self.frame.say(&say("kube.no_context", &[("where", place.into())]));
        }
        // (the one shown was removed: no other is picked for you)
        if asked.is_none() && self.state.borrow().removed.is_some() {
            return;
        }
        let last = if self.here() {
            self.settings.as_ref().and_then(|f| {
                let now = f.current();
                now.kube_context.map(|c| (c, now.kube_context_server.unwrap_or_default()))
            })
        } else {
            let s = self.state.borrow();
            s.host.as_ref().and_then(|h| s.last_context.get(h).cloned())
        };
        // (the context shown, if there is one and it's still there: kept)
        let shown = self.state.borrow().context.clone().filter(|c| asked.is_none() && self.state.borrow().contexts.iter().any(|k| &k.name == c));
        let want = shown.clone().or_else(|| kube_view::pick_context(&self.state.borrow().contexts, asked.as_deref(), last.as_ref(), true));
        match (want, shown) {
            (Some(w), Some(s)) if w == s => self.load(true, false),
            (Some(w), _) => self.switch_context(&w, None),
            _ => {}
        }
    }

    /// The host's contexts as they are now, in both pickers; what was kept of one that's gone let go of.
    fn set_contexts(&self, contexts: Vec<KubeContext>) {
        let keys: Vec<Key> = contexts.iter().map(kube_view::key_of).collect();
        let gone: Vec<Key> = self.state.borrow().contexts.iter().map(kube_view::key_of).filter(|k| !keys.contains(k)).collect();
        for key in gone {
            self.state.borrow_mut().ns_by_context.remove(&key);
            if self.here() {
                let now = self.settings();
                if now.kube_context.as_deref() == Some(key.0.as_str()) && now.kube_context_server.clone().unwrap_or_default() == key.1 {
                    self.update_settings(|s| {
                        s.kube_context = None;
                        s.kube_context_server = None;
                    });
                }
            } else {
                let mut s = self.state.borrow_mut();
                if let Some(h) = s.host.clone()
                    && s.last_context.get(&h) == Some(&key)
                {
                    s.last_context.remove(&h);
                }
            }
        }
        let names: Vec<String> = contexts.iter().map(|c| c.name.clone()).collect();
        self.state.borrow_mut().contexts = contexts;
        let shown = self.state.borrow().context.clone();
        self.set_pickers(&names, shown.as_deref());
    }

    fn set_pickers(&self, names: &[String], picked: Option<&str>) {
        self.syncing.set(true);
        let list: Vec<&str> = names.iter().map(String::as_str).collect();
        for dd in [&self.context_dd, &self.removed_dd] {
            dd.set_model(Some(&gtk::StringList::new(&list)));
            dd.set_selected(picked.and_then(|p| names.iter().position(|n| n == p)).map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
        }
        self.syncing.set(false);
    }

    /// The host's kubeconfig followed while the view's open (tools add and delete clusters as they go): its host sends
    /// the contexts each time they change. The connection dropped: followed again in a while.
    fn watch_contexts(self: &Rc<Self>) {
        let host = self.state.borrow().host.clone();
        let weak = Rc::downgrade(self);
        let handle = super::follow(self.client(), kube_view::follow_contexts(), move |item| {
            let Some(view) = weak.upgrade() else { return false };
            if view.state.borrow().host != host {
                return false;
            }
            match item {
                Ok(frame) if frame.op == "kube_contexts" => {
                    if let Ok(c) = frame.decode::<KubeContexts>() {
                        view.contexts_changed(c.contexts.unwrap_or_default(), c.r#where.unwrap_or_default());
                    }
                    true
                }
                _ => {
                    view.state.borrow_mut().contexts_follow = None;
                    let weak = Rc::downgrade(&view);
                    let host = host.clone();
                    glib::timeout_add_local_once(Duration::from_secs(5), move || {
                        if let Some(view) = weak.upgrade()
                            && view.frame.is_open()
                            && view.state.borrow().host == host
                            && view.state.borrow().contexts_follow.is_none()
                        {
                            view.watch_contexts();
                        }
                    });
                    false
                }
            }
        });
        self.state.borrow_mut().contexts_follow = Some(handle);
    }

    /// The contexts changed: the pickers keep up; the one shown gone, so is its cluster (removed). None shown yet, as
    /// there was none: the one wanted picked.
    fn contexts_changed(self: &Rc<Self>, contexts: Vec<KubeContext>, place: String) {
        if !self.frame.is_open() {
            return;
        }
        let before = self.current();
        let had = self.state.borrow().context.is_some();
        let gone = had && !contexts.iter().any(|c| kube_view::key_of(c) == before);
        let empty = contexts.is_empty();
        let (removed, none_yet) = {
            let s = self.state.borrow();
            (s.removed.is_some(), s.none_yet)
        };
        if !had && !removed && !empty && none_yet {
            return self.got_contexts(contexts, place, None, None);
        }
        self.set_contexts(contexts);
        if gone {
            self.cluster_removed();
        } else if empty && !removed {
            let place = if place.is_empty() { say("kube.no_kubeconfig", &[]) } else { place };
            self.frame.say(&say("kube.no_context", &[("where", place.into())]));
        }
    }

    /// The context shown went from the kubeconfig: everything read from it let go of; the view says it was removed,
    /// with the contexts there are to pick from. No other is picked for you.
    fn cluster_removed(&self) {
        let Some(name) = self.state.borrow().context.clone() else { return };
        self.stop_watch();
        {
            let mut s = self.state.borrow_mut();
            s.removed = Some(name.clone());
            s.context = None;
            s.server.clear();
            s.sections.clear();
            s.generation += 1;
            s.rows.clear();
            s.home_key = None;
            s.home_history.clear();
        }
        self.frame.hide_details();
        self.frame.clear();
        // (its logs' and shells' tabs: what they ran is stopped, and they say so)
        self.frame.dock.gone(&name, &say("kube.removed_state", &[]));
        for dd in [&self.context_dd, &self.removed_dd] {
            self.syncing.set(true);
            dd.set_selected(gtk::INVALID_LIST_POSITION);
            self.syncing.set(false);
        }
        self.frame.show_page("removed");
        self.frame.say(&say("kube.removed_status", &[("context", name.as_str().into())]));
    }

    /// A context's sidebar, namespaces and nodes read, then the page; the table fades meanwhile. It shows namespaces,
    /// else those it showed last time.
    fn switch_context(self: &Rc<Self>, name: &str, namespaces: Option<Vec<String>>) {
        if !self.state.borrow().contexts.iter().any(|c| c.name == name) {
            return;
        }
        self.stop_watch();
        let (server, key, seq) = {
            let mut s = self.state.borrow_mut();
            let server = s.contexts.iter().find(|c| c.name == name).and_then(|c| c.server.clone()).unwrap_or_default();
            s.context = Some(name.to_owned());
            s.server = server.clone();
            s.removed = None;
            s.sections.clear();
            s.custom.clear();
            s.namespaces.clear();
            let key = (name.to_owned(), server.clone());
            let shown = namespaces.or_else(|| s.ns_by_context.get(&key).cloned().flatten());
            s.ns_shown = shown.clone();
            s.ns_by_context.insert(key.clone(), shown);
            s.generation += 1;
            s.watch_fails = 0;
            (server, key, s.generation)
        };
        self.frame.clear();
        let names: Vec<String> = self.state.borrow().contexts.iter().map(|c| c.name.clone()).collect();
        self.set_pickers(&names, Some(name));
        self.sync_namespaces();
        if self.here() {
            self.update_settings(|s| {
                s.kube_context = Some(key.0.clone());
                s.kube_context_server = Some(key.1.clone());
            });
        } else {
            let mut s = self.state.borrow_mut();
            if let Some(h) = s.host.clone() {
                s.last_context.insert(h, key);
            }
        }
        self.frame.hide_details();
        self.frame.dock.close_all();
        self.frame.reading(false, true, &say("kube.connecting", &[("context", name.into())]));
        let client = self.client();
        let (weak, name) = (Rc::downgrade(self), name.to_owned());
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, KubeReply>(client, kube_view::connect(&name, &server)).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().generation != seq {
                return;
            }
            match reply {
                Err(e) => view.frame.show_error(&name, &e, "", "", ""),
                Ok(r) => {
                    if let Some(dep) = &r.missing {
                        return view.frame.show_missing(dep, "window.kubernetes");
                    }
                    if r.removed == Some(true) {
                        return view.cluster_removed();
                    }
                    if view.failed(&name, r.fault.clone(), r.error.clone()) {
                        return;
                    }
                    view.connected(r.sections.unwrap_or_default(), r.namespaces.unwrap_or_default(), r.nodes.and_then(|n| n.as_i64()).unwrap_or(0));
                }
            }
        });
    }

    /// Why it can't be read, in the table's place; whether it couldn't.
    fn failed(&self, context: &str, fault: Option<client_core::wire::types::KubeFault>, error: Option<String>) -> bool {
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

    fn connected(self: &Rc<Self>, sections: Vec<KubeSection>, namespaces: Vec<String>, nodes: i64) {
        {
            let mut s = self.state.borrow_mut();
            s.sections = sections;
            s.namespaces = namespaces.into_iter().filter(|n| !n.is_empty()).collect();
            s.node_count = nodes;
            // (the page shown, if this cluster serves it; else Home, else its pods)
            let served = |p: &KubePage| p.served != Some(false);
            let all: Vec<KubePage> = s.sections.iter().flat_map(|x| x.pages.iter().flatten().cloned()).collect();
            let keep = s.page.as_ref().and_then(|p| all.iter().find(|q| page_key(q) == page_key(p) && served(q)).cloned());
            s.page = keep
                .or_else(|| all.iter().find(|q| q.source.as_deref() == Some("summary")).cloned())
                .or_else(|| all.iter().find(|q| q.resource == "pods").cloned());
        }
        self.fill_side();
        self.sync_namespaces();
        self.update_nodes();
        self.load(false, true);
    }

    /// Freelens' categories: a category of one kind is that kind's row (Home, Nodes, Events…); a category of several
    /// a heading that folds them away. Kinds the cluster doesn't serve are dimmed; those only some clusters have are
    /// listed only where they're served.
    fn fill_side(self: &Rc<Self>) {
        let s = self.state.borrow();
        let context = s.context.clone().unwrap_or_default();
        let mut rows = Vec::new();
        for section in &s.sections {
            let pages: Vec<&KubePage> = section.pages.iter().flatten().filter(|p| p.optional != Some(true) || p.served == Some(true)).collect();
            if pages.is_empty() {
                continue;
            }
            let icon = section.icon.clone().unwrap_or_default();
            let single = pages.len() == 1 && pages[0].title == section.title;
            if !single {
                rows.push(Side::Head { title: section.title.clone(), icon: icon.clone(), folds: Some(s.folded.contains(&section.title)) });
            }
            for page in pages {
                let off = (page.served == Some(false)).then(|| say("kube.not_served", &[("context", context.as_str().into()), ("kind", page.title.as_str().into())]));
                rows.push(Side::Page {
                    key: page_key(page),
                    title: page.title.clone(),
                    icon: single.then(|| icon.clone()),
                    nested: !single,
                    section: (!single).then(|| section.title.clone()),
                    off,
                });
                // (custom resources opened from their definitions: after the definitions' row)
                if page.resource == "customresourcedefinitions" {
                    for custom in &s.custom {
                        rows.push(Side::Page { key: page_key(custom), title: custom.title.clone(), icon: None, nested: true, section: Some(section.title.clone()), off: None });
                    }
                }
            }
        }
        let picked = s.page.as_ref().map(page_key).unwrap_or_default();
        drop(s);
        self.frame.set_side(rows, &picked);
    }

    fn find_page(&self, key: &str) -> Option<KubePage> {
        let s = self.state.borrow();
        s.sections.iter().flat_map(|x| x.pages.iter().flatten()).chain(s.custom.iter()).find(|p| page_key(p) == key).cloned()
    }

    fn pick_page(self: &Rc<Self>, key: &str) {
        let page = self.find_page(key);
        if page.is_none() {
            return;
        }
        self.state.borrow_mut().page = page;
        self.frame.select_page(key);
        self.frame.hide_details();
        self.update_nodes();
        self.load(false, true);
    }

    /// Nodes in the sidebar, and the Node column, only on a cluster of more than one node (or while it's shown).
    fn update_nodes(&self) {
        let (many, on_nodes) = {
            let s = self.state.borrow();
            (s.node_count > 1, s.page.as_ref().is_some_and(|p| p.resource == "nodes"))
        };
        self.frame.show_page_row("nodes", many || on_nodes);
        self.frame.show_column("Node", many);
    }

    // ---- namespaces

    fn sync_namespaces(&self) {
        let shown = self.state.borrow().ns_shown.clone();
        self.ns_label.set_label(&kube_view::ns_summary(shown.as_deref()));
        let tip = match &shown {
            Some(n) if n.len() > 2 => n.join(", "),
            _ => say("kube.namespaces_tip", &[]),
        };
        self.ns_button.set_tooltip_text(Some(&tip));
    }

    /// The namespaces list: the cluster's, and any shown that it didn't list; a click shows only it, Shift, Ctrl or ⌘
    /// adds it; none picked, all of them.
    fn fill_namespace_list(self: &Rc<Self>, pop: &gtk::Popover) {
        let (all, shown) = {
            let s = self.state.borrow();
            let mut all: BTreeSet<String> = s.namespaces.iter().cloned().collect();
            all.extend(s.ns_shown.iter().flatten().cloned());
            (all, s.ns_shown.clone().unwrap_or_default())
        };
        let items = all.into_iter().map(|n| crate::host_list::Item { key: n.clone(), name: n, icon: String::new() }).collect();
        let (weak, popover) = (Rc::downgrade(self), pop.downgrade());
        let on_pick: Rc<dyn Fn(String, bool)> = Rc::new(move |ns, additive| {
            let Some(view) = weak.upgrade() else { return };
            let mut picks: BTreeSet<String> = view.state.borrow().ns_shown.iter().flatten().cloned().collect();
            client_core::desktop::pick_filter(&mut picks, &ns, additive);
            view.show_namespaces((!picks.is_empty()).then(|| picks.into_iter().collect()));
            if let Some(pop) = popover.upgrade() {
                if additive {
                    view.fill_namespace_list(&pop);
                } else {
                    pop.popdown();
                }
            }
        });
        pop.set_child(Some(&crate::host_list::list(items, &shown, &say("kube.filter", &[]), true, on_pick)));
    }

    /// These namespaces' objects shown (None: every namespace's): the list has them all already, so the table's
    /// filtered (Home's totals are the host's to add up again).
    fn show_namespaces(self: &Rc<Self>, names: Option<Vec<String>>) {
        {
            let mut s = self.state.borrow_mut();
            s.ns_shown = names.clone();
            if let Some(c) = s.context.clone() {
                let key = (c, s.server.clone());
                s.ns_by_context.insert(key, names);
            }
        }
        self.sync_namespaces();
        if self.state.borrow().page.as_ref().is_some_and(|p| p.source.as_deref() == Some("summary")) {
            return self.load(false, true);
        }
        self.frame.refilter();
    }

    /// Only ns's objects (a namespace clicked or opened); None: every namespace's. From a kind that isn't in
    /// namespaces (the Namespaces page), its pods.
    fn set_namespace(self: &Rc<Self>, ns: Option<String>) {
        let namespaced = self.state.borrow().page.as_ref().is_some_and(|p| p.namespaced == Some(true));
        if namespaced {
            return self.show_namespaces(ns.map(|n| vec![n]));
        }
        {
            let mut s = self.state.borrow_mut();
            s.ns_shown = ns.map(|n| vec![n]);
            if let Some(c) = s.context.clone() {
                let key = (c, s.server.clone());
                let shown = s.ns_shown.clone();
                s.ns_by_context.insert(key, shown);
            }
        }
        self.sync_namespaces();
        self.pick_page("pods");
    }

    // ---- a page's objects

    /// The page's objects read (switch: another kind or context, so the table fades till they're in).
    fn load(self: &Rc<Self>, quiet: bool, switch: bool) {
        let (context, server, page, seq) = {
            let mut s = self.state.borrow_mut();
            let (Some(context), Some(page)) = (s.context.clone(), s.page.clone()) else { return };
            s.generation += 1;
            s.watch_fails = 0;
            (context, s.server.clone(), page, s.generation)
        };
        self.stop_watch();
        if page.source.as_deref() == Some("summary") {
            return self.read_summary(quiet, switch, seq);
        }
        self.frame.reading(quiet, switch, &say("kube.reading", &[("kind", page.title.to_lowercase().as_str().into()), ("context", context.as_str().into())]));
        let client = self.client();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, KubeReply>(client, kube_view::list(&context, &server, &page)).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().generation != seq {
                return;
            }
            match reply {
                Err(e) => view.frame.show_error(&context, &e, "", "", ""),
                Ok(r) => view.listed(&context, page, seq, r),
            }
        });
    }

    fn listed(self: &Rc<Self>, context: &str, mut page: KubePage, seq: u64, r: KubeReply) {
        if let Some(dep) = &r.missing {
            return self.frame.show_missing(dep, "window.kubernetes");
        }
        if r.removed == Some(true) {
            return self.cluster_removed();
        }
        if self.failed(context, r.fault.clone(), r.error.clone()) {
            return;
        }
        // (a custom resource's, as its definition names it there)
        if let Some(p) = &r.page
            && page.crd.clone().flatten().is_some()
        {
            page.title = p.title.clone();
            page.namespaced = p.namespaced;
            let mut s = self.state.borrow_mut();
            if let Some(c) = s.custom.iter_mut().find(|c| page_key(c) == page_key(&page)) {
                *c = page.clone();
            }
            s.page = Some(page.clone());
        }
        let columns: Vec<Column> = r.columns.iter().flatten().map(|c| Column { title: c.title.clone(), kind: c.kind.clone().flatten() }).collect();
        self.state.borrow_mut().columns = columns;
        self.show(&page, r.rows.unwrap_or_default(), r.metrics.flatten());
        if page.resource == "events" {
            self.frame.sort_by("Last Seen");
        }
        self.update_nodes();
        self.watch_page(seq, page);
    }

    /// Rows in the table (read or watched), the object selected kept selected (or the one an owner link asked for).
    fn show(self: &Rc<Self>, page: &KubePage, rows: Vec<KubeRow>, metrics: Option<bool>) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64());
        let shown: Vec<Row> = rows.iter().map(|r| Row::kube(r, now)).collect();
        let columns = {
            let mut s = self.state.borrow_mut();
            s.rows = rows.into_iter().map(|r| (kube_view::row_id(r.namespace.as_deref().unwrap_or(""), &r.name), r)).collect();
            s.columns.clone()
        };
        let metered = page.resource == "pods" || page.resource == "nodes";
        *self.frame.extra.borrow_mut() = if metered && metrics == Some(false) { say("kube.no_metrics", &[]) } else { String::new() };
        let saved = self.settings().kube_filters.and_then(|mut all| all.remove(&page_key(page)));
        let pending = self.frame.pick_pending();
        let missed = self.frame.show_rows(&page_key(page), &page.title.to_lowercase(), columns, shown, saved.as_ref());
        if missed && let Some(id) = pending {
            let owner = id.rsplit('/').next().unwrap_or(&id).to_owned();
            let context = self.state.borrow().context.clone().unwrap_or_default();
            self.frame.set_note(&say("kube.owner_missing", &[("owner", owner.as_str().into()), ("kind", page.title.to_lowercase().as_str().into()), ("context", context.as_str().into())]));
        }
    }

    /// The page's kind watched (not Secrets: their values would come with them; nor Helm's releases): its host sends
    /// the rows whole as they change. Ended: watched again after a second, after 5 s if it failed; after three
    /// failures in a row, read every so often instead (the timer), and said so.
    fn watch_page(self: &Rc<Self>, seq: u64, page: KubePage) {
        if page.source.as_deref() != Some("kubectl") || self.state.borrow().generation != seq || !self.frame.is_open() {
            return;
        }
        let (context, server) = self.current();
        let weak = Rc::downgrade(self);
        let seen = Rc::new(Cell::new(false));
        let watched = page.clone();
        let handle = super::follow(self.client(), kube_view::watch(&context, &server, &page), move |item| {
            let Some(view) = weak.upgrade() else { return false };
            if view.state.borrow().generation != seq {
                return false;
            }
            match item {
                Ok(frame) if frame.op == "kube_rows" => {
                    seen.set(true);
                    if let Ok(r) = frame.decode::<KubeRows>() {
                        view.state.borrow_mut().watch_fails = 0;
                        view.show(&watched, r.rows.unwrap_or_default(), r.metrics.flatten());
                        if let Some(note) = r.note.filter(|n| !n.is_empty()) {
                            view.frame.set_note(&note);
                        }
                    }
                    true
                }
                other => {
                    let end = match &other {
                        Ok(frame) if frame.op == "kube_end" => frame.decode::<KubeEnd>().ok(),
                        _ => None,
                    };
                    view.state.borrow_mut().watch = None;
                    if end.as_ref().is_some_and(|e| e.removed == Some(true)) {
                        view.cluster_removed();
                        return false;
                    }
                    let code = end.as_ref().and_then(|e| e.code.as_ref()).and_then(|c| c.as_i64()).unwrap_or(i64::from(other.is_err()));
                    let failed = code != 0 && !seen.get();
                    if failed {
                        let fails = {
                            let mut s = view.state.borrow_mut();
                            s.watch_fails += 1;
                            s.watch_fails
                        };
                        if fails >= 3 {
                            let why = end.and_then(|e| e.fault.map(|f| f.title.to_lowercase())).unwrap_or_else(|| say("kube.kubectl_exited", &[("code", code.into())]));
                            view.frame.set_note(&say("kube.cant_watch", &[("kind", watched.title.to_lowercase().as_str().into()), ("why", why.into()), ("seconds", (REFRESH.as_secs() as i64).into())]));
                            return false;
                        }
                    }
                    let weak = Rc::downgrade(&view);
                    let again = watched.clone();
                    glib::timeout_add_local_once(Duration::from_millis(if failed { 5000 } else { 1000 }), move || {
                        if let Some(view) = weak.upgrade()
                            && view.state.borrow().watch.is_none()
                        {
                            view.watch_page(seq, again);
                        }
                    });
                    false
                }
            }
        });
        self.state.borrow_mut().watch = Some(handle);
    }

    /// Home's totals, for the namespaces shown, as the host adds them up; only the samples since the newest here.
    fn read_summary(self: &Rc<Self>, quiet: bool, switch: bool, seq: u64) {
        let (context, server) = self.current();
        let (namespaces, since, fresh) = {
            let mut s = self.state.borrow_mut();
            let key = (s.host.clone(), context.clone(), s.ns_shown.clone());
            if s.home_key.as_ref() != Some(&key) {
                s.home_key = Some(key);
                s.home_history.clear();
            }
            let since = s.home_history.last().and_then(|h| h.at.as_ref()).and_then(serde_json::Number::as_f64);
            (s.ns_shown.clone(), since, std::mem::take(&mut s.fresh))
        };
        self.frame.reading(quiet, switch, &say("kube.reading", &[("kind", "home".into()), ("context", context.as_str().into())]));
        let client = self.client();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, KubeReply>(client, kube_view::summary(&context, &server, namespaces, since, fresh)).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().generation != seq {
                // (Refresh's read-now isn't lost with a dropped answer)
                if fresh {
                    view.state.borrow_mut().fresh = true;
                }
                return;
            }
            let r = match reply {
                Err(e) => return view.frame.show_error(&context, &e, "", "", ""),
                Ok(r) => r,
            };
            if let Some(dep) = &r.missing {
                return view.frame.show_missing(dep, "window.kubernetes");
            }
            if r.removed == Some(true) {
                return view.cluster_removed();
            }
            if view.failed(&context, r.fault.clone(), r.error.clone()) {
                return;
            }
            let summary = r.summary.unwrap_or_default();
            let history = {
                let mut s = view.state.borrow_mut();
                let at = |h: &client_core::wire::types::KubeSample| h.at.as_ref().and_then(serde_json::Number::as_f64).unwrap_or(0.);
                // (a sample from before this history began: another cluster's, the context's name reused)
                let began = summary.began.as_ref().and_then(serde_json::Number::as_f64).unwrap_or(0.);
                let mut held: Vec<_> = s.home_history.iter().filter(|h| at(h) >= began).cloned().collect();
                let last = held.last().map(at);
                held.extend(summary.history.iter().flatten().filter(|h| last.is_none_or(|l| at(h) > l)).cloned());
                let minutes = summary.minutes.as_ref().and_then(|m| m.as_i64()).filter(|m| *m > 0).unwrap_or(30) as f64;
                let edge = held.last().map_or(0., |h| at(h) - 60. * minutes);
                held.retain(|h| at(h) >= edge);
                s.home_history = held.clone();
                held
            };
            view.home.show(&summary, &history);
            view.frame.show_page("home");
            let note = if summary.metrics == Some(true) { String::new() } else { say("kube.no_metrics", &[]) };
            view.frame.say(&note);
        });
    }

    // ---- an object: its YAML

    fn inspect(self: &Rc<Self>, id: &str) {
        let Some(row) = self.state.borrow().rows.get(id).cloned() else { return };
        let Some(page) = self.state.borrow().page.clone() else { return };
        let ns = row.namespace.clone().unwrap_or_default();
        self.frame.show_details(&kube_view::details_title(&page.title, &row.name, &ns));
        let version = row.version.clone().unwrap_or_default();
        // (the table read again, this object no different: its YAML stays)
        if self.state.borrow().inspected.as_ref() == Some(&(id.to_owned(), version.clone())) && page.source.as_deref() == Some("kubectl") {
            return;
        }
        let again = self.state.borrow().inspected.as_ref().is_some_and(|(i, _)| i == id);
        self.state.borrow_mut().inspected = Some((id.to_owned(), version));
        self.frame.details.root.set_opacity(0.5);
        let (context, server) = self.current();
        let host = self.state.borrow().host.clone();
        let client = self.client();
        let (weak, id) = (Rc::downgrade(self), id.to_owned());
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, KubeReply>(client, kube_view::yaml(&context, &server, &page, &ns, &row.name)).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().inspected.as_ref().map(|(i, _)| i.as_str()) != Some(id.as_str()) || view.current().0 != context || view.state.borrow().host != host {
                return;
            }
            let r = match reply {
                Ok(r) if r.removed == Some(true) => return view.cluster_removed(),
                Ok(r) => r,
                Err(e) => KubeReply { text: Some(format!("# {e}\n")), ..KubeReply::default() },
            };
            let adj = view.frame.details.scroll.vadjustment();
            let at = if again { adj.value() } else { 0. };
            let file = r.file.clone().unwrap_or_else(|| "object.yaml".to_owned());
            view.frame.details.load(&r.text.clone().unwrap_or_else(|| format!("# {}\n", r.error.clone().unwrap_or_default())), &file);
            let links = r
                .refs
                .unwrap_or_default()
                .into_iter()
                .map(|f| Link {
                    line: f.line.as_i64().unwrap_or(0) as i32,
                    column: f.column.and_then(|c| c.as_i64()).unwrap_or(0) as i32,
                    length: f.length.and_then(|c| c.as_i64()).unwrap_or(0) as i32,
                    target: (f.kind.unwrap_or_default(), f.name.unwrap_or_default(), f.namespace.filter(|n| !n.is_empty()).unwrap_or_else(|| ns.clone())),
                })
                .collect();
            let weak = Rc::downgrade(&view);
            view.frame.details.set_links(
                links,
                Rc::new(move |(kind, name, ns): (String, String, String)| {
                    if let Some(view) = weak.upgrade() {
                        if kind == "Namespace" {
                            view.set_namespace(Some(name));
                        } else {
                            view.go_to(&kind, &name, &ns, None);
                        }
                    }
                }),
            );
            if at > 0. {
                glib::idle_add_local_once(move || adj.set_value(at.min(adj.upper() - adj.page_size())));
            }
            view.frame.details.root.set_opacity(1.);
        });
    }

    /// What controls an object (its Controlled By, clicked): a ReplicaSet's Deployment, a Job's CronJob, when it has
    /// one; its page, with it selected.
    fn go_to_owner(self: &Rc<Self>, id: &str) {
        let Some(row) = self.state.borrow().rows.get(id).cloned() else { return };
        let (Some(kind), Some(name)) = (row.owner_kind.clone().filter(|k| !k.is_empty()), row.owner_name.clone().filter(|n| !n.is_empty())) else { return };
        let ns = row.namespace.clone().unwrap_or_default();
        self.frame.say(&say("kube.finding", &[("kind", kind.as_str().into()), ("name", name.as_str().into())]));
        let (context, server) = self.current();
        let seq = self.state.borrow().generation;
        let client = self.client();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, KubeReply>(client, kube_view::owner(&context, &server, &kind, &name, &ns)).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().generation != seq || view.current().0 != context {
                return;
            }
            match reply {
                Ok(r) if r.removed == Some(true) => view.cluster_removed(),
                Ok(r) => {
                    let k = r.kind.filter(|k| !k.is_empty()).unwrap_or(kind);
                    let n = r.name.filter(|n| !n.is_empty()).unwrap_or(name);
                    view.go_to(&k, &n, &ns, r.resource.filter(|r| !r.is_empty()));
                }
                Err(_) => view.go_to(&kind, &name, &ns, None),
            }
        });
    }

    /// An object's page (its kind's), with it selected once it's in.
    fn go_to(self: &Rc<Self>, kind: &str, name: &str, ns: &str, resource: Option<String>) {
        let resource = resource.unwrap_or_else(|| kube_view::resource_of(kind));
        let page = {
            let s = self.state.borrow();
            s.sections
                .iter()
                .flat_map(|x| x.pages.iter().flatten())
                .find(|p| p.resource.split('.').next() == Some(resource.as_str()) && p.served != Some(false))
                .cloned()
        };
        let Some(page) = page else {
            self.frame.update_status();
            return self.frame.set_note(&say("kube.no_page", &[("kind", kind.into()), ("name", name.into())]));
        };
        let namespaced = page.namespaced == Some(true);
        let shown = self.state.borrow().ns_shown.clone();
        if namespaced && let Some(mut shown) = shown.filter(|s| !ns.is_empty() && !s.iter().any(|n| n == ns)) {
            shown.push(ns.to_owned());
            self.show_namespaces(Some(shown));
        }
        self.frame.search.set_text("");
        self.frame.pick_when_read(Some(kube_view::row_id(if namespaced { ns } else { "" }, name)));
        self.pick_page(&page_key(&page));
    }

    /// A row activated: a namespace, its pods; a custom resource's definition, its objects (its page added after the
    /// definitions').
    fn activated(self: &Rc<Self>, id: &str) {
        let Some(page) = self.state.borrow().page.clone() else { return };
        let Some(row) = self.state.borrow().rows.get(id).cloned() else { return };
        match page.resource.as_str() {
            "namespaces" => self.set_namespace(Some(row.name)),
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
                if self.find_page(&key).is_none() {
                    self.state.borrow_mut().custom.push(custom);
                    self.fill_side();
                }
                self.pick_page(&key);
            }
            _ => {}
        }
    }

    // ---- a pod: logs, a shell, deleting it

    /// The Pods table's last column: its logs, a shell in it, and ⋮ (Delete, Force delete).
    fn pod_buttons(self: &Rc<Self>, cell: &gtk::Box, id: &str) {
        if !self.state.borrow().page.as_ref().is_some_and(|p| p.resource == "pods") {
            return;
        }
        let logs = gtk::Button::builder().icon_name("baude-logs-symbolic").tooltip_text(say("kube.logs", &[])).css_classes(["flat", "kube-row-btn"]).build();
        let shell = gtk::Button::builder().icon_name("utilities-terminal-symbolic").tooltip_text(say("kube.shell", &[])).css_classes(["flat", "kube-row-btn"]).build();
        let more = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text(say("common.delete", &[])).css_classes(["flat", "kube-row-btn"]).build();
        cell.append(&logs);
        cell.append(&shell);
        cell.append(&more);
        let (weak, i) = (Rc::downgrade(self), id.to_owned());
        logs.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.show_logs(&i);
            }
        });
        let (weak, i) = (Rc::downgrade(self), id.to_owned());
        shell.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.show_shell(&i);
            }
        });
        let pop = gtk::Popover::builder().has_arrow(false).css_classes(["menu"]).build();
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        for (label, force) in [(say("common.delete", &[]), false), (say("kube.force_delete", &[]), true)] {
            let item = gtk::Button::builder().label(label).css_classes(["flat"]).build();
            if let Some(l) = item.child().and_downcast::<gtk::Label>() {
                l.set_xalign(0.);
            }
            let (weak, i, p) = (Rc::downgrade(self), id.to_owned(), pop.clone());
            item.connect_clicked(move |_| {
                p.popdown();
                if let Some(view) = weak.upgrade() {
                    view.ask_delete(&i, force);
                }
            });
            column.append(&item);
        }
        pop.set_child(Some(&column));
        more.set_popover(Some(&pop));
    }

    /// A pod's containers ([(name, init)]) and its default one.
    fn containers(&self, id: &str) -> Option<(KubeRow, Vec<(String, bool)>, String)> {
        let row = self.state.borrow().rows.get(id).cloned()?;
        let cs = row.containers.clone().unwrap_or_default().into_iter().map(|c| (c.name, c.init == Some(true))).collect();
        let default = row.default.clone().unwrap_or_default();
        Some((row, cs, default))
    }

    /// A pod's logs in a tab of the dock (its tab again, if it has one): its default container's, followed; the
    /// container picked, or its previous run's, from the tab's controls.
    fn show_logs(self: &Rc<Self>, id: &str) {
        let Some((row, cs, default)) = self.containers(id) else { return };
        let (context, server) = self.current();
        let ns = row.namespace.clone().unwrap_or_default();
        let key = format!("logs\u{1}{context}\u{1}{id}");
        if let Some(tab) = self.frame.dock.find(&key) {
            return self.frame.dock.show(&tab);
        }
        if cs.is_empty() {
            return self.frame.set_note(&say("kube.no_containers", &[("pod", row.name.as_str().into())]));
        }
        let wrap = self.settings().kube_log_wrap == Some(true);
        let wv = Rc::downgrade(self);
        let logs = LogsTab::new(wrap, move |on| {
            if let Some(view) = wv.upgrade() {
                view.update_settings(|s| s.kube_log_wrap = Some(on));
                view.frame.dock.wrap_all(on);
            }
        });
        let names: Vec<String> = cs.iter().map(|(n, init)| if *init { say("kube.init_container", &[("name", n.as_str().into())]) } else { n.clone() }).collect();
        let list: Vec<&str> = names.iter().map(String::as_str).collect();
        let container = gtk::DropDown::from_strings(&list);
        container.set_tooltip_text(Some(&say("kube.container", &[])));
        container.set_selected(kube_view::log_container(&cs, &default) as u32);
        let previous = gtk::ToggleButton::builder().label(say("kube.previous", &[])).tooltip_text(say("kube.previous_tip", &[])).css_classes(["flat"]).build();
        logs.controls.insert_child_after(&container, Some(&logs.state));
        logs.controls.insert_child_after(&previous, Some(&container));
        let running: Rc<RefCell<Option<tokio::task::AbortHandle>>> = Rc::new(RefCell::new(None));
        let start = {
            let (logs, running, weak, cs, container, previous) = (Rc::downgrade(&logs), Rc::clone(&running), Rc::downgrade(self), cs.clone(), container.downgrade(), previous.downgrade());
            let started = Rc::new(Cell::new(0u64));
            let (context, server, ns, pod) = (context.clone(), server.clone(), ns.clone(), row.name.clone());
            Rc::new(move || {
                let (Some(logs), Some(view), Some(container), Some(previous)) = (logs.upgrade(), weak.upgrade(), container.upgrade(), previous.upgrade()) else { return };
                // (what the stream before it still had queued isn't shown in this one)
                started.set(started.get() + 1);
                let mine = started.get();
                let current = Rc::clone(&started);
                if let Some(old) = running.borrow_mut().take() {
                    old.abort();
                }
                let Some((name, _)) = cs.get(container.selected() as usize) else { return };
                let earlier = previous.is_active();
                logs.restart();
                logs.state.set_label(&say(if earlier { "kube.previous_run" } else { "kube.following" }, &[]));
                let reader = Rc::downgrade(&logs);
                let handle = super::follow(view.client(), kube_view::logs(&context, &server, &ns, &pod, name, earlier), move |item| {
                    let Some(logs) = reader.upgrade() else { return false };
                    if current.get() != mine {
                        return false;
                    }
                    match item {
                        Ok(frame) if frame.op == "kube_text" => {
                            if let Ok(t) = frame.decode::<KubeText>() {
                                logs.text(&t.text.unwrap_or_default());
                            }
                            true
                        }
                        Ok(frame) if frame.op == "kube_end" => {
                            let end = frame.decode::<KubeEnd>().ok();
                            let code = end.as_ref().and_then(|e| e.code.as_ref()).and_then(|c| c.as_i64()).unwrap_or(0);
                            let said = end.as_ref().and_then(|e| e.said.clone()).unwrap_or_default();
                            let label = if end.as_ref().is_some_and(|e| e.removed == Some(true)) {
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
                            logs.state.set_label(&label);
                            false
                        }
                        Ok(frame) => {
                            let said = frame.decode_error().map(|e| e.error).unwrap_or(frame.op.clone());
                            logs.state.set_label(&say("kube.kubectl_error", &[("error", said.as_str().into())]));
                            false
                        }
                        Err(e) => {
                            logs.state.set_label(&say("kube.kubectl_error", &[("error", e.as_str().into())]));
                            false
                        }
                    }
                });
                *running.borrow_mut() = Some(handle);
            })
        };
        let s = Rc::downgrade(&start);
        container.connect_selected_notify(move |_| {
            if let Some(s) = s.upgrade() {
                s();
            }
        });
        let s = Rc::downgrade(&start);
        previous.connect_toggled(move |_| {
            if let Some(s) = s.upgrade() {
                s();
            }
        });
        start();
        // (the tab keeps it: the controls only point at it)
        let keep = Rc::clone(&start);
        let focus = Rc::downgrade(&logs);
        self.frame.dock.add(Tab {
            key,
            context: context.clone(),
            icon: "baude-logs-symbolic",
            title: format!("{} · {ns}", row.name),
            tip: format!("{context} · {ns} · {}", row.name),
            controls: logs.controls.clone(),
            body: logs.code.root.clone().upcast(),
            stop: Box::new(move || {
                let _ = &keep;
                if let Some(h) = running.borrow_mut().take() {
                    h.abort();
                }
            }),
            focus: Box::new(move || {
                if let Some(l) = focus.upgrade() {
                    l.code.view.grab_focus();
                }
            }),
            logs: Some(logs),
        });
    }

    /// A shell in a pod in a new tab of the dock (Multiplex's terminal: a Bot can reach it), in its default container
    /// of its running ones; another picked, another shell. Run on the host, only on the cluster it was shown.
    fn show_shell(self: &Rc<Self>, id: &str) {
        let Some((row, cs, default)) = self.containers(id) else { return };
        let names: Vec<String> = cs.into_iter().filter(|(_, init)| !init).map(|(n, _)| n).collect();
        if names.is_empty() {
            return self.frame.set_note(&say("kube.no_containers", &[("pod", row.name.as_str().into())]));
        }
        let (Some(network), Some(host)) = (self.app.network(), self.state.borrow().host.clone()) else { return };
        let (context, server) = self.current();
        let ns = row.namespace.clone().unwrap_or_default();
        let controls = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).margin_end(4).build();
        let state = gtk::Label::builder().xalign(1.).css_classes(["dim-label", "caption"]).build();
        controls.append(&state);
        let list: Vec<&str> = names.iter().map(String::as_str).collect();
        let container = gtk::DropDown::from_strings(&list);
        container.set_tooltip_text(Some(&say("kube.container", &[])));
        container.set_selected(names.iter().position(|n| *n == default).unwrap_or(0) as u32);
        controls.append(&container);
        let slot = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).hexpand(true).build();
        let term: Rc<RefCell<Option<Rc<crate::terminal::Term>>>> = Rc::new(RefCell::new(None));
        let title = format!("{} · {ns} · {context}", row.name);
        let start = {
            let (term, slot, state, container, names) = (Rc::clone(&term), slot.clone(), state.clone(), container.downgrade(), names.clone());
            let (context, server, ns, pod, title) = (context.clone(), server.clone(), ns.clone(), row.name.clone(), title.clone());
            Rc::new(move || {
                let Some(container) = container.upgrade() else { return };
                if let Some(old) = term.borrow_mut().take() {
                    old.closing.set(true);
                    old.stop();
                    crate::terminal::bots::terminals().remove(&old);
                    slot.remove(&old.root);
                }
                let Some(name) = names.get(container.selected() as usize) else { return };
                let Some(mut run) = crate::terminal::view::hosted_run_on(&network, &host) else { return };
                if let crate::terminal::Run::Hosted(h) = &mut run {
                    h.argv = Some(kube_view::shell_argv(&context, &server, &ns, &pod, name));
                }
                let t = crate::terminal::Term::new(crate::terminal::next_id(), run, Some(title.clone()));
                crate::terminal::bots::terminals().add(&t);
                let said = state.clone();
                t.hooks.borrow_mut().exited = Some(Rc::new(move |t| {
                    said.set_label(&say("kube.kubectl_exited", &[("code", i64::from(t.status.get().unwrap_or(0)).into())]));
                }));
                state.set_label("");
                slot.append(&t.root);
                t.vte.grab_focus();
                *term.borrow_mut() = Some(t);
            })
        };
        let s = Rc::downgrade(&start);
        container.connect_selected_notify(move |_| {
            if let Some(s) = s.upgrade() {
                s();
            }
        });
        start();
        let (stop, focus, keep) = (Rc::clone(&term), Rc::clone(&term), Rc::clone(&start));
        self.frame.dock.add(Tab {
            key: format!("shell\u{1}{}", crate::terminal::next_id()),
            context: context.clone(),
            icon: "utilities-terminal-symbolic",
            title: format!("{} · {ns}", row.name),
            tip: title,
            controls,
            body: slot.upcast(),
            stop: Box::new(move || {
                let _ = &keep;
                if let Some(t) = stop.borrow_mut().take() {
                    t.closing.set(true);
                    t.stop();
                    crate::terminal::bots::terminals().remove(&t);
                }
            }),
            focus: Box::new(move || {
                if let Some(t) = focus.borrow().as_ref() {
                    t.vte.grab_focus();
                }
            }),
            logs: None,
        });
    }

    /// Ask before deleting a pod (force: at once, not waiting for it to stop), naming it, its namespace and context,
    /// saying plainly when it's a remote cluster. Nothing runs unless you say Delete; only on that cluster.
    fn ask_delete(self: &Rc<Self>, id: &str, force: bool) {
        let Some(row) = self.state.borrow().rows.get(id).cloned() else { return };
        let window = self.app.window();
        let (context, server) = self.current();
        let ns = row.namespace.clone().unwrap_or_default();
        let local = self.state.borrow().contexts.iter().find(|c| c.name == context).and_then(|c| c.local).unwrap_or(false);
        let owner = row.owner_kind.as_deref().filter(|k| !k.is_empty()).zip(row.owner_name.as_deref().filter(|n| !n.is_empty()));
        let (heading, body, response) = kube_view::delete_ask(&row.name, &ns, &context, local, force, owner);
        let dialog = adw::AlertDialog::builder().heading(heading).body(body).default_response("cancel").close_response("cancel").build();
        dialog.add_response("cancel", &say("common.cancel", &[]));
        dialog.add_response("delete", &response);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let weak = Rc::downgrade(self);
        let name = row.name.clone();
        let host = self.state.borrow().host.clone();
        dialog.connect_response(None, move |_, response| {
            let Some(view) = weak.upgrade() else { return };
            if response != "delete" || view.current() != (context.clone(), server.clone()) || view.state.borrow().host != host {
                return;
            }
            view.frame.set_note(&say(if force { "kube.force_deleting" } else { "kube.deleting" }, &[("name", name.as_str().into())]));
            let client = view.client();
            let (weak, context, server, ns, name, host) = (Rc::downgrade(&view), context.clone(), server.clone(), ns.clone(), name.clone(), host.clone());
            glib::spawn_future_local(async move {
                let reply = tokio_call::<_, KubeReply>(client, kube_view::delete(&context, &server, &ns, &name, force)).await;
                let Some(view) = weak.upgrade() else { return };
                if view.current().0 != context || view.state.borrow().host != host {
                    return;
                }
                match reply {
                    Ok(r) if r.removed == Some(true) => view.cluster_removed(),
                    Ok(r) => {
                        view.frame.set_note(&r.said.filter(|s| !s.is_empty()).or(r.error).unwrap_or_default());
                        view.load(true, false);
                    }
                    Err(e) => view.frame.set_note(&e),
                }
            });
        });
        dialog.present(window.as_ref());
    }
}
