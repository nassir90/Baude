//! What ☰ → Docker and ☰ → Kubernetes are both made of (GTK's resources::Frame), over the window
//! as ☰'s views are: the top bar (the title, the host, the view's pickers, a filter, Refresh, close), the sidebar of
//! pages (a category's heading folding its pages away, a page the cluster doesn't serve dimmed), a page's objects in a
//! table (sorted by any column, column filters, a namespace or an owner a link, a pod's containers as squares, its
//! status line; or why it can't be read, or what's missing on the host, or a page of the view's own), the object
//! selected shown beside it, logs and shells in the dock under them. Esc closes the open list, then the picked dock
//! tab, then what's beside the table, then the view. client_core::resources holds what isn't drawing: rows, sort
//! order, filters, the status line's words. Each view (docker.rs, kube.rs) fills its frame and acts on what's done in
//! it (Shell::res_* hands it to the view by Which).

pub mod databases;
pub mod dock;
pub mod docker;
pub mod kube;
pub mod kube_home;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
    rc::Rc,
    time::Instant,
};

use client_core::{
    copy::say,
    resources::{self, Column, Filters, Row},
    wire::types::Dep,
};
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, Entity, FocusHandle, FontWeight, Hsla, InteractiveElement, InteractiveText,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledText,
    Window, anchored, deferred, div, list, prelude::FluentBuilder, px, relative, svg, uniform_list,
};
use gpui_kit::press::{OpensOnPress as _, PicksOnRelease as _};
use gpui_kit::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
};

pub use crate::host_list::Item;
use crate::pick_list::{PickList, PickRow};
use client_core::kube_contexts;
/// What a pick in a list does (crate::host_list's).
pub type OnPick<H> = crate::host_list::Pick<H>;
use dock::{Kind, Tab};
use crate::{ui::bar_button, words::words};
use self::{docker::DockerOps, kube::KubeOps, kube_home::KubeHomeOps};

/// The views ☰ opens (Docker, Kubernetes, Databases), as the window showing them keeps them.
#[derive(Default)]
pub struct ResViews {
    pub docker: Option<Box<docker::DockerView>>,
    pub kube: Option<Box<kube::KubeView>>,
    pub databases: Option<Box<databases::DbView>>,
    /// Databases' reads: the latest's, an older one's answer dropped.
    pub db_generation: u64,
}

/// What a view asks first, in the window's own alert; answered, docker_remove or kube_delete does it.
pub enum ResAsk {
    DockerRemove { id: String, context: String, host: String },
    KubeDelete { name: String, namespace: String, context: String, server: String, host: String, force: bool },
}

/// The window showing ☰'s views (Baude's, Record's): where they're kept, its settings (the contexts, filters and folds
/// they keep), the hosts it reaches and how, its toasts and alerts, its host list's search.
pub trait ResourcesHost: Sized + 'static {
    fn views(&self) -> &ResViews;
    fn views_mut(&mut self) -> &mut ResViews;
    fn res_settings(&self) -> &client_core::state::Settings;
    fn res_save_setting(&mut self, change: impl FnOnce(&mut client_core::state::Settings));
    fn res_network(&self) -> &client_core::network::Network;
    fn res_runtime(&self) -> tokio::runtime::Handle;
    /// This machine's host's key.
    fn res_local(&self) -> Option<String>;
    /// The host a view opens on when none's named.
    fn res_host_for_new(&self) -> Option<String>;
    fn res_toast(&mut self, said: impl Into<String>, cx: &mut Context<Self>);
    /// heading and body asked, Cancel or go (destructive); go: ask done (docker_remove, kube_delete).
    fn res_ask(&mut self, id: &'static str, heading: String, body: String, go: String, ask: ResAsk, cx: &mut Context<Self>);
    /// The host list's search box (crate::host_list's).
    fn res_host_search(&self) -> &Entity<InputState>;
    /// A list opened: its search emptied, its placeholder placeholder, focused.
    fn res_list_opened(&mut self, placeholder: &str, window: &mut Window, cx: &mut Context<Self>);
    /// A list closed: the focus back where typing goes.
    fn res_list_closed(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// request sent to the host remote (typed, on the wire), its answer to then on the window's thread.
    fn res_call_host<Q: client_core::wire::Message + Send + Sync + 'static, R: client_core::wire::Message + Send + 'static>(
        &mut self,
        remote: &str,
        request: Q,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<R, String>, &mut Context<Self>) + 'static,
    ) {
        let client = self.res_network().client(remote);
        let task = self.res_runtime().spawn(async move { client_core::host_ask::call::<Q, R>(client, &request).await });
        cx.spawn(async move |weak, cx| {
            let reply = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                then(this, reply, cx);
                cx.notify();
            });
        })
        .detach();
    }
    /// Open a resource view in its own window on the same host.
    fn res_open_view_window(&mut self, _kind: ResourceWindow, _host: String, _window: &mut Window, _cx: &mut Context<Self>) -> Result<(), String> {
        Err(String::new())
    }
    /// A view closed: the focus back where typing goes (Baude's box, Record's page).
    fn res_focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// A view opened: the window's own menu closed.
    fn res_close_menu(&mut self) {}
    fn res_detached(&self) -> bool { false }

    /// Whether a view can move out into a window of its own (its ⧉ shown).
    fn res_can_move_out(&self) -> bool {
        false
    }
}

/// The resource displayed instead of the chat in a dedicated window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceWindow {
    Docker,
    Kubernetes,
    Databases { sample: bool },
}

/// Which view a frame is: what's done in it goes to that view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Docker,
    Kube,
}

/// A row of the sidebar: a category's heading, or a page (nested under a heading, or a category of its own).
pub enum Side {
    /// folds: whether a click on it folds its pages away (and whether they are now).
    Head { title: String, icon: String, folds: Option<bool> },
    /// section: the heading it's under (folded with it); off: dimmed, with why (a kind the cluster doesn't serve).
    Page { key: String, title: String, icon: Option<String>, nested: bool, section: Option<String>, off: Option<String> },
}

/// A pod's container as its square shows it: its name, look (ok, starting, restarted, bad, done), state in words,
/// and whether it's an init container.
#[derive(Clone)]
pub struct Square {
    pub name: String,
    pub look: String,
    pub words: String,
    pub init: bool,
}

/// What's in the table's place.
#[derive(Default)]
pub enum Body {
    /// Nothing read yet.
    #[default]
    Empty,
    Table,
    /// Why it can't be read: what went wrong, the command that fixes it, all its tool wrote (shown folded).
    Error { title: String, why: String, fix: String, said: String, more: bool },
    /// Its tool isn't on the host.
    Missing(Box<Dep>),
    /// A page of the view's own (Kubernetes' removed cluster).
    Own(&'static str),
}

/// A page's table: its columns, the rows read, how they're sorted and filtered, the one selected.
pub struct Table {
    pub page: String,
    pub what: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Rc<Row>>,
    /// The column sorted by and whether it's ascending.
    pub sort: (usize, bool),
    pub filters: Filters,
    pub selected: Option<String>,
    /// The column whose funnel's list is open.
    pub funnel: Option<usize>,
    pub scroll: gpui::UniformListScrollHandle,
}

/// A name in an object's text that's another object (a link): where it is, and what it names.
#[derive(Clone)]
pub struct Link {
    pub line: usize,
    pub column: usize,
    pub length: usize,
    pub target: (String, String, String),
}

pub struct Details {
    pub title: String,
    pub text: String,
    pub file: String,
    pub reading: bool,
    /// Names of other objects in it (Kubernetes'): drawn underlined, a click opens them.
    pub links: Vec<Link>,
}

/// The frame's state: everything drawn but the view's own pickers and what it asks of its host.
pub struct Frame {
    pub side: Vec<Side>,
    pub page: String,
    /// The headings folded.
    pub folded: BTreeSet<String>,
    /// Pages not listed (Nodes on a cluster of one node).
    pub hidden_pages: BTreeSet<String>,
    pub body: Body,
    pub table: Option<Table>,
    /// Columns not shown, by title (Node on a cluster of one node).
    pub hidden_columns: BTreeSet<String>,
    pub status: String,
    note: Option<(String, Instant)>,
    /// What the status line says after the count (no metrics), and the namespaces it's in (Kubernetes').
    pub extra: String,
    pub count_in: Option<String>,
    /// Only rows of these namespaces kept (their ids' first part), None: all.
    pub only_namespaces: Option<Vec<String>>,
    /// The object to select once its page's rows are in (an owner or a link clicked).
    pub pending: Option<String>,
    /// A read's under way (the spinner, unless quiet); the table faded while another page or context comes.
    pub loading: bool,
    pub spinning: bool,
    pub faded: bool,
    pub details: Option<Details>,
    pub dock: dock::Dock,
    /// A row's ⋮ open.
    pub row_menu: Option<String>,
    /// When a bar picker's list was last closed by a click outside it: that click on its own button doesn't open it
    /// again.
    pub lists_closed_at: Option<(&'static str, Instant)>,
    /// The filter box to be emptied as it's next drawn (asked where the window can't be had: a reply, a link's click).
    pub clear_filter: bool,
    pub filter: Entity<InputState>,
    pub find: Entity<InputState>,
    pub focus: FocusHandle,
    /// The timer runs while it's open; its epoch, bumped as it's stopped or started (an older loop then ends).
    pub ticking: bool,
    pub tick_epoch: u64,
}

impl Table {
    /// The rows shown, in order: those the filter box, the column filters and the namespaces shown keep, sorted.
    pub fn shown(&self, query: &str, only: Option<&[String]>) -> Vec<Rc<Row>> {
        let mut rows: Vec<Rc<Row>> = self
            .rows
            .iter()
            .filter(|r| r.shows(query) && self.filters.keeps(r, None))
            .filter(|r| only.is_none_or(|ns| ns.iter().any(|n| r.id.split_once('/').is_some_and(|(rn, _)| rn == n))))
            .cloned()
            .collect();
        let (col, asc) = self.sort;
        rows.sort_by(|a, b| {
            let o = resources::order(a.key(col), b.key(col));
            if asc { o } else { o.reverse() }
        });
        rows
    }
}

impl Frame {
    pub fn new(filter: Entity<InputState>, find: Entity<InputState>, focus: FocusHandle) -> Self {
        Self {
            side: Vec::new(),
            page: String::new(),
            folded: BTreeSet::new(),
            hidden_pages: BTreeSet::new(),
            body: Body::Empty,
            table: None,
            hidden_columns: BTreeSet::new(),
            status: String::new(),
            note: None,
            extra: String::new(),
            count_in: None,
            only_namespaces: None,
            pending: None,
            loading: false,
            spinning: false,
            faded: false,
            details: None,
            dock: dock::Dock::default(),
            row_menu: None,
            lists_closed_at: None,
            clear_filter: false,
            filter,
            find,
            focus,
            ticking: false,
            tick_epoch: 0,
        }
    }

