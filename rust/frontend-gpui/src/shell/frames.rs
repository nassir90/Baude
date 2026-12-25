//! Native frame windows keep each pane alive independently of chat selection.
#[allow(unused_imports)]
use super::lightbox::{LargeView as _, LargeViewHost as _};
use frontend_gpui::resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _};
use super::{
    Shell,
    say,
    view::{Metrics, column, row},
};
use client_core::panes::{self, Axis, Grip, Kind, LayoutSpec, Node, PaneId, PaneSpec, Side};
use frontend_gpui::{
    emission::{EmissionView, Selected},
    browser_pane::BrowserPane,
    term_view::{TermView, TermViewEvent},
};
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, WeakEntity, Window,
    div, px, size,
};
use gpui::prelude::FluentBuilder as _;
use gpui_kit::{ActiveTheme, Root};
use serde_json::Value;
use std::{cell::RefCell, collections::BTreeMap};

thread_local! {static FRAMES:RefCell<Vec<(u64,WeakEntity<Frame>)>>=const{RefCell::new(Vec::new())};}
#[derive(Clone)]
struct Divider(usize);
struct DragHandle;
impl Render for DragHandle {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
const GUTTER: f32 = 6.;

// Only the one-pixel rule is visible. Its parent owns the full drag target.
fn divider_rule(row: bool) -> gpui::Div {
    if row {
        div().w_full().h(px(1.))
    } else {
        div().h_full().w(px(1.))
    }
}
struct Frame {
    shares: Vec<f32>,
    owner: WeakEntity<Shell>,
    focus: gpui::FocusHandle,
    before_meta: Option<gpui::FocusHandle>,
    host: String,
    vertical: bool,
    panes: Vec<Pane>,
    active: usize,
    interacted: bool,
    /// The chat the next chat pane shows (the frame tool names it; none: the Baude window's own).
    chat_wanted: Option<client_core::state::HostItem>,
}
enum Pane {
    Browser(Entity<EmissionView>),
    Terminal(Entity<TermView>),
    Resources(Entity<Resources>),
    /// A chat of its own (chat_tile.rs): the Baude window's tile, by its number.
    Chat(client_core::wells::WellId),
}
struct Resources {
    client: Option<client_core::connection::Client>,
    runtime: std::sync::Arc<tokio::runtime::Runtime>,
    docker: bool,
    page: &'static str,
    version: u64,
    lines: Vec<String>,
}
impl Resources {
    fn fetch(&mut self, page: &'static str, cx: &mut Context<Self>) {
        self.version += 1;
        self.page = page;
        let version = self.version;
        self.lines = vec![say("frames.loading", &[])];
        let query = self.runtime.spawn(client_core::frame::resources(
            self.client.clone(),
            self.docker,
            page,
        ));
        cx.spawn(async move |weak, cx| {
            let data = query.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                if this.version != version {
                    return;
                }
                this.lines = match data {
                    Err(e) => vec![e],
                    Ok(v) => {
                        let mut lines = vec![
                            v["columns"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|c| c["title"].as_str())
                                .collect::<Vec<_>>()
                                .join("    "),
                        ];
                        for r in v["rows"].as_array().into_iter().flatten() {
                            lines.push(
                                r["cells"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(Value::as_str)
                                    .collect::<Vec<_>>()
                                    .join("    "),
                            )
                        }
                        if lines.len() == 1 {
                            lines.push(say("frames.no_resources", &[]))
                        }
                        lines
                    }
                };
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for Resources {
    fn render(&mut self, _: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        column().size_full().p(px(10.)).child(
            column()
                .id("resources")
                .flex_1()
                .overflow_scroll()
                .children(
                    self.lines
                        .iter()
                        .map(|line| div().p(px(6.)).whitespace_nowrap().child(line.clone())),
                ),
        )
    }
}
impl Frame {
    fn add(
        &mut self,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shell = self.owner.upgrade().ok_or_else(|| say("frames.window_closed", &[]))?;
        match kind {
            "browser" => {
                let index = self.panes.len();
                let browser = EmissionView::hosted(
                    format!(
                        "Frame {} · {}",
                        window.window_handle().window_id().as_u64(),
                        index + 1
                    ),
                    None,
                    window,
                    cx,
                )?;
                cx.subscribe(&browser, move |this, _, _: &Selected, cx| {
                    this.active = index;
                    this.interacted = true;
                    cx.notify()
                })
                .detach();
                self.panes.push(Pane::Browser(browser));
            }
            "terminal" => {
                let shell = shell.read(cx);
                let runs = shell.terminal_runs();
                let t = cx.new(|cx| TermView::new(runs, "baude", cx));
                t.update(cx, |v, cx| {
                    v.embedded = true;
                    v.open(Some(self.host.clone()), window.window_handle(), cx)
                });
                self.panes.push(Pane::Terminal(t))
            }
            "docker" | "kubernetes" => {
                let docker = kind == "docker";
                let client = shell.read(cx).network.client(&self.host);
                let runtime = shell.read(cx).runtime.clone();
                let page = client_core::frame::pages(docker)[0];
                let r = cx.new(|cx| {
                    let mut r = Resources {
                        client,
                        runtime,
                        docker,
                        page,
                        version: 0,
                        lines: Vec::new(),
                    };
                    r.fetch(page, cx);
                    r
                });
                cx.observe(&r, |_, _, cx| cx.notify()).detach();
                self.panes.push(Pane::Resources(r))
            }
            "chat" => {
                let wanted = self.chat_wanted.take();
                let id = window.window_handle().window_id().as_u64();
                let n = shell.update(cx, |shell, cx| {
                    let chat = wanted.map_or_else(|| shell.chat_named(None), Ok)?;
                    Ok::<_, String>(shell.new_well(Some(chat), Some(id), window, cx))
                })?;
                self.panes.push(Pane::Chat(n))
            }
            _ => return Err("Use a separate window for this view".into()),
        }
        let n = self.panes.len() as f32;
        for fraction in &mut self.shares {
            *fraction *= (n - 1.) / n;
        }
        self.shares.push(1. / n);
        if kind != "browser" {
            self.active = self.panes.len() - 1;
        }
        cx.notify();
        Ok(())
    }
}
impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let handle = window.window_handle();
        let drawer = self.owner.upgrade().and_then(|owner| {
            if owner.read(cx).voice.drawer_frame != Some(handle) {
                return None;
            }
            Some(owner.update(cx, |shell, cx| shell.meta_drawer(window, cx)))
        });
        // (a link's or a passage's menu, right-clicked here)
        let menu = self.owner.upgrade().and_then(|owner| owner.read(cx).row_menu_view(window));
        // (a picture of a chat here, opened large)
        let (viewer, viewer_over) = self.owner.upgrade().map_or((None, None), |owner| owner.update(cx, |shell, cx| (shell.lightbox_view(false, window, cx), shell.lightbox_view(true, window, cx))));
        let mut bar = row().gap(px(12.)).p(px(8.)).child(self.host.clone());
        for (kind, label) in [
            ("terminal", "+ Terminal"),
            ("browser", "+ Browser"),
            ("docker", "+ Docker"),
            ("kubernetes", "+ Kubernetes"),
            ("chat", "+ Chat"),
        ] {
            bar = bar.child(
                div()
                    .id(kind)
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let _ = this.add(kind, w, cx);
                    })),
            );
        }
        match self.panes.get(self.active) {
            Some(Pane::Browser(_)) if !self.interacted => {}
            Some(Pane::Browser(browser)) => {
                bar = row()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(browser.clone()))
                    .child(
                        div()
                            .id("split-browser")
                            .px(px(8.))
                            .cursor_pointer()
                            .child(say("frames.add_terminal", &[]))
                            .on_click(cx.listener(|this, _, w, cx| {
                                let _ = this.add("terminal", w, cx);
                            })),
                    );
            }
            Some(Pane::Terminal(t)) => {
                let terminal = t.clone();
                bar = bar
                    .child(div().flex_1())
                    .child(say("frames.terminal_n", &[("n", (self.active + 1).to_string().into())]))
                    .child(
                        div()
                            .id("new-terminal-tab")
                            .cursor_pointer()
                            .child(say("frames.add_tab", &[]))
                            .on_click(move |_, _, cx| terminal.update(cx, |v, cx| v.tab(None, cx))),
                    );
            }
            Some(Pane::Resources(r)) => {
                bar = bar.child(div().flex_1());
                for &page in client_core::frame::pages(r.read(cx).docker) {
                    let resource = r.clone();
                    bar = bar.child(
                        div()
                            .id(page)
                            .cursor_pointer()
                            .text_color(if page == r.read(cx).page {
                                cx.theme().primary
                            } else {
                                cx.theme().foreground
                            })
                            .child(page)
                            .on_click(move |_, _, cx| {
                                resource.update(cx, |v, cx| v.fetch(page, cx))
                            }),
                    );
                }
            }
            Some(Pane::Chat(_)) | None => {}
        }
        let bar =
            if self.interacted && matches!(self.panes.get(self.active), Some(Pane::Browser(_))) {
                bar.into_any_element()
            } else {
                frontend_gpui::header::Header::new()
                    .fill_title(bar.w_full())
                    .into_any_element()
            };
        let mut panes = if self.vertical { column() } else { div().flex().flex_row().min_w_0() };

