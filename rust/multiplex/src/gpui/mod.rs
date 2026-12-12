//! Multiplex in GPUI: its window (the frame, "Multiplex" over the picked terminal's host, a New tab button), its
//! tabs (a borderless strip only with more than one, as Emission's), a terminal each; and the requests of Bots'
//! terminal tools, answered from its terminals.

mod term;

use std::{
    borrow::Cow,
    path::PathBuf,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use baude_theme::Theme;
use client_core::{
    copy::say,
    terminal::link::{self, Call, CloseReply, InfoReply, ListReply, Op, Pending, ReadReply, Screen},
    wire::constants,
};
use frontend_gpui::{assets::Assets, theme as gpui_theme};
use gpui::{
    App, AppContext, Bounds, Context, Entity, Render, Subscription, Window,
    WindowBounds, WindowDecorations, WindowOptions, div, point, prelude::*, px, size,
};
use gpui_kit::{ActiveTheme, Root, ThemeMode, TitleBar, button::{Button, ButtonVariants}};
use term::{Emitted, Terminal};

use crate::Launch;

static THEMED: AtomicBool = AtomicBool::new(false);

pub fn themed() -> bool {
    THEMED.load(Ordering::Relaxed)
}

pub fn run(launch: Launch) -> ExitCode {
    frontend_gpui::log_to_stderr();
    let package = match load_theme(launch.theme.as_deref()) {
        Ok(package) => package,
        Err(error) => {
            eprintln!("multiplex: the theme: {error}");
            return ExitCode::FAILURE;
        }
    };
    THEMED.store(launch.theme.is_some(), Ordering::Relaxed);
    gpui_platform::application().with_assets(Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        let fonts: Vec<Cow<'static, [u8]>> =
            client_core::fonts::BUNDLED.iter().map(|(_, bytes)| Cow::Borrowed(*bytes)).collect();
        if let Err(error) = cx.text_system().add_fonts(fonts) {
            eprintln!("multiplex: the bundled fonts: {error}");
        }
        let mode = if launch.dark { ThemeMode::Dark } else { ThemeMode::Light };
        if let Err(error) = gpui_theme::apply(&package, mode, None, cx) {
            eprintln!("multiplex: the theme {}: {error}", package.name);
        }
        let dress = frontend_gpui::scene::dress(&package, launch.theme.as_deref(), cx);
        let app = cx.new(|cx| Multiplex::new(launch.clone(), dress, cx));
        if !launch.empty {
            let first = (!launch.command.is_empty()).then(|| launch.command.clone());
            app.update(cx, |this, cx| {
                this.open(first, Some(launch.cwd.clone()), launch.title.clone(), true, cx);
            });
        } else {
            let app = app.downgrade();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                let none = app.update(cx, |this, _| this.window.is_none()).unwrap_or(true);
                if none {
                    let _ = cx.update(|cx| cx.quit());
                }
            })
            .detach();
        }
        // (kept alive: the app holds itself till its last tab's closed)
        std::mem::forget(app);
    });
    ExitCode::SUCCESS
}

fn load_theme(path: Option<&std::path::Path>) -> Result<Theme, baude_theme::Error> {
    match path {
        Some(path) if path.is_dir() => Theme::load_directory(path, constants::VERSION as i64),
        Some(path) => Theme::load(path, constants::VERSION as i64),
        None => Theme::from_files("Default", None, None),
    }
}

/// The app: its terminals, its one window, and Bots' requests.
pub struct Multiplex {
    launch: Launch,
    terms: Vec<Entity<Terminal>>,
    selected: usize,
    window: Option<gpui::WindowHandle<Root>>,
    n: u32,
    pending: Vec<(Pending, Entity<Terminal>, Call)>,
    checking: bool,
    _server: Option<link::Server>,
    _subscriptions: Vec<Subscription>,
    /// The theme's look over its scene, and the scene's latest frame (themescene.window's).
    dress: frontend_gpui::scene::Dress,
    backdrop: Option<frontend_gpui::scene::Backdrop>,
    frame: Option<std::sync::Arc<gpui::RenderImage>>,
    /// Its window asked for, not open yet.
    opening: bool,
}