    pub fn shown_rows(&self, query: &str) -> Vec<Rc<Row>> {
        self.table.as_ref().map(|t| t.shown(query, self.only_namespaces.as_deref())).unwrap_or_default()
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.status = text.into();
    }

    /// A read begun: the spinner (unless quiet), the table faded if it's another context or page (switch).
    pub fn reading(&mut self, quiet: bool, switch: bool, said: &str) {
        self.loading = true;
        self.faded |= switch;
        if !quiet {
            self.say(said);
            self.spinning = true;
        }
    }

    /// A read done (whatever it brought).
    pub fn read(&mut self) {
        self.loading = false;
        self.spinning = false;
        self.faded = false;
    }

    /// Said first in the status line for a while, through the refreshes meanwhile (what an action did).
    pub fn set_note(&mut self, text: &str, query: &str) {
        self.note = Some((text.to_owned(), Instant::now() + std::time::Duration::from_secs(30)));
        if self.table.is_some() {
            self.update_status(query);
        } else {
            self.say(text);
        }
    }

    pub fn update_status(&mut self, query: &str) {
        let Some(t) = &self.table else { return };
        let fresh = self.note.as_ref().filter(|(_, until)| *until > Instant::now()).map(|(n, _)| n.clone());
        let shown = self.shown_rows(query).len();
        let count = resources::status(None, shown, t.rows.len(), &t.what, "");
        let count = match &self.count_in {
            Some(ns) => say("kube.in_namespaces", &[("shown", count.as_str().into()), ("namespaces", ns.as_str().into())]),
            None => count,
        };
        self.status = [fresh.as_deref().unwrap_or(""), &count, &self.extra].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    }

    /// The page can't be read: why, instead of the table, and its title in the status line.
    pub fn show_error(&mut self, context: &str, title: &str, why: &str, fix: &str, said: &str) {
        self.read();
        self.body = Body::Error { title: title.to_owned(), why: why.to_owned(), fix: fix.to_owned(), said: said.to_owned(), more: false };
        self.say(format!("{context}: {title}"));
    }

    /// Its tool isn't on the host: what's missing and how it's installed, in the table's place.
    pub fn show_missing(&mut self, dep: &Dep) {
        self.read();
        if let Some(t) = &mut self.table {
            t.rows.clear();
        }
        self.body = Body::Missing(Box::new(dep.clone()));
        self.say("");
    }

    /// Another host: nothing of the last one's kept; the shells' terminals given back to be closed.
    pub fn forget(&mut self) -> Vec<Entity<crate::term::Terminal>> {
        let terms = self.dock.close_all();
        self.details = None;
        self.table = None;
        self.body = Body::Empty;
        self.note = None;
        self.pending = None;
        terms
    }

    /// Another cluster: its rows, its note and an object waiting to be picked let go of.
    pub fn clear(&mut self) {
        self.note = None;
        self.pending = None;
        if let Some(t) = &mut self.table {
            t.rows.clear();
        }
    }

    /// The rows read for a page (what: what it lists, for the count): its table made anew if its page or columns
    /// changed (its filters as kept); the row selected kept selected, or the one asked for (pending) selected. Whether
    /// the one asked for wasn't among them.
    pub fn show_rows(&mut self, page: &str, what: &str, columns: Vec<Column>, rows: Vec<Row>, saved: Option<&BTreeMap<String, Vec<String>>>, query: &str) -> bool {
        self.read();
        self.body = Body::Table;
        let rebuild = self.table.as_ref().is_none_or(|t| t.page != page || t.columns != columns);
        if rebuild {
            let first = columns.iter().position(|c| c.kind.as_deref() == Some("name")).unwrap_or(0);
            self.table = Some(Table {
                page: page.to_owned(),
                what: what.to_owned(),
                filters: Filters::new(columns.clone(), saved),
                columns,
                rows: Vec::new(),
                sort: (first, true),
                selected: None,
                funnel: None,
                scroll: gpui::UniformListScrollHandle::new(),
            });
        }
        let pending = self.pending.take();
        let asked = pending.is_some();
        let mut found = false;
        if let Some(t) = &mut self.table {
            t.what = what.to_owned();
            t.rows = rows.into_iter().map(Rc::new).collect();
            if let Some(id) = pending {
                found = t.rows.iter().any(|r| r.id == id);
                if found {
                    t.selected = Some(id);
                }
            }
        }
        self.update_status(query);
        if asked && found && let Some(t) = &self.table {
            let id = t.selected.clone();
            if let Some(at) = self.shown_rows(query).iter().position(|r| Some(&r.id) == id.as_ref()) {
                t.scroll.scroll_to_item(at, gpui::ScrollStrategy::Center);
            }
        }
        asked && !found
    }

    /// The page the table's built for.
    pub fn table_page(&self) -> Option<String> {
        self.table.as_ref().map(|t| t.page.clone())
    }

    pub fn first_id(&self, query: &str) -> Option<String> {
        self.shown_rows(query).first().map(|r| r.id.clone())
    }

    pub fn selected(&self) -> Option<String> {
        self.table.as_ref().and_then(|t| t.selected.clone())
    }

    /// What's beside the table hidden (its row no longer selected).
    pub fn hide_details(&mut self) {
        self.details = None;
        if let Some(t) = &mut self.table {
            t.selected = None;
        }
    }

    /// The table sorted by a column (the latest events first: by Last Seen).
    pub fn sort_by(&mut self, title: &str) {
        if let Some(t) = &mut self.table
            && let Some(i) = t.columns.iter().position(|c| c.title == title)
        {
            t.sort = (i, true);
        }
    }

    /// A list over the frame is open (a funnel's, a row's ⋮).
    fn list_open(&self) -> bool {
        self.row_menu.is_some() || self.table.as_ref().is_some_and(|t| t.funnel.is_some())
    }
}

/// What a frame's table draws from its view: a row's buttons, its containers' squares.
pub struct RowParts {
    /// By row id: (logs, shell, the ⋮ menu's items: (label, what it does)).
    pub buttons: HashMap<String, (bool, bool, Vec<(String, RowAct)>)>,
    /// By row id: its containers (a Pods page).
    pub squares: HashMap<String, Vec<Square>>,
    /// Whether rows have buttons at all (their column kept).
    pub any_buttons: bool,
}

/// What a row's ⋮ item does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RowAct {
    Docker(client_core::resources::DockerAct),
    Delete { force: bool },
}

const ROW_H: f32 = 30.;
const BUTTONS_W: f32 = 3. * 26. + 8.;

pub trait ResCore: ResourcesHost {
    /// The host list (crate::host_list's), for a menu or drop-down to hold: a pick not added closes it.
    fn res_host_list(&self, id: &str, items: Vec<Item>, picked: &[String], several: bool, on_pick: OnPick<Self>, cx: &mut Context<Self>) -> gpui::Div {
        crate::host_list::list(
            self.res_host_search(),
            id,
            items,
            picked,
            several,
            std::rc::Rc::new(move |this: &mut Self, key, additive, window, cx| {
                on_pick(this, key, additive, window, cx);
                if !additive {
                    this.res_list_closed(window, cx);
                }
            }),
            cx,
        )
    }