        for (index, p) in self.panes.iter().enumerate() {
            if index > 0 {
                let group = gpui::SharedString::from(format!("divider-{index}"));
                let grip = div()
                    .id(("divider", index))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .group(group.clone());
                let grip = if self.vertical {
                    grip.h(px(GUTTER)).w_full().cursor_row_resize()
                } else {
                    grip.w(px(GUTTER)).h_full().cursor_col_resize()
                };
                let accent = cx.theme().primary;
                panes = panes.child(
                    grip.child(
                        divider_rule(self.vertical)
                            .group_hover(group, move |s| s.bg(accent.opacity(0.75))),
                    )
                    .on_drag(Divider(index), |_, _, _, cx| cx.new(|_| DragHandle)),
                );
            }
            let view = match p {
                // (out of sight while a divider's dragged: a native page takes the pointer's moves over it from the
                // window, so a drag across it would stop there)
                Pane::Browser(b) if cx.has_active_drag() && window.is_window_active() => {
                    b.read(cx).visible(false);
                    div().size_full().into_any_element()
                }
                Pane::Browser(b) => div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .children({
                        b.read(cx).visible(true);
                        EmissionView::frame_page(b, false, window, cx)
                    })
                    .into_any_element(),
                Pane::Terminal(t) => t.clone().into_any_element(),
                Pane::Resources(r) => r.clone().into_any_element(),
                Pane::Chat(n) => {
                    let n = *n;
                    self.owner.upgrade().map_or_else(|| div().into_any_element(), |owner| owner.update(cx, |shell, cx| shell.draw_well(n, window, cx)))
                }
            };
            panes = panes.child(
                div()
                    .relative()
                    .flex_1()
                    .flex_grow(self.shares[index])
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .id(("frame-pane", index))
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().list)
                    .capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                        if this.active != index || !this.interacted {
                            this.interacted = true;
                            this.active = index;
                            cx.notify()
                        }
                    }))
                    .child(view),
            );
        }
        super::app_update::counting_use(column())
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            // (a click on GPUI's own: its keys back from a browser pane's native page that had them)
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                frontend_gpui::keys_to_gpui(window);
                let _ = this.owner.update(cx, |shell, cx| shell.press_began(window, cx));
            }))
            .child(Shell::hears_presses_end(self.owner.clone()))
            .track_focus(&self.focus)
            .capture_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, cx| {
                let _ = this.owner.update(cx, |shell, cx| shell.voice_key_up(event, cx));
            }))
            // (what the box, or a view over it, left: the chat's, as in the Baude window)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key != "escape" || event.is_held { return; }
                let frame = Some(window.window_handle().window_id().as_u64());
                let done = this.owner.update(cx, |shell, cx| {
                    let here = window.window_handle();
                    if shell.dialog_up(window, cx) { return false; }
                    if shell.row_menu_open.take_if(|m| m.over(here)).is_some() {
                        return true;
                    }
                    shell.active_frame == frame && !shell.lightbox_over(window) && shell.escape_chat(key.modifiers, window, cx)
                });
                if done.unwrap_or(false) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    let Some(owner) = this.owner.upgrade() else {
                        return;
                    };
                    owner.update(cx, |shell, _| shell.pressed_from = None);
                    let open = owner.read(cx).voice.drawer_frame == Some(handle);
                    // (a picture open over it all: its own Escape first)
                    if key.key == "escape" && (event.is_held || owner.read(cx).lightbox_focus(window).is_some() || owner.update(cx, |shell, cx| shell.dialog_up(window, cx))) {
                        return;
                    }
                    if owner.update(cx, |shell, cx| shell.voice_key_down(event, window, cx)) {
                        return;
                    }
                    if (key.key == "/" && (key.modifiers.control || key.modifiers.platform))
                        || (open && key.key == "escape")
                    {
                        if !open {
                            this.before_meta = window.focused(cx);
                        }
                        owner.update(cx, |shell, cx| {
                            shell.voice.drawer = !open;
                            shell.voice.drawer_frame = (!open).then_some(handle);
                            if !open {
                                shell.meta_refresh(cx);
                                shell
                                    .meta
                                    .input
                                    .update(cx, |input, cx| input.focus(window, cx));
                            }
                            cx.notify();
                        });
                        if open {
                            this.before_meta
                                .take()
                                .unwrap_or_else(|| this.focus.clone())
                                .focus(window, cx);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .child(bar)
            .child(
                panes
                    .id("frame-body")
                    .flex_1()
                    .min_h_0()
                    .mx(px(GUTTER))
                    .mb(px(GUTTER))
                    .on_drag_move(
                        cx.listener(|this, e: &gpui::DragMoveEvent<Divider>, _, cx| {
                            let Some(&Divider(i)) = e.dragged_item().downcast_ref::<Divider>()
                            else {
                                return;
                            };
                            if i == 0 || i >= this.shares.len() {
                                return;
                            }
                            let (p, total) = if this.vertical {
                                (e.event.position.y - e.bounds.origin.y, e.bounds.size.height)
                            } else {
                                (e.event.position.x - e.bounds.origin.x, e.bounds.size.width)
                            };
                            let usable = (f32::from(total)
                                - GUTTER * (this.shares.len() - 1) as f32)
                                .max(1.);
                            let offset = this.shares[..i - 1].iter().sum::<f32>();
                            let pair = this.shares[i - 1] + this.shares[i];
                            let min = (120. / usable).min(pair / 2.);
                            let left = ((f32::from(p) - GUTTER * (i as f32 - 0.5)) / usable
                                - offset)
                                .clamp(min, pair - min);
                            this.shares[i - 1] = left;
                            this.shares[i] = pair - left;
                            cx.notify();
                        }),
                    ),
            )
            .children(drawer)
            .children(viewer)
            .children(menu)
            .children(gpui_kit::Root::render_dialog_layer(window, cx))
            .children(viewer_over)
    }
}
impl Shell {
    pub(super) fn open_frame(
        &mut self,
        kind: &str,
        host: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match kind {
            "chat" => {
                self.on_new_window(&super::main_menu::NewWindow, window, cx);
                return Ok(());
            }
            "quad" => return self.toggle_quad(None, window, cx),
            "browser" | "docker" | "kubernetes" | "terminal" => {}
            _ => return Err(say("frames.unknown_view", &[])),
        }
        let host = host
            .or_else(|| self.host_for_new())
            .or_else(|| self.frame.local.clone())
            .ok_or_else(|| say("frames.choose_host", &[]))?;
        let owner = cx.entity().downgrade();
        let preview_meta = self
            .side
            .scene
            .iter()
            .any(|scene| scene == "voice:frame-meta");
        let kind = kind.to_owned();
        let bounds = Bounds::centered(None, size(px(940.), px(640.)), cx);
        // (a shot's stays off the screen, as the Baude window's does)
        let hidden = frontend_gpui::snapshot::hidden(true);
        cx.spawn(async move |weak, cx| {
            let result = cx
                .open_window(
                    gpui::WindowOptions { show: !hidden, focus: !hidden, ..frontend_gpui::app_window::options(bounds, None) },
                    move |w, cx| {
                        let id = w.window_handle().window_id().as_u64();
                        w.set_window_title(&format!("Baude · {kind} · {host}"));
                        let frame = cx.new(|cx| {
                            let mut frame = Frame {
                                owner,
                                focus: cx.focus_handle(),
                                before_meta: None,
                                host,
                                vertical: false,
                                shares: vec![],
                                panes: vec![],
                                active: 0,
                                interacted: false,
                                chat_wanted: None,
                            };
                            frame.focus.focus(w, cx);
                            let _ = frame.add(&kind, w, cx);
                            let handle = w.window_handle();
                            // (its chats' links open here, as the Baude window's do there)
                            super::md_links::opens_links(handle.window_id(), frame.owner.clone());
                            if let Some(shell) = frame.owner.upgrade() {
                                cx.observe(&shell, move |this, shell, cx| {
                                    // (its chat panes drawn from the Baude window's state: drawn again as it changes)
                                    if this.before_meta.is_some()
                                        || this.panes.iter().any(|p| matches!(p, Pane::Chat(_)))
                                        || shell.read(cx).voice.drawer_frame == Some(handle)
                                    {
                                        cx.notify();
                                    }
                                })
                                .detach();
                            }
                            cx.on_release(move |frame, cx| {
                                super::md_links::window_gone(handle.window_id());
                                let owner = frame.owner.clone();
                                cx.defer(move |cx| {
                                    let _ = owner.update(cx, |shell, cx| {
                                        // (its chat panes let go with it)
                                        for well in shell.wells_in(Some(id)) {
                                            shell.drop_well(well, cx);
                                        }
                                        shell.lightbox_left(Some(id));
                                        if shell.voice.drawer_frame == Some(handle) {
                                            shell.voice.drawer_frame = None;
                                            shell.voice.drawer = false;
                                            cx.notify();
                                        }
                                    });
                                });
                                FRAMES.with_borrow_mut(|fs| fs.retain(|(n, _)| *n != id))
                            })
                            .detach();
                            frame
                        });
                        FRAMES.with_borrow_mut(|fs| fs.push((id, frame.downgrade())));
                        if preview_meta {
                            w.on_next_frame(|window, cx| {
                                window.dispatch_keystroke(
                                    gpui::Keystroke::parse("ctrl-/").unwrap(),
                                    cx,
                                );
                            });
                        }
                        cx.new(|cx| Root::new(frame, w, cx))
                    },
                )
                .await;
            if let Err(e) = result {
                let _ = weak.update(cx, |this, cx| this.toast(e.to_string(), cx));
            }
        })
        .detach();
        Ok(())
    }
    /// ⌘P's kinds: what a new pane shows.
    fn pane_kinds() -> [(&'static str, String); 5] {
        let named = |kind: &'static str, key: &str| (kind, say(key, &[]));
        [
            named("chat", "chats.chat"),
            named("terminal", "multiplex.terminal_menu"),
            named("browser", "bot_browser.title"),
            ("kubernetes", "Kubernetes".to_owned()),
            ("docker", "Docker".to_owned()),
        ]
    }

    /// A key in ⌘P's picker: ↑ ↓ through the kinds, Enter the one picked, its first letter that one, Esc away.
    pub(super) fn pane_picker_key(&mut self, key: &str, modifiers: gpui::Modifiers, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // (⌘W, ⌘Q and the like left to their own: only plain keys are the picker's)
        if modifiers.platform || modifiers.control || modifiers.alt {
            return false;
        }
        let Some(at) = self.pane_picker else { return false };
        let n = Self::pane_kinds().len();
        match key {
            "up" => self.pane_picker = Some((at + n - 1) % n),
            "down" => self.pane_picker = Some((at + 1) % n),
            "enter" => self.pane_pick(at, window, cx),
            "escape" => {
                self.pane_picker = None;
                self.focus_box = true;
            }
            letter if letter.chars().count() == 1 => {
                let Some(i) = Self::pane_kinds().iter().position(|(_, t)| t.to_lowercase().starts_with(letter)) else { return true };
                self.pane_pick(i, window, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The kind at i opened as a pane beside the active one, to its right (Kubernetes and Docker, not panes of the
    /// window, in a frame of their own).
    fn pane_pick(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.pane_picker = None;
        let (kind, _) = Self::pane_kinds()[i];
        // (the box given the cursor again, as the picker goes; not where the new pane has it)
        self.focus_box = !matches!(kind, "terminal" | "browser");
        let done = match kind {
            "kubernetes" | "docker" => self.open_frame(kind, None, window, cx),
            _ => {
                let active = self.quad.as_ref().map_or(PaneId::MAIN, |q| q.active).to_string();
                // (the active pane's chat, else the window's)
                let chat = (kind == "chat").then(|| self.well_chat(self.active_well()).or_else(|| self.chat_named(None).ok())).flatten();
                self.split_pane(&active, kind, "right", chat, true, window, cx)
            }
        };
        if let Err(why) = done {
            self.focus_box = true;
            self.toast(why, cx);
        }
        cx.notify();
    }

    /// ⌘P's picker: the kinds, the one picked lit, each its first letter's.
    pub(super) fn pane_picker_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let at = self.pane_picker.unwrap_or(0);
        let theme = cx.theme().clone();
        let mut menu = column().p(px(6.)).gap(px(2.)).w(px(220.)).rounded_lg().bg(theme.popover).shadow_lg();
        for (i, (_, title)) in Self::pane_kinds().iter().enumerate() {
            menu = menu.child(
                div()
                    .id(("pane-kind", i))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(i == at, |el| el.bg(theme.foreground.opacity(0.1)))
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(title.clone())
                    .on_click(cx.listener(move |this, _, window, cx| this.pane_pick(i, window, cx))),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(menu.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.pane_picker = None;
                this.focus_box = true;
                cx.notify()
            })))
            .into_any_element()
    }

    pub(super) fn frame_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut menu = column()
            .p(px(12.))
            .gap(px(5.))
            .w(px(250.))
            .rounded_lg()
            .bg(cx.theme().popover)
            .child(say("frames.new_frame", &[]));
        for (kind, title) in [
            ("chat", "Baude".to_owned()),
            ("quad", say("frames.quad", &[])),
            // (another chat beside this one, in a pane of its own: the window's own chat to start with, its title
            // picking another)
            ("split-chat", say("chats.chat", &[])),
            ("terminal", "Multiplex".to_owned()),
            ("browser", "Emission".to_owned()),
            ("kubernetes", "Kubernetes".to_owned()),
            ("docker", "Docker".to_owned()),
        ] {
            let color = cx.theme().primary.opacity(0.13);
            menu = menu.child(
                div()
                    .id(kind)
                    .p(px(7.))
                    .hover(move |s| s.bg(color))
                    .cursor_pointer()
                    .child(title)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.pick_frame = false;
                        if kind == "split-chat" {
                            let done = this.chat_named(None).and_then(|chat| this.split_pane("chat", "chat", "right", Some(chat), true, w, cx));
                            if let Err(e) = done {
                                this.toast(e, cx)
                            }
                        } else if let Err(e) = this.open_frame(kind, None, w, cx) {
                            this.toast(e, cx)
                        }
                        cx.notify()
                    })),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.3))
            .child(menu.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.pick_frame = false;
                cx.notify()
            })))
            .into_any_element()
    }
}

