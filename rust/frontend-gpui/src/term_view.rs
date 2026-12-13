//! ☰ → Terminal (terminalpane.TerminalView, GTK's terminal::view), Baude's and Record's: over the app's window, tabs
//! of terminals each run on a host by its host process and drawn here; or out in a window of their own (Multiplex's
//! look), put back over the window when that's closed. Hidden (×), its terminals keep running on their hosts and are
//! there again when it opens; the last one's closing hides it. What a terminal on a host runs is its app's to say
//! (`runs`: Baude reaches every host, Record this machine's).

use std::rc::Rc;

use client_core::copy::say;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, Bounds, Context, Entity, EventEmitter, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window,
    WindowBounds, WindowDecorations, WindowHandle, WindowOptions, div, prelude::FluentBuilder, px, size,
};
use gpui_kit::{
    ActiveTheme, Root, TitleBar,
    button::{Button, ButtonVariants},
};

use crate::{
    term::Run,
    term_pane::{self, Pane, PaneEvent},
};

/// What a terminal on the host by key runs on (None: it can't be reached).
pub type Runs = Rc<dyn Fn(&str, &App) -> Option<Run>>;

/// What the view tells the window it's over.
pub enum TermViewEvent {
    /// Shown, hidden, moved: drawn again (hidden: the window's own focus taken back).
    Changed,
    /// A terminal couldn't be started there: said to the person.
    Failed(String),
}

pub struct TermView {
    pub pane: Entity<Pane>,
    pub embedded: bool,
    /// Over the window (else hidden, its terminals still running).
    pub shown: bool,
    /// Out in a window of its own (moving: that window asked for, not open yet).
    out: Option<WindowHandle<Root>>,
    moving: bool,
    /// The host a new tab goes on when one's asked for from a terminal (Cmd+T): the last one's.
    host: Option<String>,
    /// The window it's over.
    over: Option<AnyWindowHandle>,
    runs: Runs,
    /// The app's id for the out window.
    app_id: &'static str,
    _sub: Subscription,
}

impl EventEmitter<TermViewEvent> for TermView {}

impl TermView {
    pub fn new(runs: Runs, app_id: &'static str, cx: &mut Context<Self>) -> Self {
        let pane = cx.new(|_| Pane::default());
        let sub = cx.subscribe(&pane, |this, _, event: &PaneEvent, cx| match event {
            PaneEvent::NewTab => this.tab(None, cx),
            // (its last tab closed: the view goes, as GTK's)
            PaneEvent::Empty => this.hide(cx),
            PaneEvent::Changed => cx.notify(),
        });
        Self { pane, embedded: false, shown: false, out: None, moving: false, host: None, over: None, runs, app_id, _sub: sub }
    }

    /// Whether it's drawn over the window now.
    pub fn over_window(&self) -> bool {
        self.shown && self.out.is_none()
    }

    /// ☰ → Terminal over window: a terminal on host; with terminals already there and no host asked for, those shown
    /// again (out in their own window: that brought to the front).
    pub fn open(&mut self, host: Option<String>, window: AnyWindowHandle, cx: &mut Context<Self>) {
        self.over = Some(window);
        let empty = self.pane.read(cx).terms.is_empty();
        if empty || host.is_some() {
            self.tab(host, cx);
        }
        match self.out {
            Some(out) => {
                let _ = out.update(cx, |_, window, _| window.activate_window());
            }
            // (on its way out: there in a moment)
            None if self.moving => {}
            None => {
                self.shown = true;
                self.pane.update(cx, |p, cx| p.set_window(Some(window), cx));
            }
        }
        cx.emit(TermViewEvent::Changed);
        cx.notify();
    }

    /// A new tab on host (None: the last tab's host).
    pub fn tab(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        // (no host to put it on (the one picked isn't reached yet): said, not left an empty view)
        let Some(key) = host.or_else(|| self.host.clone()) else {
            cx.emit(TermViewEvent::Failed(say("meta_prompt.host_away", &[("host", say("senders.local", &[]).as_str().into())])));
            return;
        };
        let Some(run) = (self.runs)(&key, cx) else {
            cx.emit(TermViewEvent::Failed(say("meta_prompt.host_away", &[("host", key.as_str().into())])));
            return;
        };
        self.host = Some(key);
        self.pane.update(cx, |p, cx| {
            p.add(run, None, cx);
        });
        cx.notify();
    }

