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

// ------------------------------------------------------------------------------------------- the window's Signal --

#[derive(Default)]
struct Win {
    shell: Weak<Shell>,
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
}

thread_local! {
    static WIN: RefCell<Win> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut Win) -> R) -> R {
    WIN.with(|w| f(&mut w.borrow_mut()))
}

fn shell() -> Option<Rc<Shell>> {
    with(|w| w.shell.upgrade())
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
    let item = shell.view.borrow().selected_chat.clone();
    let cwd = shell
        .current_chat()
        .and_then(|c| c.cwd.clone().flatten())
        .unwrap_or_else(|| shell.cwd.borrow().to_string_lossy().into_owned());
    let changed = with(|w| {
        w.shell = Rc::downgrade(shell);
        let changed = w.chat != item || w.cwd != cwd;
        if changed {
            w.chat = item.clone();
            w.cwd = cwd.clone();
            w.queued.clear();
            let (on, links) = core::chat_switches(item.as_ref().map(|i| i.id.as_str()));
            w.on = on;
            w.links = links;
        }
        changed
    });
    if changed {
        set_signal(shell, None, None, false);
    }
    // (the scenes' asks: signal-on and signal-links:off set the chat's switches; signal-stale:NAME marks a name
    // stale once it's found, as the Python scene's mark_stale)
    for ask in shell.scene.clone() {
        if !with(|w| w.queued.insert(format!("\u{1}{ask}"))) {
            continue;
        }
        match ask.as_str() {
            "signal-on" => set_signal(shell, Some(true), None, false),
            "signal-links:off" => set_signal(shell, None, Some(false), false),
            "signal-menu" => {
                let btn = shell.signal_btn.clone();
                glib::timeout_add_local_once(Duration::from_millis(400), move || btn.popup());
            }
            _ => {
                if let Some(name) = ask.strip_prefix("signal-pop:") {
                    if !scene_popover(shell, name) {
                        with(|w| w.queued.remove(&format!("\u{1}{ask}")));
                    }
                } else if let Some(name) = ask.strip_prefix("signal-stale:") {
                    let found = signal().is_some_and(|s| s.with(|st| st.refs.get(name).is_some_and(|r| r.found())));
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

/// A name's link's popover opened, as a click on it would (the scenes' signal-pop): false till its link's drawn.
fn scene_popover(shell: &Rc<Shell>, name: &str) -> bool {
    let Some(signal) = signal() else { return false };
    if signal.busy() || !signal.with(|s| s.refs.get(name).is_some_and(|r| r.status != "pending")) {
        return false;
    }
    let want = format!("{}{}", links::SCHEME, links::href(name, "").trim_start_matches(links::SCHEME).trim_end_matches('#'));
    let mut stack = vec![shell.chat.transcript.clone().upcast::<gtk::Widget>()];
    while let Some(w) = stack.pop() {
        if let Some(label) = w.downcast_ref::<gtk::Label>()
            && label.label().contains(&want)
            && label.is_mapped()
        {
            let text = label.text().to_string();
            let Some(at) = text.find(name) else { return false };
            let pos = label.layout().index_to_pos((at + name.len() / 2) as i32);
            let (ox, oy) = label.layout_offsets();
            let x = ox as f64 + pos.x() as f64 / gtk::pango::SCALE as f64;
            let y = oy as f64 + (pos.y() + pos.height()) as f64 / gtk::pango::SCALE as f64;
            with(|w| w.pointer = (x, y));
            let (label, shell, name) = (label.clone(), shell.clone(), name.to_owned());
            glib::timeout_add_local_once(Duration::from_millis(300), move || open_ref(&shell, &signal, &name, &label));
            return true;
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
    false
}

/// This chat's two switches (None: as they are), saved for the chat if save (set_signal): Signal made for its folder
/// if either's on (on alone: it looks names up; links alone: what's known is drawn), started or stopped, the replies
/// drawn again.
pub fn set_signal(shell: &Rc<Shell>, on: Option<bool>, links: Option<bool>, save: bool) {
    let (was_on, chat, cwd) = with(|w| (w.on && w.signal.as_ref().is_some_and(|s| !s.halted()), w.chat.clone(), w.cwd.clone()));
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
            toast(shell, &core::switched_toast(true, links, &[]), true);
        } else if !on && was_on {
            toast(shell, &core::switched_toast(false, links, &stopped), false);
        }
    }
    if let Some(s) = &signal {
        watch(shell, s);
    }
    sync_header(shell);
    shell.relink();
    shell.panel.pages.signal.changed(shell);
}

/// Each change Signal says drawn: the replies linked again, the page and the header button (once a frame or so).
fn watch(shell: &Rc<Shell>, signal: &Arc<Signal>) {
    let id = Arc::as_ptr(signal) as usize;
    if with(|w| w.watched == Some(id)) {
        return;
    }
    with(|w| w.watched = Some(id));
    let mut changes = signal.subscribe();
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        let mut seen_names = 0usize;
        while changes.changed().await.is_ok() {
            if with(|w| w.watched != Some(id)) {
                break;
            }
            let Some(shell) = weak.upgrade() else { break };
            glib::timeout_future(Duration::from_millis(120)).await;
            let _ = changes.borrow_and_update();
            let Some(signal) = with(|w| w.signal.clone()) else { continue };
            // (the replies drawn again only when what's known of the names changed: not for each status line)
            let names = signal.with(|s| {
                let mut h = 0usize;
                for (k, r) in &s.refs {
                    h = h.wrapping_mul(31).wrapping_add(k.len() + r.status.len() * 7 + r.locations.len());
                }
                h
            });
            if names != seen_names {
                seen_names = names;
                if with(|w| w.links) {
                    shell.relink();
                }
            }
            sync_header(&shell);
            shell.panel.pages.signal.changed(&shell);
            refresh_popover();
            window(&shell);
        }
    });
}

fn toast(shell: &Rc<Shell>, text: &str, show: bool) {
    let t = adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(4).build();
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
        line.append(&gtk::Label::builder().label(title).xalign(0.).hexpand(true).build());
        line.append(&switch);
        column.append(&line);
        switch
    };
    let show = row(&say("signal_menu.show_links", &[]), &say("signal_menu.show_links_detail", &[]));
    let run = row(&say("signal_menu.activate", &[]), &say("signal_menu.activate_detail", &[]));
    show.set_widget_name("signal-show");
    run.set_widget_name("signal-run");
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
    if let Some(pop) = btn.popover() {
        SYNCING.set(true);
        for (name, value) in [("signal-show", links), ("signal-run", on)] {
            if let Some(sw) = super::expand::find_named(&pop.clone().upcast(), name).and_downcast::<gtk::Switch>() {
                sw.set_active(value);
            }
        }
        SYNCING.set(false);
    }
    shell.panel.pages.signal.sync_master(on);
}

// ----------------------------------------------------------------------------------------- links in replies --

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
    if !show {
        return text.to_owned();
    }
    let found = signal.with(|s| links::links(s, text));
    links::linked_markdown(text, &found)
}

/// A Signal link's markup round its text (ref_markup): its tooltip, faint while it's looked up, grey when it isn't
/// found, amber and wavy when it's stale, its count after it when there are several. None for any other link.
pub fn link_tags(uri: &str) -> Option<(String, String)> {
    let (surface, _message) = links::decode(uri)?;
    let signal = signal()?;
    let (look, title, logo) = signal.with(|s| links::link_for(s, &surface, true).map(|(l, t, i, _)| (l, t, i)))?;
    let href = glib::markup_escape_text(uri);
    let tip = glib::markup_escape_text(&title);
    let (open, close) = match look {
        Look::Pending => ("<span alpha=\"55%\">".to_owned(), "</span>".to_owned()),
        Look::NotFound => (
            "<span foreground=\"#8a8a8a\" underline=\"single\" underline_color=\"#c0c0c0\">".to_owned(),
            "</span>".to_owned(),
        ),
        Look::Stale => (
            "<span foreground=\"#c27b00\" underline=\"error\" underline_color=\"#c27b00\">".to_owned(),
            "</span>".to_owned(),
        ),
        Look::Several(n) => (String::new(), format!("<sup><small>{n}</small></sup>")),
        Look::Found => (String::new(), String::new()),
    };
    let slot = if logo.is_some() { SLOT.to_string() } else { String::new() };
    Some((format!("{slot}<a href=\"{href}\" title=\"{tip}\">{open}"), format!("{close}</a>")))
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
                .and_then(|(name, _)| signal.with(|s| links::link_for(s, &name, true).and_then(|(_, _, i, _)| i)))
                .unwrap_or("code")
        })
        .collect();
    let metrics = label.pango_context().metrics(None, None);
    let px = (((metrics.ascent() + metrics.descent()) as f64 / gtk::pango::SCALE as f64) * 0.78).round().max(10.) as i32;
    let attrs = label.attributes().unwrap_or_default();
    for at in &slots {
        let w = (px + LOGO_GAP) * gtk::pango::SCALE;
        let rect = gtk::pango::Rectangle::new(0, -px * gtk::pango::SCALE, w, px * gtk::pango::SCALE);
        let mut shape = gtk::pango::AttrShape::new(&rect, &rect);
        shape.set_start_index(*at as u32);
        shape.set_end_index((*at + SLOT.len_utf8()) as u32);
        attrs.insert(shape);
    }
    label.set_attributes(Some(&attrs));
    let overlay = gtk::Overlay::builder().child(label).build();
    for (i, (at, logo)) in slots.iter().zip(logos).enumerate() {
        let image = ref_icon(logo);
        image.set_pixel_size(px);
        image.set_can_target(false);
        image.set_widget_name(&format!("logo:{i}:{at}"));
        image.set_halign(gtk::Align::Start);
        image.set_valign(gtk::Align::Start);
        overlay.add_overlay(&image);
    }
    let label2 = label.clone();
    overlay.connect_get_child_position(move |_, child| {
        let name = child.widget_name();
        let at: i32 = name.rsplit(':').next()?.parse().ok()?;
        let pos = label2.layout().index_to_pos(at);
        let (ox, oy) = label2.layout_offsets();
        let s = gtk::pango::SCALE as f64;
        let x = ox as f64 + pos.x() as f64 / s;
        let y = oy as f64 + pos.y() as f64 / s + (pos.height() as f64 / s - px as f64) / 2.;
        Some(gdk::Rectangle::new(x.round() as i32, y.round() as i32, px, px))
    });
    overlay.upcast()
}

