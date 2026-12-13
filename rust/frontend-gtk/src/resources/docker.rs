//! ☰ → Docker (dockerview.DockerView), laid out as the Kubernetes view is: its categories in the sidebar (Containers,
//! running and all; Images; Volumes; Networks; Compose Projects), a category's objects in a table, an object inspected
//! beside it (JSON or YAML), its log followed and a shell in a container in the dock under them, and a container or
//! Compose project started, stopped, restarted or removed (a remove asked first). Everything is asked of the host
//! picked in the window's host dropdown (this machine's too), through the docker and docker_follow ops; a shell is a
//! terminal run there, its command the host's.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
    time::Duration,
};

use adw::prelude::*;
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

use client_core::{
    copy::say,
    resources::{self, Column, DockerAct, Row},
    wire::types::{DockerEnd, DockerPage, DockerReply, DockerRow, DockerText},
};

use super::{
    dock::{LogsTab, Tab},
    Frame, Side,
};
use crate::{app::Shell, settings::tokio_call};

/// How often the list's read again while it's open.
const REFRESH: Duration = Duration::from_secs(10);

#[derive(Default)]
struct State {
    /// The host it's on (its key), and its name.
    host: Option<String>,
    host_name: String,
    contexts: Vec<String>,
    context: Option<String>,
    page: Option<DockerPage>,
    /// The sidebar's pages as they were last filled (by their titles), and the pages themselves.
    sections: Vec<String>,
    pages: Vec<DockerPage>,
    /// The rows read, by id, as the host sent them (their logs, shell and actions).
    rows: HashMap<String, DockerRow>,
    /// The object inspected beside the table.
    inspected: Option<String>,
    /// By host: the context it showed last (this machine's is in the settings).
    last_context: HashMap<String, String>,
    /// A read's number: an older one's answer, once another's begun, is dropped.
    generation: u64,
    faulted: bool,
}

pub struct DockerView {
    frame: Rc<Frame>,
    shell: Weak<Shell>,
    context_dd: gtk::DropDown,
    format_dd: gtk::DropDown,
    state: RefCell<State>,
    syncing: Cell<bool>,
}

thread_local! {
    static VIEW: RefCell<Option<Rc<DockerView>>> = const { RefCell::new(None) };
}

/// ☰ → Docker (and its host caret) opens the view on this window.
pub fn register(shell: &Rc<Shell>) {
    let view = DockerView::new(shell);
    shell.host.add_overlay(&view.frame.root);
    VIEW.with(|v| *v.borrow_mut() = Some(Rc::clone(&view)));
    let weak = Rc::downgrade(&view);
    crate::main_menu::register_view(
        client_core::main_menu::Action::Docker,
        Rc::new(move |_, host| {
            if let Some(view) = weak.upgrade() {
                view.open(host, None);
            }
        }),
    );
}

/// The view, once registered (scenes).
pub fn view() -> Option<Rc<DockerView>> {
    VIEW.with(|v| v.borrow().clone())
}

/// The scenes': the view opened on this machine's host; arg "<page>[,select|logs|remove]" once it's read.
pub fn scene(arg: Option<&str>) {
    let Some(view) = view() else { return };
    let mut parts = arg.unwrap_or_default().split(',');
    let page = parts.next().filter(|p| !p.is_empty()).map(str::to_owned);
    let then = parts.next().map(str::to_owned);
    view.open(None, None);
    let weak = Rc::downgrade(&view);
    glib::timeout_add_local_once(Duration::from_millis(2500), move || {
        let Some(view) = weak.upgrade() else { return };
        if let Some(page) = page {
            view.state.borrow_mut().page = view.find_page(&page);
            view.frame.select_page(&page);
            view.load(false, true);
        }
        let weak = Rc::downgrade(&view);
        glib::timeout_add_local_once(Duration::from_millis(2500), move || {
            let Some(view) = weak.upgrade() else { return };
            let first = view.frame.first_id();
            match (then.as_deref(), first) {
                (Some("select"), Some(_)) => view.frame.select_first(),
                (Some("logs"), Some(id)) => view.show_logs(&id),
                (Some(col), _) if col.starts_with("filter:") => view.frame.open_funnel(col[7..].parse().unwrap_or(0)),
                (Some(named), _) if named.starts_with("logs:") => {
                    let id = view.state.borrow().rows.values().find(|r| r.name == named[5..]).map(|r| r.id.clone());
                    if let Some(id) = id {
                        view.show_logs(&id);
                    }
                }
                (Some("remove"), Some(id)) => view.act(&id, DockerAct::Remove),
                _ => {}
            }
        });
    });
}