    /// × (or the last tab closed): hidden, its terminals left running.
    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.shown = false;
        // (not drawn anywhere: nothing of it holds the focus, the window's own takes it again)
        self.pane.update(cx, |p, cx| p.set_window(None, cx));
        if let Some(out) = self.out.take() {
            let _ = out.update(cx, |_, window, _| window.remove_window());
        }
        cx.emit(TermViewEvent::Changed);
        cx.notify();
    }

    /// Move to Its Own Window: the tabs out in a window of their own; that closed, they're put back over the window.
    pub fn move_out(&mut self, cx: &mut Context<Self>) {
        if self.out.is_some() || self.moving {
            return;
        }
        let Some(back) = self.over else { return };
        self.shown = false;
        self.moving = true;
        let pane = self.pane.clone();
        let me = cx.entity().downgrade();
        let app_id = self.app_id;
        let bounds = Bounds::centered(None, size(px(900.), px(580.)), cx);
        cx.spawn(async move |this, cx| {
            let view_pane = pane.clone();
            let opened = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(TitleBar::title_bar_options()),
                        window_decorations: Some(WindowDecorations::Client),
                        app_id: Some(app_id.into()),
                        ..Default::default()
                    },
                    move |window, cx| {
                        window.set_window_title(&say("multiplex.terminal_menu", &[]));
                        let mine = window.window_handle();
                        let view = cx.new(|cx| {
                            // (drawn again as its tabs change)
                            cx.observe(&view_pane, |_, _, cx| cx.notify()).detach();
                            // (closed, however it was (its close, its bar's ×, the app's quit): its tabs put back over
                            // the window, shown; not when the view's own × took it away)
                            let put_back = me.clone();
                            cx.on_release(move |_, cx| {
                                let _ = put_back.update(cx, |this, cx| {
                                    if this.out.is_some_and(|o| AnyWindowHandle::from(o) == mine) {
                                        this.out = None;
                                        this.shown = !this.pane.read(cx).terms.is_empty();
                                        this.pane.update(cx, |p, cx| p.set_window(Some(back), cx));
                                        cx.emit(TermViewEvent::Changed);
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                            OutWindow { view: me.clone(), pane: view_pane }
                        });
                        cx.new(|cx| Root::new(view, window, cx))
                    },
                )
                .await;
            // (it couldn't open: the tabs over the window again)
            let Ok(out) = opened else {
                let _ = this.update(cx, |this, cx| {
                    this.moving = false;
                    this.shown = true;
                    cx.emit(TermViewEvent::Changed);
                    cx.notify();
                });
                return None;
            };
            this.update(cx, |this, cx| {
                this.moving = false;
                this.out = Some(out);
                this.pane.update(cx, |p, cx| p.set_window(Some(out.into()), cx));
                cx.emit(TermViewEvent::Changed);
                cx.notify();
            })
            .ok()?;
            let _ = out.update(cx, |_, window, _| window.activate_window());
            Some(())
        })
        .detach();
        cx.emit(TermViewEvent::Changed);
        cx.notify();
    }
}

impl Render for TermView {
    /// Over the window: its bar ("Terminal" over the host, New tab, Move to Its Own Window, ×), the tabs, the
    /// terminal picked; nothing while it's hidden or out.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.embedded { return pane_body(&self.pane, cx, true); }
        if !self.over_window() {
            return div().into_any_element();
        }
        let theme = cx.theme().clone();
        let new_tab = Button::new("terminal-new-tab")
            .ghost()
            .icon(gpui_kit::Icon::empty().path("adwaita/tab-new-symbolic.svg"))
            .tooltip(say("browser.new_tab", &[]))
            .on_click(cx.listener(|this, _, _, cx| this.tab(None, cx)));
        let move_out = Button::new("terminal-move-out")
            .ghost()
            .label(say("common.move_out", &[]))
            .on_click(cx.listener(|this, _, _, cx| this.move_out(cx)));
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
            .on_click(cx.listener(|this, _, _, cx| this.hide(cx)));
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
                crate::header::Header::new()
                    .bare()
                    .start(new_tab)
                    .title(heading(&self.pane, cx))
                    .end(move_out)
                    .end(div().pl(px(6.)).child(close)),
            )
            .child(pane_body(&self.pane, cx, false))
            .into_any_element()
    }
}

/// The bar's title: "Terminal" over the picked terminal's host (dim).
fn heading(pane: &Entity<Pane>, cx: &App) -> AnyElement {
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
fn pane_body(pane: &Entity<Pane>, cx: &App, embedded: bool) -> AnyElement {
    let theme = cx.theme();
    let (strip, current) =
        term_pane::view(pane, term_pane::StripLook { ink: theme.foreground, font: None, size: theme.font_size }, cx);
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .when(!embedded, |el| el.mx(px(8.)).mb(px(8.)).border_1().border_color(theme.border))
        .bg(theme.list)
        .overflow_hidden()
        .children(strip)
        .children(current.map(|t| div().flex_1().min_h_0().child(t)))
        .into_any_element()
}

/// The window the tabs are out in (TerminalWindow): Multiplex's look, "Terminal" in its bar.
struct OutWindow {
    view: WeakEntity<TermView>,
    pane: Entity<Pane>,
}

impl Render for OutWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let view = self.view.clone();
        let new_tab = Button::new("terminal-new-tab")
            .ghost()
            .icon(gpui_kit::Icon::empty().path("adwaita/tab-new-symbolic.svg"))
            .tooltip(say("browser.new_tab", &[]))
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| this.tab(None, cx));
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(crate::header::Header::new().start(new_tab).title(heading(&self.pane, cx)))
            .child(pane_body(&self.pane, cx, false))
    }
}
