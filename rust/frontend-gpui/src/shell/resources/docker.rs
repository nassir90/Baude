//! ☰ → Docker (dockerview.DockerView, GTK's resources::docker), laid out as the Kubernetes view is: its categories in
//! the sidebar (Containers, running and all; Images; Volumes; Networks; Compose Projects), a category's objects in a
//! table, an object inspected beside it (JSON or YAML), its log followed and a shell in a container in the dock under
//! them, and a container or Compose project started, stopped, restarted or removed (a remove asked first). Everything
//! is asked of the host picked in the window's host dropdown (this machine's too), through the docker and
//! docker_follow ops; a shell is a terminal run there, its command the host's.

use std::{collections::HashMap, rc::Rc, time::Duration};

use client_core::{
    copy::say,
    resources::{self, Column, DockerAct, Row},
    wire::types::{DockerEnd, DockerPage, DockerReply, DockerRow, DockerSection, DockerText},
};
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, anchored,
    deferred, div, list, prelude::FluentBuilder, px, relative, svg, uniform_list,
};
use gpui_kit::{
    ActiveTheme, Sizable,
    input::{Input, InputEvent, InputState},
};

use super::{
    Body, Frame, Side,
    dock::{Kind, Logs, Tab},
};
use crate::shell::{
    Shell,
    area::{AlertAction, Choice, Overlay},
    host_list::{Item, OnPick},
};

/// How often the list's read again while it's open.
const REFRESH: Duration = Duration::from_secs(10);
const ROW_H: f32 = 30.;
/// A row's last column: Logs, Shell, ⋮.
const BUTTONS_W: f32 = 3. * 26. + 8.;

/// A scene's asks once the view's read (`--open docker:<page>[,select|logs|logs:<name>|remove|filter:<n>]`).
#[derive(Clone, Default)]
pub(in crate::shell) struct SceneAsk {
    page: Option<String>,
    then: Option<String>,
}

pub(in crate::shell) struct DockerView {
    frame: Frame,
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
    /// A read's number: an older one's answer, once another's begun, is dropped.
    generation: u64,
    faulted: bool,
    /// By host: the context it showed last (this machine's is in the settings).
    last_context: HashMap<String, String>,
    /// What's open over it: the context picker, a row's ⋮.
    context_open: bool,
    row_menu: Option<String>,
    filter: Entity<InputState>,
    find: Entity<InputState>,
    focus: FocusHandle,
    scene: Option<SceneAsk>,
    /// The timer runs while it's open; its epoch, bumped as it's stopped or started (an older loop then ends).
    ticking: bool,
    tick_epoch: u64,
}

