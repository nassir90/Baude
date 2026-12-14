//! Emission in gtk-rs (emissionwindow.Window): its window (the frame, the bars, its tabs: an Adw.TabBar only with
//! more than one), its pages on WebKitGTK 6.0, its profile (its lock, its socket, its tabs as it left them), a page's
//! prompts, downloads and Save as PDF…, and the requests its profile's socket brings (Control's, a Bot's tools').


use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use adw::prelude::*;
use client_core::{
    copy::say,
    emission::{
        AGENT_IDLE_S, POLL_MS,
        address::{HOME_PAGE, address, downloads_folder, pdf_name},
        control::{Browser, Control, Fut, PageState, Web},
        history::{History, SHOWN},
        passwords, route,
        profiles::{
            self, DEFAULT, Profile, add_profile, blocks_tracking, data_home, forget_profile,
            hand_over, keep_pages, lock_profile, note_leftover, open_pages, pending_note,
            profile_id, profile_socket, rename_profile, set_blocks_tracking, unlock_profile,
        },
        protocol::{
            AddCookiesRequest, ControlRequest, Cookie, DownloadInfo, ErrorReply, InfoReply, OkReply,
            OpenRequest, PageNow, PhoneNoteRequest, PromptAnswer, PromptInfo, RequestHead, WatchRequest,
            WatchState,
        },
        watch::WatchHub,
    },
    lines::{self, Asked},
};
use gtk::{gio, glib};
use gtk4 as gtk;
use libadwaita as adw;
use crate::web::{self, Page};

use crate::Open as Launch;
use crate::chrome::Chrome;
use crate::engine::{DialogAnswer, DialogKind, Files, PageEvents, SignIn};

/// A tab: its page, and where it's drawn.
struct Tab {
    id: String,
    page: adw::TabPage,
    /// Where its page is drawn (its size is the page's).
    place: gtk::Box,
    web: Rc<Page>,
    last: RefCell<(PageState, f64)>,
    noted: RefCell<(String, String)>,
}

struct Waiting {
    about: PromptInfo,
    answer: Box<dyn FnOnce(&PromptAnswer)>,
    web: std::rc::Weak<Page>,
    dialog: Option<adw::AlertDialog>,
    /// A file chooser it opened: cancelled once it's answered otherwise.
    chooser: Option<gio::Cancellable>,
}

pub struct Window {
    pub window: adw::ApplicationWindow,
    chrome: Rc<Chrome>,
    toolbar: adw::ToolbarView,
    view: adw::TabView,
    body: gtk::Box,
    banner: adw::Banner,
    shown_path: RefCell<Option<PathBuf>>,
    banner_gen: Cell<u32>,
    agent: bool,
    profile: RefCell<String>,
    routing: RefCell<route::Routing>,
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
    /// What its pages tell it (one for all of them: a profile's session reports its downloads here).
    events: RefCell<Option<Rc<dyn PageEvents>>>,
    /// Baude's Browser pages watching it: its frames and state streamed to each.
    hub: RefCell<WatchHub>,
    watching: Cell<bool>,
    /// In another app's process (Baude's, its Browser page drawing its pages: emission.py's hosted): what that app
    /// does as it'd have gone (idle, asked to quit, its last tab closed), in place of quitting.
    released: RefCell<Option<Box<dyn Fn()>>>,
    /// Made to be hosted (Open's): its keys, quitting and idling are its host's.
    hosted: bool,
    /// Since when it's been watched, hosted, with its host not showing it (let go of after a moment: watch_tick).
    unseen_since: std::cell::Cell<Option<std::time::Instant>>,
}

/// How the Emission app dresses its window (Baude's frame and its theme's scene): none for a Bot's, which is never seen.
pub struct Decor {
    /// The page's area dressed as the app's inside (widgets::inside).
    pub inside: fn(&gtk::Box),
    /// The window's content as the theme's scene goes behind it (scene::window).
    pub scene: fn(&adw::ApplicationWindow, &adw::ToolbarView, &gtk::Box) -> gtk::Widget,
}

