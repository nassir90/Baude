//! ☰ → Terminal (terminalpane.TerminalView, GTK's terminal::view): over Baude's window, tabs of terminals each run on
//! a host by its host process and drawn here, a new one on the host picked beside New session (or the one ☰'s caret
//! picked); or out in a window of their own (Multiplex's look), put back over the window when that's closed. Hidden
//! (×), its terminals keep running on their hosts and are there again when it opens; the last one's closing hides it.

use client_core::{
    connection::{Endpoint, Identity},
    copy::say,
};
use frontend_gpui::{
    term::{Hosted, Run},
    term_pane::{self, Pane, PaneEvent},
};
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, WindowBounds, WindowDecorations,
    WindowHandle, WindowOptions, div, prelude::FluentBuilder, px, size,
};
use gpui_kit::{
    ActiveTheme, Root, TitleBar,
    button::{Button, ButtonVariants},
};

use super::Shell;

pub(super) struct TerminalView {
    pub pane: Entity<Pane>,
    /// Over the window (else hidden, its terminals still running).
    pub shown: bool,
    /// Out in a window of its own (moving: that window asked for, not open yet).
    out: Option<WindowHandle<Root>>,
    moving: bool,
    /// The host a new tab goes on when one's asked for from a terminal (Cmd+T): the last one's.
    host: Option<String>,
    _sub: Subscription,
}

impl Shell {
    /// ☰ → Terminal: a terminal on host (None: the one picked beside New session), over the window; with terminals
    /// already there and no host asked for, those shown again.
    pub(super) fn open_terminal(&mut self, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let me = window.window_handle();
        if self.terminal.is_none() {
            let pane = cx.new(|_| Pane::default());
            let sub = cx.subscribe(&pane, |this, _, event: &PaneEvent, cx| match event {
                PaneEvent::NewTab => this.terminal_tab(None, cx),
                // (its last tab closed: the view goes, as GTK's)
                PaneEvent::Empty => this.terminal_hide(cx),
                PaneEvent::Changed => cx.notify(),
            });
            self.terminal = Some(TerminalView { pane, shown: false, out: None, moving: false, host: None, _sub: sub });
        }
        let Some(view) = self.terminal.as_mut() else { return };
        let empty = view.pane.read(cx).terms.is_empty();
        if empty || host.is_some() {
            self.terminal_tab(host, cx);
        }
        let Some(view) = self.terminal.as_mut() else { return };
        match view.out {
            // (out in its own window: that brought to the front)
            Some(out) => {
                let _ = out.update(cx, |_, window, _| window.activate_window());
            }
            // (on its way out: there in a moment)
            None if view.moving => {}
            None => {
                view.shown = true;
                view.pane.update(cx, |p, cx| p.set_window(Some(me), cx));
            }
        }
        cx.notify();
    }

    /// What a terminal on the host by key runs on: its address, its name (this machine's as the terminals say it).
    fn terminal_run(&self, key: &str) -> Option<Run> {
        let (address, name) = self.network.read(|app| {
            let remote = app.hosts.remotes.get(key)?;
            let name = if remote.mine() {
                client_core::terminal::this_name()
            } else {
                remote.label().unwrap_or(&remote.key).to_owned()
            };
            Some((remote.address.clone(), name))
        })?;
        let endpoint = Endpoint::try_from(address).ok()?;
        Some(Run::Hosted(Hosted {
            key: key.to_owned(),
            name,
            endpoint,
            identity: Identity::default(),
            runtime: self.runtime.handle().clone(),
            argv: None,
            cwd: None,
            attach: None,
        }))
    }

    /// A new tab on host (None: the last tab's host, else the one picked beside New session).
    fn terminal_tab(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        let Some(key) = host.or_else(|| self.terminal.as_ref().and_then(|v| v.host.clone())).or_else(|| self.host_for_new())
        else {
            return self.toast(say("meta_prompt.host_away", &[("host", say("senders.local", &[]).as_str().into())]), cx);
        };
        let Some(run) = self.terminal_run(&key) else {
            return self.toast(say("meta_prompt.host_away", &[("host", key.as_str().into())]), cx);
        };
        let Some(view) = self.terminal.as_mut() else { return };
        view.host = Some(key);
        view.pane.update(cx, |p, cx| {
            p.add(run, None, cx);
        });
        cx.notify();
    }

    /// × (or the last tab closed): the view hidden, its terminals left running.
    fn terminal_hide(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.terminal.as_mut() {
            view.shown = false;
            // (not drawn anywhere: nothing of it holds the focus, the window's own box takes it again)
            view.pane.update(cx, |p, cx| p.set_window(None, cx));
            if let Some(out) = view.out.take() {
                let _ = out.update(cx, |_, window, _| window.remove_window());
            }
        }
        cx.notify();
    }

