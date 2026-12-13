//! ☰ → Docker (dockerview.DockerView, GTK's resources::docker), on the frame Kubernetes uses: its categories in the
//! sidebar (Containers, running and all; Images; Volumes; Networks; Compose Projects), a category's objects in the
//! table, an object inspected beside it (JSON or YAML), its log followed and a shell in a container in the dock under
//! them, and a container or Compose project started, stopped, restarted or removed (a remove asked first). Everything
//! is asked of the host picked in the window's host dropdown (this machine's too), through the docker and
//! docker_follow ops; a shell is a terminal run there, its command the host's.

use std::{collections::HashMap, rc::Rc};

use client_core::{
    copy::say,
    resources::{self, Column, DockerAct, Row},
    wire::types::{DockerEnd, DockerPage, DockerReply, DockerRow, DockerSection, DockerText},
};
use gpui::{AnyElement, AppContext, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px};
use gpui_kit::ActiveTheme;

use super::{
    Details, Frame, RowAct, RowParts, Side, Which,
    dock::{Kind, Logs, Tab},
};
use crate::shell::{
    Shell,
    area::{AlertAction, Choice, Overlay},
    host_list::{Item, OnPick},
};

/// A scene's asks once the view's read (`--open docker:<page>[,select|logs|logs:<name>|remove|filter:<n>]`).
#[derive(Clone, Default)]
pub(in crate::shell) struct SceneAsk {
    page: Option<String>,
    then: Option<String>,
}

pub(in crate::shell) struct DockerView {
    pub frame: Frame,
    /// The host it's on (its key), and its name.
    pub(in crate::shell) host: Option<String>,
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
    pub context_open: bool,
    scene: Option<SceneAsk>,
}