impl Window {
    /// A window opened for launch, dressed by decor if it's seen (the Emission app's); presented by its opener.
    pub fn new(app: &adw::Application, launch: &Launch, decor: Option<&Decor>) -> Rc<Self> {
        let profile = launch.profile.clone();
        let pid = profile_id(&profile).unwrap_or_else(|| add_profile(&profile));
        let window = adw::ApplicationWindow::builder()
            .title("Emission")
            .default_width(launch.size.map_or(1280, |s| s.0))
            .default_height(launch.size.map_or(900, |s| s.1))
            .build();
        // (hosted: not the hosting app's window: it'd keep the app running after its own last window, be among its windows)
        if !launch.hosted {
            window.set_application(Some(app));
        }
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
            if let Some(decor) = decor {
                (decor.inside)(&body);
            }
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
            match decor {
                Some(decor) => toasts.set_child(Some(&(decor.scene)(&window, &frame, &body))),
                None => toasts.set_child(Some(&frame)),
            }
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
            toolbar: frame,
            view,
            body,
            banner,
            shown_path: RefCell::new(None),
            banner_gen: Cell::new(0),
            agent: launch.agent,
            profile: RefCell::new(profile.clone()),
            routing: RefCell::default(),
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
            events: RefCell::new(None),
            hub: RefCell::new(WatchHub::new()),
            watching: Cell::new(false),
            released: RefCell::new(None),
            hosted: launch.hosted,
            unseen_since: std::cell::Cell::new(None),
        });
        *me.control.borrow_mut() = Some(Control::new(Rc::clone(&me)));
        *me.events.borrow_mut() = Some(Rc::new(Events(Rc::downgrade(&me))));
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

    /// Hosted in another app's process: release is what it does as this goes (its tabs written down, its profile's
    /// socket and lock let go of), in place of quitting the app.
    pub fn host(&self, release: impl Fn() + 'static) {
        *self.released.borrow_mut() = Some(Box::new(release));
    }

    /// Whether it's hosted (made so: Open's hosted).
    pub fn hosted(&self) -> bool {
        self.hosted
    }

    /// How long since the Bot's tools last used it (its host lets it go once it's been long, out of sight).
    pub fn idle_for(&self) -> Duration {
        self.used.get().elapsed()
    }

    /// Let go of by its host (idle, out of sight): as it'd go itself.
    pub fn let_go(self: &Rc<Self>) {
        self.leave();
    }

    /// Preview the same activity effect as a tool, without sending page input.
    pub fn preview_activity(&self) {
        if let Some(tab) = self.current() {
            tab.web.show_activity();
        }
    }

    /// Hand off the live controls to a frame's shared header. Keep the page in place.
    pub fn take_frame_header(&self) -> gtk::Overlay {
        let c = &self.chrome;
        self.toolbar.remove(&c.head);
        self.toolbar.remove(&c.strip);
        c.bar.set_title_widget(None::<&gtk::Widget>);
        let center = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        center.set_hexpand(true);
        center.append(&c.entry);
        c.strip.set_hexpand(true);
        center.append(&c.strip);
        c.bar.set_title_widget(Some(&center));
        c.head.clone()
    }

    /// Its pages and their bar, taken out of its own window (never shown, hosted) for the app hosting it to show.
    pub fn take_content(&self) -> Option<gtk::Widget> {
        let content = self.window.content();
        self.window.set_content(None::<&gtk::Widget>);
        content
    }

    /// As it goes: hosted, its tabs written down, its socket let go of now and its lock a moment on (its pages'
    /// store let go of first, as emission.py's Here.release), then its host told; else the app quits.
    fn leave(self: &Rc<Self>) {
        // (once: a second quit, a timer still pending, never acts again; hosted, never the app's quit)
        if self.done.get() {
            return;
        }
        self.closing_window();
        if !self.hosted {
            if let Some(app) = self.window.application() {
                app.quit();
            }
            return;
        }
        // (its socket let go of now; its lock its host's to let go of, a moment on, unless it's taken again)
        let pid = self.profile_id.borrow().clone();
        self.sockets.borrow_mut().remove(&pid);
        if let Some(release) = self.released.borrow_mut().take() {
            release();
        }
        self.window.destroy();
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
        let owner = weak.clone();
        let select = weak.clone();
        crate::host_list::picker(&c.exit_node, move || {
            let picked = owner.upgrade().map(|me| me.routing.borrow().label().to_string()).unwrap_or_default();
            let items = route::nodes().into_iter().map(|(key, name)| crate::host_list::Item {
                icon: if key == route::LOCAL { "computer-symbolic" } else { "network-server-symbolic" }.into(),
                key, name,
            }).collect();
            (items, picked)
        }, move |key| {
            if let Some(me) = select.upgrade() { me.change_route(key, None); }
        });
        c.who.set_create_popup_func(move |b| {
            if let Some(me) = weak.upgrade() {
                b.set_menu_model(Some(&me.profile_menu()));
            }
        });
        let weak = Rc::downgrade(self);
        self.view.connect_selected_page_notify(move |_| {
            if let Some(me) = weak.upgrade() {
                me.gtk_keys(); // (not a page out of sight's)
            }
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
                // (hosted: a blank page in place of the last, as emission.py's: its host lets it go; else its window
                // closes, and the app with it)
                if me.hosted() {
                    me.open(Some("about:blank"), None);
                } else {
                    me.window.close();
                }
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
        let acts: [(&str, &[&str], Act); 9] = [
            ("new-tab", &["<Meta>t", "<Control>t"], |me| {
                me.open(Some(HOME_PAGE), None);
            }),
            ("close-tab", &["<Meta>w", "<Control>w"], |me| {
                me.close_current()
            }),
            ("address", &["<Meta>l", "<Control>l"], |me| {
                me.gtk_keys();
                me.chrome.focus_address()
            }),
            ("reload", &["<Meta>r", "<Control>r", "F5"], |me| {
                if let Some(t) = me.current() {
                    t.web.reload();
                }
            }),
            ("save-pdf", &[], |me| me.ask_pdf()),
            ("import-credentials", &[], |me| me.import_browser()),
            ("import-password-csv", &[], |me| me.import_passwords()),
            ("fill-password", &[], |me| me.fill_password()),
            ("clear-history", &[], |me| me.clear_history()),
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
            // (hosted: no keys of its own on its host's app)
            if !self.hosted {
                app.set_accels_for_action(&format!("win.{name}"), keys);
            }
        }
        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            if let Some(me) = weak.upgrade() {
                me.closing_window();
            }
            glib::Propagation::Proceed
        });
    }

    /// The keys GTK's widgets' again, not a page's (macOS: a page clicked into has them from AppKit).
    fn gtk_keys(&self) {
        #[cfg(target_os = "macos")]
        web::keys_to_gtk(&self.window);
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
                    hosted: self.hosted(),
                    profile: self.profile.borrow().clone(),
                    pid: std::process::id(),
                    tabs: self.tabs.borrow().len(),
                    idle_s: idle,
                    commit: option_env!("BAUDE_COMMIT").map(str::to_owned),
                    watchers: self.hub.borrow().len(),
                });
            }
            "phone_note" => {
                // (its browser was on a phone till now: what the Bot's next request is told, in place of what a
                // phone said before; "": that taken out)
                if pid != *self.profile_id.borrow() {
                    return asked.fail("that profile isn't open in this window");
                }
                let Ok(said) = asked.parse::<PhoneNoteRequest>() else {
                    return asked.fail("a phone_note needs its note");
                };
                *self.note.borrow_mut() = profiles::phone_note(pid, &said.note.unwrap_or_default());
                return asked.answer_typed(&OkReply { ok: true });
            }
            "quit" => {
                asked.answer_typed(&OkReply { ok: true });
                if head.from_pane {
                    *self.leaving.borrow_mut() = Some("moved".into());
                }
                let weak = Rc::downgrade(self);
                glib::timeout_add_local_once(Duration::from_millis(100), move || {
                    if let Some(me) = weak.upgrade() {
                        me.leave();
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
        if own && pid == profile_id(DEFAULT).as_deref().unwrap_or("") {
            if head.op == "exit_nodes" { return self.routing.borrow().reply(asked); }
            if head.op == "exit_node" {
                let key = asked.parse::<serde_json::Value>().ok()
                    .and_then(|v| v.get("node")?.as_str().map(str::to_owned));
                let Some(key) = key else { return asked.fail("Missing Exit Node") };
                return self.change_route(key, Some(asked));
            }
        }
        if head.op == "watch" {
            // (watched as it is: never moved to another profile for it)
            if pid != *self.profile_id.borrow() {
                return asked.fail("that profile isn't open in this window");
            }
            let req: WatchRequest = asked.parse().unwrap_or_default();
            #[cfg(unix)]
            if let Some((stream, leftover)) = asked.keep_async_with_leftover() {
                self.hub.borrow_mut().add(stream, leftover, &req);
                #[cfg(target_os = "macos")]
                if self.agent
                    && let Some(root) = self.window.root()
                {
                    // (watched: its window in, where no one sees it, so WebKit draws its pages as they change)
                    web::in_unseen(&root);
                }
            }
            self.watch_kick();
            return;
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
        self.watch_kick(); // (something's being done: frames often for a while)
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

    // ---- watchers: Baude's Browser pages

    /// Frames often for a while (the page may be changing), the stream started if it isn't.
    fn watch_kick(self: &Rc<Self>) {
        self.hub.borrow_mut().kick();
        if !self.watching.get() && !self.hub.borrow().is_empty() {
            self.watching.set(true);
            self.watch_tick();
        }
    }

    fn watch_state(&self) -> WatchState {
        let current = self.current();
        let control = self.control();
        let downloads = self.downloads.borrow();
        WatchState {
            profile: self.profile.borrow().clone(),
            agent: self.agent,
            view: current
                .as_ref()
                .map(|t| [t.place.width().max(0) as u32, t.place.height().max(0) as u32]),
            selected: current.as_ref().map(|t| t.id.clone()),
            tabs: self
                .ordered()
                .iter()
                .map(|t| control.describe(&t.id, &t.web))
                .collect(),
            prompts: self.prompts(None),
            downloads: downloads[downloads.len().saturating_sub(5)..].to_vec(),
            now: current.as_ref().filter(|t| t.web.alive()).map(|t| {
                let st = t.web.state();
                PageNow {
                    title: st.title,
                    url: st.url,
                    loading: st.loading,
                    back: st.can_back,
                    forward: st.can_forward,
                    progress: t.web.progress(),
                }
            }),
            pointer: control.pointer_log(),
        }
    }

    /// The state given to each watcher it's new to, and a frame of the page in front taken for them: often while
    /// things happen, less after (WatchHub's pace). Stops once no one's watching.
    fn watch_tick(self: &Rc<Self>) {
        let gone = self.hub.borrow_mut().prune();
        if self.done.get() {
            self.hub.borrow_mut().clear(); // (its watchers told it's gone: their sockets closed)
        }
        if self.hub.borrow().is_empty() || self.done.get() {
            self.watching.set(false);
            #[cfg(target_os = "macos")]
            if (gone || self.done.get())
                && self.agent
                && let Some(root) = self.window.root()
            {
                web::out_unseen(&root); // (no one watching: its pages drawn only as the tools ask)
            }
            let _ = gone;
            return;
        }
        let state = self.watch_state();
        self.hub.borrow_mut().push_state(state);
        let laid_out = self
            .current()
            .filter(|t| t.web.alive() && t.place.width() >= 50 && t.place.height() >= 50);
        // (hosted in another app that isn't showing it, watched from elsewhere: its pages never drawn here, so never
        // a frame for its watchers. Let go of after a moment (the app may be about to show it): the Bot's again in an
        // Emission of its own, which draws them where no one sees, and its watchers find it there as they reconnect)
        if self.hosted && laid_out.is_none() {
            let since = self.unseen_since.get().unwrap_or_else(|| {
                let now = std::time::Instant::now();
                self.unseen_since.set(Some(now));
                now
            });
            if since.elapsed() > Duration::from_secs(2) {
                self.unseen_since.set(None);
                // (its watchers' sockets closed now, so they look for it again: in the Bot's own Emission next)
                self.hub.borrow_mut().clear();
                self.let_go();
                return;
            }
        } else {
            self.unseen_since.set(None);
        }
        if let Some(t) = laid_out
            && self.hub.borrow_mut().want_capture().is_some()
        {
            let view = [t.place.width() as u32, t.place.height() as u32];
            let shot = t.web.snapshot();
            let weak = Rc::downgrade(self);
            glib::MainContext::default().spawn_local(async move {
                let got = shot.await;
                let Some(me) = weak.upgrade() else { return };
                match got {
                    Ok(pic) => me.hub.borrow_mut().push_frame(pic, Some(view)),
                    Err(_) => me.hub.borrow_mut().capture_failed(),
                }
            });
        }
        let pace = self.hub.borrow_mut().pace_ms();
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(pace), move || {
            if let Some(me) = weak.upgrade() {
                me.watch_tick();
            }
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
        // (hosted: shown in its host's page, never a window of its own)
        if !self.hosted {
            self.window.present();
        }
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

    fn route_title(&self) {
        self.chrome.who.set_label(&self.profile.borrow());
        self.chrome.exit_node.set_label(&self.routing.borrow().title("Exit Node"));
    }

    fn change_route(self: &Rc<Self>, name: String, request: Option<Asked>) {
        if self.routing.borrow().pending {
            if let Some(req) = request { req.fail("Already connecting"); }
            return;
        }
        self.routing.borrow_mut().pending = true;
        self.route_title();
        let weak = Rc::downgrade(self);
        let pid = self.profile_id.borrow().clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || route::Route::connect(name))
                .await
                .unwrap_or_else(|_| Err("SSH route failed".into()));
            let Some(me) = weak.upgrade() else { return };
            if me.done.get() || *me.profile_id.borrow() != pid || !me.routing.borrow().pending {
                if let Some(req) = request { req.fail("Profile changed"); }
                return;
            }
            let status = me
                .routing
                .borrow_mut()
                .apply(result, |port| web::set_proxy(&pid, port));
            me.route_title();
            if let Some(req) = request {
                match &status {
                    Ok(()) => me.routing.borrow().reply(req),
                    Err(e) => req.fail(e.clone()),
                }
            }
            match status {
                Err(e) => me.tell(&e, None),
                Ok(()) => {
                    if let Some(t) = me.current() {
                        t.web.reload()
                    }
                }
            }
        });
    }

    fn import_browser(self: &Rc<Self>) {
        let weak=Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let profiles=gio::spawn_blocking(client_core::emission::credentials::discover).await.unwrap_or_default();
            let Some(me)=weak.upgrade() else{return};
            let rows=gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
            let dialog=adw::AlertDialog::builder().heading("Import Credentials").body("Choose a browser profile on this device.").extra_child(&rows).close_response("cancel").build();
            dialog.add_response("cancel","Cancel");
            if profiles.is_empty(){rows.append(&adw::ActionRow::builder().title("No supported profiles found").subtitle("Open Chrome, Chromium, Brave, Edge or Firefox on this device first.").build());}
            for profile in profiles {
                let row=adw::ActionRow::builder().title(&profile.browser).subtitle(&profile.name).activatable(true).build();
                row.add_prefix(&gtk::Image::from_icon_name("web-browser-symbolic"));
                row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                let (weak,dialog)=(Rc::downgrade(&me),dialog.clone());
                row.connect_activated(move |_|{dialog.close();if let Some(me)=weak.upgrade(){me.ask_credentials(profile.clone());}});
                rows.append(&row);
            }
            dialog.present(Some(&me.window));
        });
    }

    fn ask_credentials(self:&Rc<Self>, profile:client_core::emission::credentials::Profile) {
        let rows=gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        let passwords=adw::SwitchRow::builder().title("Include passwords").subtitle("Only HTTPS passwords are imported. Your system may ask to unlock them.").active(false).build();
        rows.append(&passwords);
        let dialog=adw::AlertDialog::builder().heading("Import Credentials").body(format!("From {} \"{}\" into \"{}\"",profile.browser,profile.name,self.profile.borrow())).extra_child(&rows).close_response("cancel").default_response("import").build();
        dialog.add_responses(&[("cancel","Cancel"),("import","Import")]);
        dialog.set_response_appearance("import",adw::ResponseAppearance::Suggested);
        let weak=Rc::downgrade(self);
        dialog.connect_response(None,move |_,response|{
            if response!="import"{return;}
            let Some(me)=weak.upgrade() else{return};
            let profile=profile.clone();
            let include=passwords.is_active();
            let pid=me.profile_id.borrow().clone();
            let progress=adw::AlertDialog::builder().heading("Importing credentials…").body("Reading the selected browser profile.").build();
            progress.present(Some(&me.window));
            let weak=Rc::downgrade(&me);
            glib::spawn_future_local(async move {
                let prepared=gio::spawn_blocking(move || client_core::emission::credentials::prepare(&profile,include)).await;
                let Some(me)=weak.upgrade() else{return};
                if *me.profile_id.borrow()!=pid {progress.close();return;}
                let message=match prepared {
                    Ok(Ok(mut prepared))=>{
                        let skipped=prepared.cookies.skipped;
                        let cookies=std::mem::take(&mut prepared.cookies.cookies);
                        match me.engine_add_cookies(&pid,cookies).await {
                            Err(e)=>e,
                            Ok(count)=>{
                                let saved=gio::spawn_blocking(move || prepared.save_passwords(&pid)).await;
                                match saved {
                                    Ok(Ok(saved))=>format!("Imported {count} sign-in cookies. {}{skipped} partitioned or container cookies skipped.",saved.map(|n|format!("Imported {n} passwords. ")).unwrap_or_else(||"Passwords were not imported. ".into())),
                                    Ok(Err(e))=>format!("Imported {count} sign-in cookies. Passwords could not be saved: {e}"),
                                    Err(_)=>format!("Imported {count} sign-in cookies. Password import could not finish."),
                                }
                            }
                        }
                    },
                    Ok(Err(e))=>e,
                    Err(_)=>"Browser import could not finish".into(),
                };
                progress.close();
                let result=adw::AlertDialog::builder().heading("Credential import").body(&message).close_response("done").build();
                result.add_response("done","Done");
                result.present(Some(&me.window));
            });
        });
        dialog.present(Some(&self.window));
    }

    fn clear_history(self:&Rc<Self>) {
        let pid=self.profile_id.borrow().clone();
        let dialog=adw::AlertDialog::builder().heading(format!("Clear history for {}?",self.profile.borrow())).body("Remove this profile's browsing history and address suggestions. Cookies and saved passwords are kept. Open tabs and their back/forward lists remain.").close_response("cancel").default_response("cancel").build();
        dialog.add_responses(&[("cancel","Cancel"),("clear","Clear history")]);
        dialog.set_response_appearance("clear",adw::ResponseAppearance::Destructive);
        let weak=Rc::downgrade(self);
        dialog.connect_response(None,move |_,response|{
            if response!="clear"{return;}
            let Some(me)=weak.upgrade() else{return};
            if *me.profile_id.borrow()!=pid{return;}
            let message=match me.history.borrow_mut().clear(){Ok(())=>"Browsing history cleared".into(),Err(e)=>format!("Could not clear history: {e}")};
            me.chrome.clear_suggestions();
            me.tell(&message,None);
        });
        dialog.present(Some(&self.window));
    }

    fn import_passwords(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let pid = self.profile_id.borrow().clone();
        let dialog = gtk::FileDialog::builder()
            .title(passwords::IMPORT)
            .modal(true)
            .build();
        dialog.open(Some(&self.window), None::<&gio::Cancellable>, move |result| {
            let Some(path) = result.ok().and_then(|f| f.path()) else {
                return;
            };
            glib::spawn_future_local(async move {
                let msg = gio::spawn_blocking(move || passwords::import(&pid, &path))
                    .await
                    .ok()
                    .map(|r| r.unwrap_or_else(|e| e));
                if let (Some(me), Some(msg)) = (weak.upgrade(), msg) {
                    me.tell(&msg, None)
                }
            });
        });
    }

    fn fill_password(self: &Rc<Self>) {
        let Some(tab) = self.current() else { return };
        let url = tab.web.state().url;
        let pid = self.profile_id.borrow().clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || passwords::choices(&pid, &url)).await;
            let Some(me) = weak.upgrade() else { return };
            let choices = match result {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => return me.tell(&e, None),
                Err(_) => return me.tell("Cannot read passwords", None),
            };
            let dlg = adw::AlertDialog::builder()
                .heading(format!("Fill on {}?", choices.site))
                .body(passwords::WARNING)
                .close_response("cancel")
                .build();
            dlg.add_response("cancel", "Cancel");
            for (i, label) in choices.labels().iter().enumerate() {
                dlg.add_response(&i.to_string(), label)
            }
            dlg.connect_response(None, move |_, id| {
                let Some(me) = weak.upgrade() else { return };
                let Some(js) = id.parse().ok().and_then(|i| choices.script(i)) else {
                    return;
                };
                if !me.current().is_some_and(|t| Rc::ptr_eq(&t, &tab))
                    || passwords::origin(&tab.web.state().url).as_ref() != Some(&choices.site)
                {
                    return;
                }
                let done = tab.web.run_js(js, false);
                glib::spawn_future_local(async move {
                    if done.await.as_deref() != Ok("true") {
                        me.tell("No matching login form", None)
                    }
                });
            });
            dlg.present(Some(&me.window));
        });
    }

    fn profile_menu(self: &Rc<Self>) -> gio::Menu {
        let menu = gio::Menu::new();
        let group = gio::SimpleActionGroup::new();
        let listed = profiles::profiles();
        let pid = self.profile_id.borrow().clone();
        if let Some(p) = listed.iter().find(|p| p.id == pid) {
            *self.profile.borrow_mut() = p.name.clone(); // (renamed elsewhere)
        }
        let profile = self.profile.borrow().clone();
        self.route_title();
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
        let other_bots = listed.iter().any(|p| p.bot.is_some() && p.id != pid);
        let more = gio::Menu::new();
        type Ask = fn(&Rc<Window>);
        let entries: [(&str, &str, Ask, bool); 4] = [
            ("add", "New Profile…", |me| me.ask_profile(), true),
            (
                "copy",
                "Copy Sign-ins to a Bot…",
                |me| me.ask_copy(),
                other_bots && !mine_bot,
            ),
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

    /// Sign-ins (the cookies of the sites chosen) copied from this profile into a Bot's own: it's signed in there
    /// as this profile is.
    fn ask_copy(self: &Rc<Self>) {
        let pid = self.profile_id.borrow().clone();
        let bots: Vec<Profile> = profiles::profiles()
            .into_iter()
            .filter(|p| p.bot.is_some() && p.id != pid)
            .collect();
        if bots.is_empty() {
            return;
        }
        let read = web::cookies(&pid);
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let got = read.await;
            let Some(me) = weak.upgrade() else { return };
            let cookies = match got {
                Ok(c) => c,
                Err(why) => return me.say("Couldn't read the sign-ins", &why),
            };
            let sites = client_core::emission::control::sites_of(&cookies);
            if sites.is_empty() {
                return me.say("No sign-ins yet", "Sign in to some sites in this profile first.");
            }
            let fields = gtk::Box::new(gtk::Orientation::Vertical, 6);
            let names: Vec<&str> = bots.iter().map(|b| b.name.as_str()).collect();
            let to = gtk::DropDown::from_strings(&names);
            fields.append(&to);
            let listing = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let checks: Vec<gtk::CheckButton> = sites
                .iter()
                .map(|site| {
                    let c = gtk::CheckButton::with_label(site);
                    listing.append(&c);
                    c
                })
                .collect();
            let scroller = gtk::ScrolledWindow::builder()
                .min_content_height((30 * sites.len() as i32).min(240))
                .propagate_natural_height(true)
                .child(&listing)
                .build();
            fields.append(&scroller);
            let profile = me.profile.borrow().clone();
            let dlg = adw::AlertDialog::builder()
                .heading("Copy Sign-ins to a Bot")
                .body(format!("Copy your sign-ins for the chosen sites from “{profile}” to the Bot."))
                .extra_child(&fields)
                .default_response("copy")
                .close_response("cancel")
                .build();
            dlg.add_response("cancel", &say("common.cancel", &[]));
            dlg.add_response("copy", &say("common.copy", &[]));
            dlg.set_response_appearance("copy", adw::ResponseAppearance::Suggested);
            let weak = Rc::downgrade(&me);
            dlg.connect_response(None, move |_, r| {
                let chosen: Vec<String> = checks
                    .iter()
                    .filter(|c| c.is_active())
                    .filter_map(|c| c.label().map(|l| l.to_string()))
                    .collect();
                let (Some(me), Some(bot)) = (weak.upgrade(), bots.get(to.selected() as usize)) else {
                    return;
                };
                if r != "copy" || chosen.is_empty() {
                    return;
                }
                let picked: Vec<Cookie> = cookies
                    .iter()
                    .filter(|c| {
                        client_core::emission::control::sites_of(std::slice::from_ref(c))
                            .iter()
                            .any(|s| chosen.contains(s))
                    })
                    .cloned()
                    .collect();
                me.copy_cookies(bot.clone(), picked, chosen);
            });
            dlg.present(Some(&me.window));
        });
    }

    /// cookies given to bot's own Emission (started for it, out of sight, if it isn't running: its store's open in
    /// one process only, its own).
    fn copy_cookies(self: &Rc<Self>, bot: Profile, cookies: Vec<Cookie>, sites: Vec<String>) {
        let weak = Rc::downgrade(self);
        let done = move |got: Result<usize, String>| {
            let Some(me) = weak.upgrade() else { return };
            match got {
                Ok(_) => me.say(
                    "Sign-ins copied",
                    &format!("“{}” is now signed in to {}.", bot.name, sites.join(", ")),
                ),
                Err(why) => me.say("Couldn't copy the sign-ins", &why),
            }
        };
        if self.sockets.borrow().contains_key(&bot.id) {
            let adding = self.engine_add_cookies(&bot.id, cookies);
            glib::MainContext::default().spawn_local(async move { done(adding.await) });
            return;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        let (pid, bot_id) = (bot.id.clone(), bot.bot.clone().unwrap_or_default());
        std::thread::spawn(move || {
            let ask = AddCookiesRequest {
                op: "add_cookies".into(),
                cookies,
            };
            let call = || {
                profiles::call::<_, client_core::emission::protocol::AddCookiesReply>(
                    &pid,
                    &ask,
                    Duration::from_secs(30),
                )
                .map(|r| r.added)
            };
            // (started only if none's listening on its socket: a running one's errors said as they are)
            #[cfg(unix)]
            let listening = profiles::profile_socket(&pid)
                .is_ok_and(|p| std::os::unix::net::UnixStream::connect(p).is_ok());
            #[cfg(not(unix))]
            let listening = true;
            let mut got = call();
            if got.is_err() && !listening {
                let log = data_home().join(format!("agent-{}.log", &pid[..pid.len().min(8)]));
                let out = std::fs::OpenOptions::new().create(true).append(true).open(&log);
                let mut command = match std::env::current_exe() {
                    Ok(me) => std::process::Command::new(me),
                    Err(e) => {
                        let _ = tx.send(Err(format!("couldn't start the Bot's browser: {e}")));
                        return;
                    }
                };
                command.args(["--bot", &bot_id, "--agent"]).stdin(std::process::Stdio::null());
                if let Ok(out) = out {
                    if let Ok(err) = out.try_clone() {
                        command.stderr(err);
                    }
                    command.stdout(out);
                }
                // (its own session: the Bot's browser outlives this window, as the host's are)
                #[cfg(unix)]
                std::os::unix::process::CommandExt::process_group(&mut command, 0);
                let mut child = match command.spawn() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tx.send(Err(format!("couldn't start the Bot's browser: {e}")));
                        return;
                    }
                };
                let until = Instant::now() + Duration::from_secs(20);
                while Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(300));
                    got = call();
                    if got.is_ok() {
                        break;
                    }
                    if let Ok(Some(status)) = child.try_wait()
                        && !status.success()
                    {
                        got = Err(format!("the Bot's browser didn't start (its log: {})", log.display()));
                        break;
                    }
                }
                std::thread::spawn(move || {
                    let _ = child.wait(); // (reaped when it ends)
                });
            }
            let _ = tx.send(got);
        });
        glib::MainContext::default().spawn_local(async move {
            done(rx.await.unwrap_or_else(|_| Err("no answer".into())))
        });
    }

    /// cookies put in pid's store, which this process has open.
    fn engine_add_cookies(&self, pid: &str, cookies: Vec<Cookie>) -> Fut<Result<usize, String>> {
        #[cfg(target_os = "macos")]
        return web::add_cookies(pid, cookies);
        #[cfg(target_os = "linux")]
        {
            let events = self.events.borrow().clone().expect("made with the window");
            web::add_cookies(pid, cookies, &events)
        }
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

    /// name's profile gone, its data deleted: this window moved to Default first (its pages let go of it). Till its store's
    /// gone (WebKit asked again while its pages let go: seconds), it's not opened again (REMOVING).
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
        let weak = Rc::downgrade(self);
        let name = name.to_string();
        let gone = pid.clone();
        REMOVING.with_borrow_mut(|r| r.insert(pid.clone()));
        web::forget_profile_data(&pid, move |why| {
            REMOVING.with_borrow_mut(|r| r.remove(&gone));
            let Some(me) = weak.upgrade() else { return };
            if let Some(why) = why {
                me.give_back(&gone);
                me.say(&format!("Couldn't remove “{name}”"), &why);
                return;
            }
            note_leftover(&gone, true); // (deleted again next time: its closed pages may still write here)
            passwords::forget(&gone);
            forget_profile(&name);
            keep_pages(&gone, &[], 0, None);
            client_core::emission::history::forget(&data_home(), &gone);
            let _ = std::fs::remove_file(data_home().join("profiles").join(format!("{gone}.lock")));
            me.give_back(&gone);
        });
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
        if REMOVING.with_borrow(|r| r.contains(&pid)) {
            self.say("Profile not found", &format!("“{name}” is being removed."));
            return false;
        }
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
        if self.routing.borrow().active.is_some() {
            let _ = web::set_proxy(&self.profile_id.borrow(), None);
        }
        self.routing.take();
        self.switching.set(true);
        for t in self.ordered() {
            self.view.close_page(&t.page);
        }
        self.switching.set(false);
        let old = self.profile_id.replace(pid.clone());
        *self.profile.borrow_mut() = name.to_string();
        *self.open_said.borrow_mut() = None;
        *self.history.borrow_mut() = History::new(&data_home(), &pid);
        self.route_title();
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

    fn host_of(web: &Page) -> String {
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
        web: &Rc<Page>,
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
                chooser: None,
            },
        );
        id
    }

    /// A page's alert, confirm or prompt, Emission's own so the tools can answer it: finish told how it's answered.
    fn page_dialog(
        self: &Rc<Self>,
        web: &Rc<Page>,
        kind: DialogKind,
        message: String,
        default: String,
        finish: Box<dyn FnOnce(DialogAnswer)>,
    ) {
        let finish = Rc::new(RefCell::new(Some(finish)));
        let about = PromptInfo {
            message: Some(message.clone()),
            default: (kind == DialogKind::Prompt).then(|| default.clone()),
            ..PromptInfo::default()
        };
        let f = Rc::clone(&finish);
        let id = self.waits(
            web,
            kind.name(),
            about,
            Box::new(move |m| {
                let answer = match kind {
                    DialogKind::Alert => DialogAnswer::Alert,
                    DialogKind::Confirm => DialogAnswer::Confirm(m.accept),
                    DialogKind::Prompt => {
                        DialogAnswer::Prompt(m.accept.then(|| m.text.clone().unwrap_or_default()))
                    }
                };
                if let Some(f) = f.borrow_mut().take() {
                    f(answer);
                }
            }),
        );
        if self.agent {
            return;
        }
        let dlg = adw::AlertDialog::builder()
            .heading(format!("{} says", Self::host_of(web)))
            .body(&message)
            .close_response("cancel")
            .build();
        let entry = (kind == DialogKind::Prompt).then(|| {
            let e = gtk::Entry::builder()
                .text(&default)
                .activates_default(true)
                .build();
            dlg.set_extra_child(Some(&e));
            e
        });
        if kind != DialogKind::Alert {
            dlg.add_response("cancel", &say("common.cancel", &[]));
        }
        dlg.add_response("ok", &say("common.ok", &[]));
        dlg.set_default_response(Some("ok"));
        if kind == DialogKind::Alert {
            dlg.set_close_response("ok");
        }
        let weak = Rc::downgrade(self);
        let id2 = id.clone();
        dlg.connect_response(None, move |_, r| {
            if let Some(me) = weak.upgrade() {
                me.waiting.borrow_mut().remove(&id2);
            }
            let answer = match kind {
                DialogKind::Alert => DialogAnswer::Alert,
                DialogKind::Confirm => DialogAnswer::Confirm(r == "ok"),
                DialogKind::Prompt => DialogAnswer::Prompt((r == "ok").then(|| {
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
        self.present_waiting(&id, &dlg);
    }

    /// dlg shown for the prompt id (closed if the tools answer it first).
    fn present_waiting(&self, id: &str, dlg: &adw::AlertDialog) {
        if let Some(w) = self.waiting.borrow_mut().get_mut(id) {
            w.dialog = Some(dlg.clone());
        }
        dlg.present(Some(&self.window));
    }

    /// A site's own sign-in (HTTP authentication): answer(user, password), or None. Kept for the session only.
    fn sign_in(self: &Rc<Self>, web: &Rc<Page>, asked: SignIn, answer: Box<dyn FnOnce(Option<(String, String)>)>) {
        let answer = Rc::new(RefCell::new(Some(answer)));
        let a = Rc::clone(&answer);
        let about = PromptInfo {
            host: Some(asked.host.clone()),
            realm: Some(asked.realm.clone()),
            failed_before: Some(asked.failed_before),
            ..PromptInfo::default()
        };
        let id = self.waits(
            web,
            "sign_in",
            about,
            Box::new(move |m| {
                if let Some(a) = a.borrow_mut().take() {
                    a(m.accept.then(|| {
                        (
                            m.user.clone().unwrap_or_default(),
                            m.password.clone().unwrap_or_default(),
                        )
                    }));
                }
            }),
        );
        if self.agent {
            return;
        }
        let user = gtk::Entry::builder()
            .placeholder_text(say("browser.user_name", &[]))
            .activates_default(true)
            .build();
        let password = gtk::PasswordEntry::builder()
            .placeholder_text(say("browser.password", &[]))
            .activates_default(true)
            .show_peek_icon(true)
            .build();
        let fields = gtk::Box::new(gtk::Orientation::Vertical, 6);
        fields.append(&user);
        fields.append(&password);
        let mut body = if asked.realm.is_empty() {
            say("browser.sign_in", &[("host", asked.host.as_str().into())])
        } else {
            say(
                "browser.sign_in_realm",
                &[("host", asked.host.as_str().into()), ("realm", asked.realm.as_str().into())],
            )
        };
        if asked.failed_before {
            body = format!("That didn't work. {body}");
        }
        let dlg = adw::AlertDialog::builder()
            .heading("Sign In")
            .body(&body)
            .extra_child(&fields)
            .default_response("ok")
            .close_response("cancel")
            .build();
        dlg.add_response("cancel", &say("common.cancel", &[]));
        dlg.add_response("ok", "Sign In");
        dlg.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        let weak = Rc::downgrade(self);
        let id2 = id.clone();
        dlg.connect_response(None, move |_, r| {
            if let Some(me) = weak.upgrade() {
                me.waiting.borrow_mut().remove(&id2);
            }
            if let Some(a) = answer.borrow_mut().take() {
                a((r == "ok").then(|| (user.text().to_string(), password.text().to_string())));
            }
        });
        self.present_waiting(&id, &dlg);
    }

    /// Files for a page's file input: finish(the paths), or None.
    fn choose_files(self: &Rc<Self>, web: &Rc<Page>, asked: Files, finish: Box<dyn FnOnce(Option<Vec<PathBuf>>)>) {
        let finish = Rc::new(RefCell::new(Some(finish)));
        let f = Rc::clone(&finish);
        let about = PromptInfo {
            multiple: Some(asked.multiple),
            folders: Some(asked.folders),
            ..PromptInfo::default()
        };
        let id = self.waits(
            web,
            "files",
            about,
            Box::new(move |m| {
                let paths: Vec<PathBuf> = m
                    .files
                    .iter()
                    .map(PathBuf::from)
                    .filter(|p| p.exists())
                    .collect();
                if let Some(f) = f.borrow_mut().take() {
                    f((m.accept && !paths.is_empty()).then_some(paths));
                }
            }),
        );
        if self.agent {
            return;
        }
        let dialog = gtk::FileDialog::builder().modal(true).build();
        let cancel = gio::Cancellable::new();
        if let Some(w) = self.waiting.borrow_mut().get_mut(&id) {
            w.chooser = Some(cancel.clone());
        }
        let weak = Rc::downgrade(self);
        let done = move |files: Vec<gio::File>| {
            if let Some(me) = weak.upgrade() {
                me.waiting.borrow_mut().remove(&id);
            }
            let paths: Vec<PathBuf> = files.iter().filter_map(|f| f.path()).collect();
            if let Some(f) = finish.borrow_mut().take() {
                f((!paths.is_empty()).then_some(paths));
            }
        };
        let many = |r: Result<gio::ListModel, glib::Error>| {
            r.map(|l| (0..l.n_items()).filter_map(|i| l.item(i).and_downcast::<gio::File>()).collect())
                .unwrap_or_default()
        };
        let none = Some(&cancel);
        match (asked.folders, asked.multiple) {
            (true, true) => dialog.select_multiple_folders(Some(&self.window), none, move |r| done(many(r))),
            (true, false) => dialog.select_folder(Some(&self.window), none, move |r| done(r.into_iter().collect())),
            (false, true) => dialog.open_multiple(Some(&self.window), none, move |r| done(many(r))),
            (false, false) => dialog.open(Some(&self.window), none, move |r| done(r.into_iter().collect())),
        }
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

    fn open(self: &Rc<Self>, url: Option<&str>, opener: Option<web::Opener>) -> Rc<Tab> {
        self.made.set(self.made.get() + 1);
        let id = format!("tab{}{}", self.made.get(), self.run);
        let place = gtk::Box::builder().hexpand(true).vexpand(true).build();
        let pid = self.profile_id.borrow().clone();
        let for_bots = profiles::profiles()
            .iter()
            .any(|p| p.id == pid && p.bot.is_some());
        let events = self.events.borrow().clone().expect("made with the window");
        let web = Page::new(&place, &pid, opener, for_bots, events);
        let page = self.view.append(&place);
        page.set_title(&say("browser.untitled_tab", &[]));
        let tab = Rc::new(Tab {
            id,
            page: page.clone(),
            place: place.clone(),
            web: Rc::clone(&web),
            last: RefCell::new((PageState::default(), 0.0)),
            noted: RefCell::new((String::new(), String::new())),
        });
        self.tabs.borrow_mut().push(Rc::clone(&tab));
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
        self.let_go_waiting(&tab.web);
        tab.web.close();
    }

    /// What page left waiting (its dialogs, sign-ins, file choosers, and any whose page is gone) answered as cancelled,
    /// their dialogs closed: its tab closed, or the page gone on to another.
    fn let_go_waiting(&self, page: &Rc<Page>) {
        let gone: Vec<String> = self
            .waiting
            .borrow()
            .iter()
            .filter(|(_, w)| w.web.upgrade().is_none_or(|web| Rc::ptr_eq(&web, page)))
            .map(|(k, _)| k.clone())
            .collect();
        for id in gone {
            let w = self.waiting.borrow_mut().remove(&id); // (not held: closing its dialog answers it)
            if let Some(w) = w {
                if let Some(d) = &w.dialog {
                    d.force_close();
                }
                if let Some(c) = &w.chooser {
                    c.cancel();
                }
                (w.answer)(&PromptAnswer {
                    accept: false,
                    ..PromptAnswer::default()
                });
            }
        }
    }

    fn closing_window(&self) {
        if !self.done.get() {
            self.keep(true);
        }
        // (every prompt answered, as cancelled: an engine waits on each)
        let waiting: Vec<Waiting> = self.waiting.borrow_mut().drain().map(|(_, w)| w).collect();
        for w in waiting {
            (w.answer)(&PromptAnswer {
                accept: false,
                ..PromptAnswer::default()
            });
            if let Some(d) = &w.dialog {
                d.force_close();
            }
            if let Some(c) = &w.chooser {
                c.cancel();
            }
        }
        for t in self.tabs.borrow().iter() {
            t.web.close();
        }
        self.tabs.borrow_mut().clear();
        if self.routing.borrow().active.is_some() {
            let _ = web::set_proxy(&self.profile_id.borrow(), None);
        }
        self.routing.take();
        self.done.set(true);
    }

    fn close_current(&self) {
        if let Some(page) = self.view.selected_page() {
            self.view.close_page(&page);
        }
    }

    fn tick(self: &Rc<Self>) -> bool {
        if self.routing.borrow_mut().check() {
            self.route_title();
        }
        if self.done.get() {
            return false;
        }
        // (hosted: its host lets it go when idle and out of sight)
        if self.agent
            && !self.hosted
            && self.used.get().elapsed() > Duration::from_secs(AGENT_IDLE_S)
            && self.waiting.borrow().is_empty()
        {
            *self.leaving.borrow_mut() = Some("idle".into());
            self.leave();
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
    type Web = Page;

    fn tabs(&self) -> Vec<(String, Rc<Page>)> {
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

    fn open(&self, url: &str) -> (String, Rc<Page>) {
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
        // (answered first: its dialog, closed after, answers as cancelled, which is then too late)
        (w.answer)(ans);
        if let Some(d) = &w.dialog {
            d.force_close();
        }
        if let Some(c) = &w.chooser {
            c.cancel();
        }
        Ok(())
    }

    fn resize(&self, w: i64, h: i64, inner: (i64, i64)) {
        let (ww, wh) = (self.window.width() as i64, self.window.height() as i64);
        self.window
            .set_default_size((ww - inner.0 + w) as i32, (wh - inner.1 + h) as i32);
    }

    fn cookies(&self) -> Fut<Result<Vec<Cookie>, String>> {
        web::cookies(&self.profile_id.borrow())
    }

    fn add_cookies(&self, cookies: Vec<Cookie>) -> Fut<Result<usize, String>> {
        self.engine_add_cookies(&self.profile_id.borrow(), cookies)
    }

    fn sleep(&self, d: Duration) -> Fut<()> {
        Box::pin(glib::timeout_future(d))
    }
}

#[allow(dead_code)]
fn _profile_kept(_p: &Profile) {}

/// What a window's pages tell it (engine::PageEvents), the window held weakly (its pages are its own).
struct Events(std::rc::Weak<Window>);

impl PageEvents for Events {
    #[cfg(target_os = "macos")]
    fn allow_navigation(&self, url: &str) -> bool {
        let Some(me) = self.0.upgrade() else { return false };
        let result = me.routing.borrow_mut().navigation(url);
        if let Err(e) = result {
            me.tell(&e, None);
            return false;
        }
        true
    }
    fn opened(&self, opener: web::Opener) -> Option<Rc<Page>> {
        let me = self.0.upgrade()?;
        Some(Rc::clone(&me.open(None, Some(opener)).web))
    }

    fn moved_on(&self, page: &Rc<Page>) {
        if let Some(me) = self.0.upgrade() {
            me.let_go_waiting(page);
        }
    }

    fn closed(&self, page: &Rc<Page>) {
        let Some(me) = self.0.upgrade() else { return };
        let tab = me.tabs.borrow().iter().find(|t| Rc::ptr_eq(&t.web, page)).map(|t| t.page.clone());
        if let Some(tab) = tab {
            me.view.close_page(&tab);
        }
    }

    fn dialog(
        &self,
        page: &Rc<Page>,
        kind: DialogKind,
        message: String,
        default: String,
        finish: Box<dyn FnOnce(DialogAnswer)>,
    ) {
        match self.0.upgrade() {
            Some(me) => me.page_dialog(page, kind, message, default, finish),
            None => finish(match kind {
                DialogKind::Alert => DialogAnswer::Alert,
                DialogKind::Confirm => DialogAnswer::Confirm(false),
                DialogKind::Prompt => DialogAnswer::Prompt(None),
            }),
        }
    }

    fn sign_in(&self, page: &Rc<Page>, asked: SignIn, answer: Box<dyn FnOnce(Option<(String, String)>)>) {
        match self.0.upgrade() {
            Some(me) => me.sign_in(page, asked, answer),
            None => answer(None),
        }
    }

    fn files(&self, page: &Rc<Page>, asked: Files, finish: Box<dyn FnOnce(Option<Vec<PathBuf>>)>) {
        match self.0.upgrade() {
            Some(me) => me.choose_files(page, asked, finish),
            None => finish(None),
        }
    }

    fn saved(&self, path: &std::path::Path, why: Option<String>) {
        if let Some(me) = self.0.upgrade() {
            me.saved(path, why);
        }
    }
}

thread_local! {
    /// The profiles being removed, till their store's deleted (or that's refused): never opened meanwhile.
    static REMOVING: RefCell<std::collections::HashSet<String>> = RefCell::default();
}