    /// Move to Its Own Window: the tabs out in a window of their own; that closed, they're put back over this one.
    fn terminal_move_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.terminal.as_mut() else { return };
        if view.out.is_some() || view.moving {
            return;
        }
        view.shown = false;
        view.moving = true;
        let pane = view.pane.clone();
        let shell = cx.entity().downgrade();
        let back = window.window_handle();
        let bounds = Bounds::centered(None, size(px(900.), px(580.)), cx);
        cx.spawn(async move |this, cx| {
            let view_pane = pane.clone();
            let out = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(TitleBar::title_bar_options()),
                        window_decorations: Some(WindowDecorations::Client),
                        app_id: Some("baude".into()),
                        ..Default::default()
                    },
                    move |window, cx| {
                        window.set_window_title(&say("multiplex.terminal_menu", &[]));
                        let me = window.window_handle();
                        let view = cx.new(|cx| {
                            // (drawn again as its tabs change)
                            cx.observe(&view_pane, |_, _, cx| cx.notify()).detach();
                            // (closed, however it was (its close, its bar's ×, the app's quit): its tabs put back over
                            // Baude's window, shown; not when the view's own × took it away)
                            let put_back = shell.clone();
                            cx.on_release(move |_, cx| {
                                let _ = put_back.update(cx, |this, cx| {
                                    let Some(view) = this.terminal.as_mut() else { return };
                                    if view.out.is_some_and(|o| gpui::AnyWindowHandle::from(o) == me) {
                                        view.out = None;
                                        view.shown = !view.pane.read(cx).terms.is_empty();
                                        view.pane.update(cx, |p, cx| p.set_window(Some(back), cx));
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                            OutWindow { pane: view_pane, shell }
                        });
                        cx.new(|cx| Root::new(view, window, cx))
                    },
                )
                .await;
            // (it couldn't open: the tabs over Baude's window again)
            let Ok(out) = out else {
                let _ = this.update(cx, |this, cx| {
                    if let Some(view) = this.terminal.as_mut() {
                        view.moving = false;
                        view.shown = true;
                    }
                    cx.notify();
                });
                return None;
            };
            this.update(cx, |this, cx| {
                if let Some(view) = this.terminal.as_mut() {
                    view.moving = false;
                    view.out = Some(out);
                    view.pane.update(cx, |p, cx| p.set_window(Some(out.into()), cx));
                }
                cx.notify();
            })
            .ok()?;
            let _ = out.update(cx, |_, window, _| window.activate_window());
            Some(())
        })
        .detach();
        cx.notify();
    }

    /// The view over the window, while it's shown there.
    pub(super) fn terminal_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.terminal.as_ref().filter(|v| v.shown && v.out.is_none())?;
        let pane = view.pane.clone();
        let theme = cx.theme().clone();
        let _ = window;
        let new_tab = Button::new("terminal-new-tab")
            .ghost()
            .icon(gpui_kit::Icon::empty().path("adwaita/tab-new-symbolic.svg"))
            .tooltip(say("browser.new_tab", &[]))
            .on_click(cx.listener(|this, _, _, cx| this.terminal_tab(None, cx)));
        let move_out = Button::new("terminal-move-out")
            .ghost()
            .label(say("common.move_out", &[]))
            .on_click(cx.listener(|this, _, window, cx| this.terminal_move_out(window, cx)));
        let close = div()
            .id("terminal-close")
            .size(px(24.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.foreground.opacity(0.1))
            .hover(|s| s.bg(theme.foreground.opacity(0.15)))
            .cursor_pointer()
            .child(gpui_kit::Icon::empty().path("adwaita/window-close-symbolic.svg").size(px(16.)).text_color(theme.foreground))
            .on_click(cx.listener(|this, _, _, cx| this.terminal_hide(cx)));
        let body = pane_body(&pane, cx);
        Some(
            div()
                .id("terminal-view")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .bg(theme.background)
                .text_color(theme.foreground)
                .child(
                    frontend_gpui::header::Header::new()
                        .bare()
                        .start(new_tab)
                        .title(heading(&pane, cx))
                        .end(move_out)
                        .end(div().pl(px(6.)).child(close)),
                )
                .child(body)
                .into_any_element(),
        )
    }
}

/// The bar's title: "Terminal" over the picked terminal's host (dim).
fn heading(pane: &Entity<Pane>, cx: &gpui::App) -> AnyElement {
    let theme = cx.theme();
    let host = pane.read(cx).current().map(|t| t.read(cx).host_label()).unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(div().font_weight(gpui::FontWeight::BOLD).text_size(theme.font_size).child(say("multiplex.terminal_menu", &[])))
        .when(!host.is_empty(), |el| el.child(div().text_color(theme.muted_foreground).text_size(px(12.)).child(host)))
        .into_any_element()
}

/// The tabs' strip (more than one) and the picked terminal, in a bordered box as Multiplex has them.
fn pane_body(pane: &Entity<Pane>, cx: &gpui::App) -> AnyElement {
    let theme = cx.theme();
    let (strip, current) =
        term_pane::view(pane, term_pane::StripLook { ink: theme.foreground, font: None, size: theme.font_size }, cx);
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .mx(px(8.))
        .mb(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.list)
        .overflow_hidden()
        .children(strip)
        .children(current.map(|t| div().flex_1().min_h_0().child(t)))
        .into_any_element()
}

/// The window the tabs are out in (TerminalWindow): Multiplex's look, "Terminal" in its bar.
struct OutWindow {
    pane: Entity<Pane>,
    shell: WeakEntity<Shell>,
}

impl Render for OutWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let shell = self.shell.clone();
        let new_tab = Button::new("terminal-new-tab")
            .ghost()
            .icon(gpui_kit::Icon::empty().path("adwaita/tab-new-symbolic.svg"))
            .tooltip(say("browser.new_tab", &[]))
            .on_click(move |_, _, cx| {
                let _ = shell.update(cx, |this, cx| this.terminal_tab(None, cx));
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(frontend_gpui::header::Header::new().start(new_tab).title(heading(&self.pane, cx)))
            .child(pane_body(&self.pane, cx))
    }
}
