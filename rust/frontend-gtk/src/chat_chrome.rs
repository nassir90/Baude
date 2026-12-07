//! The chat's chrome in gtk-rs (Banners.region, FindBar.region, UpdateBar, Shortcuts.region, MainTabs.region,
//! Tiles.region, ChatNotification.element and the app-wide guarantees): the chat banner over the chat column, toasts
//! at the window's foot, the find bar, Update and the host state note in the sidebar, the window's keys and the chat's
//! zoom, the main area's tabs and panes, notifications, and the GTK theme's look. What each says and does is
//! client-core's (banners, find, update_bar, shortcuts, tabs, tiles, notify, chat_chrome); this draws it. The row
//! menu, the dialogs and the groups are in chrome_menus.rs.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::{Rc, Weak},
    time::Duration,
};

use client_core::{
    banners::{self, Apart, BannerAction, ChatWatch, RestartToasts},
    chat_chrome as appwide,
    copy::say,
    find::Find,
    notify::{self, Looking, Tell, Watch},
    shortcuts::{self, Press, Shortcut, Zoom},
    state::{HostItem, LinkState},
    tabs::{Glide, Tab, Tabs, Went},
    tiles::{Kind, Tiles},
    update_bar::{self, Next, UpdatePlan, Updater},
};
use gtk::{gdk, gio, glib, pango};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use serde_json::{Value, json};

use crate::app::Shell;

/// The window's chrome: what it keeps between redraws.
pub struct Chrome {
    pub banner: adw::Banner,
    banner_action: RefCell<Option<BannerAction>>,
    banner_dots: Cell<usize>,
    banner_timer: RefCell<Option<glib::SourceId>>,
    banner_text: RefCell<String>,
    pub watch: RefCell<ChatWatch>,
    pub toasts: adw::ToastOverlay,
    restart_toasts: RefCell<RestartToasts>,
    pub find: Rc<FindBar>,
    update_box: gtk::Box,
    update_button: gtk::Button,
    update_spinner: gtk::Spinner,
    update_reason: gtk::Label,
    pub updater: RefCell<Updater>,
    root: std::path::PathBuf,
    quiet: RefCell<update_bar::Quiet>,
    host_note: gtk::Revealer,
    host_note_label: gtk::Label,
    pub zoom: RefCell<Zoom>,
    zoom_css: gtk::CssProvider,
    zoom_toast: RefCell<glib::WeakRef<adw::Toast>>,
    zoom_timer: RefCell<Option<glib::SourceId>>,
    pub tabs: RefCell<Tabs>,
    pub tab_view: adw::TabView,
    pub tab_bar: adw::TabBar,
    pub tiles: RefCell<Tiles>,
    tiles_box: gtk::Box,
    notes: RefCell<Watch>,
    notified: RefCell<std::collections::HashMap<String, Option<u32>>>,
    apart_looked: RefCell<Option<(Option<i64>, Option<String>)>>,
    pub menu_open: Cell<bool>,
    pub menus: crate::chrome_menus::Menus,
    handlers: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>,
}

impl Chrome {
    pub fn new() -> Self {
        let banner = adw::Banner::builder()
            .revealed(false)
            .use_markup(true)
            .build();
        banner.add_css_class("chat-banner");
        let toasts = adw::ToastOverlay::new();
        let update_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .visible(false)
            .css_classes(["update-bar"])
            .build();
        update_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let update_spinner = gtk::Spinner::builder().visible(false).build();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.append(&update_spinner);
        row.append(&gtk::Label::new(Some(&say("update_bar.update", &[]))));
        let update_button = gtk::Button::builder()
            .child(&row)
            .halign(gtk::Align::Start)
            .margin_start(6)
            .margin_end(6)
            .margin_top(4)
            .margin_bottom(4)
            .visible(false)
            .css_classes(["flat"])
            .build();
        update_box.append(&update_button);
        let update_reason = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .margin_start(12)
            .margin_end(12)
            .margin_top(8)
            .margin_bottom(8)
            .visible(false)
            .css_classes(["dim-label"])
            .build();
        update_box.append(&update_reason);
        let host_note_label = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .justify(gtk::Justification::Center)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .css_classes(["dim-label"])
            .build();
        let note_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .focusable(false)
            .margin_start(8)
            .margin_end(8)
            .margin_bottom(6)
            .css_classes(["boxed-list", "host-state"])
            .build();
        note_list.set_placeholder(Some(&host_note_label));
        let host_note = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .child(&note_list)
            .build();
        let tab_view = adw::TabView::builder().vexpand(true).hexpand(true).build();
        let tab_bar = adw::TabBar::builder()
            .view(&tab_view)
            .autohide(false)
            .visible(false)
            .build();
        let (commit, root) = update_bar::started();
        Self {
            banner,
            banner_action: RefCell::default(),
            banner_dots: Cell::new(1),
            banner_timer: RefCell::default(),
            banner_text: RefCell::default(),
            watch: RefCell::default(),
            toasts,
            restart_toasts: RefCell::default(),
            find: FindBar::new(),
            update_box,
            update_button,
            update_spinner,
            update_reason,
            updater: RefCell::new(Updater::new(commit)),
            root,
            quiet: RefCell::default(),
            host_note,
            host_note_label,
            zoom: RefCell::default(),
            zoom_css: gtk::CssProvider::new(),
            zoom_toast: RefCell::default(),
            zoom_timer: RefCell::default(),
            tabs: RefCell::default(),
            tab_view,
            tab_bar,
            tiles: RefCell::new(Tiles::new(None, &say("sidebar.new_session", &[]), "")),
            tiles_box: gtk::Box::builder().hexpand(true).vexpand(true).build(),
            notes: RefCell::default(),
            notified: RefCell::default(),
            apart_looked: RefCell::default(),
            menu_open: Cell::new(false),
            menus: crate::chrome_menus::Menus::default(),
            handlers: RefCell::default(),
        }
    }

    /// A toast at the window's foot, gone by itself.
    pub fn toast(&self, text: &str) {
        let toast = adw::Toast::new(&glib::markup_escape_text(text));
        self.toasts.add_toast(toast);
    }

    pub fn toast_with(&self, toast: &adw::Toast) {
        self.toasts.add_toast(toast.clone());
    }
}

impl Default for Chrome {
    fn default() -> Self {
        Self::new()
    }
}

/// Put the chrome into the window: the banner and the find bar over the chat, toasts over everything, Update and the
/// host note in the sidebar, the tabs and panes around the chat, and the window's keys.
pub fn install(shell: &Rc<Shell>) {
    let chrome = &shell.chrome;
    // the banner, then the find bar, at the top of the chat column
    shell.chat.root.prepend(&chrome.find.revealer);
    shell.chat.root.prepend(&chrome.banner);
    chrome
        .find
        .attach(&shell.chat.transcript, &shell.chat.scroller);
    let weak = Rc::downgrade(shell);
    chrome.banner.connect_button_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            banner_clicked(&shell);
        }
    });
    selectable_text(chrome.banner.upcast_ref());
    // toasts over the window's whole content
    if let Some(content) = shell.window.content() {
        shell.window.set_content(None::<&gtk::Widget>);
        chrome.toasts.set_child(Some(&content));
        shell.window.set_content(Some(&chrome.toasts));
    }
    // the host state note over the sidebar's list, Update at its foot under the chats
    let side = &shell.sidebar.root;
    if let Some(top) = side.first_child() {
        side.insert_child_after(&chrome.host_note, Some(&top));
    }
    side.append(&chrome.update_box);
    let weak = Rc::downgrade(shell);
    chrome.update_button.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            update_clicked(&shell);
        }
    });
    install_tabs(shell);
    install_keys(shell);
    install_zoom(shell);
    install_look(shell);
    crate::chrome_menus::install(shell);
    if let Ok(name) = std::env::var("BAUDE_SCENE") {
        scene(shell, name);
    }
    // the updater's looks, every CHECK_S, off the main loop
    let weak = Rc::downgrade(shell);
    glib::timeout_add_seconds_local(update_bar::CHECK_S as u32, move || {
        let Some(shell) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        update_tick(&shell);
        glib::ControlFlow::Continue
    });
    // input kept for "you, using this window"
    let legacy = gtk::EventControllerLegacy::new();
    legacy.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(shell);
    legacy.connect_event(move |_, event| {
        if let Some(shell) = weak.upgrade()
            && matches!(
                event.event_type(),
                gdk::EventType::KeyPress
                    | gdk::EventType::ButtonPress
                    | gdk::EventType::Scroll
                    | gdk::EventType::TouchBegin
            )
        {
            shell.chrome.quiet.borrow_mut().input();
        }
        glib::Propagation::Proceed
    });
    shell.window.add_controller(legacy);
    // what follows the theme let go of as the window closes (#425)
    let weak: Weak<Shell> = Rc::downgrade(shell);
    shell.window.connect_close_request(move |_| {
        if let Some(shell) = weak.upgrade() {
            for (object, id) in shell.chrome.handlers.borrow_mut().drain(..) {
                object.disconnect(id);
            }
            if let Some(timer) = shell.chrome.banner_timer.borrow_mut().take() {
                timer.remove();
            }
        }
        glib::Propagation::Proceed
    });
}

