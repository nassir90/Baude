//! Signal in the gtk-rs window (windowsignal.WindowSignal, sidepanel.SignalPage, refpopovers): the side panel's Signal
//! page (the chat's names by kind, a name's card), the header's Signal button and its two switches, the links in
//! replies (chat.rs asks linked, link_tags, activate and hover), and their popovers. What's found and what a click
//! does is client_core::side_panel::signal's.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    side_panel::{
        Page,
        signal::{
            self as core, Mention, Signal,
            links::{self, Look},
            page::{self, Click},
        },
    },
    state::HostItem,
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use super::PanelPage;
use crate::app::Shell;

/// What Signal's links in replies are drawn in (Baude's window, Record's: B-48): the replies drawn again as names are
/// known, a toast, its host's client (what it asks: running databases, the name catalogue), and where a click goes
/// (Git, a name's card). Baude's window has its header button and side panel page too; another has none.
pub trait SignalHost {
    /// Which window's Signal it is (each its own).
    fn key(&self) -> usize;
    /// The client of the host by key (the chat's).
    fn client(&self, host: &str) -> Option<client_core::connection::Client>;
    /// A toast; show: with Show (the Signal page) where there's one.
    fn toast(&self, text: &str, show: bool);
    /// The replies drawn again (their names linked as known now).
    fn relink(&self);
    /// The Git page at a commit or branch.
    fn show_git(&self, rev: Option<String>, sha: Option<String>, folder: Option<String>);
    /// A commit's or branch's Git row lit (or none) as the pointer's on its link.
    fn git_hover(&self, _lit: Option<client_core::side_panel::git::GitRef>) {}
    /// A name's card (the Signal page's); where there's none, nothing.
    fn show_card(&self, _surface: &str) {}
    /// Whether a name's popover has To notes (Record's: B-100), which writes it into the window's notes (to_notes).
    fn has_notes(&self) -> bool {
        false
    }
    fn to_notes(&self, _surface: &str) {}
    /// What Signal says changed: the header's button and the Signal page, where there are any.
    fn changed(&self) {}
    /// Each change watched, after it's drawn: what the window's scenes ask, tried again.
    fn tick(&self) {}
    /// A Kubernetes object opened in the view, or a database's diagram (false: not done here).
    fn open_kubernetes(&self, _context: &str, _namespace: Option<&str>, _kind: Option<&str>, _name: Option<&str>) -> bool {
        false
    }
    fn open_database(&self, _container: &str, _database: &str, _schema: &str, _table: Option<&str>, _column: Option<&str>) -> bool {
        false
    }
}

/// Baude's window as Signal's host: its toasts (Show: the side panel's Signal page), the chat's replies, its Git and
/// Signal pages, its header button.
struct ShellSignal(Weak<Shell>);

impl SignalHost for ShellSignal {
    fn key(&self) -> usize {
        self.0.as_ptr() as usize
    }
    fn client(&self, host: &str) -> Option<client_core::connection::Client> {
        self.0.upgrade()?.network.client(host)
    }
    fn toast(&self, text: &str, show: bool) {
        if let Some(shell) = self.0.upgrade() {
            toast(&shell, text, show);
        }
    }
    fn relink(&self) {
        if let Some(shell) = self.0.upgrade() {
            shell.relink();
        }
    }
    fn show_git(&self, rev: Option<String>, sha: Option<String>, folder: Option<String>) {
        if let Some(shell) = self.0.upgrade() {
            show_git(&shell, rev, sha, folder);
        }
    }
    fn git_hover(&self, lit: Option<client_core::side_panel::git::GitRef>) {
        if let Some(shell) = self.0.upgrade() {
            shell.panel.pages.git.hover(lit);
        }
    }
    fn show_card(&self, surface: &str) {
        if let Some(shell) = self.0.upgrade() {
            show_ref(&shell, surface);
        }
    }
    fn changed(&self) {
        if let Some(shell) = self.0.upgrade() {
            sync_header(&shell);
            shell.panel.pages.signal.changed(&shell);
        }
    }
    fn tick(&self) {
        if let Some(shell) = self.0.upgrade() {
            window(&shell);
        }
    }
    fn open_kubernetes(&self, context: &str, namespace: Option<&str>, kind: Option<&str>, name: Option<&str>) -> bool {
        self.0.upgrade().is_some_and(|shell| super::views::open_kubernetes(&shell, context, namespace, kind, name))
    }
    fn open_database(&self, container: &str, database: &str, schema: &str, table: Option<&str>, column: Option<&str>) -> bool {
        self.0.upgrade().is_some_and(|shell| super::views::open_database(&shell, container, database, schema, table, column))
    }
}

/// Baude's window as Signal's host.
fn host_of(shell: &Rc<Shell>) -> Rc<dyn SignalHost> {
    Rc::new(ShellSignal(Rc::downgrade(shell)))
}

// ------------------------------------------------------------------------------------------- the window's Signal --

#[derive(Default)]
struct Win {
    /// The window it's drawn in (Baude's, Record's).
    host: Option<Rc<dyn SignalHost>>,
    /// The chat shown (its key), its folder, its id on its host, and its two switches.
    chat: Option<HostItem>,
    cwd: String,
    on: bool,
    links: bool,
    signal: Option<Arc<Signal>>,
    /// The Signal whose changes are watched.
    watched: Option<usize>,
    /// The replies queued already (their hashes), this chat's.
    queued: BTreeSet<String>,
    /// Where the pointer last was over a reply's label, and the link under it.
    pointer: (f64, f64),
    hovered: Option<String>,
    /// The popover open now.
    popover: Option<gtk::Popover>,
    /// The chat's replies as they're drawn, in order (the reader's).
    replies: Vec<String>,
    /// The reply the link clicked last is in (its hash).
    message: Option<String>,
    /// The chat's history's length as Signal last followed it.
    blocks_seen: usize,
}