impl DockerView {
    fn new(shell: &Rc<Shell>) -> Rc<Self> {
        let frame = Frame::new("window.docker", "docker.output", true);
        let context_dd = gtk::DropDown::from_strings(&[]);
        context_dd.set_tooltip_text(Some(&say("docker.context_tip", &[])));
        frame.add_picker(&context_dd);
        let format_dd = gtk::DropDown::from_strings(&["JSON", "YAML"]);
        format_dd.set_selected(u32::from(shell.settings.current().docker_inspect.as_deref() == Some("yaml")));
        format_dd.set_tooltip_text(Some(&say("docker.format_tip", &[])));
        frame.details_extras.append(&format_dd);
        let view = Rc::new(Self { frame, shell: Rc::downgrade(shell), context_dd, format_dd, state: RefCell::new(State::default()), syncing: Cell::new(false) });
        let weak = Rc::downgrade(shell);
        view.frame.on_close(move || {
            if let Some(shell) = weak.upgrade() {
                shell.chat.input.grab_focus();
            }
        });
        let weak = Rc::downgrade(&view);
        view.context_dd.connect_selected_notify(move |dd| {
            let Some(view) = weak.upgrade() else { return };
            if view.syncing.get() {
                return;
            }
            let name = view.state.borrow().contexts.get(dd.selected() as usize).cloned();
            if let Some(name) = name {
                view.switch_context(&name);
            }
        });
        let weak = Rc::downgrade(&view);
        view.format_dd.connect_selected_notify(move |dd| {
            let Some(view) = weak.upgrade() else { return };
            let yaml = dd.selected() == 1;
            if let Some(shell) = view.shell.upgrade() {
                let _ = shell.settings.update(|s| s.docker_inspect = Some(if yaml { "yaml" } else { "json" }.to_owned()));
            }
            view.inspect();
        });
        let hooks = &view.frame.hooks;
        let weak = Rc::downgrade(&view);
        *hooks.page.borrow_mut() = Some(Rc::new(move |key: String| {
            let Some(view) = weak.upgrade() else { return };
            let page = view.find_page(&key);
            view.state.borrow_mut().page = page;
            view.load(false, true);
        }));
        let weak = Rc::downgrade(&view);
        *hooks.select.borrow_mut() = Some(Rc::new(move |id: String| {
            let Some(view) = weak.upgrade() else { return };
            let again = view.state.borrow().inspected.as_deref() == Some(id.as_str());
            if !again {
                view.state.borrow_mut().inspected = Some(id);
                view.inspect();
            }
        }));
        let weak = Rc::downgrade(&view);
        *hooks.hidden.borrow_mut() = Some(Rc::new(move |()| {
            if let Some(view) = weak.upgrade() {
                view.state.borrow_mut().inspected = None;
                view.frame.details.root.set_opacity(1.);
            }
        }));
        let weak = Rc::downgrade(&view);
        *hooks.reload.borrow_mut() = Some(Rc::new(move |quiet| {
            if let Some(view) = weak.upgrade() {
                // (a page that can't be read isn't asked again by the timer: Try Again is)
                if !(quiet && view.state.borrow().faulted) {
                    view.load(quiet, false);
                }
            }
        }));
        let weak = Rc::downgrade(&view);
        *hooks.try_again.borrow_mut() = Some(Rc::new(move |()| {
            if let Some(view) = weak.upgrade() {
                view.read_contexts(None);
            }
        }));
        let weak = Rc::downgrade(&view);
        *hooks.filters.borrow_mut() = Some(Rc::new(move |(page, saved)| {
            let Some(shell) = weak.upgrade().and_then(|v| v.shell.upgrade()) else { return };
            let _ = shell.settings.update(|s| {
                let all = s.docker_filters.get_or_insert_default();
                if saved.is_empty() {
                    all.remove(&page);
                } else {
                    all.insert(page, saved);
                }
            });
        }));
        let weak = Rc::downgrade(&view);
        *hooks.buttons.borrow_mut() = Some(Rc::new(move |cell: &gtk::Box, row: &Row| {
            if let Some(view) = weak.upgrade() {
                view.row_buttons(cell, &row.id);
            }
        }));
        view
    }

