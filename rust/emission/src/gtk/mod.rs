//! Emission in gtk-rs (emissionwindow.Window): its window (the frame, the bars, its tabs: an Adw.TabBar only with
//! more than one), its pages on WebKitGTK 6.0, its profile (its lock, its socket, its tabs as it left them), a page's
//! prompts, downloads and Save as PDF…, and the requests its profile's socket brings (Control's, a Bot's tools').

mod chrome;
mod web;
mod xtest;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    process::ExitCode,
    rc::Rc,
    time::{Duration, Instant},
};

use adw::prelude::*;
use client_core::{
    copy::say,
    emission::{
        AGENT_IDLE_S, APP_ID, POLL_MS,
        address::{HOME_PAGE, address, download_path, downloads_folder, pdf_name},
        control::{Browser, Control, Fut, PageState, Web},
        history::{History, SHOWN},
        profiles::{
            self, DEFAULT, Profile, add_profile, blocks_tracking, data_home, forget_profile,
            hand_over, keep_pages, lock_profile, note_leftover, open_pages, pending_note,
            profile_id, profile_socket, rename_profile, set_blocks_tracking, unlock_profile,
        },
        protocol::{
            ControlRequest, Cookie, DownloadInfo, ErrorReply, InfoReply, OkReply, OpenRequest,
            PromptAnswer, PromptInfo, RequestHead,
        },
    },
    lines::{self, Asked},
};
use frontend_gtk::style::Style;
use gtk::{gio, glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;
use web::GtkWeb;
use webkit6::prelude::*;

use crate::Launch;
use chrome::Chrome;

/// A tab: its page, and where it's drawn.
struct Tab {
    id: String,
    page: adw::TabPage,
    web: Rc<GtkWeb>,
    last: RefCell<(PageState, f64)>,
    noted: RefCell<(String, String)>,
}

struct Waiting {
    about: PromptInfo,
    answer: Box<dyn FnOnce(&PromptAnswer)>,
    web: std::rc::Weak<GtkWeb>,
    dialog: Option<adw::AlertDialog>,
}

pub struct Window {
    window: adw::ApplicationWindow,
    chrome: Rc<Chrome>,
    view: adw::TabView,
    body: gtk::Box,
    banner: adw::Banner,
    shown_path: RefCell<Option<PathBuf>>,
    banner_gen: Cell<u32>,
    agent: bool,
    profile: RefCell<String>,
    profile_id: RefCell<String>,
    tabs: RefCell<Vec<Rc<Tab>>>,
    made: Cell<u32>,
    run: String,
    history: RefCell<History>,
    control: RefCell<Option<Rc<Control<Window>>>>,
    waiting: RefCell<HashMap<String, Waiting>>,
    downloads: RefCell<Vec<DownloadInfo>>,
    sockets: RefCell<HashMap<String, lines::Server>>,
    kept: Cell<bool>,
    open_said: RefCell<Option<(Vec<String>, usize, Option<String>)>>,
    leaving: RefCell<Option<String>>,
    switching: Cell<bool>,
    done: Cell<bool>,
    used: Cell<Instant>,
    note: RefCell<Option<String>>,
    reopened: RefCell<Option<String>>,
    status: RefCell<Option<adw::StatusPage>>,
}

pub fn run(launch: Launch) -> ExitCode {
    client_core::fonts::setup_fontconfig("JetBrains Mono");
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let style: Rc<RefCell<Option<Style>>> = Rc::default();
    let window: Rc<RefCell<Option<Rc<Window>>>> = Rc::default();
    {
        let style = Rc::clone(&style);
        let agent = launch.agent;
        let launch = launch.clone();
        app.connect_startup(move |_| {
            glib::set_application_name("Emission");
            if agent {
                return; // (never seen: no logo, no look)
            }
            match Style::new(launch.theme.as_deref(), launch.dark) {
                Ok(s) => *style.borrow_mut() = Some(s),
                Err(why) => eprintln!("emission: the look: {why}"),
            }
            if let Some(display) = gtk::gdk::Display::default() {
                frontend_gtk::widgets::app_icon(
                    &display,
                    APP_ID,
                    &[
                        (
                            "scalable",
                            include_str!("../../../../schema/icons/apps/emission.svg"),
                        ),
                        (
                            "16x16",
                            include_str!("../../../../schema/icons/apps/emission-16.svg"),
                        ),
                    ],
                );
            }
        });
    }
    {
        let window = Rc::clone(&window);
        app.connect_activate(move |app| {
            let w = Window::new(app, &launch);
            w.window.present();
            *window.borrow_mut() = Some(w);
        });
    }
    let status = app.run_with_args::<&str>(&[]);
    drop(style);
    if status == glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

impl Window {
    fn new(app: &adw::Application, launch: &Launch) -> Rc<Self> {
        let profile = launch.profile.clone();
        let pid = profile_id(&profile).unwrap_or_else(|| add_profile(&profile));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Emission")
            .default_width(launch.size.map_or(1280, |s| s.0))
            .default_height(launch.size.map_or(900, |s| s.1))
            .build();
        let chrome = Chrome::new(&profile);
        let view = adw::TabView::builder().vexpand(true).build();
        chrome.tab_bar.set_view(Some(&view));
        let banner = adw::Banner::builder()
            .button_label(say("common.show", &[]))
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&banner);
        let frame = adw::ToolbarView::builder().content(&body).build();
        if !launch.agent {
            frontend_gtk::widgets::inside(&body);
            frame.add_css_class("baude-frame");
        }
        frame.add_top_bar(&chrome.head);
        frame.add_top_bar(&chrome.strip);
        if launch.agent {
            // (never seen: its page the whole window, which goes as small as resize does)
            chrome.bar.set_visible(false);
            chrome.strip.set_visible(false);
            window.set_size_request(200, 200);
            window.set_content(Some(&frame));
        } else {
            let toasts = adw::ToastOverlay::new();
            toasts.set_child(Some(&frontend_gtk::scene::window(&window, &frame, &body)));
            window.set_content(Some(&toasts));
        }
        let (note, reopened) = if launch.agent {
            (
                pending_note(&pid, None, "note"),
                pending_note(&pid, None, "reopen"),
            )
        } else {
            (None, None)
        };
        let run = format!(
            "-{:04x}",
            std::process::id() as u16 ^ (Instant::now().elapsed().subsec_nanos() as u16)
        );
        let me = Rc::new(Self {
            window,
            chrome,
            view,
            body,
            banner,
            shown_path: RefCell::new(None),
            banner_gen: Cell::new(0),
            agent: launch.agent,
            profile: RefCell::new(profile.clone()),
            profile_id: RefCell::new(pid.clone()),
            tabs: RefCell::new(Vec::new()),
            made: Cell::new(0),
            run,
            history: RefCell::new(History::new(&data_home(), &pid)),
            control: RefCell::new(None),
            waiting: RefCell::new(HashMap::new()),
            downloads: RefCell::new(Vec::new()),
            sockets: RefCell::new(HashMap::new()),
            kept: Cell::new(false),
            open_said: RefCell::new(None),
            leaving: RefCell::new(None),
            switching: Cell::new(false),
            done: Cell::new(false),
            used: Cell::new(Instant::now()),
            note: RefCell::new(note),
            reopened: RefCell::new(reopened),
            status: RefCell::new(None),
        });
        *me.control.borrow_mut() = Some(Control::new(Rc::clone(&me)));
        me.wire(app);
        let why = (!me.have(&pid)).then(|| {
            format!(
                "The profile “{profile}” is open in another Emission that isn't answering. Close it, or choose another \
                 profile here."
            )
        });
        me.show_body(why.as_deref());
        if why.is_none() {
            me.restore(launch.url.as_deref());
        }
        let weak = Rc::downgrade(&me);
        glib::timeout_add_local(Duration::from_millis(POLL_MS), move || {
            match weak.upgrade() {
                Some(me) if me.tick() => glib::ControlFlow::Continue,
                _ => glib::ControlFlow::Break,
            }
        });
        me
    }

    fn wire(self: &Rc<Self>, app: &adw::Application) {
        let c = &self.chrome;
        let weak = Rc::downgrade(self);
        c.back.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade().and_then(|me| me.current()) {
                t.web.back();
            }
        });
        let weak = Rc::downgrade(self);
        c.fwd.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade().and_then(|me| me.current()) {
                t.web.forward();
            }
        });
        let weak = Rc::downgrade(self);
        c.reload.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade().and_then(|me| me.current()) {
                if t.last.borrow().0.loading {
                    t.web.stop()
                } else {
                    t.web.reload()
                }
            }
        });
        let weak = Rc::downgrade(self);
        c.entry.connect_activate(move |e| {
            if let Some(t) = weak.upgrade().and_then(|me| me.current()) {
                t.web.load(&address(&e.text()));
                t.web.focus();
            }
        });
        let weak = Rc::downgrade(self);
        c.new.connect_clicked(move |_| {
            if let Some(me) = weak.upgrade() {
                me.open(Some(HOME_PAGE), None);
            }
        });
        let weak = Rc::downgrade(self);
        *c.suggest.borrow_mut() = Some(Box::new(move |typed: &str| {
            weak.upgrade()
                .map(|me| me.history.borrow_mut().suggest(typed, None, SHOWN))
                .unwrap_or_default()
        }));
        let weak = Rc::downgrade(self);
        c.who.set_create_popup_func(move |b| {
            if let Some(me) = weak.upgrade() {
                b.set_menu_model(Some(&me.profile_menu()));
            }
        });
        let weak = Rc::downgrade(self);
        self.view.connect_selected_page_notify(move |_| {
            if let Some(me) = weak.upgrade()
                && let Some(t) = me.current()
            {
                let (st, progress) = t.last.borrow().clone();
                me.show_state(&st, progress, true);
            }
        });
        let weak = Rc::downgrade(self);
        self.view.connect_close_page(move |view, page| {
            if let Some(me) = weak.upgrade() {
                me.closing(page);
            }
            view.close_page_finish(page, true);
            if let Some(me) = weak.upgrade()
                && me.tabs.borrow().is_empty()
                && !me.switching.get()
            {
                me.window.close();
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        self.banner.connect_button_clicked(move |_| {
            if let Some(me) = weak.upgrade() {
                me.show_download();
            }
        });
        type Act = fn(&Rc<Window>);
        let acts: [(&str, &[&str], Act); 5] = [
            ("new-tab", &["<Meta>t", "<Control>t"], |me| {
                me.open(Some(HOME_PAGE), None);
            }),
            ("close-tab", &["<Meta>w", "<Control>w"], |me| {
                me.close_current()
            }),
            ("address", &["<Meta>l", "<Control>l"], |me| {
                me.chrome.focus_address()
            }),
            ("reload", &["<Meta>r", "<Control>r", "F5"], |me| {
                if let Some(t) = me.current() {
                    t.web.reload();
                }
            }),
            ("save-pdf", &[], |me| me.ask_pdf()),
        ];
        for (name, keys, run) in acts {
            let act = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            act.connect_activate(move |_, _| {
                if let Some(me) = weak.upgrade() {
                    run(&me);
                }
            });
            self.window.add_action(&act);
            app.set_accels_for_action(&format!("win.{name}"), keys);
        }
        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            if let Some(me) = weak.upgrade() {
                me.closing_window();
            }
            glib::Propagation::Proceed
        });
    }

    fn control(&self) -> Rc<Control<Window>> {
        self.control.borrow().clone().expect("made with the window")
    }

    // ---- the profile and its socket

    /// pid's profile this process's (its lock, and its socket), or false if another Emission has it.
    fn have(self: &Rc<Self>, pid: &str) -> bool {
        if !lock_profile(pid) {
            return false;
        }
        if self.sockets.borrow().contains_key(pid) {
            return true;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Asked>();
        let Ok(path) = profile_socket(pid) else {
            return true;
        };
        match lines::Server::listen(path, "emission-profile", tx) {
            Ok(server) => {
                self.sockets.borrow_mut().insert(pid.to_string(), server);
                let weak = Rc::downgrade(self);
                let pid = pid.to_string();
                glib::MainContext::default().spawn_local(async move {
                    while let Some(asked) = rx.recv().await {
                        let Some(me) = weak.upgrade() else { return };
                        me.handle(&pid, asked);
                    }
                });
            }
            Err(why) => eprintln!("emission: the profile's socket: {why}"),
        }
        true
    }

    fn give_back(&self, pid: &str) {
        self.sockets.borrow_mut().remove(pid);
        unlock_profile(pid);
    }

    /// A request at pid's socket: pages handed over (open), what this is (info), go (quit), or a Bot's tools'.
    fn handle(self: &Rc<Self>, pid: &str, asked: Asked) {
        let head: RequestHead = asked.parse().unwrap_or_default();
        let busy = !self.waiting.borrow().is_empty()
            || self.tabs.borrow().iter().any(|t| t.last.borrow().0.loading);
        if head.op != "info" {
            self.used.set(Instant::now());
        }
        match head.op.as_str() {
            "open" => {
                let req: OpenRequest = asked.parse().unwrap_or_default();
                self.take(pid, &req.urls);
                return asked.answer_typed(&OkReply { ok: true });
            }
            "show" => {
                if !self.agent && *self.profile_id.borrow() == pid {
                    self.window.present();
                    return asked.answer_typed(&OkReply { ok: true });
                }
                return asked.answer_typed(&ErrorReply {
                    error: "not a window of that profile's".into(),
                    prompts: None,
                });
            }
            "info" => {
                let idle = if busy {
                    0.0
                } else {
                    self.used.get().elapsed().as_secs_f64()
                };
                return asked.answer_typed(&InfoReply {
                    agent: self.agent,
                    hosted: false,
                    profile: self.profile.borrow().clone(),
                    pid: std::process::id(),
                    tabs: self.tabs.borrow().len(),
                    idle_s: idle,
                    commit: option_env!("BAUDE_COMMIT").map(str::to_owned),
                });
            }
            "quit" => {
                asked.answer_typed(&OkReply { ok: true });
                if head.from_pane {
                    *self.leaving.borrow_mut() = Some("moved".into());
                }
                let weak = Rc::downgrade(self);
                glib::timeout_add_local_once(Duration::from_millis(100), move || {
                    if let Some(me) = weak.upgrade() {
                        me.closing_window();
                        if let Some(app) = me.window.application() {
                            app.quit();
                        }
                    }
                });
                return;
            }
            _ => {}
        }
        let listed = profiles::profiles().into_iter().find(|p| p.id == pid);
        let own = pid == *self.profile_id.borrow() && !self.agent && head.from_pane;
        if !own && !listed.as_ref().is_some_and(|p| p.bot.is_some()) {
            return asked.fail("Emission takes tools' requests for a Bot's own profile only");
        }
        if pid != *self.profile_id.borrow() {
            let name = listed.map(|p| p.name).unwrap_or_default();
            if !self.agent {
                return asked.fail(format!(
                    "“{name}” is open in someone's Emission window, which shows another profile now: it's the Bot's again \
                     once that window's closed"
                ));
            }
            if !self.switch_profile(&name) {
                return asked.fail("that profile isn't open here");
            }
        }
        let told: Vec<String> = [self.reopened.borrow().clone(), self.note.borrow().clone()]
            .into_iter()
            .flatten()
            .collect();
        let note = (!told.is_empty() && !head.from_pane).then(|| {
            *self.note.borrow_mut() = None;
            *self.reopened.borrow_mut() = None;
            pending_note(pid, Some(""), "note");
            pending_note(pid, Some(""), "reopen");
            told.join(" ")
        });
        let req: ControlRequest = match asked.parse() {
            Ok(r) => r,
            Err(e) => return asked.fail(format!("bad request: {e}")),
        };
        let run = self.control().run(req);
        glib::MainContext::default().spawn_local(async move {
            let mut reply = run.await;
            if let Some(note) = note {
                reply.set_note(note);
            }
            asked.answer_typed(&reply);
        });
    }

    /// Pages handed over by another Emission, for pid's profile.
    fn take(self: &Rc<Self>, pid: &str, urls: &[String]) {
        let Some(name) = profiles::profiles()
            .into_iter()
            .find(|p| p.id == pid)
            .map(|p| p.name)
        else {
            return;
        };
        if pid != *self.profile_id.borrow() && !self.switch_profile(&name) {
            return;
        }
        if urls.is_empty() {
            self.open(Some(HOME_PAGE), None);
        }
        for url in urls {
            self.open(Some(url), None);
        }
        self.window.present();
    }

    fn show_body(&self, why: Option<&str>) {
        match why {
            Some(why) => {
                if self.view.parent().is_some() {
                    self.body.remove(&self.view);
                }
                let mut status = self.status.borrow_mut();
                let page = status.get_or_insert_with(|| {
                    let s = adw::StatusPage::builder()
                        .icon_name("web-browser-symbolic")
                        .title("Can't show pages")
                        .vexpand(true)
                        .build();
                    self.body.append(&s);
                    s
                });
                page.set_description(Some(why));
            }
            None => {
                if let Some(s) = self.status.borrow_mut().take() {
                    self.body.remove(&s);
                }
                if self.view.parent().is_none() {
                    self.body.append(&self.view);
                }
            }
        }
    }

    /// Its profile's tabs as its last browser left them, the one in front in front again; url opened after them.
    fn restore(self: &Rc<Self>, url: Option<&str>) {
        let pid = self.profile_id.borrow().clone();
        let (urls, selected, why) = open_pages(&pid);
        let tabs: Vec<Rc<Tab>> = urls.iter().map(|u| self.open(Some(u), None)).collect();
        if let Some(url) = url {
            self.open(Some(url), None);
        } else if let Some(t) = tabs.get(selected).or(tabs.first()) {
            self.view.set_selected_page(&t.page);
        } else {
            self.open(
                Some(if self.agent { "about:blank" } else { HOME_PAGE }),
                None,
            );
        }
        self.kept.set(true);
        if self.agent {
            let said = (!urls.is_empty() && why.as_deref() != Some("owner")).then(|| {
                let first: Vec<&str> = urls.iter().take(10).map(String::as_str).collect();
                format!(
                    "{}: its pages were opened again from their addresses, in new tabs (what was typed in them, and their \
                     history, is gone): {}",
                    match why.as_deref() {
                        Some("idle") => "This browser was closed after going unused for a while",
                        Some("moved") => "This browser moved into Baude",
                        _ => "This browser was restarted (Baude or its host restarted)",
                    },
                    first.join(", ")
                )
            });
            pending_note(&pid, Some(said.as_deref().unwrap_or("")), "reopen");
            *self.reopened.borrow_mut() = said;
        }
    }

    /// Its tabs, in their order, and the one in front, written down for the next browser on its profile.
    fn keep(&self, fresh: bool) {
        if !self.kept.get() {
            return;
        }
        let now = self.current();
        let mut urls = Vec::new();
        let mut selected = 0;
        for t in self.ordered() {
            let url = if fresh && t.web.alive() {
                t.web.state().url
            } else {
                t.last.borrow().0.url.clone()
            };
            if !url.is_empty() && url != "about:blank" {
                if now.as_ref().is_some_and(|n| Rc::ptr_eq(n, &t)) {
                    selected = urls.len();
                }
                urls.push(url);
            }
        }
        let why = self
            .leaving
            .borrow()
            .clone()
            .or_else(|| (!self.agent).then(|| "owner".to_string()));
        let said = (urls, selected, why);
        if self.open_said.borrow().as_ref() != Some(&said) {
            keep_pages(
                &self.profile_id.borrow(),
                &said.0,
                said.1,
                said.2.as_deref(),
            );
            *self.open_said.borrow_mut() = Some(said);
        }
    }

    // ---- profiles

    fn profile_menu(self: &Rc<Self>) -> gio::Menu {
        let menu = gio::Menu::new();
        let group = gio::SimpleActionGroup::new();
        let listed = profiles::profiles();
        let pid = self.profile_id.borrow().clone();
        if let Some(p) = listed.iter().find(|p| p.id == pid) {
            *self.profile.borrow_mut() = p.name.clone(); // (renamed elsewhere)
        }
        let profile = self.profile.borrow().clone();
        self.chrome.who.set_label(&profile);
        let (people, bots) = (gio::Menu::new(), gio::Menu::new());
        for (i, p) in listed.iter().enumerate() {
            let act = gio::SimpleAction::new(&format!("p{i}"), None);
            let (weak, name) = (Rc::downgrade(self), p.name.clone());
            act.connect_activate(move |_, _| {
                if let Some(me) = weak.upgrade() {
                    me.switch_profile(&name);
                }
            });
            group.add_action(&act);
            let label = format!("{}{}", p.name, if p.name == profile { "  ✓" } else { "" });
            (if p.bot.is_some() { &bots } else { &people })
                .append(Some(&label), Some(&format!("who.p{i}")));
        }
        menu.append_section(None, &people);
        if bots.n_items() > 0 {
            menu.append_section(Some(&say("common.bots", &[])), &bots);
        }
        let mine = listed.iter().find(|p| p.id == pid);
        let mine_bot = mine.is_some_and(|p| p.bot.is_some());
        let more = gio::Menu::new();
        type Ask = fn(&Rc<Window>);
        let entries: [(&str, &str, Ask, bool); 3] = [
            ("add", "New Profile…", |me| me.ask_profile(), true),
            (
                "rename",
                "Rename Profile…",
                |me| me.ask_rename(),
                profile != DEFAULT && !mine_bot,
            ),
            (
                "remove",
                "Remove Profile…",
                |me| me.ask_remove(),
                profile != DEFAULT,
            ),
        ];
        for (name, label, run, on) in entries {
            let act = gio::SimpleAction::new(name, None);
            act.set_enabled(on);
            let weak = Rc::downgrade(self);
            act.connect_activate(move |_, _| {
                if let Some(me) = weak.upgrade() {
                    run(&me);
                }
            });
            group.add_action(&act);
            more.append(Some(label), Some(&format!("who.{name}")));
        }
        menu.append_section(None, &more);
        let blocked = blocks_tracking(&pid);
        let tracking = gio::SimpleAction::new("tracking", None);
        let weak = Rc::downgrade(self);
        tracking.connect_activate(move |_, _| {
            if let Some(me) = weak.upgrade() {
                let pid = me.profile_id.borrow().clone();
                set_blocks_tracking(&pid, !blocked);
                web::block_tracking(&pid, !blocked);
            }
        });
        group.add_action(&tracking);
        let privacy = gio::Menu::new();
        privacy.append(
            Some(&format!(
                "Prevent Cross-Site Tracking{}",
                if blocked { "  ✓" } else { "" }
            )),
            Some("who.tracking"),
        );
        menu.append_section(None, &privacy);
        self.window.insert_action_group("who", Some(&group));
        menu
    }

    fn ask_name(
        self: &Rc<Self>,
        heading: &str,
        body: &str,
        verb: &str,
        start: &str,
        then: impl Fn(&Rc<Self>, String) + 'static,
    ) {
        let entry = gtk::Entry::builder()
            .placeholder_text(say("common.name", &[]))
            .activates_default(true)
            .text(start)
            .build();
        let dlg = adw::AlertDialog::builder()
            .heading(heading)
            .body(body)
            .extra_child(&entry)
            .default_response("ok")
            .close_response("cancel")
            .build();
        dlg.add_response("cancel", &say("common.cancel", &[]));
        dlg.add_response("ok", verb);
        dlg.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        let weak = Rc::downgrade(self);
        dlg.connect_response(None, move |_, r| {
            let name = entry.text().trim().to_string();
            let Some(me) = weak.upgrade() else { return };
            if r != "ok" || name.is_empty() {
                return;
            }
            if profile_id(&name).is_some() {
                me.say(
                    "Name already in use",
                    &format!("Choose a name other than “{name}”."),
                );
                return;
            }
            then(&me, name);
        });
        dlg.present(Some(&self.window));
    }

    fn ask_profile(self: &Rc<Self>) {
        self.ask_name(
            "New Profile",
            "A profile keeps its own cookies and logins: sign in once, and it stays signed in.",
            &say("common.add", &[]),
            "",
            |me, name| {
                add_profile(&name);
                me.switch_profile(&name);
            },
        );
    }

    fn ask_rename(self: &Rc<Self>) {
        let start = self.profile.borrow().clone();
        self.ask_name(
            "Rename Profile",
            "Its cookies and logins stay with it.",
            &say("common.rename", &[]),
            &start,
            |me, name| {
                let old = me.profile.borrow().clone();
                rename_profile(&old, &name);
                *me.profile.borrow_mut() = name.clone();
                me.chrome.who.set_label(&name);
            },
        );
    }

    fn ask_remove(self: &Rc<Self>) {
        let name = self.profile.borrow().clone();
        let dlg = adw::AlertDialog::builder()
            .heading(format!("Remove “{name}”?"))
            .body("Its cookies, logins and the sites' data it keeps are deleted. This can't be undone.")
            .default_response("cancel")
            .close_response("cancel")
            .build();
        dlg.add_response("cancel", &say("common.cancel", &[]));
        dlg.add_response("remove", &say("common.remove", &[]));
        dlg.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        let weak = Rc::downgrade(self);
        dlg.connect_response(None, move |_, r| {
            if r == "remove"
                && let Some(me) = weak.upgrade()
            {
                me.remove_profile(&name);
            }
        });
        dlg.present(Some(&self.window));
    }

    /// name's profile gone, its data deleted: this window moved to Default first (its pages let go of it).
    fn remove_profile(self: &Rc<Self>, name: &str) {
        let Some(pid) = profile_id(name) else { return };
        if *self.profile.borrow() == name && !self.switch_profile(DEFAULT) {
            return;
        }
        if !self.have(&pid) {
            self.say(
                &format!("“{name}” is open elsewhere"),
                "Close its window and try again.",
            );
            return;
        }
        let folder = web::folder(&pid);
        let weak = Rc::downgrade(self);
        let name = name.to_string();
        let session = pid.clone();
        let wipe = move |why: Option<String>| {
            let Some(me) = weak.upgrade() else { return };
            let why = why.or_else(|| {
                if folder.exists() {
                    std::fs::remove_dir_all(&folder)
                        .err()
                        .map(|e| format!("{}: {e}", folder.display()))
                } else {
                    None
                }
            });
            if let Some(why) = why {
                me.give_back(&pid);
                me.say(&format!("Couldn't remove “{name}”"), &why);
                return;
            }
            note_leftover(&pid, true); // (deleted again next time: its closed pages may still write here)
            forget_profile(&name);
            keep_pages(&pid, &[], 0, None);
            client_core::emission::history::forget(&data_home(), &pid);
            let _ = std::fs::remove_file(data_home().join("profiles").join(format!("{pid}.lock")));
            me.give_back(&pid);
        };
        match web::forget_session(&session).and_then(|net| net.website_data_manager()) {
            Some(data) => {
                let wipe = glib::thread_guard::ThreadGuard::new(wipe); // (called back on this thread: GLib's main loop)
                data.clear(
                    webkit6::WebsiteDataTypes::ALL,
                    glib::TimeSpan(0),
                    None::<&gio::Cancellable>,
                    move |r| (wipe.into_inner())(r.err().map(|e| e.message().to_string())),
                )
            }
            None => wipe(None),
        }
    }

    /// The tabs of another profile (its own, as it left them). False if that profile's open in another Emission.
    fn switch_profile(self: &Rc<Self>, name: &str) -> bool {
        if *self.profile.borrow() == name {
            return true;
        }
        let Some(pid) = profile_id(name) else {
            self.say("Profile not found", &format!("“{name}” no longer exists."));
            return false;
        };
        if !self.have(&pid) {
            let urls: Vec<String> = self
                .ordered()
                .iter()
                .map(|t| t.last.borrow().0.url.clone())
                .map(|u| {
                    if u.is_empty() {
                        HOME_PAGE.to_string()
                    } else {
                        u
                    }
                })
                .collect();
            if hand_over(&pid, &urls) {
                self.say(
                    &format!("Opened in “{name}”"),
                    &format!("“{name}” is already open, so the pages went there."),
                );
            } else {
                self.say(
                    &format!("“{name}” isn't responding"),
                    "It's open in another Emission window.",
                );
            }
            return false;
        }
        self.keep(false);
        self.switching.set(true);
        for t in self.ordered() {
            self.view.close_page(&t.page);
        }
        self.switching.set(false);
        let old = self.profile_id.replace(pid.clone());
        *self.profile.borrow_mut() = name.to_string();
        *self.open_said.borrow_mut() = None;
        *self.history.borrow_mut() = History::new(&data_home(), &pid);
        self.chrome.who.set_label(name);
        self.show_body(None);
        if !self.agent
            && profiles::profiles()
                .iter()
                .any(|p| p.bot.is_some() && p.id == old)
        {
            self.give_back(&old);
        }
        let (urls, selected, _) = open_pages(&pid);
        let tabs: Vec<Rc<Tab>> = urls.iter().map(|u| self.open(Some(u), None)).collect();
        match tabs.get(selected).or(tabs.first()) {
            Some(t) => self.view.set_selected_page(&t.page),
            None => {
                self.open(
                    Some(if self.agent { "about:blank" } else { HOME_PAGE }),
                    None,
                );
            }
        }
        true
    }

    // ---- asking

    fn say(&self, heading: &str, body: &str) {
        let dlg = adw::AlertDialog::builder()
            .heading(heading)
            .body(body)
            .build();
        dlg.add_response("ok", &say("common.ok", &[]));
        dlg.present(Some(&self.window));
    }

    fn host_of(web: &GtkWeb) -> String {
        let url = web.state().url;
        client_core::emission::address::domain(&url)
            .split('/')
            .next()
            .filter(|h| !h.is_empty() && url.contains("://"))
            .map_or("This page".to_string(), String::from)
    }

    /// A page's prompt kept for the tools (prompts, answer_prompt): answer given what they say. Its id.
    fn waits(
        &self,
        web: &Rc<GtkWeb>,
        kind: &str,
        mut about: PromptInfo,
        answer: Box<dyn FnOnce(&PromptAnswer)>,
    ) -> String {
        let tab = self
            .tabs
            .borrow()
            .iter()
            .find(|t| Rc::ptr_eq(&t.web, web))
            .map(|t| t.id.clone());
        let n = self.waiting.borrow().len() + 1;
        let id = format!("prompt{n}-{}", glib::monotonic_time() % 100_000);
        about.id = id.clone();
        about.tab = tab;
        about.kind = kind.to_owned();
        self.waiting.borrow_mut().insert(
            id.clone(),
            Waiting {
                about,
                answer,
                web: Rc::downgrade(web),
                dialog: None,
            },
        );
        id
    }

    /// A page's alert, confirm or prompt (WebKit's script-dialog), Emission's own so the tools can answer it.
    fn page_dialog(self: &Rc<Self>, web: &Rc<GtkWeb>, dialog: &webkit6::ScriptDialog) -> bool {
        use webkit6::ScriptDialogType as T;
        enum DialogAnswer {
            Alert,
            Confirm(bool),
            Prompt(Option<String>),
        }
        let kind = match dialog.dialog_type() {
            T::Confirm | T::BeforeUnloadConfirm => "confirm",
            T::Prompt => "prompt",
            _ => "alert",
        };
        let message = dialog.message().map(|m| m.to_string()).unwrap_or_default();
        let default = if kind == "prompt" {
            dialog
                .prompt_get_default_text()
                .map(|m| m.to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let held = dialog.clone();
        let finish = Rc::new(RefCell::new(Some(move |answer: DialogAnswer| {
            match answer {
                DialogAnswer::Confirm(ok) => held.confirm_set_confirmed(ok),
                DialogAnswer::Prompt(Some(text)) => held.prompt_set_text(&text),
                DialogAnswer::Alert | DialogAnswer::Prompt(None) => {}
            }
            held.close();
        })));
        let about = PromptInfo {
            message: Some(message.clone()),
            default: (kind == "prompt").then(|| default.clone()),
            ..PromptInfo::default()
        };
        let f = Rc::clone(&finish);
        let id = self.waits(
            web,
            kind,
            about,
            Box::new(move |m| {
                let answer = match kind {
                    "alert" => DialogAnswer::Alert,
                    "confirm" => DialogAnswer::Confirm(m.accept),
                    _ => DialogAnswer::Prompt(
                        m.accept.then(|| m.text.clone().unwrap_or_default()),
                    ),
                };
                if let Some(f) = f.borrow_mut().take() {
                    f(answer);
                }
            }),
        );
        if self.agent {
            return true;
        }
        let dlg = adw::AlertDialog::builder()
            .heading(format!("{} says", Self::host_of(web)))
            .body(&message)
            .close_response("cancel")
            .build();
        let entry = (kind == "prompt").then(|| {
            let e = gtk::Entry::builder()
                .text(&default)
                .activates_default(true)
                .build();
            dlg.set_extra_child(Some(&e));
            e
        });
        if kind != "alert" {
            dlg.add_response("cancel", &say("common.cancel", &[]));
        }
        dlg.add_response("ok", &say("common.ok", &[]));
        dlg.set_default_response(Some("ok"));
        if kind == "alert" {
            dlg.set_close_response("ok");
        }
        let weak = Rc::downgrade(self);
        let id2 = id.clone();
        dlg.connect_response(None, move |_, r| {
            if let Some(me) = weak.upgrade() {
                me.waiting.borrow_mut().remove(&id2);
            }
            let answer = match kind {
                "alert" => DialogAnswer::Alert,
                "confirm" => DialogAnswer::Confirm(r == "ok"),
                _ => DialogAnswer::Prompt((r == "ok").then(|| {
                    entry
                        .as_ref()
                        .map(|e| e.text().to_string())
                        .unwrap_or_default()
                })),
            };
            if let Some(f) = finish.borrow_mut().take() {
                f(answer);
            }
        });
        if let Some(w) = self.waiting.borrow_mut().get_mut(&id) {
            w.dialog = Some(dlg.clone());
        }
        dlg.present(Some(&self.window));
        true
    }

    /// A download finished (or why it didn't): said in the banner, and kept for the tools.
    fn saved(self: &Rc<Self>, path: &std::path::Path, why: Option<String>) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.downloads.borrow_mut().push(DownloadInfo {
            name: name.clone(),
            path: why.is_none().then(|| path.to_string_lossy().into_owned()),
            error: why.clone(),
        });
        match why {
            Some(why) => self.tell(&format!("Couldn't download {name}: {why}"), None),
            None => self.tell(
                &format!("Saved {name} to Downloads"),
                Some(path.to_path_buf()),
            ),
        }
    }

    /// Save as PDF…: the page in front written as a PDF where the save dialog says (Control.save_pdf).
    fn ask_pdf(self: &Rc<Self>) {
        let Some(tab) = self.current() else { return };
        let st = tab.web.state();
        let dialog = gtk::FileDialog::builder()
            .modal(true)
            .initial_name(pdf_name(&st.title, &st.url))
            .initial_folder(&gio::File::for_path(downloads_folder()))
            .build();
        let weak = Rc::downgrade(self);
        dialog.save(
            Some(&self.window),
            None::<&gio::Cancellable>,
            move |result| {
                let (Some(me), Ok(file)) = (weak.upgrade(), result) else {
                    return;
                };
                let Some(path) = file.path() else { return };
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let control = me.control();
                let web = Rc::clone(&tab.web);
                glib::MainContext::default().spawn_local(async move {
                    let made = control.save_pdf(&web, path.clone()).await;
                    match made {
                        Ok(()) => me.tell(
                            &say("file_view.saved", &[("name", name.as_str().into())]),
                            Some(path),
                        ),
                        Err(why) => me.tell(
                            &say(
                                "browser.couldnt_save_pdf",
                                &[("name", name.as_str().into()), ("why", why.as_str().into())],
                            ),
                            None,
                        ),
                    }
                });
            },
        );
    }

    /// title in the banner for a while; path: a file it's about, its folder opened by its Show.
    fn tell(self: &Rc<Self>, title: &str, path: Option<PathBuf>) {
        self.banner.set_title(title);
        self.banner
            .set_button_label(path.is_some().then(|| say("common.show", &[])).as_deref());
        *self.shown_path.borrow_mut() = path;
        self.banner.set_revealed(true);
        let generation = self.banner_gen.get() + 1;
        self.banner_gen.set(generation);
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local_once(8, move || {
            if let Some(me) = weak.upgrade()
                && me.banner_gen.get() == generation
            {
                me.banner.set_revealed(false);
            }
        });
    }

    fn show_download(&self) {
        if let Some(path) = self.shown_path.borrow().as_ref() {
            gtk::FileLauncher::new(Some(&gio::File::for_path(path))).open_containing_folder(
                Some(&self.window),
                None::<&gio::Cancellable>,
                |_| {},
            );
        }
        self.banner.set_revealed(false);
    }

    // ---- tabs

    fn ordered(&self) -> Vec<Rc<Tab>> {
        let tabs = self.tabs.borrow();
        (0..self.view.n_pages())
            .filter_map(|i| {
                let page = self.view.nth_page(i);
                tabs.iter().find(|t| t.page == page).cloned()
            })
            .collect()
    }

    fn open(self: &Rc<Self>, url: Option<&str>, opener: Option<&webkit6::WebView>) -> Rc<Tab> {
        self.made.set(self.made.get() + 1);
        let id = format!("tab{}{}", self.made.get(), self.run);
        let place = gtk::Box::builder().hexpand(true).vexpand(true).build();
        let pid = self.profile_id.borrow().clone();
        let weak = Rc::downgrade(self);
        let session = web::session(&pid, move |net| {
            let weak = weak.clone();
            net.connect_download_started(move |_, download| {
                let path: Rc<RefCell<Option<PathBuf>>> = Rc::default();
                let why: Rc<RefCell<Option<String>>> = Rc::default();
                {
                    let path = Rc::clone(&path);
                    download.connect_decide_destination(move |d, name| {
                        let p = download_path(name);
                        d.set_destination(&p.to_string_lossy());
                        *path.borrow_mut() = Some(p);
                        true
                    });
                }
                {
                    let why = Rc::clone(&why);
                    download.connect_failed(move |_, e| {
                        *why.borrow_mut() = Some(e.message().to_string())
                    });
                }
                let weak = weak.clone();
                download.connect_finished(move |_| {
                    if let (Some(me), Some(p)) = (weak.upgrade(), path.borrow().clone()) {
                        me.saved(&p, why.borrow_mut().take());
                    }
                });
            });
        });
        let for_bots = profiles::profiles()
            .iter()
            .any(|p| p.id == pid && p.bot.is_some());
        let web = GtkWeb::new(&place, &session, opener, for_bots);
        let page = self.view.append(&place);
        page.set_title(&say("browser.untitled_tab", &[]));
        let tab = Rc::new(Tab {
            id,
            page: page.clone(),
            web: Rc::clone(&web),
            last: RefCell::new((PageState::default(), 0.0)),
            noted: RefCell::new((String::new(), String::new())),
        });
        self.tabs.borrow_mut().push(Rc::clone(&tab));
        if let Some(view) = web.view() {
            let weak = Rc::downgrade(self);
            view.connect_create(move |v, _| {
                let me = weak.upgrade()?;
                me.open(None, Some(v)).web.view().map(|v| v.upcast())
            });
            let weak = Rc::downgrade(self);
            let tw = Rc::downgrade(&tab);
            view.connect_close(move |_| {
                if let (Some(me), Some(t)) = (weak.upgrade(), tw.upgrade()) {
                    me.view.close_page(&t.page);
                }
            });
            let weak = Rc::downgrade(self);
            let ww = Rc::downgrade(&web);
            view.connect_script_dialog(move |_, dialog| match (weak.upgrade(), ww.upgrade()) {
                (Some(me), Some(web)) => me.page_dialog(&web, dialog),
                _ => false,
            });
        }
        self.view.set_selected_page(&page);
        if let Some(url) = url {
            web.load(&address(url));
        }
        tab
    }

    fn current(&self) -> Option<Rc<Tab>> {
        let page = self.view.selected_page()?;
        self.tabs.borrow().iter().find(|t| t.page == page).cloned()
    }

    fn closing(&self, page: &adw::TabPage) {
        let tab = {
            let mut tabs = self.tabs.borrow_mut();
            let at = tabs.iter().position(|t| t.page == *page);
            at.map(|i| tabs.remove(i))
        };
        let Some(tab) = tab else { return };
        let gone: Vec<String> = self
            .waiting
            .borrow()
            .iter()
            .filter(|(_, w)| w.web.upgrade().is_none_or(|web| Rc::ptr_eq(&web, &tab.web)))
            .map(|(k, _)| k.clone())
            .collect();
        for id in gone {
            if let Some(w) = self.waiting.borrow_mut().remove(&id) {
                if let Some(d) = &w.dialog {
                    d.force_close();
                }
                (w.answer)(&PromptAnswer {
                    accept: false,
                    ..PromptAnswer::default()
                });
            }
        }
        tab.web.close();
    }

    fn closing_window(&self) {
        if !self.done.get() {
            self.keep(true);
        }
        for t in self.tabs.borrow().iter() {
            t.web.close();
        }
        self.tabs.borrow_mut().clear();
        self.done.set(true);
    }

    fn close_current(&self) {
        if let Some(page) = self.view.selected_page() {
            self.view.close_page(&page);
        }
    }

    fn tick(self: &Rc<Self>) -> bool {
        if self.done.get() {
            return false;
        }
        if self.agent
            && self.used.get().elapsed() > Duration::from_secs(AGENT_IDLE_S)
            && self.waiting.borrow().is_empty()
        {
            *self.leaving.borrow_mut() = Some("idle".into());
            self.closing_window();
            if let Some(app) = self.window.application() {
                app.quit();
            }
            return false;
        }
        let current = self.current();
        for t in self.tabs.borrow().clone() {
            let now = (t.web.state(), t.web.progress());
            let changed = {
                let last = t.last.borrow();
                last.0.url != now.0.url
                    || last.0.title != now.0.title
                    || last.0.loading != now.0.loading
                    || last.0.can_back != now.0.can_back
                    || last.0.can_forward != now.0.can_forward
                    || (last.1 - now.1).abs() > f64::EPSILON
            };
            if changed {
                self.note_visit(&t, &now.0);
                let title = [&now.0.title, &now.0.url]
                    .into_iter()
                    .find(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(|| say("browser.untitled_tab", &[]));
                t.page.set_title(&title);
                t.page.set_loading(now.0.loading);
                if current.as_ref().is_some_and(|c| Rc::ptr_eq(c, &t)) {
                    self.show_state(&now.0, now.1, false);
                }
                *t.last.borrow_mut() = now;
            }
        }
        self.keep(false);
        true
    }

    /// A tab's page kept in the profile's history as it's loaded, and its title as it comes; never a failure.
    fn note_visit(&self, tab: &Tab, now: &PageState) {
        if now.loading
            || now.url.is_empty()
            || tab.web.failure.borrow().as_deref() == Some(now.url.as_str())
        {
            return;
        }
        let mut noted = tab.noted.borrow_mut();
        if now.url != noted.0 {
            *noted = (now.url.clone(), now.title.clone());
            let _ = self
                .history
                .borrow_mut()
                .note(&now.url, &now.title, None, true);
        } else if !now.title.is_empty() && now.title != noted.1 {
            noted.1 = now.title.clone();
            let _ = self
                .history
                .borrow_mut()
                .note(&now.url, &now.title, None, false);
        }
    }

    fn show_state(&self, now: &PageState, progress: f64, force: bool) {
        self.chrome.show(
            &now.url,
            now.can_back,
            now.can_forward,
            now.loading,
            progress,
            force || !self.chrome.typing(),
        );
        let title = if now.title.is_empty() {
            "Emission"
        } else {
            &now.title
        };
        self.window
            .set_title(Some(&format!("{title} — {}", self.profile.borrow())));
    }
}

impl Browser for Window {
    type Web = GtkWeb;

    fn tabs(&self) -> Vec<(String, Rc<GtkWeb>)> {
        self.ordered()
            .iter()
            .map(|t| (t.id.clone(), Rc::clone(&t.web)))
            .collect()
    }

    fn selected(&self) -> Option<String> {
        self.current().map(|t| t.id.clone())
    }

    fn select(&self, id: &str) {
        if let Some(t) = self.tabs.borrow().iter().find(|t| t.id == id) {
            self.view.set_selected_page(&t.page);
        }
    }

    fn open(&self, url: &str) -> (String, Rc<GtkWeb>) {
        // (Control holds the window as an Rc: found again through the control it made)
        let me = self.control().win.clone();
        let t = Window::open(&me, Some(url), None);
        (t.id.clone(), Rc::clone(&t.web))
    }

    fn close(&self, id: &str) {
        let page = self
            .tabs
            .borrow()
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.page.clone());
        if let Some(page) = page {
            self.view.close_page(&page);
        }
    }

    fn profile(&self) -> String {
        self.profile.borrow().clone()
    }

    fn downloads(&self) -> Vec<DownloadInfo> {
        self.downloads.borrow().clone()
    }

    fn prompts(&self, tab: Option<&str>) -> Vec<PromptInfo> {
        self.waiting
            .borrow()
            .values()
            .filter(|w| tab.is_none_or(|t| w.about.tab.as_deref() == Some(t)))
            .map(|w| w.about.clone())
            .collect()
    }

    fn answer_prompt(&self, ans: &PromptAnswer) -> Result<(), String> {
        let id = ans.id.as_deref().unwrap_or("");
        let w = {
            let mut waiting = self.waiting.borrow_mut();
            if id.is_empty() && waiting.len() == 1 {
                let only = waiting.keys().next().cloned().expect("one");
                waiting.remove(&only)
            } else {
                waiting.remove(id)
            }
        };
        let w = w.ok_or("no such prompt waiting: prompts lists them")?;
        if let Some(d) = &w.dialog {
            d.force_close();
        }
        (w.answer)(ans);
        Ok(())
    }

    fn resize(&self, w: i64, h: i64, inner: (i64, i64)) {
        let (ww, wh) = (self.window.width() as i64, self.window.height() as i64);
        self.window
            .set_default_size((ww - inner.0 + w) as i32, (wh - inner.1 + h) as i32);
    }

    fn cookies(&self) -> Fut<Result<Vec<Cookie>, String>> {
        let pid = self.profile_id.borrow().clone();
        let Some(manager) = web::session(&pid, |_| {}).cookie_manager() else {
            return Box::pin(async { Err("no cookies here".to_string()) });
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        manager.all_cookies(None::<&gio::Cancellable>, move |got| {
            let _ = tx.send(got.map_err(|e| e.message().to_string()).map(|cookies| {
                cookies
                    .iter()
                    .map(|c| {
                        let mut c = c.clone();
                        let text = |s: Option<glib::GString>| {
                            s.map(|s| s.to_string()).unwrap_or_default()
                        };
                        Cookie {
                            name: text(c.name()),
                            value: text(c.value()),
                            domain: text(c.domain()),
                            path: text(c.path()),
                            expires: None,
                            secure: c.is_secure(),
                            http_only: c.is_http_only(),
                            same_site: None,
                        }
                    })
                    .collect()
            }));
        });
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err("no answer".into())) })
    }

    fn sleep(&self, d: Duration) -> Fut<()> {
        Box::pin(glib::timeout_future(d))
    }
}

#[allow(dead_code)]
fn _profile_kept(_p: &Profile) {}