thread_local! {
    /// Each window's Signal, by its shell (a window of its own each: Baude's ⌘N).
    static WIN: RefCell<std::collections::HashMap<usize, Win>> = RefCell::default();
    /// The window whose Signal's being worked on now (its redraw), over the one being used.
    static CURRENT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

fn key_of(shell: &Rc<Shell>) -> usize {
    Rc::as_ptr(shell) as usize
}

thread_local! {
    /// Another app's window (Record's), where there's no Baude window: whose Signal's meant then.
    static ELSEWHERE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// The window's whose Signal's meant: the one being redrawn, else the one being used.
fn key_now() -> usize {
    CURRENT
        .get()
        .or_else(|| crate::app::active_shell().map(|s| key_of(&s)))
        .or_else(|| ELSEWHERE.get())
        .unwrap_or(0)
}

/// A window closed: its Signal let go (its watcher stops at its next change).
pub fn forget(shell: &Rc<Shell>) {
    let key = key_of(shell);
    WIN.with(|w| w.borrow_mut().remove(&key));
}

/// shell's window's Signal, whichever window's in use.
fn with_of<R>(key: usize, f: impl FnOnce(&mut Win) -> R) -> R {
    let _here = Working::on_key(key);
    with(f)
}

fn with<R>(f: impl FnOnce(&mut Win) -> R) -> R {
    let key = key_now();
    WIN.with(|w| f(w.borrow_mut().entry(key).or_default()))
}

/// While it's alive, Signal's the window's of shell (its redraw), then back.
struct Working(Option<usize>);

impl Working {
    fn on(shell: &Rc<Shell>) -> Self {
        Self::on_key(key_of(shell))
    }
    fn on_key(key: usize) -> Self {
        Self(CURRENT.replace(Some(key)))
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

fn host() -> Option<Rc<dyn SignalHost>> {
    with(|w| w.host.clone())
}

fn signal() -> Option<Arc<Signal>> {
    with(|w| w.signal.clone())
}

/// The chat shown, as Signal keeps its switches and names: its id on its host.
fn chat_id() -> String {
    with(|w| w.chat.as_ref().map(|c| c.id.clone()).unwrap_or_default())
}

/// The window's Signal as the chat shown says (apply_chat_signal): called as the window's drawn again; does
/// something only when the chat or its folder changed.
pub fn window(shell: &Rc<Shell>) {
    let _here = Working::on(shell);
    let item = shell.view.borrow().selected_chat.clone();
    let cwd = shell
        .current_chat()
        .and_then(|c| c.cwd.clone().flatten())
        .unwrap_or_else(|| shell.cwd.borrow().to_string_lossy().into_owned());
    let changed = with(|w| {
        if w.host.is_none() {
            w.host = Some(host_of(shell));
        }
        let changed = w.chat != item || w.cwd != cwd;
        if changed {
            w.chat = item.clone();
            w.cwd = cwd.clone();
            w.queued.clear();
            w.replies.clear();
            let (on, links) = core::chat_switches(item.as_ref().map(|i| i.id.as_str()));
            w.on = on;
            w.links = links;
        }
        changed
    });
    if changed {
        set_signal(shell, None, None, false);
    }
    // (the chat in order, your messages and its calls too: the reader reads it; the tool cards count its calls)
    let n = shell.chat_len();
    if let Some(signal) = signal()
        && with(|w| std::mem::replace(&mut w.blocks_seen, n) != n)
    {
        signal.follow_chat(&chat_events(&shell.chat_blocks()));
    }
    // (the scenes' asks: signal-on and signal-links:off set the chat's switches; signal-stale:NAME marks a name
    // stale once it's found, as the Python scene's mark_stale)
    for ask in shell.scene.clone() {
        if !with(|w| w.queued.insert(format!("\u{1}{ask}"))) {
            continue;
        }
        match ask.as_str() {
            "signal-on" => set_signal(shell, Some(true), None, false),
            "signal-reader:off" => core::set_option("reader", false),
            "signal-reader:on" => core::set_option("reader", true),
            "signal-lsp:on" => core::set_option("lsp", true),
            "signal-links:off" => set_signal(shell, None, Some(false), false),
            "signal-menu" => {
                let btn = shell.signal_btn.clone();
                glib::timeout_add_local_once(Duration::from_millis(400), move || btn.popup());
            }
            _ => {
                if let Some(name) = ask.strip_prefix("signal-hover:") {
                    // (the pointer on a name's link: its Git row lit, its database looked for: again till it's found)
                    with(|w| w.queued.remove(&format!("\u{1}{ask}")));
                    if let Some(sig) = signal()
                        && sig.with(|s| s.refs.get(name).is_some_and(|r| r.found()))
                    {
                        with(|w| w.hovered = None);
                        hover(Some(links::href(name, "")));
                    }
                } else if let Some(name) = ask.strip_prefix("signal-git:") {
                    // (a click on a commit's or branch's link, once it's found: the Git page at it)
                    let found = signal().and_then(|sig| match page::click(&sig, name) {
                        Click::Git { rev, sha, folder } => Some((rev, sha, folder)),
                        _ => None,
                    });
                    match found {
                        Some((rev, sha, folder)) => show_git(shell, rev, sha, folder),
                        None => {
                            with(|w| w.queued.remove(&format!("\u{1}{ask}")));
                        }
                    }
                } else if let Some(name) = ask.strip_prefix("signal-pop:") {
                    // (open till the shot: a reply drawn again takes its popover with it, so it's opened again)
                    with(|w| w.queued.remove(&format!("\u{1}{ask}")));
                    if with(|w| w.popover.as_ref().is_none_or(|p| !p.is_visible())) {
                        scene_popover(shell, name);
                    }
                } else if let Some(name) = ask.strip_prefix("signal-stale:") {
                    let found = signal()
                        .is_some_and(|s| s.with(|st| st.refs.get(name).is_some_and(|r| r.found())));
                    if found {
                        signal().unwrap().mark_stale(name);
                    } else {
                        with(|w| w.queued.remove(&format!("\u{1}{ask}")));
                    }
                }
            }
        }
    }
}

/// Another app's window's Signal (Record's reader: B-48): host's, for the chat read (its id on the host by key) in
/// its folder; made again only as the chat or its folder changes, its switches the chat's as Baude keeps them.
pub fn attach(host: Rc<dyn SignalHost>, chat: Option<HostItem>, cwd: &str) {
    let key = host.key();
    ELSEWHERE.set(Some(key));
    let _here = Working::on_key(key);
    let changed = with(|w| {
        w.host = Some(Rc::clone(&host));
        let changed = w.chat != chat || w.cwd != cwd;
        if changed {
            w.chat = chat.clone();
            w.cwd = cwd.to_owned();
            w.queued.clear();
            w.replies.clear();
            let (on, links) = core::chat_switches(chat.as_ref().map(|i| i.id.as_str()));
            w.on = on;
            w.links = links;
        }
        changed
    });
    if changed {
        set_signal_in(&host, None, None, false);
    }
}

/// The chat's two switches in host's window (None: as they are), kept for the chat as Baude keeps them.
pub fn switches(host: &Rc<dyn SignalHost>, on: Option<bool>, links: Option<bool>) {
    set_signal_in(host, on, links, true);
}

/// Whether Signal's still settling what the scenes asked (a shot waits): looking names up, or a card or popover
/// asked for not open yet.
pub fn settling(shell: &Rc<Shell>) -> bool {
    window(shell); // (what's asked tried again as the shot waits: nothing else asks once all's quiet)
    let Some(signal) = signal() else { return false };
    let pending = shell.scene.iter().any(|a| {
        if a.starts_with("signal-pop:") {
            return with(|w| w.popover.as_ref().is_none_or(|p| !p.is_visible()));
        }
        (a.starts_with("signal-stale:") || a == "signal-menu")
            && !with(|w| w.queued.contains(&format!("\u{1}{a}")))
    });
    let card = shell
        .scene
        .iter()
        .filter_map(|a| a.strip_prefix("signal-card:"))
        .any(|n| !shell.panel.pages.signal.showing(n));
    // (ready, then drawn: what just opened laid out and shown before the shot)
    thread_local! {
        static READY_AT: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    }
    if signal.busy() || pending || card {
        READY_AT.set(None);
        return true;
    }
    let at = READY_AT.get().unwrap_or_else(std::time::Instant::now);
    READY_AT.set(Some(at));
    at.elapsed() < Duration::from_millis(800)
}

/// A name's link's popover opened, as a click on it would (the scenes' signal-pop): false till its link's drawn.
fn scene_popover(shell: &Rc<Shell>, name: &str) -> bool {
    let Some(signal) = signal() else { return false };
    if signal.busy() || !signal.with(|s| s.refs.get(name).is_some_and(|r| r.status != "pending")) {
        return false;
    }
    let want = format!(
        "{}{}",
        links::SCHEME,
        links::href(name, "")
            .trim_start_matches(links::SCHEME)
            .trim_end_matches('#')
    );
    let mut stack = vec![shell.chat().transcript.list.clone().upcast::<gtk::Widget>()];
    while let Some(w) = stack.pop() {
        if let Some(label) = w.downcast_ref::<gtk::Label>()
            && label.label().contains(&want)
            && label.is_mapped()
        {
            let text = label.text().to_string();
            let Some(at) = text.find(name) else {
                return false;
            };
            let pos = label.layout().index_to_pos((at + name.len() / 2) as i32);
            let (ox, oy) = label.layout_offsets();
            let x = ox as f64 + pos.x() as f64 / gtk::pango::SCALE as f64;
            let y = oy as f64 + (pos.y() + pos.height()) as f64 / gtk::pango::SCALE as f64;
            with(|w| w.pointer = (x, y));
            open_ref(&host_of(shell), &signal, name, label);
            return with(|w| w.popover.is_some());
        }
        // (the reply's labels in reading order: its first link to the name)
        let mut children = Vec::new();
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            children.push(c);
        }
        stack.extend(children.into_iter().rev());
    }
    false
}

/// This chat's two switches (None: as they are), saved for the chat if save (set_signal): Signal made for its folder
/// if either's on (on alone: it looks names up; links alone: what's known is drawn), started or stopped, the replies
/// drawn again.
pub fn set_signal(shell: &Rc<Shell>, on: Option<bool>, links: Option<bool>, save: bool) {
    let _here = Working::on(shell);
    set_signal_in(&host_of(shell), on, links, save);
}

/// set_signal in host's window (Baude's, Record's).
fn set_signal_in(host: &Rc<dyn SignalHost>, on: Option<bool>, links: Option<bool>, save: bool) {
    let _here = Working::on_key(host.key());
    let (was_on, chat, cwd) = with(|w| {
        (
            w.on && w.signal.as_ref().is_some_and(|s| !s.halted()),
            w.chat.clone(),
            w.cwd.clone(),
        )
    });
    let (on, links) = with(|w| {
        if let Some(on) = on {
            w.on = on;
        }
        if let Some(links) = links {
            w.links = links;
        }
        (w.on, w.links)
    });
    if save && let Some(chat) = &chat {
        core::keep_chat_switches(&chat.id, on, links);
    }
    let keep = !cwd.is_empty() && (on || links);
    let signal = keep.then(|| Signal::for_folder(&cwd, !on));
    // (what it asks the chat's host: the running databases, the name catalogue)
    if let (Some(s), Some(chat)) = (&signal, &chat)
        && let (Some(client), Ok(runtime)) = (
            host.client(&chat.host),
            tokio::runtime::Handle::try_current(),
        )
    {
        s.set_host(Some(core::live::Host { client, runtime }));
    }
    let mut stopped = Vec::new();
    if let Some(s) = &signal {
        if on {
            s.start();
        } else if !s.halted() {
            stopped = s.stop();
        }
    }
    let old = with(|w| {
        w.queued.retain(|q| q.starts_with('\u{1}')); // (the replies queued again, as they're drawn: set_signal)
        w.blocks_seen = usize::MAX;
        std::mem::replace(&mut w.signal, signal.clone())
    });
    if let Some(old) = old
        && signal.as_ref().is_none_or(|s| !Arc::ptr_eq(s, &old))
        && !old.halted()
    {
        stopped = old.stop();
    }
    if save {
        if on && !was_on {
            host.toast(&core::switched_toast(true, links, &[]), true);
        } else if !on && was_on {
            host.toast(&core::switched_toast(false, links, &stopped), false);
        }
    }
    if let Some(s) = &signal {
        watch(host, s);
    }
    host.changed();
    host.relink();
}

/// Each change Signal says drawn: the replies linked again, the page and the header button (once a frame or so).
fn watch(host: &Rc<dyn SignalHost>, signal: &Arc<Signal>) {
    let id = Arc::as_ptr(signal) as usize;
    if with(|w| w.watched == Some(id)) {
        return;
    }
    with(|w| w.watched = Some(id));
    let mut changes = signal.subscribe();
    let (host, key) = (Rc::clone(host), host.key());
    glib::spawn_future_local(async move {
        let mut seen_names = 0usize;
        while changes.changed().await.is_ok() {
            // (its own window's Signal looked at: never held over an await, where another window's code runs; a
            // window gone, or another Signal made since: stopped)
            // (looked at without making it again: a window forgotten leaves nothing behind)
            if WIN.with(|w| w.borrow().get(&key).is_none_or(|w| w.watched != Some(id))) {
                break;
            }
            glib::timeout_future(Duration::from_millis(120)).await;
            let _ = changes.borrow_and_update();
            // (each pass is its own window's Signal's, whichever window's in use)
            let _here = Working::on_key(key);
            let Some(signal) = with(|w| w.signal.clone()) else {
                continue;
            };
            // (the replies drawn again only when what's known of the names changed: not for each status line)
            let names = signal.with(|s| {
                let mut h = 0usize;
                for (k, r) in &s.refs {
                    h = h
                        .wrapping_mul(31)
                        .wrapping_add(k.len() + r.status.len() * 7 + r.locations.len());
                }
                h
            });
            if names != seen_names {
                seen_names = names;
                if with(|w| w.links) {
                    host.relink();
                }
            }
            host.changed();
            refresh_popover();
            host.tick();
        }
    });
}

fn toast(shell: &Rc<Shell>, text: &str, show: bool) {
    let t = adw::Toast::builder()
        .title(glib::markup_escape_text(text))
        .timeout(4)
        .build();
    if show {
        t.set_button_label(Some(&say("common.show", &[])));
        let weak = Rc::downgrade(shell);
        t.connect_button_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                open_page(&shell);
            }
        });
    }
    shell.toasts.add_toast(t);
}