impl Shell {
    /// ☰ → Docker (or its host caret): shown on host (else the one picked beside New session, else this machine's).
    pub(in crate::shell) fn open_docker(&mut self, host: Option<String>, scene: Option<SceneAsk>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = host.or_else(|| self.host_for_new()).or_else(|| self.frame.local.clone()) else { return };
        if self.docker.is_none() {
            let frame = Shell::res_frame(Which::Docker, window, cx);
            self.docker = Some(Box::new(DockerView {
                frame,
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
                scene: None,
            }));
        }
        let name = self.res_host_name(&key);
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
            self.res_close_terms(terms, cx);
        }
        self.res_present(Which::Docker, window, cx);
        // (read again each time it's opened: what's there may have changed, a fault may be gone)
        self.docker_read_contexts(None, cx);
        cx.notify();
    }

    /// What the window calls a host by its key: this machine's name, else its label.
    pub(in crate::shell) fn res_host_name(&self, key: &str) -> String {
        self.network
            .read(|app| {
                let remote = app.hosts.remotes.get(key)?;
                Some(if remote.mine() { client_core::terminal::this_name() } else { remote.label().unwrap_or(&remote.key).to_owned() })
            })
            .unwrap_or_else(|| key.to_owned())
    }

    pub(super) fn docker_closed(&mut self, _cx: &mut Context<Self>) {
        if let Some(d) = self.docker.as_mut() {
            d.generation += 1;
            d.context_open = false;
            d.host = None;
        }
    }

    pub(super) fn docker_reload(&mut self, quiet: bool, cx: &mut Context<Self>) {
        // (a page that can't be read isn't asked again by the timer: Try Again is)
        if quiet && self.docker.as_ref().is_some_and(|d| d.faulted) {
            return;
        }
        self.docker_load(quiet, false, cx);
    }

    pub(super) fn docker_try_again(&mut self, cx: &mut Context<Self>) {
        self.docker_read_contexts(None, cx);
    }

    // ---- reading

    /// The host's contexts and categories asked for; the one wanted then read. Without docker there, what's missing.
    fn docker_read_contexts(&mut self, asked: Option<String>, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        let Some(host) = d.host.clone() else { return };
        let name = d.host_name.clone();
        d.frame.reading(false, false, &say("kube.connecting", &[("context", name.as_str().into())]));
        d.generation += 1;
        let seq = d.generation;
        let asked_host = host.clone();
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
        self.res_close_terms(terms, cx);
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
        let q = self.res_query(Which::Docker, cx);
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
            return d.frame.show_error(context, &fault.title, fault.why.as_deref().unwrap_or(""), fault.fix.flatten().as_deref().unwrap_or(""), fault.said.as_deref().unwrap_or(""));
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
                ("select", Some(id)) => self.res_select(Which::Docker, &id, cx),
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

    pub(super) fn docker_page(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        d.page = d.pages.iter().find(|p| p.key == key).cloned();
        self.docker_load(false, true, cx);
    }

    // ---- an object

    /// A row selected: inspected beside the table.
    pub(super) fn docker_select(&mut self, id: &str, again: bool, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_mut() else { return };
        let Some(name) = d.rows.get(id).map(|r| r.name.clone()) else { return };
        if again && d.frame.details.is_some() {
            return;
        }
        d.frame.details = Some(Details { title: name, text: String::new(), file: String::new(), reading: true, links: Vec::new() });
        self.docker_inspect(cx);
    }

    /// The object selected, inspected by its host (JSON or YAML, as picked), shown beside the table.
    fn docker_inspect(&mut self, cx: &mut Context<Self>) {
        let yaml = self.area.settings.docker_inspect.as_deref() == Some("yaml");
        let Some(d) = self.docker.as_mut() else { return };
        let (Some(id), Some(context), Some(page), Some(host)) = (d.frame.selected(), d.context.clone(), d.frame.table_page(), d.host.clone()) else { return };
        if let Some(det) = &mut d.frame.details {
            det.reading = true;
        }
        cx.notify();
        self.call_host::<_, DockerReply>(&host, resources::docker_inspect(&context, &page, &id, yaml), cx, move |this, reply, cx| {
            let still_yaml = this.area.settings.docker_inspect.as_deref() == Some("yaml");
            let Some(d) = this.docker.as_mut() else { return };
            if d.frame.selected().as_deref() != Some(id.as_str()) || d.context.as_deref() != Some(context.as_str()) || still_yaml != yaml {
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
    pub(super) fn docker_logs(&mut self, id: &str, cx: &mut Context<Self>) {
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
        logs.state = say("kube.following", &[]);
        let follow = next_follow();
        logs.follow_id = follow;
        d.frame.dock.add(Tab {
            key: key.clone(),
            context: context.clone(),
            icon: "baude/baude-logs-symbolic.svg",
            title: format!("{} · {context}", row.name),
            tip: format!("{context} · {}", row.name),
            kind: Kind::Logs(logs),
        });
        let k = key.clone();
        let handle = self.res_follow(&host, resources::docker_follow(&context, &page, id), cx, move |this, item, cx| {
            let Some(l) = log_of(this, Which::Docker, &k, follow) else { return false };
            let go = match item {
                Ok(frame) if frame.op == "docker_text" => {
                    if let Ok(t) = frame.decode::<DockerText>() {
                        l.text(&t.text.unwrap_or_default());
                    }
                    true
                }
                Ok(frame) if frame.op == "docker_end" => {
                    let end = frame.decode::<DockerEnd>().ok();
                    let code = end.as_ref().and_then(|e| e.code.as_ref()).and_then(|c| c.as_number().as_i64()).unwrap_or(0);
                    let said = end.and_then(|e| e.said).unwrap_or_default();
                    l.ended();
                    l.state = resources::docker_log_ended(code, &said);
                    false
                }
                Ok(frame) => {
                    l.ended();
                    l.state = resources::docker_log_ended(1, &frame.decode_error().map(|e| e.error).unwrap_or_else(|| frame.op.clone()));
                    false
                }
                Err(e) => {
                    l.ended();
                    l.state = resources::docker_log_ended(1, &e);
                    false
                }
            };
            cx.notify();
            go
        });
        if let Some(l) = log_of(self, Which::Docker, &key, follow) {
            l.stop = Some(handle);
        }
        cx.notify();
    }

    /// A shell in a running container in the dock (a terminal a Bot can find, read and type in), the command its host
    /// gave for it (docker exec -it: bash if it has it, else sh), run there.
    pub(super) fn docker_shell(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.docker.as_ref() else { return };
        let Some(row) = d.rows.get(id).cloned() else { return };
        let Some(argv) = row.shell.clone().filter(|a| !a.is_empty()) else { return };
        let (Some(host), Some(context)) = (d.host.clone(), d.context.clone()) else { return };
        let title = format!("{} · {context}", row.name);
        let Some(term) = self.res_terminal(&host, argv, title.clone(), window, cx) else { return };
        let Some(d) = self.docker.as_mut() else { return };
        d.frame.dock.add(Tab {
            key: format!("shell\u{1}{}", frontend_gpui::term_pane::next_id()),
            tip: format!("{context} · {}", row.name),
            context,
            icon: "adwaita/utilities-terminal-symbolic.svg",
            title,
            kind: Kind::Shell { term: Some(term), names: Vec::new(), at: 0, state: String::new() },
        });
        cx.notify();
    }

    /// A terminal run on host (argv its command), a Bot can find it; focused.
    pub(in crate::shell) fn res_terminal(&mut self, host: &str, argv: Vec<String>, title: String, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Entity<frontend_gpui::term::Terminal>> {
        let run = crate::shell::terminal_view::hosted_run(&self.network, self.runtime.handle(), host, Some(argv))?;
        let term = cx.new(|cx| frontend_gpui::term::Terminal::new(frontend_gpui::term_pane::next_id(), run, Some(title), cx));
        frontend_gpui::term_bots::bots(cx).update(cx, |b, cx| b.add(term.clone(), cx));
        cx.observe(&term, |_, _, cx| cx.notify()).detach();
        let focus = term.read(cx).focus_handle();
        window.focus(&focus, cx);
        Some(term)
    }

    /// Start, stop, restart; a remove asked first (what it is, its name, the context, and what goes with it).
    pub(super) fn docker_act(&mut self, id: &str, act: DockerAct, cx: &mut Context<Self>) {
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
        let Some(d) = self.docker.as_ref() else { return };
        let (Some(context), Some(page), Some(host)) = (d.context.clone(), d.frame.table_page(), d.host.clone()) else { return };
        self.res_note(Which::Docker, &act.doing(&row.name), cx);
        let id = row.id.clone();
        let h = host.clone();
        self.call_host::<_, DockerReply>(&host, resources::docker_act(&context, &page, &id, act), cx, move |this, reply, cx| {
            let Some(d) = this.docker.as_ref() else { return };
            if d.context.as_deref() != Some(context.as_str()) || d.host.as_deref() != Some(h.as_str()) {
                return;
            }
            let said = match reply {
                Ok(r) => r.said.filter(|s| !s.is_empty()).or(r.error).unwrap_or_default(),
                Err(e) => e,
            };
            this.res_note(Which::Docker, &said, cx);
            this.docker_load(true, false, cx);
        });
    }

    // ---- drawing

    /// The view over the window, while it's open.
    pub(in crate::shell) fn docker_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.res_is_open(Which::Docker) {
            return None;
        }
        let theme = cx.theme().clone();
        let yaml = self.area.settings.docker_inspect.as_deref() == Some("yaml");
        let d = self.docker.as_ref()?;
        let host = d.host_name.clone();
        let context = d.context.clone().unwrap_or_default();
        let list = d.context_open.then(|| {
            let items = d.contexts.iter().map(|c| Item { key: c.clone(), name: c.clone(), icon: None }).collect();
            let picked: Vec<String> = d.context.iter().cloned().collect();
            let on_pick: OnPick = Rc::new(|this: &mut Shell, key: String, _, _: &mut Window, cx: &mut Context<Shell>| {
                if let Some(d) = this.docker.as_mut() {
                    d.context_open = false;
                }
                this.docker_switch_context(&key, cx);
            });
            super::popup(self.host_list("docker-context", items, &picked, false, on_pick, cx), &theme, 220.).into_any_element()
        });
        let d = self.docker.as_ref()?;
        let entity = cx.entity().downgrade();
        let pickers = if d.contexts.is_empty() {
            Vec::new()
        } else {
            let out = self.res_list_out(Which::Docker, "docker-context", cx);
            vec![super::bar_picker("docker-context", context, say("docker.context_tip", &[]), list, &theme, move |_, window, cx| {
                let _ = entity.update(cx, |this, cx| {
                    if this.res_list_just_closed(Which::Docker, "docker-context") {
                        return;
                    }
                    let open = this.docker.as_ref().is_some_and(|d| !d.context_open);
                    if open {
                        this.list_opened(&say("kube.filter", &[]), window, cx);
                    }
                    if let Some(d) = this.docker.as_mut() {
                        d.context_open = open;
                    }
                    cx.notify();
                });
            }, out)]
        };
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
        let extras = div()
            .id("docker-format")
            .flex()
            .p(px(2.))
            .rounded(px(7.))
            .bg(theme.foreground.opacity(0.05))
            .font_weight(FontWeight::NORMAL)
            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("docker.format_tip", &[])).build(window, cx))
            .child(format("JSON", !yaml, "json"))
            .child(format("YAML", yaml, "yaml"))
            .into_any_element();
        let parts = RowParts {
            buttons: d
                .rows
                .iter()
                .map(|(id, r)| {
                    let acts = r.actions.iter().flatten().filter_map(|a| DockerAct::of(a)).map(|a| (a.label(), RowAct::Docker(a))).collect();
                    (id.clone(), (r.logs == Some(true), r.shell.as_ref().is_some_and(|s| !s.is_empty()), acts))
                })
                .collect(),
            squares: HashMap::new(),
            any_buttons: true,
        };
        self.res_view(Which::Docker, say("window.docker", &[]), host, pickers, None, Some(extras), parts, window, cx)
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
                rows.push(Side::Head { title: s.title.clone(), icon: icon.clone(), folds: None });
            }
            for p in pages {
                first.get_or_insert_with(|| p.clone());
                rows.push(Side::Page { key: p.key.clone(), title: p.title.clone(), icon: single.then(|| icon.clone()), nested: !single, section: None, off: None });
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

/// A follow's number: lines of another follow (one before it, still queued) aren't its.
pub(super) fn next_follow() -> u64 {
    static FOLLOWS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    FOLLOWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The log tab by key, if it's still that follow's.
pub(super) fn log_of<'a>(this: &'a mut Shell, w: Which, key: &str, follow: u64) -> Option<&'a mut Logs> {
    let f = this.res_mut(w)?;
    let at = f.dock.find(key)?;
    match &mut f.dock.tabs[at].kind {
        Kind::Logs(l) if l.follow_id == follow => Some(l),
        _ => None,
    }
}

/// The scene's asks from `docker[:<page>[,<then>]]`'s argument.
pub(in crate::shell) fn scene_ask(arg: Option<&str>) -> SceneAsk {
    let mut parts = arg.unwrap_or_default().splitn(2, ',');
    SceneAsk { page: parts.next().filter(|p| !p.is_empty()).map(str::to_owned), then: parts.next().map(str::to_owned) }
}