/// A label with Signal links: the pointer followed (where a popover points; hover lights a Git row).
pub fn follow(label: &gtk::Label) {
    let motion = gtk::EventControllerMotion::new();
    motion.connect_motion(|ctl, x, y| {
        with(|w| w.pointer = (x, y));
        let uri = ctl.widget().and_downcast::<gtk::Label>().and_then(|l| l.current_uri()).map(|u| u.to_string());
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
    let (Some(shell), Some(signal)) = (shell(), signal()) else { return };
    let lit = uri
        .as_deref()
        .and_then(links::decode)
        .and_then(|(surface, _)| page::hover(&signal, &surface));
    match lit {
        Some((rev, sha)) => shell.panel.pages.git.hover(rev.as_deref(), sha.as_deref()),
        None => shell.panel.pages.git.hover(None, None),
    }
}

/// A Signal link clicked (open_ref): true if it was one.
pub fn activate(label: &gtk::Label, uri: &str) -> bool {
    let Some((surface, _message)) = links::decode(uri) else {
        return false;
    };
    let (Some(shell), Some(signal)) = (shell(), signal()) else {
        return true;
    };
    open_ref(&shell, &signal, &surface, label);
    true
}

fn open_ref(shell: &Rc<Shell>, signal: &Arc<Signal>, surface: &str, anchor: &gtk::Label) {
    match page::click(signal, surface) {
        Click::Nothing => {}
        Click::Open { path, line: _ } => super::files::open_file(anchor, &path),
        Click::Lookup => lookup_popover(shell, signal, surface, anchor),
        Click::Popover | Click::Schema => names_popover(shell, signal, surface, anchor),
        Click::Git { rev, sha, folder } => show_git(shell, rev, sha, folder),
        Click::Url(url) => {
            let _ = gtk::UriLauncher::new(&url).launch(anchor.root().and_downcast_ref::<gtk::Window>(), gtk::gio::Cancellable::NONE, |_| {});
        }
        Click::Card => show_ref(shell, surface),
        Click::CommitFirst => match page::commit_now(signal, surface) {
            Some(sha) => show_git(shell, None, Some(sha), None),
            None => lookup_popover(shell, signal, surface, anchor),
        },
    }
}

fn show_git(shell: &Rc<Shell>, rev: Option<String>, sha: Option<String>, folder: Option<String>) {
    shell.panel.show(Page::Git);
    if let Some(frame) = shell.panel.frame.get() {
        frame.slide.set_shown(true);
    }
    shell.panel.pages.git.focus(rev.as_deref(), sha.as_deref(), folder.as_deref());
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
    pop.popup();
}

/// The popover open now, drawn again as Signal's answer comes (a lookup popover's).
fn refresh_popover() {
    let Some(pop) = with(|w| w.popover.clone()) else { return };
    if let Some(redraw) = unsafe { pop.data::<Box<dyn Fn()>>("redraw") } {
        unsafe { (redraw.as_ref())() };
    }
}

/// A link's logo (widgets.RefIcon: schema/icons/links, in the text's colour): its SVG as a symbolic icon of the theme.
pub fn ref_icon(name: &str) -> gtk::Image {
    thread_local! {
        static READY: Cell<bool> = const { Cell::new(false) };
    }
    if !READY.get() {
        READY.set(true);
        let links = crate::app::icons_folder().join("links");
        let dir = std::env::temp_dir().join(format!("baude-link-icons-{}", std::process::id()));
        if std::fs::create_dir_all(&dir).is_ok()
            && let Ok(read) = std::fs::read_dir(&links)
        {
            for e in read.flatten() {
                let stem = e.path().file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let _ = std::fs::copy(e.path(), dir.join(format!("baude-link-{stem}-symbolic.svg")));
            }
            if let Some(display) = gdk::Display::default() {
                gtk::IconTheme::for_display(&display).add_search_path(&dir);
            }
        }
    }
    let file = match name {
        "pr_open" | "pr_merged" | "pr_closed" => "merge",
        "issue_closed" => "issue",
        other => other,
    };
    gtk::Image::from_icon_name(&format!("baude-link-{file}-symbolic"))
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

/// The names popover (RefPopover): its kind and name over icon buttons (its cluster, its database, Search again,
/// Open), its status line, a table of its places (each opens), and where it runs.
fn names_popover(shell: &Rc<Shell>, signal: &Arc<Signal>, surface: &str, anchor: &gtk::Label) {
    let Some(card) = page::card(signal, surface) else { return };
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
    if card.kube_context.is_some() {
        icon_button("baude-kube-symbolic", "Open this cluster in the Kubernetes view");
    }
    if card.schema {
        let b = icon_button("baude-db-symbolic", "Show it in its database's schema diagram");
        b.set_sensitive(false);
    }
    let again = icon_button("view-refresh-symbolic", &card.again_tip);
    let open = icon_button("baude-open-symbolic", &say("common.open", &[]));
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
            let row = gtk::Box::builder().spacing(8).margin_top(3).margin_bottom(3).margin_start(6).margin_end(6).build();
            if place.as_it_was {
                row.set_opacity(0.6);
            }
            row.append(&ref_icon(place.icon));
            let name = gtk::Label::builder()
                .label(&place.name)
                .xalign(0.)
                .width_chars(18)
                .max_width_chars(28)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .tooltip_text(&place.name)
                .build();
            let kind = gtk::Label::builder()
                .label(&place.kind)
                .xalign(0.)
                .width_chars(10)
                .max_width_chars(14)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["dim-label"])
                .build();
            let where_ = gtk::Label::builder()
                .label(&place.where_)
                .xalign(0.)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::Start)
                .tooltip_text(&place.full)
                .css_classes(["dim-label"])
                .build();
            row.append(&name);
            row.append(&kind);
            row.append(&where_);
            let item = gtk::ListBoxRow::builder().child(&row).activatable(true).build();
            item.set_widget_name(&format!("{}:{}", place.index, place.as_it_was));
            list.append(&item);
        }
        let (weak, signal2, surface2, anchor2) = (Rc::downgrade(shell), signal.clone(), surface.to_owned(), anchor.clone());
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
    let (w2, n2, p2) = (Rc::downgrade(shell), surface.to_owned(), pop.clone());
    open.connect_clicked(move |_| {
        p2.popdown();
        if let Some(shell) = w2.upgrade() {
            show_ref(&shell, &n2);
        }
    });
    pop.set_child(Some(&column));
    popup(&pop, anchor);
}