/// Every part of the chrome drawn again from what's changed.
pub fn refresh(shell: &Rc<Shell>) {
    refresh_banner(shell);
    refresh_host_note(shell);
    refresh_update(shell);
    refresh_restart_toasts(shell);
    refresh_notifications(shell);
    refresh_apart(shell);
    crate::chrome_menus::refresh(shell);
}

/// Another chat opened (the sidebar, New session, Meta's list): what's said of the last forgotten, the chat tab to the
/// front (#223), the find bar's matches found again.
pub fn chat_opened(shell: &Rc<Shell>) {
    let item = shell.view.borrow().selected_chat.clone();
    shell.chrome.watch.borrow_mut().open(item.clone());
    shell.chrome.tabs.borrow_mut().chat_swapped();
    if let Some(page) = shell.chrome.tab_view.nth_page(0).into() {
        shell.chrome.tab_view.set_selected_page(&page);
    }
    {
        let mut tiles = shell.chrome.tiles.borrow_mut();
        let current = tiles.keyed_chat().map(|p| p.id.clone());
        if let Some(id) = current
            && let Some(pane) = tiles.panes.get_mut(&id)
        {
            pane.chat = item;
        }
    }
    shell.chrome.find.refind();
    refresh(shell);
}

/// An attach (or a request about the open chat) failed: said in the banner, not as a chat note (#759).
/// A chat its host has no session for, which couldn't be taken up again there: said once, with why.
pub fn take_up_failed(shell: &Rc<Shell>, item: &HostItem, why: &str) {
    let mut watch = shell.chrome.watch.borrow_mut();
    if watch.item.as_ref() == Some(item) {
        watch.take_up_failed(why);
    }
    drop(watch);
    refresh_banner(shell);
}

pub fn attach_failed(shell: &Rc<Shell>, item: &HostItem, error: &str) {
    let mut watch = shell.chrome.watch.borrow_mut();
    if watch.item.as_ref() == Some(item) {
        watch.attach_failed(error);
    }
    drop(watch);
    refresh_banner(shell);
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

// ---- the chat banner

fn refresh_banner(shell: &Rc<Shell>) {
    let chrome = &shell.chrome;
    let mut inputs = {
        let mut watch = chrome.watch.borrow_mut();
        shell
            .network
            .read(|app| banners::inputs_for(app, &mut watch, "Baude", now()))
    };
    inputs.read_only = shell.open_read_only();
    let banner = banners::chat_banner(&inputs);
    let gates = banners::gates(&inputs);
    if !shell.changed("chrome-banner", format!("{banner:?}{gates:?}")) {
        return;
    }
    // the box: send off while what it'd go to isn't there, hidden while it's read-only or another program writes it
    shell.chat.send.set_sensitive(!gates.send_off);
    if let Some(composer) = shell.chat.input.ancestor(gtk::Overlay::static_type()) {
        composer.set_visible(!gates.composer_hidden);
    }
    let Some(banner) = banner else {
        chrome.banner.set_revealed(false);
        stop_dots(chrome);
        return;
    };
    *chrome.banner_text.borrow_mut() = banner.text.clone();
    chrome.banner.set_title(&banner_markup(
        &banner.text,
        banner.dots.then(|| chrome.banner_dots.get()),
    ));
    match &banner.button {
        Some((label, action)) => {
            chrome.banner.set_button_label(Some(label));
            *chrome.banner_action.borrow_mut() = Some(action.clone());
        }
        None => {
            chrome.banner.set_button_label(None);
            chrome.banner_action.borrow_mut().take();
        }
    }
    chrome.banner.set_revealed(true);
    if banner.dots {
        start_dots(shell);
    } else {
        stop_dots(chrome);
    }
}

/// The banner's title: its text, and while it's waited out, its dots stepping (the rest drawn see-through so the text
/// stays put).
fn banner_markup(text: &str, dots: Option<usize>) -> String {
    let text = glib::markup_escape_text(text).to_string();
    match dots {
        Some(step) => {
            let (shown, rest) = banners::dotted(&text, step);
            format!("{shown}<span alpha=\"1\">{rest}</span>")
        }
        None => text,
    }
}

fn start_dots(shell: &Rc<Shell>) {
    if shell.chrome.banner_timer.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(shell);
    let id = glib::timeout_add_local(Duration::from_millis(banners::DOTS_STEP_MS), move || {
        let Some(shell) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let chrome = &shell.chrome;
        // (held still in a window you aren't looking at: #559)
        if !shell.window.is_active() && !shell.window.is_visible() {
            return glib::ControlFlow::Continue;
        }
        chrome.banner_dots.set(chrome.banner_dots.get() % 3 + 1);
        let text = chrome.banner_text.borrow().clone();
        chrome
            .banner
            .set_title(&banner_markup(&text, Some(chrome.banner_dots.get())));
        glib::ControlFlow::Continue
    });
    *shell.chrome.banner_timer.borrow_mut() = Some(id);
}

fn stop_dots(chrome: &Chrome) {
    if let Some(id) = chrome.banner_timer.borrow_mut().take() {
        id.remove();
    }
}

fn banner_clicked(shell: &Rc<Shell>) {
    let action = shell.chrome.banner_action.borrow().clone();
    match action {
        Some(BannerAction::NewChat) => {
            let host = shell
                .view
                .borrow()
                .selected_chat
                .as_ref()
                .map(|i| i.host.clone());
            match host {
                Some(host) => shell.new_chat_on(&host, shell.cwd.borrow().clone()),
                None => shell.new_chat(shell.cwd.borrow().clone()),
            }
        }
        Some(BannerAction::Subscriptions) => {
            shell.chrome.toast(&say("subscriptions.title", &[]));
        }
        Some(BannerAction::Apart(apart)) => {
            shell.chrome.watch.borrow_mut().apart = None;
            match apart {
                Apart::App => restart_app(),
                Apart::Daemon => restart_daemon(shell, false, None),
                Apart::Both => restart_daemon(shell, false, Some(Box::new(restart_app))),
                Apart::Elsewhere => {}
            }
            refresh_banner(shell);
        }
        Some(BannerAction::RestartWedged(pid)) => {
            shell.chrome.watch.borrow_mut().host_error = Some(banners::HostError {
                text: format!("Restarting {}'s host process…", say("senders.local", &[])),
                gate: true,
                action: None,
            });
            std::thread::spawn(move || {
                #[cfg(unix)]
                {
                    let _ = std::process::Command::new("kill")
                        .arg(pid.to_string())
                        .status();
                    std::thread::sleep(Duration::from_secs(10));
                    let _ = std::process::Command::new("kill")
                        .args(["-9", &pid.to_string()])
                        .status();
                }
            });
            refresh_banner(shell);
        }
        None => {}
    }
}

/// This machine's daemon and the app on different code: looked at off the main loop as its pid or commit changes,
/// said once it's lasted (at once for another checkout's).
fn refresh_apart(shell: &Rc<Shell>) {
    let local = shell.network.read(|app| {
        app.hosts
            .remotes
            .values()
            .find(|r| r.mine() && r.alive())
            .and_then(|r| {
                let info = r.info.as_ref()?;
                Some((
                    info.pid.as_ref().and_then(|n| n.as_i64()),
                    info.commit.clone().flatten(),
                    info.checkout.clone().flatten(),
                    info.update.as_ref().is_some_and(Option::is_some),
                ))
            })
    });
    let Some((pid, commit, checkout, daemon_waits)) = local else {
        return;
    };
    let key = (pid, commit.clone());
    if shell.chrome.apart_looked.borrow().as_ref() == Some(&key) {
        return;
    }
    *shell.chrome.apart_looked.borrow_mut() = Some(key.clone());
    let started = shell.chrome.updater.borrow().started.clone();
    let app_waits = shell.chrome.updater.borrow().pending();
    let root = shell.chrome.root.clone();
    let weak = Rc::downgrade(shell);
    let task = gio::spawn_blocking(move || {
        banners::code_apart(
            started.as_deref(),
            commit.as_deref(),
            checkout.as_deref(),
            &root,
        )
        .map(|a| (a, checkout))
    });
    glib::spawn_future_local(async move {
        let Ok(Ok((Some(apart), checkout))) = task.await else {
            return;
        };
        glib::timeout_future(banners::apart_after(apart)).await;
        let Some(shell) = weak.upgrade() else { return };
        if shell.chrome.apart_looked.borrow().as_ref() != Some(&key) {
            return;
        }
        if let Some(apart) = banners::apart_shown(apart, app_waits, daemon_waits) {
            let home = std::env::var("HOME").ok();
            let folder = checkout.map(|c| client_core::desktop::pretty_path(&c, home.as_deref()));
            shell.chrome.watch.borrow_mut().apart = Some((apart, folder));
            if apart == Apart::Daemon {
                // (#191: said as a toast too, with its restart)
                let toast = adw::Toast::builder()
                    .title(banners::apart_said(apart, "Baude", None).0)
                    .button_label(say("code_apart.restart_daemon", &[]))
                    .build();
                let weak = Rc::downgrade(&shell);
                toast.connect_button_clicked(move |_| {
                    if let Some(shell) = weak.upgrade() {
                        restart_daemon(&shell, false, None);
                    }
                });
                shell.chrome.toast_with(&toast);
            }
            refresh_banner(&shell);
        }
    });
}

// ---- toasts: a pending daemon restart

fn refresh_restart_toasts(shell: &Rc<Shell>) {
    let hosts: Vec<(String, String, bool, usize, bool)> = shell.network.read(|app| {
        app.hosts
            .remotes
            .values()
            .filter(|r| r.alive())
            .filter_map(|r| {
                let restart = r.info.as_ref()?.restart.clone().flatten()?;
                Some((
                    r.key.clone(),
                    r.label().unwrap_or(&r.key).to_owned(),
                    r.mine(),
                    restart.blockers.len(),
                    restart.paused,
                ))
            })
            .collect()
    });
    if !shell.changed("chrome-restart", &hosts) {
        return;
    }
    let lines = banners::restart_lines(&hosts);
    let front = shell.window.is_active();
    let show = shell.chrome.restart_toasts.borrow_mut().say(&lines, front);
    for line in show {
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&line.said).as_str())
            .button_label(say("hosts.restart_details", &[]))
            .timeout(banners::RESTART_TOAST_S as u32)
            .build();
        let key = line.key.clone();
        let weak = Rc::downgrade(shell);
        toast.connect_button_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                waiting_for(&shell, &key);
            }
        });
        let key = line.key.clone();
        let weak = Rc::downgrade(shell);
        toast.connect_dismissed(move |_| {
            if let Some(shell) = weak.upgrade()
                && shell.chrome.restart_toasts.borrow_mut().gone(&key)
            {
                send_restart(&shell, &key, "free");
            }
        });
        shell.chrome.toast_with(&toast);
    }
}