impl Shell {
    /// ☰ → Docker (or its host caret): shown on host (else the one picked beside New session, else this machine's).
    pub(in crate::shell) fn open_docker(&mut self, host: Option<String>, scene: Option<SceneAsk>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = host.or_else(|| self.host_for_new()).or_else(|| self.frame.local.clone()) else { return };
        if self.docker.is_none() {
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder(say("kube.filter", &[])));
            cx.subscribe_in(&filter, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.docker_refilter(cx);
                }
            })
            .detach();
            let find = cx.new(|cx| InputState::new(window, cx).placeholder(say("code_view.find_tip", &[])));
            cx.subscribe_in(&find, window, |this, input, event, _, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let q = input.read(cx).value().to_string();
                    if let Some(Tab { kind: Kind::Logs(l), .. }) = this.docker.as_mut().and_then(|d| d.frame.dock.current()) {
                        l.find_next(&q);
                    }
                    cx.notify();
                }
                InputEvent::Change => {
                    if let Some(Tab { kind: Kind::Logs(l), .. }) = this.docker.as_mut().and_then(|d| d.frame.dock.current()) {
                        l.found_at = None;
                    }
                    cx.notify();
                }
                _ => {}
            })
            .detach();
            self.docker = Some(Box::new(DockerView {
                frame: Frame::default(),
                host: None,
                host_name: String::new(),
                contexts: Vec::new(),
                context: None,
                page: None,
                sections: Vec::new(),
                pages: Vec::new(),
                rows: HashMap::new(),
                generation: 0,
                faulted: false,
                last_context: HashMap::new(),
                context_open: false,
                row_menu: None,
                filter,
                find,
                focus: cx.focus_handle(),
                scene: None,
                ticking: false,
                tick_epoch: 0,
            }));
        }
        let name = self.docker_host_name(&key);
        let Some(d) = self.docker.as_mut() else { return };
        d.scene = scene;
        if d.host.as_deref() != Some(key.as_str()) {
            let terms = d.frame.forget();
            d.generation += 1;
            d.context = None;
            d.contexts.clear();
            d.rows.clear();
            d.host = Some(key);
            d.host_name = name;
            self.close_terms(terms, cx);
        }
        let focus = self.docker.as_ref().map(|d| d.focus.clone());
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        self.docker_tick(cx);
        // (read again each time it's opened: what's there may have changed, a fault may be gone)
        self.docker_read_contexts(None, cx);
        cx.notify();
    }

    pub(in crate::shell) fn docker_open(&self) -> bool {
        self.docker.as_ref().is_some_and(|d| d.host.is_some() && d.ticking)
    }

    fn close_terms(&mut self, terms: Vec<Entity<frontend_gpui::term::Terminal>>, cx: &mut Context<Self>) {
        for t in terms {
            t.update(cx, |t, cx| t.close(cx));
            frontend_gpui::term_bots::bots(cx).update(cx, |b, _| b.remove(&t));
        }
    }

    fn docker_host_name(&self, key: &str) -> String {
        self.network
            .read(|app| {
                let remote = app.hosts.remotes.get(key)?;
                Some(if remote.mine() { client_core::terminal::this_name() } else { remote.label().unwrap_or(&remote.key).to_owned() })
            })
            .unwrap_or_else(|| key.to_owned())
    }

    /// The list read again every so often, quietly, while it's open and nothing's being read (a page that can't be
    /// read isn't asked again by the timer: Try Again is).
    fn docker_tick(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        if d.ticking {
            return;
        }
        d.ticking = true;
        d.tick_epoch += 1;
        let epoch = d.tick_epoch;
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                let Ok(go) = weak.update(cx, |this, cx| {
                    let Some(d) = this.docker.as_ref() else { return false };
                    if !d.ticking || d.tick_epoch != epoch {
                        return false;
                    }
                    if !d.frame.loading && !d.faulted {
                        this.docker_load(true, false, cx);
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

    fn docker_query(&self, cx: &gpui::App) -> String {
        self.docker.as_ref().map(|d| d.filter.read(cx).value().trim().to_lowercase()).unwrap_or_default()
    }

    fn docker_refilter(&mut self, cx: &mut Context<Self>) {
        let q = self.docker_query(cx);
        if let Some(d) = self.docker.as_mut() {
            d.frame.update_status(&q);
        }
        cx.notify();
    }

    /// Closed: its logs stopped, its shells closed, the timer stopped; the box given the focus back.
    pub(in crate::shell) fn docker_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        let terms = d.frame.dock.close_all();
        d.ticking = false;
        d.tick_epoch += 1;
        d.generation += 1;
        d.context_open = false;
        d.row_menu = None;
        d.host = None;
        d.frame.forget();
        self.close_terms(terms, cx);
        let composer = gpui::Focusable::focus_handle(self.composer.read(cx), cx);
        window.focus(&composer, cx);
        cx.notify();
    }

    /// Esc: the picked dock tab closed, then what's beside the table, then the view.
    fn docker_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        if d.context_open || d.row_menu.is_some() || d.frame.table.as_ref().is_some_and(|t| t.funnel.is_some()) {
            d.context_open = false;
            d.row_menu = None;
            if let Some(t) = &mut d.frame.table {
                t.funnel = None;
            }
        } else if d.frame.dock.is_open() {
            let at = d.frame.dock.picked;
            self.docker_close_tab(at, window, cx);
        } else if d.frame.details.is_some() {
            d.frame.hide_details();
        } else {
            return self.docker_close(window, cx);
        }
        cx.notify();
    }

    /// A dock tab closed (a shell's terminal closed and let go of); the view keeps the focus (Esc still reaches it).
    fn docker_close_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        let focus = d.focus.clone();
        if let Some(Tab { kind: Kind::Shell { term }, .. }) = d.frame.dock.close(at) {
            self.close_terms(vec![term], cx);
        }
        window.focus(&focus, cx);
        cx.notify();
    }

    // ---- reading

    /// The host's contexts and categories asked for; the one wanted then read. Without docker there, what's missing.
    fn docker_read_contexts(&mut self, asked: Option<String>, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        let Some(host) = d.host.clone() else { return };
        let name = d.host_name.clone();
        d.frame.reading(false, false, &say("kube.connecting", &[("context", name.as_str().into())]));
        let asked_host = host.clone();
        d.generation += 1;
        let seq = d.generation;
        self.call_host::<_, DockerReply>(&host, resources::docker_contexts(), cx, move |this, reply, cx| {
            let Some(d) = this.docker.as_mut() else { return };
            if d.host.as_deref() != Some(asked_host.as_str()) || d.generation != seq {
                return;
            }
            match reply {
                Err(e) => {
                    d.frame.show_error(&name, &e, "", "", "");
                    d.faulted = true;
                }
                Ok(r) => this.docker_got_contexts(r, asked, cx),
            }
            cx.notify();
        });
    }

    fn docker_got_contexts(&mut self, r: DockerReply, asked: Option<String>, cx: &mut Context<Self>) {
        let here = self.frame.local.clone();
        let saved = self.area.settings.docker_context.clone();
        let Some(d) = self.docker.as_mut() else { return };
        if let Some(dep) = &r.missing {
            return d.frame.show_missing(dep);
        }
        d.fill_side(r.sections.as_deref().unwrap_or_default());
        let contexts = r.contexts.unwrap_or_default();
        let names: Vec<String> = contexts.iter().map(|c| c.name.clone()).collect();
        if let Some(e) = r.error.filter(|e| !e.is_empty()) {
            d.frame.read();
            return d.frame.say(format!("{}: {e}", d.host_name));
        }
        if names.is_empty() {
            d.frame.read();
            return d.frame.say(say("docker.no_context", &[]));
        }
        let last = if d.host == here { saved } else { d.host.as_ref().and_then(|h| d.last_context.get(h).cloned()) };
        let current = contexts.iter().find(|c| c.current == Some(true)).map(|c| c.name.clone());
        let Some(want) = resources::docker_pick_context(&names, asked.as_deref(), last.as_deref(), current.as_deref()) else {
            return d.frame.read();
        };
        d.contexts = names;
        // (a scene's page, once the pages are known)
        if let Some(page) = d.scene.as_mut().and_then(|s| s.page.take()) {
            d.page = d.pages.iter().find(|p| p.key == page).cloned().or(d.page.take());
            d.frame.page = d.page.as_ref().map(|p| p.key.clone()).unwrap_or_default();
        }
        self.docker_switch_context(&want, cx);
    }

    fn docker_switch_context(&mut self, name: &str, cx: &mut Context<Self>) {
        let here = self.frame.local.clone();
        let Some(d) = self.docker.as_mut() else { return };
        let mine = d.host == here;
        if !mine && let Some(h) = d.host.clone() {
            d.last_context.insert(h, name.to_owned());
        }
        d.context = Some(name.to_owned());
        d.frame.hide_details();
        let terms = d.frame.dock.close_all();
        self.close_terms(terms, cx);
        if mine {
            let name = name.to_owned();
            self.save_setting(|s| s.docker_context = Some(name));
        }
        self.docker_load(false, true, cx);
    }

    /// The page's objects read (switch: another context or page, so the table fades till they're in).
    fn docker_load(&mut self, quiet: bool, switch: bool, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        let (Some(context), Some(page), Some(host)) = (d.context.clone(), d.page.clone(), d.host.clone()) else { return };
        d.generation += 1;
        let seq = d.generation;
        let what = page.what.clone().unwrap_or_else(|| page.title.to_lowercase());
        d.frame.reading(quiet, switch, &say("kube.reading", &[("kind", what.as_str().into()), ("context", context.as_str().into())]));
        cx.notify();
        self.call_host::<_, DockerReply>(&host, resources::docker_list(&context, &page.key), cx, move |this, reply, cx| {
            if this.docker.as_ref().is_none_or(|d| d.generation != seq) {
                return;
            }
            this.docker_loaded(&context, &page, &what, reply, cx);
            cx.notify();
        });
    }

    fn docker_loaded(&mut self, context: &str, page: &DockerPage, what: &str, reply: Result<DockerReply, String>, cx: &mut Context<Self>) {
        let q = self.docker_query(cx);
        let saved = self.area.settings.docker_filters.clone().and_then(|mut all| all.remove(&page.key));
        let Some(d) = self.docker.as_mut() else { return };
        let r = match reply {
            Err(e) => {
                d.faulted = true;
                return d.frame.show_error(context, &e, "", "", "");
            }
            Ok(r) => r,
        };
        if let Some(dep) = &r.missing {
            return d.frame.show_missing(dep);
        }
        if let Some(fault) = r.fault {
            d.faulted = true;
            return d.frame.show_error(
                context,
                &fault.title,
                fault.why.as_deref().unwrap_or(""),
                fault.fix.flatten().as_deref().unwrap_or(""),
                fault.said.as_deref().unwrap_or(""),
            );
        }
        if let Some(e) = r.error.filter(|e| !e.is_empty()) {
            d.faulted = true;
            return d.frame.show_error(context, &e, "", "", "");
        }
        d.faulted = false;
        let columns: Vec<Column> = r.columns.iter().flatten().map(Column::from).collect();
        let now = client_core::rt::now();
        let raw = r.rows.unwrap_or_default();
        let rows: Vec<Row> = raw.iter().map(|row| Row::docker(row, now)).collect();
        d.rows = raw.into_iter().map(|row| (row.id.clone(), row)).collect();
        d.frame.show_rows(&page.key, what, columns, rows, saved.as_ref(), &q);
        // (a scene's ask, once its rows are in)
        if let Some(then) = d.scene.as_mut().and_then(|s| s.then.take()) {
            let first = d.frame.first_id(&q);
            match (then.as_str(), first) {
                ("select", Some(id)) => self.docker_select(&id, cx),
                ("logs", Some(id)) => self.docker_logs(&id, cx),
                ("remove", Some(id)) => self.docker_act(&id, DockerAct::Remove, cx),
                (col, _) if col.starts_with("filter:") => {
                    if let Some(t) = self.docker.as_mut().and_then(|d| d.frame.table.as_mut()) {
                        t.funnel = col[7..].parse().ok();
                    }
                }
                (named, _) if named.starts_with("logs:") => {
                    let id = self.docker.as_ref().and_then(|d| d.rows.values().find(|r| r.name == named[5..]).map(|r| r.id.clone()));
                    if let Some(id) = id {
                        self.docker_logs(&id, cx);
                    }
                }
                _ => {}
            }
        }
    }

    // ---- an object

    /// A row selected: inspected beside the table.
    fn docker_select(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        let Some(name) = d.rows.get(id).map(|r| r.name.clone()) else { return };
        let Some(t) = d.frame.table.as_mut() else { return };
        if t.selected.as_deref() == Some(id) {
            return;
        }
        t.selected = Some(id.to_owned());
        d.frame.details = Some(super::Details { title: name, text: String::new(), file: String::new(), reading: true });
        self.docker_inspect(cx);
    }

    /// The object selected, inspected by its host (JSON or YAML, as picked), shown beside the table.
    fn docker_inspect(&mut self, cx: &mut Context<Self>) {
        let yaml = self.area.settings.docker_inspect.as_deref() == Some("yaml");
        let Some(d) = self.docker.as_mut() else { return };
        let (Some(id), Some(context), Some(page), Some(host)) =
            (d.frame.table.as_ref().and_then(|t| t.selected.clone()), d.context.clone(), d.frame.table_page(), d.host.clone())
        else {
            return;
        };
        if let Some(det) = &mut d.frame.details {
            det.reading = true;
        }
        cx.notify();
        self.call_host::<_, DockerReply>(&host, resources::docker_inspect(&context, &page, &id, yaml), cx, move |this, reply, cx| {
            let still_yaml = this.area.settings.docker_inspect.as_deref() == Some("yaml");
            let Some(d) = this.docker.as_mut() else { return };
            let stale = d.frame.table.as_ref().and_then(|t| t.selected.as_deref()) != Some(id.as_str())
                || d.context.as_deref() != Some(context.as_str())
                || still_yaml != yaml;
            if stale {
                return;
            }
            let fmt = if yaml { "yaml" } else { "json" };
            let (text, file) = match reply {
                Ok(r) => (r.text.unwrap_or_else(|| format!("# {}\n", r.error.unwrap_or_default())), r.file.unwrap_or_else(|| format!("inspect.{fmt}"))),
                Err(e) => (format!("# {e}\n"), format!("inspect.{fmt}")),
            };
            if let Some(det) = &mut d.frame.details {
                det.text = text;
                det.file = file;
                det.reading = false;
            }
            cx.notify();
        });
    }

    /// A container's or Compose project's log in the dock, followed (docker logs -f, run by the host): its tab again if
    /// it's open.
    fn docker_logs(&mut self, id: &str, cx: &mut Context<Self>) {
        let wrap = self.area.settings.kube_log_wrap == Some(true);
        let Some(d) = self.docker.as_mut() else { return };
        let Some(row) = d.rows.get(id).cloned() else { return };
        let (Some(context), Some(page), Some(host)) = (d.context.clone(), d.frame.table_page(), d.host.clone()) else { return };
        let key = format!("logs\u{1}{context}\u{1}{page}\u{1}{id}");
        if let Some(at) = d.frame.dock.find(&key) {
            d.frame.dock.picked = at;
            return cx.notify();
        }
        let mut logs = Logs::new(wrap);
        // (its own follow's lines only: a log closed and opened again has the same key, and the old one's still queued)
        static FOLLOWS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let follow = FOLLOWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        logs.follow_id = follow;
        logs.state = say("kube.following", &[]);
        // (the follow runs on the runtime; its lines come here; aborted as the tab closes)
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Result<String, (i64, String)>>();
        let client = self.network.client(&host);
        let request = resources::docker_follow(&context, &page, id);
        let task = self.runtime.spawn(async move {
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
        logs.stop = Some(task.abort_handle());
        let k = key.clone();
        cx.spawn(async move |weak, cx| {
            while let Some(item) = rx.recv().await {
                let gone = weak
                    .update(cx, |this, cx| {
                        let Some(d) = this.docker.as_mut() else { return true };
                        let Some(at) = d.frame.dock.find(&k) else { return true };
                        let Kind::Logs(l) = &mut d.frame.dock.tabs[at].kind else { return true };
                        if l.follow_id != follow {
                            return true;
                        }
                        let done = match item {
                            Ok(text) => {
                                l.text(&text);
                                false
                            }
                            Err((code, said)) => {
                                l.ended();
                                l.state = resources::docker_log_ended(code, &said);
                                true
                            }
                        };
                        cx.notify();
                        done
                    })
                    .unwrap_or(true);
                if gone {
                    return;
                }
            }
        })
        .detach();
        d.frame.dock.add(Tab {
            key,
            icon: "baude/baude-logs-symbolic.svg",
            title: format!("{} · {context}", row.name),
            tip: format!("{context} · {}", row.name),
            kind: Kind::Logs(logs),
        });
        cx.notify();
    }

    /// A shell in a running container in the dock (a terminal a Bot can find, read and type in), the command its host
    /// gave for it (docker exec -it: bash if it has it, else sh), run there.
    fn docker_shell(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_ref() else { return };
        let Some(row) = d.rows.get(id).cloned() else { return };
        let Some(argv) = row.shell.clone().filter(|a| !a.is_empty()) else { return };
        let (Some(host), Some(context)) = (d.host.clone(), d.context.clone()) else { return };
        let Some(run) = crate::shell::terminal_view::hosted_run(&self.network, self.runtime.handle(), &host, Some(argv)) else { return };
        let title = format!("{} · {context}", row.name);
        let t = title.clone();
        let term = cx.new(|cx| frontend_gpui::term::Terminal::new(frontend_gpui::term_pane::next_id(), run, Some(t), cx));
        frontend_gpui::term_bots::bots(cx).update(cx, |b, cx| b.add(term.clone(), cx));
        cx.observe(&term, |_, _, cx| cx.notify()).detach();
        let focus = term.read(cx).focus_handle();
        let Some(d) = self.docker.as_mut() else { return };
        d.frame.dock.add(Tab {
            key: format!("shell\u{1}{}", frontend_gpui::term_pane::next_id()),
            icon: "adwaita/utilities-terminal-symbolic.svg",
            title,
            tip: format!("{context} · {}", row.name),
            kind: Kind::Shell { term },
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Start, stop, restart; a remove asked first (what it is, its name, the context, and what goes with it).
    fn docker_act(&mut self, id: &str, act: DockerAct, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_ref() else { return };
        let Some(row) = d.rows.get(id).cloned() else { return };
        if act == DockerAct::Remove {
            let (Some(context), Some(page)) = (d.context.clone(), d.frame.table_page()) else { return };
            let (heading, body) = resources::docker_remove_ask(&page, &row.name, &context, row.running == Some(true));
            self.area.overlays.push(Overlay::Alert {
                id: "docker-remove",
                heading,
                body: Some(body),
                choices: vec![Choice::plain("cancel", say("common.cancel", &[])), Choice::destructive("remove", say("common.remove", &[]))],
                action: AlertAction::DockerRemove { id: id.to_owned(), context, host: d.host.clone().unwrap_or_default() },
            });
            return cx.notify();
        }
        self.docker_run(&row, act, cx);
    }

    /// The remove asked about, answered Remove: done if it's still the context and host it was asked on.
    pub(in crate::shell) fn docker_remove(&mut self, id: &str, context: &str, host: &str, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_ref() else { return };
        if d.context.as_deref() != Some(context) || d.host.as_deref() != Some(host) {
            return;
        }
        let Some(row) = d.rows.get(id).cloned() else { return };
        self.docker_run(&row, DockerAct::Remove, cx);
    }

    fn docker_run(&mut self, row: &DockerRow, act: DockerAct, cx: &mut Context<Self>) {
        let q = self.docker_query(cx);
        let Some(d) = self.docker.as_mut() else { return };
        let (Some(context), Some(page), Some(host)) = (d.context.clone(), d.frame.table_page(), d.host.clone()) else { return };
        d.frame.set_note(&act.doing(&row.name), &q);
        let id = row.id.clone();
        let h = host.clone();
        self.call_host::<_, DockerReply>(&host, resources::docker_act(&context, &page, &id, act), cx, move |this, reply, cx| {
            let q = this.docker_query(cx);
            let Some(d) = this.docker.as_mut() else { return };
            if d.context.as_deref() != Some(context.as_str()) || d.host.as_deref() != Some(h.as_str()) {
                return;
            }
            let said = match reply {
                Ok(r) => r.said.filter(|s| !s.is_empty()).or(r.error).unwrap_or_default(),
                Err(e) => e,
            };
            d.frame.set_note(&said, &q);
            this.docker_load(true, false, cx);
        });
    }

    fn docker_page(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        d.page = d.pages.iter().find(|p| p.key == key).cloned();
        d.frame.page = key.to_owned();
        d.frame.hide_details();
        self.docker_load(false, true, cx);
    }

    // ---- drawing

    /// The view over the window, while it's open.
    pub(in crate::shell) fn docker_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.docker_open() {
            return None;
        }
        let theme = cx.theme().clone();
        let bar = self.docker_bar(cx);
        let side = self.docker_side(cx);
        let body = self.docker_body(window, cx);
        let details = self.docker_details(window, cx);
        let dock = self.docker_dock(window, cx);
        let d = self.docker.as_ref()?;
        let status = d.frame.status.clone();
        let focus = d.focus.clone();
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
                .id("docker-view")
                .track_focus(&focus)
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .bg(theme.sidebar)
                .text_color(theme.foreground)
                .occlude()
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.docker_escape(window, cx);
                    }
                }))
                .child(bar)
                .child(div().flex().flex_1().min_h_0().gap(px(6.)).pr(px(6.)).pb(px(6.)).child(side).child(lower))
                .into_any_element(),
        )
    }

    fn docker_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(d) = self.docker.as_ref() else { return div().into_any_element() };
        let context = d.context.clone().unwrap_or_default();
        let spinning = d.frame.spinning;
        let picker = d.context_open.then(|| {
            let items = d.contexts.iter().map(|c| Item { key: c.clone(), name: c.clone(), icon: None }).collect();
            let picked: Vec<String> = d.context.iter().cloned().collect();
            let on_pick: OnPick = Rc::new(|this: &mut Shell, key: String, _, _: &mut Window, cx: &mut Context<Shell>| {
                if let Some(d) = this.docker.as_mut() {
                    d.context_open = false;
                }
                this.docker_switch_context(&key, cx);
            });
            deferred(anchored().snap_to_window_with_margin(px(8.)).child(popup(self.host_list("docker-context", items, &picked, false, on_pick, cx), &theme, 220.)))
                .with_priority(3)
        });
        let Some(d) = self.docker.as_ref() else { return div().into_any_element() };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(if cfg!(target_os = "macos") { 92. } else { 12. }))
            .pr(px(10.))
            .py(px(6.))
            .child(div().font_weight(FontWeight::BOLD).child(say("window.docker", &[])))
            .child(div().text_color(theme.muted_foreground).truncate().child(d.host_name.clone()))
            .when(!d.contexts.is_empty(), |el| {
                el.child(
                    div()
                        .relative()
                        .child(
                            div()
                                .id("docker-context")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(theme.foreground.opacity(0.08))
                                .hover(|s| s.bg(theme.foreground.opacity(0.12)))
                                .cursor_pointer()
                                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("docker.context_tip", &[])).build(window, cx))
                                .child(context)
                                .child(svg().path("adwaita/pan-down-symbolic.svg").size(px(12.)).text_color(theme.foreground))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let open = this.docker.as_ref().is_some_and(|d| !d.context_open);
                                    if open {
                                        this.list_opened(&say("kube.filter", &[]), window, cx);
                                    }
                                    if let Some(d) = this.docker.as_mut() {
                                        d.context_open = open;
                                    }
                                    cx.notify();
                                })),
                        )
                        .children(picker),
                )
            })
            .child(div().w(px(220.)).child(Input::new(&d.filter).small()))
            .child(div().flex_1())
            .child(
                icon_button("docker-refresh", if spinning { "adwaita/content-loading-symbolic.svg" } else { "adwaita/view-refresh-symbolic.svg" }, say("common.read_again", &[]), &theme)
                    .on_click(cx.listener(|this, _, _, cx| this.docker_load(false, false, cx))),
            )
            .child(
                icon_button("docker-close", "adwaita/window-close-symbolic.svg", say("images.close", &[]), &theme)
                    .on_click(cx.listener(|this, _, window, cx| this.docker_close(window, cx))),
            )
            .into_any_element()
    }

    fn docker_side(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let width = frontend_gpui::theme::number_or("kube.sidebar-width", 230., cx);
        let Some(d) = self.docker.as_ref() else { return div().into_any_element() };
        let mut col = div().id("docker-side").flex().flex_col().gap(px(2.)).w(px(width)).flex_shrink_0().px(px(6.)).overflow_y_scroll();
        for (i, entry) in d.frame.side.iter().enumerate() {
            col = col.child(match entry {
                Side::Head { title, icon } => div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(6.))
                    .pt(px(8.))
                    .pb(px(2.))
                    .text_color(theme.muted_foreground)
                    .when(!icon.is_empty(), |el| {
                        el.child(svg().path(super::super::prefs_kit::icon_path(icon)).size(px(16.)).text_color(theme.muted_foreground))
                    })
                    .child(title.clone())
                    .into_any_element(),
                Side::Page { key, title, icon, nested } => {
                    let on = d.frame.page == *key;
                    let key = key.clone();
                    div()
                        .id(("docker-page", i))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pl(px(if *nested { 30. } else { 6. }))
                        .pr(px(6.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(on, |el| el.bg(theme.foreground.opacity(0.1)))
                        .when(!on, |el| el.hover(|s| s.bg(theme.foreground.opacity(0.05))))
                        .when_some(icon.clone().filter(|i| !i.is_empty()), |el, icon| {
                            el.child(svg().path(super::super::prefs_kit::icon_path(&icon)).size(px(16.)).text_color(theme.foreground))
                        })
                        .child(div().truncate().child(title.clone()))
                        .on_click(cx.listener(move |this, _, _, cx| this.docker_page(&key, cx)))
                        .into_any_element()
                }
            });
        }
        col.into_any_element()
    }

    fn docker_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(d) = self.docker.as_ref() else { return div().into_any_element() };
        match &d.frame.body {
            Body::Empty => div().into_any_element(),
            Body::Missing(dep) => {
                let title = client_core::deps_page::title(dep, "window.docker");
                let fix = dep.fix.clone().flatten();
                centred()
                    .child(svg().path("adwaita/package-x-generic-symbolic.svg").size(px(32.)).text_color(theme.muted_foreground))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).text_center().child(title))
                    .children(fix.map(|fix| copy_line("docker-dep-fix", fix, &theme, cx)))
                    .into_any_element()
            }
            Body::Error { title, why, fix, said, more } => {
                let more = *more;
                let shows_said = !said.is_empty() && said.trim() != why;
                centred()
                    .child(svg().path("adwaita/dialog-warning-symbolic.svg").size(px(32.)).text_color(theme.muted_foreground))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).text_center().child(title.clone()))
                    .when(!why.is_empty(), |el| el.child(div().max_w(px(560.)).text_center().text_color(theme.muted_foreground).child(why.clone())))
                    .when(!fix.is_empty(), |el| el.child(copy_line("docker-fix", fix.clone(), &theme, cx)))
                    .child(
                        div()
                            .id("docker-again")
                            .px(px(16.))
                            .py(px(6.))
                            .rounded_full()
                            .bg(theme.foreground.opacity(0.1))
                            .hover(|s| s.bg(theme.foreground.opacity(0.15)))
                            .cursor_pointer()
                            .child(say("common.try_again", &[]))
                            .on_click(cx.listener(|this, _, _, cx| this.docker_read_contexts(None, cx))),
                    )
                    .when(shows_said, |el| {
                        el.child(
                            div()
                                .id("docker-said")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .cursor_pointer()
                                .child(svg().path(if more { "adwaita/pan-down-symbolic.svg" } else { "adwaita/pan-end-symbolic.svg" }).size(px(14.)).text_color(theme.foreground))
                                .child(super::output_label("docker.output"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(Body::Error { more, .. }) = this.docker.as_mut().map(|d| &mut d.frame.body) {
                                        *more = !*more;
                                    }
                                    cx.notify();
                                })),
                        )
                        .when(more, |el| {
                            el.child(
                                div()
                                    .id("docker-said-text")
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
            Body::Table => self.docker_table(window, cx),
        }
    }

    fn docker_table(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let q = self.docker_query(cx);
        let name_w = frontend_gpui::theme::number_or("kube.name-width", 220., cx);
        let ns_w = frontend_gpui::theme::number_or("kube.namespace-width", 120., cx);
        let Some(d) = self.docker.as_ref() else { return div().into_any_element() };
        let Some(t) = d.frame.table.as_ref() else { return div().into_any_element() };
        let faded = d.frame.faded;
        let shown = t.shown(&q);
        let all: Vec<&Row> = t.rows.iter().map(|r| &**r).collect();
        // (each column's width: a name fills what's left; the rest fit their widest)
        let widths: Rc<Vec<Option<f32>>> = Rc::new(
            t.columns
                .iter()
                .map(|c| match c.kind.as_deref() {
                    Some("name") => None,
                    Some("namespace") => Some(ns_w),
                    kind => Some((resources::widest(kind, true) as f32 * 7.4 + 20.).clamp(60., 360.)),
                })
                .collect(),
        );
        let mut head = div().w_full().flex().items_center().h(px(30.)).px(px(6.)).border_b_1().border_color(theme.border).text_size(px(12.)).font_weight(FontWeight::BOLD);
        for (i, c) in t.columns.iter().enumerate() {
            let offers = t.filters.offers(i, &all);
            let filtering = t.filters.filtering(i);
            let sorted = (t.sort.0 == i).then_some(t.sort.1);
            let group = SharedString::from(format!("docker-head-{i}"));
            let mut cell = div()
                .id(("docker-col", i))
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
                    if let Some(t) = this.docker.as_mut().and_then(|d| d.frame.table.as_mut()) {
                        t.sort = if t.sort.0 == i { (i, !t.sort.1) } else { (i, true) };
                    }
                    cx.notify();
                }));
            cell = match widths[i] {
                Some(w) => cell.flex_basis(px(w)).flex_shrink(1.).min_w(px(56.)),
                None => cell.flex_basis(px(name_w)).flex_grow(1.).flex_shrink_0(),
            };
            if offers {
                let title = c.title.clone();
                cell = cell.child(
                    div()
                        .id(("docker-funnel", i))
                        .p(px(3.))
                        .rounded(px(4.))
                        .when(!filtering && t.funnel != Some(i), |el| el.invisible().group_hover(group.clone(), |s| s.visible()))
                        .when(filtering, |el| el.bg(theme.primary.opacity(0.2)))
                        .hover(|s| s.bg(theme.foreground.opacity(0.1)))
                        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(say("kube.filter_column", &[("column", title.as_str().into())])).build(window, cx))
                        .child(svg().path("baude/baude-filter-symbolic.svg").size(px(12.)).text_color(theme.foreground))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                            let _ = e;
                            let open = this.docker.as_ref().and_then(|d| d.frame.table.as_ref()).is_some_and(|t| t.funnel != Some(i));
                            if open {
                                this.list_opened(&say("kube.filter", &[]), window, cx);
                            }
                            if let Some(t) = this.docker.as_mut().and_then(|d| d.frame.table.as_mut()) {
                                t.funnel = open.then_some(i);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        })),
                );
                if t.funnel == Some(i) {
                    let values = t.filters.values(i, &all, &q);
                    let picked: Vec<String> = t.filters.picked.get(&c.title).into_iter().flatten().cloned().collect();
                    let items = values.iter().map(|(v, n)| Item { key: v.clone(), name: resources::value_label(v, *n), icon: None }).collect();
                    let on_pick: OnPick = Rc::new(move |this: &mut Shell, value: String, additive: bool, _: &mut Window, cx: &mut Context<Shell>| {
                        let q = this.docker_query(cx);
                        let Some(d) = this.docker.as_mut() else { return };
                        let Some(t) = d.frame.table.as_mut() else { return };
                        t.filters.pick(i, &value, additive);
                        if !additive {
                            t.funnel = None;
                        }
                        let (page, saved) = (t.page.clone(), t.filters.saved());
                        d.frame.update_status(&q);
                        this.save_setting(|s| {
                            let all = s.docker_filters.get_or_insert_default();
                            if saved.is_empty() {
                                all.remove(&page);
                            } else {
                                all.insert(page, saved);
                            }
                        });
                        cx.notify();
                    });
                    let list = self.host_list(&format!("docker-funnel-{i}"), items, &picked, true, on_pick, cx);
                    cell = cell.child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(div().mt(px(26.)).child(popup(list, &theme, 240.)))).with_priority(3));
                }
            }
            head = head.child(cell);
        }
        head = head.child(div().w(px(BUTTONS_W)).flex_shrink_0());
        let Some(d) = self.docker.as_ref() else { return div().into_any_element() };
        let Some(t) = d.frame.table.as_ref() else { return div().into_any_element() };
        let selected = t.selected.clone();
        let menu_row = d.row_menu.clone();
        let rows_meta: Rc<HashMap<String, DockerRow>> = Rc::new(d.rows.clone());
        let shown = Rc::new(shown);
        let ok = theme.success;
        let (warn, bad) = (theme.warning, theme.danger);
        let entity = cx.entity().downgrade();
        let tones = move |tone: Option<&str>| match tone {
            Some("ok") => Some(ok),
            Some("warn") => Some(warn),
            Some("bad") => Some(bad),
            _ => None,
        };
        let th = theme.clone();
        let list = uniform_list("docker-rows", shown.len(), move |range, _window, cx| {
            range
                .map(|n| {
                    let row = &shown[n];
                    let on = selected.as_deref() == Some(row.id.as_str());
                    let meta = rows_meta.get(&row.id);
                    let mut line = div()
                        .id(SharedString::from(format!("docker-row-{}", row.id)))
                        .w_full()
                        .flex()
                        .items_center()
                        .h(px(ROW_H))
                        .px(px(6.))
                        .text_size(px(13.))
                        .cursor_pointer()
                        .when(on, |el| el.bg(th.primary.opacity(0.18)))
                        .when(!on, |el| el.hover(|s| s.bg(th.foreground.opacity(0.05))));
                    for (i, w) in widths.iter().enumerate() {
                        let text = row.text(i).to_owned();
                        let tip = row.tip(i, None);
                        let mut cell = div().id(("cell", i)).px(px(6.)).truncate().child(text);
                        if let Some(color) = tones(row.tone(i)) {
                            cell = cell.text_color(color);
                        }
                        if let Some(tip) = tip {
                            cell = cell.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx));
                        }
                        line = line.child(match w {
                            Some(w) => cell.flex_basis(px(*w)).flex_shrink(1.).min_w(px(56.)),
                            None => cell.flex_basis(px(name_w)).flex_grow(1.).flex_shrink_0(),
                        });
                    }
                    let id = row.id.clone();
                    let (has_logs, has_shell, acts) = meta.map_or((false, false, Vec::new()), |m| {
                        (m.logs == Some(true), m.shell.as_ref().is_some_and(|s| !s.is_empty()), m.actions.iter().flatten().filter_map(|a| DockerAct::of(a)).collect::<Vec<_>>())
                    });
                    let e1 = entity.clone();
                    let e2 = entity.clone();
                    let e3 = entity.clone();
                    let (i1, i2, i3) = (id.clone(), id.clone(), id.clone());
                    // (kept in place, unseen, where a row hasn't one: the columns line up)
                    let mut buttons = div()
                        .flex()
                        .gap(px(2.))
                        .w(px(BUTTONS_W))
                        .flex_shrink_0()
                        .justify_end()
                        .child(
                            row_button(SharedString::from(format!("logs-{id}")), "baude/baude-logs-symbolic.svg", say("kube.logs", &[]), has_logs, &th).on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = e1.update(cx, |this, cx| this.docker_logs(&i1, cx));
                            }),
                        )
                        .child(
                            row_button(SharedString::from(format!("shell-{id}")), "adwaita/utilities-terminal-symbolic.svg", say("kube.shell", &[]), has_shell, &th).on_click(
                                move |_, window, cx| {
                                    cx.stop_propagation();
                                    let _ = e2.update(cx, |this, cx| this.docker_shell(&i2, window, cx));
                                },
                            ),
                        )
                        .child(
                            div().relative().child(
                                row_button(SharedString::from(format!("more-{id}")), "adwaita/view-more-symbolic.svg", String::new(), !acts.is_empty(), &th).on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let _ = e3.update(cx, |this, cx| {
                                        if let Some(d) = this.docker.as_mut() {
                                            d.row_menu = if d.row_menu.as_deref() == Some(i3.as_str()) { None } else { Some(i3.clone()) };
                                        }
                                        cx.notify();
                                    });
                                }),
                            ),
                        );
                    if menu_row.as_deref() == Some(id.as_str()) {
                        let mut menu = div().flex().flex_col().p(px(4.)).min_w(px(140.));
                        for act in acts {
                            let (e, i) = (entity.clone(), id.clone());
                            menu = menu.child(
                                div()
                                    .id(SharedString::from(format!("act-{id}-{}", act.label())))
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(th.foreground.opacity(0.08)))
                                    .child(act.label())
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        let _ = e.update(cx, |this, cx| {
                                            if let Some(d) = this.docker.as_mut() {
                                                d.row_menu = None;
                                            }
                                            this.docker_act(&i, act, cx);
                                        });
                                    }),
                            );
                        }
                        buttons = buttons.child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(div().mt(px(26.)).child(popup(menu, &th, 160.)))).with_priority(3));
                    }
                    let e = entity.clone();
                    let _ = cx;
                    line.child(buttons)
                        .on_click(move |_, _, cx| {
                            let _ = e.update(cx, |this, cx| {
                                if let Some(d) = this.docker.as_mut() {
                                    d.row_menu = None;
                                }
                                this.docker_select(&id, cx);
                                cx.notify();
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

    fn docker_details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let yaml = self.area.settings.docker_inspect.as_deref() == Some("yaml");
        let det = self.docker.as_ref()?.frame.details.as_ref()?;
        let (title, text, file, reading) = (det.title.clone(), det.text.clone(), det.file.clone(), det.reading);
        let lang = client_core::tool_view::lang_of(&file);
        let fence = format!("```{lang}\n{}\n```", text.trim_end());
        let body = gpui_kit::text::TextView::markdown(SharedString::from(format!("docker-inspect-{file}")), fence, window, cx);
        let format = |label: &'static str, on: bool, value: &'static str| {
            div()
                .id(label)
                .px(px(8.))
                .py(px(2.))
                .rounded(px(5.))
                .text_size(px(12.))
                .cursor_pointer()
                .when(on, |el| el.bg(theme.foreground.opacity(0.14)))
                .when(!on, |el| el.hover(|s| s.bg(theme.foreground.opacity(0.06))))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.save_setting(|s| s.docker_inspect = Some(value.to_owned()));
                    this.docker_inspect(cx);
                }))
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
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .pl(px(10.))
                        .pr(px(6.))
                        .py(px(6.))
                        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).child(title))
                        .child(
                            div()
                                .flex()
                                .p(px(2.))
                                .rounded(px(7.))
                                .bg(theme.foreground.opacity(0.05))
                                .id("docker-format")
                                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("docker.format_tip", &[])).build(window, cx))
                                .child(format("JSON", !yaml, "json"))
                                .child(format("YAML", yaml, "yaml")),
                        )
                        .child(
                            icon_button("docker-hide", "adwaita/window-close-symbolic.svg", say("kube.hide", &[]), &theme).on_click(cx.listener(|this, _, _, cx| {
                                if let Some(d) = this.docker.as_mut() {
                                    d.frame.hide_details();
                                }
                                cx.notify();
                            })),
                        ),
                )
                .child(div().id("docker-inspect").flex_1().min_h_0().px(px(8.)).overflow_y_scroll().when(reading, |el| el.opacity(0.5)).child(body))
                .into_any_element(),
        )
    }

    fn docker_dock(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let d = self.docker.as_ref()?;
        if !d.frame.dock.is_open() {
            return None;
        }
        let picked = d.frame.dock.picked;
        let mut strip = div().id("docker-dock-strip").flex().gap(px(2.)).flex_1().min_w_0().overflow_x_scroll();
        for (i, tab) in d.frame.dock.tabs.iter().enumerate() {
            let on = i == picked;
            let tip = tab.tip.clone();
            strip = strip.child(
                div()
                    .id(("docker-tab", i))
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
                            .id(("docker-tab-close", i))
                            .p(px(3.))
                            .rounded_full()
                            .hover(|s| s.bg(theme.foreground.opacity(0.1)))
                            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("common.close", &[])).build(window, cx))
                            .child(svg().path("adwaita/window-close-symbolic.svg").size(px(12.)).text_color(theme.foreground))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.docker_close_tab(i, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(d) = this.docker.as_mut() {
                            d.frame.dock.picked = i;
                        }
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.docker_close_tab(i, window, cx))),
            );
        }
        let tab = d.frame.dock.tabs.get(picked)?;
        let find = d.find.clone();
        let (controls, body): (AnyElement, AnyElement) = match &tab.kind {
            Kind::Shell { term } => {
                let status = term.read(cx).status;
                (
                    div()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .children(status.map(|code| say("docker.exited", &[("code", i64::from(code).into())])))
                        .into_any_element(),
                    div().size_full().child(term.clone()).into_any_element(),
                )
            }
            Kind::Logs(logs) => {
                let following = logs.following();
                let wrap = logs.wrap;
                let finding = logs.finding;
                let q = find.read(cx).value().to_lowercase();
                let lines = logs.lines.clone();
                let found_at = logs.found_at;
                let mark = theme.warning.opacity(0.3);
                let mark_at = theme.warning.opacity(0.6);
                let mono = theme.mono_font_family.clone();
                let controls = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().max_w(px(220.)).truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(logs.state.clone()))
                    .when(finding, |el| el.child(div().w(px(200.)).child(Input::new(&find).small())))
                    .child(
                        toggle("docker-follow", "adwaita/go-bottom-symbolic.svg", say("kube.follow_tip", &[]), following, &theme).on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Tab { kind: Kind::Logs(l), .. }) = this.docker.as_mut().and_then(|d| d.frame.dock.current()) {
                                l.follow(!following);
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        toggle("docker-wrap", "baude/baude-wrap-symbolic.svg", say("code_view.wrap", &[]), wrap, &theme).on_click(cx.listener(move |this, _, _, cx| {
                            this.save_setting(|s| s.kube_log_wrap = Some(!wrap));
                            if let Some(d) = this.docker.as_mut() {
                                d.frame.dock.wrap_all(!wrap);
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        toggle("docker-find", "adwaita/system-search-symbolic.svg", say("code_view.find_tip", &[]), finding, &theme).on_click(cx.listener(move |this, _, window, cx| {
                            let mut focus = None;
                            if let Some(d) = this.docker.as_mut() {
                                let input = d.find.clone();
                                if let Some(Tab { kind: Kind::Logs(l), .. }) = d.frame.dock.current() {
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
                        })),
                    )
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
        let logs_min = frontend_gpui::theme::number_or("kube.logs-min", 140., cx);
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

impl DockerView {
    /// The host's categories in the sidebar: a category of several pages a heading over them, one of a page its row.
    fn fill_side(&mut self, sections: &[DockerSection]) {
        let titles: Vec<String> = sections.iter().flat_map(|s| std::iter::once(s.title.clone()).chain(s.pages.iter().flatten().map(|p| p.title.clone()))).collect();
        if titles == self.sections {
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
        self.sections = titles;
        self.pages = sections.iter().flat_map(|s| s.pages.iter().flatten().cloned()).collect();
        let known = self.page.as_ref().is_some_and(|p| self.pages.iter().any(|q| q.key == p.key));
        if !known {
            // (Running, the first, as Python opens on)
            self.page = self.pages.iter().find(|p| p.key == "running").cloned().or(first);
        }
        self.frame.page = self.page.as_ref().map(|p| p.key.clone()).unwrap_or_default();
        self.frame.side = rows;
    }
}

/// The scene's asks from `docker[:<page>[,<then>]]`'s argument.
pub(in crate::shell) fn scene_ask(arg: Option<&str>) -> SceneAsk {
    let mut parts = arg.unwrap_or_default().splitn(2, ',');
    SceneAsk { page: parts.next().filter(|p| !p.is_empty()).map(str::to_owned), then: parts.next().map(str::to_owned) }
}

fn centred() -> gpui::Div {
    div().size_full().flex().flex_col().items_center().justify_center().gap(px(10.)).p(px(24.))
}

/// A command to copy, with Copy.
fn copy_line(id: &'static str, text: String, theme: &gpui_kit::Theme, cx: &mut Context<Shell>) -> AnyElement {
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
        .child(icon_button(id, "adwaita/edit-copy-symbolic.svg", say("common.copy", &[]), theme).on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(t.clone()));
            let q = this.docker_query(cx);
            if let Some(d) = this.docker.as_mut() {
                d.frame.set_note(&say("kube.copied_try_again", &[]), &q);
            }
            cx.notify();
        })))
        .into_any_element()
}

fn icon_button(id: &'static str, path: &'static str, tip: String, theme: &gpui_kit::Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .p(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(theme.foreground.opacity(0.08)))
        .when(!tip.is_empty(), |el| el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
        .child(svg().path(path).size(px(16.)).text_color(theme.foreground))
}

fn toggle(id: &'static str, path: &'static str, tip: String, on: bool, theme: &gpui_kit::Theme) -> gpui::Stateful<gpui::Div> {
    icon_button(id, path, tip, theme).when(on, |el| el.bg(theme.foreground.opacity(0.14)))
}

/// A row's button: unseen and not clickable where the row hasn't it (kept in place: the columns line up).
fn row_button(id: SharedString, path: &'static str, tip: String, on: bool, theme: &gpui_kit::Theme) -> gpui::Stateful<gpui::Div> {
    let b = div()
        .id(id)
        .p(px(5.))
        .rounded(px(5.))
        .child(svg().path(path).size(px(14.)).text_color(theme.foreground));
    if on {
        b.cursor_pointer()
            .hover(|s| s.bg(theme.foreground.opacity(0.1)))
            .when(!tip.is_empty(), |el| el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
    } else {
        b.invisible()
    }
}

/// A list over the view: a card, its shadow.
fn popup(content: impl IntoElement, theme: &gpui_kit::Theme, width: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id("docker-popup")
        .occlude()
        .w(px(width))
        .max_h(px(420.))
        .overflow_y_scroll()
        .p(px(6.))
        .rounded(px(10.))
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .text_color(theme.foreground)
        .child(content)
}