/// The side panel open on the Signal page.
pub fn open_page(shell: &Rc<Shell>) {
    shell.panel.show(Page::Signal);
    if let Some(frame) = shell.panel.frame.get() {
        frame.slide.set_shown(true);
    }
}

// ---------------------------------------------------------------------------------------------- the header --

/// The header's Signal button: its popover of this chat's two switches (signal_menu), its look and tooltip.
pub fn header(shell: &Rc<Shell>) {
    let pop = gtk::Popover::new();
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(8)
        .margin_bottom(6)
        .margin_start(10)
        .margin_end(10)
        .width_request(310)
        .build();
    let row = |title: &str, detail: &str| {
        let line = gtk::Box::builder().spacing(12).tooltip_text(detail).build();
        let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
        line.append(
            &gtk::Label::builder()
                .label(title)
                .xalign(0.)
                .hexpand(true)
                .build(),
        );
        line.append(&switch);
        column.append(&line);
        switch
    };
    let show = row(
        &say("signal_menu.show_links", &[]),
        &say("signal_menu.show_links_detail", &[]),
    );
    let run = row(
        &say("signal_menu.activate", &[]),
        &say("signal_menu.activate_detail", &[]),
    );
    SWITCHES.with(|sw| *sw.borrow_mut() = Some((show.clone(), run.clone())));
    pop.set_child(Some(&column));
    shell.signal_btn.set_popover(Some(&pop));
    shell.signal_btn.set_sensitive(true);
    for (switch, which) in [(show, 0), (run, 1)] {
        let weak = Rc::downgrade(shell);
        switch.connect_state_set(move |_, on| {
            if let Some(shell) = weak.upgrade()
                && !SYNCING.get()
            {
                if which == 0 {
                    set_signal(&shell, None, Some(on), true);
                } else {
                    set_signal(&shell, Some(on), None, true);
                }
            }
            glib::Propagation::Proceed
        });
    }
}

thread_local! {
    static SYNCING: Cell<bool> = const { Cell::new(false) };
    /// The header popover's two switches: Show links, Activate Signal.
    static SWITCHES: RefCell<Option<(gtk::Switch, gtk::Switch)>> = const { RefCell::new(None) };
}

fn sync_header(shell: &Rc<Shell>) {
    let (on, links, signal) = with(|w| (w.on, w.links, w.signal.clone()));
    let (tip, css) = core::button_state(signal.as_deref(), on, links);
    let btn = &shell.signal_btn;
    btn.set_tooltip_text(Some(&tip));
    for class in ["ref-on", "ref-links", "ref-working"] {
        if css.contains(&class) {
            btn.add_css_class(class);
        } else {
            btn.remove_css_class(class);
        }
    }
    if let Some((show, run)) = SWITCHES.with(|sw| sw.borrow().clone()) {
        SYNCING.set(true);
        show.set_active(links);
        run.set_active(on);
        SYNCING.set(false);
    }
    shell.panel.pages.signal.sync_master(on);
}

// ----------------------------------------------------------------------------------------- links in replies --

/// The chat's history as Signal's reader reads it (signal_reader_events).
pub fn chat_events(blocks: &[client_core::history::ChatBlock]) -> Vec<core::reader::Event> {
    use client_core::history::ChatBlock;
    use core::reader::Event;
    let mut out = Vec::new();
    for b in blocks {
        match b {
            ChatBlock::User(t) | ChatBlock::StartPrompt(t) => out.push(Event::You(t.clone())),
            // (pictures sent: nothing Signal reads)
            ChatBlock::Pictures(_) => {}
            ChatBlock::Reply(t) => out.push(Event::Reply(t.clone())),
            ChatBlock::Tool(call) => {
                out.push(Event::Call {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    input: call.input.clone(),
                });
                if let Some(o) = &call.output {
                    out.push(Event::Result {
                        id: call.id.clone(),
                        text: o.clone(),
                    });
                }
            }
            ChatBlock::Thinking(_) | ChatBlock::Compaction(_) | ChatBlock::TaskNote(_) | ChatBlock::Note(_) | ChatBlock::Fold { .. } | ChatBlock::Tools(_) | ChatBlock::Interrupted | ChatBlock::ApiError(_) | ChatBlock::InboxReply(_) => {}
        }
    }
    out
}

/// A reply as it's drawn (chat.rs): queued for Signal (once), and, with links shown, its names made links.
pub fn linked(text: &str) -> String {
    let Some(signal) = signal() else {
        return text.to_owned();
    };
    let message = links::message_key(text);
    let (on, show, first) = with(|w| (w.on, w.links, w.queued.insert(message.clone())));
    if first {
        signal.queue(
            text,
            Mention {
                session: chat_id(),
                message,
                written_at: None,
            },
            Vec::new(),
            on,
        );
    }
    // (the chat in order, your messages and its calls too, for the reader to read and the tool cards' calls)

    if !show {
        return text.to_owned();
    }
    let found = signal.with(|s| links::links(s, text));
    links::linked_markdown(text, &found)
}

/// A Signal link's markup round its text (ref_markup): its tooltip, faint while it's looked up, grey when it isn't
/// found, amber and wavy when it's stale, its count after it when there are several. None for any other link.
pub fn link_tags(uri: &str) -> Option<(String, String)> {
    let (surface, message) = links::decode(uri)?;
    let signal = signal()?;
    let (look, title, logo) = signal.with(|s| {
        links::link_in(s, &surface, true, message.as_deref()).map(|(l, t, i, _)| (l, t, i))
    })?;
    let href = glib::markup_escape_text(uri);
    let tip = glib::markup_escape_text(&title);
    let (open, close) = match look {
        Look::Pending => ("<span alpha=\"55%\">".to_owned(), "</span>".to_owned()),
        Look::NotFound => (
            "<span foreground=\"#8a8a8a\" underline=\"single\" underline_color=\"#c0c0c0\">"
                .to_owned(),
            "</span>".to_owned(),
        ),
        Look::Stale => (
            "<span foreground=\"#c27b00\" underline=\"error\" underline_color=\"#c27b00\">"
                .to_owned(),
            "</span>".to_owned(),
        ),
        Look::Several(n) => (String::new(), format!("<sup><small>{n}</small></sup>")),
        Look::Found => (String::new(), String::new()),
    };
    let slot = if logo.is_some() {
        SLOT.to_string()
    } else {
        String::new()
    };
    Some((
        format!("{slot}<a href=\"{href}\" title=\"{tip}\">{open}"),
        format!("{close}</a>"),
    ))
}