fn send_restart(shell: &Rc<Shell>, host: &str, how: &'static str) {
    if let Some(client) = shell.network.client(host) {
        tokio::spawn(async move {
            let _ = appwide::ask(&client, json!({"op": "restart", "do": how})).await;
        });
    }
}

/// Waiting For: what a host's restart waits for, each with See Thread; the restart paused while it's open; Restart
/// (or closing it) lets it go on once nothing's running, Force Restart now.
pub fn waiting_for(shell: &Rc<Shell>, host: &str) {
    send_restart(shell, host, "pause");
    let blockers = shell.network.read(|app| {
        app.hosts
            .remotes
            .get(host)
            .and_then(|r| r.info.as_ref()?.restart.clone().flatten())
            .map(|r| r.blockers)
            .unwrap_or_default()
    });
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    if blockers.is_empty() {
        list.append(&gtk::Label::new(Some(&say("hosts.restart_nothing", &[]))));
    }
    let dialog = adw::AlertDialog::builder()
        .heading(say("hosts.restart_blockers", &[]))
        .extra_child(&list)
        .close_response("free")
        .default_response("free")
        .build();
    for blocker in blockers {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&blocker.name).as_str())
            .build();
        if let Some(session) = blocker.session.clone() {
            let see = gtk::Button::builder()
                .label(say("hosts.see_thread", &[]))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let weak = Rc::downgrade(shell);
            let (key, dialog_ref) = (
                blocker.host.clone().unwrap_or_else(|| host.to_owned()),
                dialog.downgrade(),
            );
            let host_key = host.to_owned();
            see.connect_clicked(move |_| {
                let Some(shell) = weak.upgrade() else { return };
                shell.chrome.restart_toasts.borrow_mut().hold(&host_key);
                if let Some(dialog) = dialog_ref.upgrade() {
                    dialog.force_close();
                }
                shell.open(HostItem {
                    host: key.clone(),
                    id: session.clone(),
                });
                refresh_restart_toasts(&shell);
            });
            row.add_suffix(&see);
        }
        list.append(&row);
    }
    dialog.add_responses(&[
        ("free", &say("common.close", &[])),
        ("now", &say("hosts.force_restart", &[])),
    ]);
    dialog.set_response_appearance("now", adw::ResponseAppearance::Destructive);
    let weak = Rc::downgrade(shell);
    let host = host.to_owned();
    dialog.connect_response(None, move |_, response| {
        if let Some(shell) = weak.upgrade() {
            let held = shell.chrome.restart_toasts.borrow().held.contains(&host);
            if !held {
                send_restart(
                    &shell,
                    &host,
                    if response == "now" { "now" } else { "free" },
                );
            }
        }
    });
    selectable_text(dialog.upcast_ref());
    dialog.present(Some(&shell.window));
}

// ---- Update

fn refresh_update(shell: &Rc<Shell>) {
    let chrome = &shell.chrome;
    let machine = say("senders.local", &[]);
    let daemon = shell.network.read(|app| {
        app.hosts
            .remotes
            .values()
            .find(|r| r.mine() && r.alive())
            .and_then(|r| r.info.as_ref()?.update.clone().flatten())
            .map(|update| update.to.map(|to| vec![to]).unwrap_or_default())
    });
    let busy = shell.chat.dots.is_visible();
    let blockers = update_bar::window_blockers(
        &[],
        false,
        !chrome.quiet.borrow().quiet(shell.window.is_active()) && busy,
    );
    let shown = update_bar::shown(
        &chrome.updater.borrow(),
        daemon.as_deref(),
        &machine,
        &blockers,
    );
    if !shell.changed("chrome-update", &shown) {
        return;
    }
    chrome.update_button.set_visible(shown.button);
    chrome.update_button.set_tooltip_text(Some(&shown.tooltip));
    chrome.update_reason.set_visible(shown.reason.is_some());
    chrome
        .update_reason
        .set_text(shown.reason.as_deref().unwrap_or(""));
    chrome.update_spinner.set_visible(shown.busy);
    chrome.update_spinner.set_spinning(shown.busy);
    chrome.update_box.set_visible(shown.visible());
}

fn update_tick(shell: &Rc<Shell>) {
    let auto = update_bar::auto_restart(&shell.settings().current());
    let next = shell.chrome.updater.borrow_mut().tick(auto);
    run_update(shell, next, auto);
}

fn run_update(shell: &Rc<Shell>, next: Next, auto: bool) {
    let Some(started) = shell.chrome.updater.borrow().started.clone() else {
        return;
    };
    let root = shell.chrome.root.clone();
    match next {
        Next::Nothing => {}
        Next::Restart => restart_onto_update(shell),
        Next::LookOffered | Next::LookCheck => {
            let clicked = shell.chrome.updater.borrow().busy;
            let check = next == Next::LookCheck;
            let task = gio::spawn_blocking(move || {
                if check {
                    update_bar::check(
                        &started,
                        &root,
                        &update_bar::cargo_builds("frontend-gtk", "gtk"),
                    )
                } else {
                    update_bar::offered(&started, &root)
                }
            });
            let weak = Rc::downgrade(shell);
            glib::spawn_future_local(async move {
                let Ok(look) = task.await else { return };
                let Some(shell) = weak.upgrade() else { return };
                let idle = !shell.chat.dots.is_visible()
                    && shell.chrome.quiet.borrow().quiet(shell.window.is_active());
                let next = {
                    let mut updater = shell.chrome.updater.borrow_mut();
                    if clicked {
                        updater.applied(look)
                    } else if check {
                        updater.found(look, idle)
                    } else {
                        updater.seen(look)
                    }
                };
                refresh_update(&shell);
                run_update(&shell, next, auto);
            });
        }
    }
    refresh_update(shell);
}