/// A place opened where it is now (open_location): lost, it's marked stale and said; As it was, the version read
/// when it was looked up.
fn open_location(shell: &Rc<Shell>, signal: &Arc<Signal>, surface: &str, index: usize, as_it_was: bool, anchor: &impl IsA<gtk::Widget>) {
    if as_it_was {
        toast(shell, "That version of the file wasn't kept", false);
        return;
    }
    match signal.open_location(surface, index) {
        Some((path, _line)) => super::files::open_file(anchor, &path),
        None => toast(shell, "The code there changed and this couldn't be found again", false),
    }
}

/// The lookup popover (LookupPopover): Looking it up… with a spinner, then Found with Open or Not found with Try
/// Again, drawn again as Signal's answer comes.
fn lookup_popover(shell: &Rc<Shell>, signal: &Arc<Signal>, surface: &str, anchor: &gtk::Label) {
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
    let actions = gtk::Box::builder().spacing(6).halign(gtk::Align::End).build();
    column.append(&title);
    column.append(&line);
    column.append(&actions);
    pop.set_child(Some(&column));
    let (weak, signal2, surface2, anchor2, pop2) = (Rc::downgrade(shell), signal.clone(), surface.to_owned(), anchor.clone(), pop.clone());
    let redraw: Box<dyn Fn()> = Box::new(move || {
        let state = page::lookup(&signal2, &surface2);
        title.set_markup(&state.title);
        status.set_label(&state.status);
        spinner.set_visible(state.busy);
        while let Some(c) = actions.first_child() {
            actions.remove(&c);
        }
        if let Some((label, opens)) = state.action {
            let b = gtk::Button::builder().label(&label).css_classes(["suggested-action"]).build();
            let (weak, signal3, surface3, anchor3, pop3) = (weak.clone(), signal2.clone(), surface2.clone(), anchor2.clone(), pop2.clone());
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
            let b = gtk::ToggleButton::builder().label(label).active(on).tooltip_text(tip).build();
            b.add_css_class("ref-option");
            row.append(&b);
            b
        };
        let options = [
            toggle(&opts.model, opts.reader, &say("signal.reader_tip", &[])),
            toggle(&say("signal.lsp", &[]), opts.lsp, &say("signal.lsp_tip", &[])),
            toggle(&say("lookup.tools", &[]), opts.tools, &say("signal.tools_tip", &[])),
        ];
        let master = gtk::Switch::builder()
            .hexpand(true)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Center)
            .tooltip_text(say("signal.this_chat", &[]))
            .build();
        row.append(&master);
        top.append(&row);
        let summary = gtk::Label::builder().xalign(0.).wrap(true).css_classes(["dim-label", "caption"]).build();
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
        };
        back.connect_clicked(move |_| stack.set_visible_child_name("list"));
        view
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
        let home = std::env::var("HOME").ok();
        let listing = page::listing(&signal, &chat, &want, home.as_deref());
        self.summary.set_label(&listing.summary);
        self.summary.set_tooltip_text(Some(&listing.glossary));
        self.summary.set_visible(true);
        self.empty.set_label(&say("signal.empty", &[]));
        self.empty.set_visible(!listing.any);
        self.again.set_sensitive(!listing.not_found.is_empty());
        for group in listing.groups {
            let heading = gtk::Label::builder().label(&group.title).xalign(0.).css_classes(["ref-kind"]).build();
            self.groups.append(&heading);
            let list = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .css_classes(["boxed-list"])
                .build();
            for r in group.rows {
                let line = gtk::Box::builder().spacing(8).margin_top(5).margin_bottom(5).margin_start(8).margin_end(8).build();
                let (icon, css) = page::status_icon(&r.status);
                let img = gtk::Image::from_icon_name(icon);
                if let Some(css) = css {
                    img.add_css_class(css);
                }
                line.append(&img);
                let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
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
                let row = gtk::ListBoxRow::builder().child(&line).activatable(true).tooltip_text(&r.tip).build();
                row.set_widget_name(&r.surface);
                list.append(&row);
            }
            let weak = Rc::downgrade(shell);
            list.connect_row_activated(move |_, row| {
                if let Some(shell) = weak.upgrade() {
                    shell.panel.pages.signal.show_card(&shell, &row.widget_name());
                }
            });
            self.groups.append(&list);
        }
        if let Some(current) = self.current.borrow().clone()
            && self.stack.visible_child_name().as_deref() == Some("detail")
        {
            self.fill_card(shell, &signal, &current);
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
        let Some(card) = page::card(signal, surface) else { return };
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
        if let Some(fields) = &card.inputs {
            if fields.is_empty() {
                body.append(&sel(&format!("<span alpha=\"60%\">{}</span>", say("signal_card.no_inputs", &[]))));
            } else {
                body.append(&gtk::Label::builder().label(say("signal_card.inputs", &[])).xalign(0.).css_classes(["ref-kind"]).build());
                let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
                for (name, ty, required, doc) in fields {
                    let e = |t: &str| glib::markup_escape_text(t).to_string();
                    let line = format!(
                        "<tt><b>{}</b></tt>{}{}{}",
                        e(name),
                        if ty.is_empty() { String::new() } else { format!("  <tt>{}</tt>", e(ty)) },
                        if *required { format!("  <span alpha=\"60%\">{}</span>", say("signal_card.required", &[])) } else { String::new() },
                        if doc.is_empty() { String::new() } else { format!("\n<span alpha=\"75%\">{}</span>", e(doc)) }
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
        if !card.places.is_empty() {
            body.append(&gtk::Label::builder().label(say("signal.locations", &[])).xalign(0.).css_classes(["ref-kind"]).build());
            let locs = gtk::Box::new(gtk::Orientation::Vertical, 2);
            for place in card.places.iter().filter(|p| !p.as_it_was) {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                let b = gtk::Button::builder()
                    .hexpand(true)
                    .tooltip_text(&place.full)
                    .css_classes(["flat", "ref-loc"])
                    .child(&gtk::Label::builder().label(&place.text).xalign(0.).ellipsize(gtk::pango::EllipsizeMode::Middle).build())
                    .build();
                let (weak, s2, n2, index) = (Rc::downgrade(shell), signal.clone(), surface.to_owned(), place.index);
                b.connect_clicked(move |b| {
                    if let Some(shell) = weak.upgrade() {
                        open_location(&shell, &s2, &n2, index, false, b);
                    }
                });
                row.append(&b);
                if card.places.iter().any(|p| p.as_it_was && p.index == place.index) {
                    let was = gtk::Button::builder()
                        .label("As it was")
                        .tooltip_text("Open the version that was read when it was looked up")
                        .css_classes(["flat"])
                        .build();
                    let (weak, s2, n2, index) = (Rc::downgrade(shell), signal.clone(), surface.to_owned(), place.index);
                    was.connect_clicked(move |b| {
                        if let Some(shell) = weak.upgrade() {
                            open_location(&shell, &s2, &n2, index, true, b);
                        }
                    });
                    row.append(&was);
                }
                locs.append(&row);
            }
            body.append(&locs);
            if let Some(read) = &card.read_from {
                let l = sel(&format!("<span alpha=\"60%\">{}</span>", glib::markup_escape_text(read)));
                l.add_css_class("caption");
                body.append(&l);
            }
        }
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
                if let (Some(shell), Some(r)) = (weak.upgrade(), s2.with(|s| s.refs.get(&n2).cloned()))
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
            button.connect_toggled(move |b| core::set_option(which, b.is_active()));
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
            if let Some(name) = ask.strip_prefix("signal-card:")
                && self.current.borrow().as_deref() != Some(name)
                && signal().is_some_and(|s| s.with(|st| st.refs.get(name).is_some_and(|r| r.status != "pending")))
            {
                self.show_card(shell, name);
            }
        }
        self.draw(shell);
    }
}