pub(super) fn command(
    owner: WeakEntity<Shell>,
    args: &Value,
    cx: &mut gpui::App,
) -> Result<String, String> {
    let action = args["action"].as_str().ok_or("Missing action")?;
    let view = args["view"].as_str().unwrap_or("chat");
    let main = owner.upgrade().map(|s| s.read(cx).window.window_id().as_u64());
    if action == "list" {
        let mut rows = vec![];
        for h in cx.windows() {
            if let Ok(title) = h.update(cx, |_, w, _| w.window_title()) {
                let mut row = serde_json::json!({"id":h.window_id().as_u64(),"title":title});
                // (a Baude window's panes: what split and close act on)
                if Some(h.window_id().as_u64()) == main
                    && let Some(shell) = owner.upgrade()
                {
                    row["panes"] = Value::Array(shell.read(cx).pane_rows(cx));
                }
                rows.push(row);
            }
        }
        return Ok(Value::Array(rows).to_string());
    }
    // (split or close with a pane, or with no id: this Baude window's panes)
    if action == "split" && args["view"].as_str().is_none() {
        return Err("Say what the new pane shows: view terminal, browser, kubernetes, docker or chat".into());
    }
    // (a chat pane: the chat named (its id or title), else the window's own)
    let chat = match (action, view) {
        ("split", "chat") => Some(owner.upgrade().ok_or("Window closed")?.read(cx).chat_named(args["chat"].as_str())?),
        _ => None,
    };
    let on_main = matches!(action, "split" | "close")
        && (args.get("pane").is_some() || args["id"].as_u64().is_none() || args["id"].as_u64() == main);
    if on_main {
        let shell = owner.upgrade().ok_or("Window closed")?;
        let h = shell.read(cx).window;
        if action == "close" && args["pane"].as_str().is_none() {
            return Err("Say which pane to close (pane: terminal-1, browser-1, chat-1…; list gives them)".into());
        }
        let pane = args["pane"].as_str().unwrap_or("chat").to_owned();
        return h
            .update(cx, |_, w, cx| -> Result<String, String> {
                owner
                    .update(cx, |s, cx| match action {
                        // (side: left, right, above, below; else direction's, as older callers give it)
                        "split" => {
                            let side = args["side"].as_str().unwrap_or(if args["direction"] == "vertical" { "below" } else { "right" });
                            s.split_pane(&pane, view, side, chat.clone(), false, w, cx)
                        }
                        _ => s.close_pane(&pane, cx),
                    })
                    .map_err(|e| e.to_string())??;
                Ok(format!("{action} done: {}", Value::Array(owner.upgrade().map(|s| s.read(cx).pane_rows(cx)).unwrap_or_default())))
            })
            .map_err(|e| e.to_string())?;
    }
    let h = if action == "open" {
        owner.upgrade().ok_or("Window closed")?.read(cx).window
    } else {
        let id = args["id"].as_u64().ok_or("Specify a frame id from list")?;
        cx.windows()
            .into_iter()
            .find(|h| h.window_id().as_u64() == id)
            .ok_or("No such window")?
    };
    h.update(cx, |_, w, cx| -> Result<String, String> {
        match action {
            "open" => owner
                .update(cx, |s, cx| s.open_frame(view, None, w, cx))
                .map_err(|e| e.to_string())??,
            "focus" => w.activate_window(),
            "minimize" => w.minimize_window(),
            "maximize" | "restore" => {
                if w.is_maximized() != (action == "maximize") {
                    w.zoom_window()
                }
                w.activate_window()
            }
            "resize" => {
                let dimension = |k: &str| {
                    args[k]
                        .as_u64()
                        .filter(|n| (240..=8192).contains(n))
                        .map(|n| px(n as f32))
                        .ok_or("Specify width and height in 240..8192")
                };
                w.resize(size(dimension("width")?, dimension("height")?));
            }
            "split" => {
                let f = FRAMES
                    .with_borrow(|fs| {
                        fs.iter()
                            .find(|(id, _)| *id == h.window_id().as_u64())
                            .map(|(_, f)| f.clone())
                    })
                    .ok_or("Choose a content frame")?;
                f.update(cx, |f, cx| {
                    f.chat_wanted = chat.clone();
                    f.add(view, w, cx)?;
                    f.vertical = args["direction"] == "vertical";
                    Ok::<_, String>(())
                })
                .map_err(|e| e.to_string())??;
            }
            _ => return Err("Unknown action".into()),
        }
        Ok(format!("{action} requested"))
    })
    .map_err(|e| e.to_string())?
}