fn update_clicked(shell: &Rc<Shell>) {
    let held = shell.network.read(|app| {
        app.hosts
            .remotes
            .values()
            .find(|r| r.mine() && r.alive())
            .is_some_and(|r| {
                r.info
                    .as_ref()
                    .is_some_and(|i| i.update.as_ref().is_some_and(Option::is_some))
            })
    });
    let own = update_bar::window_blockers(&[], shell.window.visible_dialog().is_some(), false);
    match update_bar::update_plan(&own, held, &[]) {
        UpdatePlan::Now => {
            if shell.chrome.updater.borrow().pending() {
                let next = shell.chrome.updater.borrow_mut().apply();
                run_update(shell, next, false);
            } else if held {
                restart_daemon(shell, false, None);
            }
        }
        UpdatePlan::WaitingFor(_) => {
            if let Some(host) = shell.here() {
                waiting_for(shell, &host);
            }
        }
    }
}

/// Restarted onto the new version, this machine's daemon brought along first (#731).
fn restart_onto_update(shell: &Rc<Shell>) {
    restart_daemon(shell, false, Some(Box::new(restart_app)));
}

/// This machine's daemon restarted (once nothing it runs blocks it; now: at once), then (once it's gone) then.
fn restart_daemon(shell: &Rc<Shell>, now: bool, then: Option<Box<dyn FnOnce()>>) {
    let Some(host) = shell.here() else {
        if let Some(then) = then {
            then();
        }
        return;
    };
    let Some(client) = shell.network.client(&host) else {
        return;
    };
    let weak = Rc::downgrade(shell);
    let task = tokio::spawn(async move {
        appwide::ask(&client, json!({"op": "update"})).await.ok();
        appwide::ask(
            &client,
            json!({"op": "restart", "do": if now { "now" } else { "free" }}),
        )
        .await
    });
    glib::spawn_future_local(async move {
        let result = task.await;
        let Some(shell) = weak.upgrade() else { return };
        match result {
            Ok(Ok(reply)) if reply["op"] == "error" => shell.chrome.toast(&say(
                "hosts.restart_failed",
                &[("why", reply["detail"].as_str().unwrap_or("?").into())],
            )),
            Ok(Err(error)) => shell.chrome.toast(&say(
                "hosts.restart_failed",
                &[("why", error.to_string().into())],
            )),
            _ => {
                if let Some(then) = then {
                    then();
                }
            }
        }
    });
}

/// This process replaced by a fresh one on the new version, with the arguments it was started with.
fn restart_app() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = std::process::Command::new(exe).args(args).exec();
    }
    #[cfg(not(unix))]
    {
        let _ = std::process::Command::new(exe).args(args).spawn();
        std::process::exit(0);
    }
}

// ---- the host state note

fn refresh_host_note(shell: &Rc<Shell>) {
    let host = shell.sidebar.new_host().or_else(|| shell.here());
    let note = host.and_then(|host| {
        shell.network.read(|app| {
            let r = app.hosts.remotes.get(&host)?;
            let said = banners::HostSaid {
                name: r.label().unwrap_or(&r.key).to_owned(),
                mine: r.mine(),
                reach: banners::Reach::of(&r.link),
                stopping: r
                    .stopping
                    .as_ref()
                    .filter(|_| r.link != LinkState::Connected)
                    .map(|s| banners::Stop {
                        restart: s.restart == Some(true),
                        left: s.left.as_ref().and_then(|n| n.as_i64()),
                        procs: s.procs.as_ref().and_then(|n| n.as_i64()),
                    }),
            };
            banners::host_state_note(&said)
        })
    });
    if !shell.changed("chrome-host-note", &note) {
        return;
    }
    if let Some(text) = &note {
        shell.chrome.host_note_label.set_text(text);
    }
    shell.chrome.host_note.set_reveal_child(note.is_some());
}

// ---- find

/// The find bar over a chat pane's text (chatparts.FindBar, chatfind.ChatFind): shading every match, the current one
/// stronger, Enter / Shift+Enter stepping, Esc or × closing it and putting the focus back.
pub struct FindBar {
    pub revealer: gtk::Revealer,
    pub entry: gtk::SearchEntry,
    count: gtk::Label,
    state: RefCell<Find>,
    over: RefCell<Option<(gtk::Widget, gtk::ScrolledWindow)>>,
    labels: RefCell<Vec<gtk::Label>>,
    back_to: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
}