/// The place a link's logo is drawn in (ref_icon_slot): a character of its own, made the logo's width.
const SLOT: char = '\u{2063}';
/// Between a logo and its name (LinkLabel.GAP).
const LOGO_GAP: i32 = 3;

/// A reply's label with each found Signal link's logo before it (LinkLabel): the places kept for them made the
/// logos' width (a Pango shape), the logos drawn there over the label. The label as it is if it has none.
pub fn with_logos(label: &gtk::Label) -> gtk::Widget {
    let markup = label.label().to_string();
    if !markup.contains(SLOT) {
        return label.clone().upcast();
    }
    let Some(signal) = signal() else {
        return label.clone().upcast();
    };
    let text = label.text().to_string();
    let slots: Vec<usize> = text.match_indices(SLOT).map(|(i, _)| i).collect();
    // (each slot's logo: the link after it in the markup, in order)
    let logos: Vec<&'static str> = markup
        .split(SLOT)
        .skip(1)
        .map(|after| {
            let href = after.split('"').nth(1).unwrap_or("");
            let href = href.replace("&amp;", "&");
            links::decode(&href)
                .and_then(|(name, m)| {
                    signal.with(|s| {
                        links::link_in(s, &name, true, m.as_deref()).and_then(|(_, _, i, _)| i)
                    })
                })
                .unwrap_or("code")
        })
        .collect();
    let metrics = label.pango_context().metrics(None, None);
    let px = (((metrics.ascent() + metrics.descent()) as f64 / gtk::pango::SCALE as f64) * 0.78)
        .round()
        .max(10.) as i32;
    let attrs = label.attributes().unwrap_or_default();
    for at in &slots {
        let w = (px + LOGO_GAP) * gtk::pango::SCALE;
        let rect =
            gtk::pango::Rectangle::new(0, -px * gtk::pango::SCALE, w, px * gtk::pango::SCALE);
        let mut shape = gtk::pango::AttrShape::new(&rect, &rect);
        shape.set_start_index(*at as u32);
        shape.set_end_index((*at + SLOT.len_utf8()) as u32);
        attrs.insert(shape);
    }
    label.set_attributes(Some(&attrs));
    let overlay = gtk::Overlay::builder().child(label).build();
    let mut images = Vec::new();
    for (i, (at, logo)) in slots.iter().zip(logos).enumerate() {
        let image = gtk::Image::new();
        images.push((image.clone(), logo));
        image.set_pixel_size(px);
        image.set_can_target(false);
        image.set_widget_name(&format!("logo:{i}:{at}"));
        image.set_halign(gtk::Align::Start);
        image.set_valign(gtk::Align::Start);
        overlay.add_overlay(&image);
    }
    // (painted in the text's colour once it's known: as the label's shown)
    let label3 = label.clone();
    overlay.connect_map(move |_| {
        let c = label3.color();
        let hex = format!(
            "#{:02x}{:02x}{:02x}",
            (c.red() * 255.) as u8,
            (c.green() * 255.) as u8,
            (c.blue() * 255.) as u8
        );
        let scale = label3.scale_factor().max(1);
        for (image, logo) in &images {
            if let Some(tex) = logo_texture(logo, &hex, px * scale) {
                image.set_paintable(Some(&tex));
            }
        }
    });
    let label2 = label.clone();
    overlay.connect_get_child_position(move |_, child| {
        let name = child.widget_name();
        let at: i32 = name.rsplit(':').next()?.parse().ok()?;
        let pos = label2.layout().index_to_pos(at);
        let (ox, oy) = label2.layout_offsets();
        let s = gtk::pango::SCALE as f64;
        let x = ox as f64 + pos.x() as f64 / s;
        let y = oy as f64 + pos.y() as f64 / s + (pos.height() as f64 / s - px as f64) / 2.;
        Some(gdk::Rectangle::new(
            x.round() as i32,
            y.round() as i32,
            px,
            px,
        ))
    });
    overlay.upcast()
}

/// A label with Signal links: the pointer followed (where a popover points; hover lights a Git row).
pub fn follow(label: &gtk::Label) {
    let motion = gtk::EventControllerMotion::new();
    motion.connect_motion(|ctl, x, y| {
        with(|w| w.pointer = (x, y));
        let uri = ctl
            .widget()
            .and_downcast::<gtk::Label>()
            .and_then(|l| l.current_uri())
            .map(|u| u.to_string());
        hover(uri);
    });
    motion.connect_leave(|_| hover(None));
    label.add_controller(motion);
}

/// The pointer went onto a link (uri), or off one (hover_link): a commit or branch lights its Git row.
fn hover(uri: Option<String>) {
    let uri = uri.filter(|u| u.starts_with(links::SCHEME));
    if with(|w| w.hovered == uri) {
        return;
    }
    with(|w| w.hovered = uri.clone());
    let (Some(host), Some(signal)) = (host(), signal()) else {
        return;
    };
    let decoded = uri.as_deref().and_then(links::decode);
    // (a table or column: its running database looked for now, so a click opens it at once)
    if let Some((surface, message)) = &decoded
        && page::db_target(&signal, surface, message.as_deref()).is_some()
    {
        signal.prefetch_db();
    }
    let lit = decoded.and_then(|(surface, _)| page::hover(&signal, &surface));
    host.git_hover(lit);
}

/// A Signal link clicked (open_ref): true if it was one.
pub fn activate(label: &gtk::Label, uri: &str) -> bool {
    let Some((surface, message)) = links::decode(uri) else {
        return false;
    };
    let (Some(host), Some(signal)) = (host(), signal()) else {
        return true;
    };
    with(|w| w.message = message);
    open_ref(&host, &signal, &surface, label);
    true
}

fn open_ref(host: &Rc<dyn SignalHost>, signal: &Arc<Signal>, surface: &str, anchor: &gtk::Label) {
    let message = with(|w| w.message.clone());
    match page::click_in(signal, surface, message.as_deref()) {
        Click::Explain(r) => {
            names_popover_of(host, signal, page::card_of(&r, &signal.root), anchor)
        }
        Click::Nothing => {}
        Click::Open { path, line } => super::views::open_code(anchor, &path, line),
        Click::Lookup => lookup_popover(host, signal, surface, anchor),
        Click::Popover => names_popover(host, signal, surface, anchor),
        Click::Schema => open_schema(host, signal, surface, anchor),
        Click::Git { rev, sha, folder } => host.show_git(rev, sha, folder),
        Click::Url(url) => {
            let _ = gtk::UriLauncher::new(&url).launch(
                anchor.root().and_downcast_ref::<gtk::Window>(),
                gtk::gio::Cancellable::NONE,
                |_| {},
            );
        }
        Click::Card => host.show_card(surface),
        Click::CommitFirst => match page::commit_now(signal, surface) {
            Some(sha) => host.show_git(None, Some(sha), None),
            None => lookup_popover(host, signal, surface, anchor),
        },
    }
}

/// A table or column: its running database's diagram, found off the main loop (open_db_name); without that view
/// (or the database), its popover.
fn open_schema(host: &Rc<dyn SignalHost>, signal: &Arc<Signal>, surface: &str, anchor: &gtk::Label) {
    let message = with(|w| w.message.clone());
    let target = page::db_target(signal, surface, message.as_deref());
    let (s2, weak, name, anchor2) = (
        signal.clone(),
        Rc::downgrade(host),
        surface.to_owned(),
        anchor.clone(),
    );
    let signal = signal.clone();
    crate::widgets::off_main(
        move || target.and_then(|(t, c)| s2.locate_db(t.as_deref(), c.as_deref())),
        move |found| {
            let Some(shell) = weak.upgrade() else { return };
            let opened = found.is_some_and(|(t, c)| {
                shell.open_database(
                    &t.container,
                    &t.database,
                    &t.schema,
                    Some(&t.name),
                    c.as_deref(),
                )
            });
            if !opened {
                names_popover(&shell, &signal, &name, &anchor2);
            }
        },
    );
}

pub(crate) fn show_git(shell: &Rc<Shell>, rev: Option<String>, sha: Option<String>, folder: Option<String>) {
    shell.panel.show(Page::Git);
    if let Some(frame) = shell.panel.frame.get() {
        frame.slide.set_shown(true);
    }
    shell.panel.pages.git.focus(rev, sha, folder);
}

/// The Signal page at a name's card (show_ref).
pub fn show_ref(shell: &Rc<Shell>, surface: &str) {
    open_page(shell);
    shell.panel.pages.signal.show_card(shell, surface);
}

