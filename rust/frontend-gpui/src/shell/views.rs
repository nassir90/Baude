//! The views over the whole window that ☰ opens (kubeview.py's ResourceView, KubeView, kubehome.py, dockerview.py,
//! schemaview.py): client-core's kube::Kube, docker::Docker, kubehome and databases::Databases drawn, their requests
//! sent to the host picked in the left pane and its replies given back. Nothing here decides what's shown.

use std::{cell::Cell, rc::Rc, time::Duration};

use client_core::{
    copy::say,
    databases::{Databases, Diagram, Measures, type_text},
    docker::Docker,
    kube::{self, Kube},
    kubehome::{self, Card, HomeState, Shares},
    resources::{Act, Ask, Confirm, ResourceView, Screen, SideRow, Step, Tok, Tone},
    shots::Shot,
};
use gpui::{
    AnyElement, App, AppContext, Bounds, ClickEvent, Context, Corners, Div, Edges, Entity, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, PathBuilder, Pixels, Point,
    ScrollWheelEvent, SharedString, StatefulInteractiveElement, Styled, TextRun, Window, canvas, deferred, div, fill,
    point, prelude::FluentBuilder, px, quad, relative, size,
};
use gpui_component::{
    ActiveTheme, Disableable, IconName, Selectable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use serde_json::{Map, Value, json};

use super::{Shell, skin::hsla};

const WAIT: Duration = Duration::from_secs(60);
const REFRESH: Duration = Duration::from_secs(10);
/// Find's matches, as the cards' text marks them (FIND_RGB).
const FIND: (f32, f32, f32) = (0.96, 0.76, 0.07);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Which {
    Kube,
    Docker,
    Databases,
}

impl Which {
    pub(super) fn from_action(name: &str) -> Option<Self> {
        match name {
            "kube" => Some(Self::Kube),
            "docker" => Some(Self::Docker),
            "dbschema" => Some(Self::Databases),
            _ => None,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone)]
enum Popup {
    Contexts,
    Namespaces,
    Filter(usize),
    Row(usize),
    Confirm(Confirm),
    Picker(usize),
    /// Docker's inspect format.
    Format,
}

struct Dock {
    title: String,
    text: String,
    id: u64,
}

#[derive(Clone, Copy)]
enum Drag {
    Pan(Point<Pixels>, f64, f64),
    Card(Point<Pixels>, usize, (f64, f64)),
    Mini,
}

pub(super) struct Views {
    pub(super) open: Option<Which>,
    kube: Kube,
    docker: Docker,
    dbs: Databases,
    hosts: [Option<String>; 3],
    started: [bool; 3],
    home: HomeState,
    search: Entity<InputState>,
    find: Entity<InputState>,
    popup: Option<Popup>,
    dock: Vec<Dock>,
    dock_at: usize,
    watching: u64,
    host_gen: u64,
    next_id: u64,
    drag: Option<Drag>,
    canvas: Rc<Cell<Bounds<Pixels>>>,
    /// Requests sent and not answered yet (a screenshot's scene waits for them).
    pending: usize,
    /// A screenshot's scene (BAUDE_SHOT_*), till it's all there; and whether its view's been opened.
    shot: Option<Shot>,
    shot_opened: bool,
    /// The open view moved out to a window of its own (Move to Its Own Window: P433, P478).
    pub(super) out: Option<gpui::AnyWindowHandle>,
    /// The main window's size when the view was last drawn in it (a moved-out window's, for a screenshot's scene).
    size: gpui::Size<Pixels>,
}

fn measures(theme: &baude_theme::Theme) -> Measures {
    let n = |p: &str, d: f64| theme.number(baude_theme::Mode::Light, p).map_or(d, f64::from);
    Measures { head: n("schema.head-h", 34.), row: n("schema.row-h", 24.), pad: n("schema.pad", 12.), max_w: n("schema.max-w", 380.) }
}

impl Views {
    pub(super) fn new(settings: &Map<String, Value>, theme: &baude_theme::Theme, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(say("kube.filter", &[])));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(say("common.search", &[])));
        cx.subscribe_in(&search, window, |this: &mut Shell, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                if let Some(view) = this.views.resource() {
                    view.table_mut().query = text;
                }
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&find, window, |this: &mut Shell, input, event, _, cx| {
            let dbs = &mut this.views.dbs;
            match event {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    match dbs.diagram.find(&text) {
                        Some(said) => dbs.status = said,
                        None => dbs.show_summary(),
                    }
                }
                InputEvent::PressEnter { secondary } => {
                    if let Some(said) = dbs.diagram.next_match(if *secondary { -1 } else { 1 }) {
                        dbs.status = said;
                    }
                }
                _ => {}
            }
            cx.notify();
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                let gone = weak
                    .update(cx, |this, cx| {
                        if this.views.watching == 0
                            && let Some(which @ (Which::Kube | Which::Docker)) = this.views.open
                        {
                            let ask = this.views.resource().and_then(|v| v.reload());
                            if let Some(ask) = ask {
                                this.view_send(which, ask, cx);
                            }
                        }
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        })
        .detach();
        Self {
            open: None,
            kube: Kube::new(settings),
            docker: Docker::new(settings),
            dbs: Databases::new(measures(theme)),
            hosts: Default::default(),
            started: [false; 3],
            home: HomeState::default(),
            search,
            find,
            popup: None,
            dock: vec![],
            dock_at: 0,
            watching: 0,
            host_gen: 0,
            next_id: 0,
            drag: None,
            canvas: Rc::new(Cell::new(Bounds::default())),
            pending: 0,
            shot: Shot::from_env(),
            shot_opened: false,
            out: None,
            size: size(px(1200.), px(760.)),
        }
    }

    fn resource(&mut self) -> Option<&mut dyn ResourceView> {
        match self.open? {
            Which::Kube => Some(&mut self.kube),
            Which::Docker => Some(&mut self.docker),
            Which::Databases => None,
        }
    }

    fn view(&self, which: Which) -> &dyn ResourceView {
        match which {
            Which::Docker => &self.docker,
            _ => &self.kube,
        }
    }

    fn view_mut(&mut self, which: Which) -> &mut dyn ResourceView {
        match which {
            Which::Docker => &mut self.docker,
            _ => &mut self.kube,
        }
    }
}

/// The width a text takes at a size (bold: a table's name), as the canvas draws it.
fn measurer(cx: &App, family: SharedString, size: f32) -> impl Fn(&str, bool) -> f64 + use<> {
    let system = cx.text_system().clone();
    move |text: &str, bold: bool| {
        let font = gpui::Font { family: family.clone(), weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL }, ..gpui::font(family.clone()) };
        let id = system.resolve_font(&font);
        text.chars().filter_map(|c| system.advance(id, px(size), c).ok()).map(|s| f64::from(f32::from(s.width))).sum()
    }
}

impl Shell {
    /// ☰ → Kubernetes, Docker, Databases: the view over the window, read from the host picked in the left pane (P433)
    /// the first time, or afresh when another's been picked since. ☰'s caret names the host (None: that one).
    pub(super) fn open_view_on(&mut self, which: Which, host: Option<String>, cx: &mut Context<Self>) {
        self.menu = None;
        // (one moved out before: closed, and this one opened in the window)
        if let Some(out) = self.views.out.take() {
            let _ = out.update(cx, |_, window, _| window.remove_window());
        }
        self.views.open = Some(which);
        self.views.popup = None;
        let host = host.or_else(|| self.host_for_new());
        let i = which.index();
        if self.views.started[i] && self.views.hosts[i] == host {
            cx.notify();
            return;
        }
        if self.views.started[i] {
            let settings = self.area.file.as_ref().map(|f| f.current().0).unwrap_or_default();
            match which {
                Which::Kube => self.views.kube = Kube::new(&settings),
                Which::Docker => self.views.docker = Docker::new(&settings),
                Which::Databases => self.views.dbs = Databases::new(measures(&self.package)),
            }
            self.views.host_gen += 1;
            self.views.watching = 0;
        }
        self.views.started[i] = true;
        self.views.hosts[i] = host.clone();
        let name = host.as_deref().map(|h| self.host_label(h)).unwrap_or_default();
        let ask = match which {
            Which::Databases => self.views.dbs.look(),
            _ => self.views.view_mut(which).read_contexts(&name),
        };
        self.view_send(which, ask, cx);
        if which == Which::Kube {
            self.view_follow(which, Kube::contexts_follow(), Follow::Contexts, cx);
        }
        cx.notify();
    }

