//! Multiplex in GPUI: its window (the frame, "Multiplex" over the picked terminal's host, a New tab button), its
//! tabs (a borderless strip only with more than one, as Emission's), a terminal each; and the requests of Bots'
//! terminal tools, answered from its terminals.


use std::{
    borrow::Cow,
    path::PathBuf,
    process::ExitCode,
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
use frontend_gpui::{
    term::{self, Run, Terminal},
    term_pane::{self, Pane, PaneEvent},
};

use crate::Launch;

pub fn run(launch: Launch) -> ExitCode {
    frontend_gpui::log_to_stderr();
    let package = match load_theme(launch.theme.as_deref()) {
        Ok(package) => package,
        Err(error) => {
            eprintln!("multiplex: the theme: {error}");
            return ExitCode::FAILURE;
        }
    };
    term::set_themed(launch.theme.is_some());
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
    /// Its tabs (Baude's ☰ → Terminal's are the same: frontend_gpui::term_pane).
    pane: Entity<Pane>,
    window: Option<gpui::WindowHandle<Root>>,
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
        let pane = cx.new(|_| Pane::default());
        let sub = cx.subscribe(&pane, |this, _, event: &PaneEvent, cx| match event {
            PaneEvent::NewTab => {
                this.open(None, None, None, true, cx);
            }
            // (its last tab closed: Multiplex goes)
            PaneEvent::Empty => {
                this._server.take();
                cx.quit();
            }
            PaneEvent::Changed => cx.notify(),
        });
        Self {
            launch,
            pane,
            window: None,
            pending: Vec::new(),
            checking: false,
            _server: server,
            _subscriptions: vec![sub],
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
            this.update(cx, |this, cx| {
                this.window = Some(window);
                this.opening = false;
                if let Some(path) = scene {
                    this.start_backdrop(path, cx);
                }
                this.pane.update(cx, |p, cx| p.set_window(Some(window.into()), cx));
                cx.notify();
            })
            .ok()?;
            let _ = window.update(cx, |_, window, _| window.activate_window());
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
        let cwd = cwd.unwrap_or_else(|| self.launch.cwd.clone());
        let run = Run::Local { argv: argv.unwrap_or_default(), cwd };
        let term = self.pane.update(cx, |p, cx| p.add(run, title, cx));
        if let Some(window) = window.filter(|_| show) {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        cx.notify();
        term
    }

    fn close_all(&mut self, cx: &mut Context<Self>) {
        self.pane.update(cx, |p, cx| p.stop_all(cx));
        self._server.take();
        cx.quit();
    }

    fn find(&self, id: &str, cx: &App) -> Result<Entity<Terminal>, String> {
        self.pane.read(cx).find(id, cx)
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
                let terms = self.pane.read(cx).terms.clone();
                let out = terms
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
        let pane = app.pane.clone();
        let frame = app.frame.clone();
        let dress = app.dress.clone();
        let current = pane.read(cx).current();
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
        let (strip, _) = term_pane::view(
            &pane,
            term_pane::StripLook {
                ink,
                font: dress.title_font.clone(),
                size: if dress.title_font.is_some() { px(16.25) } else { theme.font_size },
            },
            cx,
        );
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