/// The window's main area in panes (client_core::panes): how they're laid out, and what's in those that aren't chats
/// (a chat's is its well: wells.rs).
pub(super) struct Quad {
    /// The pane with the keys.
    pub active: PaneId,
    tree: Node,
    browsers: BTreeMap<u32, Browser>,
    terminals: BTreeMap<u32, (Entity<TermView>, gpui::Subscription)>,
    pub(super) agents: BTreeMap<u32, super::agent_pane::AgentPane>,
    /// The gap the pointer's over.
    hovered: Option<Grip>,
    /// The panes' room as last drawn (its width and height), and its top left in the window (an Alt drag's place in it).
    size: std::rc::Rc<std::cell::Cell<(i32, i32)>>,
    origin: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
    /// The pane held with Alt and dragged, and where it'd go: onto another's middle (swap) or its side.
    alt_drag: Option<PaneId>,
    drop_hint: Option<(PaneId, Option<Side>)>,
    /// The layout as the gap being dragged last left it: laid out otherwise meanwhile, the drag's over.
    gap_drag: Option<Node>,
    /// The terminal that had the window's focus as last drawn.
    typed_in: Option<PaneId>,
    /// The bars at the window's sides were put away for these panes.
    bars: bool,
    /// Each pane's place as last laid out.
    rects: Vec<(PaneId, [i32; 4])>,
    preview: bool,
    started: std::time::Instant,
}

/// A restart's panes being put back: its layout (those back by their ids), since when, and the layout as they were last
/// put in it.
pub(super) struct Restoring {
    spec: LayoutSpec,
    since: std::time::Instant,
    placed: Option<Node>,
}

impl Restoring {
    pub fn new(spec: LayoutSpec) -> Self {
        Restoring { spec, since: std::time::Instant::now(), placed: None }
    }

    /// Whether those that could come at once have, and the keys are where they were.
    pub fn begun(&self) -> bool {
        self.placed.is_some()
    }

    /// Its layout with only the window's own chat and those not back yet that ready allows.
    fn late(&self, ready: &impl Fn(&PaneSpec) -> bool) -> Option<LayoutSpec> {
        self.spec.keeping(&|p| p.pane == Some(PaneId::MAIN) || p.pane.is_none() && ready(p))
    }
}

/// What a browser pane shows: this machine's Emission, its page drawn here, or another host's, streamed.
enum Browser {
    /// (its profile's number, the lowest free as it opened: the same pages again for the next one)
    Here(Entity<EmissionView>, u32, #[allow(dead_code)] gpui::Subscription),
    There(Entity<BrowserPane>, String),
}

/// A gap being dragged: which, and the layout as the drag began.
#[derive(Clone)]
struct GapDrag(Grip, std::rc::Rc<Node>);

impl Quad {
    fn alone() -> Self {
        Quad {
            active: PaneId::MAIN,
            tree: Node::Pane(PaneId::MAIN),
            browsers: BTreeMap::new(),
            terminals: BTreeMap::new(),
            agents: BTreeMap::new(),
            hovered: None,
            size: Default::default(),
            origin: Default::default(),
            alt_drag: None,
            drop_hint: None,
            gap_drag: None,
            typed_in: None,
            bars: false,
            rects: Vec::new(),
            preview: false,
            started: std::time::Instant::now(),
        }
    }

    /// The panes' room: as last drawn, or the whole window before that.
    fn room(&self, window: &Window) -> (i32, i32) {
        match self.size.get() {
            (w, h) if w > 0 && h > 0 => (w, h),
            _ => {
                let size = window.viewport_size();
                ((f32::from(size.width) - 2. * GUTTER) as i32, (f32::from(size.height) - frontend_gpui::header::HEIGHT - 2. * GUTTER) as i32)
            }
        }
    }

    /// How wide a chat's pane is (the window's own, for a chat that isn't in one).
    pub fn chat_width(&self, well: client_core::wells::WellId, window: &Window) -> f32 {
        let (w, h) = self.room(window);
        let panes = self.tree.layout(w, h, GUTTER as i32).0;
        let of = |id| panes.iter().find(|(p, _)| *p == id).map(|(_, r)| r[2] as f32);
        of(PaneId::Chat(well)).or_else(|| of(PaneId::MAIN)).unwrap_or(w as f32)
    }
}

impl Shell {
    /// Chat, browser and two terminals, two by two, the bars at the window's sides put away for them; again: the chat
    /// alone, the bars back.
    pub(super) fn toggle_quad(&mut self, scene: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if self.quad.is_some() {
            self.panes_end(cx);
            return Ok(());
        }
        let mut quad = Quad::alone();
        quad.preview = scene == Some("quad-activity");
        self.quad = Some(quad);
        let mut open = |kind| {
            let url = scene.map(|_| "https://openai.com/".to_owned());
            self.pane_open(kind, None, url, false, window, cx)
        };
        let opened = open(Kind::Browser).and_then(|b| Ok([PaneId::MAIN, b, open(Kind::Terminal)?, open(Kind::Terminal)?]));
        let panes = match opened {
            Ok(panes) => panes,
            Err(why) => {
                self.panes_end(cx);
                return Err(why);
            }
        };
        let bars = self.sidebar || self.view.side_panel_open;
        if let Some(q) = self.quad.as_mut() {
            q.tree = Node::quad(panes);
            q.active = match scene {
                Some("quad-browser") => panes[1],
                Some("quad-terminal") => panes[2],
                _ => PaneId::MAIN,
            };
            q.bars = bars;
        }
        if bars {
            // (maximised before and a bar opened since: from how it is now)
            self.side.frame.maximised = None;
            self.toggle_maximised(cx);
        }
        cx.notify();
        Ok(())
    }

    /// The chat alone in the main area again: the other panes' chats let go of, their terminals stopped, the bars put
    /// away for them back (unless one's been opened since: they're left as they are).
    fn panes_end(&mut self, cx: &mut Context<Self>) {
        let Some(q) = self.quad.take() else { return };
        for (term, _) in q.terminals.into_values() {
            Self::stop_terminals(&term, cx);
        }
        if q.bars && self.side.frame.maximised.is_some() {
            if self.sidebar || self.view.side_panel_open {
                self.side.frame.maximised = None;
            } else {
                self.toggle_maximised(cx);
            }
        }
        for well in self.wells_in(None) {
            self.drop_well(well, cx);
        }
        cx.notify();
    }