    /// A screenshot's scene driven a step (client_core::shots): its view opened, then its page, sort, selection and
    /// popup as the answers come in. True once it's all there (or there's none); till then it's looked at again.
    pub(super) fn shot_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(mut shot) = self.views.shot.take() else { return true };
        let done = if self.views.shot_opened {
            self.shot_step(&mut shot, cx)
        } else {
            self.views.shot_opened = true;
            if let Some(which) = shot.view.as_deref().and_then(Which::from_action) {
                self.open_view_on(which, None, cx);
                if which == Which::Databases {
                    let family = cx.theme().font_family.clone();
                    let measure = measurer(cx, family, 14.);
                    shot.sample(&mut self.views.dbs, &measure);
                }
            }
            false
        };
        if !done {
            self.views.shot = Some(shot);
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let _ = weak.update(cx, |this, cx| this.maybe_ready(cx));
            })
            .detach();
        }
        cx.notify();
        done
    }

    fn shot_step(&mut self, shot: &mut Shot, cx: &mut Context<Self>) -> bool {
        let which = shot.view.as_deref().and_then(Which::from_action);
        let Some(which @ (Which::Kube | Which::Docker)) = which else {
            if which.is_none() {
                self.menu = match shot.popup.take().as_deref() {
                    Some("health") => Some(super::Menu::Health),
                    Some("provider") => Some(super::Menu::Provider),
                    Some("hostmenu") => Some(super::Menu::HostMenu),
                    Some("groups") => Some(super::Menu::Groups),
                    _ => self.menu.take(),
                };
            }
            return true;
        };
        let pending = self.views.pending > 0;
        let ready = !pending && matches!(self.views.view(which).screen(), Screen::Table | Screen::Home);
        if ready && which == Which::Kube && let Some(names) = shot.namespaces.take() {
            if let Some(ask) = self.views.kube.show_namespaces(Some(names)) {
                self.view_send(which, ask, cx);
            }
            return false;
        }
        let (ask, there) = shot.drive(self.views.view_mut(which), pending);
        if let Some(ask) = ask {
            self.view_send(which, ask, cx);
            return false;
        }
        if !there {
            return false;
        }
        match shot.popup.take().as_deref() {
            Some("namespaces") => self.views.popup = Some(Popup::Namespaces),
            Some("out") => self.move_out_as(true, cx),
            Some(action @ ("delete" | "remove")) => {
                if let Some(&row) = self.views.view(which).shown().first() {
                    self.view_act(which, row, action, cx);
                }
            }
            _ => {}
        }
        true
    }

    pub(super) fn close_view(&mut self, cx: &mut Context<Self>) {
        self.views.open = None;
        self.views.popup = None;
        if let Some(out) = self.views.out.take() {
            let _ = out.update(cx, |_, window, _| window.remove_window());
        }
        cx.notify();
    }

    /// Esc: the popup, else the dock's tab, else what's beside the table (or the rows), else the view.
    fn view_escape(&mut self, which: Which, cx: &mut Context<Self>) {
        if self.views.popup.take().is_some() {
        } else if which != Which::Databases && !self.views.dock.is_empty() {
            let at = self.views.dock_at.min(self.views.dock.len() - 1);
            self.views.dock.remove(at);
            self.views.dock_at = at.saturating_sub(1);
        } else if which != Which::Databases && self.views.view(which).details().is_some() {
            self.views.view_mut(which).hide_details();
        } else if which == Which::Databases && self.views.dbs.rows.is_some() {
            self.views.dbs.rows = None;
        } else {
            self.views.open = None;
        }
        cx.notify();
    }

    fn host_label(&self, key: &str) -> String {
        self.network.read(|app| app.hosts.view_label(key))
    }

    fn view_client(&self, which: Which) -> Option<client_core::connection::Client> {
        self.network.client(self.views.hosts[which.index()].as_deref()?)
    }

    fn view_save(&self, change: Map<String, Value>) {
        if let Some(Err(error)) = self.area.file.as_ref().map(|f| f.update(change)) {
            eprintln!("baude: settings: {error}");
        }
    }

    /// A request sent; its answer given to the model, the view drawn, the next request sent.
    fn view_send(&mut self, which: Which, ask: Ask, cx: &mut Context<Self>) {
        let Some(client) = self.view_client(which) else {
            let reply = json!({"error": say("sidebar.no_connection", &[])});
            self.view_answer(which, &ask, &reply, cx);
            return;
        };
        let request = ask.request.clone();
        let task = self.runtime.spawn(async move { client.ask(request, WAIT).await });
        self.views.pending += 1;
        cx.spawn(async move |weak, cx| {
            let reply = match task.await {
                Ok(Ok(reply)) => reply,
                Ok(Err(error)) => json!({"error": error.to_string()}),
                Err(error) => json!({"error": error.to_string()}),
            };
            let _ = weak.update(cx, |this, cx| {
                this.views.pending = this.views.pending.saturating_sub(1);
                this.view_answer(which, &ask, &reply, cx);
                this.maybe_ready(cx);
            });
        })
        .detach();
    }

    fn view_answer(&mut self, which: Which, ask: &Ask, reply: &Value, cx: &mut Context<Self>) {
        let next = match which {
            Which::Databases => {
                let family = cx.theme().font_family.clone();
                let measure = measurer(cx, family, 14.);
                self.views.dbs.answer(ask, reply, &measure)
            }
            _ => {
                let settings = self.area.file.as_ref().map(|f| f.current().0).unwrap_or_default();
                self.views.view_mut(which).answer(ask, reply, &settings)
            }
        };
        if which == Which::Kube
            && ask.step == Step::List
            && let Some(request) = self.views.kube.watch_request()
        {
            self.view_follow(which, request, Follow::Watch, cx);
        }
        cx.notify();
        if let Some(next) = next {
            self.view_send(which, next, cx);
        }
    }

    /// A request answered again and again (kube_follow, docker_follow) until it ends or another takes its place.
    fn view_follow(&mut self, which: Which, request: Value, what: Follow, cx: &mut Context<Self>) {
        let Some(client) = self.view_client(which) else { return };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
        self.runtime.spawn(async move {
            let Ok(mut replies) = client.request(request).await else { return };
            while let Ok(reply) = replies.recv().await {
                let end = reply["op"].as_str().is_some_and(|op| op.ends_with("_end") || op == "error");
                if tx.send(reply).is_err() || end {
                    break;
                }
            }
        });
        let token = match what {
            Follow::Watch => {
                self.views.watching = self.views.watching.wrapping_add(1).max(1);
                self.views.watching
            }
            _ => 0,
        };
        let host_gen = self.views.host_gen;
        cx.spawn(async move |weak, cx| {
            while let Some(reply) = rx.recv().await {
                let alive = weak
                    .update(cx, |this, cx| {
                        if this.views.host_gen != host_gen {
                            return false;
                        }
                        match (&what, reply["op"].as_str().unwrap_or_default()) {
                            (Follow::Watch, _) if this.views.watching != token => return false,
                            (Follow::Contexts, "kube_contexts") => this.views.kube.contexts_changed(&reply),
                            (Follow::Watch, "kube_rows") => this.views.kube.watched(&reply),
                            (Follow::Log(id), op) => {
                                let Some(dock) = this.views.dock.iter_mut().find(|d| d.id == *id) else { return false };
                                if op == "kube_text" || op == "docker_text" {
                                    dock.text.push_str(reply["text"].as_str().unwrap_or_default());
                                } else if let Some(said) =
                                    reply["said"].as_str().or(reply["error"].as_str()).filter(|s| !s.is_empty())
                                {
                                    dock.text.push_str(&format!("\n{said}\n"));
                                }
                            }
                            _ => {}
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    return;
                }
            }
            let _ = weak.update(cx, |this, _| {
                if matches!(what, Follow::Watch) && this.views.watching == token {
                    this.views.watching = 0;
                }
            });
        })
        .detach();
    }

    fn view_act(&mut self, which: Which, row: usize, action: &str, cx: &mut Context<Self>) {
        self.views.popup = None;
        match self.views.view_mut(which).act(row, action) {
            Act::Send(ask, note) => {
                self.views.view_mut(which).table_mut().set_note(note);
                self.view_send(which, ask, cx);
            }
            Act::Confirm(confirm) => self.views.popup = Some(Popup::Confirm(confirm)),
            Act::Logs(title, request) => {
                self.views.next_id += 1;
                let id = self.views.next_id;
                self.views.dock.push(Dock { title, text: String::new(), id });
                self.views.dock_at = self.views.dock.len() - 1;
                self.view_follow(which, request, Follow::Log(id), cx);
            }
            Act::Shell(..) | Act::Nothing => {}
        }
        cx.notify();
    }

    /// The view drawn over the window (opaque over a theme's scene: P866).
    pub(super) fn views_view(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if self.views.out.is_none() {
            self.views.size = window.viewport_size();
        }
        let body = match which {
            Which::Databases => self.databases_view(window, cx),
            _ => self.resource_view(which, cx),
        };
        let popup = match self.views.popup.clone() {
            Some(Popup::Confirm(confirm)) => Some(self.confirm_view(which, confirm, cx)),
            _ => None,
        };
        div()
            .id("view")
            .key_context("BaudeView")
            .absolute()
            .inset_0()
            .occlude()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.view_escape(which, cx);
                }
            }))
            .child(body)
            .children(popup)
            .into_any_element()
    }

    fn bar(&self, title: String, host: String, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .pl(px(12.))
            .pr(px(10.))
            .py(px(6.))
            .child(div().font_weight(FontWeight::BOLD).child(title))
            .child(div().text_color(theme.muted_foreground).max_w(px(200.)).overflow_hidden().child(host))
    }

    /// The view's bar: in its own window, that window's header (P478).
    fn view_header(&self, bar: Div) -> AnyElement {
        if self.views.out.is_some() {
            gpui_component::TitleBar::new().pl_0().child(bar.flex_1()).into_any_element()
        } else {
            bar.into_any_element()
        }
    }

    /// The bar's end: Move to Its Own Window (in the window, not in one of its own already), and Close.
    fn close_button(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .when(self.views.out.is_none(), |el| {
                el.child(
                    Button::new("view-move-out")
                        .ghost()
                        .small()
                        .child(gpui::svg().path("adwaita/window-new-symbolic.svg").size(px(16.)).text_color(cx.theme().foreground))
                        .tooltip(say("common.move_out", &[]))
                        .on_click(cx.listener(|this, _, _, cx| this.move_out(cx))),
                )
            })
            // (in its own window: that window's controls close it, as viewwindow hides its ×)
            .when(self.views.out.is_none(), |el| {
                el.child(
                    Button::new("view-close")
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .tooltip(say("images.close", &[]))
                        .on_click(cx.listener(|this, _, _, cx| this.close_view(cx))),
                )
            })
    }

    /// Move to Its Own Window: the open view in a window of its own, its bar in that window's header; closed, it's
    /// closed (app.move_out).
    fn move_out(&mut self, cx: &mut Context<Self>) {
        self.move_out_as(false, cx);
    }

    fn move_out_as(&mut self, shooting: bool, cx: &mut Context<Self>) {
        let Some(which) = self.views.open else { return };
        let title = match which {
            Which::Databases => Databases::title(),
            _ => self.views.view(which).title(),
        };
        let shell = cx.entity();
        // (a screenshot's: where the window was, its size, as the scene's grabbed from the screen's corner)
        let bounds = if self.views.shot.is_some() || shooting {
            gpui::Bounds { origin: point(px(0.), px(0.)), size: self.views.size }
        } else {
            gpui::Bounds::centered(None, size(px(1100.), px(700.)), cx)
        };
        let options = gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui_component::TitleBar::title_bar_options()),
            window_decorations: Some(gpui::WindowDecorations::Client),
            app_id: Some("baude".into()),
            ..Default::default()
        };
        self.views.popup = None;
        // (opened once this update's done: the new window's first frame is drawn by this Shell)
        cx.spawn(async move |weak, cx| {
            let opened = cx.open_window(options, move |window, cx| {
                window.set_window_title(&title);
                let out = cx.new(|cx| MovedOut::new(shell, which, window, cx));
                cx.new(|cx| gpui_component::Root::new(out, window, cx))
            });
            if let Ok(handle) = opened {
                let _ = weak.update(cx, |this, cx| {
                    this.views.out = Some(handle.into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// A popup menu hanging under its button: its entries.
    fn popup_menu(&self, entries: Vec<AnyElement>, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        div()
            .absolute()
            .top_full()
            .left_0()
            .mt(px(4.))
            .child(deferred(
                gpui::anchored().snap_to_window_with_margin(px(8.)).child(
                    div()
                        .id("view-popup")
                        .occlude()
                        .w(px(width))
                        .max_h(px(420.))
                        .overflow_y_scroll()
                        .p_1()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_md()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.views.popup = None;
                            cx.notify();
                        }))
                        .children(entries),
                ),
            ).with_priority(1))
            .into_any_element()
    }

    fn resource_view(&mut self, which: Which, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let v = self.views.view(which);
        let host = self.views.hosts[which.index()].as_deref().map(|h| self.host_label(h)).unwrap_or_default();
        let (contexts, current) = v.contexts();
        let mut bar = self.bar(v.title(), host, cx);
        if !contexts.is_empty() {
            let open = matches!(self.views.popup, Some(Popup::Contexts));
            let entries: Vec<AnyElement> = contexts
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let name = name.clone();
                    entry(&theme, ("ctx", i), name.clone(), current.as_deref() == Some(name.as_str()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.views.popup = None;
                            let (ask, change) = this.views.view_mut(which).switch(&name);
                            this.view_save(change);
                            this.view_send(which, ask, cx);
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect();
            bar = bar.child(
                div()
                    .relative()
                    .child(
                        Button::new("contexts")
                            .outline()
                            .small()
                            .dropdown_caret(true)
                            .label(current.clone().unwrap_or_default())
                            .tooltip(v.context_tip())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.views.popup = Some(Popup::Contexts);
                                cx.notify();
                            })),
                    )
                    .children(open.then(|| self.popup_menu(entries, 240., cx))),
            );
        }
        if which == Which::Kube && self.views.kube.context.is_some() {
            let k = &self.views.kube;
            let (all, checks) = k.ns_checks();
            let open = matches!(self.views.popup, Some(Popup::Namespaces));
            let entries: Vec<AnyElement> = checks
                .into_iter()
                .enumerate()
                .map(|(i, c)| {
                    let name = c.name.clone();
                    entry(&theme, ("ns", i), c.name, c.on && !all)
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            let m = event.modifiers();
                            let ask = this.views.kube.ns_pick(&name, m.shift || m.control || m.platform);
                            if let Some(ask) = ask {
                                this.view_send(which, ask, cx);
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect();
            bar = bar.child(
                div()
                    .relative()
                    .child(
                        Button::new("namespaces")
                            .outline()
                            .small()
                            .dropdown_caret(true)
                            .label(k.ns_summary())
                            .tooltip(k.ns_tip())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.views.popup = Some(Popup::Namespaces);
                                cx.notify();
                            })),
                    )
                    .children(open.then(|| self.popup_menu(entries, 240., cx))),
            );
        }
        let bar = bar
            .child(div().w(px(200.)).child(Input::new(&self.views.search).small().cleanable(true)))
            .child(div().flex_1())
            .child(
                Button::new("view-refresh")
                    .ghost()
                    .small()
                    .child(super::view::icon_of("adwaita/view-refresh-symbolic.svg").text_color(theme.foreground))
                    .tooltip(say("common.read_again", &[]))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let ask = this.views.view_mut(which).reload();
                        if let Some(ask) = ask {
                            this.view_send(which, ask, cx);
                        }
                    })),
            )
            .child(self.close_button(cx));

        // the sidebar
        let side = self.views.view(which).side_rows();
        let side = div()
            .id("view-side")
            .flex()
            .flex_col()
            .w(px(self.token("kube.sidebar-width", 230.)))
            .flex_shrink_0()
            .overflow_y_scroll()
            .px(px(6.))
            .children(side.into_iter().enumerate().map(|(i, r)| match r {
                SideRow::Head { title, icon, folded } => div()
                    .id(("side", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(9.))
                    .px(px(6.))
                    .h(px(26.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .opacity(0.7)
                    .children(icon_for(&icon).map(|i| i.text_color(theme.foreground)))
                    .child(div().flex_1().child(title.clone()))
                    .children(folded.map(|f| {
                        super::view::icon_of(if f { "adwaita/pan-end-symbolic.svg" } else { "adwaita/pan-down-symbolic.svg" }).text_color(theme.muted_foreground)
                    }))
                    .when(folded.is_some(), |el| {
                        el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(change) = this.views.view_mut(which).fold(&title) {
                                this.view_save(change);
                            }
                            cx.notify();
                        }))
                    })
                    .into_any_element(),
                SideRow::Page { key, title, nested, icon, enabled, tip, selected } => div()
                    .id(("side", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .h(px(26.))
                    .px(px(6.))
                    .rounded_md()
                    .when(nested, |el| el.pl(px(32.)))
                    .when(selected, |el| el.bg(theme.foreground.opacity(0.1)))
                    .when(!enabled, |el| el.opacity(0.45))
                    .children(icon.as_deref().and_then(icon_for).map(|i| i.text_color(theme.foreground)))
                    .child(title)
                    .when_some(tip.filter(|_| !enabled), |el, tip| el.tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)))
                    .when(enabled, |el| {
                        el.cursor_pointer().hover(|s| s.bg(theme.list_hover)).on_click(cx.listener(move |this, _, _, cx| {
                            let ask = this.views.view_mut(which).pick_page(&key);
                            if let Some(ask) = ask {
                                this.view_send(which, ask, cx);
                            }
                            cx.notify();
                        }))
                    })
                    .into_any_element(),
            }));

        let screen = self.views.view(which).screen();
        let main: AnyElement = match screen {
            Screen::Table => self.table_view(which, cx),
            Screen::Home => self.home_view(cx),
            Screen::Reading => centered(gpui_component::spinner::Spinner::new().large()),
            Screen::Removed => centered(div().text_size(px(18.)).child(say("kube.removed", &[]))),
            Screen::Empty(said) => centered(div().text_size(px(18.)).child(said)),
            Screen::Missing(dep) => centered(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).child(dep["title"].as_str().or(dep["name"].as_str()).unwrap_or_default().to_owned()))
                    .child(div().text_color(theme.muted_foreground).child(dep["why"].as_str().or(dep["install"].as_str()).unwrap_or_default().to_owned())),
            ),
            Screen::Fault(f) => centered(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .max_w(px(560.))
                    .child(super::view::icon_of("adwaita/dialog-warning-symbolic.svg").size(px(48.)).text_color(theme.muted_foreground))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).child(f.title))
                    .child(div().text_color(theme.muted_foreground).child(f.why))
                    .children(f.fix.map(|fix| {
                        div().px(px(10.)).py(px(2.)).rounded_md().bg(theme.muted).font_family("monospace").child(fix)
                    }))
                    .when(!f.said.is_empty(), |el| {
                        el.child(div().text_size(px(12.)).font_family("monospace").text_color(theme.muted_foreground).child(f.said))
                    }),
            ),
        };
        let status = self.views.view(which).status();
        let details = self.views.view(which).details().cloned().map(|d| {
            let yaml = matches!(which, Which::Docker).then(|| self.views.docker.yaml);
            div()
                .flex()
                .flex_col()
                .w(relative(0.35))
                .min_w(px(360.))
                .flex_shrink_0()
                .border_l_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .pl(px(10.))
                        .pr(px(6.))
                        .pt(px(6.))
                        .child(div().flex_1().font_weight(FontWeight::BOLD).overflow_hidden().child(d.title.clone()))
                        .children(yaml.map(|on| {
                            // (JSON or YAML, picked: dockerview's format picker)
                            let open = matches!(self.views.popup, Some(Popup::Format));
                            let entries: Vec<AnyElement> = ["JSON", "YAML"]
                                .into_iter()
                                .enumerate()
                                .map(|(k, label)| {
                                    entry(&theme, ("format", k), label, on == (k == 1))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.views.popup = None;
                                            let (change, ask) = this.views.docker.set_yaml(k == 1);
                                            this.view_save(change);
                                            if let Some(ask) = ask {
                                                this.view_send(which, ask, cx);
                                            }
                                            cx.notify();
                                        }))
                                        .into_any_element()
                                })
                                .collect();
                            div()
                                .relative()
                                .child(Button::new("format").outline().small().dropdown_caret(true).label(if on { "YAML" } else { "JSON" }).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.views.popup = Some(Popup::Format);
                                        cx.notify();
                                    }),
                                ))
                                .children(open.then(|| self.popup_menu(entries, 120., cx)))
                        }))
                        .child(Button::new("hide").ghost().small().icon(IconName::Close).tooltip(say("kube.hide", &[])).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.views.view_mut(which).hide_details();
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .id("details")
                        .flex_1()
                        .overflow_scroll()
                        .px(px(10.))
                        .py(px(6.))
                        .font_family("monospace")
                        .text_size(px(12.5))
                        .when(d.text.is_none(), |el| el.opacity(0.5))
                        .children({
                            // (numbered, keys, strings and true/false/null coloured as the source view has them)
                            let text = d.text.unwrap_or_default();
                            // (the source view's schemes: classic's green keys and red strings, Adwaita-dark's blue and green)
                            let dark = theme.mode.is_dark();
                            let (key, string, dim) =
                                if dark { (self.token_color("libadwaita.accent_color", true).unwrap_or(theme.primary), theme.success, theme.muted_foreground) } else { (theme.success, theme.danger, theme.muted_foreground) };
                            text.lines()
                                .enumerate()
                                .map(|(n, l)| {
                                    div()
                                        .flex()
                                        .flex_row()
                                        .whitespace_nowrap()
                                        .child(div().w(px(26.)).pr(px(10.)).flex_shrink_0().text_right().text_color(dim).child((n + 1).to_string()))
                                        .children(client_core::resources::inspect_spans(l).into_iter().map(|(tok, piece)| {
                                            let el = div().child(piece);
                                            match tok {
                                                Tok::Key => el.text_color(key).when(!dark, |el| el.font_weight(FontWeight::BOLD)),
                                                Tok::Str => el.text_color(string),
                                                Tok::Lit => el.font_weight(FontWeight::BOLD),
                                                _ => el,
                                            }
                                        }))
                                })
                                .collect::<Vec<_>>()
                        }),
                )
        });
        let dock = (!self.views.dock.is_empty()).then(|| {
            let at = self.views.dock_at.min(self.views.dock.len() - 1);
            div()
                .flex()
                .flex_col()
                .h(px(200.))
                .flex_shrink_0()
                .child(
                    div().flex().flex_row().gap(px(2.)).pt(px(4.)).px(px(8.)).children(self.views.dock.iter().enumerate().map(|(i, d)| {
                        let id = d.id;
                        div()
                            .id(("tab", i))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded_t_md()
                            .when(i == at, |el| el.bg(theme.background).border_1().border_color(theme.border))
                            .hover(|s| s.bg(theme.list_hover))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.views.dock_at = i;
                                cx.notify();
                            }))
                            .child(d.title.clone())
                            .child(Button::new(("tab-close", i)).ghost().xsmall().icon(IconName::Close).on_click(cx.listener(move |this, _, _, cx| {
                                this.views.dock.retain(|d| d.id != id);
                                cx.notify();
                            })))
                    })),
                )
                .child(
                    div()
                        .id("dock-text")
                        .flex_1()
                        .overflow_scroll()
                        .bg(theme.background)
                        .px(px(8.))
                        .py(px(4.))
                        .font_family("monospace")
                        .text_size(px(12.5))
                        .children(self.views.dock[at].text.lines().map(|l| div().whitespace_nowrap().child(l.to_owned())).collect::<Vec<_>>()),
                )
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.view_header(bar))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(side)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .mr(px(8.))
                            .mb(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_1()
                                    .min_h_0()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(theme.border)
                                    .bg(theme.background)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .child(div().flex_1().min_h_0().child(main))
                                            .child(div().px(px(12.)).py(px(4.)).text_size(px(13.)).opacity(0.8).child(status)),
                                    )
                                    .children(details),
                            )
                            .children(dock),
                    ),
            )
            .into_any_element()
    }

    fn token(&self, path: &str, fallback: f32) -> f32 {
        self.package.number(baude_theme::Mode::Light, path).unwrap_or(fallback)
    }

    pub(super) fn token_color(&self, path: &str, dark: bool) -> Option<Hsla> {
        self.package.color(if dark { baude_theme::Mode::Dark } else { baude_theme::Mode::Light }, path).map(hsla)
    }

    fn table_view(&mut self, which: Which, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let (name_w, ns_w) = (self.token("kube.name-width", 220.), self.token("kube.namespace-width", 120.));
        let (sq, gap) = (self.token("kube.square", 10.), self.token("kube.square-gap", 3.));
        let colors = [
            self.token_color("kube.ok", dark).unwrap_or(theme.success),
            self.token_color("kube.starting", dark).unwrap_or(theme.warning),
            self.token_color("kube.bad", dark).unwrap_or(theme.danger),
        ];
        let v = self.views.view(which);
        let table = v.table();
        let shown = v.shown();
        let selected = v.selected_row();
        let cols: Vec<usize> = (0..table.columns.len()).filter(|&i| v.column_shown(i)).collect();
        let width = |i: usize| -> Option<f32> { table.columns[i].fixed_width(name_w, ns_w) };
        let filter_open = match self.views.popup {
            Some(Popup::Filter(i)) => Some(i),
            _ => None,
        };
        // (a column with no width of its own is as wide as its title or widest cell shown, as a GtkColumnView's)
        let measure = measurer(cx, theme.font_family.clone(), 13.);
        let natural: std::collections::HashMap<usize, f32> = cols
            .iter()
            .filter(|&&i| width(i).is_none() && !table.columns[i].expands())
            .map(|&i| {
                let c = &table.columns[i];
                let funnel = if table.filterable(i) || table.filtering(i) { 22. } else { 0. };
                let arrow = if table.sort.is_some_and(|(s, _)| s == i) { 14. } else { 0. };
                let title = measure(&c.title, true) as f32 + 14. + funnel + arrow;
                let cells = if c.kind.as_deref() == Some("containers") {
                    let n = shown.iter().map(|&r| kube::squares(&table.rows[r]).0.len()).max().unwrap_or(1) as f32;
                    n * (sq + gap)
                } else {
                    shown
                        .iter()
                        .map(|&r| {
                            let text: String = table.rows[r].cell(i).chars().take(c.chars()).collect();
                            measure(&text, false) as f32
                        })
                        .fold(0., f32::max)
                };
                (i, title.max(cells) + 16.)
            })
            .collect();
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border)
            .text_size(px(13.))
            .font_weight(FontWeight::BOLD)
            .children(cols.iter().map(|&i| {
                let c = &table.columns[i];
                let sorted = table.sort.filter(|(s, _)| *s == i).map(|(_, r)| r);
                let filtering = table.filtering(i);
                let funnel = (filtering || table.filterable(i)).then(|| {
                    let entries: Vec<AnyElement> = v
                        .choices(i)
                        .into_iter()
                        .enumerate()
                        .map(|(k, ch)| {
                            let value = ch.value.clone();
                            entry(&theme, ("filter", k), ch.label, filtering && ch.on)
                                .when(ch.dim, |b| b.opacity(0.55))
                                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                    let m = event.modifiers();
                                    let settings = this.area.settings.0.clone();
                                    let setting = this.views.view(which).hidden_setting();
                                    let change = this.views.view_mut(which).table_mut().pick_one(i, &value, m.shift || m.control || m.platform, &settings, setting);
                                    this.view_save(change);
                                    cx.notify();
                                }))
                                .into_any_element()
                        })
                        .collect();
                    // (a funnel shows on the column's hover, or while it filters: ColumnFilters)
                    let shown = filtering || filter_open == Some(i);
                    div()
                        .relative()
                        .when(!shown, |d| d.invisible().group_hover(SharedString::from(format!("head-{i}")), |s| s.visible()))
                        .child(
                            Button::new(("funnel", i))
                                .ghost()
                                .xsmall()
                                .child(super::view::icon_of("baude/baude-filter-symbolic.svg").size(px(14.)).text_color(if filtering { theme.primary } else { theme.muted_foreground }))
                                .tooltip(say("kube.filter_column", &[("column", c.title.as_str().into())]))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.views.popup = Some(Popup::Filter(i));
                                    cx.notify();
                                })),
                        )
                        .children((filter_open == Some(i)).then(|| self.popup_menu(entries, 240., cx)))
                });
                div()
                    .id(("head", i))
                    .group(SharedString::from(format!("head-{i}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(4.))
                    .map(|el| match width(i) {
                        Some(w) => el.w(px(w)).flex_shrink_0(),
                        None if c.expands() => el.flex_1().min_w(px(80.)),
                        None => el.w(px(natural.get(&i).copied().unwrap_or(80.))).flex_shrink_0(),
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.views.view_mut(which).table_mut().sort_by(i);
                        cx.notify();
                    }))
                    .child(div().overflow_hidden().whitespace_nowrap().child(c.title.clone()))
                    .children(sorted.map(|r| super::view::icon_of(if r { "adwaita/pan-down-symbolic.svg" } else { "adwaita/go-down-symbolic.svg" }).size(px(10.)).text_color(theme.muted_foreground)))
                    .child(div().flex_1())
                    .children(funnel)
            }))
            .child(div().w(px(64.)).flex_shrink_0());
        // (the row picked shaded in the accent, as a GtkColumnView's selection)
        let picked = self.token_color("libadwaita.accent_bg_color", dark).map_or(theme.list_active, |c| c.opacity(0.2));
        let row_open = match self.views.popup {
            Some(Popup::Row(r)) => Some(r),
            _ => None,
        };
        let rows = shown.iter().map(|&r| {
            let row = &table.rows[r];
            let buttons = v.row_buttons(r);
            let cells = cols.iter().map(|&i| {
                let c = &table.columns[i];
                let cell = div().px(px(8.)).overflow_hidden().whitespace_nowrap().map(|el| match width(i) {
                    Some(w) => el.w(px(w)).flex_shrink_0(),
                    None if c.expands() => el.flex_1().min_w(px(80.)),
                    None => el.w(px(natural.get(&i).copied().unwrap_or(80.))).flex_shrink_0(),
                });
                if c.kind.as_deref() == Some("containers") {
                    let (looks, _tip) = kube::squares(row);
                    return cell
                        .child(div().flex().flex_row().gap(px(gap)).children(looks.into_iter().map(|look| {
                            let sq_el = div().size(px(sq)).rounded(px(2.));
                            match look.as_str() {
                                "ok" => sq_el.bg(colors[0]),
                                "starting" => sq_el.bg(colors[1]),
                                "restarted" => sq_el.bg(colors[0]).border_1().border_color(colors[1]),
                                "bad" => sq_el.bg(colors[2]),
                                _ => sq_el.bg(theme.foreground.opacity(0.35)),
                            }
                        })))
                        .into_any_element();
                }
                let text = row.cell(i).to_owned();
                if v.cell_link(i) && !text.is_empty() {
                    return cell
                        .child(
                            div()
                                .id(("link", r * 1000 + i))
                                .cursor_pointer()
                                .hover(|s| s.underline())
                                .child(text)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let ask = this.views.view_mut(which).link(r, i);
                                    if let Some(ask) = ask {
                                        this.view_send(which, ask, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .into_any_element();
                }
                let tone = row.tone(i).map(|t| match t {
                    Tone::Ok => theme.success,
                    Tone::Warn => theme.warning,
                    Tone::Bad => theme.danger,
                });
                cell.when_some(tone, |el, c| el.text_color(c)).child(text).into_any_element()
            }).collect::<Vec<_>>();
            let menu = (!buttons.menu.is_empty()).then(|| {
                let entries: Vec<AnyElement> = buttons
                    .menu
                    .iter()
                    .enumerate()
                    .map(|(k, (action, label))| {
                        let action = action.clone();
                        entry(&theme, ("rowmenu", k), label.clone(), false)
                            .on_click(cx.listener(move |this, _, _, cx| this.view_act(which, r, &action, cx)))
                            .into_any_element()
                    })
                    .collect();
                div()
                    .relative()
                    .child(Button::new(("more", r)).ghost().xsmall().child(super::view::icon_of("adwaita/view-more-symbolic.svg").text_color(theme.foreground)).when(which == Which::Kube, |b| b.tooltip(say("common.delete", &[]))).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.views.popup = Some(Popup::Row(r));
                            cx.notify();
                        }),
                    ))
                    .children((row_open == Some(r)).then(|| self.popup_menu(entries, 180., cx)))
            });
            div()
                .id(("row", r))
                .flex()
                .flex_row()
                .items_center()
                .py(px(self.token("kube.row-pad", 3.)))
                .when(selected == Some(r), |el| el.bg(picked))
                .hover(|s| s.bg(theme.list_hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let ask = this.views.view_mut(which).select(r);
                    if let Some(ask) = ask {
                        this.view_send(which, ask, cx);
                    }
                    cx.notify();
                }))
                .children(cells)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .w(px(64.))
                        .flex_shrink_0()
                        .justify_end()
                        .gap(px(2.))
                        .pr(px(4.))
                        .when(buttons.logs, |el| {
                            el.child(Button::new(("logs", r)).ghost().xsmall().child(super::view::icon_of("baude/baude-logs-symbolic.svg").text_color(theme.foreground)).tooltip(say("kube.logs", &[])).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.view_act(which, r, "logs", cx)
                                }),
                            ))
                        })
                        .children(menu),
                )
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(head)
            .child(div().id("rows").flex_1().overflow_y_scroll().children(rows.collect::<Vec<_>>()))
            .into_any_element()
    }

    /// Kubernetes Home (kubehome.KubeHome): CPU and memory, a card each; the namespaces' (and nodes') shares.
    fn home_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(summary) = self.views.kube.summary.clone() else { return div().into_any_element() };
        let query = self.views.search.read(cx).value().to_string();
        let home = kubehome::home(&summary, &query, &mut self.views.home);
        div()
            .id("home")
            .size_full()
            .overflow_y_scroll()
            .px(px(22.))
            .py(px(18.))
            .child(div().flex().flex_row().flex_wrap().gap(px(18.)).child(self.home_card(&home.cpu, cx)).child(self.home_card(&home.memory, cx)))
            .child(self.shares_view(&home.namespaces, true, 0, cx))
            .children(home.nodes.as_ref().map(|n| self.shares_view(n, false, 1, cx)))
            .into_any_element()
    }

    fn home_card(&self, card: &Card, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let tone = |t: &str| match t {
            "kube-requested" => theme.primary,
            "kube-used" => theme.success,
            _ => theme.foreground.opacity(0.45),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .flex_1()
            .min_w(px(320.))
            .border_1()
            .border_color(theme.border)
            .rounded(px(10.))
            .px(px(16.))
            .py(px(14.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .mb(px(4.))
                    .child(div().flex_1().font_weight(FontWeight::BOLD).child(card.title.clone()))
                    .child(div().text_color(theme.muted_foreground).child(card.allocatable.clone())),
            )
            .children(card.bars.iter().map(|bar| {
                let fill_c = tone(bar.tone);
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .h(px(24.))
                    .child(div().w(px(80.)).child(bar.label.clone()))
                    .child(
                        div().flex_1().when(card.bars_shown, |el| {
                            el.child(
                                div()
                                    .relative()
                                    .h(px(10.))
                                    .rounded(px(5.))
                                    .bg(theme.foreground.opacity(0.1))
                                    .child(div().absolute().top_0().bottom_0().left_0().w(relative(bar.fill as f32)).rounded(px(5.)).bg(fill_c))
                                    .when(bar.over > 0., |el| {
                                        el.child(div().absolute().top_0().bottom_0().left(relative(bar.fill as f32)).w(relative(bar.over as f32)).bg(theme.warning))
                                    })
                                    .children(bar.tick.map(|t| {
                                        div().absolute().top(px(-3.)).h(px(16.)).w(px(2.)).left(relative(t as f32)).bg(theme.foreground.opacity(0.75))
                                    })),
                            )
                        }),
                    )
                    .child(div().w(px(80.)).text_right().child(bar.amount.clone()))
                    .child(div().w(px(44.)).text_right().text_color(theme.muted_foreground).child(bar.share.clone()))
            }))
            .children(card.over.clone().map(|o| div().text_color(theme.warning).mt(px(2.)).child(o)))
            .child(spark(card, theme.success, theme.primary, theme.foreground))
            .into_any_element()
    }

    fn shares_view(&self, shares: &Shares, links: bool, which_table: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let n = shares.columns.len();
        // (each column as wide as its title or widest value, and a gap: KubeShares' grid)
        let head = measurer(cx, theme.font_family.clone(), 12.5);
        let body = measurer(cx, theme.font_family.clone(), 14.);
        let widths: Vec<f32> = (0..n)
            .map(|i| {
                let title = head(&shares.columns[i].title, true) + if shares.sort.is_some_and(|(s, _)| s == i) { 12. } else { 0. };
                let cells = shares.rows.iter().filter_map(|r| r.cells.get(i)).map(|t| body(t, false)).fold(0., f64::max);
                (title * 1.08).max(cells) as f32 + if i == 0 { 40. } else { 34. }
            })
            .collect();
        let cell_w = |i: usize| widths.get(i).copied().unwrap_or(110.);
        div()
            .mt(px(18.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().flex().flex_row().children(shares.columns.iter().enumerate().map(|(i, c)| {
                let (kind, sort) = (c.kind.clone(), shares.sort);
                div()
                    .id(("share-head", which_table * 100 + i))
                    .flex()
                    .flex_row()
                    .gap(px(2.))
                    .w(px(cell_w(i)))
                    .when(i > 0, |el| el.justify_end())
                    .text_size(px(12.5))
                    .font_weight(FontWeight::BOLD)
                    .opacity(0.6)
                    .cursor_pointer()
                    .child(c.title.clone())
                    .children(sort.filter(|(s, _)| *s == i).map(|(_, most)| {
                        super::view::icon_of(if most { "adwaita/pan-down-symbolic.svg" } else { "adwaita/go-down-symbolic.svg" }).size(px(10.)).text_color(theme.muted_foreground)
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = kubehome::sort_by(sort, i, &kind);
                        if which_table == 0 {
                            this.views.home.namespaces_sort = Some(next);
                        } else {
                            this.views.home.nodes_sort = Some(next);
                        }
                        cx.notify();
                    }))
            })))
            .children(shares.rows.iter().enumerate().map(|(r, row)| {
                div().flex().flex_row().children(row.cells.iter().enumerate().take(n).map(|(i, text)| {
                    let el = div().w(px(cell_w(i))).overflow_hidden().whitespace_nowrap().when(i > 0, |el| el.text_right());
                    if i == 0 && links && !row.other {
                        let ns = row.name.clone();
                        el.child(
                            div()
                                .id(("share-link", which_table * 1000 + r))
                                .cursor_pointer()
                                .hover(|s| s.underline())
                                .child(text.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let ask = this.views.kube.set_namespace(&ns);
                                    if let Some(ask) = ask {
                                        this.view_send(Which::Kube, ask, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                    } else {
                        el.when(row.other && i == 0, |el| el.text_color(theme.muted_foreground)).child(text.clone())
                    }
                }))
            }))
            .into_any_element()
    }

    /// Delete, Remove: asked first (kubeview's Adw.AlertDialog).
    fn confirm_view(&self, which: Which, confirm: Confirm, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let go = confirm.clone();
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.3))
            .child(
                div()
                    .id("confirm")
                    .occlude()
                    .w(px(380.))
                    .p(px(24.))
                    .rounded(px(14.))
                    .bg(theme.popover)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).child(confirm.heading.clone()))
                    .child(div().text_center().child(confirm.body.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(12.))
                            .mt(px(8.))
                            .child(Button::new("cancel").label(say("common.cancel", &[])).on_click(cx.listener(|this, _, _, cx| {
                                this.views.popup = None;
                                cx.notify();
                            })))
                            .child(Button::new("go").danger().label(confirm.response.clone()).on_click(cx.listener(move |this, _, _, cx| {
                                this.views.popup = None;
                                let ask = this.views.view_mut(which).confirmed(&go);
                                this.views.view_mut(which).table_mut().set_note(go.doing.clone());
                                this.view_send(which, ask, cx);
                                cx.notify();
                            }))),
                    ),
            )
            .into_any_element()
    }

    /// Databases (schemaview.SchemaView): the bar's pickers, Find, Rows and zoom; the diagram; a table's rows.
    fn databases_view(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let host = self.views.hosts[Which::Databases.index()].as_deref().map(|h| self.host_label(h)).unwrap_or_default();
        let dbs = &self.views.dbs;
        let lists = [dbs.server_labels(), dbs.database_names(), dbs.namespaces()];
        let picked = [
            dbs.server.and_then(|i| lists[0].get(i).cloned()),
            dbs.database.clone(),
            Some(dbs.namespace.clone()).filter(|_| !dbs.tables.is_empty()),
        ];
        let tips = [say("databases.server_tip", &[]), say("databases.database", &[]), say("databases.schema_tip", &[])];
        let open_picker = match self.views.popup {
            Some(Popup::Picker(k)) => Some(k),
            _ => None,
        };
        let mut bar = self.bar(Databases::title(), host, cx);
        for k in 0..3 {
            if lists[k].is_empty() {
                continue;
            }
            let entries: Vec<AnyElement> = lists[k]
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let name = name.clone();
                    entry(&theme, ("pick", k * 1000 + i), name.clone(), picked[k].as_deref() == Some(name.as_str()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.views.popup = None;
                            let ask = match k {
                                0 => this.views.dbs.pick_server(i),
                                1 => Some(this.views.dbs.load(&name)),
                                _ => {
                                    let family = cx.theme().font_family.clone();
                                    let measure = measurer(cx, family, 14.);
                                    this.views.dbs.show_namespace(&name, &measure, None);
                                    None
                                }
                            };
                            if let Some(ask) = ask {
                                this.view_send(Which::Databases, ask, cx);
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect();
            bar = bar.child(
                div()
                    .relative()
                    .child(Button::new(("picker", k)).outline().small().dropdown_caret(true).label(picked[k].clone().unwrap_or_default()).tooltip(tips[k].clone()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.views.popup = Some(Popup::Picker(k));
                            cx.notify();
                        }),
                    ))
                    .children((open_picker == Some(k)).then(|| self.popup_menu(entries, 300., cx))),
            );
        }
        let selected = dbs.diagram.selected;
        bar = bar
            .child(div().w(px(200.)).child(Input::new(&self.views.find).small().cleanable(true)))
            .child(div().flex_1())
            .child(Button::new("rows").small().label(say("databases.rows_button", &[])).disabled(selected.is_none()).tooltip(say("databases.rows_tip", &[])).on_click(
                cx.listener(|this, _, _, cx| {
                    if let Some(i) = this.views.dbs.diagram.selected
                        && let Some(ask) = this.views.dbs.load_rows(i)
                    {
                        this.view_send(Which::Databases, ask, cx);
                    }
                    cx.notify();
                }),
            ));
        for (icon, tip, step) in [
            ("adwaita/zoom-out-symbolic.svg", say("databases.zoom_out_tip", &[]), -1),
            ("adwaita/zoom-in-symbolic.svg", say("databases.zoom_in_tip", &[]), 1),
            ("adwaita/zoom-fit-best-symbolic.svg", say("databases.fit_tip", &[]), 0),
        ] {
            bar = bar.child(Button::new(("zoom", (step + 1) as usize)).ghost().small().child(super::view::icon_of(icon).text_color(theme.foreground)).tooltip(tip).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.views.dbs.diagram.zoom(step);
                    cx.notify();
                },
            )));
        }
        let bar = bar.child(self.close_button(cx));
        let colors = Colors {
            fg: theme.foreground,
            card: self.token_color("schema.card", dark).unwrap_or(theme.background),
            head: self.token_color("schema.head", dark).unwrap_or(theme.secondary),
            border: self.token_color("schema.border", dark).unwrap_or(theme.border),
            pk: self.token_color("schema.pk", dark).unwrap_or(theme.warning),
            fk: self.token_color("schema.fk", dark).unwrap_or(theme.success),
            accent: theme.primary,
            find: gpui::rgb(((FIND.0 * 255.) as u32) << 16 | ((FIND.1 * 255.) as u32) << 8 | (FIND.2 * 255.) as u32).into(),
            dark,
        };
        let mini = (self.token("schema.mini-w", 180.) as f64, self.token("schema.mini-h", 120.) as f64, self.token("schema.mini-pad", 12.) as f64);
        let (grid, grid_min) = (self.token("schema.grid", 24.) as f64, self.token("schema.grid-min", 8.) as f64);
        let family = theme.font_family.clone();
        let bounds_cell = self.views.canvas.clone();
        let size = bounds_cell.get().size;
        {
            let d = &mut self.views.dbs.diagram;
            let (w, h) = (f64::from(f32::from(size.width)), f64::from(f32::from(size.height)));
            if w > 0. {
                d.resize(w, h);
                if self.views.dbs.fit_pending {
                    self.views.dbs.fit_pending = false;
                    d.fit();
                }
            }
        }
        let diagram = self.views.dbs.diagram.clone();
        let stage = div()
            .id("schema-canvas")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                let at = this.local(e.position);
                let d = &this.views.dbs.diagram;
                let in_mini = d.in_mini(mini, at.0, at.1);
                let drag = if in_mini {
                    Drag::Mini
                } else if let Some(i) = d.card_at(at.0, at.1) {
                    Drag::Card(e.position, i, (d.cards[i].x, d.cards[i].y))
                } else {
                    Drag::Pan(e.position, d.ox, d.oy)
                };
                this.views.drag = Some(drag);
                if in_mini {
                    this.views.dbs.diagram.mini_centre(mini, at.0, at.1);
                } else {
                    let hit = this.views.dbs.diagram.card_at(at.0, at.1);
                    this.views.dbs.diagram.selected = hit;
                    this.views.dbs.diagram.mark_column = None;
                    if e.click_count == 2
                        && let Some(i) = hit
                        && let Some(ask) = this.views.dbs.load_rows(i)
                    {
                        this.view_send(Which::Databases, ask, cx);
                    }
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let Some(drag) = this.views.drag else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.views.drag = None;
                    return;
                }
                let at = this.local(e.position);
                let d = &mut this.views.dbs.diagram;
                match drag {
                    Drag::Pan(from, ox, oy) => {
                        d.ox = ox;
                        d.oy = oy;
                        d.pan_by(f64::from(f32::from(e.position.x - from.x)), f64::from(f32::from(e.position.y - from.y)));
                    }
                    Drag::Card(from, i, start) => {
                        d.move_card(i, start, f64::from(f32::from(e.position.x - from.x)), f64::from(f32::from(e.position.y - from.y)))
                    }
                    Drag::Mini => d.mini_centre(mini, at.0, at.1),
                }
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.views.drag = None))
            .on_scroll_wheel(cx.listener(move |this, e: &ScrollWheelEvent, window, cx| {
                let at = this.local(e.position);
                let delta = e.delta.pixel_delta(window.line_height());
                let pixels = matches!(e.delta, gpui::ScrollDelta::Pixels(_));
                let d = &mut this.views.dbs.diagram;
                let (dx, dy) = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
                if e.modifiers.control || e.modifiers.platform {
                    d.wheel_zoom(-dy / if pixels { 1. } else { 20. }, pixels, at.0, at.1);
                } else {
                    d.pan_by(dx, dy);
                }
                cx.notify();
            }))
            .child(
                canvas(
                    move |bounds, _, _| bounds_cell.set(bounds),
                    move |bounds, _, window, cx| paint_diagram(&diagram, bounds, &colors, &family, mini, (grid, grid_min), window, cx),
                )
                .size_full(),
            )
            .when(!self.views.dbs.status.is_empty(), |el| {
                el.child(
                    div()
                        .absolute()
                        .left(px(12.))
                        .bottom(px(10.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(theme.background.opacity(0.85))
                        .text_size(px(12.5))
                        .child(self.views.dbs.status.clone()),
                )
            })
            .children(self.views.dbs.missing.clone().map(|dep| {
                centered(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).child(dep["title"].as_str().or(dep["name"].as_str()).unwrap_or_default().to_owned()))
                        .child(div().text_color(theme.muted_foreground).child(dep["why"].as_str().or(dep["install"].as_str()).unwrap_or_default().to_owned())),
                )
            }));
        let rows = self.views.dbs.rows.clone().map(|(title, cols, rows)| {
            div()
                .flex()
                .flex_col()
                .h(px(220.))
                .flex_shrink_0()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .pl(px(12.))
                        .pr(px(8.))
                        .py(px(6.))
                        .child(div().flex_1().font_weight(FontWeight::BOLD).child(title))
                        .child(Button::new("hide-rows").ghost().small().icon(IconName::Close).tooltip(say("databases.hide_rows", &[])).on_click(cx.listener(|this, _, _, cx| {
                            this.views.dbs.rows = None;
                            cx.notify();
                        }))),
                )
                .child(
                    div()
                        .id("rows-grid")
                        .flex_1()
                        .overflow_scroll()
                        .px(px(12.))
                        .child(div().flex().flex_row().gap(px(18.)).font_weight(FontWeight::BOLD).children(cols.iter().map(|c| div().w(px(140.)).child(c.clone()))))
                        .children(rows.into_iter().map(|row| {
                            div().flex().flex_row().gap(px(18.)).children(row.into_iter().map(|cell| {
                                div()
                                    .w(px(140.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .when(cell.is_none(), |el| el.text_color(theme.muted_foreground))
                                    .child(cell.unwrap_or_else(|| "NULL".into()))
                            }))
                        })),
                )
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.view_header(bar))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .mx(px(8.))
                    .mb(px(8.))
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .overflow_hidden()
                    .child(stage)
                    .children(rows),
            )
            .into_any_element()
    }

    /// A window point in the canvas's own (x, y).
    fn local(&self, p: Point<Pixels>) -> (f64, f64) {
        let b = self.views.canvas.get();
        (f64::from(f32::from(p.x - b.origin.x)), f64::from(f32::from(p.y - b.origin.y)))
    }
}

