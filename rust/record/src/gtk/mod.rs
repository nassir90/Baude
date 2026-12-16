//! Record in gtk-rs (recordwindow.Window): the window's bar across the top (the left bar's toggle, the host whose
//! notebooks are listed, the notebook open in its middle, ☰); on the left the open notebook's pages, and under them
//! the notebooks, a drawer that folds away; in the middle what's open, a tab each (a page of notes, a chat read), the
//! tabs and the page one island set into the frame, as Baude's chat has its tabs. Toasts over its foot.

mod dialogs;
mod meta;
mod notes;
mod reader;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
    process::ExitCode,
    rc::{Rc, Weak},
    time::Duration,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    record::{
        BACKUP_EVERY_S, HOME, SAVE_MS, backup_zip, book,
        pages::{LINK_RE, page_target, short_page},
        hosted,
        store::{Notebook, OpenChat, Store},
        transcripts::session_facts,
    },
};
use client_core::desktop::Dot;
use frontend_gtk::{sidebar::TreeRow, style::Style};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita as adw;
use notes::{Editor, Pages};
use reader::Reader;

use crate::{APP_ID, Launch};

/// Record's own look over Baude's (recordui.CSS): the page's title, its text, a chat's bubbles, the notebooks' drawer.
const CSS: &str = "
.diary-title { font-size: 1.75em; font-weight: 800; }
.diary { font-size: 1.05em; background: transparent; }
entry.diary-title { background: none; }
entry.diary-title, entry.diary-title:focus-within { outline: none; box-shadow: none; padding-left: 0; padding-right: 0; }
.reader-user { background: @baude_raised; border-radius: 14px; padding: 8px 12px; }
.reader-assistant { padding: 4px 2px; }
.reader-assistant label.prose { font-size: 1.02em; }
dropdown.notes-host > button { padding: 2px 1px 2px 4px; min-height: 24px; }
dropdown.notes-host > button > box { border-spacing: 2px; }
.page-placeholder { font-style: italic; }
.meta-lit { background: alpha(@accent_bg_color, 0.30); border-radius: 6px; }
tabbar.record-tabs tab { background: none; box-shadow: none; }
tabbar.record-tabs tab:hover { background: alpha(@window_fg_color, 0.07); }
tabbar.record-tabs tab:selected { background: alpha(@window_fg_color, 0.10); }
.books-tabs { border-top: 1px solid alpha(@window_fg_color, 0.08); padding-top: 6px; padding-bottom: 2px; }
.books-tabs button.folder-arrow { min-width: 18px; min-height: 20px; padding: 0; opacity: 0.55; }
.books-tabs button.folder-arrow:hover { opacity: 0.9; }
.session-sidebar button.books-tab { min-height: 22px; min-width: 0; padding: 1px 6px; border-radius: 5px;
  font-size: 0.8em; font-weight: bold; opacity: 0.55; background: transparent; transition: none; }
.session-sidebar button.books-tab:hover { opacity: 0.85; background: alpha(@window_fg_color, 0.06); }
.session-sidebar button.books-tab.active { opacity: 1; background: alpha(@window_fg_color, 0.10); }
.session-sidebar button.books-tab.solo { padding-left: 2px; background: transparent; opacity: 0.6; }
.session-sidebar button.books-tab.solo:hover { background: transparent; opacity: 0.85; }
";

/// The notebooks' column, in px: the pages' column's width.
const BOOKS_WIDTH: i32 = 200;

/// What's open in a tab.
#[derive(Clone)]
enum Tab {
    Note(Rc<Editor>),
    Chat(Rc<Reader>),
    /// ☰ → Ongoing Feedback: Baude's own page (frontend_gtk::FixesPage), Record its host (B-70).
    Feedback(Rc<frontend_gtk::FixesPage>),
}

impl Tab {
    fn widget(&self) -> gtk::Widget {
        match self {
            Tab::Note(e) => e.root.clone().upcast(),
            Tab::Chat(r) => r.root.clone().upcast(),
            Tab::Feedback(f) => f.root.clone().upcast(),
        }
    }
}

pub struct Win {
    window: adw::ApplicationWindow,
    /// The window's content, with the views over it.
    over: gtk::Overlay,
    /// ☰ → Terminal's view, made as it's first opened.
    terminal: RefCell<Option<Rc<frontend_gtk::terminal::view::TerminalView>>>,
    /// ☰ → Kubernetes' and Databases' views (Baude's own, over this window: B-67), made as they're first opened.
    kube: RefCell<Option<Rc<frontend_gtk::resources::kube::KubeView>>>,
    /// The page of notes shown last (To notes writes there; else Home: B-100).
    last_note: RefCell<Option<String>>,
    /// #'s list's names: the chat read's folder's GitHub issues and pull requests (its catalogue's), and the folder
    /// they were last asked for (once each).
    issues: RefCell<Option<(String, Vec<client_core::ref_search::RefItem>)>>,
    issues_asked: RefCell<Option<String>>,
    docker: RefCell<Option<Rc<frontend_gtk::resources::docker::DockerView>>>,
    databases: RefCell<Option<Rc<frontend_gtk::resources::databases::DatabasesView>>>,
    store: RefCell<Store>,
    /// The notebook open, by id.
    current: RefCell<Option<String>>,
    title: gtk::Label,
    pages_list: gtk::ListBox,
    pages_reveal: gtk::Revealer,
    pages_arrow: gtk::Button,
    pages_box: gtk::Box,
    notebook_list: gtk::ListBox,
    books_reveal: gtk::Revealer,
    books_arrow: gtk::Button,
    tabs: adw::TabView,
    open: RefCell<Vec<(adw::TabPage, Tab)>>,
    content: gtk::Stack,
    toasts: adw::ToastOverlay,
    saving: RefCell<Option<glib::SourceId>>,
    switching: Cell<bool>,
    zipping: Cell<bool>,
    /// The tab a tab menu was opened on.
    menu_page: RefCell<Option<adw::TabPage>>,
    tab_actions: gio::SimpleActionGroup,
    me: RefCell<Weak<Win>>,
    /// The page list's and the notebooks' tree lines (Baude's left bar's), and the rows they're drawn from.
    pages_lines: gtk::DrawingArea,
    pages_tree: Rc<RefCell<Vec<TreeRow>>>,
    books_lines: gtk::DrawingArea,
    books_tree: Rc<RefCell<Vec<TreeRow>>>,
    books_tab: gtk::Button,
    bots_tab: gtk::Button,
    books_plus: gtk::Button,
    /// The host picked's notebooks (client_core::record::hosted::Books): this machine's Bots' docs, or another host's
    /// notebooks and its Bots' docs, with what's written in them still to send.
    hosted: RefCell<hosted::Books>,
    /// Hosts left with writes not yet taken there: sent on with each save, let go of once they're all in.
    parked: RefCell<Vec<hosted::Books>>,
    /// The Bots as Baude's left bar has them: each under the Bot that started it.
    bot_rows: RefCell<Vec<hosted::BotRow>>,
    /// Their pictures, by (session, stamp).
    bot_faces: RefCell<HashMap<(String, String), gdk::Texture>>,
    /// A read of the host's notebooks on its way (one at a time); read at least once since it was picked; its first
    /// notebook to be opened once they're in (picked from the dropdown).
    reading: Cell<bool>,
    read_once: Cell<bool>,
    open_first: Cell<bool>,
    /// The right panel (pre-Sayonara Record's side panel, BaudeInternal#674): the chat read's Files and Git, on Baude's
    /// own pages.
    panel_files: frontend_gtk::side_panel::files::View,
    panel_git: Rc<frontend_gtk::side_panel::git::View>,
    /// Every host the app knows, reached as Baude reaches them (client_core::network, read-only: Baude keeps its list).
    network: client_core::network::Network,
    /// The bar's host dropdown, and the hosts it lists (key, name, reachable); set from here, not picked.
    host_pick: gtk::DropDown,
    host_list: RefCell<Vec<(String, String, bool)>>,
    host_setting: Cell<bool>,
    /// The right panel's toggle and its pages (Meta, Files, Git).
    panel_toggle: gtk::ToggleButton,
    /// The notebooks' and pages' toggle; and, Maximised, what was shown before (☰ → Maximise the Chat: P827-2).
    side_toggle: gtk::ToggleButton,
    maximised: Cell<Option<(bool, bool)>>,
    panel_pages: adw::ViewStack,
    /// Meta, the right panel's first page: your conversation with it (meta.rs).
    meta: Rc<meta::MetaPanel>,
    /// The edits waiting on the open notebook's pages (proposed by Meta, a Bot, an agent), as its host has them; those
    /// accepted or rejected here, not listed again till their host no longer lists them as waiting.
    edits: RefCell<Vec<client_core::wire::types::Edit>>,
    decided: RefCell<HashSet<String>>,
}

/// What this machine's records.json calls this machine, as the host picked (recordstore.HERE_HOST).
const HERE_HOST: &str = "here";


pub fn run(launch: Launch) -> ExitCode {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let held: Rc<RefCell<Option<(Rc<Win>, Option<Style>)>>> = Rc::default();
    {
        let held = Rc::clone(&held);
        app.connect_activate(move |app| {
            glib::set_application_name("Record");
            let style = match Style::new(launch.theme.as_deref(), launch.dark) {
                Ok(style) => Some(style),
                Err(error) => {
                    eprintln!("record: the theme: {error}");
                    None
                }
            };
            if let Some(display) = gdk::Display::default() {
                let css = gtk::CssProvider::new();
                css.load_from_string(CSS);
                gtk::style_context_add_provider_for_display(
                    &display,
                    &css,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
                frontend_gtk::widgets::baude_icons(&display);
                frontend_gtk::widgets::app_icon(
                    &display,
                    APP_ID,
                    &[(
                        "scalable",
                        include_str!("../../../../schema/icons/apps/record.svg"),
                    )],
                );
            }
            let win = Win::new(app, &launch);
            win.window.present();
            // (its notes and chats drawn at the zoom settings.json keeps, Baude's Global Scale (and its ⌘+ and ⌘−),
            // following it as it changes: B-76)
            if let Ok(file) = client_core::state::SettingsFile::open_default() {
                use client_core::prefs::GeneralSettings;
                frontend_gtk::widgets::set_text_zoom(file.current().zoom());
                let mut changes = file.subscribe();
                glib::spawn_future_local(async move {
                    let _file = file;
                    while changes.changed().await.is_ok() {
                        let zoom = changes.borrow_and_update().zoom();
                        frontend_gtk::widgets::set_text_zoom(zoom);
                    }
                });
            }
            // (RECORD_ACT: one of the window's actions done a moment after it's up, for the screenshot drivers)
            if let Ok(act) = std::env::var("RECORD_ACT") {
                let w = win.window.clone();
                glib::timeout_add_seconds_local_once(1, move || {
                    let _ = WidgetExt::activate_action(&w, &format!("win.{act}"), None);
                });
            }
            // (RECORD_SIGNAL=on: the chat read's Signal switched on (and its links), for a shot of its names linked)
            if std::env::var("RECORD_SIGNAL").as_deref() == Ok("on") {
                let w = Rc::clone(&win);
                glib::timeout_add_seconds_local_once(1, move || {
                    let host: Rc<dyn frontend_gtk::side_panel::signal::SignalHost> = Rc::new(Names(w.weak()));
                    frontend_gtk::side_panel::signal::switches(&host, Some(true), Some(true));
                });
            }
            // (RECORD_ORG=LINE:up|down|left|right[:shift]: the caret put on that line of the page shown, then Alt and that
            // arrow, as Org mode's keys (B-45), for a shot of what they do)
            if let Ok(ask) = std::env::var("RECORD_ORG") {
                let w = Rc::clone(&win);
                glib::timeout_add_seconds_local_once(2, move || w.scene_org(&ask));
            }
            // (RECORD_TYPE=TEXT: typed at the end of the page shown, as a hand types (its @, + or # list comes up);
            // RECORD_CARD=NAME: that name's card as the pointer over its @name in the page shows it (B-52);
            // RECORD_TONOTES=NAME: a chat name's card as its toast (B-58), then To notes, as its button does (B-100))
            if let Ok(typed) = std::env::var("RECORD_TYPE") {
                let w = Rc::clone(&win);
                glib::timeout_add_seconds_local_once(2, move || {
                    if let Some(e) = w.shown_editor() {
                        e.type_at_end(&typed.replace("\\n", "\n"));
                    }
                });
            }
            if let Ok(ask) = std::env::var("RECORD_CARD") {
                let w = Rc::clone(&win);
                // (asked again and again till the shot: the host's chats come in their own time, and the real pointer
                // moving over the window would put the card away)
                let tries = Cell::new(0);
                glib::timeout_add_local(std::time::Duration::from_millis(150), move || {
                    tries.set(tries.get() + 1);
                    if tries.get() > 15 && let Some(e) = w.shown_editor() {
                        e.show_card(&ask);
                    }
                    if tries.get() > 40 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
                });
            }
            if let Ok(name) = std::env::var("RECORD_TONOTES") {
                let w = Rc::clone(&win);
                glib::timeout_add_seconds_local_once(2, move || {
                    use frontend_gtk::side_panel::signal::SignalHost;
                    Names(w.weak()).show_card(&name);
                    let w = Rc::clone(&w);
                    glib::timeout_add_seconds_local_once(1, move || w.to_notes(&name));
                });
            }
            // (RECORD_POPUP: a right-click menu opened a moment after it's up, for a shot of it: page, notebook, tab)
            if let Ok(which) = std::env::var("RECORD_POPUP") {
                let w = Rc::clone(&win);
                glib::timeout_add_seconds_local_once(2, move || w.scene_popup(&which));
            }
            // (RECORD_MENU: ☰ opened a moment after it's up, for a shot of the menu)
            if std::env::var_os("RECORD_MENU").is_some() {
                let w = win.window.clone();
                glib::timeout_add_seconds_local_once(2, move || {
                    let mut stack = vec![w.upcast::<gtk::Widget>()];
                    while let Some(widget) = stack.pop() {
                        if let Some(button) = widget.downcast_ref::<gtk::MenuButton>()
                            && button.icon_name().as_deref() == Some("open-menu-symbolic")
                        {
                            button.popup();
                            return;
                        }
                        let mut child = widget.first_child();
                        while let Some(c) = child {
                            child = c.next_sibling();
                            stack.push(c);
                        }
                    }
                });
            }
            // (RECORD_SHOT: the window drawn to that PNG a few seconds on (after RECORD_ACT's), then closed)
            if let Ok(path) = std::env::var("RECORD_SHOT") {
                let (w, app) = (win.window.clone(), app.clone());
                glib::timeout_add_seconds_local_once(5, move || {
                    let shot = gtk::Snapshot::new();
                    gtk::WidgetPaintable::new(Some(&w)).snapshot(&shot, f64::from(w.width()), f64::from(w.height()));
                    // (an open menu with it: RECORD_MENU's ☰)
                    frontend_gtk::snapshot_popovers(&w, &shot);
                    if let (Some(node), Some(renderer)) = (shot.to_node(), w.renderer())
                        && let Err(error) = renderer.render_texture(&node, None).save_to_png(&path)
                    {
                        eprintln!("record: {path}: {error}");
                    }
                    app.quit();
                });
            }
            *held.borrow_mut() = Some((win, style));
        });
    }
    // (the runtime entered for the whole run, as Baude's is: what's shared with it (Ongoing Feedback's page) spawns
    // its tasks from the main thread)
    let _entered = runtime().enter();
    let code = app.run_with_args::<&str>(&[]);
    if let Some((win, _)) = held.borrow().as_ref() {
        win.save_now();
    }
    if code == glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Record's window as Baude's shared dialogs' (Changelog, Mesh, Restart Daemon) window: this machine's host.
impl frontend_gtk::AppWindow for Win {
    fn window(&self) -> gtk::Window {
        self.window.clone().upcast()
    }
    fn network(&self) -> client_core::network::Network {
        self.network.clone()
    }
    fn here(&self) -> Option<String> {
        self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()))
    }
    fn toast(&self, toast: adw::Toast) {
        self.toasts.add_toast(toast);
    }
}