    /// A view's contexts to pick one from: in order of their names, many of them searched and under their groups' names.
    fn res_context_list(&self, w: Which, id: &'static str, names: &[String], picked: Option<&str>, on_pick: impl Fn(&mut Self, &str, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let ink = crate::model_palette::Ink { fg: theme.foreground, dim: theme.muted_foreground };
        let rows: Vec<PickRow> = kube_contexts::listed(names.iter().map(String::as_str))
            .into_iter()
            .map(|c| PickRow {
                group: c.group,
                ticked: picked == Some(c.name.as_str()),
                tip: (c.name.chars().count() > 32).then(|| c.name.clone().into()),
                ..PickRow::new(c.name.clone(), c.name)
            })
            .collect();
        let searched = rows.len() > kube_contexts::SEARCHED;
        let now = picked.map(str::to_owned);
        let (host, closing) = (cx.entity().downgrade(), cx.entity().downgrade());
        let list = PickList::new(id, self.res_host_search(), rows, ink, say("kube.no_context_match", &[]), move |name, window, cx| {
            let _ = host.update(cx, |this, cx| {
                this.res_context_list_closed(w, window, cx);
                // (the one it's on: nothing to read again)
                if now.as_deref() != Some(name) {
                    on_pick(this, name, cx);
                }
            });
        })
        .searched(searched)
        .max(360.)
        .on_close(move |window, cx| {
            let _ = closing.update(cx, |this, cx| this.res_context_list_closed(w, window, cx));
        });
        popup(list, cx.theme(), 260.).into_any_element()
    }