fn pointed(anchor: &gtk::Label) -> gdk::Rectangle {
    let (x, y) = with(|w| w.pointer);
    let _ = anchor;
    gdk::Rectangle::new(x as i32, y as i32, 1, 1)
}

fn popup(pop: &gtk::Popover, anchor: &gtk::Label) {
    // (a reply drawn again since the click has a new label: the old one, out of the window, can't hold a popover)
    if anchor.root().is_none() || !anchor.is_mapped() {
        return;
    }
    if let Some(old) = with(|w| w.popover.take()) {
        old.popdown();
    }
    pop.add_css_class("ref-popover");
    pop.set_parent(anchor);
    pop.set_pointing_to(Some(&pointed(anchor)));
    pop.connect_closed(|p| {
        let p = p.clone();
        with(|w| {
            if w.popover.as_ref() == Some(&p) {
                w.popover = None;
            }
        });
        glib::idle_add_local_once(move || p.unparent());
    });
    with(|w| w.popover = Some(pop.clone()));
    // (popped once the frame that made it is drawn: a label presents only its own menu as it's allocated, so this
    // one's presented itself)
    let pop2 = pop.clone();
    glib::idle_add_local_once(move || {
        if pop2.parent().is_some_and(|p| p.is_mapped())
            && with(|w| w.popover.as_ref() == Some(&pop2))
        {
            pop2.popup();
            pop2.present();
        }
    });
}

/// The popover open now, drawn again as Signal's answer comes (a lookup popover's).
fn refresh_popover() {
    let Some(pop) = with(|w| w.popover.clone()) else {
        return;
    };
    if pop.is_visible() {
        pop.present();
    }
    if let Some(redraw) = unsafe { pop.data::<Box<dyn Fn()>>("redraw") } {
        unsafe { (redraw.as_ref())() };
    }
}

/// The text's colour where widget's drawn, as a logo's SVG takes it (#rrggbb).
fn text_hex(widget: &impl IsA<gtk::Widget>) -> String {
    let c = widget.as_ref().color();
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(c.red()), byte(c.green()), byte(c.blue()))
}

/// A link's logo as a texture: its SVG (schema/icons/links) drawn in colour, px square.
pub(crate) fn logo_texture(name: &str, colour: &str, px: i32) -> Option<gdk::Texture> {
    // (a pull request's or a closed issue's logo in its own colour, where it stands: the rest the text's
    // (widgets.REF_ICON_TINTS, signal.pr-* tokens)
    let tint = match name {
        "pr_open" => client_core::prefs::token_hex("signal.pr-open"),
        "pr_merged" => client_core::prefs::token_hex("signal.pr-merged"),
        "pr_closed" | "issue_closed" => client_core::prefs::token_hex("signal.pr-closed"),
        _ => None,
    };
    let colour = tint.unwrap_or(colour);
    let file = match name {
        "pr_open" | "pr_merged" | "pr_closed" => "merge",
        "issue_closed" => "issue",
        other => other,
    };
    let svg = std::fs::read_to_string(
        crate::app::icons_folder()
            .join("links")
            .join(format!("{file}.svg")),
    )
    .ok()?;
    let svg = svg.replace("currentColor", colour);
    let stream =
        gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(svg.into_bytes()));
    let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        px,
        px,
        true,
        gtk::gio::Cancellable::NONE,
    )
    .ok()?;
    #[allow(deprecated)]
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

fn markup_label(markup: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(markup)
        .use_markup(true)
        .xalign(0.)
        .wrap(true)
        .max_width_chars(60)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build()
}

/// To notes' label (recordhosts.ref_card's).
pub const TO_NOTES: &str = "To notes";