impl Multiplex {
    fn new(launch: Launch, dress: frontend_gpui::scene::Dress, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        #[cfg(unix)]
        let server = match link::Server::listen(tx) {
            Ok(server) => Some(server),
            Err(error) => {
                eprintln!("multiplex: Bots can't reach its terminals: {error}");
                None
            }
        };
        #[cfg(not(unix))]
        let server = {
            drop(tx);
            None
        };
        cx.spawn(async move |this, cx| {
            while let Some(call) = rx.recv().await {
                if this.update(cx, |this, cx| this.take(call, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            launch,
            terms: Vec::new(),
            selected: 0,
            window: None,
            n: 0,
            pending: Vec::new(),
            checking: false,
            _server: server,
            _subscriptions: Vec::new(),
            backdrop: None,
            frame: None,
            dress,
            opening: false,
        }
    }

    /// Its window, or (none yet) one asked for: opened from a task of its own, outside any update of this (GPUI
    /// draws a new window at once on X11, and its view reads this), the tab in front focused once it's there.
    fn ensure_window(&mut self, cx: &mut Context<Self>) -> Option<gpui::WindowHandle<Root>> {
        if self.window.is_some() || self.opening {
            return self.window;
        }
        self.opening = true;
        let size_asked = self.launch.size;
        let app = cx.entity();
        let scene = self.dress.scene.clone();
        cx.spawn(async move |this, cx| {
            let (w, h) = size_asked.map(|(w, h)| (w as f32, h as f32)).unwrap_or((900., 580.));
            let bounds = match size_asked {
                Some(_) => Bounds { origin: point(px(0.), px(0.)), size: size(px(w), px(h)) },
                None => cx.update(|cx| Bounds::centered(None, size(px(w), px(h)), cx)),
            };
            let view_app = app.clone();
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(TitleBar::title_bar_options()),
                        window_decorations: Some(WindowDecorations::Client),
                        app_id: Some(crate::APP_ID.into()),
                        ..Default::default()
                    },
                    move |window, cx| {
                        window.set_window_title("Multiplex");
                        let view = cx.new(|_| WindowView { app: view_app.clone() });
                        cx.new(|cx| Root::new(view, window, cx))
                    },
                )
                .await
                .ok()?;
            let closing = app.downgrade();
            let _ = window.update(cx, |_, window, cx| {
                window.on_window_should_close(cx, move |_, cx| {
                    if let Some(app) = closing.upgrade() {
                        app.update(cx, |this, cx| this.close_all(cx));
                    }
                    true
                });
            });
            let current = this
                .update(cx, |this, cx| {
                    this.window = Some(window);
                    this.opening = false;
                    if let Some(path) = scene {
                        this.start_backdrop(path, cx);
                    }
                    cx.notify();
                    this.terms.get(this.selected).cloned()
                })
                .ok()?;
            let _ = window.update(cx, |_, window, cx| {
                if let Some(term) = current {
                    { let handle = term.read(cx).focus_handle(); window.focus(&handle, cx) };
                }
                window.activate_window();
            });
            Some(())
        })
        .detach();
        None
    }

    /// The theme's scene behind the window, its frames as they come.
    fn start_backdrop(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let (backdrop, mut frames) = frontend_gpui::scene::Backdrop::start(path);
        self.backdrop = Some(backdrop);
        cx.spawn(async move |this, cx| {
            use futures_util::StreamExt;
            while let Some(frame) = frames.next().await {
                let Ok(window) = this.update(cx, |this, cx| {
                    this.frame = Some(frame);
                    cx.notify();
                    this.window
                }) else {
                    break;
                };
                if let Some(w) = window {
                    let _ = w.update(cx, |_, window, _| window.refresh());
                }
            }
        })
        .detach();
    }

    /// A new tab running argv (the user's shell if none) in cwd: its terminal.
    fn open(
        &mut self,
        argv: Option<Vec<String>>,
        cwd: Option<PathBuf>,
        title: Option<String>,
        show: bool,
        cx: &mut Context<Self>,
    ) -> Entity<Terminal> {
        let window = self.ensure_window(cx);
        self.n += 1;
        let id = format!("{}.{}", std::process::id(), self.n);
        let cwd = cwd.unwrap_or_else(|| self.launch.cwd.clone());
        let term = cx.new(|cx| Terminal::new(id, argv.unwrap_or_default(), cwd, title, cx));
        let sub = cx.subscribe(&term, |this, term, event: &Emitted, cx| match event {
            Emitted::Exited => {
                if term.read(cx).kept_to_read() {
                    cx.notify();
                } else {
                    this.close_tab(&term, cx);
                }
            }
            Emitted::Titled => cx.notify(),
            Emitted::NewTab => {
                this.open(None, None, None, true, cx);
            }
            Emitted::CloseTab => this.close_tab(&term, cx),
            Emitted::Step(by) => {
                let n = this.terms.len() as isize;
                if n > 0 {
                    let at = (this.selected as isize + by).rem_euclid(n) as usize;
                    this.pick_soon(at, cx);
                }
            }
            Emitted::Pick(at) => {
                if *at < this.terms.len() {
                    this.pick_soon(*at, cx);
                }
            }
        });
        self._subscriptions.push(sub);
        self.terms.push(term.clone());
        self.selected = self.terms.len() - 1;
        let focus = term.clone();
        if let Some(window) = window {
            let _ = window.update(cx, |_, window, cx| {
                { let handle = focus.read(cx).focus_handle(); window.focus(&handle, cx) };
                if show {
                    window.activate_window();
                }
            });
        }
        cx.notify();
        term
    }

    fn close_tab(&mut self, term: &Entity<Terminal>, cx: &mut Context<Self>) {
        let Some(at) = self.terms.iter().position(|t| t == term) else { return };
        let term = self.terms.remove(at);
        term.update(cx, |t, _| t.stop());
        if self.selected >= self.terms.len() {
            self.selected = self.terms.len().saturating_sub(1);
        } else if at < self.selected {
            self.selected -= 1;
        }
        if self.terms.is_empty() {
            self._server.take();
            cx.quit();
            return;
        }
        if let (Some(window), Some(current)) = (self.window, self.terms.get(self.selected).cloned()) {
            let _ = window.update(cx, |_, window, cx| { let handle = current.read(cx).focus_handle(); window.focus(&handle, cx) });
        }
        cx.notify();
    }

    fn close_all(&mut self, cx: &mut Context<Self>) {
        for term in &self.terms {
            term.update(cx, |t, _| t.stop());
        }
        self._server.take();
        cx.quit();
    }

    fn pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(term) = self.terms.get(at) {
            self.selected = at;
            { let handle = term.read(cx).focus_handle(); window.focus(&handle, cx) };
            cx.notify();
        }
    }

    /// The tab at, picked from a terminal's key (its window's taken outside the terminal's update).
    fn pick_soon(&mut self, at: usize, cx: &mut Context<Self>) {
        self.selected = at;
        let (Some(window), Some(term)) = (self.window, self.terms.get(at).cloned()) else { return cx.notify() };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| { let handle = term.read(cx).focus_handle(); window.focus(&handle, cx) });
        });
        cx.notify();
    }

    fn find(&self, id: &str, cx: &App) -> Result<Entity<Terminal>, String> {
        self.terms
            .iter()
            .find(|t| t.read(cx).id == id)
            .cloned()
            .ok_or_else(|| format!("no terminal {id} (list_terminals: the ones there are)"))
    }

    fn take(&mut self, call: Call, cx: &mut Context<Self>) {
        let request = match call.request.clone() {
            Ok(request) => request,
            Err(why) => return call.fail(why),
        };
        let bot = request.bot.clone();
        let found = |this: &Self, id: &str, cx: &mut Context<Self>| {
            let term = this.find(id, cx)?;
            term.update(cx, |t, cx| t.touched(bot.as_ref(), cx));
            Ok::<_, String>(term)
        };
        match request.op {
            Op::Info => call.answer(&InfoReply {
                pid: std::process::id(),
                app: "multiplex".into(),
                opens: true,
            }),
            Op::List { query } => {
                let out = self
                    .terms
                    .iter()
                    .filter_map(|t| link::listed(t.read(cx) as &dyn Screen, "multiplex", &query))
                    .collect();
                call.answer(&ListReply { terminals: out });
            }
            Op::Open { argv, cwd, title, show } => {
                let term = self.open(argv, cwd, title, show, cx);
                term.update(cx, |t, cx| {
                    t.touched(bot.as_ref(), cx);
                    t.output_from = Some(0);
                });
                self.wait(Pending::settle(true, true, "multiplex"), term, call, cx);
            }
            Op::Read { terminal, above } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let t = term.read(cx);
                    call.answer(&ReadReply {
                        info: link::info(t, "multiplex"),
                        screen: link::screen(t, above),
                    });
                }
                Err(why) => call.fail(why),
            },
            Op::Type { terminal, text, enter } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let typed = term.update(cx, |t, _| {
                        let row = (enter || text.ends_with(['\n', '\r'])).then(|| link::answer_row(t, &text)).flatten();
                        t.output_from = row;
                        t.type_bytes(&link::typed_bytes(&text, enter))
                    });
                    match typed {
                        Ok(()) => self.wait(Pending::settle(false, false, "multiplex"), term, call, cx),
                        Err(why) => call.fail(why),
                    }
                }
                Err(why) => call.fail(why),
            },
            Op::Key { terminal, bytes } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let typed = term.update(cx, |t, _| {
                        t.output_from = None;
                        t.type_bytes(bytes.as_bytes())
                    });
                    match typed {
                        Ok(()) => self.wait(Pending::settle(false, false, "multiplex"), term, call, cx),
                        Err(why) => call.fail(why),
                    }
                }
                Err(why) => call.fail(why),
            },
            Op::Wait { terminal, pattern, quiet, timeout } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let t = term.read(cx);
                    let pending = Pending::wait(t, pattern.as_deref(), quiet, timeout, t.output_from);
                    self.wait(pending, term, call, cx);
                }
                Err(why) => call.fail(why),
            },
            Op::Close { terminal } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let id = term.read(cx).id.clone();
                    call.answer(&CloseReply { closed: id });
                    term.update(cx, |t, cx| t.close(cx));
                }
                Err(why) => call.fail(why),
            },
        }
    }

    fn wait(&mut self, pending: Pending, term: Entity<Terminal>, call: Call, cx: &mut Context<Self>) {
        self.pending.push((pending, term, call));
        if self.checking {
            return;
        }
        self.checking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                let more = this
                    .update(cx, |this, cx| {
                        let all = std::mem::take(&mut this.pending);
                        for (pending, term, call) in all {
                            match pending.check(term.read(cx) as &dyn Screen) {
                                Some(reply) => call.answer(&reply),
                                None => {
                                    term.update(cx, |t, cx| {
                                        if t.bot.is_some() {
                                            t.glow_on(None, cx);
                                        }
                                    });
                                    this.pending.push((pending, term, call));
                                }
                            }
                        }
                        let more = !this.pending.is_empty();
                        this.checking = more;
                        more
                    })
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        })
        .detach();
    }
}