impl FindBar {
    pub fn new() -> Rc<Self> {
        let entry = gtk::SearchEntry::builder()
            .placeholder_text(say("find.placeholder", &[]))
            .hexpand(true)
            .build();
        let count = gtk::Label::builder()
            .xalign(1.0)
            .css_classes(["dim-label", "caption", "find-count"])
            .build();
        let prev = gtk::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(say("find.previous", &[]))
            .css_classes(["flat"])
            .build();
        let next = gtk::Button::builder()
            .icon_name("go-down-symbolic")
            .tooltip_text(say("find.next", &[]))
            .css_classes(["flat"])
            .build();
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat"])
            .build();
        let bar = gtk::Box::builder()
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .css_classes(["find-bar"])
            .build();
        for widget in [
            entry.upcast_ref::<gtk::Widget>(),
            count.upcast_ref(),
            prev.upcast_ref(),
            next.upcast_ref(),
            close.upcast_ref(),
        ] {
            bar.append(widget);
        }
        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .child(&bar)
            .build();
        let find = Rc::new(Self {
            revealer,
            entry,
            count,
            state: RefCell::default(),
            over: RefCell::default(),
            labels: RefCell::default(),
            back_to: RefCell::default(),
        });
        let weak = Rc::downgrade(&find);
        find.entry.connect_search_changed(move |entry| {
            if let Some(find) = weak.upgrade() {
                find.search(&entry.text());
            }
        });
        let weak = Rc::downgrade(&find);
        find.entry.connect_activate(move |_| {
            if let Some(find) = weak.upgrade() {
                find.step(1);
            }
        });
        let weak = Rc::downgrade(&find);
        find.entry.connect_stop_search(move |_| {
            if let Some(find) = weak.upgrade() {
                find.close();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&find);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(find) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                && state.contains(gdk::ModifierType::SHIFT_MASK)
            {
                find.step(-1);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        find.entry.add_controller(keys);
        for (button, by) in [(prev, -1isize), (next, 1)] {
            let weak = Rc::downgrade(&find);
            button.connect_clicked(move |_| {
                if let Some(find) = weak.upgrade() {
                    find.step(by);
                }
            });
        }
        let weak = Rc::downgrade(&find);
        close.connect_clicked(move |_| {
            if let Some(find) = weak.upgrade() {
                find.close();
            }
        });
        find
    }

    /// The text it searches: a pane's transcript, in its scroller.
    pub fn attach(&self, root: &impl IsA<gtk::Widget>, scroller: &gtk::ScrolledWindow) {
        *self.over.borrow_mut() = Some((root.clone().upcast(), scroller.clone()));
    }

    pub fn is_open(&self) -> bool {
        self.revealer.reveals_child()
    }

    /// Every label shown in the pane, in order: closed revealers and expanders, hidden widgets, left out.
    fn collect(&self) -> Vec<gtk::Label> {
        fn walk(widget: &gtk::Widget, out: &mut Vec<gtk::Label>) {
            if !widget.is_visible() || !widget.is_child_visible() {
                return;
            }
            if let Some(revealer) = widget.downcast_ref::<gtk::Revealer>()
                && !revealer.reveals_child()
            {
                return;
            }
            if let Some(expander) = widget.downcast_ref::<gtk::Expander>()
                && !expander.is_expanded()
            {
                if let Some(label) = expander.label_widget() {
                    walk(&label, out);
                }
                return;
            }
            if let Some(label) = widget.downcast_ref::<gtk::Label>() {
                out.push(label.clone());
                return;
            }
            let mut child = widget.first_child();
            while let Some(c) = child {
                walk(&c, out);
                child = c.next_sibling();
            }
        }
        let mut out = Vec::new();
        if let Some((root, _)) = self.over.borrow().as_ref() {
            walk(root, &mut out);
        }
        out
    }

    fn texts(&self) -> Vec<String> {
        let labels = self.collect();
        let texts = labels.iter().map(|l| l.text().to_string()).collect();
        *self.labels.borrow_mut() = labels;
        texts
    }

    /// Ctrl+F: shown, the one line selected in the chat put in, focused with its text selected.
    pub fn open(&self, window: &gtk::Window) {
        if let Some(focus) = gtk::prelude::GtkWindowExt::focus(window)
            && !focus.is_ancestor(&self.revealer)
        {
            *self.back_to.borrow_mut() = Some(focus.downgrade());
        }
        let selected = self.collect().into_iter().find_map(|label| {
            let (a, b) = label.selection_bounds()?;
            let text: String = label
                .text()
                .chars()
                .skip(a as usize)
                .take((b - a) as usize)
                .collect();
            Some(text)
        });
        self.state.borrow_mut().open(selected.as_deref());
        let query = self.state.borrow().query.clone();
        self.revealer.set_reveal_child(true);
        if self.entry.text() != query {
            self.entry.set_text(&query);
        } else {
            self.search(&query);
        }
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }

    /// Esc or ×: shut, the shading gone, the focus back where it was.
    pub fn close(&self) {
        self.unshade();
        self.state.borrow_mut().close();
        self.count.set_text("");
        self.revealer.set_reveal_child(false);
        if let Some(back) = self.back_to.borrow_mut().take().and_then(|w| w.upgrade())
            && back.is_mapped()
        {
            back.grab_focus();
        }
    }

    /// What's shown changed under it (another chat): found again, if it's open.
    pub fn refind(&self) {
        if self.is_open() {
            let query = self.entry.text().to_string();
            self.search(&query);
        }
    }

    fn search(&self, query: &str) {
        self.unshade();
        let texts = self.texts();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let first = self.first_in_view();
        self.state.borrow_mut().search(&refs, query, first);
        self.shown();
    }

    fn step(&self, by: isize) {
        self.unshade();
        let texts = self.texts();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        if self.state.borrow().query.is_empty() {
            let query = self.entry.text().to_string();
            self.state.borrow_mut().search(&refs, &query, None);
        } else {
            self.state.borrow_mut().step(&refs, by);
        }
        self.shown();
    }

    /// The first label at or below the top of the view.
    fn first_in_view(&self) -> Option<usize> {
        let over = self.over.borrow();
        let (root, scroller) = over.as_ref()?;
        let top = scroller.vadjustment().value();
        self.labels.borrow().iter().position(|label| {
            label
                .compute_bounds(root)
                .is_some_and(|b| f64::from(b.y() + b.height()) > top)
        })
    }

    fn unshade(&self) {
        for label in self.labels.borrow().iter() {
            label.set_attributes(None);
        }
    }

    /// The count said, every match shaded (the current stronger), the current brought into view.
    fn shown(&self) {
        let state = self.state.borrow();
        self.count.set_text(&state.count().text());
        let labels = self.labels.borrow();
        let mut lists: std::collections::BTreeMap<usize, pango::AttrList> =
            std::collections::BTreeMap::new();
        for m in &state.matches {
            let current = state.current_match() == Some(*m);
            let list = lists.entry(m.part).or_insert_with(pango::AttrList::new);
            let (r, g, b, a) = if current {
                (0xffff, 0x9600, 0x0000, 0xb000)
            } else {
                (0xffff, 0xd600, 0x0000, 0x5800)
            };
            let mut bg = pango::AttrColor::new_background(r, g, b);
            bg.set_start_index(m.start as u32);
            bg.set_end_index(m.end as u32);
            list.insert(bg);
            let mut alpha = pango::AttrInt::new_background_alpha(a);
            alpha.set_start_index(m.start as u32);
            alpha.set_end_index(m.end as u32);
            list.insert(alpha);
        }
        for (part, list) in lists {
            if let Some(label) = labels.get(part) {
                label.set_attributes(Some(&list));
            }
        }
        let Some(m) = state.current_match() else {
            return;
        };
        let over = self.over.borrow();
        let (Some((root, scroller)), Some(label)) = (over.as_ref(), labels.get(m.part)) else {
            return;
        };
        let Some(bounds) = label.compute_bounds(root) else {
            return;
        };
        let pos = label.layout().index_to_pos(m.start as i32);
        let (_, lay_y) = label.layout_offsets();
        let y =
            f64::from(bounds.y()) + f64::from(lay_y) + f64::from(pos.y()) / f64::from(pango::SCALE);
        let adj = scroller.vadjustment();
        if y < adj.value() || y > adj.value() + adj.page_size() - 40.0 {
            adj.set_value(
                (y - adj.page_size() / 3.0).clamp(0.0, (adj.upper() - adj.page_size()).max(0.0)),
            );
        }
    }
}

// ---- keys and the zoom

fn key_name(key: gdk::Key) -> String {
    key.name().map(|n| n.to_lowercase()).unwrap_or_default()
}

fn install_keys(shell: &Rc<Shell>) {
    // (taken in the capture phase, before the focused widget: macOS's text boxes bind Ctrl+B and Ctrl+F themselves)
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(shell);
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(shell) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let name = key_name(key);
        let focus = gtk::prelude::GtkWindowExt::focus(&shell.window);
        let on_row = focus
            .as_ref()
            .is_some_and(|f| f.is::<gtk::ListBoxRow>() && f.is_ancestor(&shell.sidebar.root));
        let press = Press {
            key: &name,
            ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gdk::ModifierType::ALT_MASK),
            shift: state.contains(gdk::ModifierType::SHIFT_MASK),
            meta: state.contains(gdk::ModifierType::META_MASK),
            mac: cfg!(target_os = "macos"),
            on_row,
            in_box: focus.as_ref().is_some_and(|f| {
                f.is_ancestor(&shell.chat.input)
                    || *f == shell.chat.input.clone().upcast::<gtk::Widget>()
            }),
        };
        let Some(shortcut) = shortcuts::resolve(&press) else {
            return glib::Propagation::Proceed;
        };
        if shortcut_pressed(&shell, shortcut) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    shell.window.add_controller(keys);
}

/// What a key does; false: left to the focused widget.
fn shortcut_pressed(shell: &Rc<Shell>, shortcut: Shortcut) -> bool {
    let chrome = &shell.chrome;
    match shortcut {
        Shortcut::Escape => {
            if chrome.find.is_open() {
                chrome.find.close();
                return true;
            }
            if shell.chat.dots.is_visible() && shell.chat.send.has_css_class("destructive-action") {
                shell.chat.send.emit_clicked();
                return true;
            }
            false
        }
        Shortcut::NewChat => {
            shell.new_chat(shell.cwd.borrow().clone());
            true
        }
        Shortcut::ToggleSidebar => {
            shell
                .sidebar
                .root
                .set_visible(!shell.sidebar.root.is_visible());
            true
        }
        Shortcut::TogglePanel => {
            shell.panel_btn.set_active(!shell.panel_btn.is_active());
            true
        }
        Shortcut::FocusSearch => {
            shell.sidebar.root.set_visible(true);
            shell.sidebar.search.grab_focus();
            true
        }
        Shortcut::Find if crate::code_view::key(shell, shortcut) => true,
        Shortcut::Find => {
            chrome.find.open(shell.window.upcast_ref());
            true
        }
        Shortcut::ZoomIn | Shortcut::ZoomOut | Shortcut::ZoomReset if crate::code_view::key(shell, shortcut) => true,
        Shortcut::ZoomIn | Shortcut::ZoomOut | Shortcut::ZoomReset => {
            let changed = chrome.zoom.borrow_mut().key(shortcut);
            if changed {
                zoom_changed(shell);
            }
            true
        }
        Shortcut::CloseTab => close_tab(shell, None),
        Shortcut::Back => go_tab(shell, true),
        Shortcut::Forward => go_tab(shell, false),
        Shortcut::Rename => {
            crate::chrome_menus::rename_focused(shell);
            true
        }
        Shortcut::Meta => {
            shell.show_main("meta");
            true
        }
        Shortcut::Palette => {
            crate::glossary::show(shell);
            true
        }
        Shortcut::Send
        | Shortcut::Up
        | Shortcut::Settings
        | Shortcut::Feedback
        | Shortcut::MetaShell
        | Shortcut::Maximise => false,
    }
}

fn install_zoom(shell: &Rc<Shell>) {
    let chrome = &shell.chrome;
    *chrome.zoom.borrow_mut() = Zoom::from_settings(&shell.settings().current());
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &chrome.zoom_css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }
    apply_zoom(chrome);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(shell);
    scroll.connect_scroll(move |ctl, _, dy| {
        let Some(shell) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let primary = gdk::ModifierType::CONTROL_MASK
            | if cfg!(target_os = "macos") {
                gdk::ModifierType::META_MASK
            } else {
                gdk::ModifierType::empty()
            };
        if !ctl.current_event_state().intersects(primary) || dy == 0.0 {
            return glib::Propagation::Proceed;
        }
        let wheel = ctl.unit() == gdk::ScrollUnit::Wheel;
        if shell.chrome.zoom.borrow_mut().scroll(dy, wheel) {
            zoom_changed(&shell);
        }
        glib::Propagation::Stop
    });
    shell.chat.root.add_controller(scroll);
}

fn apply_zoom(chrome: &Chrome) {
    chrome.zoom_css.load_from_string(&format!(
        ".zoomable {{ font-size: {:.2}em; }}",
        chrome.zoom.borrow().zoom
    ));
}

/// A burst of presses laid out once (every 60 ms while held), kept in settings, said in one toast.
fn zoom_changed(shell: &Rc<Shell>) {
    let chrome = &shell.chrome;
    let _ = shell.settings().update(chrome.zoom.borrow().saved());
    if chrome.zoom_timer.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(shell);
    let id =
        glib::timeout_add_local_once(Duration::from_millis(shortcuts::ZOOM_APPLY_MS), move || {
            let Some(shell) = weak.upgrade() else { return };
            let chrome = &shell.chrome;
            chrome.zoom_timer.borrow_mut().take();
            // (the place being read kept: the chat's stick-to-end holds the end; elsewhere the top line's kept)
            let adj = shell.chat.scroller.vadjustment();
            let fraction = if adj.upper() > adj.page_size() {
                adj.value() / (adj.upper() - adj.page_size())
            } else {
                1.0
            };
            apply_zoom(chrome);
            glib::idle_add_local_once(move || {
                adj.set_value(fraction * (adj.upper() - adj.page_size()).max(0.0));
            });
            let title = shortcuts::zoom_toast(chrome.zoom.borrow().zoom);
            if let Some(toast) = chrome.zoom_toast.borrow().upgrade() {
                toast.set_title(&title);
                return;
            }
            let toast = adw::Toast::builder()
                .title(title.as_str())
                .timeout(shortcuts::ZOOM_TOAST_S as u32)
                .build();
            chrome.zoom_toast.borrow().set(Some(&toast));
            chrome.toast_with(&toast);
        });
    *chrome.zoom_timer.borrow_mut() = Some(id);
}

// ---- tabs and panes

fn install_tabs(shell: &Rc<Shell>) {
    let chrome = &shell.chrome;
    let stack = &shell.main_stack;
    let Some(chat) = stack.child_by_name("chat") else {
        return;
    };
    stack.remove(&chat);
    // the chat's pane: the tab view with the chat pinned first, its bar over it while anything else is open
    let pane = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .vexpand(true)
        .build();
    pane.append(&chrome.tab_bar);
    pane.append(&chrome.tab_view);
    let page = chrome.tab_view.append_pinned(&chat);
    page.set_title(&say("chats.chat", &[]));
    page.set_tooltip(&say("chats.chat", &[]));
    page.set_icon(Some(&gio::ThemedIcon::new("baude-claude-symbolic")));
    chrome.tiles_box.append(&pane);
    stack.add_named(&chrome.tiles_box, Some("chat"));
    stack.set_visible_child_name("chat");
    let weak = Rc::downgrade(shell);
    chrome.tab_view.connect_selected_page_notify(move |view| {
        let Some(shell) = weak.upgrade() else { return };
        let Some(page) = view.selected_page() else {
            return;
        };
        let key = unsafe {
            page.child()
                .data::<String>("tab-key")
                .map(|k| k.as_ref().clone())
        }
        .unwrap_or_else(|| client_core::tabs::CHAT.into());
        // (back and forward select the page they went to: already where they went, the history kept)
        if shell.chrome.tabs.borrow().selected != key {
            shell.chrome.tabs.borrow_mut().show(&key, None);
        }
    });
    let weak = Rc::downgrade(shell);
    chrome.tab_view.connect_close_page(move |view, page| {
        if let Some(shell) = weak.upgrade() {
            let key = unsafe {
                page.child()
                    .data::<String>("tab-key")
                    .map(|k| k.as_ref().clone())
            };
            if let Some(key) = key {
                shell.chrome.tabs.borrow_mut().close(&key);
                crate::code_view::closed(&key);
            }
            view.close_page_finish(page, !page.is_pinned());
            shell
                .chrome
                .tab_bar
                .set_visible(shell.chrome.tabs.borrow().bar_shown());
        }
        glib::Propagation::Stop
    });
    // (the strip's own scrolling eased: a touchpad's pixels as they come, a wheel's clicks glided, #96)
    glide_scrollers(chrome.tab_bar.upcast_ref());
}

fn glide_scrollers(root: &gtk::Widget) {
    fn walk(widget: &gtk::Widget, out: &mut Vec<gtk::ScrolledWindow>) {
        if let Some(sw) = widget.downcast_ref::<gtk::ScrolledWindow>() {
            out.push(sw.clone());
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            walk(&c, out);
            child = c.next_sibling();
        }
    }
    let mut found = Vec::new();
    walk(root, &mut found);
    for sw in found {
        sw.set_kinetic_scrolling(false);
        let glide = Rc::new(RefCell::new(Glide::new(0.0)));
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        let adj = sw.hadjustment();
        scroll.connect_scroll(move |ctl, dx, dy| {
            let delta = if dx != 0.0 { dx } else { dy };
            let max = adj.upper() - adj.page_size();
            let mut g = glide.borrow_mut();
            g.value = adj.value();
            if ctl.unit() == gdk::ScrollUnit::Wheel {
                let start = ctl
                    .widget()
                    .and_then(|w| w.frame_clock())
                    .map_or(0.0, |c| c.frame_time() as f64 / 1000.0);
                g.clicks(delta, max, start);
                let (adj, glide) = (adj.clone(), Rc::clone(&glide));
                if let Some(widget) = ctl.widget() {
                    widget.add_tick_callback(move |_, clock| {
                        let mut g = glide.borrow_mut();
                        let going = g.tick(clock.frame_time() as f64 / 1000.0);
                        adj.set_value(g.value);
                        if going {
                            glib::ControlFlow::Continue
                        } else {
                            glib::ControlFlow::Break
                        }
                    });
                }
            } else {
                g.pixels(delta, max);
                adj.set_value(g.value);
            }
            glib::Propagation::Stop
        });
        sw.add_controller(scroll);
    }
}

/// Something opened in a tab beside the chat (a file's code, the Feedback page), or its tab shown again.
pub fn open_tab(shell: &Rc<Shell>, tab: Tab, make: impl FnOnce() -> gtk::Widget) {
    let chrome = &shell.chrome;
    let key = tab.key.clone();
    let existing = (0..chrome.tab_view.n_pages())
        .map(|i| chrome.tab_view.nth_page(i))
        .find(|page| {
            unsafe {
                page.child()
                    .data::<String>("tab-key")
                    .map(|k| k.as_ref() == &key)
            }
            .unwrap_or(false)
        });
    let page = existing.unwrap_or_else(|| {
        let child = make();
        unsafe { child.set_data("tab-key", key.clone()) };
        chrome.tab_view.append(&child)
    });
    page.set_title(&tab.title);
    page.set_tooltip(&glib::markup_escape_text(&tab.tooltip));
    page.set_icon(Some(&gio::ThemedIcon::from_names(&[tab.icon.as_str(), "text-x-generic-symbolic"])));
    chrome.tabs.borrow_mut().open(tab, None);
    chrome.tab_view.set_selected_page(&page);
    chrome.tab_bar.set_visible(chrome.tabs.borrow().bar_shown());
}

fn close_tab(shell: &Rc<Shell>, key: Option<&str>) -> bool {
    let chrome = &shell.chrome;
    let Some(page) = (match key {
        None => chrome.tab_view.selected_page(),
        Some(key) => (0..chrome.tab_view.n_pages())
            .map(|i| chrome.tab_view.nth_page(i))
            .find(|p| {
                unsafe {
                    p.child()
                        .data::<String>("tab-key")
                        .map(|k| k.as_ref() == key)
                }
                .unwrap_or(false)
            }),
    }) else {
        return false;
    };
    if page.is_pinned() {
        return false;
    }
    chrome.tab_view.close_page(&page);
    true
}

fn go_tab(shell: &Rc<Shell>, back: bool) -> bool {
    let went = {
        let mut tabs = shell.chrome.tabs.borrow_mut();
        if back { tabs.back() } else { tabs.forward() }
    };
    match went {
        Went::Nothing => false,
        Went::Shown(key) => {
            let chrome = &shell.chrome;
            for i in 0..chrome.tab_view.n_pages() {
                let page = chrome.tab_view.nth_page(i);
                let k = unsafe {
                    page.child()
                        .data::<String>("tab-key")
                        .map(|k| k.as_ref().clone())
                }
                .unwrap_or_else(|| client_core::tabs::CHAT.into());
                if k == key {
                    chrome.tab_view.set_selected_page(&page);
                }
            }
            let line = chrome.tabs.borrow().place().and_then(|p| p.line);
            crate::code_view::went(&key, line);
            true
        }
        Went::Reopen(_) => {
            // (its tab closed since: not opened again by this window's pages yet; skipped, as a gone one is)
            shell.chrome.tabs.borrow_mut().gone();
            true
        }
    }
}

/// Meta's set_layout over the window's panes: the chat's pane kept, the others closed; a new pane's made by kind (a
/// terminal or browser pane says it's the host's, its body a status page till the host's page comes).
pub fn set_layout(shell: &Rc<Shell>, spec: &Value) -> Result<Value, String> {
    let before = shell.chrome.tiles.borrow().layout();
    let local = say("senders.local", &[]);
    let mut make = |ask: &client_core::tiles::NewPane| {
        Ok(client_core::tiles::Pane {
            id: String::new(),
            kind: ask.kind,
            title: match ask.kind {
                Kind::Chat => say("sidebar.new_session", &[]),
                Kind::Terminal => "Terminal".into(),
                Kind::Browser => say("bot_browser.title", &[]),
            },
            host: ask.host.clone().unwrap_or_else(|| local.clone()),
            chat: None,
        })
    };
    shell
        .chrome
        .tiles
        .borrow_mut()
        .set_layout(spec, &mut make)?;
    draw_tiles(shell);
    Ok(before)
}

/// The panes drawn as the layout has them: splits of any depth, each pane's bar while there's more than one, the one
/// with the keys outlined.
pub fn draw_tiles(shell: &Rc<Shell>) {
    let chrome = &shell.chrome;
    let tiles = chrome.tiles.borrow();
    let Some(chat_pane) = chrome.tab_view.parent() else {
        return;
    };
    // (out of whatever it was in, so it can go where the layout puts it)
    if let Some(parent) = chat_pane.parent() {
        if let Some(paned) = parent.downcast_ref::<gtk::Paned>() {
            if paned.start_child().as_ref() == Some(&chat_pane) {
                paned.set_start_child(None::<&gtk::Widget>);
            } else {
                paned.set_end_child(None::<&gtk::Widget>);
            }
        } else if let Some(b) = parent.downcast_ref::<gtk::Box>() {
            b.remove(&chat_pane);
        } else if let Some(frame) = parent.downcast_ref::<gtk::Frame>() {
            frame.set_child(None::<&gtk::Widget>);
        }
    }
    while let Some(child) = chrome.tiles_box.first_child() {
        chrome.tiles_box.remove(&child);
    }
    let edges = tiles.edges();
    let build_pane = |id: &str| -> gtk::Widget {
        let pane = &tiles.panes[id];
        let body: gtk::Widget = if pane.kind == Kind::Chat
            && tiles.keyed_chat().is_some_and(|k| k.id == id)
            || pane.kind == Kind::Chat && !tiles.tiled()
        {
            chat_pane.clone()
        } else {
            adw::StatusPage::builder()
                .icon_name(pane.kind.icon())
                .title(pane.title.as_str())
                .description(pane.host.as_str())
                .build()
                .upcast()
        };
        if !tiles.tiled() {
            return body;
        }
        let tile = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["tile"])
            .build();
        if tiles.current == id {
            tile.add_css_class("tile-current");
        }
        let head = gtk::Box::builder()
            .spacing(7)
            .css_classes(["tile-head"])
            .build();
        head.append(&gtk::Image::from_icon_name(pane.kind.icon()));
        head.append(
            &gtk::Label::builder()
                .label(&pane.title)
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::End)
                .css_classes(["tile-title"])
                .build(),
        );
        head.append(
            &gtk::Label::builder()
                .label(&pane.host)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .css_classes(["dim-label"])
                .build(),
        );
        if tiles.closable(id) {
            let x = gtk::Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text(say("tiles.close", &[]))
                .css_classes(["flat", "tile-close"])
                .build();
            let weak = Rc::downgrade(shell);
            let pid = id.to_owned();
            x.connect_clicked(move |_| {
                if let Some(shell) = weak.upgrade() {
                    shell.chrome.tiles.borrow_mut().close(&pid);
                    draw_tiles(&shell);
                }
            });
            head.append(&x);
        }
        tile.append(&head);
        tile.append(&body);
        let edge = edges.iter().find(|e| e.pane == id);
        if edge.is_some_and(|e| !e.left) {
            tile.set_margin_start(0);
        }
        let click = gtk::GestureClick::builder()
            .button(0)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let weak = Rc::downgrade(shell);
        let pid = id.to_owned();
        click.connect_pressed(move |_, _, _, _| {
            if let Some(shell) = weak.upgrade() {
                let changed = shell.chrome.tiles.borrow_mut().focus(&pid);
                if changed {
                    glib::idle_add_local_once(move || draw_tiles(&shell));
                }
            }
        });
        tile.add_controller(click);
        tile.upcast()
    };
    fn build(node: &client_core::tiles::Node, pane: &dyn Fn(&str) -> gtk::Widget) -> gtk::Widget {
        match node {
            client_core::tiles::Node::Pane(id) => pane(id),
            client_core::tiles::Node::Split {
                axis,
                children,
                sizes,
            } => {
                let orientation = match axis {
                    client_core::tiles::Axis::Row => gtk::Orientation::Horizontal,
                    client_core::tiles::Axis::Column => gtk::Orientation::Vertical,
                };
                // (a chain of two-way splits, each its share of what's left)
                let total: f64 = sizes.iter().sum();
                let mut built: Option<gtk::Widget> = None;
                let mut left = 0.0;
                for (i, child) in children.iter().enumerate().rev() {
                    let widget = build(child, pane);
                    left += sizes[i];
                    built = Some(match built {
                        None => widget,
                        Some(rest) => {
                            let paned = gtk::Paned::builder()
                                .orientation(orientation)
                                .start_child(&widget)
                                .end_child(&rest)
                                .wide_handle(false)
                                .css_classes(["main-split"])
                                .build();
                            let share = sizes[i] / left;
                            let p = paned.clone();
                            paned.connect_map(move |_| {
                                let size = if orientation == gtk::Orientation::Horizontal {
                                    p.width()
                                } else {
                                    p.height()
                                };
                                p.set_position((f64::from(size) * share) as i32);
                            });
                            paned.upcast()
                        }
                    });
                }
                let _ = total;
                built.unwrap_or_else(|| gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast())
            }
        }
    }
    let root = build(&tiles.root, &build_pane);
    chrome.tiles_box.append(&root);
    // (only the chat with the keys drives the title, the side panel and the focus: #917)
    if let Some(keyed) = tiles.keyed_chat()
        && keyed.chat.is_some()
        && keyed.chat != shell.view.borrow().selected_chat
        && let Some(item) = keyed.chat.clone()
    {
        let shell = Rc::clone(shell);
        glib::idle_add_local_once(move || shell.open(item));
    }
}