    /// The contexts put away: the keys back to the view, the list not there to have them.
    fn res_context_list_closed(&mut self, w: Which, window: &mut Window, cx: &mut Context<Self>) {
        self.res_close_view_lists(w);
        if let Some(focus) = self.res(w).map(|f| f.focus.clone()) {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn res(&self, w: Which) -> Option<&Frame> {
        match w {
            Which::Docker => self.views().docker.as_ref().map(|d| &d.frame),
            Which::Kube => self.views().kube.as_ref().map(|k| &k.frame),
        }
    }

    fn res_mut(&mut self, w: Which) -> Option<&mut Frame> {
        match w {
            Which::Docker => self.views_mut().docker.as_mut().map(|d| &mut d.frame),
            Which::Kube => self.views_mut().kube.as_mut().map(|k| &mut k.frame),
        }
    }

    /// A frame for a view, its filter and find boxes and its focus made (the filter's words refilter it).
    fn res_frame(w: Which, window: &mut Window, cx: &mut Context<Self>) -> Frame {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(say("kube.filter", &[])));
        cx.subscribe_in(&filter, window, move |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.res_refilter(w, cx);
            }
        })
        .detach();
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(say("code_view.find_tip", &[])));
        cx.subscribe_in(&find, window, move |this, input, event, _, cx| match event {
            InputEvent::PressEnter { .. } => {
                let q = input.read(cx).value().to_string();
                if let Some(Tab { kind: Kind::Logs(l), .. }) = this.res_mut(w).and_then(|f| f.dock.current()) {
                    l.find_next(&q);
                }
                cx.notify();
            }
            InputEvent::Change => {
                if let Some(Tab { kind: Kind::Logs(l), .. }) = this.res_mut(w).and_then(|f| f.dock.current()) {
                    l.found_at = None;
                }
                cx.notify();
            }
            _ => {}
        })
        .detach();
        Frame::new(filter, find, cx.focus_handle())
    }

    fn res_query(&self, w: Which, cx: &gpui::App) -> String {
        self.res(w).map(|f| f.filter.read(cx).value().trim().to_lowercase()).unwrap_or_default()
    }

    fn res_refilter(&mut self, w: Which, cx: &mut Context<Self>) {
        let q = self.res_query(w, cx);
        if let Some(f) = self.res_mut(w) {
            f.update_status(&q);
        }
        cx.notify();
    }

    fn res_note(&mut self, w: Which, text: &str, cx: &mut Context<Self>) {
        let q = self.res_query(w, cx);
        if let Some(f) = self.res_mut(w) {
            f.set_note(text, &q);
        }
        cx.notify();
    }

    fn res_release(&mut self, cx: &mut gpui::App) {
        if let Some(k) = self.views_mut().kube.as_mut() {
            k.stop_all_watches();
        }
        for kind in [Which::Docker, Which::Kube] {
            if let Some(frame) = self.res_mut(kind) {
                let terms = frame.forget();
                self.res_close_terms(terms, cx);
            }
        }
    }

    fn res_close_terms(&mut self, terms: Vec<Entity<crate::term::Terminal>>, cx: &mut gpui::App) {
        for t in terms {
            t.update(cx, |t, cx| t.close(cx));
            crate::term_bots::bots(cx).update(cx, |b, _| b.remove(&t));
        }
    }

    /// Shown: focused, its timer going (the list read again every so often, quietly, while it's open and nothing's
    /// being read; the view says whether it reads then).
    fn res_present(&mut self, w: Which, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.res_mut(w) else { return };
        let focus = f.focus.clone();
        window.focus(&focus, cx);
        if f.ticking {
            return;
        }
        f.ticking = true;
        f.tick_epoch += 1;
        let epoch = f.tick_epoch;
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(10)).await;
                let Ok(go) = weak.update(cx, |this, cx| {
                    let Some(f) = this.res(w) else { return false };
                    if !f.ticking || f.tick_epoch != epoch {
                        return false;
                    }
                    if !f.loading {
                        this.res_reload(w, true, cx);
                    }
                    true
                }) else {
                    return;
                };
                if !go {
                    return;
                }
            }
        })
        .detach();
    }

    fn res_is_open(&self, w: Which) -> bool {
        self.res(w).is_some_and(|f| f.ticking)
    }

    /// Closed: its logs stopped, its shells closed, the timer stopped (the view lets go of the rest); the box given
    /// the focus back.
    fn res_close(&mut self, w: Which, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.res_mut(w) else { return };
        f.ticking = false;
        f.tick_epoch += 1;
        f.row_menu = None;
        let terms = f.forget();
        self.res_close_terms(terms, cx);
        match w {
            Which::Docker => self.docker_closed(cx),
            Which::Kube => self.kube_closed(cx),
        }
        if self.res_detached() {
            window.remove_window();
            return;
        }
        self.res_focus_back(window, cx);
        cx.notify();
    }

    /// Esc: the open list closed, then the picked dock tab, then what's beside the table, then the view.
    fn res_escape(&mut self, w: Which, window: &mut Window, cx: &mut Context<Self>) {
        if self.res_view_list_open(w) {
            self.res_close_view_lists(w);
            return cx.notify();
        }
        let Some(f) = self.res_mut(w) else { return };
        if f.list_open() {
            f.row_menu = None;
            if let Some(t) = &mut f.table {
                t.funnel = None;
            }
        } else if f.dock.is_open() {
            let at = f.dock.picked;
            return self.res_close_tab(w, at, window, cx);
        } else if f.details.is_some() {
            f.hide_details();
            self.res_hidden(w);
        } else {
            return self.res_close(w, window, cx);
        }
        cx.notify();
    }

    /// A dock tab closed (a shell's terminal closed and let go of); the view keeps the focus (Esc still reaches it).
    fn res_close_tab(&mut self, w: Which, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.res_mut(w) else { return };
        let focus = f.focus.clone();
        if let Some(tab) = f.dock.close(at) {
            match tab.kind {
                Kind::Shell { term, .. } => self.res_close_terms(term.into_iter().collect(), cx),
                Kind::Logs(_) => {}
            }
        }
        window.focus(&focus, cx);
        cx.notify();
    }

    // ---- what's done in a frame, handed to its view

    fn res_reload(&mut self, w: Which, quiet: bool, cx: &mut Context<Self>) {
        match w {
            Which::Docker => self.docker_reload(quiet, cx),
            Which::Kube => self.kube_reload(quiet, cx),
        }
    }

    fn res_try_again(&mut self, w: Which, cx: &mut Context<Self>) {
        match w {
            Which::Docker => self.docker_try_again(cx),
            Which::Kube => self.kube_try_again(cx),
        }
    }

    fn res_page(&mut self, w: Which, key: &str, cx: &mut Context<Self>) {
        if let Some(f) = self.res_mut(w) {
            f.page = key.to_owned();
            f.hide_details();
        }
        match w {
            Which::Docker => self.docker_page(key, cx),
            Which::Kube => self.kube_page(key, cx),
        }
    }

    fn res_select(&mut self, w: Which, id: &str, cx: &mut Context<Self>) {
        let Some(f) = self.res_mut(w) else { return };
        f.row_menu = None;
        let Some(t) = f.table.as_mut() else { return };
        let again = t.selected.as_deref() == Some(id);
        t.selected = Some(id.to_owned());
        match w {
            Which::Docker => self.docker_select(id, again, cx),
            Which::Kube => self.kube_select(id, again, cx),
        }
        cx.notify();
    }

    fn res_hidden(&mut self, w: Which) {
        if w == Which::Kube
            && let Some(k) = self.views_mut().kube.as_mut()
        {
            k.inspected = None;
        }
    }

    fn res_activate(&mut self, w: Which, id: &str, cx: &mut Context<Self>) {
        if w == Which::Kube {
            self.kube_activated(id, cx);
        }
    }

    fn res_link(&mut self, w: Which, owner: bool, target: &str, cx: &mut Context<Self>) {
        if w == Which::Kube {
            if owner {
                self.kube_go_to_owner(target, cx);
            } else {
                self.kube_set_namespace(Some(target.to_owned()), cx);
            }
        }
    }

    fn res_text_link(&mut self, w: Which, target: (String, String, String), cx: &mut Context<Self>) {
        if w == Which::Kube {
            let (kind, name, ns) = target;
            if kind == "Namespace" {
                self.kube_set_namespace(Some(name), cx);
            } else {
                self.kube_go_to(&kind, &name, &ns, None, cx);
            }
        }
    }

    fn res_row_act(&mut self, w: Which, id: &str, act: RowAct, cx: &mut Context<Self>) {
        match (w, act) {
            (Which::Docker, RowAct::Docker(a)) => self.docker_act(id, a, cx),
            (Which::Kube, RowAct::Delete { force }) => self.kube_ask_delete(id, force, cx),
            _ => {}
        }
    }

    fn res_logs(&mut self, w: Which, id: &str, cx: &mut Context<Self>) {
        match w {
            Which::Docker => self.docker_logs(id, cx),
            Which::Kube => self.kube_logs(id, cx),
        }
    }

    fn res_shell(&mut self, w: Which, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match w {
            Which::Docker => self.docker_shell(id, window, cx),
            Which::Kube => self.kube_shell(id, window, cx),
        }
    }

    /// A log's container or Previous changed (Kubernetes'): followed again as picked.
    fn res_log_pick(&mut self, w: Which, at: usize, cx: &mut Context<Self>) {
        if w == Which::Kube {
            self.kube_log_restart(at, cx);
        }
    }

    /// A shell's container changed (Kubernetes'): another shell, in it.
    fn res_shell_pick(&mut self, w: Which, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if w == Which::Kube {
            self.kube_shell_restart(at, window, cx);
        }
    }

    fn res_filters_saved(&mut self, w: Which, page: String, saved: BTreeMap<String, Vec<String>>) {
        self.res_save_setting(|s| {
            let all = match w {
                Which::Docker => s.docker_filters.get_or_insert_default(),
                Which::Kube => s.kube_filters.get_or_insert_default(),
            };
            if saved.is_empty() {
                all.remove(&page);
            } else {
                all.insert(page, saved);
            }
        });
    }

    fn res_folded(&mut self, w: Which, title: &str, cx: &mut Context<Self>) {
        let Some(f) = self.res_mut(w) else { return };
        if !f.folded.remove(title) {
            f.folded.insert(title.to_owned());
        }
        let all: Vec<String> = f.folded.iter().cloned().collect();
        if w == Which::Kube {
            self.res_save_setting(|s| s.kube_folded = Some(all));
        }
        cx.notify();
    }

    fn res_view_list_open(&self, w: Which) -> bool {
        match w {
            Which::Docker => self.views().docker.as_ref().is_some_and(|d| d.context_open),
            Which::Kube => self.views().kube.as_ref().is_some_and(|k| k.open_list.is_some()),
        }
    }

    /// A bar picker's list (its id's) closing on a click outside it.
    fn res_list_out(&self, w: Which, id: &'static str, cx: &Context<Self>) -> impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
        let entity = cx.entity().downgrade();
        move |_, window, cx| {
            let _ = entity.update(cx, |this, cx| {
                if this.res_view_list_open(w) {
                    this.res_close_view_lists(w);
                    // (typing goes back to the box, unless the click itself puts the focus somewhere: it's after this)
                    this.res_list_closed(window, cx);
                    if let Some(f) = this.res_mut(w) {
                        f.lists_closed_at = Some((id, Instant::now()));
                    }
                    cx.notify();
                }
            });
        }
    }

    /// The click that closed a bar picker's list on its own button shouldn't open it again (another picker's opens
    /// its own).
    fn res_list_just_closed(&mut self, w: Which, id: &'static str) -> bool {
        self.res_mut(w).and_then(|f| f.lists_closed_at.take()).is_some_and(|(was, at)| was == id && at.elapsed() < std::time::Duration::from_millis(250))
    }

    fn res_close_view_lists(&mut self, w: Which) {
        match w {
            Which::Docker => {
                if let Some(d) = self.views_mut().docker.as_mut() {
                    d.context_open = false;
                }
            }
            Which::Kube => {
                if let Some(k) = self.views_mut().kube.as_mut() {
                    k.open_list = None;
                }
            }
        }
    }

    /// A followed op's answers handed to on, on the window's thread, until on says stop (false) or it ends (Err: why,
    /// as the app says it). Abort the handle to stop it (a tab closed).
    fn res_follow<Q: client_core::wire::Message + Send + Sync + 'static>(
        &mut self,
        host: &str,
        request: Q,
        cx: &mut Context<Self>,
        mut on: impl FnMut(&mut Self, Result<client_core::connection::Frame, String>, &mut Context<Self>) -> bool + 'static,
    ) -> tokio::task::AbortHandle {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let client = self.res_network().client(host);
        let task = self.res_runtime().spawn(async move {
            let Some(client) = client else {
                let _ = tx.send(Err(say("host_status.no_answer", &[])));
                return;
            };
            let mut replies = match client.stream(&request).await {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(Err(client_core::host_ask::conn_error(e)));
                    return;
                }
            };
            loop {
                match replies.recv().await {
                    Ok(frame) => {
                        if tx.send(Ok(frame)).is_err() {
                            return;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(client_core::host_ask::conn_error(e)));
                        return;
                    }
                }
            }
        });
        let abort = task.abort_handle();
        let stop = abort.clone();
        cx.spawn(async move |weak, cx| {
            while let Some(item) = rx.recv().await {
                let ended = item.is_err();
                let go = weak.update(cx, |this, cx| on(this, item, cx)).unwrap_or(false);
                if !go || ended {
                    stop.abort();
                    return;
                }
            }
        })
        .detach();
        abort
    }

    // ---- drawing

    /// The view over the window: its bar (the title, the host, pickers), sidebar, table or what's in its place, what's
    /// beside it, the dock.
    fn res_view(
        &mut self,
        w: Which,
        title: String,
        host: String,
        pickers: Vec<AnyElement>,
        own: Option<AnyElement>,
        details_extras: Option<AnyElement>,
        parts: RowParts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        if let Some(f) = self.res_mut(w)
            && std::mem::take(&mut f.clear_filter)
        {
            let filter = f.filter.clone();
            filter.update(cx, |s, cx| s.set_value("", window, cx));
            self.res_refilter(w, cx);
        }
        let bar = self.res_bar(w, title, host, pickers, cx);
        let bar = if self.res_detached() {
            crate::header::Header::new().start(bar).into_any_element()
        } else { bar };
        let side = self.res_side(w, cx);
        let body = match own {
            Some(own) => own,
            None => self.res_body(w, parts, cx),
        };
        let details = self.res_details(w, details_extras, window, cx);
        let dock = self.res_dock(w, cx);
        let f = self.res(w)?;
        let status = f.status.clone();
        let focus = f.focus.clone();
        let lower = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(8.))
                    .bg(theme.background)
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(div().flex_1().min_h_0().child(body))
                            .child(div().px(px(10.)).py(px(4.)).text_size(px(12.)).text_color(theme.muted_foreground).truncate().child(status)),
                    )
                    .children(details),
            )
            .children(dock);
        Some(
            div()
                .id(SharedString::from(format!("res-view-{w:?}")))
                .track_focus(&focus)
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .bg(theme.sidebar)
                .text_color(theme.foreground)
                .occlude()
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.res_escape(w, window, cx);
                    }
                }))
                .child(bar)
                .child(div().flex().flex_1().min_h_0().gap(px(6.)).pr(px(6.)).pb(px(6.)).child(side).child(lower))
                .into_any_element(),
        )
    }

    fn res_bar(&mut self, w: Which, title: String, host: String, pickers: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(f) = self.res(w) else { return div().into_any_element() };
        let spinning = f.spinning;
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(if self.res_detached() { 0. } else if cfg!(target_os = "macos") { 92. } else { 12. }))
            .pr(px(10.))
            .py(px(6.))
            .child(div().font_weight(FontWeight::BOLD).child(title))
            .child(div().text_color(theme.muted_foreground).truncate().child(host))
            .children(pickers)
            .child(div().w(px(220.)).child(Input::new(&f.filter)))
            .child(div().flex_1())
            .child(
                bar_button("res-refresh", if spinning { "adwaita/content-loading-symbolic.svg" } else { "adwaita/view-refresh-symbolic.svg" }, say("common.read_again", &[]), &theme)
                    .on_click(cx.listener(move |this, _, _, cx| this.res_reload(w, false, cx))),
            )
            // (out to a window of its own, as ☰ → Terminal's goes; none where the window has no
            // windows of its own to move it to: Record's)
            .when(self.res_can_move_out(), |el| {
                el.child(
                    bar_button("res-out", "adwaita/window-new-symbolic.svg", say("common.move_out", &[]), &theme)
                        .on_click(cx.listener(move |this, _, window, cx| this.res_move_out(w, window, cx))),
                )
            })
            .when(!self.res_detached(), |bar| bar.child(
                bar_button("res-close", "adwaita/window-close-symbolic.svg", say("images.close", &[]), &theme)
                    .on_click(cx.listener(move |this, _, window, cx| this.res_close(w, window, cx))),
            ))
            .into_any_element()
    }

    /// Move out: the same view, on the same host, whole (its pages, details, shells, logs), over a window of the app's
    /// own; then this one closed.
    fn res_move_out(&mut self, w: Which, window: &mut Window, cx: &mut Context<Self>) {
        let (kind, host) = match w {
            Which::Docker => (ResourceWindow::Docker, self.views().docker.as_ref().and_then(|d| d.host.clone())),
            Which::Kube => (ResourceWindow::Kubernetes, self.views().kube.as_ref().and_then(|k| k.host.clone())),
        };
        let Some(host) = host else { return };
        match self.res_open_view_window(kind, host, window, cx) {
            Ok(()) => {} // Close the source only after the new window opens.
            Err(e) => self.res_toast(e, cx),
        }
    }

    fn res_side(&mut self, w: Which, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let width = crate::theme::number_or("kube.sidebar-width", 230., cx);
        let Some(f) = self.res(w) else { return div().into_any_element() };
        let mut col = div().id("res-side").flex().flex_col().gap(px(2.)).w(px(width)).flex_shrink_0().px(px(6.)).overflow_y_scroll();
        for (i, entry) in f.side.iter().enumerate() {
            match entry {
                Side::Head { title, icon, folds } => {
                    let folded = folds.is_some() && f.folded.contains(title);
                    let t = title.clone();
                    col = col.child(
                        div()
                            .id(("res-head", i))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(6.))
                            .pt(px(8.))
                            .pb(px(2.))
                            .text_color(theme.muted_foreground)
                            .when(!icon.is_empty(), |el| el.child(svg().path(crate::prefs_kit::icon_path(icon)).size(px(16.)).text_color(theme.muted_foreground)))
                            .child(div().flex_1().child(title.clone()))
                            .when(folds.is_some(), |el| {
                                el.cursor_pointer()
                                    .child(svg().path(if folded { "adwaita/pan-end-symbolic.svg" } else { "adwaita/pan-down-symbolic.svg" }).size(px(12.)).text_color(theme.muted_foreground))
                                    .on_click(cx.listener(move |this, _, _, cx| this.res_folded(w, &t, cx)))
                            }),
                    );
                }
                Side::Page { key, title, icon, nested, section, off } => {
                    if f.hidden_pages.contains(key) || section.as_ref().is_some_and(|s| f.folded.contains(s)) {
                        continue;
                    }
                    let on = f.page == *key;
                    let key = key.clone();
                    let off = off.clone();
                    col = col.child(
                        div()
                            .id(("res-page", i))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pl(px(if *nested { 30. } else { 6. }))
                            .pr(px(6.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .when(on, |el| el.bg(theme.foreground.opacity(0.1)))
                            .when_some(icon.clone().filter(|i| !i.is_empty()), |el, icon| {
                                el.child(svg().path(crate::prefs_kit::icon_path(&icon)).size(px(16.)).text_color(theme.foreground))
                            })
                            .child(div().truncate().child(title.clone()))
                            .map(|el| match off {
                                // (a kind the cluster doesn't serve: dimmed, why on hover)
                                Some(why) => el.opacity(0.45).tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(why.clone()).build(window, cx)),
                                None => el
                                    .cursor_pointer()
                                    .when(!on, |el| el.hover(|s| s.bg(theme.foreground.opacity(0.05))))
                                    .on_click(cx.listener(move |this, _, _, cx| this.res_page(w, &key, cx))),
                            }),
                    );
                }
            }
        }
        col.into_any_element()
    }

    fn res_body(&mut self, w: Which, parts: RowParts, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(f) = self.res(w) else { return div().into_any_element() };
        let output = if w == Which::Docker { "docker.output" } else { "kube.kubectl_output" };
        let feature = if w == Which::Docker { "window.docker" } else { "window.kubernetes" };
        match &f.body {
            Body::Empty | Body::Own(_) => div().into_any_element(),
            Body::Missing(dep) => {
                let title = client_core::deps_page::title(dep, feature);
                let fix = dep.fix.clone().flatten();
                centred()
                    .child(svg().path("adwaita/package-x-generic-symbolic.svg").size(px(32.)).text_color(theme.muted_foreground))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).text_center().child(words("res-title", title)))
                    .children(fix.map(|fix| copy_line(w, "res-dep-fix", fix, &theme, cx)))
                    .into_any_element()
            }
            Body::Error { title, why, fix, said, more } => {
                let more = *more;
                let shows_said = !said.is_empty() && said.trim() != why;
                centred()
                    .child(svg().path("adwaita/dialog-warning-symbolic.svg").size(px(32.)).text_color(theme.muted_foreground))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).text_center().child(words("res-title", title.clone())))
                    .when(!why.is_empty(), |el| el.child(div().max_w(px(560.)).text_center().text_color(theme.muted_foreground).child(words("res-why", why.clone()))))
                    .when(!fix.is_empty(), |el| el.child(copy_line(w, "res-fix", fix.clone(), &theme, cx)))
                    .child(
                        div()
                            .id("res-again")
                            .px(px(16.))
                            .py(px(6.))
                            .rounded_full()
                            .bg(theme.foreground.opacity(0.1))
                            .hover(|s| s.bg(theme.foreground.opacity(0.15)))
                            .cursor_pointer()
                            .child(say("common.try_again", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| this.res_try_again(w, cx))),
                    )
                    .when(shows_said, |el| {
                        el.child(
                            div()
                                .id("res-said")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .cursor_pointer()
                                .child(svg().path(if more { "adwaita/pan-down-symbolic.svg" } else { "adwaita/pan-end-symbolic.svg" }).size(px(14.)).text_color(theme.foreground))
                                .child(say(output, &[]))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(Body::Error { more, .. }) = this.res_mut(w).map(|f| &mut f.body) {
                                        *more = !*more;
                                    }
                                    cx.notify();
                                })),
                        )
                        .when(more, |el| {
                            el.child(
                                div()
                                    .id("res-said-text")
                                    .max_w(px(640.))
                                    .max_h(px(220.))
                                    .overflow_y_scroll()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_size(px(12.))
                                    .child(said.clone()),
                            )
                        })
                    })
                    .into_any_element()
            }
            Body::Table => self.res_table(w, parts, cx),
        }
    }

    fn res_table(&mut self, w: Which, parts: RowParts, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let q = self.res_query(w, cx);
        let name_w = crate::theme::number_or("kube.name-width", 220., cx);
        let ns_w = crate::theme::number_or("kube.namespace-width", 120., cx);
        let square = crate::theme::number_or("kube.square", 10., cx);
        let square_gap = crate::theme::number_or("kube.square-gap", 3., cx);
        let looks = [
            crate::theme::token("kube.ok", cx).unwrap_or(theme.success),
            crate::theme::token("kube.starting", cx).unwrap_or(theme.warning),
            crate::theme::token("kube.bad", cx).unwrap_or(theme.danger),
        ];
        let Some(f) = self.res(w) else { return div().into_any_element() };
        let Some(t) = f.table.as_ref() else { return div().into_any_element() };
        let faded = f.faded;
        let shown = f.shown_rows(&q);
        let all: Vec<&Row> = t.rows.iter().map(|r| &**r).collect();
        // (the columns shown: their index, kind and width; a name fills what's left, the rest fit their widest)
        let cols: Rc<Vec<(usize, Option<String>, Option<f32>)>> = Rc::new(
            t.columns
                .iter()
                .enumerate()
                .filter(|(_, c)| !f.hidden_columns.contains(&c.title))
                .map(|(i, c)| {
                    let width = match c.kind.as_deref() {
                        Some("name") => None,
                        Some("namespace") => Some(ns_w),
                        kind => Some((resources::widest(kind, w == Which::Docker) as f32 * 7.4 + 20.).clamp(60., 360.)),
                    };
                    (i, c.kind.clone(), width)
                })
                .collect(),
        );
        let mut head = div()
            .w_full()
            .flex()
            .items_center()
            .h(px(30.))
            .px(px(6.))
            .bg(theme.table_head)
            .text_color(theme.table_head_foreground)
            .border_b_1()
            .border_color(theme.border)
            .text_size(px(12.))
            .font_weight(FontWeight::BOLD);
        for (i, kind, width) in cols.iter().map(|(i, k, w)| (*i, k.clone(), *w)) {
            let c = &t.columns[i];
            let offers = t.filters.offers(i, &all);
            let filtering = t.filters.filtering(i);
            let sorted = (t.sort.0 == i).then_some(t.sort.1);
            let group = SharedString::from(format!("res-head-{i}"));
            let mut cell = div()
                .id(("res-col", i))
                .group(group.clone())
                .relative()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .h_full()
                .cursor_pointer()
                .child(div().truncate().child(c.title.clone()))
                .children(sorted.map(|asc| svg().path(if asc { "adwaita/go-up-symbolic.svg" } else { "adwaita/go-down-symbolic.svg" }).size(px(10.)).text_color(theme.muted_foreground)))
                .child(div().flex_1())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(t) = this.res_mut(w).and_then(|f| f.table.as_mut()) {
                        t.sort = if t.sort.0 == i { (i, !t.sort.1) } else { (i, true) };
                    }
                    cx.notify();
                }));
            cell = sized(cell, kind.as_deref(), width, name_w);
            if offers {
                let title = c.title.clone();
                cell = cell.child(
                    div()
                        .id(("res-funnel", i))
                        .p(px(3.))
                        .rounded(px(4.))
                        .when(!filtering && t.funnel != Some(i), |el| el.invisible().group_hover(group.clone(), |s| s.visible()))
                        .when(filtering, |el| el.bg(theme.primary.opacity(0.2)))
                        .hover(|s| s.bg(theme.foreground.opacity(0.1)))
                        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(say("kube.filter_column", &[("column", title.as_str().into())])).build(window, cx))
                        .child(svg().path("baude/baude-filter-symbolic.svg").size(px(12.)).text_color(theme.foreground))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .opens_on_press(t.funnel == Some(i), cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let open = this.res(w).and_then(|f| f.table.as_ref()).is_some_and(|t| t.funnel != Some(i));
                            if open {
                                this.res_list_opened(&say("kube.filter", &[]), window, cx);
                            }
                            if let Some(t) = this.res_mut(w).and_then(|f| f.table.as_mut()) {
                                t.funnel = open.then_some(i);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        })),
                );
                if t.funnel == Some(i) {
                    let values = t.filters.values(i, &all, &q);
                    let picked: Vec<String> = t.filters.picked.get(&c.title).into_iter().flatten().cloned().collect();
                    let items = values.iter().map(|(v, n)| Item { faint: None, key: v.clone(), name: resources::value_label(v, *n), icon: None }).collect();
                    let on_pick: OnPick<Self> = Rc::new(move |this: &mut Self, value: String, additive: bool, _: &mut Window, cx: &mut Context<Self>| {
                        let q = this.res_query(w, cx);
                        let Some(f) = this.res_mut(w) else { return };
                        let Some(t) = f.table.as_mut() else { return };
                        t.filters.pick(i, &value, additive);
                        if !additive {
                            t.funnel = None;
                        }
                        let (page, saved) = (t.page.clone(), t.filters.saved());
                        f.update_status(&q);
                        this.res_filters_saved(w, page, saved);
                        cx.notify();
                    });
                    let list = self.res_host_list(&format!("res-funnel-{i}"), items, &picked, true, on_pick, cx);
                    cell = cell.child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(div().mt(px(26.)).child(popup(list, &theme, 240.)))).with_priority(3));
                }
            }
            head = head.child(cell);
        }
        if parts.any_buttons {
            head = head.child(div().w(px(BUTTONS_W)).flex_shrink_0());
        }
        let Some(f) = self.res(w) else { return div().into_any_element() };
        let Some(t) = f.table.as_ref() else { return div().into_any_element() };
        let selected = t.selected.clone();
        let menu_row = f.row_menu.clone();
        let parts = Rc::new(parts);
        let shown = Rc::new(shown);
        let (ok, warn, bad) = (theme.success, theme.warning, theme.danger);
        let tone = move |tone: Option<&str>| match tone {
            Some("ok") => Some(ok),
            Some("warn") => Some(warn),
            Some("bad") => Some(bad),
            _ => None,
        };
        let entity = cx.entity().downgrade();
        let th = theme.clone();
        let list = uniform_list(SharedString::from(format!("res-rows-{w:?}")), shown.len(), move |range, _window, _cx| {
            range
                .map(|n| {
                    let row = &shown[n];
                    let on = selected.as_deref() == Some(row.id.as_str());
                    let mut line = div()
                        .id(SharedString::from(format!("res-row-{}", row.id)))
                        .w_full()
                        .flex()
                        .items_center()
                        .h(px(ROW_H))
                        .px(px(6.))
                        .text_size(px(13.))
                        .cursor_pointer()
                        .when(on, |el| el.bg(th.primary.opacity(0.18)))
                        .when(!on, |el| el.hover(|s| s.bg(th.foreground.opacity(0.05))));
                    for (k, &(i, ref kind, width)) in cols.iter().enumerate() {
                        let text = row.text(i).to_owned();
                        let cell = div().id(("cell", k)).px(px(6.)).min_w_0();
                        let cell = match kind.as_deref() {
                            // (a pod's containers: a square each, as Freelens draws them)
                            Some("containers") => {
                                let squares = parts.squares.get(&row.id).cloned().unwrap_or_default();
                                let tip: Vec<String> = squares
                                    .iter()
                                    .map(|s| {
                                        let name = if s.init { say("kube.init_container", &[("name", s.name.as_str().into())]) } else { s.name.clone() };
                                        format!("{name}: {}", s.words)
                                    })
                                    .collect();
                                let mut boxes = div().flex().items_center().gap(px(square_gap));
                                for s in &squares {
                                    let fill = match s.look.as_str() {
                                        "ok" | "restarted" => Some(looks[0]),
                                        "starting" => Some(looks[1]),
                                        "bad" => Some(looks[2]),
                                        _ => None,
                                    };
                                    boxes = boxes.child(
                                        div()
                                            .size(px(square))
                                            .rounded(px(2.))
                                            .bg(fill.unwrap_or(th.foreground.opacity(0.35)))
                                            // (ready, so green; ringed with orange: it fell over lately)
                                            .when(s.look == "restarted", |el| el.border_1().border_color(looks[1])),
                                    );
                                }
                                cell.child(boxes).when(!tip.is_empty(), |el| {
                                    let tip = tip.join("\n");
                                    el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                                })
                            }
                            // (a namespace: only its objects; an owner: it, or what controls it in turn)
                            Some(k @ ("namespace" | "owner")) if !text.is_empty() => {
                                let owner = k == "owner";
                                let target = if owner { row.id.clone() } else { text.clone() };
                                let e = entity.clone();
                                let tip = (!owner).then(|| say("kube.only_namespace", &[("namespace", text.as_str().into())]));
                                cell.child(
                                    div()
                                        .id("link")
                                        .truncate()
                                        .text_color(th.link)
                                        .hover(|s| s.underline())
                                        .child(text)
                                        .when_some(tip, |el, tip| el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            let _ = e.update(cx, |this, cx| this.res_link(w, owner, &target, cx));
                                        }),
                                )
                            }
                            _ => {
                                let mut c = cell.truncate().child(text);
                                if let Some(color) = tone(row.tone(i)) {
                                    c = c.text_color(color);
                                }
                                if let Some(tip) = row.tip(i, None) {
                                    c = c.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx));
                                }
                                c
                            }
                        };
                        line = line.child(sized(cell, kind.as_deref(), width, name_w));
                    }
                    if parts.any_buttons {
                        let id = row.id.clone();
                        let (has_logs, has_shell, acts) = parts.buttons.get(&id).cloned().unwrap_or_default();
                        let (e1, e2, e3) = (entity.clone(), entity.clone(), entity.clone());
                        let (i1, i2, i3) = (id.clone(), id.clone(), id.clone());
                        // (kept in place, unseen, where a row hasn't one: the columns line up)
                        let mut buttons = div()
                            .flex()
                            .gap(px(2.))
                            .w(px(BUTTONS_W))
                            .flex_shrink_0()
                            .justify_end()
                            .child(row_button(SharedString::from(format!("logs-{id}")), "baude/baude-logs-symbolic.svg", say("kube.logs", &[]), has_logs, &th).on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = e1.update(cx, |this, cx| this.res_logs(w, &i1, cx));
                            }))
                            .child(
                                row_button(SharedString::from(format!("shell-{id}")), "adwaita/utilities-terminal-symbolic.svg", say("kube.shell", &[]), has_shell, &th).on_click(
                                    move |_, window, cx| {
                                        cx.stop_propagation();
                                        let _ = e2.update(cx, |this, cx| this.res_shell(w, &i2, window, cx));
                                    },
                                ),
                            )
                            .child(row_button(SharedString::from(format!("more-{id}")), "adwaita/view-more-symbolic.svg", String::new(), !acts.is_empty(), &th).opens_on_press(menu_row.as_deref() == Some(id.as_str()), move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = e3.update(cx, |this, cx| {
                                    if let Some(f) = this.res_mut(w) {
                                        f.row_menu = if f.row_menu.as_deref() == Some(i3.as_str()) { None } else { Some(i3.clone()) };
                                    }
                                    cx.notify();
                                });
                            }));
                        if menu_row.as_deref() == Some(id.as_str()) {
                            let mut menu = div().flex().flex_col().p(px(4.)).min_w(px(140.));
                            for (k, (label, act)) in acts.into_iter().enumerate() {
                                let (e, i) = (entity.clone(), id.clone());
                                menu = menu.child(
                                    div()
                                        .id(("act", k))
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(th.foreground.opacity(0.08)))
                                        .child(label)
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            let _ = e.update(cx, |this, cx| {
                                                if let Some(f) = this.res_mut(w) {
                                                    f.row_menu = None;
                                                }
                                                this.res_row_act(w, &i, act, cx);
                                            });
                                        }),
                                );
                            }
                            buttons = buttons.child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(div().mt(px(26.)).child(popup(menu, &th, 160.)))).with_priority(3));
                        }
                        line = line.child(buttons);
                    }
                    let (e, id) = (entity.clone(), row.id.clone());
                    line.on_click(move |ev, _, cx| {
                        let twice = ev.click_count() >= 2;
                        let _ = e.update(cx, |this, cx| {
                            this.res_select(w, &id, cx);
                            if twice {
                                this.res_activate(w, &id, cx);
                            }
                        });
                    })
                    .into_any_element()
                })
                .collect()
        })
        .track_scroll(&t.scroll)
        .flex_1();
        div().flex().flex_col().size_full().overflow_hidden().when(faded, |el| el.opacity(0.4)).child(head).child(list).into_any_element()
    }

    fn res_details(&mut self, w: Which, extras: Option<AnyElement>, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let det = self.res(w)?.details.as_ref()?;
        let (title, text, file, reading, links) = (det.title.clone(), det.text.clone(), det.file.clone(), det.reading, det.links.clone());
        let lang = client_core::tool_view::lang_of(&file);
        let body: AnyElement = if links.is_empty() {
            let fence = format!("```{lang}\n{}\n```", text.trim_end());
            div().px(px(8.)).child(gpui_kit::text::TextView::markdown(SharedString::from(format!("res-inspect-{file}")), fence, window, cx)).into_any_element()
        } else {
            linked_text(w, &text, &lang, dark, &links, &theme, cx)
        };
        Some(
            div()
                .flex()
                .flex_col()
                .w(relative(0.38))
                .min_w(px(320.))
                .flex_shrink_0()
                .border_l_1()
                .border_color(theme.border)
                .child(
                    // (its heading the table heading's colour)
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(30.))
                        .pl(px(10.))
                        .pr(px(4.))
                        .bg(theme.table_head)
                        .text_color(theme.table_head_foreground)
                        .border_b_1()
                        .border_color(theme.border)
                        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).text_size(px(12.)).child(title))
                        .children(extras)
                        .child(bar_button("res-hide", "adwaita/window-close-symbolic.svg", say("kube.hide", &[]), &theme).on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(f) = this.res_mut(w) {
                                f.hide_details();
                            }
                            this.res_hidden(w);
                            cx.notify();
                        }))),
                )
                .child(div().id("res-inspect").flex_1().min_h_0().overflow_y_scroll().when(reading, |el| el.opacity(0.5)).child(body))
                .into_any_element(),
        )
    }

    fn res_dock(&mut self, w: Which, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let f = self.res(w)?;
        if !f.dock.is_open() {
            return None;
        }
        let picked = f.dock.picked;
        let mut strip = div().id("res-dock-strip").flex().gap(px(2.)).flex_1().min_w_0().overflow_x_scroll();
        for (i, tab) in f.dock.tabs.iter().enumerate() {
            let on = i == picked;
            let tip = tab.tip.clone();
            strip = strip.child(
                div()
                    .id(("res-tab", i))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .py(px(4.))
                    .rounded_t(px(8.))
                    .cursor_pointer()
                    .when(on, |el| el.bg(theme.background))
                    .when(!on, |el| el.hover(|s| s.bg(theme.foreground.opacity(0.05))))
                    .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .child(svg().path(tab.icon).size(px(14.)).text_color(theme.foreground))
                    .child(div().max_w(px(280.)).truncate().child(tab.title.clone()))
                    .child(
                        div()
                            .id(("res-tab-close", i))
                            .p(px(3.))
                            .rounded_full()
                            .hover(|s| s.bg(theme.foreground.opacity(0.1)))
                            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("common.close", &[])).build(window, cx))
                            .child(svg().path("adwaita/window-close-symbolic.svg").size(px(12.)).text_color(theme.foreground))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.res_close_tab(w, i, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(f) = this.res_mut(w) {
                            f.dock.picked = i;
                        }
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.res_close_tab(w, i, window, cx))),
            );
        }
        let tab = f.dock.tabs.get(picked)?;
        let find = f.find.clone();
        // (a tab's container picker (a pod's): its containers, the one picked; a click on the next)
        let picker = |id: &'static str, names: &[String], at: usize, cx: &mut Context<Self>, on: Rc<dyn Fn(&mut Self, usize, &mut Window, &mut Context<Self>)>| -> Option<AnyElement> {
            if names.len() < 2 {
                return None;
            }
            let n = names.len();
            Some(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(theme.foreground.opacity(0.08))
                    .hover(|s| s.bg(theme.foreground.opacity(0.12)))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("kube.container", &[])).build(window, cx))
                    .child(names[at].clone())
                    .child(svg().path("adwaita/pan-down-symbolic.svg").size(px(10.)).text_color(theme.foreground))
                    .on_click(cx.listener(move |this, _, window, cx| on(this, (at + 1) % n, window, cx)))
                    .into_any_element(),
            )
        };
        let (controls, body): (AnyElement, AnyElement) = match &tab.kind {
            Kind::Shell { term, names, at, state } => {
                let status = term.as_ref().and_then(|t| t.read(cx).status);
                let on: Rc<dyn Fn(&mut Self, usize, &mut Window, &mut Context<Self>)> = Rc::new(move |this, at, window, cx| {
                    let Some(now) = this.res(w).map(|f| f.dock.picked) else { return };
                    if let Some(Tab { kind: Kind::Shell { at: a, .. }, .. }) = this.res_mut(w).and_then(|f| f.dock.current()) {
                        *a = at;
                    }
                    this.res_shell_pick(w, now, window, cx);
                });
                let words = status.map(|code| say(if w == Which::Docker { "docker.exited" } else { "kube.kubectl_exited" }, &[("code", i64::from(code).into())])).or_else(|| (!state.is_empty()).then(|| state.clone()));
                (
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .children(words)
                        .children(picker("res-shell-pick", names, *at, cx, on))
                        .into_any_element(),
                    match term {
                        Some(term) => div().size_full().child(term.clone()).into_any_element(),
                        None => div().into_any_element(),
                    },
                )
            }
            Kind::Logs(logs) => {
                let following = logs.following();
                let (wrap, finding) = (logs.wrap, logs.finding);
                let q = find.read(cx).value().to_lowercase();
                let lines = logs.lines.clone();
                let found_at = logs.found_at;
                let (mark, mark_at) = (theme.warning.opacity(0.3), theme.warning.opacity(0.6));
                let mono = theme.mono_font_family.clone();
                let on: Rc<dyn Fn(&mut Self, usize, &mut Window, &mut Context<Self>)> = Rc::new(move |this, at, _, cx| {
                    let Some(now) = this.res(w).map(|f| f.dock.picked) else { return };
                    if let Some(Tab { kind: Kind::Logs(l), .. }) = this.res_mut(w).and_then(|f| f.dock.current()) {
                        l.container = at;
                    }
                    this.res_log_pick(w, now, cx);
                });
                let pick = picker("res-log-pick", &logs.containers, logs.container, cx, on);
                let previous = logs.can_previous.then(|| {
                    let on = logs.previous;
                    div()
                        .id("res-previous")
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .when(on, |el| el.bg(theme.foreground.opacity(0.14)))
                        .when(!on, |el| el.hover(|s| s.bg(theme.foreground.opacity(0.06))))
                        .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("kube.previous_tip", &[])).build(window, cx))
                        .child(say("kube.previous", &[]))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let Some(now) = this.res(w).map(|f| f.dock.picked) else { return };
                            if let Some(Tab { kind: Kind::Logs(l), .. }) = this.res_mut(w).and_then(|f| f.dock.current()) {
                                l.previous = !l.previous;
                            }
                            this.res_log_pick(w, now, cx);
                        }))
                });
                let controls = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().max_w(px(220.)).truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(logs.state.clone()))
                    .children(pick)
                    .children(previous)
                    .when(finding, |el| el.child(div().w(px(200.)).child(Input::new(&find))))
                    .child(toggle("res-follow", "adwaita/go-bottom-symbolic.svg", say("kube.follow_tip", &[]), following, &theme).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Tab { kind: Kind::Logs(l), .. }) = this.res_mut(w).and_then(|f| f.dock.current()) {
                            l.follow(!following);
                        }
                        cx.notify();
                    })))
                    .child(toggle("res-wrap", "baude/baude-wrap-symbolic.svg", say("code_view.wrap", &[]), wrap, &theme).on_click(cx.listener(move |this, _, _, cx| {
                        this.res_save_setting(|s| s.kube_log_wrap = Some(!wrap));
                        if let Some(d) = this.views_mut().docker.as_mut() {
                            d.frame.dock.wrap_all(!wrap);
                        }
                        if let Some(k) = this.views_mut().kube.as_mut() {
                            k.frame.dock.wrap_all(!wrap);
                        }
                        cx.notify();
                    })))
                    .child(toggle("res-find", "adwaita/system-search-symbolic.svg", say("code_view.find_tip", &[]), finding, &theme).on_click(cx.listener(move |this, _, window, cx| {
                        let mut focus = None;
                        if let Some(f) = this.res_mut(w) {
                            let input = f.find.clone();
                            if let Some(Tab { kind: Kind::Logs(l), .. }) = f.dock.current() {
                                l.finding = !finding;
                                if l.finding {
                                    focus = Some(input);
                                }
                            }
                        }
                        if let Some(input) = focus {
                            input.update(cx, |s, cx| s.focus(window, cx));
                        }
                        cx.notify();
                    })))
                    .into_any_element();
                let body = list(logs.list.clone(), move |ix, _window, _cx| {
                    let line = lines.get(ix).cloned().unwrap_or_default();
                    let hit = finding && !q.is_empty() && line.to_lowercase().contains(&q);
                    div()
                        .px(px(10.))
                        .font_family(mono.clone())
                        .text_size(px(12.))
                        .when(!wrap, |el| el.whitespace_nowrap())
                        .when(hit, |el| el.bg(if found_at == Some(ix) { mark_at } else { mark }))
                        .child(if line.is_empty() { " ".to_owned() } else { line })
                        .into_any_element()
                })
                .size_full()
                .into_any_element();
                (controls, body)
            }
        };
        let logs_min = crate::theme::number_or("kube.logs-min", 140., cx);
        Some(
            div()
                .flex()
                .flex_col()
                .h(relative(0.45))
                .min_h(px(logs_min))
                .flex_shrink_0()
                .pt(px(6.))
                .child(div().flex().items_end().gap(px(6.)).px(px(6.)).child(strip).child(controls))
                .child(div().flex_1().min_h_0().rounded(px(8.)).rounded_tl(px(0.)).bg(theme.background).overflow_hidden().child(body))
                .into_any_element(),
        )
    }
}