    /// A host by its name (none: this machine's).
    fn pane_host(&self, name: Option<&str>) -> Result<String, String> {
        let Some(name) = name else {
            return self.frame.local.clone().or_else(|| self.host_for_new()).ok_or_else(|| "Choose a connected host first".into());
        };
        let hosts = self.pane_hosts();
        // (by the name a pane's said with, or the key the app knows it by: this machine's is "local")
        match hosts.iter().find(|(key, n)| n.eq_ignore_ascii_case(name) || key.eq_ignore_ascii_case(name)) {
            Some((key, _)) => Ok(key.clone()),
            None => Err(format!("No host {name:?} is reached now: they're {}.", hosts.iter().map(|h| h.1.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }

    /// The hosts a pane can be on: key and name, this machine first.
    fn pane_hosts(&self) -> Vec<(String, String)> {
        let reached = self.network.read(|app| client_core::host_filter::host_list(app, client_core::host_filter::Listed::Reached));
        reached.into_iter().filter(|h| h.alive).map(|h| (h.remote.clone(), self.res_host_name(&h.remote))).collect()
    }

    /// A browser or a terminal opened on a host (by key; none: this machine), not laid out yet: its pane's id.
    /// keys: a terminal given the keyboard.
    #[allow(clippy::too_many_arguments)]
    fn pane_open(&mut self, kind: Kind, host: Option<String>, url: Option<String>, keys: bool, window: &mut Window, cx: &mut Context<Self>) -> Result<PaneId, String> {
        let here = self.pane_host(None);
        let host = host.map_or_else(|| here.clone(), Ok)?;
        let quad = self.quad.as_ref().ok_or("No panes here")?;
        match kind {
            Kind::Chat | Kind::Subagent => Err("Say which chat or subagent the pane shows".into()),
            Kind::Browser => {
                let slot = panes::free(quad.browsers.values().filter_map(|b| match b {
                    Browser::Here(_, slot, _) => Some(*slot),
                    Browser::There(..) => None,
                }));
                let n = self.next_pane();
                let browser = if here.as_ref() == Ok(&host) {
                    let profile = match (&url, slot) {
                        (Some(_), 1) => "GPUI frame preview".to_owned(),
                        _ => format!("Frame {} · {slot}", window.window_handle().window_id().as_u64()),
                    };
                    // (another Baude's window has that one: a profile of its own)
                    let mut view = EmissionView::hosted(profile.clone(), url.clone(), window, cx);
                    for more in 2..=9 {
                        if view.is_ok() {
                            break;
                        }
                        view = EmissionView::hosted(format!("{profile} · {more}"), url.clone(), window, cx);
                    }
                    let view = view?;
                    let picked = cx.subscribe(&view, move |this, _, _: &Selected, cx| this.pane_active(PaneId::Browser(n), cx));
                    Browser::Here(view, slot, picked)
                } else {
                    let (network, handle) = (self.network.clone(), self.runtime.handle().clone());
                    let metrics = Metrics::of(&self.package);
                    let (skin, key) = (self.skin.clone(), host.clone());
                    let view = cx.new(|cx| {
                        let mut pane = BrowserPane::new(network, handle, true, metrics, window, cx);
                        pane.skin = Some(skin);
                        pane.pane.show_profile(client_core::side_panel::browser::ProfileTarget::Default(key));
                        pane.pane.set_shown(true);
                        pane.tick(cx);
                        pane
                    });
                    Browser::There(view, host)
                };
                self.quad.as_mut().ok_or("No panes here")?.browsers.insert(n, browser);
                Ok(PaneId::Browser(n))
            }
            Kind::Terminal => {
                let n = self.next_pane();
                let runs = self.terminal_runs();
                let term = cx.new(|cx| {
                    let mut term = TermView::new(runs, "baude", cx);
                    term.embedded = true;
                    term.quiet = !keys;
                    term
                });
                let told = cx.subscribe(&term, move |this, term, event: &TermViewEvent, cx| match event {
                    // (its last tab closed: its pane with it)
                    TermViewEvent::Changed if term.read(cx).pane.read(cx).terms.is_empty() => {
                        let _ = this.close_pane(&PaneId::Terminal(n).to_string(), cx);
                    }
                    TermViewEvent::Changed => cx.notify(),
                    TermViewEvent::Failed(why) => this.toast(why.clone(), cx),
                });
                self.quad.as_mut().ok_or("No panes here")?.terminals.insert(n, (term.clone(), told));
                // (opened once it's listened to: why it can't start is said)
                term.update(cx, |term, cx| term.open(Some(host), window.window_handle(), cx));
                Ok(PaneId::Terminal(n))
            }
        }
    }

    /// A new browser's, terminal's or subagent's number: never one a closed pane had, which Meta may still name.
    pub(super) fn next_pane(&mut self) -> u32 {
        self.panes_made += 1;
        self.panes_made
    }

    /// A terminal pane's programs stopped, Bots reaching them no more.
    fn stop_terminals(term: &Entity<TermView>, cx: &mut Context<Self>) {
        let pane = term.read(cx).pane.clone();
        pane.update(cx, |p, cx| p.close_all(cx));
    }

    /// What's in a pane let go of (its place in the layout is the caller's): a chat's turn goes on, a terminal's
    /// programs are stopped.
    fn pane_drop(&mut self, id: PaneId, cx: &mut Context<Self>) {
        match (id, self.quad.as_mut()) {
            (PaneId::Chat(n), _) => self.drop_well(n, cx),
            (PaneId::Browser(n), Some(q)) => drop(q.browsers.remove(&n)),
            (PaneId::Subagent(n), Some(q)) => drop(q.agents.remove(&n)),
            (PaneId::Terminal(n), Some(q)) => {
                if let Some((term, _)) = q.terminals.remove(&n) {
                    Self::stop_terminals(&term, cx);
                }
            }
            _ => {}
        }
    }

    /// The pane with the keys.
    pub(super) fn pane_active(&mut self, id: PaneId, cx: &mut Context<Self>) {
        if let Some(q) = self.quad.as_mut().filter(|q| q.active != id && q.tree.has(id)) {
            q.active = id;
            cx.notify();
        }
    }

    /// The layout changed: a pane that's still there has the keys, the chat alone is the window as it was.
    fn panes_changed(&mut self, cx: &mut Context<Self>) {
        let Some(q) = self.quad.as_mut() else { return };
        q.hovered = None;
        if !q.tree.has(q.active) {
            q.active = Some(PaneId::Chat(self.well_ids.active())).filter(|id| q.tree.has(*id)).unwrap_or(PaneId::MAIN);
            // (the keys were in the pane that's gone: the chat's box has them, unless Meta's is being typed in)
            self.focus_box |= !self.voice.drawer;
        }
        if q.tree == Node::Pane(PaneId::MAIN) {
            self.panes_end(cx);
        }
        cx.notify();
    }

    // ---- Meta's: the panes listed, split and closed (frame), and laid out (layout, set_layout)

    /// A pane as Meta reads it.
    fn pane_said(&self, id: PaneId, cx: &gpui::App) -> PaneSpec {
        let (title, host) = self.pane_title(id, cx);
        let agent = match id {
            PaneId::Subagent(n) => self.quad.as_ref().and_then(|q| q.agents.get(&n)),
            _ => None,
        };
        let chat = match id {
            PaneId::Chat(n) => self.well_chat(n).map(|c| c.id).filter(|c| !c.is_empty()),
            _ => agent.map(|a| a.chat.id.clone()),
        };
        // (a subagent's is said: chats on two hosts may have one id)
        let host = host.filter(|_| !matches!(id, PaneId::Chat(_)));
        PaneSpec { pane: Some(id), kind: Some(id.kind()), host, chat, subagent: agent.map(|a| a.call.clone()), title: Some(title), focused: false }
    }

    /// The chat a subagent's pane says it's in: on the host it names, else on this machine if it has that chat, else
    /// wherever it is.
    fn subagent_chat(&self, pane: &PaneSpec) -> Result<client_core::state::HostItem, String> {
        let chat = pane.chat.as_deref().unwrap_or_default();
        let on: Vec<String> = self
            .network
            .read(|app| app.hosts.remotes.iter().filter(|(_, h)| h.chats.iter().any(|c| c.id == chat)).map(|(key, _)| key.clone()).collect());
        let host = match &pane.host {
            Some(name) => on.iter().find(|key| key.eq_ignore_ascii_case(name) || self.res_host_name(key).eq_ignore_ascii_case(name)),
            None => on.iter().find(|key| Some(*key) == self.frame.local.as_ref()),
        };
        match (host, &pane.host) {
            (Some(host), _) => Ok(client_core::state::HostItem { host: host.clone(), id: chat.to_owned() }),
            (None, None) => self.chat_named(Some(chat)),
            (None, Some(name)) => Err(format!("{name} has no chat {chat}.")),
        }
    }

    /// A pane's title (a chat's name, a page's title), and its host's name.
    fn pane_title(&self, id: PaneId, cx: &gpui::App) -> (String, Option<String>) {
        let q = self.quad.as_ref();
        match id {
            PaneId::Chat(n) => {
                let chat = self.well_chat(n);
                let title = chat.as_ref().and_then(|c| self.network.read(|app| app.session(c).map(client_core::desktop::chat_title)));
                let chat_id = chat.as_ref().is_some_and(|c| !c.id.is_empty());
                let host = chat.filter(|c| !c.host.is_empty()).map(|c| self.res_host_name(&c.host));
                let none = if chat_id { "common.untitled" } else { "sidebar.new_session" };
                (title.filter(|t| !t.is_empty()).unwrap_or_else(|| say(none, &[])), host)
            }
            PaneId::Browser(n) => {
                let (page, key): (Option<String>, Option<String>) = match q.and_then(|q| q.browsers.get(&n)) {
                    Some(Browser::Here(view, ..)) => (view.read(cx).page_title(), self.frame.local.clone()),
                    Some(Browser::There(view, host)) => {
                        let title = view.read(cx).pane.selected().map(|t| t.title.clone()).filter(|t| !t.is_empty());
                        (title, Some(host.clone()))
                    }
                    None => (None, None),
                };
                (page.unwrap_or_else(|| say("bot_browser.title", &[])), key.map(|k| self.res_host_name(&k)))
            }
            PaneId::Terminal(n) => {
                let host = q
                    .and_then(|q| q.terminals.get(&n))
                    .and_then(|(t, _)| t.read(cx).pane.read(cx).current().map(|t| t.read(cx).host_label()));
                (say("multiplex.terminal_menu", &[]), host)
            }
            PaneId::Subagent(n) => {
                let host = q.and_then(|q| q.agents.get(&n)).map(|a| self.res_host_name(&a.chat.host));
                (self.agent_pane_said(n).map(|(_, title, _)| title).unwrap_or_default(), host)
            }
        }
    }

    /// The panes as they're laid out now, as layout says them and set_layout takes them.
    pub(super) fn pane_layout(&self, cx: &gpui::App) -> LayoutSpec {
        let alone = Node::Pane(PaneId::MAIN);
        self.quad.as_ref().map_or(&alone, |q| &q.tree).spec(&|id| self.pane_said(id, cx))
    }

    /// The pane with the keys, and the hosts' names a pane can be on: layout's rest.
    pub(super) fn pane_state(&self) -> (PaneId, Vec<String>) {
        (self.quad.as_ref().map_or(PaneId::MAIN, |q| q.active), self.pane_hosts().into_iter().map(|h| h.1).collect())
    }

    /// The panes laid out as spec says: those it names kept as they are, the rest closed, new ones opened. The layout
    /// before, and as it is now. Nothing's changed when it can't be.
    pub(super) fn set_pane_layout(&mut self, spec: &LayoutSpec, window: &mut Window, cx: &mut Context<Self>) -> Result<(LayoutSpec, LayoutSpec), String> {
        let before = self.pane_layout(cx);
        self.lay_out(spec, window, cx)?;
        Ok((before, self.pane_layout(cx)))
    }

    /// set_pane_layout's laying out: each of spec's panes' ids, in its order.
    fn lay_out(&mut self, spec: &LayoutSpec, window: &mut Window, cx: &mut Context<Self>) -> Result<Vec<PaneId>, String> {
        let old = self.quad.as_ref().map_or_else(|| vec![PaneId::MAIN], |q| q.tree.panes());
        spec.check(&old)?;
        // (every new pane's host and chat found before any's opened)
        let mut chats = Vec::new();
        for p in spec.panes().into_iter().filter(|p| p.pane.is_none_or(|id| !old.contains(&id))) {
            match p.kind {
                Some(Kind::Chat) => chats.push(p.chat.as_deref().map(|c| self.chat_named(Some(c))).transpose()?),
                Some(Kind::Subagent) => chats.push(Some(self.subagent_chat(p)?)),
                _ => drop(self.pane_host(p.host.as_deref())?),
            }
        }
        let mut chats = chats.into_iter();
        self.quad.get_or_insert_with(Quad::alone);
        let (mut made, mut ids) = (Vec::new(), Vec::new());
        let built = spec.built(&mut |p: &PaneSpec| {
            if let Some(id) = p.pane.filter(|id| old.contains(id)) {
                ids.push(id);
                return Ok(id);
            }
            let id = match p.kind {
                Some(Kind::Chat) => PaneId::Chat(self.new_well(chats.next().flatten(), None, window, cx)),
                Some(Kind::Subagent) => {
                    let (chat, call) = chats.next().flatten().zip(p.subagent.clone()).ok_or("Say which subagent the pane shows")?;
                    self.agent_pane_open(chat, call, cx)?
                }
                kind => {
                    let host = self.pane_host(p.host.as_deref())?;
                    self.pane_open(kind.unwrap_or(Kind::Terminal), Some(host), None, false, window, cx)?
                }
            };
            made.push(id);
            ids.push(id);
            Ok::<_, String>(id)
        });
        let tree = match built {
            Ok(tree) => tree,
            Err(why) => {
                for id in made {
                    self.pane_drop(id, cx);
                }
                self.panes_changed(cx);
                return Err(why);
            }
        };
        for id in old.into_iter().filter(|id| !tree.has(*id)) {
            self.pane_drop(id, cx);
        }
        if let Some(q) = self.quad.as_mut() {
            q.tree = tree;
        }
        self.panes_changed(cx);
        Ok(ids)
    }

    /// This window's panes as the frame tool lists them: id, what it shows, its title, current.
    pub(super) fn pane_rows(&self, cx: &gpui::App) -> Vec<Value> {
        let active = self.quad.as_ref().map_or(PaneId::MAIN, |q| q.active);
        let panes = self.quad.as_ref().map_or_else(|| vec![PaneId::MAIN], |q| q.tree.panes());
        panes
            .into_iter()
            .map(|id| serde_json::json!({"id": id.to_string(), "what": id.kind(), "title": self.pane_title(id, cx).0, "current": id == active}))
            .collect()
    }

    /// An open pane by its id.
    fn pane_named(&self, id: &str) -> Result<PaneId, String> {
        let open = self.quad.as_ref().map_or_else(|| vec![PaneId::MAIN], |q| q.tree.panes());
        let id: PaneId = id.parse()?;
        if open.contains(&id) {
            return Ok(id);
        }
        Err(format!("No pane {id}: they're {}.", open.iter().map(PaneId::to_string).collect::<Vec<_>>().join(", ")))
    }

    /// A terminal, a browser or a chat (chat: which) in a pane beside another, on side (left, right, above, below).
    /// keys: the new pane has them (not one Meta opened: the user may be typing).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn split_pane(&mut self, pane: &str, view: &str, side: &str, chat: Option<client_core::state::HostItem>, keys: bool, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let base = self.pane_named(pane)?;
        let side = Side::parse(side).ok_or("side: left, right, above or below")?;
        if self.quad.as_ref().is_some_and(|q| q.tree.panes().len() >= panes::MOST) {
            return Err(format!("A window holds {} panes at most: close one first", panes::MOST));
        }
        self.quad.get_or_insert_with(Quad::alone);
        let opened = match view {
            "terminal" => self.pane_open(Kind::Terminal, None, None, keys, window, cx),
            "browser" => self.pane_open(Kind::Browser, None, None, keys, window, cx),
            "chat" => chat.ok_or_else(|| "Say which chat the pane shows".to_owned()).map(|c| PaneId::Chat(self.new_well(Some(c), None, window, cx))),
            _ => Err("A pane splits with a terminal, a browser or a chat".into()),
        };
        if let (Ok(new), Some(q)) = (&opened, self.quad.as_mut()) {
            q.tree = q.tree.clone().beside(base, *new, side);
        }
        // (a chat's with the keys is the window's chat)
        match opened {
            _ if !keys => {}
            Ok(PaneId::Chat(n)) => self.activate_well(n, true, window, cx),
            Ok(new) => self.pane_active(new, cx),
            Err(_) => {}
        }
        self.panes_changed(cx);
        opened.map(|_| ())
    }

    /// A subagent in a pane beside another, given the keys.
    pub(super) fn agent_beside(&mut self, chat: client_core::state::HostItem, call: String, base: PaneId, side: Side, cx: &mut Context<Self>) -> Result<PaneId, String> {
        // (a chat in a window of its own isn't among these panes)
        let base = self.pane_named(&base.to_string()).unwrap_or(PaneId::MAIN);
        if self.quad.as_ref().is_some_and(|q| q.tree.panes().len() >= panes::MOST) {
            return Err(say("tiles.full", &[("n", (panes::MOST as i64).into())]));
        }
        self.quad.get_or_insert_with(Quad::alone);
        let new = self.agent_pane_open(chat, call, cx)?;
        if let Some(q) = self.quad.as_mut() {
            q.tree = q.tree.clone().beside(base, new, side);
        }
        self.pane_active(new, cx);
        self.panes_changed(cx);
        Ok(new)
    }

    /// A pane closed: those beside it take its room. The window's own chat stays.
    pub(super) fn close_pane(&mut self, pane: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let id = self.pane_named(pane)?;
        if id == PaneId::MAIN {
            return Err("The window's own chat stays: close the others".into());
        }
        if let Some(q) = self.quad.as_mut()
            && let Some(rest) = q.tree.clone().without(id)
        {
            q.tree = rest;
        }
        self.pane_drop(id, cx);
        self.panes_changed(cx);
        Ok(())
    }

    // ---- a restart's

    /// The layout as a restart keeps it (none: the chat alone): each pane by what it shows, the one with the keys said;
    /// with those of the last restart's still to come.
    pub(super) fn kept_layout(&self, cx: &gpui::App) -> Option<LayoutSpec> {
        let alone = Node::Pane(PaneId::MAIN);
        let (tree, active) = self.quad.as_ref().map_or((&alone, PaneId::MAIN), |q| (&q.tree, q.active));
        let now = tree.spec(&|id| PaneSpec {
            pane: (id == PaneId::MAIN).then_some(id),
            focused: id == active,
            title: None,
            // (a terminal's or browser's on this machine: said by none, whatever it's called then)
            host: self.pane_said(id, cx).host.filter(|h| Some(h) != self.frame.local.as_ref().map(|k| self.res_host_name(k)).as_ref()),
            ..self.pane_said(id, cx)
        });
        match &self.restoring {
            Some(r) => r.late(&|_| true).map(|late| late.around(&now)),
            None => self.quad.is_some().then_some(now),
        }
    }

    /// The panes a restart kept: those whose chats are listed and hosts reached put back once all are, or after a few
    /// seconds without the others, which are put in as they come (given up on after a minute). What's been opened
    /// meanwhile stays.
    pub(super) fn restore_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const SOON: std::time::Duration = std::time::Duration::from_secs(5);
        const LAST: std::time::Duration = std::time::Duration::from_secs(60);
        let Some(mut r) = self.restoring.take() else { return };
        let there = |p: &PaneSpec| match (p.kind, &p.chat, &p.host) {
            (Some(Kind::Subagent), ..) => self.subagent_chat(p).is_ok(),
            (Some(Kind::Chat), Some(chat), _) => self.chat_named(Some(chat)).is_ok(),
            (Some(Kind::Chat), None, _) => true,
            (_, _, Some(host)) => self.pane_host(Some(host)).is_ok(),
            _ => self.frame.local.is_some(),
        };
        let waited = r.since.elapsed();
        let (ready, more) = {
            let left: Vec<bool> = r.spec.panes().into_iter().filter(|p| p.pane.is_none()).map(there).collect();
            (left.contains(&true), left.contains(&false))
        };
        if !ready || more && waited < SOON {
            if more && waited < LAST {
                self.restoring = Some(r);
            }
            return;
        }
        let now = self.quad.as_ref().map_or(Node::Pane(PaneId::MAIN), |q| q.tree.clone());
        // (as it was where nothing's been moved or opened meanwhile; else the rest around what's there now)
        let spec = if r.placed.as_ref().unwrap_or(&Node::Pane(PaneId::MAIN)) == &now {
            r.spec.keeping(&|p| p.pane.is_some() || there(p))
        } else {
            r.late(&there).map(|late| late.around(&now.spec(&|id| PaneSpec { pane: Some(id), ..Default::default() })))
        };
        let Some(spec) = spec.map(|s| s.at_most(panes::MOST)) else { return };
        let there: Vec<bool> = r.spec.panes().into_iter().map(there).collect();
        let first = r.placed.is_none();
        match self.lay_out(&spec, window, cx) {
            Ok(ids) => {
                let laid = spec.panes();
                let mut new = laid.iter().zip(&ids).filter(|(p, _)| p.pane.is_none()).map(|(p, id)| (p.focused, *id));
                let mut keys = None;
                let mut at = 0;
                let _ = r.spec.each(&mut |p| {
                    if p.pane.is_none() && there[at] {
                        if let Some((focused, id)) = new.next() {
                            p.pane = Some(id);
                            keys = keys.or(focused.then_some(id));
                        }
                    }
                    at += 1;
                    Ok::<_, ()>(())
                });
                // (one that comes late doesn't take them from where the user is by then)
                if let Some(id) = keys.filter(|_| first && now == Node::Pane(PaneId::MAIN)) {
                    match id {
                        PaneId::Chat(n) => self.activate_well(n, true, window, cx),
                        PaneId::Terminal(n) => {
                            if let Some((term, _)) = self.quad.as_ref().and_then(|q| q.terminals.get(&n)) {
                                term.read(cx).pane.clone().update(cx, |p, cx| p.focus_current(cx));
                            }
                        }
                        PaneId::Subagent(n) => self.agent_pane_focus(n, window, cx),
                        PaneId::Browser(_) => {}
                    }
                    self.pane_active(id, cx);
                }
                if more && waited < LAST {
                    r.placed = self.quad.as_ref().map(|q| q.tree.clone());
                    self.restoring = Some(r);
                }
            }
            Err(why) => eprintln!("the panes before the restart couldn't be put back: {why}"),
        }
    }

    // ---- dragging

    /// An Alt drag over the panes: the one under the pointer and where on it (its middle: swap; else its nearest edge).
    fn alt_drag_moved(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let Some(q) = self.quad.as_mut() else { return };
        let Some(dragged) = q.alt_drag else { return };
        let (ox, oy) = q.origin.get();
        let (x, y) = (f32::from(at.x) - ox, f32::from(at.y) - oy);
        let hint = q.rects.iter().find_map(|(t, [rx, ry, rw, rh])| {
            let (rx, ry, rw, rh) = (*rx as f32, *ry as f32, *rw as f32, *rh as f32);
            if *t == dragged || x < rx || y < ry || x > rx + rw || y > ry + rh {
                return None;
            }
            let (fx, fy) = ((x - rx) / rw, (y - ry) / rh);
            if (0.25..0.75).contains(&fx) && (0.25..0.75).contains(&fy) {
                return Some((*t, None));
            }
            let edges = [(fx, Side::Left), (1. - fx, Side::Right), (fy, Side::Above), (1. - fy, Side::Below)];
            let nearest = edges.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, s)| s);
            Some((*t, nearest))
        });
        if q.drop_hint != hint {
            q.drop_hint = hint;
            cx.notify();
        }
    }