/// A page's host: the window, as its pages ask it things.
struct Host(Weak<Win>);

/// Record's window as Signal's host (B-48): the chats read drawn again as names are known, its toasts, its Git panel,
/// its Kubernetes and Databases views; no Signal page or header button of its own.
struct Names(Weak<Win>);

impl frontend_gtk::side_panel::signal::SignalHost for Names {
    fn key(&self) -> usize {
        self.0.as_ptr() as usize
    }
    fn client(&self, host: &str) -> Option<client_core::connection::Client> {
        self.0.upgrade()?.network.client(host)
    }
    fn toast(&self, text: &str, _show: bool) {
        if let Some(me) = self.0.upgrade() {
            me.toast(text, 4);
        }
    }
    fn has_notes(&self) -> bool {
        true
    }
    fn to_notes(&self, surface: &str) {
        if let Some(me) = self.0.upgrade() {
            me.to_notes(surface);
        }
    }
    /// A tool's, a skill's, a context's card: no Signal page here, so said in a toast for 6 seconds, To notes on it
    /// (recordhosts.ref_card with no pointer: B-58, B-100).
    fn show_card(&self, surface: &str) {
        let Some(me) = self.0.upgrade() else { return };
        let line = frontend_gtk::side_panel::signal::card_line(surface).unwrap_or_else(|| surface.to_owned());
        let toast = adw::Toast::builder().title(glib::markup_escape_text(&line)).timeout(6).button_label(frontend_gtk::side_panel::signal::TO_NOTES).build();
        let (weak, name) = (me.weak(), surface.to_owned());
        toast.connect_button_clicked(move |_| {
            if let Some(me) = weak.upgrade() {
                me.to_notes(&name);
            }
        });
        me.toasts.add_toast(toast);
    }
    fn relink(&self) {
        // (the chat shown's, the one Signal's for)
        if let Some(r) = self.0.upgrade().and_then(|me| me.shown_chat()) {
            r.redraw();
        }
    }
    fn show_git(&self, rev: Option<String>, sha: Option<String>, folder: Option<String>) {
        if let Some(me) = self.0.upgrade() {
            me.panel_toggle.set_active(true);
            me.panel_pages.set_visible_child_name("git");
            me.panel_git.focus(rev, sha, folder);
        }
    }
    fn git_hover(&self, lit: Option<client_core::side_panel::git::GitRef>) {
        if let Some(me) = self.0.upgrade() {
            me.panel_git.hover(lit);
        }
    }
    fn open_kubernetes(&self, context: &str, _namespace: Option<&str>, _kind: Option<&str>, _name: Option<&str>) -> bool {
        let Some(me) = self.0.upgrade() else { return false };
        me.kube().open(None, Some(context.to_owned()));
        true
    }
    fn open_database(&self, _container: &str, _database: &str, _schema: &str, _table: Option<&str>, _column: Option<&str>) -> bool {
        let Some(me) = self.0.upgrade() else { return false };
        me.databases().open(None);
        true
    }
}

/// Record's window as its Kubernetes and Databases views' host (B-67): this machine's host, the keys back to the
/// tabs (or the notebooks) as they close.
struct Resources(Weak<Win>);

impl Resources {
    /// This machine's host's key in the network.
    fn here_key(&self) -> Option<String> {
        let me = self.0.upgrade()?;
        me.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()))
    }
}

/// ☰'s views over the window, in Baude's order (client_core::main_menu::sections); no VTE on Windows, no Terminal.
const RECORD_VIEWS: [client_core::main_menu::Action; 5] = {
    use client_core::main_menu::Action::*;
    [Kubernetes, Docker, Databases, Terminal, Browser]
};

impl frontend_gtk::resources::ResourceHost for Resources {
    fn network(&self) -> Option<client_core::network::Network> {
        self.0.upgrade().map(|me| me.network.clone())
    }
    fn window(&self) -> Option<gtk::Window> {
        self.0.upgrade().map(|me| me.window.clone().upcast())
    }
    fn picked_host(&self) -> Option<String> {
        self.here()
    }
    fn here(&self) -> Option<String> {
        self.here_key()
    }
    fn focus_back(&self) {
        if let Some(me) = self.0.upgrade()
            && !(me.tabs.is_mapped() && me.tabs.grab_focus())
        {
            me.notebook_list.grab_focus();
        }
    }
    fn toast(&self, text: &str) {
        if let Some(me) = self.0.upgrade() {
            me.toast(text, 4);
        }
    }
}

/// Record's window as Send Feedback's host (frontend_gtk's one dialog, B-69): the note says the notebook, the chat read
/// in the tab shown and its folder; Attach sends that chat.
struct Feedback(Weak<Win>);

impl frontend_gtk::FeedbackHost for Feedback {
    fn window(&self) -> Option<gtk::Window> {
        self.0.upgrade().map(|w| w.window.clone().upcast())
    }
    fn context(&self) -> Vec<String> {
        let Some(me) = self.0.upgrade() else { return vec![] };
        let mut lines = vec![];
        if let Some(name) = me.with_current(|n| client_core::record::base_name(&n.name)) {
            lines.push(format!("- notebook: {name}"));
        }
        let folder = match me.shown_chat() {
            Some(r) => {
                let chat = r.chat.borrow().clone();
                lines.push(format!("- session: {} ({})", r.session(), chat.title));
                chat.cwd
            }
            None => std::env::current_dir().map(|d| d.display().to_string()).unwrap_or_default(),
        };
        lines.push(say("report.folder_line", &[("folder", folder.into())]));
        lines
    }
    fn has_chat(&self) -> bool {
        self.0.upgrade().is_some_and(|me| me.shown_chat().is_some())
    }
    fn transcript(&self) -> Option<String> {
        let chat = self.0.upgrade()?.shown_chat()?.chat.borrow().clone();
        Some(client_core::record::transcripts::chat_text(Path::new(&chat.path), &chat.title, &chat.cwd))
    }
    fn toast(&self, toast: adw::Toast) {
        if let Some(me) = self.0.upgrade() {
            me.toasts.add_toast(toast);
        }
    }
    fn client(&self) -> Option<client_core::connection::Client> {
        let me = self.0.upgrade()?;
        let here = me.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()))?;
        me.network.client(&here)
    }
}

impl Pages for Host {
    fn page_names(&self) -> Vec<String> {
        self.0
            .upgrade()
            .and_then(|w| w.with_current(|n| n.page_names()))
            .unwrap_or_default()
    }

    fn write(&self, page: &str, text: &str) {
        if let Some(w) = self.0.upgrade() {
            w.write_page(page, text);
        }
    }

    fn follow(&self, page: &str) {
        if let Some(w) = self.0.upgrade() {
            w.open_note(page, true);
        }
    }

    fn rename(&self, page: &str, to: &str) -> Result<String, String> {
        let w = self.0.upgrade().ok_or("gone")?;
        w.rename_page(page, to)
    }

    fn open_uri(&self, uri: &str) {
        if let Some(w) = self.0.upgrade() {
            gtk::UriLauncher::new(uri).launch(Some(&w.window), None::<&gio::Cancellable>, |_| {});
        }
    }

    fn decide(&self, page: &str, ids: Vec<String>, accept: bool, before: &str) {
        if let Some(w) = self.0.upgrade() {
            w.decide_edits(page, ids, accept, before);
        }
    }

    fn at_space(&self) -> (Vec<client_core::ref_search::RefItem>, String) {
        let Some(w) = self.0.upgrade() else { return Default::default() };
        let folder = w.read_folder();
        w.network.read(|app| {
            let (mut items, host) = client_core::ref_search::space(app, None);
            if let Some(folder) = folder {
                items.extend(client_core::ref_search::name_items(&folder, &host));
            }
            (items, host)
        })
    }

    fn page_texts(&self) -> std::collections::BTreeMap<String, String> {
        self.0.upgrade().and_then(|w| w.with_current(|n| n.pages.clone())).unwrap_or_default()
    }

    fn issues(&self, query: &str, then: Rc<dyn Fn()>) -> Option<Vec<client_core::ref_search::RefItem>> {
        let w = self.0.upgrade()?;
        let folder = w.read_folder()?;
        if let Some((f, items)) = &*w.issues.borrow()
            && *f == folder
        {
            return Some(client_core::ref_search::issue_search(items, query));
        }
        w.ask_issues(folder, then);
        None
    }

    fn open_citation(&self, url: &str) {
        let Some(w) = self.0.upgrade() else { return };
        use client_core::record::transcripts::{parse_citation, session_path};
        let Some((cite, path)) = parse_citation(url).and_then(|c| session_path(&c.session).map(|p| (c, p))) else {
            return w.toast("That chat isn't on this computer", 4);
        };
        let reader = w.open_chat(&path.to_string_lossy(), true);
        reader.show_message(&cite.message);
    }
}

/// A list's heading drawn by Baude's left bar's own code (frontend_gtk::sidebar::group_header): its name small, bold
/// and faint, an arrow that folds it, a + at its end; in a row of a list as Baude's headings are, so its padding is
/// theirs.
fn group_header(label: &str, plus_tip: &str) -> (gtk::ListBox, gtk::Button, gtk::Button) {
    let (head, arrow) = frontend_gtk::sidebar::group_header(label, "", false, false);
    let plus = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(plus_tip)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "sidebar-plus"])
        .build();
    head.append(&plus);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["navigation-sidebar"])
        .build();
    list.append(&gtk::ListBoxRow::builder().child(&head).activatable(false).selectable(false).build());
    (list, arrow, plus)
}

/// A list with Baude's tree lines drawn over it (frontend_gtk::sidebar::draw_tree), from the rows it's given.
fn tree_overlay(list: &gtk::ListBox) -> (gtk::Overlay, gtk::DrawingArea, Rc<RefCell<Vec<TreeRow>>>) {
    let rows: Rc<RefCell<Vec<TreeRow>>> = Rc::default();
    let lines = gtk::DrawingArea::builder().can_target(false).build();
    let held = Rc::clone(&rows);
    lines.set_draw_func(move |area, cr, _, _| frontend_gtk::sidebar::draw_tree(&held.borrow(), area, cr));
    let over = gtk::Overlay::builder().child(list).build();
    over.add_overlay(&lines);
    (over, lines, rows)
}

/// The runtime the host's connections run on (the Bots' docs, ☰ → Terminal's).
fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime for the host's connections")
    })
}