enum Follow {
    Contexts,
    Watch,
    Log(u64),
}

fn centered(child: impl IntoElement) -> AnyElement {
    div().size_full().flex().items_center().justify_center().child(child).into_any_element()
}

/// A popup's entry: its label; the picked one drawn so on every theme (a skin's popover can paint over a button's
/// own selected look, as Christmas does): shaded in the accent, bold, with a check.
fn entry(
    theme: &gpui_component::Theme,
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    picked: bool,
) -> gpui::Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_sm()
        .hover(|s| s.bg(theme.foreground.opacity(0.06)))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when(picked, |el| {
            el.bg(theme.primary.opacity(0.22))
                .font_weight(FontWeight::BOLD)
                .child(
                    gpui::svg()
                        .path("adwaita/object-select-symbolic.svg")
                        .size(px(14.))
                        .flex_shrink_0()
                        .text_color(theme.primary),
                )
        })
}

/// A section's or page's icon by its name (the host's, Freelens' set in schema/icons/kube; else Adwaita's).
fn icon_for(name: &str) -> Option<gpui::Svg> {
    if name.is_empty() {
        return None;
    }
    let path = if name.starts_with("baude-kube-") { format!("kube/{name}.svg") } else { format!("adwaita/{name}.svg") };
    crate::assets::icon(&path)?;
    Some(gpui::svg().path(SharedString::from(path)).size(px(16.)).flex_shrink_0())
}