    fn client(&self) -> Option<client_core::connection::Client> {
        let shell = self.shell.upgrade()?;
        let key = self.state.borrow().host.clone()?;
        shell.network.client(&key)
    }

    /// Shown, on host (else the one picked in the window's host dropdown), on context (else the one shown there last,
    /// else docker's current one).
    pub fn open(self: &Rc<Self>, host: Option<String>, context: Option<String>) {
        let Some(shell) = self.shell.upgrade() else { return };
        let Some(key) = host.or_else(|| shell.sidebar.new_host()).or_else(|| shell.here()) else { return };
        let same = self.state.borrow().host.as_deref() == Some(key.as_str());
        if !same {
            self.leave_host();
            let name = host_name(&shell, &key);
            self.frame.host_label.set_label(&name);
            let mut state = self.state.borrow_mut();
            state.host = Some(key);
            state.host_name = name;
        }
        self.frame.present(REFRESH);
        // (read again each time it's opened: what's there may have changed, a fault may be gone)
        self.read_contexts(context);
    }

    /// Another host: the last one's logs and shells, table and contexts let go of.
    fn leave_host(&self) {
        self.frame.forget();
        let mut state = self.state.borrow_mut();
        state.generation += 1;
        state.context = None;
        state.contexts.clear();
        state.rows.clear();
        state.inspected = None;
        drop(state);
        self.syncing.set(true);
        self.context_dd.set_model(Some(&gtk::StringList::new(&[])));
        self.syncing.set(false);
    }