impl Win {
    fn new(app: &adw::Application, launch: &Launch) -> Rc<Self> {
        let (w, h) = launch.size.unwrap_or((1320, 860));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Record")
            .default_width(w)
            .default_height(h)
            .build();
        let store = Store::open();
        let store_host = store.host.clone();
        // ---- the left bar: the pages, and under them the notebooks
        let books = gtk::Box::new(gtk::Orientation::Vertical, 0);
        books.add_css_class("session-sidebar");
        let pages_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let (pages_head, pages_arrow, pages_plus) =
            group_header("Pages", "New page (+Name in a page makes one under it)");
        pages_box.append(&pages_head);
        let pages_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["navigation-sidebar", "headed"])
            .build();
        let (pages_over, pages_lines, pages_tree) = tree_overlay(&pages_list);
        let pages_reveal = gtk::Revealer::builder()
            .child(
                &gtk::ScrolledWindow::builder()
                    .vexpand(true)
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .child(&pages_over)
                    .build(),
            )
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(0)
            .reveal_child(!store.pages_folded)
            .vexpand(!store.pages_folded)
            .build();
        pages_box.append(&pages_reveal);
        pages_box.set_vexpand(!store.pages_folded);
        books.append(&pages_box);
        let books_head = gtk::Box::builder()
            .spacing(2)
            .css_classes(["sidebar-header", "books-tabs"])
            .build();
        let books_arrow = gtk::Button::builder()
            .valign(gtk::Align::Center)
            .css_classes(["flat", "folder-arrow"])
            .build();
        books_head.append(&books_arrow);
        // (Notebooks, and Bots beside it while this machine has any: each Bot's docs a notebook of its own, as
        // recordwindow's books tabs)
        let books_tab = gtk::Button::builder()
            .child(
                &gtk::Label::builder()
                    .label(book(true))
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build(),
            )
            .valign(gtk::Align::Center)
            .tooltip_text(book(true))
            .css_classes(["flat", "books-tab", "solo"])
            .build();
        books_head.append(&books_tab);
        let bots_tab = gtk::Button::builder()
            .child(&gtk::Label::builder().label(say("common.bots", &[])).build())
            .valign(gtk::Align::Center)
            .tooltip_text(say("common.bots", &[]))
            .css_classes(["flat", "books-tab"])
            .visible(false)
            .build();
        books_head.append(&bots_tab);
        books_head.append(&gtk::Box::builder().hexpand(true).build());
        let books_plus = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(format!("New {} (Ctrl+N)", book(false)))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "sidebar-plus"])
            .build();
        books_head.append(&books_plus);
        {
            let px = frontend_gtk::widgets::px;
            books_head.set_margin_start(
                (px("rows.margin") + px("rows.pad-h") + px("rows.header-start") - 10).max(4),
            );
            books_head.set_margin_end(px("rows.margin") + px("rows.pad-h"));
            books_head.set_margin_top(px("rows.space") + px("rows.pad") + px("rows.header-top"));
            books_head.set_margin_bottom(px("rows.pad"));
        }
        books.append(&books_head);
        let notebook_list = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar", "notebook-sidebar", "headed"])
            .build();
        let (books_over, books_lines, books_tree) = tree_overlay(&notebook_list);
        let books_reveal = gtk::Revealer::builder()
            .child(
                &gtk::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .propagate_natural_height(true)
                    .max_content_height(320)
                    .child(&books_over)
                    .build(),
            )
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(0)
            .reveal_child(!store.books_folded)
            .build();
        books.append(&books_reveal);
        let side = adw::ToolbarView::builder()
            .top_bar_style(adw::ToolbarStyle::Flat)
            .content(&books)
            .build();
        for class in ["record-books", "baude-frame", "baude-sidebar"] {
            side.add_css_class(class);
        }
        side.set_size_request(BOOKS_WIDTH, -1);
        side.set_hexpand(false);
        // ---- the middle: the tabs
        let tabs = adw::TabView::new();
        let tab_bar = adw::TabBar::builder().view(&tabs).autohide(false).build();
        tab_bar.add_css_class("inline");
        tab_bar.add_css_class("record-tabs");
        let tab_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        tab_box.append(&tab_bar);
        tab_box.append(&tabs);
        let content = gtk::Stack::new();
        let none = adw::StatusPage::builder()
            .icon_name("system-users-symbolic")
            .title(format!("Make a {}", book(false)))
            .build();
        let make = gtk::Button::builder()
            .label(format!("New {}", book(false)))
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        none.set_child(Some(&make));
        let inside_none = gtk::Box::new(gtk::Orientation::Vertical, 0);
        inside_none.append(&none);
        none.set_vexpand(true);
        frontend_gtk::widgets::inside(&inside_none);
        // (the tabs on the window's colour over the page, as embedded Emission's in Baude's window: only the page set in)
        frontend_gtk::widgets::inside(&tabs);
        content.add_named(&inside_none, Some("none"));
        content.add_named(&tab_box, Some("tabs"));
        let main = adw::ToolbarView::builder()
            .top_bar_style(adw::ToolbarStyle::Flat)
            .hexpand(true)
            .content(&content)
            .build();
        main.add_css_class("record-content");
        main.add_css_class("baude-frame");
        // ---- the window's bar
        let head = adw::HeaderBar::new();
        let side_toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .active(true)
            .tooltip_text(if cfg!(target_os = "macos") { "Notebooks and pages (⌘B)" } else { "Notebooks and pages (Ctrl+B)" })
            .build();
        head.pack_start(&side_toggle);
        let here = say("senders.local", &[]);
        let host = gtk::DropDown::new(Some(gtk::StringList::new(&[here.as_str()])), None::<gtk::Expression>);
        host.set_tooltip_text(Some(&format!(
            "The host whose {} are listed",
            book(true).to_lowercase()
        )));
        host.add_css_class("flat");
        host.add_css_class("notes-host");
        host.set_valign(gtk::Align::Center);
        head.pack_start(&host);
        let title = gtk::Label::builder()
            .max_width_chars(48)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["title", "baude-title"])
            .build();
        head.set_title_widget(Some(&title));
        let menu = gio::Menu::new();
        menu.append(Some("Open a Chat…"), Some("win.openchat"));
        menu.append(Some("Copy Link to This Page"), Some("win.copylink"));
        menu.append(
            Some(&say("window.copy_transcript", &[])),
            Some("win.copyreport"),
        );
        // (the view: Maximise the Chat, Full-width text, Wrap long lines, as Baude's: P827-2, P791-2)
        let view = gio::Menu::new();
        let maximise = gio::MenuItem::new(Some(&client_core::main_menu::Action::Maximise.label()), Some("win.maximise"));
        if let Some(accel) = client_core::main_menu::Action::Maximise.accel() {
            maximise.set_attribute_value("accel", Some(&frontend_gtk::widgets::accel(accel).to_variant()));
        }
        view.append_item(&maximise);
        view.append(
            Some(&say("meta_settings.full_width", &[])),
            Some("win.fullwidth"),
        );
        view.append(Some(&client_core::main_menu::Action::CodeWrap.label()), Some("win.codewrap"));
        menu.append_section(None, &view);
        // (Baude's views over the window, each Baude's split row (its name: this machine's host; its caret: another):
        // P506-2; their rows put in once the window's up (menu_rows))
        let tools = gio::Menu::new();
        for action in RECORD_VIEWS.into_iter().filter(|a| cfg!(not(windows)) || *a != client_core::main_menu::Action::Terminal) {
            let item = gio::MenuItem::new(None, None);
            item.set_attribute_value("custom", Some(&action.name().to_variant()));
            tools.append_item(&item);
        }
        menu.append_section(None, &tools);
        // (the chat's subscription's usage, Baude's ☰ row: P501-2)
        let usage = gio::Menu::new();
        let item = gio::MenuItem::new(None, None);
        item.set_attribute_value("custom", Some(&"usage".to_variant()));
        usage.append_item(&item);
        menu.append_section(None, &usage);
        let notebooks = gio::Menu::new();
        notebooks.append(
            Some(&format!("Export {}…", book(false))),
            Some("win.export"),
        );
        notebooks.append(
            Some(&format!("Export All {}…", book(true))),
            Some("win.exportall"),
        );
        menu.append_section(None, &notebooks);
        let app_menu = gio::Menu::new();
        let settings = gio::MenuItem::new(
            Some(&say("window.settings_title", &[])),
            Some("win.settings"),
        );
        settings.set_attribute_value("accel", Some(&"<primary>comma".to_variant()));
        app_menu.append_item(&settings);
        // (Changelog and Mesh, Baude's own dialogs over Record's window: P244-2, P344-2)
        app_menu.append(Some(&client_core::main_menu::Action::Changelog.label()), Some("win.changelog"));
        app_menu.append(Some(&client_core::main_menu::Action::Mesh.label()), Some("win.mesh"));
        menu.append_section(None, &app_menu);
        // (Restart Record, the menu's last: saved, and the process replaced by a fresh Record on the code built now,
        // which opens the notebook and tabs as they were)
        // (Send Feedback… (⌘.), Baude's own dialog over Record's window, and Ongoing Feedback, its page in a tab: B-69, B-70)
        let feedback = gio::Menu::new();
        let send = gio::MenuItem::new(Some(&client_core::main_menu::Action::Feedback.label()), Some("win.feedback"));
        send.set_attribute_value("accel", Some(&"<primary>period".to_variant()));
        feedback.append_item(&send);
        feedback.append(Some(&client_core::main_menu::Action::OngoingFeedback.label()), Some("win.fixes"));
        menu.append_section(None, &feedback);
        let restart = gio::Menu::new();
        restart.append(Some(&say("code_apart.restart_app", &[("app", "Record".into())])), Some("win.restart"));
        // (Restart Daemon, last: this machine's host, once nothing runs, as Baude's: P393-2)
        restart.append(Some(&client_core::main_menu::Action::RestartDaemon.label()), Some("win.restartdaemon"));
        menu.append_section(None, &restart);
        let menu_button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&menu)
            .tooltip_text(say("chat_header.menu", &[]))
            .build();
        head.pack_end(&menu_button);
        // (the right panel: Files and Git of the chat read, Baude's own pages, shown as its toggle says)
        let panel_files = frontend_gtk::side_panel::files::View::new();
        let panel_git = Rc::new(frontend_gtk::side_panel::git::View::new());
        let pages = adw::ViewStack::new();
        // (Meta first, then Files and Git: recordwindow's right_stack)
        let meta_panel = meta::MetaPanel::new();
        pages.add_titled_with_icon(&meta_panel.root, Some("meta"), &say("meta_settings.title", &[]), "baude-meta-symbolic");
        pages.add_titled_with_icon(&panel_files.widget(), Some("files"), &client_core::side_panel::Page::Files.title(), "folder-symbolic");
        pages.add_titled_with_icon(&frontend_gtk::side_panel::PanelPage::root(panel_git.as_ref()), Some("git"), &client_core::side_panel::Page::Git.title(), "git-symbolic");
        let switcher = adw::ViewSwitcher::builder().stack(&pages).policy(adw::ViewSwitcherPolicy::Wide).build();
        let right = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(340).visible(false).css_classes(["record-panel"]).build();
        right.append(&switcher);
        pages.set_vexpand(true);
        right.append(&pages);
        let panel_toggle = gtk::ToggleButton::builder().icon_name("sidebar-show-right-symbolic").tooltip_text(say("side_panel.toggle_tip", &[])).build();
        head.pack_end(&panel_toggle);
        {
            let right = right.downgrade();
            panel_toggle.connect_toggled(move |t| {
                if let Some(r) = right.upgrade() {
                    r.set_visible(t.is_active());
                }
            });
        }
        let split = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        split.append(&side);
        split.append(&main);
        split.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        split.append(&right);
        let framed = adw::ToolbarView::builder().content(&split).build();
        framed.add_css_class("baude-frame");
        framed.add_top_bar(&head);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&framed));
        // (a theme's scene behind it all, as recordwindow's themescene hook: the content's its stage, home while no
        // notebook's open; on glass the left bar, and the content once one is)
        let shown = {
            let (side, stage) = (side.downgrade(), content.downgrade());
            frontend_gtk::scene::window_on_glass(&window, &toasts, &content, move || {
                let chat = stage
                    .upgrade()
                    .is_some_and(|s| s.visible_child_name().as_deref() == Some("tabs"));
                let mut panes: Vec<gtk::Widget> =
                    side.upgrade().into_iter().map(|w| w.upcast()).collect();
                if chat {
                    panes.extend(stage.upgrade().map(|w| w.upcast()));
                }
                (
                    if chat {
                        baude_scene::Shot::Chat
                    } else {
                        baude_scene::Shot::Home
                    },
                    panes,
                )
            })
        };
        // (views over the whole window: ☰ → Terminal's)
        let over = gtk::Overlay::builder().child(&shown).build();
        window.set_content(Some(&over));
        let me = Rc::new(Self {
            over,
            terminal: RefCell::new(None),
            kube: RefCell::new(None),
            last_note: RefCell::default(),
            issues: RefCell::default(),
            issues_asked: RefCell::default(),
            docker: RefCell::new(None),
            databases: RefCell::new(None),
            window,
            store: RefCell::new(store),
            current: RefCell::new(None),
            title,
            pages_list,
            pages_reveal,
            pages_arrow,
            pages_box,
            notebook_list,
            books_reveal,
            books_arrow,
            tabs,
            open: RefCell::new(Vec::new()),
            content,
            toasts,
            saving: RefCell::new(None),
            switching: Cell::new(false),
            zipping: Cell::new(false),
            menu_page: RefCell::new(None),
            tab_actions: gio::SimpleActionGroup::new(),
            me: RefCell::new(Weak::new()),
            pages_lines,
            pages_tree,
            books_lines,
            books_tree,
            books_tab: books_tab.clone(),
            bots_tab: bots_tab.clone(),
            books_plus: books_plus.clone(),
            hosted: RefCell::new(hosted::Books::new(&store_host)),
            parked: RefCell::default(),
            bot_rows: RefCell::default(),
            bot_faces: RefCell::default(),
            reading: Cell::new(false),
            read_once: Cell::new(false),
            open_first: Cell::new(false),
            panel_files: panel_files.clone(),
            panel_git: Rc::clone(&panel_git),
            network: {
                let _inside = runtime().enter();
                client_core::network::Network::start(client_core::network::NetworkOptions {
                    readonly: true,
                    identity: client_core::connection::Identity { client: "record".into(), ..Default::default() },
                    ..Default::default()
                })
                .unwrap_or_else(|_| client_core::network::Network::in_browser(Default::default()))
            },
            host_pick: host.clone(),
            host_list: RefCell::default(),
            host_setting: Cell::new(false),
            panel_toggle: panel_toggle.clone(),
            side_toggle: side_toggle.clone(),
            maximised: Cell::new(None),
            panel_pages: pages.clone(),
            meta: meta_panel,
            edits: RefCell::default(),
            decided: RefCell::default(),
        });
        *me.me.borrow_mut() = Rc::downgrade(&me);
        me.panel_git.connect_host(Rc::new(RecordGit(Rc::downgrade(&me))));
        me.meta_connect();
        me.watch_edits();
        // (meta:TEXT: said to Meta once this machine's host is reached)
        if let Some(text) = launch.scene.iter().find_map(|s| s.strip_prefix("meta:")) {
            me.meta_scene(text.to_owned());
        }
        me.sync_arrows();
        // ---- what's clicked
        let weak = Rc::downgrade(&me);
        side_toggle.connect_toggled(move |t| {
            if let Some(_me) = weak.upgrade() {
                side.set_visible(t.is_active());
            }
        });
        // (Ctrl+B / ⌘B, as its tooltip says: the notebooks and pages shown or hidden)
        let side_keys = gtk::ShortcutController::new();
        side_keys.set_scope(gtk::ShortcutScope::Global);
        let toggle = side_toggle.downgrade();
        side_keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<primary>b"),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(t) = toggle.upgrade() {
                    t.set_active(!t.is_active());
                }
                glib::Propagation::Stop
            })),
        ));
        me.window.add_controller(side_keys);
        let weak = Rc::downgrade(&me);
        pages_plus.connect_clicked(move |_| {
            if let Some(me) = weak.upgrade() {
                me.ask_new_page(None);
            }
        });
        let weak = Rc::downgrade(&me);
        pages_arrow_click(&me.pages_arrow, move || {
            if let Some(me) = weak.upgrade() {
                let folded = me.pages_reveal.reveals_child();
                me.fold_pages(folded);
            }
        });
        for (button, tab) in [(&books_tab, "notebooks"), (&bots_tab, "bots")] {
            let weak = Rc::downgrade(&me);
            button.connect_clicked(move |_| {
                if let Some(me) = weak.upgrade() {
                    me.pick_books_tab(tab);
                }
            });
        }
        let weak = Rc::downgrade(&me);
        me.books_arrow.connect_clicked(move |_| {
            if let Some(me) = weak.upgrade() {
                let folded = me.books_reveal.reveals_child();
                me.fold_books(folded);
            }
        });
        for button in [&books_plus, &make] {
            let weak = Rc::downgrade(&me);
            button.connect_clicked(move |_| {
                if let Some(me) = weak.upgrade() {
                    me.new_notebook();
                }
            });
        }
        let weak = Rc::downgrade(&me);
        me.notebook_list.connect_row_selected(move |_, row| {
            if let Some(me) = weak.upgrade()
                && let Some(row) = row
            {
                let id = row.widget_name().to_string();
                me.show(Some(&id));
            }
        });
        let weak = Rc::downgrade(&me);
        me.pages_list.connect_row_activated(move |_, row| {
            if let Some(me) = weak.upgrade() {
                me.open_note(&row.widget_name(), true);
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::F2
                && let Some(me) = weak.upgrade()
            {
                me.ask_rename();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        me.notebook_list.add_controller(keys);
        let weak = Rc::downgrade(&me);
        me.tabs.connect_selected_page_notify(move |_| {
            if let Some(me) = weak.upgrade() {
                me.tab_shown();
            }
        });
        let weak = Rc::downgrade(&me);
        me.tabs.connect_close_page(move |tabs, page| {
            if let Some(me) = weak.upgrade() {
                me.open.borrow_mut().retain(|(p, _)| p != page);
                tabs.close_page_finish(page, true);
                me.keep_open();
                me.fill_pages();
                if tabs.n_pages() == 0 && me.current.borrow().is_some() {
                    me.content.set_visible_child_name("tabs");
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(&me);
        me.tabs.connect_setup_menu(move |_, page| {
            if let Some(me) = weak.upgrade() {
                me.tab_menu_for(page);
            }
        });
        me.tabs.set_menu_model(Some(&tab_menu()));
        me.actions(app);
        me.menu_rows();
        let weak = Rc::downgrade(&me);
        me.window.connect_close_request(move |_| {
            if let Some(me) = weak.upgrade() {
                me.save_now();
            }
            glib::Propagation::Proceed
        });
        // ---- what it had
        me.fill_sidebar();
        let chats = me.store.borrow().chats.clone();
        let first = me.store.borrow().notebooks.first().map(|n| n.id.clone());
        let wanted = launch.notebook.as_ref().and_then(|name| {
            me.store
                .borrow()
                .notebooks
                .iter()
                .find(|n| n.full_name().to_lowercase() == name.to_lowercase())
                .map(|n| n.id.clone())
        });
        match wanted
            .or_else(|| {
                me.store
                    .borrow()
                    .open
                    .clone()
                    .filter(|id| me.store.borrow().find(id).is_some())
            })
            .or(first)
            .filter(|_| me.here())
        {
            Some(id) => me.select(&id),
            None => me.show(None),
        }
        // (the host dropdown: picked, that host's notebooks and Bots' docs)
        me.fill_hosts();
        let weak = Rc::downgrade(&me);
        me.host_pick.connect_selected_notify(move |pick| {
            if let Some(me) = weak.upgrade()
                && !me.host_setting.get()
            {
                let key = me.host_list.borrow().get(pick.selected() as usize).map(|(k, ..)| k.clone());
                if let Some(key) = key {
                    me.pick_host(key);
                }
            }
        });
        for chat in chats {
            if Path::new(&chat.path).exists() {
                me.open_chat(&chat.path, false);
            }
        }
        if let Some(chat) = &launch.chat {
            me.open_chat(chat, true);
        }
        // ---- the Record running here: later starts' requests, other hosts' changes (record.sock: client-core listen)
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        match client_core::record::listen::listen(tx) {
            Ok(listener) => {
                let weak = Rc::downgrade(&me);
                glib::spawn_future_local(async move {
                    let _listener = listener; // (the socket kept as long as requests are taken)
                    while let Some(req) = rx.recv().await {
                        let Some(me) = weak.upgrade() else { break };
                        me.asked(req);
                    }
                });
            }
            Err(e) => eprintln!("record: record.sock: {e}"),
        }
        // (the host picked's notebooks: as soon as it's reached, and again every 20 s, as its Bots write; the dropdown's
        // hosts as they are, one come or gone)
        me.open_first.set(!me.here());
        let weak = Rc::downgrade(&me);
        let tick = Cell::new(0u32);
        glib::timeout_add_seconds_local(1, move || match weak.upgrade() {
            Some(me) => {
                tick.set(tick.get() + 1);
                if !me.read_once.get() || tick.get() % 20 == 0 {
                    me.read_host();
                }
                if tick.get() % 5 == 0 {
                    me.fill_hosts();
                }
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        // (the notebooks rolled into the one zip every 10 minutes, if they've changed: roll_backup)
        let weak = Rc::downgrade(&me);
        glib::timeout_add_seconds_local(BACKUP_EVERY_S as u32, move || match weak.upgrade() {
            Some(me) => {
                me.roll_backup();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        me
    }

    /// A request on record.sock: what a later start was for, or another host's changes taken in.
    fn asked(&self, req: client_core::record::listen::Request) {
        use client_core::record::listen::Request;
        match req {
            Request::Open(open) => {
                if let Some(chat) = open.chat.filter(|c| Path::new(c).exists()) {
                    self.open_chat(&chat, true);
                }
                let id = open.notebook.and_then(|name| {
                    self.store
                        .borrow()
                        .notebooks
                        .iter()
                        .find(|n| {
                            n.id == name || n.full_name().to_lowercase() == name.to_lowercase()
                        })
                        .map(|n| n.id.clone())
                });
                if let Some(id) = id {
                    self.select(&id);
                }
                self.window.present();
            }
            Request::Notes { changes, taken } => {
                self.save_now(); // (what's typed here first, so a page changed both ways keeps both)
                let ok = self.store.borrow_mut().take_changes(&changes);
                let open = self.store.borrow().open.clone();
                self.fill_sidebar();
                self.show(
                    open.as_deref()
                        .filter(|id| self.store.borrow().find(id).is_some()),
                );
                let _ = taken.send(ok);
            }
        }
    }

    fn weak(&self) -> Weak<Win> {
        self.me.borrow().clone()
    }

    fn with_current<T>(
        &self,
        f: impl FnOnce(&client_core::record::store::Notebook) -> T,
    ) -> Option<T> {
        let id = self.current.borrow().clone()?;
        self.book(&id, f)
    }

    /// A notebook by its id: records.json's, or a Bot's docs.
    fn book<T>(&self, id: &str, f: impl FnOnce(&Notebook) -> T) -> Option<T> {
        if let Some(n) = self.hosted.borrow().find(id) {
            return Some(f(n));
        }
        if !self.here() {
            return None;
        }
        self.store.borrow().find(id).map(f)
    }

    fn book_mut<T>(&self, id: &str, f: impl FnOnce(&mut Notebook) -> T) -> Option<T> {
        if let Some(n) = self.hosted.borrow_mut().find_mut(id) {
            return Some(f(n));
        }
        if !self.here() {
            return None;
        }
        self.store.borrow_mut().find_mut(id).map(f)
    }

    /// ☰ → Terminal's view over the window (terminalpane.TerminalView, Baude's): terminals run by this machine's host
    /// process, the host Record reaches.
    fn terminal(self: &Rc<Self>) -> Rc<frontend_gtk::terminal::view::TerminalView> {
        use frontend_gtk::terminal::view::{Hosts, TerminalView, hosted_on};
        if let Some(view) = &*self.terminal.borrow() {
            return Rc::clone(view);
        }
        frontend_gtk::terminal::bots::terminals().set_app("record", None);
        let runtime = runtime().handle().clone();
        const HERE: &str = "here";
        let network = self.network.clone();
        let hosts = Hosts {
            picked: Box::new(|| Some(HERE.to_owned())),
            // (this machine's host straight on its socket; another (☰'s caret: P416-2) through the network)
            run: Box::new(move |key, attach| match key {
                HERE => Some(hosted_on(
                    HERE,
                    client_core::terminal::this_name(),
                    client_core::connection::Endpoint::Local,
                    runtime.clone(),
                    attach,
                )),
                _ => frontend_gtk::terminal::view::hosted_in(&network, key, attach, runtime.clone()),
            }),
        };
        let weak = Rc::downgrade(self);
        let view = TerminalView::new(&self.window, hosts, move || {
            // (the notebook's tabs, or with none open the list of notebooks)
            if let Some(me) = weak.upgrade()
                && !(me.tabs.is_mapped() && me.tabs.grab_focus())
            {
                me.notebook_list.grab_focus();
            }
        });
        self.over.add_overlay(&view.root);
        *self.terminal.borrow_mut() = Some(Rc::clone(&view));
        view
    }

    /// ☰'s split rows (Baude's: P506-2) and its usage row (P501-2), put in the menu button's popover.
    fn menu_rows(self: &Rc<Self>) {
        let Some(popover) = frontend_gtk::main_menu::menu_button(self.window.upcast_ref())
            .and_then(|b| b.popover())
            .and_downcast::<gtk::PopoverMenu>()
        else {
            return;
        };
        for action in RECORD_VIEWS.into_iter().filter(|a| cfg!(not(windows)) || *a != client_core::main_menu::Action::Terminal) {
            let weak = self.weak();
            let open: Rc<dyn Fn(Option<String>)> = Rc::new(move |host| {
                if let Some(me) = weak.upgrade() {
                    me.open_view(action, host);
                }
            });
            let row = frontend_gtk::main_menu::family_row_on(&self.network, &popover, action, open);
            // (RECORD_MENU=<view>: that row's caret opened with ☰, for a shot of its hosts)
            if std::env::var("RECORD_MENU").as_deref() == Ok(action.name()) {
                let caret = row.last_child().and_downcast::<gtk::MenuButton>();
                popover.connect_show(move |_| {
                    if let Some(caret) = caret.clone() {
                        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || caret.popup());
                    }
                });
            }
            popover.add_child(&row, action.name());
        }
        // (whose: the chat shown's subscription, else Claude's on this machine's host; no Subscriptions page in
        // Record, so it's a row to read)
        use frontend_gtk::main_menu::UsageView;
        let weak = self.weak();
        let whose = Box::new(move || {
            let me = weak.upgrade()?;
            let here = Resources(me.weak()).here_key()?;
            if let Some(reader) = me.shown_chat()
                && let Some(found) = UsageView::chat_target(&me.network, &here, &reader.session())
            {
                return Some(found);
            }
            Some(UsageView::claude_on(here))
        });
        let usage = UsageView::new_on(&self.network, &popover, whose, None);
        popover.add_child(&usage.button, "usage");
        popover.connect_show(move |_| usage.refresh());
    }

    /// A view over the window opened from ☰ on a host (None: this machine's).
    fn open_view(self: &Rc<Self>, action: client_core::main_menu::Action, host: Option<String>) {
        use client_core::main_menu::Action;
        let here = Resources(self.weak()).here_key();
        match action {
            Action::Kubernetes => self.kube().open(host, None),
            Action::Docker => self.docker().open(host, None),
            Action::Databases => self.databases().open(host),
            Action::Terminal => self.terminal().open(host.filter(|h| Some(h) != here.as_ref())),
            Action::Browser => match host.filter(|h| Some(h) != here.as_ref()) {
                // (another host's browser in a window of its own: Baude's)
                Some(remote) => frontend_gtk::side_panel::browser::remote_profile_on(self.network.clone(), self.window.application(), remote),
                // (this machine's: its host brings Emission's window up, else starts it)
                None => {
                    let client = here.and_then(|k| self.network.client(&k));
                    let weak = self.weak();
                    frontend_gtk::main_menu::browser_here(client, move |e| {
                        if let Some(me) = weak.upgrade() {
                            me.toast(e, 4);
                        }
                    });
                }
            },
            _ => {}
        }
    }

    /// ☰ → Docker's view over the window (Baude's own), on this machine's host or the one picked.
    fn docker(self: &Rc<Self>) -> Rc<frontend_gtk::resources::docker::DockerView> {
        if let Some(view) = &*self.docker.borrow() {
            return Rc::clone(view);
        }
        let host: Rc<dyn frontend_gtk::resources::ResourceHost> = Rc::new(Resources(self.weak()));
        let view = frontend_gtk::resources::docker::DockerView::new(&host, false);
        self.over.add_overlay(&view.root());
        *self.docker.borrow_mut() = Some(Rc::clone(&view));
        view
    }

    /// ☰ → Kubernetes' view over the window (Baude's own: B-67), on this machine's host.
    fn kube(self: &Rc<Self>) -> Rc<frontend_gtk::resources::kube::KubeView> {
        if let Some(view) = &*self.kube.borrow() {
            return Rc::clone(view);
        }
        let host: Rc<dyn frontend_gtk::resources::ResourceHost> = Rc::new(Resources(self.weak()));
        let view = frontend_gtk::resources::kube::KubeView::new(&host, false);
        self.over.add_overlay(&view.root());
        *self.kube.borrow_mut() = Some(Rc::clone(&view));
        view
    }

    /// ☰ → Databases' view over the window (Baude's own: B-67), on this machine's host.
    fn databases(self: &Rc<Self>) -> Rc<frontend_gtk::resources::databases::DatabasesView> {
        if let Some(view) = &*self.databases.borrow() {
            return Rc::clone(view);
        }
        let host: Rc<dyn frontend_gtk::resources::ResourceHost> = Rc::new(Resources(self.weak()));
        let view = frontend_gtk::resources::databases::DatabasesView::new(&host);
        self.over.add_overlay(&view.root);
        *self.databases.borrow_mut() = Some(Rc::clone(&view));
        view
    }

    fn actions(self: &Rc<Self>, app: &adw::Application) {
        let add = |name: &str, f: Box<dyn Fn(&Rc<Win>)>| {
            let a = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(me) = weak.upgrade() {
                    f(&me);
                }
            });
            self.window.add_action(&a);
        };
        add("restart", Box::new(|me| me.restart()));
        add("changelog", Box::new(|me| frontend_gtk::changelog(me, None)));
        add("mesh", Box::new(|me| frontend_gtk::mesh(me)));
        add("restartdaemon", Box::new(|me| frontend_gtk::restart_daemon(me)));
        add("maximise", Box::new(|me| me.toggle_maximised()));
        // (Wrap long lines: settings.json's, as Baude's ☰ and Settings keep it)
        if let Ok(file) = client_core::state::SettingsFile::open_default() {
            use client_core::prefs::{Flag, GeneralSettings};
            let file = Rc::new(file);
            let wrap = gio::SimpleAction::new_stateful("codewrap", None, &file.current().flag(Flag::CodeWrap).to_variant());
            let saving = Rc::clone(&file);
            wrap.connect_change_state(move |a, value| {
                if let Some(on) = value.and_then(|v| v.get::<bool>()) {
                    a.set_state(&on.to_variant());
                    let _ = saving.update(|s| Flag::CodeWrap.set(s, on));
                }
            });
            self.window.add_action(&wrap);
            let (a, mut changes) = (wrap.downgrade(), file.subscribe());
            glib::spawn_future_local(async move {
                let _file = file;
                while changes.changed().await.is_ok() {
                    let on = changes.borrow_and_update().flag(Flag::CodeWrap);
                    match a.upgrade() {
                        Some(a) => a.set_state(&on.to_variant()),
                        None => break,
                    }
                }
            });
        }
        add("kube", Box::new(|me| me.kube().open(None, None)));
        add("databases", Box::new(|me| me.databases().open(None)));
        add("docker", Box::new(|me| me.docker().open(None, None)));
        add("feedback", Box::new(|me| frontend_gtk::open_feedback_on(Rc::new(Feedback(me.weak())))));
        add("fixes", Box::new(|me| me.open_feedback_tab()));
        add("openchat", Box::new(|me| me.choose_chat()));
        add("copylink", Box::new(|me| me.copy_link(None)));
        add("copyreport", Box::new(|me| me.copy_transcript()));
        add("rename", Box::new(|me| me.ask_rename()));
        add("delete", Box::new(|me| me.ask_delete()));
        add("new", Box::new(|me| me.new_notebook()));
        add(
            "export",
            Box::new(|me| {
                if let Some(n) = me.with_current(|n| n.clone()) {
                    dialogs::ask_export(me, vec![n.clone()], &n.full_name());
                }
            }),
        );
        add(
            "exportall",
            Box::new(|me| {
                let all = me.store.borrow().notebooks.clone();
                dialogs::ask_export(me, all, &book(true));
            }),
        );
        add("settings", Box::new(|me| dialogs::settings(me)));
        add("terminal", Box::new(|me| me.terminal().open(None)));
        let wide = gio::SimpleAction::new_stateful(
            "fullwidth",
            None,
            &self.store.borrow().full_width.to_variant(),
        );
        let weak = Rc::downgrade(self);
        wide.connect_change_state(move |a, v| {
            if let (Some(me), Some(v)) = (weak.upgrade(), v.and_then(|v| v.get::<bool>())) {
                a.set_state(&v.to_variant());
                me.set_full_width(v);
            }
        });
        self.window.add_action(&wide);
        let tab_actions = &self.tab_actions;
        for name in ["copylink", "rename"] {
            let a = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            let name = name.to_string();
            a.connect_activate(move |_, _| {
                if let Some(me) = weak.upgrade() {
                    let page = me.menu_page.borrow().clone();
                    let tab = page.and_then(|p| {
                        me.open
                            .borrow()
                            .iter()
                            .find(|(q, _)| *q == p)
                            .map(|(_, t)| t.clone())
                    });
                    if let Some(tab) = tab {
                        if name == "copylink" {
                            me.copy_link(Some(&tab));
                        } else if let Tab::Chat(r) = tab {
                            me.ask_rename_chat(&r);
                        }
                    }
                }
            });
            tab_actions.add_action(&a);
        }
        self.window.insert_action_group("tab", Some(tab_actions));
        app.set_accels_for_action("win.new", &["<primary>n"]);
        app.set_accels_for_action("win.copylink", &["<primary><shift>l"]);
        app.set_accels_for_action("win.settings", &["<primary>comma"]);
        app.set_accels_for_action("win.feedback", &["<primary>period"]);
        if let Some(accel) = client_core::main_menu::Action::Maximise.accel() {
            app.set_accels_for_action("win.maximise", &[&frontend_gtk::widgets::accel(accel)]);
        }
        let keys = gtk::ShortcutController::new();
        keys.set_scope(gtk::ShortcutScope::Global);
        let weak = Rc::downgrade(self);
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<primary>w"),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(me) = weak.upgrade()
                    && let Some(page) = me.tabs.selected_page()
                {
                    me.tabs.close_page(&page);
                }
                glib::Propagation::Stop
            })),
        ));
        self.window.add_controller(keys);
    }

    // ---- the notebooks

    /// The foot's list: the notebooks (the Shared one among them), or under Bots each Bot as Baude's left bar draws it
    /// (its picture shaded into the page, a sub-Bot's smaller under the Bot that started it, the tree's lines joining
    /// them). Rows drawn by Baude's left bar's own code.
    fn fill_sidebar(&self) {
        while let Some(row) = self.notebook_list.row_at_index(0) {
            self.notebook_list.remove(&row);
        }
        let current = self.current.borrow().clone();
        let has_bots = self.hosted.borrow().books.iter().any(|b| hosted::is_bot_book(&b.id) && b.id != hosted::SHARED_BOOK);
        let on_bots = has_bots && self.store.borrow().books_tab == "bots";
        self.bots_tab.set_visible(has_bots);
        for (tab, on) in [(&self.books_tab, !on_bots), (&self.bots_tab, on_bots)] {
            if on && has_bots {
                tab.add_css_class("active");
            } else {
                tab.remove_css_class("active");
            }
        }
        if has_bots {
            self.books_tab.remove_css_class("solo");
        } else {
            self.books_tab.add_css_class("solo");
        }
        self.books_plus.set_visible(!on_bots);
        let mut tree = Vec::new();
        let mut rows: Vec<(String, gtk::ListBoxRow)> = Vec::new();
        if on_bots {
            let listed: Vec<hosted::BotRow> = {
                let books = self.hosted.borrow();
                self.bot_rows.borrow().iter().filter(|r| books.has(&r.book)).cloned().collect()
            };
            for r in listed {
                let (row, anchor, avatar): (gtk::ListBoxRow, gtk::Widget, adw::Avatar) = if r.depth == 0 {
                    let (row, avatar, frame) = frontend_gtk::sidebar::bot_row(&r.name, Dot::Inactive, false);
                    (row, frame.upcast(), avatar)
                } else {
                    frontend_gtk::sidebar::sub_bot_row(&r.name, r.depth, Dot::Inactive, false, false)
                };
                if let Some(stamp) = &r.picture
                    && let Some(face) = self.bot_faces.borrow().get(&(r.session.clone(), stamp.clone()))
                {
                    avatar.set_custom_image(Some(face));
                }
                tree.push(TreeRow { depth: Some(r.depth), drawable: true, anchor: Some(anchor) });
                rows.push((r.book, row));
            }
        } else {
            // (this machine's: records.json's; another host's: its own, as it lists them)
            let mut names: Vec<(String, String)> = if self.here() {
                self.store.borrow().notebooks.iter().map(|n| (n.id.clone(), n.full_name())).collect()
            } else {
                self.hosted
                    .borrow()
                    .books
                    .iter()
                    .filter(|n| !hosted::is_bot_book(&n.id))
                    .map(|n| (n.id.clone(), n.full_name()))
                    .collect()
            };
            if let Some(shared) = self.hosted.borrow().find(hosted::SHARED_BOOK) {
                names.push((shared.id.clone(), hosted::bot_name(shared)));
            }
            for (id, name) in names {
                let (row, anchor) = frontend_gtk::sidebar::chat_row(&name, 0, Dot::Inactive, false, false);
                if !hosted::is_bot_book(&id) {
                    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
                    let weak = self.weak();
                    let r = row.clone();
                    click.connect_pressed(move |_, _, x, y| {
                        if let Some(me) = weak.upgrade() {
                            me.notebook_menu(&r, x, y);
                        }
                    });
                    row.add_controller(click);
                }
                tree.push(TreeRow { depth: Some(0), drawable: true, anchor: Some(anchor) });
                rows.push((id, row));
            }
        }
        for (id, row) in rows {
            row.set_widget_name(&id);
            self.notebook_list.append(&row);
            if current.as_deref() == Some(id.as_str()) {
                self.switching.set(true);
                self.notebook_list.select_row(Some(&row));
                self.switching.set(false);
            }
        }
        *self.books_tree.borrow_mut() = tree;
        let lines = self.books_lines.clone();
        glib::idle_add_local_once(move || lines.queue_draw());
    }

    /// The foot's Notebooks or Bots tab picked (the one shown again folds the list, or unfolds it).
    fn pick_books_tab(&self, tab: &str) {
        let has_bots = self.hosted.borrow().books.iter().any(|b| hosted::is_bot_book(&b.id) && b.id != hosted::SHARED_BOOK);
        let shown = if has_bots && self.store.borrow().books_tab == "bots" { "bots" } else { "notebooks" };
        if tab == shown {
            let folded = self.books_reveal.reveals_child();
            self.fold_books(folded);
            return;
        }
        self.store.borrow_mut().books_tab = tab.into();
        if !self.books_reveal.reveals_child() {
            self.fold_books(false);
        }
        if tab == "bots" {
            self.read_host();
        }
        self.fill_sidebar();
        self.save_soon();
    }

    // ---- the Bots' docs

    /// Whether the host picked is this machine (its notebooks records.json's; only its Bots' docs from its host).
    fn here(&self) -> bool {
        self.store.borrow().host == HERE_HOST
    }

    /// Whether the notebook shown is a Bot's docs (or the Shared ones): not renamed or deleted from here.
    fn on_bot_docs(&self) -> bool {
        self.current.borrow().as_deref().is_some_and(hosted::is_bot_book)
    }

    /// The host picked's connection and chats (this machine's own host process for its Bots' docs), from the network.
    fn host_link(&self) -> Option<(client_core::connection::Client, Vec<client_core::wire::types::Session>)> {
        let here = self.here();
        let key = self.store.borrow().host.clone();
        self.network.read(|app| {
            let remote =
                if here { app.hosts.remotes.values().find(|r| r.mine()) } else { app.hosts.remotes.get(&key) }?;
            Some((remote.client.clone()?, remote.chats.clone()))
        })
    }

    /// The hosts the dropdown lists (recordhosts.note_hosts): this machine, then every other the network knows (not a
    /// phone: it keeps none), by name; (key, name, reachable).
    fn note_hosts(&self) -> Vec<(String, String, bool)> {
        let mut out = vec![(HERE_HOST.to_owned(), say("senders.local", &[]), true)];
        let mut others: Vec<(String, String, bool)> = self.network.read(|app| {
            app.hosts
                .remotes
                .iter()
                .filter(|(_, r)| !r.mine() && !r.phone())
                .map(|(k, r)| (k.clone(), r.label().unwrap_or(k).to_owned(), r.alive()))
                .collect()
        });
        others.sort_by_key(|(_, n, _)| n.to_lowercase());
        out.extend(others);
        out
    }

    /// The dropdown's hosts as the network has them now (one out of reach saying so), the one picked shown.
    fn fill_hosts(&self) {
        let mut hosts = self.note_hosts();
        let picked = self.store.borrow().host.clone();
        // (the one picked, while the network doesn't know it yet, still listed by its key)
        if !hosts.iter().any(|(k, ..)| *k == picked) {
            hosts.push((picked.clone(), picked.clone(), false));
        }
        if *self.host_list.borrow() == hosts {
            return;
        }
        let names: Vec<String> = hosts
            .iter()
            .map(|(_, name, alive)| {
                if *alive { name.clone() } else { format!("{name} ({})", say("host_status.no_answer", &[])) }
            })
            .collect();
        let at = hosts.iter().position(|(k, ..)| *k == picked).unwrap_or(0);
        self.host_setting.set(true);
        self.host_pick.set_model(Some(&gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>())));
        self.host_pick.set_selected(at as u32);
        self.host_setting.set(false);
        *self.host_list.borrow_mut() = hosts;
    }

    /// Another host picked in the dropdown (recordhosts.pick_host): what's typed saved where it goes, its notebooks
    /// and Bots' docs listed, its first notebook opened once they're in. The host left, with anything not yet taken
    /// there, is kept and sent on; one parked before, picked again, taken back.
    fn pick_host(&self, key: String) {
        if key == self.store.borrow().host {
            return;
        }
        self.save_now();
        // (records.json's open notebook kept: it's this machine's to come back to)
        let open = self.store.borrow().open.clone();
        self.show(None);
        self.store.borrow_mut().open = open;
        let left = self.hosted.replace(hosted::Books::new(&key));
        if left.unsent() {
            self.parked.borrow_mut().push(left);
        }
        let back = {
            let mut parked = self.parked.borrow_mut();
            parked.iter().position(|b| b.key == key).map(|at| parked.remove(at))
        };
        if let Some(back) = back {
            *self.hosted.borrow_mut() = back;
        }
        self.store.borrow_mut().host = key;
        self.bot_rows.borrow_mut().clear();
        self.read_once.set(false);
        self.open_first.set(true);
        self.save_now();
        self.fill_sidebar();
        self.fill_hosts();
        if self.here() {
            self.open_first.set(false);
            self.open_first_book();
        }
        self.read_host();
    }

    /// The first notebook opened: this machine's, the one open last, else its first; another host's, its first, else
    /// its first Bot's docs.
    fn open_first_book(&self) {
        let first = if self.here() {
            let store = self.store.borrow();
            store.open.clone().filter(|id| store.find(id).is_some()).or_else(|| store.notebooks.first().map(|n| n.id.clone()))
        } else {
            let hosted = self.hosted.borrow();
            hosted.books.iter().find(|n| !hosted::is_bot_book(&n.id)).or_else(|| hosted.books.first()).map(|n| n.id.clone())
        };
        match first {
            Some(id) => self.select(&id),
            None => self.show(None),
        }
    }

    /// The host picked's notebooks (this machine's: only its Bots' docs) read again, with its Bots' tree and the
    /// pictures not had yet.
    fn read_host(&self) {
        if self.reading.get() {
            return;
        }
        let Some((client, chats)) = self.host_link() else { return };
        self.reading.set(true);
        let had: BTreeSet<(String, String)> = self.bot_faces.borrow().keys().cloned().collect();
        let picked = self.store.borrow().host.clone();
        let stamp = self.hosted.borrow().stamp();
        let task = runtime().spawn(async move { hosted::list(&client, &chats, had).await });
        let weak = self.weak();
        glib::spawn_future_local(async move {
            let listed = task.await;
            let Some(me) = weak.upgrade() else { return };
            me.reading.set(false);
            // (another host picked meanwhile: this one's list isn't the one shown)
            if me.store.borrow().host != picked {
                return;
            }
            match listed {
                Ok(Ok(listing)) => me.took_host(listing, stamp),
                Ok(Err(why)) => eprintln!("record: the host's notebooks couldn't be read: {why}"),
                Err(_) => {}
            }
        });
    }

    /// The host's notebooks taken in (this machine's: only its Bots'), by hosted::Books' rules: one with changes here
    /// its host hasn't taken yet keeps them; the one shown is kept if the host no longer lists it; a listing asked for
    /// before a write came back is asked for again.
    fn took_host(&self, listing: hosted::Listing, stamp: u64) {
        let mut new_faces = false;
        for (session, stamp, png) in listing.pictures {
            if let Ok(face) = gdk::Texture::from_bytes(&glib::Bytes::from(&png)) {
                self.bot_faces.borrow_mut().insert((session, stamp), face);
                new_faces = true;
            }
        }
        let here = self.here();
        let listed: Vec<Notebook> = listing.books.into_iter().filter(|b| !here || hosted::is_bot_book(&b.id)).collect();
        let summary = |books: &hosted::Books| -> Vec<(String, String, Vec<String>)> {
            books.books.iter().map(|b| (b.id.clone(), b.name.clone(), b.pages.keys().cloned().collect())).collect()
        };
        let before = summary(&self.hosted.borrow());
        // (where a notebook was open on a page, kept)
        let places: Vec<(String, Option<String>, Vec<String>)> =
            self.hosted.borrow().books.iter().map(|b| (b.id.clone(), b.page.clone(), b.open.clone())).collect();
        let keep = self.current.borrow().clone();
        if !self.hosted.borrow_mut().took(listed, stamp, keep.as_deref()) {
            // (a write came back since it was asked for: asked for again)
            self.read_once.set(false);
            return;
        }
        self.read_once.set(true);
        {
            let mut hosted = self.hosted.borrow_mut();
            // (a Bot with no docs yet (a sub-Bot that's written none): an empty notebook, its first page making them)
            for r in &listing.rows {
                let mut n = Notebook::new(&format!("{} (Bot)", r.name));
                n.id = r.book.clone();
                n.fresh = false;
                n.pages.clear();
                hosted.known_empty(n);
            }
            for (id, page, open) in places {
                if let Some(b) = hosted.find_mut(&id) {
                    b.page = page;
                    b.open = open;
                }
            }
        }
        let rows_changed = *self.bot_rows.borrow() != listing.rows;
        *self.bot_rows.borrow_mut() = listing.rows;
        let now = summary(&self.hosted.borrow());
        if rows_changed || new_faces || before != now {
            self.fill_sidebar();
        }
        // (the host's notebook shown: its pages as the host has them now (a page box that says that already left as
        // it is))
        if let Some(id) = self.current.borrow().clone().filter(|id| self.hosted.borrow().has(id)) {
            for (_, tab) in self.open.borrow().iter() {
                if let Tab::Note(e) = tab {
                    let page = e.page.borrow().clone();
                    if let Some(text) = self.book(&id, |n| n.pages.get(&page).cloned()).flatten() {
                        e.reload(&text);
                    }
                }
            }
            if before != now {
                self.fill_pages();
                self.show_title();
            }
        }
        if self.open_first.take() && self.current.borrow().is_none() {
            self.open_first_book();
        }
    }

    /// What's been written in the host's notebooks (and the hosts left with some not yet taken) sent to each: a
    /// notebook made once it's named, renamed, its pages written, added, deleted, a notebook deleted; each page with
    /// its text as the host had it. One write a notebook at a time; one that fails is sent again with the next save.
    fn save_hosted(&self) {
        let mut all: Vec<(String, Vec<hosted::Outgoing>)> = vec![{
            let mut hosted = self.hosted.borrow_mut();
            (hosted.key.clone(), hosted.outgoing())
        }];
        for b in self.parked.borrow_mut().iter_mut() {
            all.push((b.key.clone(), b.outgoing()));
        }
        for (key, outgoing) in all {
            if outgoing.is_empty() {
                continue;
            }
            let Some(client) = self.client_of(&key) else {
                // (out of reach: each given back, sent again with the next save)
                for o in outgoing {
                    self.wrote(&key, &o.id, None, false);
                }
                continue;
            };
            self.send_writes(&key, &client, outgoing);
        }
    }

    /// Writes sent to a host, each taken back in as it comes back.
    fn send_writes(&self, key: &str, client: &client_core::connection::Client, outgoing: Vec<hosted::Outgoing>) {
        for o in outgoing {
            let client = client.clone();
            let change = o.change;
            let task = runtime().spawn(async move { hosted::write(&client, change).await });
            let (weak, key, id, now) = (self.weak(), key.to_owned(), o.id, o.now);
            glib::spawn_future_local(async move {
                let wrote = task.await.unwrap_or_else(|_| Err("stopped".into()));
                if let Err(e) = &wrote {
                    eprintln!("record: a notebook couldn't be written to its host (sent again with the next save): {e}");
                }
                if let Some(me) = weak.upgrade() {
                    me.wrote(&key, &id, now, wrote.is_ok());
                }
            });
        }
    }

    /// A write come back taken in (its host's copy moved on, or the change to send again); a host left with nothing
    /// more to send let go of.
    fn wrote(&self, key: &str, id: &str, now: Option<(String, BTreeMap<String, String>)>, ok: bool) {
        if self.hosted.borrow().key == key {
            self.hosted.borrow_mut().wrote(id, now, ok);
        } else if let Some(b) = self.parked.borrow_mut().iter_mut().find(|b| b.key == key) {
            b.wrote(id, now, ok);
        }
        self.parked.borrow_mut().retain(|b| b.unsent());
    }

    /// A host's connection, by its key (this machine's own host process for HERE), from the network.
    fn client_of(&self, key: &str) -> Option<client_core::connection::Client> {
        let key = key.to_owned();
        self.network.read(|app| {
            let remote =
                if key == HERE_HOST { app.hosts.remotes.values().find(|r| r.mine()) } else { app.hosts.remotes.get(&key) }?;
            remote.client.clone()
        })
    }

    fn select(&self, id: &str) {
        let mut i = 0;
        while let Some(row) = self.notebook_list.row_at_index(i) {
            if row.widget_name() == id {
                self.notebook_list.select_row(Some(&row));
                return;
            }
            i += 1;
        }
    }

    /// A notebook shown (None: none): its pages listed, its pages' tabs as it had them open; the last one's closed.
    fn show(&self, id: Option<&str>) {
        if self.switching.get() {
            return;
        }
        self.save_now();
        let was = self.current.borrow().clone();
        let changed = was.as_deref() != id;
        // (one made with New and left blank, gone from: not kept)
        if changed
            && let Some(was) = &was
            && self.store.borrow().find(was).is_some_and(|n| n.is_blank())
        {
            self.store.borrow_mut().delete(was);
            let weak = self.weak();
            glib::idle_add_local_once(move || {
                if let Some(me) = weak.upgrade() {
                    me.fill_sidebar();
                }
            });
        }
        // (a notebook made on another host and left unnamed: let go of, never sent)
        if changed {
            self.hosted.borrow_mut().forget_unnamed(id);
            // (another notebook's edits: its own read once its host's asked)
            self.edits.borrow_mut().clear();
            self.decided.borrow_mut().clear();
        }
        *self.current.borrow_mut() = id.map(String::from);
        // (a Bot's docs aren't records.json's: the notebook kept as open is the last of its own shown)
        if self.here() && !id.is_some_and(|id| self.hosted.borrow().has(id)) {
            self.store.borrow_mut().open = id.map(String::from);
        }
        self.show_title();
        if changed {
            self.switching.set(true);
            let notes: Vec<adw::TabPage> = self
                .open
                .borrow()
                .iter()
                .filter(|(_, t)| matches!(t, Tab::Note(_)))
                .map(|(p, _)| p.clone())
                .collect();
            for page in notes {
                self.open.borrow_mut().retain(|(p, _)| *p != page);
                self.tabs.close_page(&page);
            }
            self.switching.set(false);
        }
        let Some(id) = id else {
            self.fill_pages();
            self.content.set_visible_child_name("none");
            return;
        };
        self.content.set_visible_child_name("tabs");
        if changed {
            let (open, shown) = self
                .book(id, |n| {
                    let shown = n
                        .page
                        .as_deref()
                        .filter(|p| n.pages.contains_key(*p))
                        .unwrap_or(HOME)
                        .to_string();
                    let open: Vec<String> = n
                        .open
                        .iter()
                        .filter(|p| n.pages.contains_key(*p) && p.as_str() != shown)
                        .cloned()
                        .collect();
                    (open, shown)
                })
                .unwrap_or_default();
            for name in open {
                self.open_note(&name, false);
            }
            self.open_note(&shown, true);
            self.read_edits();
        }
        self.fill_pages();
    }

    fn show_title(&self) {
        let name = self
            .with_current(|n| n.full_name())
            .unwrap_or_else(|| "Record".into());
        self.title.set_label(&name);
        self.window.set_title(Some(&name));
    }

    /// A notebook's name: the first free one of "Untitled", "Untitled 2"…
    fn free_name(&self) -> String {
        let used: BTreeSet<String> = self
            .store
            .borrow()
            .notebooks
            .iter()
            .chain(self.hosted.borrow().books.iter())
            .map(|n| n.full_name().to_lowercase())
            .collect();
        let (mut name, mut n) = ("Untitled".to_string(), 2);
        while used.contains(&name.to_lowercase()) {
            name = format!("Untitled {n}");
            n += 1;
        }
        name
    }

    /// New Notebook (Ctrl+N): a new one, to name; while one made with New is still blank, that one again.
    fn new_notebook(&self) {
        if !self.here() {
            // (another host's: made here, sent to it with its first save)
            let n = Notebook::new(&self.free_name());
            let id = n.id.clone();
            self.hosted.borrow_mut().books.insert(0, n);
            self.fill_sidebar();
            self.select(&id);
            self.fold_books(false);
            self.ask_rename_with(&format!("New {}", book(false)), &say("common.create", &[]));
            return;
        }
        let blank = self
            .store
            .borrow()
            .notebooks
            .iter()
            .find(|n| n.is_blank())
            .map(|n| n.id.clone());
        let id = match blank {
            Some(id) => id,
            None => {
                let name = self.free_name();
                let id = self.store.borrow_mut().add(&name);
                self.save_now();
                self.fill_sidebar();
                id
            }
        };
        self.select(&id);
        self.fold_books(false);
        self.ask_rename_with(&format!("New {}", book(false)), &say("common.create", &[]));
    }

    fn ask_rename(&self) {
        if self.on_bot_docs() {
            return;
        }
        self.ask_rename_with(&say("common.rename", &[]), &say("common.rename", &[]));
    }

    /// Rename (F2, right-click, New): its name typed; blank changes nothing.
    fn ask_rename_with(&self, heading: &str, doing: &str) {
        let Some((id, name)) =
            self.with_current(|n| (n.id.clone(), client_core::record::base_name(&n.name)))
        else {
            return;
        };
        let weak = self.weak();
        dialogs::ask_text(&self.window, heading, "", &name, doing, move |typed| {
            let Some(me) = weak.upgrade() else { return };
            let typed = client_core::record::base_name(&typed);
            if typed.is_empty() {
                return;
            }
            // (records.json's, or the host's: its new name sent with the next save)
            me.book_mut(&id, |n| {
                n.name = typed;
                n.fresh = false;
            });
            me.save_now();
            me.fill_sidebar();
            me.show_title();
        });
    }

    /// Delete {name}?: its notes go with it; then the first notebook or none opens.
    fn ask_delete(&self) {
        if self.on_bot_docs() {
            return;
        }
        let Some((id, name, n)) =
            self.with_current(|n| (n.id.clone(), n.full_name(), n.pages.len()))
        else {
            return;
        };
        let weak = self.weak();
        dialogs::ask_sure(
            &self.window,
            &format!("Delete {name}?"),
            &format!("Its notes ({n} pages) go with it."),
            &say("common.delete", &[]),
            move || {
                let Some(me) = weak.upgrade() else { return };
                if me.hosted.borrow().has(&id) {
                    me.hosted.borrow_mut().delete(&id);
                } else {
                    me.store.borrow_mut().delete(&id);
                }
                *me.current.borrow_mut() = None;
                me.save_now();
                me.fill_sidebar();
                me.open_first_book();
            },
        );
    }

    fn sync_arrows(&self) {
        let books = self.books_reveal.reveals_child();
        self.books_arrow.set_icon_name(if books {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        });
        let pages = self.pages_reveal.reveals_child();
        self.pages_arrow.set_icon_name(if pages {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        });
        if pages {
            self.pages_arrow.remove_css_class("collapsed");
        } else {
            self.pages_arrow.add_css_class("collapsed");
        }
    }

    fn fold_books(&self, folded: bool) {
        self.books_reveal.set_reveal_child(!folded);
        self.store.borrow_mut().books_folded = folded;
        self.sync_arrows();
        self.save_soon();
    }

    fn fold_pages(&self, folded: bool) {
        self.pages_reveal.set_reveal_child(!folded);
        self.pages_reveal.set_vexpand(!folded);
        self.pages_box.set_vexpand(!folded);
        self.store.borrow_mut().pages_folded = folded;
        self.sync_arrows();
        self.save_soon();
    }

    // ---- the pages

    /// What the pages' list lists: the pages written in, Home and those open, every page a link goes to (grey till
    /// written in), and their parents; Home first.
    fn page_rows(&self) -> (Vec<String>, BTreeSet<String>) {
        let open = self.open_pages();
        self.with_current(|n| {
            let mut names: BTreeSet<String> = n
                .pages
                .iter()
                .filter(|(_, t)| !t.trim().is_empty())
                .map(|(k, _)| k.clone())
                .collect();
            names.insert(HOME.into());
            names.extend(open.iter().cloned());
            let all = n.page_names();
            for (page, text) in &n.pages {
                for m in LINK_RE.captures_iter(text) {
                    if !m[1].trim_start().starts_with('@') {
                        names.insert(page_target(page, &m[1], &all));
                    }
                }
            }
            for name in names.clone() {
                let mut n = name.as_str();
                while let Some((parent, _)) = n.rsplit_once(':') {
                    names.insert(parent.to_string());
                    n = parent;
                }
            }
            let grey: BTreeSet<String> = names
                .iter()
                .filter(|p| *p != HOME && n.pages.get(*p).is_none_or(|t| t.trim().is_empty()))
                .cloned()
                .collect();
            let mut order: Vec<String> = names.into_iter().collect();
            order.sort_by_key(|p| {
                (
                    p.split(':').next() != Some(HOME),
                    p.split(':').map(str::to_lowercase).collect::<Vec<_>>(),
                )
            });
            (order, grey)
        })
        .unwrap_or_default()
    }

    fn fill_pages(&self) {
        while let Some(row) = self.pages_list.row_at_index(0) {
            self.pages_list.remove(&row);
        }
        let (order, grey) = self.page_rows();
        let shown = self.shown_editor().map(|e| e.page.borrow().clone());
        let mut tree = Vec::new();
        for name in order {
            let depth = name.matches(':').count();
            // (a row of Baude's left bar, by its own code: its height, padding, size and weight, a sub-page indented
            // as a chat another started, the tree's lines joining them)
            let (row, anchor) = frontend_gtk::sidebar::chat_row(short_page(&name), depth, Dot::Inactive, false, false);
            row.set_widget_name(&name);
            if grey.contains(&name) {
                row.add_css_class("dim-label");
                row.add_css_class("page-placeholder");
            }
            // (pages Meta pointed at (highlight_pages), shaded till the next message)
            if self.meta.lit.borrow().contains(&name) {
                row.add_css_class("meta-lit");
            }
            tree.push(TreeRow { depth: Some(depth), drawable: true, anchor: Some(anchor) });
            if depth > 0 {
                row.set_tooltip_text(Some(&name));
            }
            let click = gtk::GestureClick::builder()
                .button(gdk::BUTTON_SECONDARY)
                .build();
            let weak = self.weak();
            let (r, page) = (row.clone(), name.clone());
            click.connect_pressed(move |_, _, x, y| {
                if let Some(me) = weak.upgrade() {
                    me.page_menu(&r, &page, x, y);
                }
            });
            row.add_controller(click);
            self.pages_list.append(&row);
            if shown.as_deref() == Some(name.as_str()) {
                self.pages_list.select_row(Some(&row));
            }
        }
        *self.pages_tree.borrow_mut() = tree;
        let lines = self.pages_lines.clone();
        glib::idle_add_local_once(move || lines.queue_draw());
    }

    /// A page's menu (right-click in the list): New Page… (one under it), then Rename… and Delete…; Home's has only
    /// the first.
    /// A notebook's right-click menu: Rename…, Delete… (the notebook picked first).
    fn notebook_menu(&self, row: &gtk::ListBoxRow, x: f64, y: f64) {
        self.notebook_list.select_row(Some(row));
        let menu = gio::Menu::new();
        menu.append(Some(&say("common.rename", &[])), Some("win.rename"));
        menu.append(Some(&say("common.delete", &[])), Some("win.delete"));
        popup_menu(&menu, row, x, y);
    }

    /// RECORD_ORG's (for a shot): LINE:KEY[:shift] on the page shown.
    fn scene_org(&self, ask: &str) {
        use client_core::record::pages::OrgKey;
        let mut parts = ask.split(':');
        let line: i32 = parts.next().and_then(|l| l.parse().ok()).unwrap_or(0);
        let key = match parts.next() {
            Some("up") => OrgKey::Up,
            Some("down") => OrgKey::Down,
            Some("left") => OrgKey::Left,
            _ => OrgKey::Right,
        };
        let shift = parts.next() == Some("shift");
        let Some(editor) = self.shown_editor() else { return };
        let buffer = editor.page_box.view.buffer();
        if let Some(at) = buffer.iter_at_line(line) {
            buffer.place_cursor(&at);
        }
        editor.page_box.org_key(key, shift);
    }

    /// RECORD_POPUP's (for a shot): the first page's (or page:NAME's), the first notebook's or the tab shown's right-click
    /// menu; or cite, the chat shown's citation.
    fn scene_popup(&self, which: &str) {
        match which {
            "page" => {
                if let Some(row) = self.pages_list.row_at_index(0) {
                    self.page_menu(&row, HOME, 60., 12.);
                }
            }
            // (page:NAME: that page's, at the row it's listed at)
            named if named.starts_with("page:") => {
                let name = &named["page:".len()..];
                let at = self.page_rows().0.iter().position(|p| p == name);
                if let Some(row) = at.and_then(|i| self.pages_list.row_at_index(i as i32)) {
                    self.page_menu(&row, name, 60., 12.);
                }
            }
            "notebook" => {
                if let Some(row) = self.notebook_list.row_at_index(0) {
                    self.notebook_menu(&row, 60., 12.);
                }
            }
            // (cite: the chat read in the tab shown, a passage of its first reply cited)
            "cite" => {
                if let Some(reader) = self.shown_chat() {
                    reader.scene_cite();
                }
            }
            "tab" => {
                let page = self.tabs.selected_page();
                self.tab_menu_for(page.as_ref());
                if let Some(page) = page {
                    let child = page.child();
                    popup_menu(&tab_menu(), &child, 120., 4.);
                }
            }
            _ => {}
        }
    }

    fn page_menu(&self, row: &gtk::ListBoxRow, page: &str, x: f64, y: f64) {
        let group = gio::SimpleActionGroup::new();
        let menu = gio::Menu::new();
        let first = gio::Menu::new();
        first.append(Some("New Page…"), Some("page.new-under"));
        menu.append_section(None, &first);
        if page != HOME {
            let second = gio::Menu::new();
            second.append(Some(&say("common.rename", &[])), Some("page.rename"));
            second.append(Some(&say("common.delete", &[])), Some("page.delete"));
            menu.append_section(None, &second);
        }
        for name in ["new-under", "rename", "delete"] {
            let a = gio::SimpleAction::new(name, None);
            let weak = self.weak();
            let (name, page) = (name.to_string(), page.to_string());
            a.connect_activate(move |_, _| {
                let Some(me) = weak.upgrade() else { return };
                match name.as_str() {
                    "new-under" => me.ask_new_page(Some(&page)),
                    "rename" => {
                        if let Some(e) = me.open_note(&page, true) {
                            e.retitle();
                        }
                    }
                    _ => me.ask_delete_page(&page),
                }
            });
            group.add_action(&a);
        }
        row.insert_action_group("page", Some(&group));
        popup_menu(&menu, row, x, y);
    }

    /// New page: its name typed (under: a page's, from its menu), opened in its tab, made as Parent:Name.
    fn ask_new_page(&self, under: Option<&str>) {
        if self.current.borrow().is_none() {
            return;
        }
        let weak = self.weak();
        let under = under.map(String::from);
        dialogs::ask_text(
            &self.window,
            "New page",
            &under
                .as_ref()
                .map(|u| format!("Under {u}"))
                .unwrap_or_default(),
            "",
            &say("common.add", &[]),
            move |typed| {
                let typed = typed.trim().to_string();
                if let Some(me) = weak.upgrade()
                    && !typed.is_empty()
                {
                    me.open_note(
                        &under
                            .as_ref()
                            .map_or(typed.clone(), |u| format!("{u}:{typed}")),
                        true,
                    );
                }
            },
        );
    }

    /// Delete {page}?: its tab closed; links to it stay and make it again when followed.
    fn ask_delete_page(&self, page: &str) {
        if page == HOME {
            return;
        }
        let weak = self.weak();
        let page = page.to_string();
        dialogs::ask_sure(
            &self.window,
            &format!("Delete {}?", short_page(&page)),
            "",
            &say("common.delete", &[]),
            move || {
                let Some(me) = weak.upgrade() else { return };
                let tab = me
                    .open
                    .borrow()
                    .iter()
                    .find(|(_, t)| matches!(t, Tab::Note(e) if *e.page.borrow() == page))
                    .map(|(p, _)| p.clone());
                if let Some(tab) = tab {
                    me.tabs.close_page(&tab);
                }
                let id = me.current.borrow().clone();
                if let Some(id) = id {
                    me.book_mut(&id, |n| n.delete_page(&page));
                }
                me.save_now();
                me.fill_pages();
            },
        );
    }

    fn open_pages(&self) -> Vec<String> {
        self.open
            .borrow()
            .iter()
            .filter_map(|(_, t)| {
                if let Tab::Note(e) = t {
                    Some(e.page.borrow().clone())
                } else {
                    None
                }
            })
            .collect()
    }

    /// The right panel following the tab shown: a chat read, its folder's files and its repository (on this machine's
    /// host, where Record reads it).
    fn panel_follow(&self) {
        let Some(page) = self.tabs.selected_page() else { return };
        let chat = self.open.borrow().iter().find(|(p, _)| *p == page).and_then(|(_, t)| match t {
            Tab::Chat(r) => Some(r.chat.borrow().clone()),
            _ => None,
        });
        // (not a chat read: no repository of its own shown)
        let Some(chat) = chat.filter(|c| !c.cwd.is_empty()) else {
            self.panel_git.show_target(None, None);
            return;
        };
        self.panel_files.show_folder(&chat.cwd);
        let host = self.network.read(|app| app.hosts.remotes.iter().find(|(_, r)| r.mine()).map(|(k, _)| k.clone()));
        let session = std::path::Path::new(&chat.path).file_stem().map(|s| s.to_string_lossy().into_owned());
        match host {
            Some(host) => {
                self.panel_git.show_target(Some(client_core::side_panel::git::Target { host, session, folder: Some(chat.cwd.clone()) }), None);
            }
            // (this machine's host not known yet (Record just started): looked for again in a moment)
            None => {
                let me = self.me.borrow().clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                    if let Some(me) = me.upgrade() {
                        me.panel_follow();
                    }
                });
            }
        }
    }

    /// The folder of the chat read (the one shown, else the one shown last), if it's on this machine: what @'s names
    /// and #'s issues come from (recordhosts.read_folders).
    fn read_folder(&self) -> Option<String> {
        let cwd = self.store.borrow().reading.as_ref().map(|c| c.cwd.clone())?;
        (!cwd.is_empty() && Path::new(&cwd).is_dir()).then_some(cwd)
    }

    /// The folder's GitHub issues and pull requests asked of this machine's host (its catalogue), once for that
    /// folder; then once they're in (#'s list searched again).
    fn ask_issues(&self, folder: String, then: Rc<dyn Fn()>) {
        use client_core::wire::types::{Catalogue, CatalogueOp, CatalogueReply};
        if self.issues_asked.borrow().as_deref() == Some(folder.as_str()) {
            return;
        }
        let Some(host) = Resources(self.weak()).here_key() else { return };
        *self.issues_asked.borrow_mut() = Some(folder.clone());
        let client = self.network.client(&host);
        let request = Catalogue { op: CatalogueOp::Value, req: None, trace: None, cwd: Some(folder.clone()), wait: None };
        let task = runtime().spawn(async move { client_core::host_ask::call::<Catalogue, CatalogueReply>(client, &request).await });
        let weak = self.weak();
        glib::spawn_future_local(async move {
            let Ok(Ok(reply)) = task.await else {
                // (asked again next time: it may answer then)
                if let Some(me) = weak.upgrade() {
                    me.issues_asked.borrow_mut().take();
                }
                return;
            };
            let entries = client_core::side_panel::signal::live::catalogue_entries(reply);
            let items = client_core::ref_search::issue_items(&entries, &host);
            let Some(me) = weak.upgrade() else { return };
            *me.issues.borrow_mut() = Some((folder, items));
            then();
        });
    }

    /// A name from the chat written into the page of notes shown last (else Home) as "- @name: ", the caret after it
    /// for what it means to you (recordhosts.diary_ref: B-100).
    fn to_notes(&self, surface: &str) {
        // (the page shown last, if this notebook still has it: else Home)
        let names = self.with_current(|n| n.page_names()).unwrap_or_default();
        let page = self.last_note.borrow().clone().filter(|p| names.contains(p)).unwrap_or_else(|| client_core::record::HOME.to_owned());
        let Some(editor) = self.open_note(&page, true) else { return };
        if !editor.write_at_end(&format!("- {}: ", client_core::ref_search::mention_text(surface))) {
            self.toast(&format!("Accept or reject the edits on {} first", client_core::record::pages::short_page(&page)), 4);
        }
    }

    fn shown_editor(&self) -> Option<Rc<Editor>> {
        let page = self.tabs.selected_page()?;
        self.open
            .borrow()
            .iter()
            .find(|(p, _)| *p == page)
            .and_then(|(_, t)| {
                if let Tab::Note(e) = t {
                    Some(Rc::clone(e))
                } else {
                    None
                }
            })
    }

    /// A page of the notebook's (made if there's none yet) in a tab of its own, shown (select); one open, shown.
    fn open_note(&self, name: &str, select: bool) -> Option<Rc<Editor>> {
        let id = self.current.borrow().clone()?;
        let name = self.book_mut(&id, |n| {
            let name = client_core::record::pages::resolve_page(name, &n.page_names());
            n.pages.entry(name.clone()).or_default();
            name
        })?;
        let open = self
            .open
            .borrow()
            .iter()
            .find(|(_, t)| matches!(t, Tab::Note(e) if *e.page.borrow() == name))
            .map(|(p, t)| (p.clone(), t.clone()));
        if let Some((page, Tab::Note(editor))) = open {
            if select {
                self.tabs.set_selected_page(&page);
            }
            return Some(editor);
        }
        let text = self.book(&id, |n| n.pages.get(&name).cloned()).flatten().unwrap_or_default();
        let full = self.store.borrow().full_width;
        let editor = Editor::new(Rc::new(Host(self.weak())), &name, &text, full);
        let tab = Tab::Note(Rc::clone(&editor));
        let page = self.tabs.append(&tab.widget());
        page.set_title(short_page(&name));
        page.set_icon(Some(&gio::ThemedIcon::new(
            "accessories-dictionary-symbolic",
        )));
        page.set_tooltip(&name);
        self.open.borrow_mut().push((page.clone(), tab));
        editor.show_edits(&self.edits.borrow());
        if select {
            self.tabs.set_selected_page(&page);
            editor.page_box.view.grab_focus();
        }
        self.keep_open();
        self.fill_pages();
        Some(editor)
    }

    /// A page typed in: kept, saved in a moment; the pages' list again if what it lists changed.
    fn write_page(&self, page: &str, text: &str) {
        let Some(id) = self.current.borrow().clone() else {
            return;
        };
        let before = self.page_rows();
        self.book_mut(&id, |n| {
            n.pages.insert(page.into(), text.into());
            n.fresh = n.fresh && text.trim().is_empty();
        });
        self.save_soon();
        if self.page_rows() != before {
            self.fill_pages();
        }
    }

    /// A page renamed from its title (with its sub-pages, every link following): its tabs with it.
    fn rename_page(&self, page: &str, to: &str) -> Result<String, String> {
        let id = self.current.borrow().clone().ok_or("no notebook")?;
        let moved = self.book_mut(&id, |n| n.rename_page(page, to)).ok_or("gone")?;
        let moved = match moved {
            Ok(m) => m,
            Err(why) => {
                self.toast(&why, 4);
                return Err(why);
            }
        };
        let new = moved.get(page).cloned().unwrap_or_else(|| page.to_string());
        for (tab_page, tab) in self.open.borrow().iter() {
            if let Tab::Note(e) = tab {
                let was = e.page.borrow().clone();
                if let Some(now) = moved.get(&was) {
                    *e.page.borrow_mut() = now.clone();
                    tab_page.set_title(short_page(now));
                    tab_page.set_tooltip(now);
                }
                // (its links renamed too)
                let page = e.page.borrow().clone();
                let text = self.book(&id, |n| n.pages.get(&page).cloned()).flatten().unwrap_or_default();
                if text != e.text() {
                    e.reload(&text);
                }
            }
        }
        self.save_now();
        self.keep_open();
        self.fill_pages();
        Ok(new)
    }

    // ---- the chats

    /// A chat to read, in a tab of its own, whichever notebook's open; kept open for the next start.
    fn open_chat(&self, path: &str, select: bool) -> Rc<Reader> {
        let path = std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| path.to_string());
        let open = self
            .open
            .borrow()
            .iter()
            .find(|(_, t)| matches!(t, Tab::Chat(r) if r.chat.borrow().path == path))
            .map(|(p, t)| (p.clone(), t.clone()));
        if let Some((page, Tab::Chat(r))) = open {
            if select {
                self.tabs.set_selected_page(&page);
            }
            return r;
        }
        let (title, cwd, _) = session_facts(Path::new(&path));
        let chat = OpenChat {
            path: path.clone(),
            title: if title.is_empty() {
                "Untitled chat".into()
            } else {
                title
            },
            cwd,
        };
        let reader = Reader::new(chat.clone(), self.store.borrow().full_width);
        let weak = self.weak();
        *reader.copied.borrow_mut() = Some(Box::new(move |said: &str| {
            if let Some(me) = weak.upgrade() {
                me.toast(said, 4);
            }
        }));
        let weak = self.weak();
        *reader.bookmark.borrow_mut() = Some(Box::new(move |passage: &str| {
            if let Some(me) = weak.upgrade() {
                me.ask_bookmark(passage);
            }
        }));
        let tab = Tab::Chat(Rc::clone(&reader));
        let page = self.tabs.append(&tab.widget());
        page.set_title(&chat.title);
        page.set_icon(Some(&gio::ThemedIcon::new("baude-claude-symbolic")));
        page.set_tooltip(&format!(
            "{} · {}",
            chat.title,
            client_core::record::short_dir(if chat.cwd.is_empty() {
                &chat.path
            } else {
                &chat.cwd
            })
        ));
        self.open.borrow_mut().push((page.clone(), tab));
        if select {
            self.tabs.set_selected_page(&page);
            self.store.borrow_mut().reading = Some(chat);
        }
        // (the first tab's selected as it's added, before it's known: the panel told now)
        self.panel_follow();
        if self.current.borrow().is_none() {
            self.content.set_visible_child_name("tabs");
        }
        self.keep_open();
        self.save_now();
        reader
    }

    /// ☰ → Ongoing Feedback: its tab shown, made if there's none (Baude's own page, Record its host: B-70).
    fn open_feedback_tab(&self) {
        let open = self.open.borrow().iter().find_map(|(p, t)| matches!(t, Tab::Feedback(_)).then(|| p.clone()));
        if let Some(page) = open {
            self.tabs.set_selected_page(&page);
            return;
        }
        let fixes = frontend_gtk::FixesPage::new();
        fixes.set_host(Rc::new(Feedback(self.weak())));
        let tab = Tab::Feedback(fixes);
        let page = self.tabs.append(&tab.widget());
        page.set_title(&client_core::main_menu::Action::OngoingFeedback.label());
        page.set_icon(Some(&gio::ThemedIcon::new("mail-send-symbolic")));
        self.open.borrow_mut().push((page.clone(), tab));
        self.tabs.set_selected_page(&page);
        if self.current.borrow().is_none() {
            self.content.set_visible_child_name("tabs");
        }
    }

    fn choose_chat(&self) {
        let weak = self.weak();
        dialogs::choose_chat(&self.window, move |path| {
            if let Some(me) = weak.upgrade() {
                me.open_chat(&path.to_string_lossy(), true);
            }
        });
    }

    /// Rename… on a chat's tab: a custom-title line written to its transcript (Claude Code shows it too).
    fn ask_rename_chat(&self, reader: &Rc<Reader>) {
        let weak = self.weak();
        let r = Rc::clone(reader);
        let title = reader.chat.borrow().title.clone();
        dialogs::ask_text(
            &self.window,
            "Rename chat",
            "",
            &title,
            &say("common.rename", &[]),
            move |typed| {
                let typed = typed.split_whitespace().collect::<Vec<_>>().join(" ");
                let Some(me) = weak.upgrade() else { return };
                if typed.is_empty() || typed == r.chat.borrow().title {
                    return;
                }
                if let Err(e) = client_core::record::transcripts::rename_chat(&r.path(), &typed) {
                    me.toast(&format!("Couldn't rename the chat: {e}"), 4);
                    return;
                }
                r.chat.borrow_mut().title = typed.clone();
                if let Some((page, _)) = me
                    .open
                    .borrow()
                    .iter()
                    .find(|(_, t)| matches!(t, Tab::Chat(x) if Rc::ptr_eq(x, &r)))
                {
                    page.set_title(&typed);
                }
                me.keep_open();
            },
        );
    }

    // ---- tabs

    fn tab_shown(&self) {
        if self.switching.get() {
            return;
        }
        if let Some(e) = self.shown_editor() {
            *self.last_note.borrow_mut() = Some(e.page.borrow().clone());
        }
        self.panel_follow();
        // (the chat read's names linked as Signal links them, in its folder: B-48; only the shown chat's, Signal being
        // the window's one chat's at a time)
        let shown = self.shown_chat();
        for (_, tab) in self.open.borrow().iter() {
            if let Tab::Chat(r) = tab {
                r.linking.set(shown.as_ref().is_some_and(|s| Rc::ptr_eq(s, r)));
            }
        }
        if let Some(r) = shown {
            let chat = r.chat.borrow().clone();
            let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
            match here {
                Some(host) => {
                    let item = client_core::state::HostItem { host, id: r.session() };
                    frontend_gtk::side_panel::signal::attach(Rc::new(Names(self.weak())), Some(item), &chat.cwd);
                }
                // (this machine's host not known yet (Record just started): looked for again in a moment)
                None => {
                    let me = self.weak();
                    glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                        if let Some(me) = me.upgrade() {
                            me.tab_shown();
                        }
                    });
                }
            }
        }
        if let Some(e) = self.shown_editor() {
            let page = e.page.borrow().clone();
            let id = self.current.borrow().clone();
            if let Some(id) = id {
                self.book_mut(&id, |n| n.page = Some(page));
            }
            self.fill_pages();
            self.save_soon();
        }
    }

    /// What's open kept: the notebook's pages, and the chats, in their tabs' order.
    fn keep_open(&self) {
        if self.switching.get() {
            return;
        }
        let order: Vec<Tab> = (0..self.tabs.n_pages())
            .filter_map(|i| {
                let page = self.tabs.nth_page(i);
                self.open
                    .borrow()
                    .iter()
                    .find(|(p, _)| *p == page)
                    .map(|(_, t)| t.clone())
            })
            .collect();
        let pages: Vec<String> = order
            .iter()
            .filter_map(|t| {
                if let Tab::Note(e) = t {
                    Some(e.page.borrow().clone())
                } else {
                    None
                }
            })
            .collect();
        let chats: Vec<OpenChat> = order
            .iter()
            .filter_map(|t| {
                if let Tab::Chat(r) = t {
                    Some(r.chat.borrow().clone())
                } else {
                    None
                }
            })
            .collect();
        if let Some(id) = self.current.borrow().clone() {
            self.book_mut(&id, |n| n.open = pages);
        }
        self.store.borrow_mut().chats = chats;
        self.save_soon();
    }

    fn tab_menu_for(&self, page: Option<&adw::TabPage>) {
        *self.menu_page.borrow_mut() = page.cloned();
        let chat = page
            .and_then(|p| {
                self.open
                    .borrow()
                    .iter()
                    .find(|(q, _)| q == p)
                    .map(|(_, t)| matches!(t, Tab::Chat(_)))
            })
            .unwrap_or(false);
        if let Some(a) = self
            .tab_actions
            .lookup_action("rename")
            .and_downcast::<gio::SimpleAction>()
        {
            a.set_enabled(chat);
        }
    }

    /// Copy Link: the shown tab's absolute link (a page's file, a chat's transcript).
    fn copy_link(&self, tab: Option<&Tab>) {
        let tab = tab.cloned().or_else(|| {
            let page = self.tabs.selected_page()?;
            self.open
                .borrow()
                .iter()
                .find(|(p, _)| *p == page)
                .map(|(_, t)| t.clone())
        });
        let link = match tab {
            Some(Tab::Note(e)) => {
                let id = self.current.borrow().clone();
                let page = e.page.borrow().clone();
                id.and_then(|id| self.store.borrow_mut().page_file(&id, &page))
                    .map(|p| p.to_string_lossy().into_owned())
            }
            Some(Tab::Chat(r)) => Some(r.chat.borrow().path.clone()),
            Some(Tab::Feedback(_)) | None => None,
        };
        match link {
            Some(link) => {
                self.window.clipboard().set_text(&link);
                self.toast("Link copied", 4);
            }
            None => self.toast("This page has no link to copy", 4),
        }
    }

    /// ☰ → Maximise the Chat (P827-2): the notebooks and the right panel put away, those shown remembered; again, back as
    /// they were (a bar opened meanwhile: maximised again from how it is now), as Baude's.
    fn toggle_maximised(&self) {
        let shown = (self.side_toggle.is_active(), self.panel_toggle.is_active());
        match self.maximised.take() {
            Some((side, panel)) if !shown.0 && !shown.1 => {
                self.side_toggle.set_active(side);
                self.panel_toggle.set_active(panel);
            }
            _ => {
                self.maximised.set(Some(shown));
                self.side_toggle.set_active(false);
                self.panel_toggle.set_active(false);
            }
        }
    }

    /// The chat read in the tab shown, if a chat's is.
    fn shown_chat(&self) -> Option<Rc<Reader>> {
        let page = self.tabs.selected_page()?;
        self.open.borrow().iter().find(|(p, _)| *p == page).and_then(|(_, t)| match t {
            Tab::Chat(r) => Some(Rc::clone(r)),
            _ => None,
        })
    }

    /// Copy Transcript for an Issue: the chat being read as Baude's report says one (its header: Record, the session,
    /// its model, this machine, its folder; then each message and tool call, what's too long cut: P254-3).
    fn copy_transcript(&self) {
        use client_core::transcript_report::{self as report, ReportEntry};
        let Some(r) = self.shown_chat() else {
            self.toast("No chat open", 4);
            return;
        };
        let chat = r.chat.borrow().clone();
        let entries: Vec<ReportEntry> = std::fs::read(&chat.path)
            .unwrap_or_default()
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice(line).ok())
            .collect();
        let model = entries
            .iter()
            .rev()
            .find_map(|e| e.message.as_ref()?.model.clone())
            .unwrap_or_else(|| "default".into());
        let mut head = report::head(
            Some(&r.session()),
            &model,
            None,
            None,
            "",
            &client_core::host_filter::this_machine(),
            None,
            &chat.cwd,
            "",
            None,
            &[],
        );
        if let Some(app) = head.first_mut() {
            app.1 = "Record".into();
        }
        head.insert(1, ("Chat".into(), chat.title.clone()));
        let text = report::report(&head, entries, report::REPORT_MOST);
        self.window.clipboard().set_text(&text);
        self.toast("Transcript copied", 4);
    }

    fn set_full_width(&self, on: bool) {
        self.store.borrow_mut().full_width = on;
        self.save_now();
        for (_, tab) in self.open.borrow().iter() {
            match tab {
                Tab::Note(e) => e.set_full_width(on),
                Tab::Chat(r) => r.set_full_width(on),
                Tab::Feedback(_) => {}
            }
        }
        if let Some(a) = self
            .window
            .lookup_action("fullwidth")
            .and_downcast::<gio::SimpleAction>()
        {
            a.set_state(&on.to_variant());
        }
    }

    // ---- bookmarks (BaudeInternal#621)

    /// A passage of the chat shown, bookmarked on the open notebook's Bookmarks page: its box asked first.
    fn ask_bookmark(&self, passage: &str) {
        let Some((id, name)) = self.with_current(|n| (n.id.clone(), client_core::record::base_name(&n.name))) else {
            self.toast(&say("bookmarks.no_notebook", &[]), 4);
            return;
        };
        let chat = self.open.borrow().iter().find_map(|(p, t)| match t {
            Tab::Chat(r) if Some(p) == self.tabs.selected_page().as_ref() => Some((r.chat.borrow().title.clone(), r.session())),
            _ => None,
        });
        let source = chat.map(|(title, session)| client_core::record::bookmarks::Source::chat(&title, &session));
        let (weak, quote) = (self.weak(), passage.to_owned());
        let body = say("bookmarks.body_notebook", &[("notebook", name.into())]);
        frontend_gtk::bookmarks::ask(&self.window, passage, &body, move |note| {
            if let Some(me) = weak.upgrade() {
                me.bookmark(&id, &quote, &note, source.clone());
            }
        });
    }

    /// A bookmark put first on the open notebook's Bookmarks page (made if there's none), saved; its tab drawn again.
    fn bookmark(&self, id: &str, quote: &str, note: &str, source: Option<client_core::record::bookmarks::Source>) {
        use client_core::record::bookmarks::{Bookmark, PAGE, add_to_notebook};
        let made = Bookmark::new(quote, note, source);
        let Some((name, text)) = self.book_mut(id, |n| {
            add_to_notebook(n, &made);
            (client_core::record::base_name(&n.name), n.pages.get(PAGE).cloned().unwrap_or_default())
        }) else {
            return;
        };
        // (an open tab of its Bookmarks page drawn again, if it's the notebook shown)
        let shown = self.current.borrow().as_deref() == Some(id);
        for (_, tab) in self.open.borrow().iter().filter(|_| shown) {
            if let Tab::Note(e) = tab
                && *e.page.borrow() == PAGE
            {
                e.reload(&text);
            }
        }
        self.save_soon();
        self.fill_pages();
        self.toast(&say("bookmarks.added_notebook", &[("notebook", name.into())]), 4);
    }

    // ---- restarting

    /// Restart Record: what's written saved and the open tabs kept, then this process replaced by Record started
    /// again as it was (its arguments), on the code built now; why not, said, if it couldn't be.
    fn restart(&self) {
        self.keep_open();
        self.save_now();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let error = client_core::restart::exec_self(&args);
        self.toast(&error.to_string(), 6);
    }

    // ---- saving

    fn save_soon(&self) {
        if self.saving.borrow().is_some() {
            return;
        }
        let weak = self.weak();
        *self.saving.borrow_mut() = Some(glib::timeout_add_local_once(
            Duration::from_millis(SAVE_MS),
            move || {
                if let Some(me) = weak.upgrade() {
                    me.saving.borrow_mut().take();
                    me.save_now();
                }
            },
        ));
    }

    fn save_now(&self) {
        if let Some(pending) = self.saving.borrow_mut().take() {
            pending.remove();
        }
        if let Err(e) = self.store.borrow_mut().save() {
            self.toast(&format!("Couldn't save the notes: {e}"), 6);
        }
        self.save_hosted();
    }

    /// Every 10 minutes, all the notebooks in the one zip in place of the last, if they've changed (with nothing
    /// written anywhere it's left as it is: more likely notes that couldn't be read than notes that are gone).
    fn roll_backup(&self) {
        let (written, changed, all) = {
            let s = self.store.borrow();
            (
                s.notebooks
                    .iter()
                    .any(|n| n.pages.values().any(|t| !t.trim().is_empty())),
                s.unzipped || s.backup_all,
                s.backup_all,
            )
        };
        if !written || !changed || self.zipping.get() {
            return;
        }
        self.zipping.set(true);
        self.store.borrow_mut().unzipped = false;
        let notebooks = self.store.borrow().notebooks.clone();
        let weak = self.weak();
        dialogs::off_main(
            move || {
                client_core::record::export::export_zip(&backup_zip(), &notebooks, all)
                    .map_err(|e| e.to_string())
            },
            move |r| {
                if let Some(me) = weak.upgrade() {
                    me.zipping.set(false);
                    if let Err(e) = r {
                        me.store.borrow_mut().unzipped = true;
                        eprintln!("Record: the backup: {e}");
                    }
                }
            },
        );
    }

    pub fn toast(&self, title: &str, seconds: u32) {
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(title))
            .timeout(seconds)
            .build();
        self.toasts.add_toast(toast);
    }
}