impl<H: ResourcesHost> ResCore for H {}

/// A column's cell at its width: a name fills what's left (keeping its own), the rest give way when space is short.
fn sized(cell: gpui::Stateful<gpui::Div>, kind: Option<&str>, width: Option<f32>, name_w: f32) -> gpui::Stateful<gpui::Div> {
    match width {
        // (a namespace keeps its width: its links read whole)
        Some(w) if kind == Some("namespace") => cell.w(px(w)).flex_shrink_0(),
        Some(w) => cell.flex_basis(px(w)).flex_shrink(1.).min_w(px(56.)),
        None => cell.flex_basis(px(name_w)).flex_grow(1.).flex_shrink_0(),
    }
}

/// An object's text, coloured as its language is, the names of other objects in it underlined links (a click opens
/// them): a line each.
fn linked_text<H: ResourcesHost>(w: Which, text: &str, lang: &str, dark: bool, links: &[Link], theme: &gpui_kit::Theme, cx: &mut Context<H>) -> AnyElement {
    let spans = client_core::side_panel::code::spans(text, lang, dark);
    let entity = cx.entity().downgrade();
    let mut by_line: HashMap<usize, Vec<Link>> = HashMap::new();
    for l in links {
        by_line.entry(l.line).or_default().push(l.clone());
    }
    let mut col = div().flex().flex_col().px(px(10.)).py(px(6.)).font_family(theme.mono_font_family.clone()).text_size(px(12.));
    let mut start = 0usize;
    for (n, line) in text.split('\n').enumerate() {
        let end = start + line.len();
        // (the colours of the spans in this line, made relative to it)
        let highlights: Vec<(Range<usize>, gpui::HighlightStyle)> = spans
            .iter()
            .filter(|(a, z, _)| *z > start && *a < end)
            .map(|(a, z, [r, g, b])| {
                let range = (*a).max(start) - start..(*z).min(end) - start;
                (range, gpui::HighlightStyle { color: Some(Hsla::from(gpui::Rgba { r: f32::from(*r) / 255., g: f32::from(*g) / 255., b: f32::from(*b) / 255., a: 1. })), ..Default::default() })
            })
            .collect();
        let mut ranges = Vec::new();
        let mut targets = Vec::new();
        for l in by_line.get(&n).into_iter().flatten() {
            // (its line and column from 0, its length, in characters, as its host counts them)
            let a = line.char_indices().nth(l.column).map_or(line.len(), |(b, _)| b);
            let z = line[a..].char_indices().nth(l.length).map_or(line.len(), |(b, _)| a + b);
            if a < z {
                ranges.push(a..z);
                targets.push(l.target.clone());
            }
        }
        let styled = if ranges.is_empty() {
            StyledText::new(if line.is_empty() { " ".to_owned() } else { line.to_owned() }).with_highlights(highlights)
        } else {
            // (gpui wants highlights apart: each colour cut around the links, a link keeping the colour it's in and
            // underlined)
            let underline = Some(gpui::UnderlineStyle { thickness: px(1.), color: None, wavy: false });
            let mut apart: Vec<(Range<usize>, gpui::HighlightStyle)> = Vec::new();
            for (r, s) in &highlights {
                let mut from = r.start;
                for l in ranges.iter().filter(|l| l.start < r.end && l.end > r.start) {
                    if l.start > from {
                        apart.push((from..l.start, *s));
                    }
                    from = from.max(l.end);
                }
                if from < r.end {
                    apart.push((from..r.end, *s));
                }
            }
            for l in &ranges {
                let color = highlights.iter().find(|(r, _)| r.start <= l.start && l.start < r.end).and_then(|(_, s)| s.color);
                apart.push((l.clone(), gpui::HighlightStyle { color, underline, ..Default::default() }));
            }
            apart.retain(|(r, _)| r.start < r.end);
            apart.sort_by_key(|(r, _)| r.start);
            StyledText::new(line.to_owned()).with_highlights(apart)
        };
        let row = if ranges.is_empty() {
            div().whitespace_nowrap().child(styled).into_any_element()
        } else {
            let e = entity.clone();
            div()
                .whitespace_nowrap()
                .child(InteractiveText::new(("res-line", n), styled).on_click(ranges, move |k, _, cx| {
                    let target = targets[k].clone();
                    let _ = e.update(cx, |this, cx| this.res_text_link(w, target, cx));
                }))
                .into_any_element()
        };
        col = col.child(row);
        start = end + 1;
    }
    col.into_any_element()
}