// ---- notifications

fn refresh_notifications(shell: &Rc<Shell>) {
    let (listings, fronts, ids): (
        Vec<(String, Vec<client_core::wire::types::Session>)>,
        BTreeSet<(String, String)>,
        std::collections::HashMap<String, String>,
    ) = shell.network.read(|app| {
        let mut listings = Vec::new();
        let mut fronts = BTreeSet::new();
        let mut ids = std::collections::HashMap::new();
        for r in app.hosts.remotes.values() {
            listings.push((r.key.clone(), r.chats.clone()));
            if let Some(info) = &r.info {
                ids.insert(r.key.clone(), info.id.clone());
                for front in info.front.iter().flatten() {
                    fronts.insert((front.host.clone(), front.session.clone()));
                }
            }
        }
        (listings, fronts, ids)
    });
    let key: Vec<_> = listings
        .iter()
        .map(|(h, c)| {
            (
                h,
                c.iter()
                    .map(|c| {
                        (
                            &c.id,
                            c.state,
                            c.ended.as_ref().map(|e| format!("{e:?}")),
                            c.seen.as_ref().map(|e| format!("{e:?}")),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    if !shell.changed("chrome-notify", format!("{key:?}")) {
        return;
    }
    let here = (shell.window.is_active()
        && shell.chrome.tabs.borrow().selected == client_core::tabs::CHAT)
        .then(|| shell.view.borrow().selected_chat.clone())
        .flatten();
    let looking = Looking {
        here,
        fronts,
        on: shell
            .settings()
            .current()
            .0
            .get("notifications")
            .and_then(Value::as_bool)
            != Some(false),
    };
    let mut tells = Vec::new();
    for (host, chats) in &listings {
        tells.extend(shell.chrome.notes.borrow_mut().listed(host, chats));
    }
    for tell in tells {
        match tell {
            Tell::Post {
                item,
                happened,
                title,
            } => {
                let host_id = ids.get(&item.host).cloned().unwrap_or_default();
                if !notify::should_post(&looking, &item, &host_id) {
                    continue;
                }
                post_notification(shell, item, title.clone(), happened.body(&title));
            }
            Tell::Withdraw(key) => {
                if let Some(id) = shell.chrome.notified.borrow_mut().remove(&key) {
                    std::thread::spawn(move || notify::withdraw(id));
                }
            }
        }
    }
}

fn post_notification(shell: &Rc<Shell>, item: HostItem, title: String, body: String) {
    let key = notify::key(&item);
    let bot = shell.network.read(|app| {
        app.session(&item)
            .is_some_and(|c| c.bot.as_ref().is_some_and(Option::is_some))
    });
    let client = bot.then(|| shell.network.client(&item.host)).flatten();
    let logo =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/icons/apps/baude.svg");
    let session = item.id.clone();
    let task = tokio::spawn(async move {
        // (a Bot's picture, round, beside it: #449)
        let mut icon = Some(logo);
        if let Some(client) = client
            && let Ok(reply) =
                appwide::ask(&client, json!({"op": "bot_picture", "session": session})).await
            && let Some(data) = reply["picture"].as_str()
        {
            use base64::Engine;
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data)
                && let Some(png) = notify::bot_picture(&bytes, None)
            {
                let path = std::env::temp_dir().join(format!("baude-bot-{session}.png"));
                if std::fs::write(&path, png).is_ok() {
                    icon = Some(path);
                }
            }
        }
        tokio::task::spawn_blocking(move || notify::post(&key, &title, &body, icon.as_deref()))
            .await
            .unwrap_or(Ok(None))
    });
    let weak = Rc::downgrade(shell);
    let key = notify::key(&item);
    glib::spawn_future_local(async move {
        if let Ok(Ok(id)) = task.await
            && let Some(shell) = weak.upgrade()
        {
            shell.chrome.notified.borrow_mut().insert(key, id);
        }
    });
}

// ---- the look: the GTK theme's, a compositor's flat popovers

fn install_look(shell: &Rc<Shell>) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let mut css = String::new();
    if let Some((name, dark)) = appwide::gtk_theme() {
        // (its title bar, title colour and corners kept, no box drawn round every widget, Adwaita's colour names
        // its own, views and dialogs opaque with edges, light or dark as it is: #199, #216, #225, #274, #285)
        shell.window.add_css_class("gtk-theme");
        if let Some(path) = appwide::gtk_theme_css(&name, dark)
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            let colors = appwide::theme_colors(&text);
            css.push_str(&appwide::adw_mapping_css(&colors));
            if let Some(bg) = colors.get("theme_bg_color") {
                adw::StyleManager::default().set_color_scheme(if appwide::is_dark(*bg) {
                    adw::ColorScheme::ForceDark
                } else {
                    adw::ColorScheme::ForceLight
                });
            }
        }
        css.push_str(
            ".gtk-theme .baude-inside, .gtk-theme .view, .gtk-theme dialog, .gtk-theme .dialog-contents { \
             background-color: @view_bg_color; } \
             .gtk-theme .baude-inside { border: 1px solid alpha(currentColor, 0.15); } \
             .gtk-theme headerbar { margin-top: 0; } \
             .gtk-theme .baude-frame { background-color: @window_bg_color; } \
             .gtk-theme .files-tree, .gtk-theme .side-panel { background-color: transparent; }",
        );
    }
    if appwide::flat_popovers(
        appwide::x11(),
        appwide::process_names().iter().map(String::as_str),
    ) {
        // (the compositor draws the shadow: #181)
        css.push_str(
            "popover > contents, popover.menu > contents { box-shadow: none; border-radius: 0; \
             border: 1px solid alpha(currentColor, 0.2); } popover > arrow { box-shadow: none; }",
        );
    }
    css.push_str(
        ".tile-current { outline: 2px solid @accent_color; outline-offset: -2px; } \
         .tile-head { padding: 4px 8px; } .find-count { min-width: 6em; } \
         .host-state { background: none; } .chosen { background-color: alpha(@accent_bg_color, 0.25); } \
         .cut { opacity: 0.55; } .group-by-heading { font-size: smaller; font-weight: bold; }",
    );
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&css);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
    );
    // the theme's light or dark followed while it's open, let go of as the window closes (#425)
    let manager = adw::StyleManager::default();
    let weak = Rc::downgrade(shell);
    let id = manager.connect_dark_notify(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.redraw_all();
        }
    });
    shell
        .chrome
        .handlers
        .borrow_mut()
        .push((manager.upcast(), id));
}

