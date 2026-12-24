//! Native frame windows keep each pane alive independently of chat selection.
#[allow(unused_imports)]
use frontend_gpui::resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _};
use super::{
    Shell,
    view::{column, row},
};
use client_core::frame::Cuts;
use frontend_gpui::{
    emission::{EmissionView, Selected},
    term_view::TermView,
};
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, WeakEntity, Window,
    div, px, size,
};
use gpui::prelude::FluentBuilder as _;
use gpui_kit::{ActiveTheme, Root};
use serde_json::Value;
use std::cell::RefCell;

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
        self.lines = vec!["Loading…".into()];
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
                            lines.push("No resources".into())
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
        let shell = self.owner.upgrade().ok_or("Baude window closed")?;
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
                    Ok::<_, String>(shell.new_well(Some(chat), Some(id), super::wells::MAIN, "right", window, cx))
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
        let menus = self.owner.upgrade().map(|owner| owner.update(cx, |shell, cx| [shell.link_menu_view(window, cx), shell.sel_menu_view(window, cx)]));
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
                            .child("+ Terminal")
                            .on_click(cx.listener(|this, _, w, cx| {
                                let _ = this.add("terminal", w, cx);
                            })),
                    );
            }
            Some(Pane::Terminal(t)) => {
                let terminal = t.clone();
                bar = bar
                    .child(div().flex_1())
                    .child(format!("Terminal {}", self.active + 1))
                    .child(
                        div()
                            .id("new-terminal-tab")
                            .cursor_pointer()
                            .child("+ Tab")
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
        column()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            // (a click on GPUI's own: its keys back from a browser pane's native page that had them)
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                frontend_gpui::keys_to_gpui(window);
                let _ = this.owner.update(cx, |shell, cx| shell.press_began(window, cx));
            }))
            .capture_any_mouse_up(cx.listener(|this, _, window, cx| {
                let _ = this.owner.update(cx, |shell, cx| shell.press_ended(window, cx));
            }))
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
                    if shell.link_menu.take_if(|(.., over)| *over == here).is_some() || shell.sel_menu.take_if(|(_, over)| *over == here).is_some() {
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
            .children(menus.into_iter().flatten().flatten())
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
            _ => return Err("Unknown frame view".into()),
        }
        let host = host
            .or_else(|| self.host_for_new())
            .or_else(|| self.frame.local.clone())
            .ok_or("Choose a host first")?;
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
    const PANE_KINDS: [(&'static str, &'static str); 5] =
        [("chat", "Chat"), ("terminal", "Terminal"), ("browser", "Browser"), ("kubernetes", "Kubernetes"), ("docker", "Docker")];

    /// A key in ⌘P's picker: ↑ ↓ through the kinds, Enter the one picked, its first letter that one, Esc away.
    pub(super) fn pane_picker_key(&mut self, key: &str, modifiers: gpui::Modifiers, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // (⌘W, ⌘Q and the like left to their own: only plain keys are the picker's)
        if modifiers.platform || modifiers.control || modifiers.alt {
            return false;
        }
        let Some(at) = self.pane_picker else { return false };
        let n = Self::PANE_KINDS.len();
        match key {
            "up" => self.pane_picker = Some((at + n - 1) % n),
            "down" => self.pane_picker = Some((at + 1) % n),
            "enter" => self.pane_pick(at, window, cx),
            "escape" => {
                self.pane_picker = None;
                self.focus_box = true;
            }
            letter if letter.chars().count() == 1 => {
                let Some(i) = Self::PANE_KINDS.iter().position(|(_, t)| t.to_lowercase().starts_with(letter)) else { return true };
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
        // (the box given the cursor again, as the picker goes)
        self.focus_box = true;
        let (kind, _) = Self::PANE_KINDS[i];
        let done = match kind {
            "kubernetes" | "docker" => self.open_frame(kind, None, window, cx),
            _ => {
                let active = self.quad.as_ref().map_or_else(|| "chat".to_owned(), |q| match q.active {
                    0 => "chat".to_owned(),
                    1 => "browser".to_owned(),
                    2 => "terminal-1".to_owned(),
                    3 => "terminal-2".to_owned(),
                    n => q.tiles.get(n - 4).map_or_else(|| "chat".to_owned(), |t| format!("chat-{}", t.0)),
                });
                // (the active pane's chat, else the window's)
                let chat = (kind == "chat").then(|| self.well_chat(self.active_well()).or_else(|| self.chat_named(None).ok())).flatten();
                self.split_pane(&active, kind, "right", chat, window, cx)
            }
        };
        if let Err(why) = done {
            self.toast(why, cx);
        }
        cx.notify();
    }

    /// ⌘P's picker: the kinds, the one picked lit, each its first letter's.
    pub(super) fn pane_picker_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let at = self.pane_picker.unwrap_or(0);
        let theme = cx.theme().clone();
        let mut menu = column().p(px(6.)).gap(px(2.)).w(px(220.)).rounded_lg().bg(theme.popover).shadow_lg();
        for (i, (_, title)) in Self::PANE_KINDS.iter().enumerate() {
            menu = menu.child(
                div()
                    .id(("pane-kind", i))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(i == at, |el| el.bg(theme.foreground.opacity(0.1)))
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(*title)
                    .on_click(cx.listener(move |this, _, window, cx| this.pane_pick(i, window, cx))),
            );
        }
        div()
            .absolute()
            .inset_0()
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
            .child("New Frame");
        for (kind, title) in [
            ("chat", "Baude"),
            ("quad", "Toggle chat, browser and two terminals"),
            // (another chat beside this one, in a pane of its own: the window's own chat to start with, its title
            // picking another)
            ("split-chat", "Chat"),
            ("terminal", "Multiplex"),
            ("browser", "Emission"),
            ("kubernetes", "Kubernetes"),
            ("docker", "Docker"),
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
                            let done = this.chat_named(None).and_then(|chat| this.split_pane("chat", "chat", "right", Some(chat), w, cx));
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
                    row["panes"] = Value::Array(shell.read(cx).pane_rows());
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
            return Err("Say which pane to close (pane: browser, terminal-1, terminal-2; list gives them)".into());
        }
        let pane = args["pane"].as_str().unwrap_or("chat").to_owned();
        return h
            .update(cx, |_, w, cx| -> Result<String, String> {
                owner
                    .update(cx, |s, cx| match action {
                        // (side: left, right, above, below; else direction's, as older callers give it)
                        "split" => {
                            let side = args["side"].as_str().unwrap_or(if args["direction"] == "vertical" { "below" } else { "right" });
                            s.split_pane(&pane, view, side, chat.clone(), w, cx)
                        }
                        _ => s.close_pane(&pane, cx),
                    })
                    .map_err(|e| e.to_string())??;
                Ok(format!("{action} done: {}", Value::Array(owner.upgrade().map(|s| s.read(cx).pane_rows()).unwrap_or_default())))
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

pub(super) struct Quad {
    pub active: usize,
    /// Each pane's cell in the 2×2 grid (0 top left, 1 top right, 2 bottom left, 3 bottom right), None closed: chat,
    /// browser, the first terminal, the second (the frame tool's split and close move them).
    pub cell: [Option<usize>; 4],
    /// The chats split in (chat_tile.rs), after those four: each one's number and cell; closed, it's gone.
    pub tiles: Vec<(client_core::wells::WellId, usize)>,
    browser: Entity<EmissionView>,
    terminals: [Entity<TermView>; 2],
    cuts: Cuts,
    hovered: Option<usize>,
    height: std::rc::Rc<std::cell::Cell<i32>>,
    /// The grid's top left in the window, as last drawn (an Alt drag's place in it).
    origin: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
    /// The pane held with Alt and dragged (its index), and where it'd go: onto another's middle (swap) or its side.
    alt_drag: Option<usize>,
    drop_hint: Option<(usize, Option<client_core::frame::grid::Side>)>,
    /// Each pane's place as last laid out (x, y, w, h in the grid), by index.
    rects: Vec<Option<[i32; 4]>>,
    _selection: gpui::Subscription,
    preview: bool,
    started: std::time::Instant,
}
#[derive(Clone)]
struct Segment(usize, Cuts, bool);
impl Quad {
    fn dimensions(window: &Window) -> (i32, i32) {
        let size = window.viewport_size();
        (
            (f32::from(size.width) - 2. * GUTTER) as i32,
            (f32::from(size.height) - frontend_gpui::header::HEIGHT - 2. * GUTTER) as i32,
        )
    }
    /// Where its open panes go, and its grips (None: not drawn). All four in their own cells: the cuts' grid.
    /// Otherwise by the cells taken: the left column cells 0 and 2, the right 1 and 3; a column with none taken gives
    /// its room to the other; two in a column split it at its cut.
    fn layout(&self, w: i32, h: i32, g: i32) -> (Vec<Option<[i32; 4]>>, [Option<[i32; 4]>; 4]) {
        let all = self.cells();
        let taken = |c: usize| all.iter().any(|x| *x == Some(c));
        if (0..4).all(taken) {
            return (all.iter().map(|c| c.map(|c| self.cuts.rect(c, w, h, g))).collect(), std::array::from_fn(|i| Some(self.cuts.rect(i + 4, w, h, g))));
        }
        let [a, _, c, d] = self.cuts.pixels(w, h, g);
        let (left, right) = (taken(0) || taken(2), taken(1) || taken(3));
        let (lw, rx) = match (left, right) {
            (true, true) => (a, a + g),
            (true, false) => (w, w),
            _ => (0, 0),
        };
        let rw = w - rx;
        let mut cells = [None; 4];
        let mut grips = [None; 4];
        let mut column = |top: usize, bottom: usize, x: i32, cw: i32, cut: i32, grip: usize| match (taken(top), taken(bottom)) {
            (true, true) => {
                cells[top] = Some([x, 0, cw, cut]);
                cells[bottom] = Some([x, cut + g, cw, h - cut - g]);
                grips[grip] = Some([x, cut, cw, g]);
            }
            (true, false) => cells[top] = Some([x, 0, cw, h]),
            (false, true) => cells[bottom] = Some([x, 0, cw, h]),
            _ => {}
        };
        column(0, 2, 0, lw, c, 2);
        column(1, 3, rx, rw, d, 3);
        if left && right {
            grips[0] = Some([a, 0, g, h]);
        }
        (all.iter().map(|p| p.and_then(|c| cells[c])).collect(), grips)
    }

    /// Every pane's cell: chat, browser, the terminals, then the chats split in.
    pub(super) fn cells(&self) -> Vec<Option<usize>> {
        self.cell.iter().copied().chain(self.tiles.iter().map(|(_, c)| Some(*c))).collect()
    }

    fn set_cells(&mut self, cells: &[Option<usize>]) {
        self.cell.copy_from_slice(&cells[..4]);
        for (t, c) in self.tiles.iter_mut().zip(&cells[4..]) {
            if let Some(c) = c {
                t.1 = *c;
            }
        }
    }

    pub fn chat_width(&self, window: &Window) -> f32 {
        let (w, h) = Self::dimensions(window);
        // (the chat's pane as it's laid out now: whole width with no pane beside it)
        self.layout(w, h, GUTTER as i32).0[0].map_or_else(|| self.cuts.pixels(w, h, GUTTER as i32)[0] as f32, |r| r[2] as f32)
    }
}
impl Shell {
    pub(super) fn toggle_quad(
        &mut self,
        scene: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.quad.take().is_some() {
            for well in self.wells_in(None) {
                self.drop_well(well, cx);
            }
            cx.notify();
            return Ok(());
        }
        let host = self
            .frame
            .local
            .clone()
            .or_else(|| self.host_for_new())
            .ok_or("Choose a connected host first")?;
        let profile = if scene.is_some() {
            "GPUI frame preview".to_owned()
        } else {
            format!("Frame {} · 1", window.window_handle().window_id().as_u64())
        };
        let browser = EmissionView::hosted(
            profile,
            scene.map(|_| "https://openai.com/".into()),
            window,
            cx,
        )?;
        let selection = cx.subscribe(&browser, |this, _, _: &Selected, cx| {
            if let Some(q) = &mut this.quad {
                q.active = 1;
                cx.notify()
            }
        });
        let terminals = std::array::from_fn(|_| {
            let runs = self.terminal_runs();
            cx.new(|cx| {
                let mut term = TermView::new(runs, "baude", cx);
                term.embedded = true;
                term.open(Some(host.clone()), window.window_handle(), cx);
                term
            })
        });
        self.quad = Some(Quad {
            active: match scene {
                Some("quad-browser") => 1,
                Some("quad-terminal") => 2,
                _ => 0,
            },
            browser,
            terminals,
            cuts: Cuts([0.5; 4]),
            cell: [Some(0), Some(1), Some(2), Some(3)],
            tiles: Vec::new(),
            hovered: None,
            height: Default::default(),
            origin: Default::default(),
            alt_drag: None,
            drop_hint: None,
            rects: Vec::new(),
            _selection: selection,
            preview: scene == Some("quad-activity"),
            started: std::time::Instant::now(),
        });
        cx.notify();
        Ok(())
    }
    /// This window's panes as the frame tool lists them: id, what it shows, open, current.
    pub(super) fn pane_rows(&self) -> Vec<Value> {
        const IDS: [(&str, &str); 4] = [("chat", "chat"), ("browser", "browser"), ("terminal-1", "terminal"), ("terminal-2", "terminal")];
        match &self.quad {
            None => vec![serde_json::json!({"id": "chat", "what": "chat", "open": true, "current": true})],
            Some(q) => IDS
                .iter()
                .enumerate()
                .map(|(i, (id, what))| serde_json::json!({"id": id, "what": what, "open": q.cell[i].is_some(), "current": q.active == i && q.cell[i].is_some()}))
                .chain(q.tiles.iter().enumerate().map(|(i, (n, _))| {
                    let title = self.well_chat(*n).and_then(|c| self.network.read(|app| app.session(&c).map(client_core::desktop::chat_title)));
                    serde_json::json!({"id": format!("chat-{n}"), "what": "chat", "title": title, "open": true, "current": q.active == 4 + i})
                }))
                .collect(),
        }
    }

    fn pane_index(&self, id: &str) -> Result<usize, String> {
        match id {
            "chat" => Ok(0),
            "browser" => Ok(1),
            "terminal-1" | "terminal" => Ok(2),
            "terminal-2" => Ok(3),
            // (a chat split in: chat-N)
            _ => id
                .strip_prefix("chat-")
                .and_then(|n| n.parse::<client_core::wells::WellId>().ok())
                .and_then(|n| self.quad.as_ref()?.tiles.iter().position(|(m, _)| *m == n))
                .map(|i| 4 + i)
                .ok_or_else(|| format!("No pane {id:?}: they're chat, browser, terminal-1, terminal-2, chat-1… (list gives them)")),
        }
    }

    /// The frame tool's split of this window's pane: a terminal or the browser beside it on side (left, right, above,
    /// below), the panes there kept; a column or row moved over to make room at the window's edge when the other's
    /// free.
    /// chat: a chat pane's chat (view chat).
    pub(super) fn split_pane(&mut self, pane: &str, view: &str, side: &str, chat: Option<client_core::state::HostItem>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        // (a split that started the panes and then couldn't go: the window whole again, not a grid of the chat alone)
        let started = self.quad.is_none();
        let done = self.split_pane_in(pane, view, side, chat, window, cx);
        if done.is_err() && started {
            self.quad = None;
            cx.notify();
        }
        done
    }

    fn split_pane_in(&mut self, pane: &str, view: &str, side: &str, chat: Option<client_core::state::HostItem>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let base = self.pane_index(pane)?;
        if self.quad.is_none() {
            self.toggle_quad(None, window, cx)?;
            // (a window that was only its chat: the chat alone, the new one put beside it)
            if let Some(q) = self.quad.as_mut() {
                q.cell = [Some(0), None, None, None];
            }
        }
        let Some(q) = self.quad.as_mut() else { return Err("No panes here".into()) };
        let new = match view {
            "terminal" => [2, 3].into_iter().find(|&p| q.cell[p].is_none()).ok_or("Both terminals are open already")?,
            "browser" => Some(1).filter(|&p| q.cell[p].is_none()).ok_or("The browser's open already")?,
            // (a chat of its own: after the others, its cell found below)
            "chat" => 4 + q.tiles.len(),
            _ => return Err("A pane splits with a terminal, the browser or a chat".into()),
        };
        let Some(at) = q.cells().get(base).copied().flatten() else { return Err(format!("{pane} isn't open: list gives the open ones")) };
        let taken = |cell: &[Option<usize>], c: usize| cell.iter().any(|x| *x == Some(c));
        // (the cell beside it, the other column or row moved over at the window's edge: client_core::frame::grid)
        let Some(place) = client_core::frame::grid::Side::parse(side) else { return Err("side: left, right, above or below".into()) };
        let Some((mut cell, target)) = client_core::frame::grid::beside(&q.cells(), at, place) else {
            return Err(format!("No room {side} of {pane}: close a pane first"));
        };
        if taken(&cell, target) {
            return Err(format!("{side} of {pane} is taken: close that pane first"));
        }
        if new < 4 {
            cell[new] = Some(target);
        }
        q.set_cells(&cell);
        if new >= 4 {
            let chat = chat.ok_or("Say which chat the pane shows")?;
            // (beside the chat well it's split from, else the window's own: what a restart splits it in again beside)
            let of = match base {
                4.. => self.quad.as_ref().and_then(|q| q.tiles.get(base - 4)).map_or(super::wells::MAIN, |t| t.0),
                _ => super::wells::MAIN,
            };
            // (kept as the side's own word: what a restart reads back)
            let side = match place {
                client_core::frame::grid::Side::Left => "left",
                client_core::frame::grid::Side::Right => "right",
                client_core::frame::grid::Side::Above => "above",
                client_core::frame::grid::Side::Below => "below",
            };
            let n = self.new_well(Some(chat), None, of, side, window, cx);
            let Some(q) = self.quad.as_mut() else { return Err("No panes here".into()) };
            q.tiles.push((n, target));
        }
        let Some(q) = self.quad.as_mut() else { return Err("No panes here".into()) };
        q.active = new;
        q.hovered = None;
        cx.notify();
        Ok(())
    }

    /// The frame tool's close of this window's pane; the chat stays; the others all closed, the window's whole again.
    pub(super) fn close_pane(&mut self, pane: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let i = self.pane_index(pane)?;
        if i == 0 {
            return Err("The chat stays: close the others".into());
        }
        let Some(q) = self.quad.as_mut() else { return Err("This window has only its chat".into()) };
        if i >= 4 {
            let (n, _) = q.tiles.remove(i - 4);
            self.drop_well(n, cx);
        } else {
            q.cell[i] = None;
        }
        let Some(q) = self.quad.as_mut() else { return Err("This window has only its chat".into()) };
        q.hovered = None;
        // (the current one closed: the chat current, which always stays; a chat after it one place on)
        if q.active == i {
            q.active = 0;
        } else if i >= 4 && q.active > i {
            q.active -= 1;
        }
        if (1..4).all(|k| q.cell[k].is_none()) && q.tiles.is_empty() {
            self.quad = None;
            for well in self.wells_in(None) {
                self.drop_well(well, cx);
            }
        }
        cx.notify();
        Ok(())
    }

    /// An Alt drag over the grid: the pane under the pointer and where on it (its middle: swap; else its nearest edge).
    fn alt_drag_moved(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        use client_core::frame::grid::Side;
        let Some(q) = self.quad.as_mut() else { return };
        let Some(dragged) = q.alt_drag else { return };
        let (ox, oy) = q.origin.get();
        let (x, y) = (f32::from(at.x) - ox, f32::from(at.y) - oy);
        let hint = q.rects.iter().enumerate().find_map(|(t, r)| {
            let [rx, ry, rw, rh] = (*r)?;
            let (rx, ry, rw, rh) = (rx as f32, ry as f32, rw as f32, rh as f32);
            if t == dragged || x < rx || y < ry || x > rx + rw || y > ry + rh {
                return None;
            }
            let (fx, fy) = ((x - rx) / rw, (y - ry) / rh);
            if (0.25..0.75).contains(&fx) && (0.25..0.75).contains(&fy) {
                return Some((t, None));
            }
            let edges = [(fx, Side::Left), (1. - fx, Side::Right), (fy, Side::Above), (1. - fy, Side::Below)];
            let nearest = edges.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, s)| s);
            Some((t, nearest))
        });
        if q.drop_hint != hint {
            q.drop_hint = hint;
            cx.notify();
        }
    }

    /// An Alt drag let go: swapped with the pane it's on, or moved to its side (client_core::frame::grid).
    fn alt_drag_dropped(&mut self, cx: &mut Context<Self>) {
        let Some(q) = self.quad.as_mut() else { return };
        let (Some(dragged), hint) = (q.alt_drag.take(), q.drop_hint.take()) else { return };
        cx.notify();
        let Some((target, side)) = hint else { return };
        let mut cells = q.cells();
        let done = match side {
            None => {
                // (their cells traded: whatever each is, it's where the other was)
                let (a, b) = (cells[dragged], cells[target]);
                cells[dragged] = b;
                cells[target] = a;
                Ok(())
            }
            Some(side) => client_core::frame::grid::move_beside(&mut cells, dragged, target, side),
        };
        match done {
            Ok(()) => {
                q.set_cells(&cells);
                q.active = dragged;
            }
            Err(why) => self.toast(why, cx),
        }
    }

    pub(super) fn quad_header(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // A temporary Meta page takes the header too. Keep the active pane
        // intact so closing Meta restores its terminal or browser controls.
        if self.aside == Some(super::Aside::Meta) {
            return None;
        }
        let q = self.quad.as_ref()?;
        match q.active {
            // (a chat split in: its title's its own, in its pane)
            0 | 4.. => None,
            1 => Some(q.browser.clone().into_any_element()),
            index => {
                let terminal = q.terminals[index - 2].clone();
                let host = terminal
                    .read(cx)
                    .pane
                    .read(cx)
                    .current()
                    .map(|t| t.read(cx).host_label())
                    .unwrap_or_default();
                Some(
                    frontend_gpui::header::Header::new()
                        .start("Terminal")
                        .start(div().text_color(cx.theme().muted_foreground).child(host))
                        .end(
                            div()
                                .id("new-quad-tab")
                                .cursor_pointer()
                                .p(px(8.))
                                .child(super::prefs_kit::icon("adwaita/tab-new-symbolic.svg", 16.))
                                .on_click(move |_, _, cx| {
                                    terminal.update(cx, |v, cx| v.tab(None, cx))
                                }),
                        )
                        .into_any_element(),
                )
            }
        }
    }
    pub(super) fn quad_view(
        &mut self,
        chat: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tiles: Vec<client_core::wells::WellId> = self.quad.as_ref().map(|q| q.tiles.iter().map(|(n, _)| *n).collect()).unwrap_or_default();
        let tile_views: Vec<AnyElement> = tiles.into_iter().map(|n| self.draw_well(n, window, cx)).collect();
        let q = self.quad.as_ref().unwrap();
        let (w, fallback) = Quad::dimensions(window);
        let height = q.height.clone();
        let origin = q.origin.clone();
        let h = if height.get() > 0 {
            height.get()
        } else {
            fallback
        };
        let browser = q.browser.read(cx);
        // (its native page shown only while its pane is: a closed one's would float over the others)
        browser.visible(
            q.cell[1].is_some()
                // (a divider or a pane dragged: a native page takes the pointer's moves over it from the window, so
                // a drag across it would stop there)
                // (this window's drag: the app's one drag is the active window's)
                && !(cx.has_active_drag() && window.is_window_active())
                && q.alt_drag.is_none()
                && !self.pick_frame
                && self.menu.is_none()
                && !self
                    .terminal
                    .as_ref()
                    .is_some_and(|t| t.read(cx).over_window()),
        );
        if q.preview && q.started.elapsed().as_secs() >= 3 {
            browser.preview_activity();
            let term = q.terminals[0].read(cx).pane.read(cx).current();
            if let Some(t) = term {
                t.update(cx, |term, cx| term.glow_on(None, cx));
            }
        }
        let mut tiles = div()
            .flex_1()
            .min_h_0()
            .relative()
            .m(px(GUTTER))
            .overflow_hidden()
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        origin.set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)));
                        let h = f32::from(bounds.size.height) as i32;
                        if height.replace(h) != h {
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        let page = div()
            .size_full()
            .flex()
            .flex_col()
            .children(EmissionView::frame_page(&q.browser, self.over_browser(), window, cx))
            .into_any_element();
        let (panes, grips) = q.layout(w, h, GUTTER as i32);
        let (dragging, hint) = (q.alt_drag, q.drop_hint);
        let accent = cx.theme().primary;
        for (i, child) in [
            chat,
            page,
            q.terminals[0].clone().into_any_element(),
            q.terminals[1].clone().into_any_element(),
        ]
        .into_iter()
        .chain(tile_views)
        .enumerate()
        {
            let Some([x, y, width, height]) = panes[i] else { continue };
            tiles = tiles.child(
                div()
                    .id(("quad-pane", i))
                    .absolute()
                    .left(px(x as f32))
                    .top(px(y as f32))
                    .w(px(width as f32))
                    .h(px(height as f32))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    // (each pane inset as the chat's is outside the panes: its own whole border, rounded as it)
                    .rounded(px(4.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().list)
                    .capture_any_mouse_down(cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        let Some(q) = &mut this.quad else { return };
                        // (held with Alt: dragged onto another pane, to swap with it or snap to its side)
                        if ev.modifiers.alt {
                            q.alt_drag = Some(i);
                            q.drop_hint = None;
                            cx.notify();
                        }
                        if q.active != i {
                            q.active = i;
                            cx.notify()
                        }
                    }))
                    .when(dragging == Some(i), |el| el.opacity(0.6))
                    .child(child),
            );
        }
        // (where an Alt drag would put it: the middle shaded for a swap, an edge for a snap)
        if let Some((t, side)) = hint
            && let Some([x, y, pw, ph]) = panes.get(t).copied().flatten()
        {
            use client_core::frame::grid::Side;
            let (x, y, pw, ph) = (x as f32, y as f32, pw as f32, ph as f32);
            let [sx, sy, sw, sh] = match side {
                None => [x + pw / 4., y + ph / 4., pw / 2., ph / 2.],
                Some(Side::Left) => [x, y, pw / 2., ph],
                Some(Side::Right) => [x + pw / 2., y, pw / 2., ph],
                Some(Side::Above) => [x, y, pw, ph / 2.],
                Some(Side::Below) => [x, y + ph / 2., pw, ph / 2.],
            };
            tiles = tiles.child(
                div().absolute().left(px(sx)).top(px(sy)).w(px(sw)).h(px(sh)).rounded(px(6.)).bg(accent.opacity(0.22)),
            );
        }
        for i in 0..4 {
            let Some([x, y, width, height]) = grips[i] else { continue };
            let lit = q.hovered == Some(i)
                || (q.hovered == Some(i ^ 1) && q.cuts.linked(i) && !window.modifiers().shift);
            let accent = cx.theme().primary.opacity(0.75);
            let grip = div()
                .id(("quad-resize", i))
                .absolute()
                .left(px(x as f32))
                .top(px(y as f32))
                .w(px(width as f32))
                .h(px(height as f32))
                .flex()
                .items_center()
                .justify_center()
                .child(divider_rule(i >= 2).bg(if lit {
                    accent
                } else {
                    gpui::transparent_black()
                }))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    let Some(q) = this.quad.as_mut() else { return };
                    if *over || q.hovered == Some(i) {
                        q.hovered = over.then_some(i);
                        cx.notify();
                    }
                }))
                .on_drag(
                    Segment(i, q.cuts, window.modifiers().shift),
                    |_, _, _, cx| cx.new(|_| DragHandle),
                );
            tiles = tiles.child(if i < 2 {
                grip.cursor_col_resize()
            } else {
                grip.cursor_row_resize()
            });
        }
        if let Some(q) = self.quad.as_mut() {
            q.rects = panes.clone();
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
            .on_drag_move(
                cx.listener(|this, e: &gpui::DragMoveEvent<Segment>, _, cx| {
                    let Some(&Segment(i, initial, shift)) =
                        e.dragged_item().downcast_ref::<Segment>()
                    else {
                        return;
                    };
                    let Some(q) = this.quad.as_mut() else { return };
                    let (origin, size) = (e.bounds.origin, e.bounds.size);
                    let [w, h] = [f32::from(size.width) as i32, f32::from(size.height) as i32];
                    let (p, n) = if i < 2 {
                        (e.event.position.x - origin.x, w)
                    } else {
                        (e.event.position.y - origin.y, h)
                    };
                    let at = initial.pixels(w, h, GUTTER as i32)[i];
                    q.cuts = initial.moved(
                        i,
                        (f32::from(p) - GUTTER / 2.) as f64 - at as f64,
                        n - GUTTER as i32,
                        shift || e.event.modifiers.shift,
                    );
                    cx.notify()
                }),
            )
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