fn centred() -> gpui::Div {
    div().size_full().flex().flex_col().items_center().justify_center().gap(px(10.)).p(px(24.))
}

/// A command to copy, with Copy.
fn copy_line<H: ResourcesHost>(w: Which, id: &'static str, text: String, theme: &gpui_kit::Theme, cx: &mut Context<H>) -> AnyElement {
    let t = text.clone();
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(10.))
        .py(px(4.))
        .rounded(px(6.))
        .bg(theme.foreground.opacity(0.06))
        .child(div().font_family(theme.mono_font_family.clone()).text_size(px(12.)).child(text))
        .child(bar_button(id, "adwaita/edit-copy-symbolic.svg", say("common.copy", &[]), theme).on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(t.clone()));
            this.res_note(w, &say("kube.copied_try_again", &[]), cx);
        })))
        .into_any_element()
}

fn toggle(id: &'static str, path: &'static str, tip: String, on: bool, theme: &gpui_kit::Theme) -> gpui::Stateful<gpui::Div> {
    bar_button(id, path, tip, theme).when(on, |el| el.bg(theme.foreground.opacity(0.14)))
}

/// A row's button: unseen and not clickable where the row hasn't it (kept in place: the columns line up).
fn row_button(id: SharedString, path: &'static str, tip: String, on: bool, theme: &gpui_kit::Theme) -> gpui::Stateful<gpui::Div> {
    let b = div().id(id).p(px(5.)).rounded(px(5.)).child(svg().path(path).size(px(14.)).text_color(theme.foreground));
    if on {
        b.cursor_pointer()
            .hover(|s| s.bg(theme.foreground.opacity(0.1)))
            .when(!tip.is_empty(), |el| el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
    } else {
        b.invisible()
    }
}

/// A list over the view: a card, its shadow.
pub fn popup(content: impl IntoElement, theme: &gpui_kit::Theme, width: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id("res-popup")
        .occlude()
        .w(px(width))
        .max_h(px(420.))
        .overflow_y_scroll()
        .p(px(6.))
        .rounded(px(10.))
        .bg(theme.popover)
        .shadow_lg()
        .text_color(theme.foreground)
        .picks_on_release()
        .child(content)
}

/// A context picker's words and tip: the context picked (whole under the pointer where it's cut), else a quiet ask for one.
pub fn context_face(picked: Option<&str>, about: &str, theme: &gpui_kit::Theme) -> (AnyElement, String) {
    let tip = picked.filter(|name| name.chars().count() > 32).map_or_else(|| say(about, &[]), str::to_owned);
    let face = match picked {
        Some(name) => name.to_owned().into_any_element(),
        None => div().text_color(theme.muted_foreground).child(say("kube.pick_context", &[])).into_any_element(),
    };
    (face, tip)
}

/// A picker button in the bar: its words, a caret, its list under it while open.
pub fn bar_picker(
    id: &'static str,
    words: AnyElement,
    tip: String,
    list: Option<AnyElement>,
    theme: &gpui_kit::Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_out: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .relative()
        .child(
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(theme.foreground.opacity(0.08))
                .hover(|s| s.bg(theme.foreground.opacity(0.12)))
                .cursor_pointer()
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .child(div().max_w(px(220.)).truncate().child(words))
                .child(svg().path("adwaita/pan-down-symbolic.svg").size(px(12.)).text_color(theme.foreground))
                .opens_on_press(list.is_some(), on_click),
        )
        .children(list.map(|l| deferred(anchored().snap_to_window_with_margin(px(8.)).child(div().mt(px(30.)).on_mouse_down_out(on_out).child(l))).with_priority(3)))
        .into_any_element()
}