/// A name's card in a line (recordhosts.ref_card's toast: "name: what · about"), as Signal has it now.
pub fn card_line(surface: &str) -> Option<String> {
    let signal = signal()?;
    let card = page::card(&signal, surface)?;
    let what = signal.with(|s| s.refs.get(surface).map(|r| r.kind.clone())).unwrap_or_default();
    let about = card.facts.first().cloned().or(card.status_line.clone()).unwrap_or_default();
    let tail = [what.as_str(), about.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    Some(if tail.is_empty() { surface.to_owned() } else { format!("{surface}: {tail}") })
}

/// The names popover (RefPopover): its kind and name over icon buttons (its cluster, its database, Search again,
/// Open), its status line, a table of its places (each opens), and where it runs.
fn names_popover(host: &Rc<dyn SignalHost>, signal: &Arc<Signal>, surface: &str, anchor: &gtk::Label) {
    let Some(card) = page::card(signal, surface) else {
        return;
    };
    names_popover_of(host, signal, card, anchor);
}

fn names_popover_of(
    host: &Rc<dyn SignalHost>,
    signal: &Arc<Signal>,
    card: page::Card,
    anchor: &gtk::Label,
) {
    let surface = card.surface.clone();
    let surface = surface.as_str();
    let pop = gtk::Popover::new();
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(4)
        .margin_bottom(4)
        .margin_start(4)
        .margin_end(4)
        .width_request(if card.places.is_empty() { 320 } else { 520 })
        .build();
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    let title = markup_label(&card.title);
    title.set_hexpand(true);
    head.append(&title);
    let icon_button = |icon: &str, tip: &str| {
        let b = gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(tip)
            .valign(gtk::Align::Start)
            .css_classes(["flat"])
            .build();
        head.append(&b);
        b
    };
    let logo_button = |logo: &str, tip: &str| {
        let image = gtk::Image::builder().pixel_size(16).build();
        let hex = text_hex(anchor);
        if let Some(tex) = logo_texture(logo, &hex, 16 * anchor.scale_factor().max(1)) {
            image.set_paintable(Some(&tex));
        }
        let b = gtk::Button::builder()
            .child(&image)
            .tooltip_text(tip)
            .valign(gtk::Align::Start)
            .css_classes(["flat"])
            .build();
        head.append(&b);
        b
    };
    if let Some(context) = card.kube_context.clone() {
        let b = logo_button("k8s", "Open this cluster in the Kubernetes view");
        let (weak, pop2) = (Rc::downgrade(host), pop.clone());
        b.connect_clicked(move |_| {
            pop2.popdown();
            if let Some(shell) = weak.upgrade() {
                shell.open_kubernetes(&context, None, None, None);
            }
        });
    }
    if card.schema {
        let b = logo_button("db", "Show it in its database's schema diagram");
        let (weak, s2, n2, a2, pop2) = (
            Rc::downgrade(host),
            signal.clone(),
            surface.to_owned(),
            anchor.clone(),
            pop.clone(),
        );
        b.connect_clicked(move |_| {
            pop2.popdown();
            if let Some(shell) = weak.upgrade() {
                open_schema(&shell, &s2, &n2, &a2);
            }
        });
    }
    let again = icon_button("view-refresh-symbolic", &card.again_tip);
    let open = icon_button("baude-open-symbolic", &say("common.open", &[]));
    // (To notes, where the window keeps notes: the name written at the end of the page shown, B-100)
    if host.has_notes() {
        let b = gtk::Button::builder().label(TO_NOTES).valign(gtk::Align::Start).css_classes(["flat"]).build();
        let (w, n, p) = (Rc::downgrade(host), surface.to_owned(), pop.clone());
        b.connect_clicked(move |_| {
            p.popdown();
            if let Some(host) = w.upgrade() {
                host.to_notes(&n);
            }
        });
        head.append(&b);
    }
    column.append(&head);
    if let Some(status) = &card.status_line {
        let line = gtk::Label::builder()
            .label(status)
            .xalign(0.)
            .wrap(true)
            .max_width_chars(60)
            .css_classes([if card.stale { "warning" } else { "dim-label" }])
            .build();
        column.append(&line);
    }
    if !card.places.is_empty() {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["ref-list"])
            .build();
        for place in &card.places {
            let row = gtk::Box::builder()
                .spacing(8)
                .margin_top(3)
                .margin_bottom(3)
                .margin_start(6)
                .margin_end(6)
                .build();
            if place.as_it_was {
                row.set_opacity(0.6);
            }
            let logo = gtk::Image::builder().pixel_size(16).build();
            let hex = text_hex(anchor);
            if let Some(tex) = logo_texture(place.icon, &hex, 16 * anchor.scale_factor().max(1)) {
                logo.set_paintable(Some(&tex));
            }
            row.append(&logo);
            let name = gtk::Label::builder()
                .label(&place.name)
                .xalign(0.)
                .max_width_chars(28)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .tooltip_text(&place.name)
                .build();
            let what = [place.kind.as_str(), place.where_.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let where_ = gtk::Label::builder()
                .label(&what)
                .xalign(0.)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .tooltip_text(&place.full)
                .css_classes(["dim-label", "caption"])
                .build();
            row.append(&name);
            row.append(&where_);
            let item = gtk::ListBoxRow::builder()
                .child(&row)
                .activatable(true)
                .build();
            item.set_widget_name(&format!("{}:{}", place.index, place.as_it_was));
            list.append(&item);
        }
        let (weak, signal2, surface2, anchor2) = (
            Rc::downgrade(host),
            signal.clone(),
            surface.to_owned(),
            anchor.clone(),
        );
        let pop2 = pop.clone();
        list.connect_row_activated(move |_, row| {
            let name = row.widget_name();
            let (index, was) = name.split_once(':').unwrap_or(("0", "false"));
            let index: usize = index.parse().unwrap_or(0);
            pop2.popdown();
            if let Some(shell) = weak.upgrade() {
                open_location(&shell, &signal2, &surface2, index, was == "true", &anchor2);
            }
        });
        column.append(
            &gtk::ScrolledWindow::builder()
                .child(&list)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .max_content_height(12 * 28)
                .build(),
        );
    }
    let (s1, n1, p1) = (signal.clone(), surface.to_owned(), pop.clone());
    again.connect_clicked(move |_| {
        s1.refresh(std::slice::from_ref(&n1));
        p1.popdown();
    });
    let (w2, n2, p2) = (Rc::downgrade(host), surface.to_owned(), pop.clone());
    open.connect_clicked(move |_| {
        p2.popdown();
        if let Some(shell) = w2.upgrade() {
            shell.show_card(&n2);
        }
    });
    running_rows(&column, card.run_names.clone());
    pop.set_child(Some(&column));
    popup(&pop, anchor);
}

/// Where a name runs in your local clusters, added to column once it's known (kube_running_rows): a dim Running
/// heading and a row per workload; nothing if it runs nowhere or kubectl isn't here.
fn running_rows(column: &gtk::Box, names: Vec<String>) {
    let shell = host();
    if names.is_empty() {
        return;
    }
    let holder = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .visible(false)
        .build();
    column.append(&holder);
    crate::widgets::off_main(
        move || core::resolve::kube_running(&names),
        move |found| {
            if found.is_empty() || holder.root().is_none() {
                return;
            }
            holder.append(
                &gtk::Label::builder()
                    .label(say("signal.running", &[]))
                    .xalign(0.)
                    .css_classes(["ref-kind"])
                    .build(),
            );
            for r in found {
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                line.append(
                    &gtk::Label::builder()
                        .label("●")
                        .css_classes([if r.ok { "success" } else { "warning" }])
                        .build(),
                );
                line.append(
                    &gtk::Label::builder()
                        .label(r.text())
                        .xalign(0.)
                        .hexpand(true)
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .build(),
                );
                let b = gtk::Button::builder()
                    .child(&line)
                    .tooltip_text(r.tip())
                    .css_classes(["flat", "ref-loc"])
                    .build();
                let shell = shell.clone();
                b.connect_clicked(move |_| {
                    if let Some(shell) = &shell {
                        shell.open_kubernetes(
                            &r.context,
                            Some(&r.namespace),
                            Some(&r.kind),
                            Some(&r.name),
                        );
                    }
                });
                holder.append(&b);
            }
            holder.set_visible(true);
        },
    );
}

/// A place opened where it is now (open_location): lost, it's marked stale and said; As it was, the version read
/// when it was looked up.
fn open_location(
    host: &Rc<dyn SignalHost>,
    signal: &Arc<Signal>,
    surface: &str,
    index: usize,
    as_it_was: bool,
    anchor: &impl IsA<gtk::Widget>,
) {
    if as_it_was {
        host.toast("That version of the file wasn't kept", false);
        return;
    }
    match signal.open_location(surface, index) {
        Some((path, _line)) => super::files::open_file(anchor, &path),
        None => host.toast("The code there changed and this couldn't be found again", false),
    }
}

/// The lookup popover (LookupPopover): Looking it up… with a spinner, then Found with Open or Not found with Try
/// Again, drawn again as Signal's answer comes.
fn lookup_popover(host: &Rc<dyn SignalHost>, signal: &Arc<Signal>, surface: &str, anchor: &gtk::Label) {
    let pop = gtk::Popover::new();
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(4)
        .margin_bottom(4)
        .margin_start(4)
        .margin_end(4)
        .width_request(320)
        .build();
    let title = markup_label("");
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let spinner = adw::Spinner::new();
    let status = gtk::Label::builder()
        .xalign(0.)
        .wrap(true)
        .max_width_chars(60)
        .hexpand(true)
        .css_classes(["dim-label"])
        .build();
    line.append(&spinner);
    line.append(&status);
    let actions = gtk::Box::builder()
        .spacing(6)
        .halign(gtk::Align::End)
        .build();
    column.append(&title);
    column.append(&line);
    column.append(&actions);
    pop.set_child(Some(&column));
    let (weak, signal2, surface2, anchor2, pop2) = (
        Rc::downgrade(host),
        signal.clone(),
        surface.to_owned(),
        anchor.clone(),
        pop.clone(),
    );
    let redraw: Box<dyn Fn()> = Box::new(move || {
        let state = page::lookup(&signal2, &surface2);
        title.set_markup(&state.title);
        status.set_label(&state.status);
        spinner.set_visible(state.busy);
        while let Some(c) = actions.first_child() {
            actions.remove(&c);
        }
        if let Some((label, opens)) = state.action {
            let b = gtk::Button::builder()
                .label(&label)
                .css_classes(["suggested-action"])
                .build();
            let (weak, signal3, surface3, anchor3, pop3) = (
                weak.clone(),
                signal2.clone(),
                surface2.clone(),
                anchor2.clone(),
                pop2.clone(),
            );
            b.connect_clicked(move |_| {
                if opens {
                    pop3.popdown();
                    if let Some(shell) = weak.upgrade() {
                        open_ref(&shell, &signal3, &surface3, &anchor3);
                    }
                } else {
                    signal3.refresh(std::slice::from_ref(&surface3));
                }
            });
            actions.append(&b);
        }
    });
    redraw();
    unsafe { pop.set_data("redraw", redraw) };
    popup(&pop, anchor);
}

// -------------------------------------------------------------------------------------------------- the page --

pub struct View {
    stack: gtk::Stack,
    search: gtk::SearchEntry,
    again: gtk::Button,
    options: [gtk::ToggleButton; 3],
    master: gtk::Switch,
    summary: gtk::Label,
    spinner: adw::Spinner,
    now: gtk::Label,
    reader: gtk::ListBox,
    empty: gtk::Label,
    groups: gtk::Box,
    detail_title: gtk::Label,
    detail_body: gtk::Box,
    current: RefCell<Option<String>>,
    syncing: Cell<bool>,
    drawn: RefCell<Option<(u64, String, String, bool)>>,
    reader_row: adw::ActionRow,
    reader_status: gtk::Box,
    reader_page_status: gtk::Box,
    reader_title: gtk::Label,
    reader_info: gtk::Label,
    reader_box: gtk::Box,
    reader_drawn: Cell<usize>,
}

impl View {
    pub fn new() -> Self {
        let top = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let search = gtk::SearchEntry::builder()
            .placeholder_text(say("signal.filter", &[]))
            .hexpand(true)
            .build();
        let again = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(say("signal.search_again", &[]))
            .build();
        bar.append(&search);
        bar.append(&again);
        top.append(&bar);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let opts = core::options();
        let toggle = |label: &str, on: bool, tip: &str| {
            let b = gtk::ToggleButton::builder()
                .label(label)
                .active(on)
                .tooltip_text(tip)
                .build();
            b.add_css_class("ref-option");
            row.append(&b);
            b
        };
        let options = [
            toggle(&opts.model, opts.reader, &say("signal.reader_tip", &[])),
            toggle(
                &say("signal.lsp", &[]),
                opts.lsp,
                &say("signal.lsp_tip", &[]),
            ),
            toggle(
                &say("lookup.tools", &[]),
                opts.tools,
                &say("signal.tools_tip", &[]),
            ),
        ];
        let master = gtk::Switch::builder()
            .hexpand(true)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Center)
            .tooltip_text(say("signal.this_chat", &[]))
            .build();
        row.append(&master);
        top.append(&row);
        let summary = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();
        top.append(&summary);
        let now_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let spinner = adw::Spinner::builder().visible(false).build();
        let now = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .hexpand(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["ref-now"])
            .build();
        now_line.append(&spinner);
        now_line.append(&now);
        top.append(&now_line);
        let reader = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .visible(false)
            .css_classes(["boxed-list"])
            .build();
        // (the reader, an agent as a subagent is: its row, opening its chat on a page of its own)
        let reader_row = adw::ActionRow::builder()
            .activatable(true)
            .title("Reader")
            .subtitle_lines(2)
            .build();
        let reader_status = super::lists::status_box(client_core::side_panel::rows::Mark::Done);
        reader_row.add_prefix(&reader_status);
        reader_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        reader.append(&reader_row);
        top.append(&reader);
        let empty = super::widgets::empty("");
        empty.set_wrap(true);
        empty.set_justify(gtk::Justification::Center);
        top.append(&empty);
        let groups = gtk::Box::new(gtk::Orientation::Vertical, 12);
        top.append(&groups);
        let list_scroll = super::widgets::scrolled(&top);
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::SlideLeftRight)
            .vexpand(true)
            .build();
        stack.add_named(&list_scroll, Some("list"));
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let header = super::widgets::detail_header(client_core::side_panel::BackTo::Names);
        let detail_title = header.title.clone();
        let back = header.back.clone();
        detail.append(&header.root);
        let detail_body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        detail.append(&super::widgets::scrolled(&detail_body));
        stack.add_named(&detail, Some("detail"));
        // the reader's page: its row as its header (status, its model, what it's doing; back at the end), its chat set
        // into the panel as a subagent's is
        let reading = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let head = gtk::Box::builder()
            .spacing(6)
            .margin_start(15)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let reader_page_status =
            super::lists::status_box(client_core::side_panel::rows::Mark::Done);
        let titles = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .margin_start(6)
            .build();
        let reader_title = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        let reader_info = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["dim-label", "caption"])
            .build();
        titles.append(&reader_title);
        titles.append(&reader_info);
        let reader_back = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text(say("signal.all_names", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        head.append(&reader_page_status);
        head.append(&titles);
        head.append(&reader_back);
        reading.append(&head);
        let reader_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_start(12)
            .margin_end(12)
            .margin_top(12)
            .margin_bottom(12)
            .css_classes(["zoomable"])
            .build();
        let reader_scroll = gtk::ScrolledWindow::builder()
            .child(&reader_box)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let inside = crate::app::inside(&reader_scroll, false);
        inside.set_margin_start(0);
        inside.set_margin_top(6);
        reading.append(&inside);
        stack.add_named(&reading, Some("reader"));
        let stack2 = stack.clone();
        reader_back.connect_clicked(move |_| stack2.set_visible_child_name("list"));
        let stack3 = stack.clone();
        reader.connect_row_activated(move |_, _| stack3.set_visible_child_name("reader"));
        let view = Self {
            stack: stack.clone(),
            search,
            again,
            options,
            master,
            summary,
            spinner,
            now,
            reader,
            empty,
            groups,
            detail_title,
            detail_body,
            current: RefCell::default(),
            syncing: Cell::new(false),
            drawn: RefCell::default(),
            reader_row,
            reader_status,
            reader_page_status,
            reader_title,
            reader_info,
            reader_box,
            reader_drawn: Cell::new(usize::MAX),
        };
        back.connect_clicked(move |_| stack.set_visible_child_name("list"));
        view
    }

    /// Whether a name's card is shown.
    pub fn showing(&self, surface: &str) -> bool {
        self.current.borrow().as_deref() == Some(surface)
            && self.stack.visible_child_name().as_deref() == Some("detail")
    }

    pub fn sync_master(&self, on: bool) {
        self.syncing.set(true);
        self.master.set_active(on);
        self.syncing.set(false);
    }

    /// Signal changed: drawn again now if the page is shown, else when it next is.
    pub fn changed(&self, shell: &Rc<Shell>) {
        if self.stack.is_mapped() {
            self.refresh(shell);
        }
    }

    fn draw(&self, shell: &Rc<Shell>) {
        let signal = signal();
        let chat = chat_id();
        let want = self.search.text().to_string();
        let generation = signal.as_ref().map_or(0, |s| s.generation());
        let key = (generation, chat.clone(), want.clone(), signal.is_some());
        if self.drawn.borrow().as_ref() == Some(&key) {
            return;
        }
        *self.drawn.borrow_mut() = Some(key);
        while let Some(c) = self.groups.first_child() {
            self.groups.remove(&c);
        }
        let on = with(|w| w.on);
        self.spinner.set_visible(false);
        self.now.set_visible(signal.is_some());
        let Some(signal) = signal else {
            self.empty.set_label(&say("signal.off", &[]));
            self.empty.set_visible(true);
            self.summary.set_visible(false);
            self.reader.set_visible(false);
            return;
        };
        self.spinner.set_visible(on && signal.busy());
        self.now.set_label(&signal.status_text());
        self.draw_reader(&signal, on);
        let home = std::env::var("HOME").ok();
        let listing = page::listing(&signal, &chat, &want, home.as_deref());
        self.summary.set_label(&listing.summary);
        self.summary.set_tooltip_text(Some(&listing.glossary));
        self.summary.set_visible(true);
        self.empty.set_label(&say("signal.empty", &[]));
        self.empty.set_visible(!listing.any);
        self.again.set_sensitive(!listing.not_found.is_empty());
        for group in listing.groups {
            let heading = gtk::Label::builder()
                .label(&group.title)
                .xalign(0.)
                .css_classes(["ref-kind"])
                .build();
            self.groups.append(&heading);
            let list = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .css_classes(["boxed-list"])
                .build();
            for r in group.rows {
                let line = gtk::Box::builder()
                    .spacing(8)
                    .margin_top(5)
                    .margin_bottom(5)
                    .margin_start(8)
                    .margin_end(8)
                    .build();
                let (icon, css) = page::status_icon(&r.status);
                let img = gtk::Image::from_icon_name(icon);
                if let Some(css) = css {
                    img.add_css_class(css);
                }
                line.append(&img);
                let text = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .hexpand(true)
                    .build();
                text.append(
                    &gtk::Label::builder()
                        .label(&r.surface)
                        .xalign(0.)
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .css_classes(["mono"])
                        .build(),
                );
                text.append(
                    &gtk::Label::builder()
                        .label(&r.line)
                        .xalign(0.)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .css_classes(["dim-label", "caption"])
                        .build(),
                );
                line.append(&text);
                let row = gtk::ListBoxRow::builder()
                    .child(&line)
                    .activatable(true)
                    .tooltip_text(&r.tip)
                    .build();
                row.set_widget_name(&r.surface);
                list.append(&row);
            }
            let weak = Rc::downgrade(shell);
            list.connect_row_activated(move |_, row| {
                if let Some(shell) = weak.upgrade() {
                    shell
                        .panel
                        .pages
                        .signal
                        .show_card(&shell, &row.widget_name());
                }
            });
            self.groups.append(&list);
        }
        let current = self.current.borrow().clone();
        if let Some(current) = current
            && self.stack.visible_child_name().as_deref() == Some("detail")
        {
            self.fill_card(shell, &signal, &current);
        }
    }

    /// The reader's row and page: its mark, its model, what it's doing; its chat (the lines added since drawn).
    fn draw_reader(&self, signal: &Arc<Signal>, on: bool) {
        use client_core::side_panel::rows::Mark;
        let (shown, mark, title, line) = core::reader::row(signal, on);
        self.reader.set_visible(shown);
        if !shown && self.stack.visible_child_name().as_deref() == Some("reader") {
            self.stack.set_visible_child_name("list");
        }
        let mark = match mark {
            "running" => Mark::Running,
            "error" => Mark::Failed,
            "interrupted" => Mark::Interrupted,
            _ => Mark::Done,
        };
        for slot in [&self.reader_status, &self.reader_page_status] {
            super::lists::set_status(slot, mark);
        }
        self.reader_row.set_title(&title);
        self.reader_row
            .set_subtitle(&glib::markup_escape_text(&line));
        self.reader_title.set_label(&title);
        self.reader_info.set_label(&line);
        self.reader_info.set_visible(!line.is_empty());
        let items = signal.with(|st| core::reader::items(&st.reader.chat));
        if items.len() == self.reader_drawn.get() {
            return;
        }
        self.reader_drawn.set(items.len());
        while let Some(c) = self.reader_box.first_child() {
            self.reader_box.remove(&c);
        }
        let clock = |when: f64| {
            glib::DateTime::from_unix_local(when as i64)
                .and_then(|t| t.format("%H:%M:%S"))
                .map(|s| s.to_string())
                .unwrap_or_default()
        };
        for item in items {
            let widget: gtk::Widget = match item {
                core::reader::Item::Line { kind, text, when } => gtk::Label::builder()
                    .label(&text)
                    .xalign(0.)
                    .wrap(true)
                    .selectable(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .css_classes([if kind == "refused" {
                        "reader-refused"
                    } else {
                        "reader-part"
                    }])
                    .tooltip_text(clock(when))
                    .build()
                    .upcast(),
                core::reader::Item::Glossary { markup, when } => gtk::Label::builder()
                    .label(&markup)
                    .use_markup(true)
                    .xalign(0.)
                    .wrap(true)
                    .selectable(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .css_classes(["reader-glossary"])
                    .tooltip_text(clock(when))
                    .build()
                    .upcast(),
                core::reader::Item::Reply(text) => crate::chat::markdown(&text).upcast(),
                core::reader::Item::Tool(call) => {
                    crate::chat::render(&client_core::history::ChatBlock::Tool(call))
                }
            };
            self.reader_box.append(&widget);
        }
    }

    /// A name's card (show_ref): what it is, how it was found, its places (each opens), Refresh.
    pub fn show_card(&self, shell: &Rc<Shell>, surface: &str) {
        let Some(signal) = signal() else { return };
        *self.current.borrow_mut() = Some(surface.to_owned());
        self.fill_card(shell, &signal, surface);
        self.stack.set_visible_child_name("detail");
    }

    fn fill_card(&self, shell: &Rc<Shell>, signal: &Arc<Signal>, surface: &str) {
        let Some(card) = page::card(signal, surface) else {
            return;
        };
        self.detail_title.set_label(surface);
        let body = &self.detail_body;
        while let Some(c) = body.first_child() {
            body.remove(&c);
        }
        let sel = |markup: &str| {
            let l = crate::widgets::paragraph("");
            l.set_markup(markup);
            l.set_selectable(true);
            l
        };
        body.append(&sel(&card.head));
        if let Some(status) = &card.status_line {
            let l = gtk::Label::builder()
                .label(status)
                .xalign(0.)
                .wrap(true)
                .css_classes([if card.stale { "warning" } else { "dim-label" }])
                .build();
            body.append(&l);
        }
        for fact in &card.facts {
            body.append(&sel(fact));
        }
        if let Some(known) = &card.known {
            let l = sel(&glib::markup_escape_text(known));
            l.add_css_class("dim-label");
            body.append(&l);
        }
        if let Some(fields) = &card.inputs {
            if fields.is_empty() {
                body.append(&sel(&format!(
                    "<span alpha=\"60%\">{}</span>",
                    say("signal_card.no_inputs", &[])
                )));
            } else {
                body.append(
                    &gtk::Label::builder()
                        .label(say("signal_card.inputs", &[]))
                        .xalign(0.)
                        .css_classes(["ref-kind"])
                        .build(),
                );
                let list = gtk::ListBox::builder()
                    .selection_mode(gtk::SelectionMode::None)
                    .css_classes(["boxed-list"])
                    .build();
                for (name, ty, required, doc) in fields {
                    let e = |t: &str| glib::markup_escape_text(t).to_string();
                    let line = format!(
                        "<tt><b>{}</b></tt>{}{}{}",
                        e(name),
                        if ty.is_empty() {
                            String::new()
                        } else {
                            format!("  <tt>{}</tt>", e(ty))
                        },
                        if *required {
                            format!(
                                "  <span alpha=\"60%\">{}</span>",
                                say("signal_card.required", &[])
                            )
                        } else {
                            String::new()
                        },
                        if doc.is_empty() {
                            String::new()
                        } else {
                            format!("\n<span alpha=\"75%\">{}</span>", e(doc))
                        }
                    );
                    let l = sel(&line);
                    l.set_margin_top(6);
                    l.set_margin_bottom(6);
                    l.set_margin_start(10);
                    l.set_margin_end(10);
                    list.append(&l);
                }
                body.append(&list);
            }
        }
        if let Some(output) = &card.output {
            let out = gtk::Expander::builder()
                .label(say("meta.output", &[]))
                .build();
            out.set_child(Some(&crate::chat::code_block("ts", output)));
            body.append(&out);
        }
        if let Some((n, last)) = &card.called {
            let more = if *n > 1 {
                say("signal_card.last_ones", &[])
            } else {
                ":".into()
            };
            body.append(&sel(&format!(
                "<b>{}</b>{}",
                say("signal_card.called", &[("n", (*n).into())]),
                glib::markup_escape_text(&more)
            )));
            for input in last {
                body.append(&crate::chat::code_block("json", input));
            }
        }
        if let Some(line) = &card.kinds_line {
            body.append(&sel(&format!(
                "<span alpha=\"70%\">{}</span>",
                glib::markup_escape_text(line)
            )));
        }
        if !card.places.is_empty() {
            body.append(
                &gtk::Label::builder()
                    .label(say("signal.locations", &[]))
                    .xalign(0.)
                    .css_classes(["ref-kind"])
                    .build(),
            );
            let locs = gtk::Box::new(gtk::Orientation::Vertical, 2);
            for place in card.places.iter().filter(|p| !p.as_it_was) {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                let b = gtk::Button::builder()
                    .hexpand(true)
                    .tooltip_text(&place.full)
                    .css_classes(["flat", "ref-loc"])
                    .child(
                        &gtk::Label::builder()
                            .label(&place.text)
                            .xalign(0.)
                            .ellipsize(gtk::pango::EllipsizeMode::Middle)
                            .build(),
                    )
                    .build();
                let (weak, s2, n2, index) = (
                    Rc::downgrade(shell),
                    signal.clone(),
                    surface.to_owned(),
                    place.index,
                );
                b.connect_clicked(move |b| {
                    if let Some(shell) = weak.upgrade() {
                        open_location(&host_of(&shell), &s2, &n2, index, false, b);
                    }
                });
                row.append(&b);
                if card
                    .places
                    .iter()
                    .any(|p| p.as_it_was && p.index == place.index)
                {
                    let was = gtk::Button::builder()
                        .label("As it was")
                        .tooltip_text("Open the version that was read when it was looked up")
                        .css_classes(["flat"])
                        .build();
                    let (weak, s2, n2, index) = (
                        Rc::downgrade(shell),
                        signal.clone(),
                        surface.to_owned(),
                        place.index,
                    );
                    was.connect_clicked(move |b| {
                        if let Some(shell) = weak.upgrade() {
                            open_location(&host_of(&shell), &s2, &n2, index, true, b);
                        }
                    });
                    row.append(&was);
                }
                locs.append(&row);
            }
            body.append(&locs);
            if let Some(read) = &card.read_from {
                let l = sel(&format!(
                    "<span alpha=\"60%\">{}</span>",
                    glib::markup_escape_text(read)
                ));
                l.add_css_class("caption");
                body.append(&l);
            }
        }
        running_rows(body, card.run_names.clone());
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let refresh = gtk::Button::builder()
            .label(say("signal.refresh", &[]))
            .tooltip_text(say("signal.refresh_tip", &[]))
            .build();
        let (s2, n2) = (signal.clone(), surface.to_owned());
        refresh.connect_clicked(move |_| s2.refresh(std::slice::from_ref(&n2)));
        actions.append(&refresh);
        if card.git {
            let git = gtk::Button::builder()
                .label(say("signal.show_in_git", &[]))
                .tooltip_text(say("signal.show_in_git_tip", &[]))
                .build();
            let (weak, s2, n2) = (Rc::downgrade(shell), signal.clone(), surface.to_owned());
            git.connect_clicked(move |_| {
                if let (Some(shell), Some(r)) =
                    (weak.upgrade(), s2.with(|s| s.refs.get(&n2).cloned()))
                    && let Click::Git { rev, sha, folder } = page::git_of(&r)
                {
                    show_git(&shell, rev, sha, folder);
                }
            });
            actions.append(&git);
        }
        body.append(&actions);
    }
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.stack.clone().upcast()
    }

    fn connect(&self, shell: &Rc<Shell>) {
        header(shell);
        let weak = Rc::downgrade(shell);
        self.search.connect_search_changed(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.panel.pages.signal.draw(&shell);
            }
        });
        self.again.connect_clicked(|_| {
            if let Some(signal) = signal() {
                let missing = page::listing(&signal, &chat_id(), "", None).not_found;
                signal.refresh(&missing);
            }
        });
        for (button, which) in self.options.iter().zip(["reader", "lsp", "tools"]) {
            button.connect_toggled(move |b| {
                core::set_option(which, b.is_active());
                if which == "reader"
                    && let Some(s) = signal()
                {
                    if b.is_active() {
                        s.start_reader();
                        let replies = with(|w| w.replies.clone());
                        s.follow_replies(&replies);
                    } else {
                        s.stop_reader();
                    }
                }
            });
        }
        let weak = Rc::downgrade(shell);
        self.master.connect_state_set(move |_, on| {
            if let Some(shell) = weak.upgrade()
                && !shell.panel.pages.signal.syncing.get()
            {
                set_signal(&shell, Some(on), None, true);
            }
            glib::Propagation::Proceed
        });
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        window(shell);
        // (the scenes' asks: signal-card:NAME opens its card, signal-stale:NAME marks it stale)
        for ask in &shell.scene {
            if let Some(name) = ask.strip_prefix("signal-card:") {
                let shown = self.current.borrow().as_deref() == Some(name);
                let ready = signal().is_some_and(|s| {
                    s.with(|st| st.refs.get(name).is_some_and(|r| r.status != "pending"))
                });
                if !shown && ready {
                    self.show_card(shell, name);
                }
            }
        }
        self.draw(shell);
        // (signal-reader-open: the reader's page, once it's read something)
        if shell.scene.iter().any(|a| a == "signal-reader-open")
            && self.reader.is_visible()
            && self.stack.visible_child_name().as_deref() == Some("list")
        {
            self.stack.set_visible_child_name("reader");
        }
    }
}