/// How the measure went (KubeSpark): used solid, requested dashed in the accent, allocatable and limits dashed.
fn spark(card: &Card, used: Hsla, accent: Hsla, fg: Hsla) -> AnyElement {
    let s = card.spark.clone();
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            if !s.drawn() {
                return;
            }
            let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let y = |v: f64| y0 + h - 2. - (h - 4.) * v as f32;
            for (value, alpha, dash, width) in [(s.allocatable, 0.6, [4., 3.], 1.2), (s.limits, 0.45, [6., 3.], 1.5)] {
                if let Some(v) = value {
                    let mut p = PathBuilder::stroke(px(width)).dash_array(&[px(dash[0]), px(dash[1])]);
                    p.move_to(point(px(x0 + 1.), px(y(v))));
                    p.line_to(point(px(x0 + w - 1.), px(y(v))));
                    if let Ok(path) = p.build() {
                        window.paint_path(path, fg.opacity(alpha));
                    }
                }
            }
            for (runs, color, dashed) in [(&s.used, used, false), (&s.requested, accent, true)] {
                for run in runs {
                    let mut p = PathBuilder::stroke(px(1.5));
                    if dashed {
                        p = p.dash_array(&[px(3.), px(3.)]);
                    }
                    for (k, (x, v)) in run.iter().enumerate() {
                        let at = point(px(x0 + *x as f32 * w), px(y(*v)));
                        if k == 0 {
                            p.move_to(at)
                        } else {
                            p.line_to(at)
                        }
                    }
                    if let Ok(path) = p.build() {
                        window.paint_path(path, color.opacity(0.9));
                    }
                }
            }
        },
    )
    .h(px(42.))
    .w_full()
    .into_any_element()
}