    /// An Alt drag let go: swapped with the pane it's on, or moved to its side.
    fn alt_drag_dropped(&mut self, cx: &mut Context<Self>) {
        let Some(q) = self.quad.as_mut() else { return };
        let (Some(dragged), hint) = (q.alt_drag.take(), q.drop_hint.take()) else { return };
        cx.notify();
        let Some((target, side)) = hint else { return };
        match side {
            None => q.tree.swap(dragged, target),
            Some(side) => q.tree = q.tree.clone().moved(dragged, target, side),
        }
        q.active = dragged;
    }

    // ---- drawing

    pub(super) fn quad_header(&self, _cx: &mut Context<Self>) -> Option<AnyElement> {
        // A temporary Meta page takes the header too. Keep the active pane
        // intact so closing Meta restores its terminal or browser controls.
        if self.aside == Some(super::Aside::Meta) {
            return None;
        }
        let q = self.quad.as_ref()?;
        match q.active {
            PaneId::Browser(n) => match q.browsers.get(&n)? {
                Browser::Here(view, ..) => Some(view.clone().into_any_element()),
                // (another host's has its bar over its page)
                Browser::There(..) => None,
            },
            _ => None,
        }
    }

    /// A pane's bar: its icon, title and host, and × (not on the window's own chat); a terminal's new tab too.
    fn pane_bar(&self, id: PaneId, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (title, host) = self.pane_title(id, cx);
        // (this machine's own not said: only another's tells anything)
        let here = self.frame.local.as_ref().map(|k| self.res_host_name(k));
        let host = host.filter(|h| Some(h) != here.as_ref());
        // (a subagent's: how it's going in its icon's place, and the chat it's in)
        let agent = match id {
            PaneId::Subagent(n) => self.agent_pane_said(n),
            _ => None,
        };
        let host = match &agent {
            Some((_, _, chat)) => Some([Some(chat.clone()), host].into_iter().flatten().collect::<Vec<_>>().join(" · ")),
            None => host,
        };
        let icon = match id {
            PaneId::Chat(_) => "baude/baude-app-baude-symbolic.svg",
            PaneId::Browser(_) => "adwaita/web-browser-symbolic.svg",
            PaneId::Terminal(_) => "adwaita/utilities-terminal-symbolic.svg",
            PaneId::Subagent(_) => "adwaita/system-users-symbolic.svg",
        };
        let button = |name: &'static str, path: &'static str, tip: String| {
            div()
                .id(gpui::SharedString::from(format!("pane-{name}-{id}")))
                .size(px(22.))
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(theme.foreground.opacity(0.1)))
                .child(super::view::tinted(path, theme.muted_foreground))
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        };
        let term = match id {
            PaneId::Terminal(n) => self.quad.as_ref().and_then(|q| q.terminals.get(&n)).map(|(t, _)| t.clone()),
            _ => None,
        };
        row()
            .flex_shrink_0()
            .h(px(28.))
            .gap(px(7.))
            .pl(px(10.))
            .pr(px(4.))
            .text_size(px(Metrics::of(&self.package).caption))
            .child(match agent.and_then(|(mark, ..)| mark) {
                Some(mark) => frontend_gpui::ui::mark(mark, &theme),
                None => super::view::tinted(icon, theme.muted_foreground).into_any_element(),
            })
            .child(div().flex_shrink_1().min_w_0().truncate().child(title))
            .child(div().flex_1().min_w_0().truncate().text_color(theme.muted_foreground).children(host))
            .children(term.map(|term| {
                button("tab", "adwaita/tab-new-symbolic.svg", say("browser.new_tab", &[]))
                    .on_click(move |_, _, cx| term.update(cx, |v, cx| v.tab(None, cx)))
            }))
            .children((id != PaneId::MAIN).then(|| {
                button("close", "adwaita/window-close-symbolic.svg", say("tiles.close", &[])).on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(why) = this.close_pane(&id.to_string(), cx) {
                        this.toast(why, cx);
                    }
                }))
            }))
            .into_any_element()
    }

    /// What's in a pane, under its bar.
    fn pane_body(&mut self, id: PaneId, main: &mut Option<AnyElement>, width: i32, shown: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let over = self.over_browser();
        let skin = self.skin.clone();
        let empty = || div().into_any_element();
        match id {
            PaneId::MAIN => main.take().unwrap_or_else(empty),
            PaneId::Chat(n) => self.draw_well(n, window, cx),
            PaneId::Subagent(n) => self.agent_pane_body(n, width as f32, window, cx),
            PaneId::Terminal(n) => self.quad.as_ref().and_then(|q| q.terminals.get(&n)).map_or_else(empty, |(t, _)| t.clone().into_any_element()),
            PaneId::Browser(n) => match self.quad.as_ref().and_then(|q| q.browsers.get(&n)) {
                Some(Browser::Here(view, ..)) => {
                    let view = view.clone();
                    view.read(cx).visible(shown);
                    div().size_full().flex().flex_col().children(EmissionView::frame_page(&view, over, window, cx)).into_any_element()
                }
                Some(Browser::There(view, _)) => {
                    let view = view.clone();
                    view.update(cx, |pane, cx| {
                        pane.shell_overlay = over;
                        pane.skin = Some(skin);
                        pane.dock_width = width as f32;
                        pane.after(cx);
                    });
                    div().size_full().child(view).into_any_element()
                }
                None => empty(),
            },
        }
    }

    /// A terminal that's taken the window's focus, however: its pane the one with the keys (a chat's box says so itself:
    /// activate_on_focus).
    fn follow_typing(&mut self, window: &Window, cx: &gpui::App) {
        let Some(q) = self.quad.as_mut() else { return };
        let typed_in = q.terminals.iter().find_map(|(n, (view, _))| {
            let term = view.read(cx).pane.read(cx).current()?;
            term.read(cx).focus_handle().is_focused(window).then_some(PaneId::Terminal(*n))
        });
        if q.typed_in != typed_in {
            q.typed_in = typed_in;
            q.active = typed_in.filter(|id| q.tree.has(*id)).unwrap_or(q.active);
        }
    }

    pub(super) fn quad_view(&mut self, chat: AnyElement, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.follow_typing(window, cx);
        let Some(q) = self.quad.as_mut() else { return chat };
        let (w, h) = q.room(window);
        let (panes, grips) = q.tree.layout(w, h, GUTTER as i32);
        q.rects = panes.clone();
        let (size, origin, tree) = (q.size.clone(), q.origin.clone(), std::rc::Rc::new(q.tree.clone()));
        let (dragging, hint, active) = (q.alt_drag, q.drop_hint, q.active);
        if q.preview && q.started.elapsed().as_secs() >= 3 {
            if let Some(Browser::Here(view, ..)) = q.browsers.values().next() {
                view.read(cx).preview_activity();
            }
            if let Some(term) = q.terminals.values().next().and_then(|(t, _)| t.read(cx).pane.read(cx).current()) {
                term.update(cx, |term, cx| term.glow_on(None, cx));
            }
        }
        // (a native page shows only while its pane does and nothing's over it; not while a gap or a pane's dragged: it
        // takes the pointer's moves over it from the window, so a drag across it would stop there. The app's one drag
        // is the active window's)
        let pages = !(cx.has_active_drag() && window.is_window_active())
            && dragging.is_none()
            && !self.pick_frame
            && self.menu.is_none()
            && !self.terminal.as_ref().is_some_and(|t| t.read(cx).over_window());
        let mut tiles = div().flex_1().min_h_0().min_w_0().relative().m(px(GUTTER)).overflow_hidden().child(
            gpui::canvas(
                move |bounds, window, _| {
                    origin.set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)));
                    let now = (f32::from(bounds.size.width) as i32, f32::from(bounds.size.height) as i32);
                    if size.replace(now) != now {
                        // (drawn again in the new room: a refresh asked for while drawing isn't heard)
                        window.on_next_frame(|window, _| window.refresh());
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
        let accent = cx.theme().primary;
        let mut main = Some(chat);
        for (id, [x, y, width, height]) in panes.iter().copied() {
            let body = self.pane_body(id, &mut main, width, pages, window, cx);
            let bar = self.pane_bar(id, cx);
            tiles = tiles.child(
                div()
                    .id(gpui::SharedString::from(format!("pane-{id}")))
                    .absolute()
                    .left(px(x as f32))
                    .top(px(y as f32))
                    .w(px(width as f32))
                    .h(px(height as f32))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    // (each pane inset as the chat's is outside the panes: its own whole border, rounded as it; the
                    // one with the keys in the accent)
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if id == active { accent } else { cx.theme().border })
                    .bg(cx.theme().list)
                    .capture_any_mouse_down(cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                        // (held with Alt: dragged onto another pane, to swap with it or snap to its side)
                        if let Some(q) = this.quad.as_mut().filter(|_| ev.modifiers.alt) {
                            q.alt_drag = Some(id);
                            q.drop_hint = None;
                            cx.notify();
                        }
                        // (its bar pressed too: that chat the window's; not while a page (Meta's, the Inbox) is over the
                        // window's own, which stays)
                        match id {
                            PaneId::Chat(n) if n != super::wells::MAIN || this.aside.is_none() && !this.view.inbox_open => {
                                this.activate_well(n, true, window, cx)
                            }
                            _ => this.pane_active(id, cx),
                        }
                    }))
                    .when(dragging == Some(id), |el| el.opacity(0.6))
                    .child(bar)
                    .child(div().flex_1().min_h_0().min_w_0().flex().flex_col().overflow_hidden().child(body)),
            );
        }
        // (where an Alt drag would put it: the middle shaded for a swap, an edge for a snap)
        if let Some((t, side)) = hint
            && let Some((_, [x, y, pw, ph])) = panes.iter().find(|(id, _)| *id == t)
        {
            let (x, y, pw, ph) = (*x as f32, *y as f32, *pw as f32, *ph as f32);
            let [sx, sy, sw, sh] = match side {
                None => [x + pw / 4., y + ph / 4., pw / 2., ph / 2.],
                Some(Side::Left) => [x, y, pw / 2., ph],
                Some(Side::Right) => [x + pw / 2., y, pw / 2., ph],
                Some(Side::Above) => [x, y, pw, ph / 2.],
                Some(Side::Below) => [x, y + ph / 2., pw, ph / 2.],
            };
            tiles = tiles.child(div().absolute().left(px(sx)).top(px(sy)).w(px(sw)).h(px(sh)).rounded(px(6.)).bg(accent.opacity(0.22)));
        }
        let hovered = self.quad.as_ref().and_then(|q| q.hovered.clone());
        for (i, grip) in grips.into_iter().enumerate() {
            // (the other half of a grid's gap lit too, where it'd go with this one)
            let lit = hovered.as_ref().is_some_and(|h| {
                h.same(&grip)
                    || !window.modifiers().shift
                        && h.path == grip.path
                        && h.at == grip.at ^ 1
                        && self.quad.as_mut().is_some_and(|q| q.tree.joined(&grip))
            });
            let [x, y, width, height] = grip.rect;
            let (axis, over) = (grip.axis, grip.clone());
            let el = div()
                .id(("quad-resize", i))
                .absolute()
                .left(px(x as f32))
                .top(px(y as f32))
                .w(px(width as f32))
                .h(px(height as f32))
                .flex()
                .items_center()
                .justify_center()
                .child(divider_rule(axis == Axis::Column).bg(if lit { accent.opacity(0.75) } else { gpui::transparent_black() }))
                .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                    let Some(q) = this.quad.as_mut() else { return };
                    if *on || q.hovered.as_ref().is_some_and(|h| h.same(&over)) {
                        q.hovered = on.then(|| over.clone());
                        cx.notify();
                    }
                }))
                .on_drag(GapDrag(grip, tree.clone()), |_, _, _, cx| cx.new(|_| DragHandle));
            tiles = tiles.child(if axis == Axis::Row { el.cursor_col_resize() } else { el.cursor_row_resize() });
        }
        tiles
            .id("quad-grid")
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                // (the button let go where it wasn't heard: the drag's over, nothing moved)
                if ev.pressed_button != Some(gpui::MouseButton::Left) {
                    if let Some(q) = this.quad.as_mut().filter(|q| q.alt_drag.is_some()) {
                        q.alt_drag = None;
                        q.drop_hint = None;
                        cx.notify();
                    }
                    return;
                }
                this.alt_drag_moved(ev.position, cx)
            }))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.alt_drag_dropped(cx)))
            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(q) = this.quad.as_mut() {
                    q.alt_drag = None;
                    q.drop_hint = None;
                    cx.notify();
                }
            }))
            .on_modifiers_changed(cx.listener(|this, _, _, cx| {
                if this.quad.as_ref().is_some_and(|q| q.hovered.is_some()) {
                    cx.notify();
                }
            }))
            .on_drag_move(cx.listener(|this, e: &gpui::DragMoveEvent<GapDrag>, _, cx| {
                let Some(GapDrag(grip, initial)) = e.dragged_item().downcast_ref::<GapDrag>().cloned() else { return };
                let Some(q) = this.quad.as_mut() else { return };
                // (laid out otherwise since the drag began (Meta's set_layout, a pane closed): not put back as it was)
                if q.tree != *initial && q.gap_drag.as_ref() != Some(&q.tree) {
                    return;
                }
                let (p, at) = match grip.axis {
                    Axis::Row => (e.event.position.x - e.bounds.origin.x, grip.rect[0]),
                    Axis::Column => (e.event.position.y - e.bounds.origin.y, grip.rect[1]),
                };
                q.tree = initial.dragged(&grip, f64::from(f32::from(p) - GUTTER / 2.) - at as f64, e.event.modifiers.shift);
                q.gap_drag = Some(q.tree.clone());
                cx.notify()
            }))
            .into_any_element()
    }
}

