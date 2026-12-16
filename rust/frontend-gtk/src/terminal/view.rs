//! ☰ → Terminal (terminalpane.TerminalView): over Baude's (or Record's) window as the other ☰ views are, tabs of terminals each run
//! on a host by its host process and drawn here, a new one on the host picked in the window's host dropdown; or out in
//! a window of their own (TerminalWindow: Multiplex's look), put back over the window when that's closed. Closed, its
//! terminals keep running (on their hosts) and are there again when it opens; the last one's closing closes it.

use std::{cell::RefCell, rc::Rc};

use client_core::{
    connection::{Endpoint, Identity},
    copy::say,
};
use gtk::{gdk, glib, pango, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;
use adw::prelude::*;

use super::{Hosted, Pane, Run, Term};
use crate::app::Shell;

/// The hosts a window's terminals go on: the one picked (by its key), and what a terminal on one runs (attach: the id
/// of one running there).
pub struct Hosts {
    pub picked: Box<dyn Fn() -> Option<String>>,
    pub run: Box<dyn Fn(&str, Option<String>) -> Option<Run>>,
}

pub struct TerminalView {
    pub root: gtk::Box,
    hosts: Rc<Hosts>,
    body: gtk::Box,
    handle: gtk::WindowHandle,
    host_label: gtk::Label,
    pub pane: Rc<Pane>,
    window: glib::WeakRef<adw::ApplicationWindow>,
    /// Out in a window of its own.
    out: RefCell<Option<Rc<OutWindow>>>,
    focus_back: RefCell<Option<Box<dyn Fn()>>>,
}

thread_local! {
    static VIEW: RefCell<Option<Rc<TerminalView>>> = const { RefCell::new(None) };
}

/// ☰ → Terminal (and its host caret) opens the view on this window.
pub fn register(shell: &Rc<Shell>) {
    let (picked, run) = (Rc::downgrade(shell), Rc::downgrade(shell));
    let hosts = Hosts {
        picked: Box::new(move || picked.upgrade().and_then(|shell| picked_host(&shell))),
        run: Box::new(move |key, attach| hosted(&*run.upgrade()?, key, attach)),
    };
    let weak = Rc::downgrade(shell);
    let focus_back = move || {
        if let Some(shell) = weak.upgrade() {
            shell.chat().input.grab_focus();
        }
    };
    let view = TerminalView::new(&shell.window, hosts, focus_back);
    shell.host.add_overlay(&view.root);
    VIEW.with(|v| *v.borrow_mut() = Some(Rc::clone(&view)));
    let weak = Rc::downgrade(&view);
    crate::main_menu::register_view(
        client_core::main_menu::Action::Terminal,
        Rc::new(move |_, host| {
            if let Some(view) = weak.upgrade() {
                view.open(host);
            }
        }),
    );
}

/// The view, once registered (scenes).
pub fn view() -> Option<Rc<TerminalView>> {
    VIEW.with(|v| v.borrow().clone())
}

/// The scenes': the view opened on this machine's host, typed (text and Enter) once it's open; moved out to a window
/// of its own when the scene terminal-window asks.
pub fn scene(shell: &Rc<Shell>, typed: Option<&str>) {
    let Some(view) = view() else { return };
    view.open(None);
    if let (Some(term), Some(text)) = (view.pane.current(), typed) {
        let _ = term.type_bytes(format!("{text}\r").as_bytes());
    }
    if shell.scene.iter().any(|s| s == "terminal-window") {
        view.put_out();
    }
}

/// The window the terminals are out in, if they are (scenes' shots).
pub fn out_window() -> Option<gtk::Window> {
    let view = view()?;
    let out = view.out.borrow();
    Some(out.as_ref()?.window.clone().upcast())
}

/// What a new terminal on the host by key runs on: its endpoint, its name.
pub fn hosted_on(key: &str, name: String, endpoint: Endpoint, runtime: tokio::runtime::Handle, attach: Option<String>) -> Run {
    Run::Hosted(Hosted {
        key: key.to_owned(),
        name,
        endpoint,
        identity: Identity::default(),
        runtime,
        argv: None,
        cwd: None,
        attach,
    })
}

/// What a new terminal on the host by key runs on (☰ → Docker's and Kubernetes' shells, their argv set after).
pub fn hosted_run(shell: &Shell, key: &str) -> Option<Run> {
    hosted(shell, key, None)
}

pub(crate) fn hosted(shell: &Shell, key: &str, attach: Option<String>) -> Option<Run> {
    hosted_on_network(&shell.network, key, attach)
}

/// What a new terminal on the host by key runs on, from the network alone (a view in Record's window: B-67).
pub fn hosted_run_on(network: &client_core::network::Network, key: &str) -> Option<Run> {
    hosted_on_network(network, key, None)
}

fn hosted_on_network(network: &client_core::network::Network, key: &str, attach: Option<String>) -> Option<Run> {
    hosted_in(network, key, attach, tokio::runtime::Handle::current())
}

/// A terminal on the host by key, from the network, its calls on `runtime` (Record's ☰ → Terminal on a host: C-781).
pub fn hosted_in(
    network: &client_core::network::Network,
    key: &str,
    attach: Option<String>,
    runtime: tokio::runtime::Handle,
) -> Option<Run> {
    let (address, name) = network.read(|app| {
        let remote = app.hosts.remotes.get(key)?;
        let name = if remote.mine() {
            client_core::terminal::this_name()
        } else {
            remote.label().unwrap_or(&remote.key).to_owned()
        };
        Some((remote.address.clone(), name))
    })?;
    let endpoint = Endpoint::try_from(address).ok()?;
    Some(hosted_on(key, name, endpoint, runtime, attach))
}

/// The host a new terminal goes on: the one picked in the window's host dropdown, else this machine's.
pub(crate) fn picked_host(shell: &Shell) -> Option<String> {
    shell.sidebar.new_host().or_else(|| shell.here())
}

/// The top bar of a view over the window (widgets.view_bar): on macOS room for the window's buttons over it.
fn view_bar() -> gtk::Box {
    let bar = gtk::Box::builder().spacing(6).margin_start(12).margin_end(10).margin_top(6).margin_bottom(6).build();
    if cfg!(target_os = "macos") {
        bar.append(&gtk::Box::builder().width_request(80).build());
    }
    bar
}

impl TerminalView {
    /// The view over window (put in its overlay by the caller); focus_back: where the keys go as it closes.
    pub fn new(window: &adw::ApplicationWindow, hosts: Hosts, focus_back: impl Fn() + 'static) -> Rc<Self> {
        let hosts = Rc::new(hosts);
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).visible(false).focusable(true).build();
        root.add_css_class("baude-frame");
        root.add_css_class("over-scene");
        let bar = view_bar();
        let title = gtk::Label::new(Some(&say("multiplex.terminal_menu", &[])));
        title.add_css_class("heading");
        bar.append(&title);
        let host_label = gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::End).build();
        host_label.add_css_class("dim-label");
        bar.append(&host_label);
        bar.append(&gtk::Box::builder().hexpand(true).build());
        let new = gtk::Button::builder().icon_name("tab-new-symbolic").tooltip_text(say("browser.new_tab", &[])).build();
        let out = gtk::Button::builder().icon_name("window-new-symbolic").tooltip_text(say("common.move_out", &[])).build();
        for b in [&new, &out] {
            b.add_css_class("flat");
            bar.append(b);
        }
        let close = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(say("images.close", &[])).build();
        close.add_css_class("circular");
        bar.append(&close);
        let handle = gtk::WindowHandle::builder().child(&bar).build();
        root.append(&handle);
        let made = Rc::clone(&hosts);
        let pane = Pane::new(
            move || {
                let key = (made.picked)()?;
                Some(((made.run)(&key, None)?, None))
            },
            true,
        );
        let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).vexpand(true).build();
        body.append(&pane.root);
        crate::widgets::inside(&body);
        root.append(&body);
        let view = Rc::new(Self {
            root,
            body,
            handle,
            host_label,
            pane,
            hosts,
            window: window.downgrade(),
            out: RefCell::new(None),
            focus_back: RefCell::new(Some(Box::new(focus_back))),
        });
        let weak = Rc::downgrade(&view);
        *view.pane.changed.borrow_mut() = Some(Rc::new(move || {
            if let Some(view) = weak.upgrade() {
                view.show_host();
            }
        }));
        let weak = Rc::downgrade(&view);
        *view.pane.empty.borrow_mut() = Some(Rc::new(move || {
            if let Some(view) = weak.upgrade() {
                view.emptied();
            }
        }));
        let weak = Rc::downgrade(&view);
        new.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.pane.open();
            }
        });
        let weak = Rc::downgrade(&view);
        out.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.put_out();
            }
        });
        let weak = Rc::downgrade(&view);
        close.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.close();
            }
        });
        // (Esc the terminal didn't take: none does, so only with it unfocused)
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&view);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(view) = weak.upgrade()
            {
                view.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        view.root.add_controller(keys);
        let weak = Rc::downgrade(&view);
        window.connect_close_request(move |_| {
            if let Some(view) = weak.upgrade() {
                view.window_closing();
            }
            glib::Propagation::Proceed
        });
        view
    }

    /// Its window's closing: its terminals ended with it, or, out in a window of their own, they carry on there and
    /// end as that's closed.
    fn window_closing(&self) {
        *self.pane.changed.borrow_mut() = None;
        *self.pane.empty.borrow_mut() = None;
        match self.out.borrow_mut().take() {
            Some(out) => {
                *out.back.borrow_mut() = Some(Box::new(|pane: &Rc<Pane>| {
                    *pane.empty.borrow_mut() = None;
                    pane.close_all();
                }));
                // (out kept by this till its window's closed, which takes this away: back's)
                *self.pane.empty.borrow_mut() = Some(Rc::new(move || out.window.close()));
            }
            None => self.pane.close_all(),
        }
    }

    fn show_host(&self) {
        self.host_label.set_label(&self.pane.host_shown());
    }

    /// In a split the frame owns the header and the shared edges.
    pub(crate) fn take_frame_header(&self) -> gtk::WindowHandle {
        self.root.remove(&self.handle);
        self.body.set_margin_start(0);
        self.body.set_margin_end(0);
        self.body.set_margin_bottom(0);
        self.body.remove_css_class("baude-inside");
        self.body.remove_css_class("baude-under-bar");
        self.handle.clone()
    }

    /// Shown (or, out, its window brought up) on a terminal of yours on host (the one picked, if none).
    pub fn open(self: &Rc<Self>, host: Option<String>) {
        self.shown();
        if let Some(key) = host.or_else(|| (self.hosts.picked)()) {
            self.on_host(&key);
        }
    }

    fn shown(&self) {
        match &*self.out.borrow() {
            Some(out) => out.window.present(),
            None => self.root.set_visible(true),
        }
    }

    /// A terminal of yours on the host by key shown: the one shown if it's that, else another there, else a new one.
    /// Yours: opened here (not one attached to), no Bot at its tools, its program still running.
    fn on_host(self: &Rc<Self>, key: &str) {
        let yours = |term: &Term| {
            term.host_key() == Some(key)
                && term.attached_to().is_none()
                && term.bot.borrow().is_none()
                && term.status.get().is_none()
                && !term.stopped()
        };
        if let Some(current) = self.pane.current()
            && yours(&current)
        {
            return self.pane.focus();
        }
        if let Some(term) = self.pane.terms().into_iter().find(|t| yours(t)) {
            return self.pane.pick(&term);
        }
        if let Some(run) = (self.hosts.run)(key, None) {
            self.pane.open_run(run, None);
        }
    }

    /// Shown on the terminal id on the host by key: its tab, or one attached to it.
    pub fn show(self: &Rc<Self>, key: &str, id: &str) {
        self.shown();
        let there = self.pane.terms().into_iter().find(|t| t.host_key() == Some(key) && t.host_id.borrow().as_deref() == Some(id));
        match there {
            Some(term) => self.pane.pick(&term),
            None => {
                if let Some(run) = (self.hosts.run)(key, Some(id.to_owned())) {
                    self.pane.open_run(run, None);
                }
            }
        }
    }

    pub fn close(&self) {
        self.root.set_visible(false);
        if let Some(back) = &*self.focus_back.borrow() {
            back();
        }
    }

    fn emptied(self: &Rc<Self>) {
        let out = self.out.borrow_mut().take();
        if let Some(out) = out {
            out.back.borrow_mut().take();
            out.window.close();
            if self.pane.root.parent().is_none() {
                self.body.append(&self.pane.root);
            }
        }
        self.close();
    }

    /// Out to a window of its own (Multiplex's look); closed, it's put back here.
    fn put_out(self: &Rc<Self>) {
        let Some(app) = self.window.upgrade().and_then(|w| w.application()) else { return };
        let Ok(app) = app.downcast::<adw::Application>() else { return };
        self.body.remove(&self.pane.root);
        let weak = Rc::downgrade(self);
        let out = OutWindow::new(&app, &self.pane, None);
        *out.back.borrow_mut() = Some(Box::new(move |pane: &Rc<Pane>| {
            if let Some(view) = weak.upgrade() {
                view.out.borrow_mut().take();
                view.body.append(&pane.root);
                view.root.set_visible(true);
                pane.focus();
            }
        }));
        *self.out.borrow_mut() = Some(Rc::clone(&out));
        self.close();
        out.window.present();
    }
}