#[derive(Clone, Copy)]
struct Colors {
    fg: Hsla,
    card: Hsla,
    head: Hsla,
    border: Hsla,
    pk: Hsla,
    fk: Hsla,
    accent: Hsla,
    find: Hsla,
    dark: bool,
}

fn text(window: &mut Window, cx: &mut App, family: &SharedString, s: &str, size: f32, bold: bool, color: Hsla, at: Point<Pixels>) -> f32 {
    if s.is_empty() {
        return 0.;
    }
    let font = gpui::Font { weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL }, ..gpui::font(family.clone()) };
    let run = TextRun { len: s.len(), font, color, background_color: None, underline: None, strikethrough: None };
    let line = window.text_system().shape_line(SharedString::from(s.to_owned()), px(size), &[run], None);
    let w = f32::from(line.width);
    let _ = line.paint(at, px(size * 1.3), window, cx);
    w
}

fn shaped_width(window: &Window, family: &SharedString, s: &str, size: f32, bold: bool) -> f32 {
    if s.is_empty() {
        return 0.;
    }
    let font = gpui::Font { weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL }, ..gpui::font(family.clone()) };
    let run = TextRun { len: s.len(), font, color: gpui::black(), background_color: None, underline: None, strikethrough: None };
    f32::from(window.text_system().shape_line(SharedString::from(s.to_owned()), px(size), &[run], None).width)
}