/// A chat pane added to the newest frame, its well the active one (the voice:click-media:frame scene): the frame's window.
#[cfg(feature = "snapshot")]
pub(super) fn scene_chat(cx: &mut gpui::App) -> Option<gpui::AnyWindowHandle> {
    let handle = snapshot_frame(cx)?;
    let frame = FRAMES.with_borrow(|frames| frames.last().and_then(|(_, f)| f.upgrade()))?;
    handle
        .update(cx, |_, window, cx| {
            let made = frame.update(cx, |frame, cx| {
                frame.add("chat", window, cx).ok()?;
                let well = frame.panes.iter().find_map(|p| if let Pane::Chat(n) = p { Some(*n) } else { None })?;
                Some((frame.owner.upgrade()?, well))
            });
            let (owner, well) = made?;
            // (tall enough for all a linked scene draws)
            if std::env::args().any(|a| a.starts_with("linked")) {
                window.resize(size(px(940.), px(1500.)));
            }
            owner.update(cx, |shell, cx| shell.activate_well(well, true, window, cx));
            Some(())
        })
        .ok()??;
    Some(handle)
}

pub(super) fn snapshot_frame(cx: &gpui::App) -> Option<gpui::AnyWindowHandle> {
    let id = FRAMES.with_borrow(|frames| frames.last().map(|(id, _)| *id))?;
    cx.windows()
        .into_iter()
        .find(|win| win.window_id().as_u64() == id)
}