/// Every label under widget selectable, with no select-all on focus (#762): status pages, banners, alerts.
pub fn selectable_text(widget: &gtk::Widget) {
    fn walk(widget: &gtk::Widget) {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            label.set_selectable(true);
            label.set_focusable(false);
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            walk(&c);
            child = c.next_sibling();
        }
    }
    walk(widget);
    let weak = widget.downgrade();
    widget.connect_map(move |_| {
        if let Some(widget) = weak.upgrade() {
            walk(&widget);
        }
    });
}

// ---- scenes (tests/rust_shots_chrome.py): put in a state once settled, then BAUDE_READY_FILE written

fn scene(shell: &Rc<Shell>, name: String) {
    let weak = Rc::downgrade(shell);
    let start = std::time::Instant::now();
    let mut quiet_since = std::time::Instant::now();
    let mut last = 0u64;
    let mut done_at: Option<std::time::Instant> = None;
    glib::timeout_add_local(Duration::from_millis(200), move || {
        let Some(shell) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let revision = *shell.network.changes().borrow();
        if revision != last {
            last = revision;
            quiet_since = std::time::Instant::now();
        }
        if let Some(at) = done_at {
            if at.elapsed() > Duration::from_millis(1500) {
                if let Some(ready) = std::env::var_os("BAUDE_READY_FILE") {
                    let _ = std::fs::write(ready, b"");
                }
                return glib::ControlFlow::Break;
            }
            return glib::ControlFlow::Continue;
        }
        let settled = shell.window.is_mapped()
            && quiet_since.elapsed() > Duration::from_millis(1500)
            && revision > 0;
        if !(settled && start.elapsed() > Duration::from_secs(6))
            && start.elapsed() < Duration::from_secs(30)
        {
            return glib::ControlFlow::Continue;
        }
        match name.as_str() {
            "find" => {
                shell.chrome.find.open(shell.window.upcast_ref());
                shell.chrome.find.entry.set_text("the");
            }
            "menu" | "rename" | "trash" => crate::chrome_menus::scene(&shell, &name),
            "groups" => shell.sidebar.groups_menu().popup(),
            "zoom" => {
                // (from the default: the zoom's kept in settings, so a run before this one's would add to it; the Python
                // scene sets 1.2)
                shell.chrome.zoom.borrow_mut().key(Shortcut::ZoomReset);
                for _ in 0..2 {
                    shell.chrome.zoom.borrow_mut().key(Shortcut::ZoomIn);
                }
                zoom_changed(&shell);
            }
            "tiles" => {
                let spec = json!({"row": [shell.chrome.tiles.borrow().layout(), {"kind": "chat"}]});
                if let Err(error) = set_layout(&shell, &spec) {
                    eprintln!("scene tiles: {error}");
                }
            }
            other => shell.composer_scene(other),
        }
        done_at = Some(std::time::Instant::now());
        glib::ControlFlow::Continue
    });
}