/// The diagram (SchemaCanvas.do_snapshot): a dotted ground, the links, the cards in view, the minimap.
#[allow(clippy::too_many_arguments)]
fn paint_diagram(d: &Diagram, b: Bounds<Pixels>, col: &Colors, family: &SharedString, mini: (f64, f64, f64), (grid, grid_min): (f64, f64), window: &mut Window, cx: &mut App) {
    let (bx, by) = (f64::from(f32::from(b.origin.x)), f64::from(f32::from(b.origin.y)));
    let (width, height) = (f64::from(f32::from(b.size.width)), f64::from(f32::from(b.size.height)));
    let at = |x: f64, y: f64| point(px((bx + d.ox + x * d.scale) as f32), px((by + d.oy + y * d.scale) as f32));
    let rect = |x: f64, y: f64, w: f64, h: f64| Bounds { origin: point(px(x as f32), px(y as f32)), size: size(px(w as f32), px(h as f32)) };
    let k = d.scale;
    window.with_content_mask(Some(gpui::ContentMask { bounds: b }), |window| {
        let step = grid * k;
        if step >= grid_min {
            let (x0, y0) = (d.ox.rem_euclid(step), d.oy.rem_euclid(step));
            for gx in 0..(width / step) as i32 + 2 {
                for gy in 0..(height / step) as i32 + 2 {
                    window.paint_quad(fill(rect(bx + x0 + gx as f64 * step, by + y0 + gy as f64 * step, 1.5, 1.5), col.fg.opacity(0.06)));
                }
            }
        }
        let near = d.near();
        for link in &d.links {
            let hot = d.selected.is_some_and(|s| s == link.0 || s == link.2);
            let c = d.link_curve(link);
            let color = if hot { col.accent } else { col.fg.opacity(0.32) };
            let mut p = PathBuilder::stroke(px((if hot { 2.2 } else { 1.3 }) as f32 * k as f32));
            p.move_to(at(c[0].0, c[0].1));
            p.cubic_bezier_to(at(c[3].0, c[3].1), at(c[1].0, c[1].1), at(c[2].0, c[2].1));
            if let Ok(path) = p.build() {
                window.paint_path(path, color);
            }
            let end = at(c[3].0 - 3., c[3].1 - 3.);
            window.paint_quad(fill(Bounds { origin: end, size: size(px(6. * k as f32), px(6. * k as f32)) }, color));
        }
        let (vx0, vy0) = d.to_canvas(0., 0.);
        let (vx1, vy1) = d.to_canvas(width, height);
        let m = d.m;
        let fs = (14. * k) as f32;
        for (i, card) in d.cards.iter().enumerate() {
            if card.x > vx1 || card.y > vy1 || card.x + card.w < vx0 || card.y + card.h < vy0 {
                continue;
            }
            let selected = d.selected == Some(i);
            let o = at(card.x, card.y);
            let (cw, ch, head) = (card.w * k, card.h * k, m.head * k);
            let outer = Bounds { origin: o, size: size(px(cw as f32), px(ch as f32)) };
            let r = px((8. * k) as f32);
            window.paint_quad(quad(outer, r, col.card, Edges::default(), col.border, Default::default()));
            window.paint_quad(quad(
                Bounds { origin: o, size: size(px(cw as f32), px(head as f32)) },
                Corners { top_left: r, top_right: r, bottom_left: px(0.), bottom_right: px(0.) },
                col.head,
                Edges::default(),
                col.border,
                Default::default(),
            ));
            let (ox, oy) = (f64::from(f32::from(o.x)), f64::from(f32::from(o.y)));
            window.paint_quad(fill(rect(ox, oy + head, cw, 1.), col.border));
            window.with_content_mask(Some(gpui::ContentMask { bounds: outer }), |window| {
                let ty = |row_h: f64| (row_h - fs as f64 * 1.3) / 2.;
                text(window, cx, family, &card.table.name, fs, true, col.fg, point(px((ox + m.pad * k) as f32), px((oy + ty(head)) as f32)));
                let sub = card.table.sub();
                let sw = shaped_width(window, family, &sub, fs, false) as f64;
                text(window, cx, family, &sub, fs, false, col.fg.opacity(0.55), point(px((ox + cw - m.pad * k - sw) as f32), px((oy + ty(head)) as f32)));
                if d.name_matches(i) {
                    window.paint_quad(fill(rect(ox, oy, cw, head), col.find.opacity(0.22)));
                }
                for (n, c) in card.table.columns.iter().enumerate() {
                    let ry = oy + head + n as f64 * m.row * k;
                    let rh = m.row * k;
                    if d.column_matches(i, n) {
                        window.paint_quad(fill(rect(ox, ry, cw, rh), col.find.opacity(0.16)));
                    }
                    if selected && d.mark_column.as_deref() == Some(c.name.as_str()) {
                        window.paint_quad(fill(rect(ox, ry, cw, rh), col.accent.opacity(0.2)));
                    }
                    if n > 0 {
                        window.paint_quad(fill(rect(ox + m.pad * k, ry, cw - 2. * m.pad * k, 0.6), col.fg.opacity(0.18)));
                    }
                    let mut dx = ox + m.pad * k;
                    for (flag, color) in [(c.pk, col.pk), (c.fk, col.fk)] {
                        if flag {
                            window.paint_quad(fill(rect(dx, ry + rh / 2. - 3. * k, 6. * k, 6. * k), color));
                            dx += 9. * k;
                        }
                    }
                    let name_c = if !c.null || c.pk { col.fg } else { col.fg.opacity(0.55) };
                    text(window, cx, family, &c.name, fs, false, name_c, point(px((ox + (m.pad + 20.) * k) as f32), px((ry + ty(rh)) as f32)));
                    let t = type_text(c);
                    let tw = shaped_width(window, family, &t, fs, false) as f64;
                    text(window, cx, family, &t, fs, false, col.fg.opacity(0.55), point(px((ox + cw - m.pad * k - tw) as f32), px((ry + ty(rh)) as f32)));
                }
            });
            let border = if selected { col.accent } else if near.contains(&i) { col.fk } else { col.border };
            let bw = if selected || near.contains(&i) { 2. } else { 1. };
            window.paint_quad(quad(outer, r, gpui::transparent_black(), px(bw), border, Default::default()));
        }
        // the minimap (draw_mini): the tables small, what's in view cut out of a grey veil
        if let Some(g) = d.mini(mini) {
            let (l, t, r2, b2) = (bx + g.x - 4., by + g.y - 4., bx + g.x + g.w + 4., by + g.y + g.h + 4.);
            let frame = rect(l, t, r2 - l, b2 - t);
            window.paint_quad(quad(frame, px(6.), col.card.opacity(0.94), Edges::default(), col.border, Default::default()));
            let mp = |x: f64, y: f64| point(px((bx + g.x + (x - g.bx) * g.k) as f32), px((by + g.y + (y - g.by) * g.k) as f32));
            for link in &d.links {
                let hot = d.selected.is_some_and(|s| s == link.0 || s == link.2);
                let c = d.link_curve(link);
                let mut p = PathBuilder::stroke(px(if hot { 1.4 } else { 0.9 }));
                p.move_to(mp(c[0].0, c[0].1));
                p.cubic_bezier_to(mp(c[3].0, c[3].1), mp(c[1].0, c[1].1), mp(c[2].0, c[2].1));
                if let Ok(path) = p.build() {
                    window.paint_path(path, if hot { col.accent } else { col.fg.opacity(0.3) });
                }
            }
            let found: Vec<usize> = d.matches.iter().map(|(i, _)| *i).collect();
            for (i, c) in d.cards.iter().enumerate() {
                let color = if d.selected == Some(i) {
                    col.accent
                } else if found.contains(&i) {
                    col.find
                } else {
                    col.fg.opacity(0.38)
                };
                let o = mp(c.x, c.y);
                window.paint_quad(fill(Bounds { origin: o, size: size(px((c.w * g.k).max(1.5) as f32), px((c.h * g.k).max(1.5) as f32)) }, color));
            }
            let (vx0, vy0) = d.to_canvas(0., 0.);
            let (vx1, vy1) = d.to_canvas(width, height);
            let (cx0, cy0) = (l.max(bx + g.x + (vx0 - g.bx) * g.k), t.max(by + g.y + (vy0 - g.by) * g.k));
            let (cx1, cy1) = (r2.min(bx + g.x + (vx1 - g.bx) * g.k), b2.min(by + g.y + (vy1 - g.by) * g.k));
            let grey = gpui::black().opacity(if col.dark { 0.45 } else { 0.28 });
            if cx1 <= cx0 || cy1 <= cy0 {
                window.paint_quad(fill(frame, grey));
            } else {
                for (x, y, ww, hh) in [(l, t, r2 - l, cy0 - t), (l, cy1, r2 - l, b2 - cy1), (l, cy0, cx0 - l, cy1 - cy0), (cx1, cy0, r2 - cx1, cy1 - cy0)] {
                    if ww > 0. && hh > 0. {
                        window.paint_quad(fill(rect(x, y, ww, hh), grey));
                    }
                }
                window.paint_quad(quad(rect(cx0, cy0, cx1 - cx0, cy1 - cy0), px(2.), gpui::transparent_black(), px(1.5), col.accent, Default::default()));
            }
            window.paint_quad(quad(frame, px(6.), gpui::transparent_black(), px(1.), col.border, Default::default()));
        }
    });
}

/// A view moved out to a window of its own: drawn by the main window's Shell, which keeps its state (app.move_out).
pub(super) struct MovedOut {
    shell: Entity<Shell>,
    which: Which,
    _watch: gpui::Subscription,
}

impl MovedOut {
    fn new(shell: Entity<Shell>, which: Which, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let watch = cx.observe(&shell, |_, _, cx| cx.notify());
        // (its window closed: the view's closed too)
        let back = shell.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = back.update(cx, |shell, cx| {
                shell.views.out = None;
                shell.views.open = None;
                shell.views.popup = None;
                cx.notify();
            });
            true
        });
        Self { shell, which, _watch: watch }
    }
}

impl gpui::Render for MovedOut {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let which = self.which;
        let body = self.shell.update(cx, |shell, cx| {
            (shell.views.open == Some(which) && shell.views.out.is_some()).then(|| shell.views_view(which, window, cx))
        });
        div().size_full().relative().children(body)
    }
}
