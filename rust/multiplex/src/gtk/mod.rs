//! Multiplex in gtk-rs: its window (terminalpane.TerminalWindow's look: the frame, "Multiplex" over the picked
//! terminal's host, a New tab button), its tabs (an Adw.TabBar only with more than one, as Emission's), a VTE
//! terminal each; and the requests of Bots' terminal tools, answered from its terminals.

mod term;

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    process::ExitCode,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use client_core::{
    copy::say,
    terminal::link::{self, Call, Op, Pending, Screen},
};
use frontend_gtk::{style::Style, widgets::px};
use gtk::{gio, glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;
use adw::prelude::*;
use serde_json::{Value, json};
pub use term::Term;

use crate::{APP_ID, Launch};

static THEMED: AtomicBool = AtomicBool::new(false);

/// A theme other than Default is drawn (its window colours are the terminals' then).
pub fn themed() -> bool {
    THEMED.load(Ordering::Relaxed)
}

const CSS: &str = "vte-terminal { padding: 6px 10px; }";

struct Window {
    window: adw::ApplicationWindow,
    tabs: adw::TabView,
    heading: adw::WindowTitle,
}

struct App {
    app: adw::Application,
    launch: Launch,
    window: RefCell<Option<Window>>,
    terms: RefCell<Vec<Rc<Term>>>,
    n: Cell<u32>,
    pending: RefCell<Vec<(Pending, Rc<Term>, Call)>>,
    checking: Cell<bool>,
    _style: RefCell<Option<Style>>,
    _server: RefCell<Option<link::Server>>,
}

pub fn run(launch: Launch) -> ExitCode {
    client_core::fonts::setup_fontconfig("JetBrains Mono");
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::NON_UNIQUE).build();
    let state: Rc<RefCell<Option<Rc<App>>>> = Rc::default();
    {
        let state = Rc::clone(&state);
        let launch = launch.clone();
        app.connect_startup(move |app| {
            glib::set_application_name("Multiplex");
            let me = Rc::new(App {
                app: app.clone(),
                launch: launch.clone(),
                window: RefCell::new(None),
                terms: RefCell::new(Vec::new()),
                n: Cell::new(0),
                pending: RefCell::new(Vec::new()),
                checking: Cell::new(false),
                _style: RefCell::new(None),
                _server: RefCell::new(None),
            });
            me.startup();
            *state.borrow_mut() = Some(me);
        });
    }
    {
        let state = Rc::clone(&state);
        app.connect_activate(move |_| {
            if let Some(me) = &*state.borrow()
                && !me.launch.empty
            {
                let launch = me.launch.clone();
                me.open((!launch.command.is_empty()).then_some(launch.command), Some(launch.cwd), launch.title, true);
            }
        });
    }
    let code = app.run_with_args::<&str>(&[]);
    if code == glib::ExitCode::SUCCESS { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

impl App {
    fn startup(self: &Rc<Self>) {
        match Style::new(self.launch.theme.as_deref(), self.launch.dark) {
            Ok(style) => *self._style.borrow_mut() = Some(style),
            Err(error) => eprintln!("multiplex: the theme: {error}"),
        }
        THEMED.store(self.launch.theme.is_some(), Ordering::Relaxed);
        if let Some(display) = gtk::gdk::Display::default() {
            let css = gtk::CssProvider::new();
            css.load_from_string(CSS);
            gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            app_icon(&display);
        }
        // (started for a Bot with nothing in it yet: kept till its first tab, and its last's closing)
        std::mem::forget(self.app.hold());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        #[cfg(unix)]
        match link::Server::listen(tx) {
            Ok(server) => *self._server.borrow_mut() = Some(server),
            Err(error) => eprintln!("multiplex: Bots can't reach its terminals: {error}"),
        }
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(call) = rx.recv().await {
                let Some(me) = me.upgrade() else { break };
                me.take(call);
            }
        });
        if self.launch.empty {
            let me = Rc::downgrade(self);
            glib::timeout_add_seconds_local_once(60, move || {
                if let Some(me) = me.upgrade()
                    && me.window.borrow().is_none()
                {
                    me.app.quit();
                }
            });
        }
    }

    fn window(self: &Rc<Self>) -> (adw::ApplicationWindow, adw::TabView) {
        if let Some(w) = &*self.window.borrow() {
            return (w.window.clone(), w.tabs.clone());
        }
        let (w, h) = self.launch.size.unwrap_or((900, 580));
        let window = adw::ApplicationWindow::builder()
            .application(&self.app)
            .title("Multiplex")
            .default_width(w)
            .default_height(h)
            .icon_name(APP_ID)
            .build();
        let tabs = adw::TabView::builder().hexpand(true).vexpand(true).build();
        let bar = adw::TabBar::builder().view(&tabs).autohide(true).build();
        let pane = gtk::Box::new(gtk::Orientation::Vertical, 0);
        pane.set_hexpand(true);
        pane.set_vexpand(true);
        pane.append(&bar);
        pane.append(&tabs);
        let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        holder.add_css_class("skin-tabs");
        holder.append(&pane);
        inside(&holder);
        let view = adw::ToolbarView::builder().content(&holder).build();
        view.add_css_class("baude-frame");
        let new = gtk::Button::builder().icon_name("tab-new-symbolic").tooltip_text(say("browser.new_tab", &[])).build();
        let head = adw::HeaderBar::new();
        head.pack_start(&new);
        let heading = adw::WindowTitle::new("Multiplex", "");
        head.set_title_widget(Some(&heading));
        view.add_top_bar(&head);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&frontend_gtk::scene::window(&window, &view, &holder)));  // (a theme's scene behind it)
        window.set_content(Some(&toasts));
        let me = Rc::downgrade(self);
        new.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.open(None, None, None, true);
            }
        });
        let me = Rc::downgrade(self);
        let new_tab = move || {
            if let Some(me) = me.upgrade() {
                me.open(None, None, None, true);
            }
        };
        let picked = tabs.clone();
        let close_current = move || {
            if let Some(page) = picked.selected_page() {
                picked.close_page(&page);
            }
        };
        term::shortcuts(&pane, vec![("t", Box::new(new_tab)), ("w", Box::new(close_current))]);
        let me = Rc::downgrade(self);
        tabs.connect_close_page(move |tabs, page| {
            if let Some(me) = me.upgrade() {
                me.closing(tabs, page);
            }
            glib::Propagation::Stop
        });
        let me = Rc::downgrade(self);
        tabs.connect_selected_page_notify(move |_| {
            if let Some(me) = me.upgrade() {
                me.picked();
            }
        });
        let me = Rc::downgrade(self);
        window.connect_close_request(move |_| {
            if let Some(me) = me.upgrade() {
                for term in me.terms.borrow().iter() {
                    term.stop();
                }
                me._server.borrow_mut().take();
                me.app.quit();
            }
            glib::Propagation::Proceed
        });
        *self.window.borrow_mut() = Some(Window { window: window.clone(), tabs: tabs.clone(), heading });
        (window, tabs)
    }

    /// A new tab running argv (the user's shell if none) in cwd: its terminal.
    fn open(self: &Rc<Self>, argv: Option<Vec<String>>, cwd: Option<PathBuf>, title: Option<String>, show: bool) -> Rc<Term> {
        let (window, tabs) = self.window();
        self.n.set(self.n.get() + 1);
        let id = format!("{}.{}", std::process::id(), self.n.get());
        let cwd = cwd.unwrap_or_else(|| self.launch.cwd.clone());
        let term = Term::new(id, argv.unwrap_or_default(), cwd, title);
        {
            let mut hooks = term.hooks.borrow_mut();
            let me = Rc::downgrade(self);
            hooks.exited = Some(Box::new(move |term| {
                if let Some(me) = me.upgrade() {
                    if term.kept_to_read() { me.titled(term) } else { me.finish(term) }
                }
            }));
            let me = Rc::downgrade(self);
            hooks.titled = Some(Box::new(move |term| {
                if let Some(me) = me.upgrade() {
                    me.titled(term);
                }
            }));
            let me = Rc::downgrade(self);
            hooks.closed = Some(Box::new(move |term| {
                if let Some(me) = me.upgrade() {
                    me.finish(term);
                }
            }));
        }
        self.terms.borrow_mut().push(Rc::clone(&term));
        let page = tabs.append(&term.root);
        page.set_title(&term.label());
        page.set_tooltip(&term.host_label());
        tabs.set_selected_page(&page);
        term.vte.grab_focus();
        if show || !window.is_visible() {
            window.present();
        }
        self.picked();
        term
    }

    fn page_of(&self, term: &Term) -> Option<adw::TabPage> {
        let w = self.window.borrow();
        let tabs = &w.as_ref()?.tabs;
        (0..tabs.n_pages()).map(|i| tabs.nth_page(i)).find(|p| p.child() == term.root.clone().upcast::<gtk::Widget>())
    }

    fn titled(&self, term: &Term) {
        if let Some(page) = self.page_of(term) {
            page.set_title(&term.label());
        }
    }

    fn finish(&self, term: &Term) {
        if let Some(page) = self.page_of(term) {
            let tabs = self.window.borrow().as_ref().map(|w| w.tabs.clone());
            if let Some(tabs) = tabs {
                tabs.close_page(&page);
            }
        }
    }

    fn closing(&self, tabs: &adw::TabView, page: &adw::TabPage) {
        let child = page.child();
        let found = self.terms.borrow().iter().position(|t| t.root.clone().upcast::<gtk::Widget>() == child);
        if let Some(at) = found {
            let term = self.terms.borrow_mut().remove(at);
            *term.hooks.borrow_mut() = term::Hooks::default();
            term.stop();
        }
        tabs.close_page_finish(page, true);
        if tabs.n_pages() == 0 {
            if let Some(w) = self.window.borrow_mut().take() {
                w.window.destroy();
            }
            self._server.borrow_mut().take();
            self.app.quit();
        }
    }

    fn current(&self) -> Option<Rc<Term>> {
        let w = self.window.borrow();
        let child = w.as_ref()?.tabs.selected_page()?.child();
        self.terms.borrow().iter().find(|t| t.root.clone().upcast::<gtk::Widget>() == child).cloned()
    }

    /// Its bar names the host the picked terminal runs on (BaudeInternal#444); the picked one has the keys.
    fn picked(&self) {
        let current = self.current();
        if let Some(w) = &*self.window.borrow() {
            w.heading.set_subtitle(&current.as_ref().map(|t| t.host_label()).unwrap_or_default());
        }
        if let Some(term) = current {
            term.vte.grab_focus();
        }
    }

    fn find(&self, id: &str) -> Result<Rc<Term>, String> {
        self.terms
            .borrow()
            .iter()
            .find(|t| t.id == id)
            .cloned()
            .ok_or_else(|| format!("no terminal {id} (list_terminals: the ones there are)"))
    }

    /// A Bot's request, answered from the terminals here.
    fn take(self: &Rc<Self>, call: Call) {
        let request = match call.request.clone() {
            Ok(request) => request,
            Err(why) => return call.fail(why),
        };
        let bot = request.bot.as_ref();
        match request.op {
            Op::Info => call.answer(json!({"pid": std::process::id(), "app": "multiplex", "opens": true})),
            Op::List { query } => {
                let terms = self.terms.borrow();
                let out: Vec<Value> =
                    terms.iter().filter_map(|t| link::listed(t.as_ref(), "multiplex", &query)).map(Value::Object).collect();
                call.answer(json!({"terminals": out}));
            }
            Op::Open { argv, cwd, title, show } => {
                let term = self.open(argv, cwd, title, show);
                term.touched(bot);
                term.output_from.set(Some(0));
                self.wait(Pending::settle(true, true, "multiplex"), term, call);
            }
            Op::Read { terminal, above } => match self.find(&terminal) {
                Ok(term) => {
                    term.touched(bot);
                    let mut out = link::info(term.as_ref(), "multiplex");
                    out.extend(link::screen(term.as_ref(), above));
                    call.answer(Value::Object(out));
                }
                Err(why) => call.fail(why),
            },
            Op::Type { terminal, text, enter } => match self.find(&terminal) {
                Ok(term) => {
                    term.touched(bot);
                    let row = (enter || text.ends_with(['\n', '\r'])).then(|| link::answer_row(term.as_ref(), &text)).flatten();
                    term.output_from.set(row);
                    match term.type_bytes(&link::typed_bytes(&text, enter)) {
                        Ok(()) => self.wait(Pending::settle(false, false, "multiplex"), term, call),
                        Err(why) => call.fail(why),
                    }
                }
                Err(why) => call.fail(why),
            },
            Op::Key { terminal, bytes } => match self.find(&terminal) {
                Ok(term) => {
                    term.touched(bot);
                    term.output_from.set(None);
                    match term.type_bytes(bytes.as_bytes()) {
                        Ok(()) => self.wait(Pending::settle(false, false, "multiplex"), term, call),
                        Err(why) => call.fail(why),
                    }
                }
                Err(why) => call.fail(why),
            },
            Op::Wait { terminal, pattern, quiet, timeout } => match self.find(&terminal) {
                Ok(term) => {
                    term.touched(bot);
                    let pending = Pending::wait(term.as_ref(), pattern.as_deref(), quiet, timeout, term.output_from.get());
                    self.wait(pending, term, call);
                }
                Err(why) => call.fail(why),
            },
            Op::Close { terminal } => match self.find(&terminal) {
                Ok(term) => {
                    term.touched(bot);
                    call.answer(json!({"closed": term.id}));
                    term.close();
                }
                Err(why) => call.fail(why),
            },
        }
    }

    /// call answered once pending has its answer from term, checked every 50 ms (the terminal glowing meanwhile).
    fn wait(self: &Rc<Self>, pending: Pending, term: Rc<Term>, call: Call) {
        self.pending.borrow_mut().push((pending, term, call));
        if self.checking.replace(true) {
            return;
        }
        let me = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(me) = me.upgrade() else { return glib::ControlFlow::Break };
            let all = std::mem::take(&mut *me.pending.borrow_mut());
            let mut still = Vec::new();
            for (pending, term, call) in all {
                match pending.check(term.as_ref() as &dyn Screen) {
                    Some(reply) => call.answer(reply),
                    None => {
                        if term.bot.borrow().is_some() {
                            term.glow_on(None);
                        }
                        still.push((pending, term, call));
                    }
                }
            }
            let done = still.is_empty();
            me.pending.borrow_mut().extend(still);
            if done && me.pending.borrow().is_empty() {
                me.checking.set(false);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
}

/// The box the terminals are in, set into the frame (widgets.inside, under the bar).
fn inside(widget: &gtk::Box) {
    let gap = px("gap.inside");
    widget.add_css_class("baude-inside");
    widget.add_css_class("baude-under-bar");
    widget.set_overflow(gtk::Overflow::Hidden);
    widget.set_margin_start(gap);
    widget.set_margin_end(gap);
    widget.set_margin_bottom(gap);
}

/// Multiplex's logo by its app id, from an icon folder of its own (multiplex.themed_icon).
fn app_icon(display: &gtk::gdk::Display) {
    let Some(root) = client_core::fonts::bundled_dir().and_then(|d| d.parent().map(|p| p.join("multiplex-icons"))) else {
        return;
    };
    for (size, svg) in [
        ("scalable", include_str!("../../../../schema/icons/apps/multiplex.svg")),
        ("16x16", include_str!("../../../../schema/icons/apps/multiplex-16.svg")),
    ] {
        let path = root.join("hicolor").join(size).join("apps").join(format!("{APP_ID}.svg"));
        if std::fs::read_to_string(&path).ok().as_deref() != Some(svg) {
            let _ = std::fs::create_dir_all(path.parent().expect("a folder"));
            let _ = std::fs::write(&path, svg);
        }
    }
    gtk::IconTheme::for_display(display).add_search_path(&root);
    gtk::Window::set_default_icon_name(APP_ID);
}