type Back = RefCell<Option<Box<dyn Fn(&Rc<Pane>)>>>;

/// The terminals in a window of their own, Multiplex's to look at (terminalpane.TerminalWindow: its frame, its logo,
/// "Multiplex" over the picked terminal's host, a New tab button). back(pane): it's closed, the pane put back where it
/// came from. Multiplex's own window is one.
pub struct OutWindow {
    pub window: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    holder: gtk::Box,
    heading: adw::WindowTitle,
    pane: Rc<Pane>,
    pub back: Back,
}

impl OutWindow {
    pub fn new(app: &adw::Application, pane: &Rc<Pane>, size: Option<(i32, i32)>) -> Rc<Self> {
        let (w, h) = size.unwrap_or((900, 580));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Multiplex")
            .default_width(w)
            .default_height(h)
            .icon_name("dev.baude.Multiplex")
            .build();
        let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        holder.add_css_class("skin-tabs");  // (a theme's art for its tabs: themeskin's)
        holder.append(&pane.root);
        crate::widgets::inside(&holder);
        let view = adw::ToolbarView::builder().content(&holder).build();
        view.add_css_class("baude-frame");
        let new = gtk::Button::builder().icon_name("tab-new-symbolic").tooltip_text(say("browser.new_tab", &[])).build();
        let head = adw::HeaderBar::new();
        head.pack_start(&new);
        let heading = adw::WindowTitle::new("Multiplex", "");
        head.set_title_widget(Some(&heading));
        view.add_top_bar(&head);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&crate::scene::window(&window, &view, &holder)));  // (a theme's scene behind it)
        window.set_content(Some(&toasts));
        let out = Rc::new(Self { window, toasts, holder, heading, pane: Rc::clone(pane), back: RefCell::new(None) });
        let weak = Rc::downgrade(pane);
        new.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.open();
            }
        });
        // (its own: the view it came from may be gone)
        let weak = Rc::downgrade(&out);
        let picked = pane.tabs.connect_selected_page_notify(move |_| {
            if let Some(out) = weak.upgrade() {
                out.show_host();
            }
        });
        let picked = RefCell::new(Some(picked));
        let weak = Rc::downgrade(&out);
        out.window.connect_close_request(move |_| {
            if let Some(out) = weak.upgrade() {
                if let Some(id) = picked.borrow_mut().take() {
                    out.pane.tabs.disconnect(id);
                }
                if out.pane.root.parent().as_ref() == Some(out.holder.upcast_ref()) {
                    out.holder.remove(&out.pane.root);
                }
                let back = out.back.borrow_mut().take();
                if let Some(back) = back {
                    back(&out.pane);
                }
            }
            glib::Propagation::Proceed
        });
        out.show_host();
        out
    }

    /// Its bar names the host the terminal picked runs on (BaudeInternal#444).
    pub fn show_host(&self) {
        self.heading.set_subtitle(&self.pane.host_shown());
    }
}