struct WindowView {
    app: Entity<Multiplex>,
}

impl Render for WindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let viewport = window.viewport_size();
        let gap = frontend_px("gap.inside");
        let bar_h = 34.;
        self.app.update(cx, |app, _| {
            if let Some(b) = app.backdrop.as_mut() {
                b.show(frontend_gpui::scene::View {
                    size: (f32::from(viewport.width).max(1.) as u32, f32::from(viewport.height).max(1.) as u32),
                    shot: baude_scene::Shot::Chat,
                    stage: Some(baude_scene::Rect {
                        x: gap,
                        y: bar_h,
                        width: f32::from(viewport.width) - 2. * gap,
                        height: f32::from(viewport.height) - bar_h - gap,
                    }),
                    frost: Vec::new(),
                    items: Vec::new(),
                });
            }
        });
        let app = self.app.read(cx);
        let terms = app.terms.clone();
        let selected = app.selected;
        let frame = app.frame.clone();
        let dress = app.dress.clone();
        let current = terms.get(selected).cloned();
        let host = current.as_ref().map(|t| t.read(cx).host_label()).unwrap_or_default();
        let ink = theme.foreground;
        let head_ink = dress.header_ink.unwrap_or(ink);
        let app_entity = self.app.clone();
        let new_tab = Button::new("new-tab")
            .ghost()
            .icon(gpui_kit::Icon::empty().path("adwaita/tab-new-symbolic.svg"))
            .tooltip(say("browser.new_tab", &[]))
            .on_click(move |_, _, cx| {
                app_entity.update(cx, |this, cx| {
                    this.open(None, None, None, true, cx);
                });
            });
        let heading = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(match &dress.title_font {
                // (a theme's title font, over its scene: 1.5em, not bold)
                Some(font) => div().text_color(head_ink).font_family(font.clone()).text_size(px(21.)).child("Multiplex"),
                None => div().text_color(head_ink).font_weight(gpui::FontWeight::BOLD).text_size(theme.font_size).child("Multiplex"),
            })
            .when(!host.is_empty(), |el| {
                let sub = if dress.header_ink.is_some() { head_ink } else { theme.muted_foreground };
                el.child(div().text_color(sub).text_size(px(12.)).child(host.clone()))
            });
        let bar = frontend_gpui::header::Header::new().start(new_tab).title(heading);
        let strip = (terms.len() > 1).then(|| {
            let mut strip = div().flex().flex_row().w_full().h(px(34.)).gap(px(2.)).p(px(3.));
            for (i, term) in terms.iter().enumerate() {
                let label = term.read(cx).label();
                let picked = i == selected;
                let app = self.app.clone();
                let close_app = self.app.clone();
                let closing = term.clone();
                strip = strip.child(
                    div()
                        .id(("tab", i))
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .relative()
                        .rounded(px(6.))
                        .px(px(28.))
                        .text_size(if dress.title_font.is_some() { px(16.25) } else { theme.font_size })
                        .when_some(dress.title_font.clone(), |el, font| el.font_family(font))
                        .text_color(ink)
                        .when(picked, |el| el.bg(ink.opacity(0.1)))
                        .hover(|el| el.bg(ink.opacity(0.07)))
                        .child(div().truncate().child(label))
                        .when(picked, |el| el.child(
                            div()
                                .id(("close", i))
                                .absolute()
                                .right(px(6.))
                                .size(px(20.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|el| el.bg(ink.opacity(0.1)))
                                .child(gpui_kit::Icon::empty().path("adwaita/window-close-symbolic.svg").size(px(14.)).text_color(ink))
                                .cursor_pointer().on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    close_app.update(cx, |this, cx| this.close_tab(&closing, cx));
                                }),
                        ))
                        .on_click(move |_, window, cx| app.update(cx, |this, cx| this.pick(i, window, cx))),
                );
            }
            strip
        });
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .when(frame.is_none(), |el| el.bg(theme.background))
            .text_color(ink)
            .children(frame.map(|f| {
                gpui::img(gpui::ImageSource::Render(f)).absolute().inset_0().size_full().object_fit(gpui::ObjectFit::Fill)
            }))
            .child(bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .mx(px(gap))
                    .mb(px(gap))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.list)
                    .overflow_hidden()
                    .children(strip)
                    .children(current.map(|t| div().flex_1().min_h_0().child(t))),
            )
    }
}

fn frontend_px(path: &str) -> f32 {
    baude_theme::css_template(&format!("{{{path}}}"))
        .ok()
        .and_then(|v| v.strip_suffix("px").and_then(|n| n.parse().ok()))
        .unwrap_or(6.0)
}