fn pages_arrow_click(button: &gtk::Button, f: impl Fn() + 'static) {
    button.connect_clicked(move |_| f());
}

/// A menu popped up where a row was right-clicked.
/// menu again, each item with a key of its own (client_core::menu_keys): pressed alone while it's open it picks
/// that item, and it's shown at the item's end as a native menu shows a shortcut (BaudeInternal#626). Its sections'
/// items share the menu's keys.
fn keyed(menu: &gio::Menu) -> gio::Menu {
    use gio::prelude::*;
    // (every item's label, sections' too, in order: the keys are picked over them all)
    fn labels(model: &gio::MenuModel, out: &mut Vec<String>) {
        for i in 0..model.n_items() {
            if let Some(section) = model.item_link(i, gio::MENU_LINK_SECTION) {
                labels(&section, out);
            } else if let Some(label) = model
                .item_attribute_value(i, gio::MENU_ATTRIBUTE_LABEL, Some(glib::VariantTy::STRING))
                .and_then(|v| v.get::<String>())
            {
                out.push(label);
            }
        }
    }
    fn rebuilt(model: &gio::MenuModel, keys: &mut std::vec::IntoIter<Option<(char, usize)>>) -> gio::Menu {
        let out = gio::Menu::new();
        for i in 0..model.n_items() {
            let item = gio::MenuItem::from_model(model, i);
            if let Some(section) = model.item_link(i, gio::MENU_LINK_SECTION) {
                item.set_section(Some(&rebuilt(&section, keys)));
            } else if let Some(label) = model
                .item_attribute_value(i, gio::MENU_ATTRIBUTE_LABEL, Some(glib::VariantTy::STRING))
                .and_then(|v| v.get::<String>())
            {
                let key = keys.next().flatten();
                item.set_label(Some(&client_core::menu_keys::mnemonic(&label, key)));
                if let Some((k, _)) = key {
                    item.set_attribute_value("accel", Some(&k.to_string().to_variant()));
                }
            }
            out.append_item(&item);
        }
        out
    }
    let mut all = Vec::new();
    labels(menu.upcast_ref(), &mut all);
    let keys = client_core::menu_keys::menu_keys(&all.iter().map(String::as_str).collect::<Vec<_>>());
    rebuilt(menu.upcast_ref(), &mut keys.into_iter())
}

/// A tab's right-click menu: Copy Link, Rename… (a chat's only).
fn tab_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(Some("Copy Link"), Some("tab.copylink"));
    menu.append(Some(&say("common.rename", &[])), Some("tab.rename"));
    menu
}

fn popup_menu(menu: &gio::Menu, on: &impl IsA<gtk::Widget>, x: f64, y: f64) {
    let pop = gtk::PopoverMenu::from_model(Some(&keyed(menu)));
    pop.set_has_arrow(false);
    pop.set_parent(on);
    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    pop.popup();
}

/// Record as the Git page's host: its network; no chat of Baude's here to follow or jump in.
struct RecordGit(Weak<Win>);

impl frontend_gtk::side_panel::git::GitHost for RecordGit {
    fn network(&self) -> client_core::network::Network {
        self.0.upgrade().map(|w| w.network.clone()).unwrap_or_else(|| client_core::network::Network::in_browser(Default::default()))
    }
    fn current_chat(&self) -> Option<client_core::wire::types::Session> {
        None
    }
    fn jump_to_tool(&self, _id: &str) -> bool {
        false
    }
    fn has_chat(&self) -> bool {
        false
    }
}