    /// The host's contexts and categories asked for; the one wanted then read. Without docker there, what's missing.
    fn read_contexts(self: &Rc<Self>, asked: Option<String>) {
        let host_name = self.state.borrow().host_name.clone();
        self.frame.reading(false, false, &say("kube.connecting", &[("context", host_name.as_str().into())]));
        let (client, host) = (self.client(), self.state.borrow().host.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, DockerReply>(client, resources::docker_contexts()).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().host != host {
                return;
            }
            match reply {
                Err(e) => {
                    view.frame.show_error(&host_name, &e, "", "", "");
                    view.state.borrow_mut().faulted = true;
                }
                Ok(r) => view.got_contexts(r, asked),
            }
        });
    }

    fn got_contexts(self: &Rc<Self>, r: DockerReply, asked: Option<String>) {
        if let Some(dep) = &r.missing {
            return self.frame.show_missing(dep);
        }
        self.fill_side(r.sections.as_deref().unwrap_or_default());
        let contexts = r.contexts.unwrap_or_default();
        let names: Vec<String> = contexts.iter().map(|c| c.name.clone()).collect();
        let host_name = self.state.borrow().host_name.clone();
        if let Some(e) = r.error.filter(|e| !e.is_empty()) {
            self.frame.read();
            return self.frame.say(&format!("{host_name}: {e}"));
        }
        if names.is_empty() {
            self.frame.read();
            return self.frame.say(&say("docker.no_context", &[]));
        }
        let Some(shell) = self.shell.upgrade() else { return };
        let here = self.state.borrow().host == shell.here();
        let last = if here {
            shell.settings.current().docker_context
        } else {
            let state = self.state.borrow();
            state.host.as_ref().and_then(|h| state.last_context.get(h).cloned())
        };
        let current = contexts.iter().find(|c| c.current == Some(true)).map(|c| c.name.clone());
        let Some(want) = resources::docker_pick_context(&names, asked.as_deref(), last.as_deref(), current.as_deref()) else { return };
        self.syncing.set(true);
        let list: Vec<&str> = names.iter().map(String::as_str).collect();
        self.context_dd.set_model(Some(&gtk::StringList::new(&list)));
        self.context_dd.set_selected(names.iter().position(|n| *n == want).unwrap_or(0) as u32);
        self.syncing.set(false);
        self.state.borrow_mut().contexts = names;
        self.switch_context(&want);
    }

    /// The host's categories in the sidebar: a category of several pages a heading over them, one of a page its row.
    fn fill_side(self: &Rc<Self>, sections: &[client_core::wire::types::DockerSection]) {
        let titles: Vec<String> = sections.iter().flat_map(|s| std::iter::once(s.title.clone()).chain(s.pages.iter().flatten().map(|p| p.title.clone()))).collect();
        if titles == self.state.borrow().sections {
            return;
        }
        let mut rows = Vec::new();
        let mut first = None;
        for s in sections {
            let pages = s.pages.clone().unwrap_or_default();
            let single = pages.len() == 1 && pages[0].title == s.title;
            let icon = s.icon.clone().unwrap_or_default();
            if !single {
                rows.push(Side::Head { title: s.title.clone(), icon: icon.clone() });
            }
            for p in pages {
                first.get_or_insert_with(|| p.clone());
                rows.push(Side::Page { key: p.key.clone(), title: p.title.clone(), icon: single.then(|| icon.clone()), nested: !single });
            }
        }
        let mut state = self.state.borrow_mut();
        state.sections = titles;
        state.pages = sections.iter().flat_map(|s| s.pages.iter().flatten().cloned()).collect();
        let page_known = state.page.as_ref().is_some_and(|p| sections.iter().flat_map(|s| s.pages.iter().flatten()).any(|q| q.key == p.key));
        if !page_known {
            // (Running, the first, as Python opens on)
            state.page = sections.iter().flat_map(|s| s.pages.iter().flatten()).find(|p| p.key == "running").cloned().or(first);
        }
        let picked = state.page.as_ref().map(|p| p.key.clone()).unwrap_or_default();
        drop(state);
        self.frame.set_side(rows, &picked);
    }

    fn find_page(&self, key: &str) -> Option<DockerPage> {
        self.state.borrow().pages.iter().find(|p| p.key == key).cloned()
    }

    fn switch_context(self: &Rc<Self>, name: &str) {
        let Some(shell) = self.shell.upgrade() else { return };
        let here = self.state.borrow().host == shell.here();
        if here {
            let _ = shell.settings.update(|s| s.docker_context = Some(name.to_owned()));
        } else {
            let mut state = self.state.borrow_mut();
            if let Some(h) = state.host.clone() {
                state.last_context.insert(h, name.to_owned());
            }
        }
        self.state.borrow_mut().context = Some(name.to_owned());
        self.frame.hide_details();
        self.frame.dock.close_all();
        self.load(false, true);
    }

    /// The page's objects read (switch: another context or page, so the table fades till they're in).
    fn load(self: &Rc<Self>, quiet: bool, switch: bool) {
        let (context, page, seq) = {
            let mut state = self.state.borrow_mut();
            let (Some(context), Some(page)) = (state.context.clone(), state.page.clone()) else { return };
            state.generation += 1;
            (context, page, state.generation)
        };
        let what = page.what.clone().unwrap_or_else(|| page.title.to_lowercase());
        self.frame.reading(quiet, switch, &say("kube.reading", &[("kind", what.as_str().into()), ("context", context.as_str().into())]));
        let client = self.client();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, DockerReply>(client, resources::docker_list(&context, &page.key)).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().generation != seq {
                return;
            }
            view.loaded(&context, &page, &what, reply);
        });
    }

    fn loaded(self: &Rc<Self>, context: &str, page: &DockerPage, what: &str, reply: Result<DockerReply, String>) {
        let r = match reply {
            Err(e) => {
                self.state.borrow_mut().faulted = true;
                return self.frame.show_error(context, &e, "", "", "");
            }
            Ok(r) => r,
        };
        if let Some(dep) = &r.missing {
            return self.frame.show_missing(dep);
        }
        if let Some(fault) = r.fault {
            self.state.borrow_mut().faulted = true;
            return self.frame.show_error(
                context,
                &fault.title,
                fault.why.as_deref().unwrap_or(""),
                fault.fix.flatten().as_deref().unwrap_or(""),
                fault.said.as_deref().unwrap_or(""),
            );
        }
        if let Some(e) = r.error.filter(|e| !e.is_empty()) {
            self.state.borrow_mut().faulted = true;
            return self.frame.show_error(context, &e, "", "", "");
        }
        self.state.borrow_mut().faulted = false;
        let columns: Vec<Column> = r.columns.iter().flatten().map(Column::from).collect();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64());
        let raw = r.rows.unwrap_or_default();
        let rows: Vec<Row> = raw.iter().map(|row| Row::docker(row, now)).collect();
        self.state.borrow_mut().rows = raw.into_iter().map(|row| (row.id.clone(), row)).collect();
        let saved = self.shell.upgrade().and_then(|s| s.settings.current().docker_filters).and_then(|mut all| all.remove(&page.key));
        self.frame.show_rows(&page.key, what, columns, rows, saved.as_ref());
    }

    /// A row's last column: its log, a shell (a running container's), and ⋮ (what can be done to it as it is).
    fn row_buttons(self: &Rc<Self>, cell: &gtk::Box, id: &str) {
        let Some(row) = self.state.borrow().rows.get(id).cloned() else { return };
        let logs = gtk::Button::builder().icon_name("baude-logs-symbolic").tooltip_text(say("kube.logs", &[])).css_classes(["flat", "kube-row-btn"]).build();
        let shell = gtk::Button::builder().icon_name("utilities-terminal-symbolic").tooltip_text(say("kube.shell", &[])).css_classes(["flat", "kube-row-btn"]).build();
        let more = gtk::MenuButton::builder().icon_name("view-more-symbolic").css_classes(["flat", "kube-row-btn"]).build();
        let has_logs = row.logs == Some(true);
        let has_shell = row.shell.as_ref().is_some_and(|s| !s.is_empty());
        let acts: Vec<DockerAct> = row.actions.iter().flatten().filter_map(|a| DockerAct::of(a)).collect();
        // (kept in place, unseen, where a row hasn't one: the columns line up)
        for (b, on) in [(logs.upcast_ref::<gtk::Widget>(), has_logs), (shell.upcast_ref(), has_shell), (more.upcast_ref(), !acts.is_empty())] {
            b.set_opacity(if on { 1. } else { 0. });
            b.set_can_target(on);
            cell.append(b);
        }
        let (weak, id_) = (Rc::downgrade(self), id.to_owned());
        logs.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.show_logs(&id_);
            }
        });
        let (weak, id_) = (Rc::downgrade(self), id.to_owned());
        shell.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.show_shell(&id_);
            }
        });
        let pop = gtk::Popover::builder().has_arrow(false).css_classes(["menu"]).build();
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        for act in acts {
            let item = gtk::Button::builder().label(act.label()).css_classes(["flat"]).build();
            if let Some(label) = item.child().and_downcast::<gtk::Label>() {
                label.set_xalign(0.);
            }
            let (weak, id_, pop_) = (Rc::downgrade(self), id.to_owned(), pop.clone());
            item.connect_clicked(move |_| {
                pop_.popdown();
                if let Some(view) = weak.upgrade() {
                    view.act(&id_, act);
                }
            });
            column.append(&item);
        }
        pop.set_child(Some(&column));
        more.set_popover(Some(&pop));
    }

    /// The object selected, inspected by its host (JSON or YAML, as picked), shown beside the table.
    fn inspect(self: &Rc<Self>) {
        let (Some(id), Some(context), Some(page)) = ({
            let s = self.state.borrow();
            (s.inspected.clone(), s.context.clone(), self.frame.table_page())
        }) else {
            return;
        };
        if !self.frame.details_shown() {
            return;
        }
        let yaml = self.format_dd.selected() == 1;
        self.frame.details.root.set_opacity(0.5);
        let client = self.client();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, DockerReply>(client, resources::docker_inspect(&context, &page, &id, yaml)).await;
            let Some(view) = weak.upgrade() else { return };
            let stale = view.state.borrow().inspected.as_deref() != Some(id.as_str())
                || view.state.borrow().context.as_deref() != Some(context.as_str())
                || (view.format_dd.selected() == 1) != yaml;
            if stale {
                return;
            }
            let fmt = if yaml { "yaml" } else { "json" };
            let (text, file) = match reply {
                Ok(r) => (
                    r.text.unwrap_or_else(|| format!("# {}\n", r.error.unwrap_or_default())),
                    r.file.unwrap_or_else(|| format!("inspect.{fmt}")),
                ),
                Err(e) => (format!("# {e}\n"), format!("inspect.{fmt}")),
            };
            view.frame.details.load(&text, &file);
            view.frame.details.root.set_opacity(1.);
        });
    }

    /// A container's or Compose project's log in the dock, followed (docker logs -f, run by the host): its tab again
    /// if it's open.
    fn show_logs(self: &Rc<Self>, id: &str) {
        let Some(row) = self.state.borrow().rows.get(id).cloned() else { return };
        let (Some(context), Some(page)) = (self.state.borrow().context.clone(), self.frame.table_page()) else { return };
        let key = format!("logs\u{1}{context}\u{1}{page}\u{1}{id}");
        if let Some(tab) = self.frame.dock.find(&key) {
            return self.frame.dock.show(&tab);
        }
        let Some(shell) = self.shell.upgrade() else { return };
        let wrap = shell.settings.current().kube_log_wrap == Some(true);
        let (weak_shell, weak) = (Rc::downgrade(&shell), Rc::downgrade(self));
        let logs = LogsTab::new(wrap, move |on| {
            if let Some(shell) = weak_shell.upgrade() {
                let _ = shell.settings.update(|s| s.kube_log_wrap = Some(on));
            }
            if let Some(view) = weak.upgrade() {
                view.frame.dock.wrap_all(on);
            }
        });
        logs.restart();
        logs.state.set_label(&say("kube.following", &[]));
        // (the follow runs on the tokio side; its lines come here; aborted as the tab closes)
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Result<String, (i64, String)>>();
        let client = self.client();
        let request = resources::docker_follow(&context, &page, id);
        let task = tokio::spawn(async move {
            let Some(client) = client else {
                let _ = tx.send(Err((1, say("host_status.no_answer", &[]))));
                return;
            };
            let mut replies = match client.stream(&request).await {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(Err((1, e.to_string())));
                    return;
                }
            };
            loop {
                match replies.recv().await {
                    Ok(frame) if frame.op == "docker_text" => {
                        if let Ok(t) = frame.decode::<DockerText>() {
                            let _ = tx.send(Ok(t.text.unwrap_or_default()));
                        }
                    }
                    Ok(frame) if frame.op == "docker_end" => {
                        let end = frame.decode::<DockerEnd>().ok();
                        let code = end.as_ref().and_then(|e| e.code.as_ref()).and_then(|c| c.as_number().as_i64()).unwrap_or(0);
                        let said = end.and_then(|e| e.said).unwrap_or_default();
                        let _ = tx.send(Err((code, said)));
                        return;
                    }
                    Ok(frame) => {
                        let said = frame.decode_error().map(|e| e.error).unwrap_or_else(|| frame.op.clone());
                        let _ = tx.send(Err((1, said)));
                        return;
                    }
                    Err(e) => {
                        let _ = tx.send(Err((1, client_core::host_ask::conn_error(e))));
                        return;
                    }
                }
            }
        });
        let reader = Rc::downgrade(&logs);
        glib::spawn_future_local(async move {
            while let Some(item) = rx.recv().await {
                let Some(logs) = reader.upgrade() else { return };
                match item {
                    Ok(text) => logs.text(&text),
                    Err((code, said)) => {
                        logs.state.set_label(&resources::docker_log_ended(code, &said));
                        return;
                    }
                }
            }
        });
        let abort = task.abort_handle();
        let focus = Rc::downgrade(&logs);
        self.frame.dock.add(Tab {
            key,
            icon: "baude-logs-symbolic",
            title: format!("{} · {context}", row.name),
            tip: format!("{context} · {}", row.name),
            controls: logs.controls.clone(),
            body: logs.code.root.clone().upcast(),
            stop: Box::new(move || abort.abort()),
            focus: Box::new(move || {
                if let Some(l) = focus.upgrade() {
                    l.code.view.grab_focus();
                }
            }),
            logs: Some(logs),
        });
    }

    /// A shell in a running container in the dock (Multiplex's terminal: a Bot can find it, read it and type in it),
    /// the command its host gave for it (docker exec -it: bash if it has it, else sh), run there.
    fn show_shell(self: &Rc<Self>, id: &str) {
        let Some(row) = self.state.borrow().rows.get(id).cloned() else { return };
        let Some(argv) = row.shell.clone().filter(|a| !a.is_empty()) else { return };
        let (Some(shell), Some(key), Some(context)) = (self.shell.upgrade(), self.state.borrow().host.clone(), self.state.borrow().context.clone()) else { return };
        let Some(mut run) = crate::terminal::view::hosted_run(&shell, &key) else { return };
        if let crate::terminal::Run::Hosted(h) = &mut run {
            h.argv = Some(argv);
        }
        let title = format!("{} · {context}", row.name);
        let term = crate::terminal::Term::new(crate::terminal::next_id(), run, Some(title.clone()));
        crate::terminal::bots::terminals().add(&term);
        let controls = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).margin_end(4).build();
        let state = gtk::Label::builder().xalign(1.).css_classes(["dim-label", "caption"]).build();
        controls.append(&state);
        let said = state.clone();
        term.hooks.borrow_mut().exited = Some(Rc::new(move |t| {
            said.set_label(&say("docker.exited", &[("code", i64::from(t.status.get().unwrap_or(0)).into())]));
        }));
        let (stop, focus) = (Rc::clone(&term), Rc::downgrade(&term));
        self.frame.dock.add(Tab {
            key: format!("shell\u{1}{}", crate::terminal::next_id()),
            icon: "utilities-terminal-symbolic",
            title: title.clone(),
            tip: format!("{context} · {}", row.name),
            controls,
            body: term.root.clone().upcast(),
            stop: Box::new(move || {
                stop.closing.set(true);
                stop.stop();
                crate::terminal::bots::terminals().remove(&stop);
            }),
            focus: Box::new(move || {
                if let Some(t) = focus.upgrade() {
                    t.vte.grab_focus();
                }
            }),
            logs: None,
        });
    }

    /// Start, stop, restart; a remove asked first.
    fn act(self: &Rc<Self>, id: &str, act: DockerAct) {
        let Some(row) = self.state.borrow().rows.get(id).cloned() else { return };
        if act == DockerAct::Remove {
            return self.ask_remove(&row);
        }
        self.run(&row, act);
    }

    /// Ask before removing it: what it is, its name, the context, and what goes with it.
    fn ask_remove(self: &Rc<Self>, row: &DockerRow) {
        let (Some(context), Some(page), Some(shell)) = (self.state.borrow().context.clone(), self.frame.table_page(), self.shell.upgrade()) else { return };
        let (heading, body) = resources::docker_remove_ask(&page, &row.name, &context, row.running == Some(true));
        let dialog = adw::AlertDialog::builder().heading(heading).body(body).default_response("cancel").close_response("cancel").build();
        dialog.add_response("cancel", &say("common.cancel", &[]));
        dialog.add_response("remove", &say("common.remove", &[]));
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        let (weak, row, host) = (Rc::downgrade(self), row.clone(), self.state.borrow().host.clone());
        dialog.connect_response(None, move |_, response| {
            let Some(view) = weak.upgrade() else { return };
            if response == "remove" && view.state.borrow().context.as_deref() == Some(context.as_str()) && view.state.borrow().host == host {
                view.run(&row, DockerAct::Remove);
            }
        });
        dialog.present(Some(&shell.window));
    }

    fn run(self: &Rc<Self>, row: &DockerRow, act: DockerAct) {
        let (Some(context), Some(page)) = (self.state.borrow().context.clone(), self.frame.table_page()) else { return };
        self.frame.set_note(&act.doing(&row.name));
        let host = self.state.borrow().host.clone();
        let client = self.client();
        let (weak, id) = (Rc::downgrade(self), row.id.clone());
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, DockerReply>(client, resources::docker_act(&context, &page, &id, act)).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().context.as_deref() != Some(context.as_str()) || view.state.borrow().host != host {
                return;
            }
            let said = match reply {
                Ok(r) => r.said.filter(|s| !s.is_empty()).or(r.error).unwrap_or_default(),
                Err(e) => e,
            };
            view.frame.set_note(&said);
            view.load(true, false);
        });
    }
}

/// What the window calls a host by its key: this machine's name, else its label.
fn host_name(shell: &Shell, key: &str) -> String {
    shell
        .network
        .read(|app| {
            let remote = app.hosts.remotes.get(key)?;
            Some(if remote.mine() { client_core::terminal::this_name() } else { remote.label().unwrap_or(&remote.key).to_owned() })
        })
        .unwrap_or_else(|| key.to_owned())
}
