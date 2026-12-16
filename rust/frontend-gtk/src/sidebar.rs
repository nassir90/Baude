//! The sessions sidebar (sessionsidebar.SessionSidebar): New session and its host, Open folder, Inbox, Meta, Shared,
//! search, the Hosts and Groups filters, and every chat grouped as client-core's `sidebar_groups` lists them.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

use client_core::{
    copy::say,
    desktop::{self, Dot, pick_filter},
    host_filter,
    state::{HostItem, SidebarGrouping},
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};

use crate::{
    app::{Shell, clicked},
    skin::RowInfo,
    widgets::px,
};

/// One row shown in the sidebar list: its model key, its ListBoxRow, and its tree-line anchor widget.
type ShownRow = (Built, gtk::ListBoxRow, Option<gtk::Widget>);
/// Cache key for a Bot's picture across the mesh: (host key, session id, picture mtime stamp).
type BotPictureKey = (String, String, String);

pub struct Sidebar {
    pub root: gtk::Box,
    pub(crate) new_btn: gtk::Button,
    /// The chats' list's scroller (the scroll fuzzer moves it).
    pub(crate) scroller: gtk::ScrolledWindow,
    /// New session's host: a button of the host's name opening the one host list (host_list), as the Hosts filter's.
    new_host: gtk::MenuButton,
    new_host_label: gtk::Label,
    /// The hosts New session can start on (key, name), in order, and the one picked.
    new_hosts: RefCell<Vec<(String, String)>>,
    new_picked: std::cell::Cell<usize>,
    inbox_row: gtk::Button,
    inbox_count: gtk::Label,
    meta_row: gtk::Button,
    shared_row: gtk::Button,
    search: gtk::SearchEntry,
    hosts_menu: gtk::MenuButton,
    pub(crate) groups_menu: gtk::MenuButton,
    list: gtk::ListBox,
    /// Hierarchy connector lines overlaid on `list` (pickers.TreeList).
    lines: gtk::DrawingArea,
    /// The top (New session, Open folder, the Inbox, the search): a skin's glass.
    pub(crate) top: gtk::Box,
    /// The rows as last shown, each chat's as a skin's cards need it (a folder's heading: None).
    rows: RefCell<Vec<(gtk::ListBoxRow, Option<RowInfo>)>>,
    /// The chats listed, in order, for a theme's scene's presents.
    chats: RefCell<Vec<(HostItem, String, bool)>>,
    /// Folded groups' keys (settings' collapsed_folders: Archived folded at first).
    folded: RefCell<BTreeSet<String>>,
    /// The rows listed, each with what it was drawn from and its tree-line anchor: a change redraws only what changed.
    shown: Rc<RefCell<Vec<ShownRow>>>,
    /// Update, at its foot, while a new version's there to restart onto (crate::app_update).
    pub(crate) update_bar: crate::app_update::Bar,
    /// Bot profile pictures fetched from their host over the mesh, cached by (host, session, mtime).
    bot_pictures: Rc<RefCell<HashMap<BotPictureKey, gdk::Texture>>>,
    /// In-flight `bot_picture` requests so a picture is asked of its host once while coming.
    bot_fetching: Rc<RefCell<HashSet<BotPictureKey>>>,
    /// Live Bot avatars waiting for a picture fetch to complete.
    bot_avatars: Rc<RefCell<HashMap<BotPictureKey, Vec<glib::WeakRef<adw::Avatar>>>>>,
}

/// A list's New … button: an icon and a word, flat (pickers.sidebar_action).
fn sidebar_action(icon: &str, text: &str, tip: &str) -> gtk::Button {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.append(&gtk::Image::from_icon_name(icon));
    line.append(&gtk::Label::builder().label(text).xalign(0.0).build());
    gtk::Button::builder()
        .child(&line)
        .tooltip_text(tip)
        .css_classes(["flat", "sidebar-action"])
        .build()
}

/// A filter's menu button beside the search: small, dim and flat (hostfilter.HostsFilter, quiet).
fn filter_button(tip: &str) -> gtk::MenuButton {
    gtk::MenuButton::builder()
        .valign(gtk::Align::Center)
        .tooltip_text(tip)
        .css_classes(["flat", "dim-label", "caption"])
        .build()
}

impl Sidebar {
    pub fn new() -> Self {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .width_request(250)
            .css_classes(["session-sidebar", "baude-sidebar"])
            .build();
        let top = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_start(8)
            .margin_end(8)
            .margin_top(8)
            .margin_bottom(4)
            .css_classes(["sidebar-top"])
            .build();
        let new_btn = sidebar_action(
            "document-new-symbolic",
            &say("sidebar.new_session", &[]),
            "Ctrl+N",
        );
        new_btn.set_hexpand(true);
        let new_host_label = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(14).build();
        let new_host_face = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        new_host_face.append(&new_host_label);
        new_host_face.append(&gtk::Image::from_icon_name("pan-down-symbolic"));
        let new_host = gtk::MenuButton::builder()
            .child(&new_host_face)
            .tooltip_text(say("sidebar.host_picker_tip", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["choice", "flat", "new-host"])
            .build();
        let new_row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        new_row.append(&new_btn);
        new_row.append(&new_host);
        top.append(&new_row);
        let inbox_line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        inbox_line.append(&gtk::Image::from_icon_name("mail-unread-symbolic"));
        inbox_line.append(
            &gtk::Label::builder()
                .label(say("inbox.title", &[]))
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        let inbox_count = gtk::Label::builder()
            .valign(gtk::Align::Center)
            .css_classes(["dim-label"])
            .visible(false)
            .build();
        inbox_line.append(&inbox_count);
        let inbox_row = gtk::Button::builder()
            .child(&inbox_line)
            .tooltip_text(say("inbox.tip", &[]))
            .margin_top(2)
            .css_classes(["flat", "sidebar-action"])
            .build();
        top.append(&inbox_row);
        let meta_row = sidebar_action(
            "baude-meta-symbolic",
            &say("meta_settings.title", &[]),
            &say("meta.row_tip", &[]),
        );
        meta_row.set_margin_top(2);
        top.append(&meta_row);
        let shared_row = sidebar_action(
            "text-x-generic-symbolic",
            &say("shared_docs.title", &[]),
            &say("shared_docs.row_tip", &[]),
        );
        shared_row.set_margin_top(2);
        top.append(&shared_row);
        let find_row = gtk::Box::builder().spacing(2).margin_top(6).build();
        let search = gtk::SearchEntry::builder()
            .placeholder_text(say("sidebar.search", &[]))
            .hexpand(true)
            .build();
        find_row.append(&search);
        top.append(&find_row);
        // (the Hosts and Groups filters centred under the search: owner, 2026-12-14)
        let filters = gtk::Box::builder().spacing(2).margin_top(2).halign(gtk::Align::Center).build();
        let hosts_menu = filter_button(&say("subscriptions.hosts", &[]));
        let groups_menu = filter_button(&say("sidebar.groups_tip", &[]));
        filters.append(&hosts_menu);
        filters.append(&groups_menu);
        top.append(&filters);
        root.append(&top);
        let top_box = top.clone();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["navigation-sidebar"])
            .build();
        let shown: Rc<RefCell<Vec<ShownRow>>> = Rc::default();
        let lines = gtk::DrawingArea::builder().can_target(false).build();
        {
            let shown_ref = Rc::clone(&shown);
            lines.set_draw_func(move |area, cr, _, _| {
                draw_tree_lines(&shown_ref.borrow(), area, cr);
            });
        }
        let list_overlay = gtk::Overlay::builder().child(&list).build();
        list_overlay.add_overlay(&lines);
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list_overlay)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        root.append(&scroller);
        let update_bar = crate::app_update::Bar::new();
        root.append(&update_bar.root);
        Self {
            update_bar,
            root,
            new_btn,
            scroller,
            new_host,
            new_host_label,
            new_hosts: RefCell::default(),
            new_picked: std::cell::Cell::new(0),
            inbox_row,
            inbox_count,
            meta_row,
            shared_row,
            search,
            hosts_menu,
            groups_menu,
            list,
            lines,
            top: top_box,
            rows: RefCell::default(),
            chats: RefCell::default(),
            folded: RefCell::new(BTreeSet::from(["archived".to_owned()])),
            shown,
            bot_pictures: Rc::default(),
            bot_fetching: Rc::default(),
            bot_avatars: Rc::default(),
        }
    }

    pub fn connect(&self, shell: &Rc<Shell>) {
        clicked(&self.new_btn, shell, |shell| {
            // (the folder read and let go first: new_chat sets it, BaudeInternal#663)
            let cwd = shell.cwd.borrow().clone();
            shell.new_chat(cwd)
        });
        clicked(&self.inbox_row, shell, |shell| shell.show_main("inbox"));
        clicked(&self.meta_row, shell, |shell| shell.show_main("meta"));
        clicked(&self.shared_row, shell, |shell| shell.show_main("shared"));
        let weak = Rc::downgrade(shell);
        self.search.connect_search_changed(move |search| {
            if let Some(shell) = weak.upgrade() {
                shell.view.borrow_mut().sidebar_query = search.text().into();
                shell.sidebar.fill(&shell);
            }
        });
        // (its list made as it opens, the one picked lit: a click picks it, the popover goes)
        let pop = gtk::Popover::new();
        self.new_host.set_popover(Some(&pop));
        let weak = Rc::downgrade(shell);
        pop.connect_show(move |pop| {
            let Some(shell) = weak.upgrade() else { return };
            let (items, picked) = {
                let hosts = shell.sidebar.new_hosts.borrow();
                let items = hosts
                    .iter()
                    .map(|(key, name)| crate::host_list::Item { key: key.clone(), name: name.clone(), icon: host_icon(&shell, key) })
                    .collect();
                (items, shell.sidebar.new_host().into_iter().collect::<Vec<_>>())
            };
            let (weak, pop_w) = (Rc::downgrade(&shell), pop.downgrade());
            let on_pick: Rc<dyn Fn(String, bool)> = Rc::new(move |key, _| {
                if let Some(pop) = pop_w.upgrade() {
                    pop.popdown();
                }
                if let Some(shell) = weak.upgrade() {
                    shell.sidebar.pick_new_host(&key);
                    shell.refresh();
                }
            });
            pop.set_child(Some(&crate::host_list::list(items, &picked, &say("subscriptions.search_hosts", &[]), false, on_pick)));
        });
        // (a right-click on it, or a press and hold: Activate / Deactivate another machine's host, Add Host…:
        // sessionsidebar.host_menu)
        let actions = gtk::gio::SimpleActionGroup::new();
        let toggle = gtk::gio::SimpleAction::new("toggle", None);
        let weak = Rc::downgrade(shell);
        toggle.connect_activate(move |_, _| {
            let Some(shell) = weak.upgrade() else { return };
            let Some(key) = shell.sidebar.new_host() else { return };
            let Some((off, name)) = shell.network.read(|app| {
                let r = app.hosts.remotes.get(&key)?;
                Some((!r.deactivated, r.label().unwrap_or(&r.key).to_owned()))
            }) else {
                return;
            };
            shell.network.deactivate(&key, off);
            let said = if off { "hosts.now_deactivated" } else { "hosts.now_activated" };
            crate::dialogs::toast(&shell.window, &say(said, &[("host", name.as_str().into())]));
            shell.refresh();
        });
        actions.add_action(&toggle);
        let add = gtk::gio::SimpleAction::new("add", None);
        let weak = Rc::downgrade(shell);
        add.connect_activate(move |_, _| {
            if let Some(shell) = weak.upgrade() {
                ask_add_host(&shell);
            }
        });
        actions.add_action(&add);
        self.new_host.insert_action_group("hostmenu", Some(&actions));
        let menu_at = {
            let weak = Rc::downgrade(shell);
            move |x: f64, y: f64| {
                let Some(shell) = weak.upgrade() else { return };
                let menu = gtk::gio::Menu::new();
                let other = shell.sidebar.new_host().and_then(|key| {
                    shell.network.read(|app| app.hosts.remotes.get(&key).filter(|r| !r.is_local()).map(|r| r.deactivated))
                });
                if let Some(deactivated) = other {
                    menu.append(Some(&say(if deactivated { "hosts.activate" } else { "hosts.deactivate" }, &[])), Some("hostmenu.toggle"));
                }
                let adding = gtk::gio::Menu::new();
                adding.append(Some(&say("sidebar.add_host", &[])), Some("hostmenu.add"));
                menu.append_section(None, &adding);
                let pop = gtk::PopoverMenu::from_model(Some(&menu));
                pop.set_has_arrow(false);
                pop.set_parent(&shell.sidebar.new_host);
                pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                pop.connect_closed(|pop| {
                    let pop = pop.clone();
                    glib::idle_add_local_once(move || pop.unparent());
                });
                pop.popup();
            }
        };
        let menu_at = Rc::new(menu_at);
        let right = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        right.set_propagation_phase(gtk::PropagationPhase::Capture);
        let at = Rc::clone(&menu_at);
        right.connect_pressed(move |g, _, x, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            at(x, y);
        });
        self.new_host.add_controller(right);
        // (touch only: a slow click with the mouse is a click, its list opened)
        let hold = gtk::GestureLongPress::builder().touch_only(true).build();
        hold.set_propagation_phase(gtk::PropagationPhase::Capture);
        let at = Rc::clone(&menu_at);
        hold.connect_pressed(move |g, x, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            at(x, y);
        });
        self.new_host.add_controller(hold);
        crate::row_menu::wire(shell, &self.list);
        let weak = Rc::downgrade(shell);
        self.list.connect_row_activated(move |_, row| {
            let Some(shell) = weak.upgrade() else { return };
            let item = unsafe {
                row.data::<HostItem>("item")
                    .map(|item| item.as_ref().clone())
            };
            if let Some(item) = item {
                shell.open(item);
            }
        });
    }

    /// The nth chat's row (of those listed, counting round) opened, as a click on it would (the scroll fuzzer's step).
    pub fn activate_nth(&self, n: u64) {
        let mut rows = Vec::new();
        let mut child = self.list.first_child();
        while let Some(widget) = child {
            if let Some(row) = widget.downcast_ref::<gtk::ListBoxRow>()
                // SAFETY: "item" is only set by Sidebar::row, always a HostItem.
                && unsafe { row.data::<HostItem>("item").is_some() }
            {
                rows.push(row.clone());
            }
            child = widget.next_sibling();
        }
        if !rows.is_empty() {
            rows[(n % rows.len() as u64) as usize].emit_activate();
        }
    }

    /// The open chat's row's menu, opened (the row-menu scene).
    pub fn open_row_menu(&self, shell: &Rc<crate::app::Shell>, nth: Option<usize>) {
        crate::row_menu::open_selected(shell, &self.list, nth);
    }

    /// Chats pointed out (Meta's highlight_chats): their rows in the accent till the next, changing nothing.
    pub fn mark(&self, chats: &[HostItem]) {
        for (_, row, _) in self.shown.borrow().iter() {
            // SAFETY: "item" is only set by Sidebar::row, always a HostItem.
            let item = unsafe { row.data::<HostItem>("item").map(|i| i.as_ref().clone()) };
            if item.is_some_and(|i| chats.contains(&i)) {
                row.add_css_class("accent");
            } else {
                row.remove_css_class("accent");
            }
        }
    }

    /// The host New session makes its chat on, as picked (None: this machine's).
    /// The host a new chat goes to picked (the New session row's host picker).
    pub fn pick_new_host(&self, host: &str) {
        let found = self.new_hosts.borrow().iter().position(|(key, _)| key == host);
        if let Some(at) = found {
            self.new_picked.set(at);
            self.show_new_host();
        }
    }

    /// The picked host's name on New session's host button.
    fn show_new_host(&self) {
        let name = self.new_hosts.borrow().get(self.new_picked.get()).map(|(_, name)| name.clone()).unwrap_or_default();
        self.new_host_label.set_label(&name);
    }

    /// The Hosts filter's menu, or New session's host picker, opened (the menu-hosts and menu-new-host scenes).
    pub fn open_hosts(&self, filter: bool) {
        if filter {
            self.hosts_menu.popup();
        } else {
            self.new_host.popup();
        }
    }

    pub fn new_host(&self) -> Option<String> {
        self.new_hosts.borrow().get(self.new_picked.get()).map(|(key, _)| key.clone())
    }

    /// What the main area shows: the Inbox's, Meta's or Shared's row lit while it's theirs.
    pub fn main_shown(&self, page: &str) {
        for (row, name) in [
            (&self.inbox_row, "inbox"),
            (&self.meta_row, "meta"),
            (&self.shared_row, "shared"),
        ] {
            if page == name {
                row.add_css_class("current");
            } else {
                row.remove_css_class("current");
            }
        }
    }

    pub fn refresh(&self, shell: &Rc<Shell>) {
        self.fill_hosts(shell);
        self.fill_filters(shell);
        self.fill(shell);
    }

    /// New session's host picker: this machine first (local), then each host reached.
    fn fill_hosts(&self, shell: &Rc<Shell>) {
        let hosts: Vec<(String, String)> = shell
            .network
            .read(|app| host_filter::host_list(app, host_filter::Listed::Reached))
            .into_iter()
            .map(|h| (h.remote, h.name))
            .collect();
        if *self.new_hosts.borrow() == hosts {
            return;
        }
        let picked = self.new_host();
        let at = picked.and_then(|picked| hosts.iter().position(|(key, _)| *key == picked)).unwrap_or(0);
        *self.new_hosts.borrow_mut() = hosts;
        self.new_picked.set(at);
        self.show_new_host();
    }

    /// The Hosts and Groups filters: click picks one, Shift/Ctrl/⌘-click adds, none picked is all.
    fn fill_filters(&self, shell: &Rc<Shell>) {
        let (hosts, groups) = shell.network.read(|app| {
            let hosts: Vec<(String, String, bool)> = host_filter::host_list(app, host_filter::Listed::WithChats)
                .into_iter()
                .map(|h| (h.remote.clone(), h.name.clone(), h.local()))
                .collect();
            (hosts, app.hosts.groups())
        });
        // (and the groups made, empty or not, and those chats were put in: Move to Group's)
        let groups = {
            let settings = shell.settings.current();
            let mut all: BTreeSet<String> = groups.into_iter().collect();
            all.extend(settings.group_names.clone().unwrap_or_default());
            all.extend(settings.chat_groups.clone().unwrap_or_default().into_values().filter(|g| !g.is_empty()));
            all.into_iter().collect::<Vec<_>>()
        };
        let view = shell.view.borrow();
        let label = |picked: &BTreeSet<String>, names: &BTreeMap<String, String>, all: &str| {
            if picked.is_empty() {
                all.to_owned()
            } else {
                picked
                    .iter()
                    .map(|key| names.get(key).cloned().unwrap_or_else(|| key.clone()))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        };
        let host_names: BTreeMap<_, _> = hosts
            .iter()
            .map(|(k, n, _)| (k.clone(), n.clone()))
            .collect();
        self.hosts_menu.set_label(&label(
            &view.sidebar_hosts,
            &host_names,
            &say("subscriptions.all_hosts", &[]),
        ));
        let group_names: BTreeMap<_, _> = groups.iter().map(|g| (g.clone(), g.clone())).collect();
        self.groups_menu.set_label(&label(
            &view.sidebar_groups,
            &group_names,
            &say("sidebar.all_groups", &[]),
        ));
        let key = (
            hosts
                .iter()
                .map(|(k, n, _)| format!("{k}{n}"))
                .collect::<Vec<_>>(),
            groups.clone(),
            view.sidebar_hosts.clone(),
            view.sidebar_groups.clone(),
            view.sidebar_grouping,
        );
        drop(view);
        if !shell_changed(shell, "sidebar-filters", &key) {
            return;
        }
        let host_items: Vec<(String, String, &str)> = hosts
            .into_iter()
            .map(|(key, name, mine)| {
                (
                    key,
                    name,
                    if mine {
                        "computer-symbolic"
                    } else {
                        "network-server-symbolic"
                    },
                )
            })
            .collect();
        self.hosts_menu.set_popover(Some(&filter_popover(
            shell,
            host_items,
            &say("subscriptions.search_hosts", &[]),
            true,
        )));
        let group_items = groups
            .into_iter()
            .map(|group| (group.clone(), group, "folder-symbolic"))
            .collect();
        self.groups_menu.set_popover(Some(&filter_popover(
            shell,
            group_items,
            &say("sidebar.search_groups", &[]),
            false,
        )));
    }

    /// The chats, grouped: folder headings (the window's folder's in the accent), each chat a row with its dot.
    pub fn fill(&self, shell: &Rc<Shell>) {
        let here = shell.here_folder();
        let view = shell.view.borrow();
        let folded = self.folded.borrow().clone();
        let searching = !view.sidebar_query.trim().is_empty();
        drop(view);
        let pending = shell.pending_child();
        let meta_chat = shell.meta.chat();
        let meta_chats = shell.settings.current().meta_chats.unwrap_or_default();
        let view = shell.view.borrow();
        // (the chat a call goes on in: its waves, BaudeInternal#667)
        let voice_on = shell.voice_owner();
        let rows: Vec<Built> = shell.network.read(|app| {
            let mut built = Vec::new();
            let mut groups = desktop::sidebar_groups(app, &view, here.as_ref(), &[]);
            // (Meta's own conversations: its page's, not the left bar's)
            desktop::hide_meta_chats(&mut groups, meta_chat.as_ref(), &meta_chats);
            // (a right-click → New session being written: grey where it'll be, under its parent)
            if let Some((parent, typed)) = &pending {
                desktop::place_pending(&mut groups, parent, typed);
            }
            for group in groups {
                let shut = folded.contains(&group.key) && !searching;
                if !group.bots {
                    built.push(Built::Header {
                        key: group.key.clone(),
                        title: group.title.clone(),
                        tooltip: group.tooltip.clone(),
                        current: group.current,
                        folded: shut,
                        start_in: group.start_in.clone(),
                    });
                }
                if shut && !group.bots {
                    continue;
                }
                for row in group.rows {
                    // (a Bot at the top is a Bot's row; one under another Bot, a sub-bot, keeps a chat's row, its
                    // indent and the line to it, with its picture beside its name)
                    let a_bot = row.chat.bot.as_ref().and_then(Option::as_ref);
                    let is_bot = (group.bots && row.depth == 0) || row.bot_row();
                    let picture = a_bot
                        .filter(|_| is_bot || row.depth > 0)
                        .and_then(|b| b.picture.as_ref()?.as_ref())
                        .map(|p| p.to_string());
                    let sub_bot = a_bot.is_some() && row.depth > 0;
                    built.push(Built::Chat {
                        item: row.item(),
                        title: desktop::chat_title(&row.chat),
                        bot: is_bot,
                        sub_bot,
                        picture,
                        depth: row.depth,
                        dot: row.dot,
                        dead: row.dead,
                        asleep: row.asleep,
                        tooltip: row.chat.cwd.clone().flatten().unwrap_or_default(),
                        voice: voice_on.as_ref() == Some(&row.item()),
                    });
                }
            }
            built
        });
        let selected = view.selected_chat.clone();
        let query = view.sidebar_query.clone();
        drop(view);
        // (the search's words too: the same rows shaded for other words)
        // (the chats open in the window's other panes: each marked open too, the active one's selected)
        let open: Vec<HostItem> = shell.well_panes.borrow().values().filter_map(|w| w.chat.clone()).collect();
        if !shell_changed(shell, "sidebar", (&rows, &selected, &query, &open)) {
            return;
        }
        // (only the rows that changed drawn again, where they are: the list drawn from scratch took a third of a
        // second with a few hundred chats, on every dot that changed, and put the scroll back where it was before)
        let mut shown = self.shown.borrow_mut();
        let same = |(was, now): (&ShownRow, &Built)| was.0 == *now;
        let head = shown
            .iter()
            .zip(&rows)
            .take_while(|pair| same(*pair))
            .count();
        let tail = shown[head..]
            .iter()
            .rev()
            .zip(rows[head..].iter().rev())
            .take_while(|pair| same(*pair))
            .count();
        let gone = head..shown.len() - tail;
        for (_, row, _) in shown.drain(gone) {
            self.list.remove(&row);
        }
        let new: Vec<ShownRow> = rows[head..rows.len() - tail]
            .iter()
            .map(|built| {
                let (row, anchor) = self.row(shell, built.clone());
                (built.clone(), row, anchor)
            })
            .collect();
        for (at, (_, row, _)) in new.iter().enumerate() {
            self.list.insert(row, (head + at) as i32);
        }
        shown.splice(head..head, new);
        let current = shown.iter().find_map(|(built, row, _)| {
            matches!(built, Built::Chat { item, .. } if selected.as_ref() == Some(item))
                .then(|| row.clone())
        });
        // (the search's words shaded where they are in each name, kept rows' too: chatfind.shade_found)
        for (built, row, _) in shown.iter() {
            if let Built::Chat { item, .. } = built {
                shade_found(row.upcast_ref(), &query);
                if open.contains(item) && selected.as_ref() != Some(item) {
                    row.add_css_class("open-in-pane");
                } else {
                    row.remove_css_class("open-in-pane");
                }
            }
        }
        drop(shown);
        if self.list.selected_row() != current {
            self.list.select_row(current.as_ref());
        }
        self.lines.queue_draw();
        // (what Meta pointed out still marked on the rows drawn again)
        self.mark(&shell.meta.marked.borrow());
        let lines = self.lines.clone();
        glib::idle_add_local_once(move || lines.queue_draw());
        // (each row as a skin's cards need it, and the chats for a scene's presents: skin::dress_sidebar)
        let (dressed, chats) = {
            let shown = self.shown.borrow();
            let dressed = shown
                .iter()
                .map(|(built, row, _)| {
                    let info = match built {
                        // (the grey row of a New session not sent yet: on no card)
                        Built::Chat { item, .. } if item.id.is_empty() => None,
                        Built::Chat { item, bot, dead, depth, .. } => {
                            Some(RowInfo { id: item.id.clone(), bot: *bot, dead: *dead, depth: *depth })
                        }
                        Built::Header { .. } => None,
                    };
                    (row.clone(), info)
                })
                .collect();
            let chats = shown
                .iter()
                .filter_map(|(built, _, _)| match built {
                    Built::Chat { item, .. } if item.id.is_empty() => None,
                    Built::Chat { item, title, bot, .. } => Some((item.clone(), title.clone(), *bot)),
                    Built::Header { .. } => None,
                })
                .collect();
            (dressed, chats)
        };
        *self.rows.borrow_mut() = dressed;
        *self.chats.borrow_mut() = chats;
        self.dress();
        let asks = shell.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .flat_map(|remote| remote.inbox.iter())
                .filter(|ask| ask.status == client_core::wire::types::InboxAskStatus::Waiting)
                .count()
        });
        self.inbox_count.set_visible(asks > 0);
        self.inbox_count.set_text(&asks.to_string());
    }

    /// Fetch a Bot's profile picture from its host over the mesh and apply it to `avatar` (cached by host, session, mtime).
    pub fn load_bot_picture(
        &self,
        shell: &Rc<Shell>,
        host: &str,
        session: &str,
        stamp: &str,
        avatar: &adw::Avatar,
    ) {
        let key: BotPictureKey = (host.to_owned(), session.to_owned(), stamp.to_owned());
        if let Some(tex) = self.bot_pictures.borrow().get(&key) {
            avatar.set_custom_image(Some(tex));
            return;
        }
        self.bot_avatars
            .borrow_mut()
            .entry(key.clone())
            .or_default()
            .push(avatar.downgrade());
        if !self.bot_fetching.borrow_mut().insert(key.clone()) {
            return;
        }
        let Some(client) = shell.network.client(host) else {
            self.bot_fetching.borrow_mut().remove(&key);
            return;
        };
        let pictures = Rc::clone(&self.bot_pictures);
        let fetching = Rc::clone(&self.bot_fetching);
        let avatars = Rc::clone(&self.bot_avatars);
        let sid = session.to_owned();
        let task = tokio::spawn(async move { client.bot_picture(&sid).await });
        glib::spawn_future_local(async move {
            let result = task.await;
            fetching.borrow_mut().remove(&key);
            let waiting = avatars.borrow_mut().remove(&key).unwrap_or_default();
            if let Ok(Ok(Some(png))) = result
                && let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from(&png))
            {
                pictures.borrow_mut().insert(key, tex.clone());
                for weak in waiting {
                    if let Some(avatar) = weak.upgrade() {
                        avatar.set_custom_image(Some(&tex));
                    }
                }
            }
        });
    }

    /// A row of the list: a folder's heading or a chat, paired with its tree-line anchor widget.
    fn row(&self, shell: &Rc<Shell>, built: Built) -> (gtk::ListBoxRow, Option<gtk::Widget>) {
        match built {
            Built::Header {
                key,
                title,
                tooltip,
                current: here,
                folded,
                start_in,
            } => {
                let header = group_header(&title, &tooltip, here, folded);
                // (its +: a new chat in the folder, on its host: sessionsidebar.header_row)
                let mine = start_in
                    .as_ref()
                    .is_some_and(|(host, _)| shell.is_here(host));
                if let Some((host, folder)) =
                    start_in.filter(|(_, folder)| !mine || Path::new(folder).is_dir())
                {
                    let tip = if mine {
                        say(
                            "sidebar.new_session_in",
                            &[("folder", tooltip.as_str().into())],
                        )
                    } else {
                        say(
                            "sidebar.new_session_in_on",
                            &[
                                ("folder", tooltip.as_str().into()),
                                ("host", shell.host_name(&host).into()),
                            ],
                        )
                    };
                    let plus = gtk::Button::builder()
                        .icon_name("list-add-symbolic")
                        .tooltip_text(tip)
                        .css_classes(["flat", "sidebar-plus"])
                        .build();
                    let weak = Rc::downgrade(shell);
                    plus.connect_clicked(move |_| {
                        if let Some(shell) = weak.upgrade() {
                            shell.new_chat_on(&host, PathBuf::from(&folder));
                        }
                    });
                    header.0.append(&plus);
                }
                let row = gtk::ListBoxRow::builder()
                    .child(&header.0)
                    .activatable(false)
                    .selectable(false)
                    .build();
                let weak = Rc::downgrade(shell);
                header.1.connect_clicked(move |_| {
                    if let Some(shell) = weak.upgrade() {
                        {
                            let mut folded = shell.sidebar.folded.borrow_mut();
                            if !folded.remove(&key) {
                                folded.insert(key.clone());
                            }
                        }
                        shell.sidebar.fill(&shell);
                    }
                });
                (row, None)
            }
            Built::Chat {
                item,
                title,
                bot,
                sub_bot,
                picture,
                depth,
                dot,
                dead,
                asleep,
                tooltip,
                voice,
            } => {
                let (row, anchor) = if bot {
                    let (row, avatar, frame) = bot_row(&title, dot, asleep);
                    if let Some(stamp) = picture.as_deref() {
                        self.load_bot_picture(shell, &item.host, &item.id, stamp, &avatar);
                    }
                    (row, frame.upcast::<gtk::Widget>())
                } else if sub_bot {
                    let (row, anchor, avatar) = sub_bot_row(&title, depth, dot, dead, asleep);
                    if let Some(stamp) = picture.as_deref() {
                        self.load_bot_picture(shell, &item.host, &item.id, stamp, &avatar);
                    }
                    (row, anchor)
                } else {
                    chat_row(&title, depth, dot, dead, asleep)
                };
                if !tooltip.is_empty() {
                    row.set_tooltip_text(Some(&format!("{title}\n{tooltip}")));
                }
                if voice {
                    voice_mark(&row);
                }
                // (a right-click → New session not sent yet, desktop::place_pending: grey, there to see, nothing to
                // open or right-click till it's a chat)
                if item.id.is_empty() {
                    row.add_css_class("dim-label");
                    row.set_activatable(false);
                    row.set_selectable(false);
                    row.set_focusable(false);
                    return (row, Some(anchor));
                }
                crate::row_menu::mark(&row, &item);
                unsafe { row.set_data("item", item) };
                // SAFETY: "depth" is only set here and read by row_menu, always a usize.
                unsafe { row.set_data("depth", depth) };
                (row, Some(anchor))
            }
        }
    }
}

impl Sidebar {
    /// The rows drawn as a theme's skin's cards, or as Baude's own (skin::dress_sidebar).
    pub fn dress(&self) {
        crate::skin::dress_sidebar(
            &self.rows.borrow(),
            &self.inbox_row,
            &self.top,
            !self.search.text().trim().is_empty(),
        );
    }

    /// The sidebar's top chats (14 at most) for a theme's scene's presents.
    pub fn scene_items(&self) -> Vec<baude_scene::Item> {
        self.chats
            .borrow()
            .iter()
            .take(14)
            .map(|(item, title, bot)| baude_scene::Item {
                key: item.id.clone(),
                label: title.clone(),
                kind: if *bot { "bot" } else { "chat" }.into(),
            })
            .collect()
    }

    /// The chat a present was made for.
    pub fn scene_item(&self, key: &str) -> Option<HostItem> {
        self.chats
            .borrow()
            .iter()
            .find(|(item, _, _)| item.id == key)
            .map(|(item, _, _)| item.clone())
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Built {
    Header {
        key: String,
        title: String,
        tooltip: String,
        current: bool,
        folded: bool,
        start_in: Option<(String, String)>,
    },
    Chat {
        item: HostItem,
        title: String,
        bot: bool,
        /// A Bot under another Bot: a chat's row, with its picture.
        sub_bot: bool,
        picture: Option<String>,
        depth: usize,
        dot: Dot,
        dead: bool,
        asleep: bool,
        tooltip: String,
        /// A call goes on in it (BaudeInternal#667): its waves, in the accent.
        voice: bool,
    },
}

use std::hash::Hash;

fn shell_changed(shell: &Shell, part: &'static str, what: impl Hash) -> bool {
    shell.changed(part, what)
}

/// A group's heading: its name small and faint (the window's folder's in the accent), an arrow beside it that folds
/// it, shown while the pointer's near or while it's folded (markdownview.group_header).
pub fn group_header(
    title: &str,
    tooltip: &str,
    current: bool,
    folded: bool,
) -> (gtk::Box, gtk::Button) {
    let header = gtk::Box::builder()
        .spacing(2)
        .margin_top(px("rows.header-top"))
        .margin_start(px("rows.header-start"))
        .css_classes(["sidebar-header"])
        .build();
    let name = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .tooltip_text(if tooltip.is_empty() { title } else { tooltip })
        .css_classes(["sidebar-folder"])
        .build();
    if current {
        name.add_css_class("current");
    }
    header.append(&name);
    let arrow = gtk::Button::builder()
        .valign(gtk::Align::Center)
        .icon_name(if folded {
            "pan-end-symbolic"
        } else {
            "pan-down-symbolic"
        })
        .tooltip_text(say(
            if folded {
                "common.expand"
            } else {
                "common.collapse"
            },
            &[],
        ))
        .css_classes(["flat", "folder-arrow"])
        .build();
    if folded {
        arrow.add_css_class("collapsed");
    }
    header.append(&arrow);
    header.append(&gtk::Box::builder().hexpand(true).build());
    let near = gtk::EventControllerMotion::new();
    let weak = header.downgrade();
    near.connect_enter(move |_, _, _| {
        if let Some(header) = weak.upgrade() {
            header.add_css_class("hover");
        }
    });
    let weak = header.downgrade();
    near.connect_leave(move |_| {
        if let Some(header) = weak.upgrade() {
            header.remove_css_class("hover");
        }
    });
    header.add_controller(near);
    (header, arrow)
}

/// A chat's dot: working, waiting, done; none while it's inactive (sessionsidebar.StatusDot).
pub(crate) fn status_dot(dot: Dot) -> gtk::Image {
    let image = gtk::Image::builder()
        .icon_name("baude-dot-symbolic")
        .valign(gtk::Align::Center)
        .css_classes(["status-dot", dot.css()])
        .visible(dot != Dot::Inactive)
        .build();
    if dot == Dot::Working {
        pulse(&image);
    }
    image.set_tooltip_text(Some(&match dot {
        Dot::Working => say("common.working", &[]),
        Dot::Waiting => say("asks.waiting", &[]),
        Dot::Done => say("sidebar.finished", &[]),
        Dot::Inactive => "Inactive".into(),
    }));
    image
}

/// Hierarchy connector lines for nested sidebar rows (pickers.TreeList): one joined L-shaped line per parent,
/// down from under the parent's anchor to its last visible child's middle, then a corner across to it.
fn draw_tree_lines(
    shown: &[ShownRow],
    area: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
) {
    let rows: Vec<TreeRow> = shown
        .iter()
        .map(|(built, row, anchor)| TreeRow {
            depth: match built {
                Built::Header { .. } => None,
                Built::Chat { depth, .. } => Some(*depth),
            },
            drawable: row.is_drawable(),
            anchor: anchor.clone(),
        })
        .collect();
    draw_tree(&rows, area, cr);
}

/// A row of a tree list as its lines need it: its depth (None: a heading, which ends every branch), whether it's
/// drawn, and the widget its line hangs from and reaches (the sidebar's title, the Inbox's first line).
pub struct TreeRow {
    pub depth: Option<usize>,
    pub drawable: bool,
    pub anchor: Option<gtk::Widget>,
}

/// A tree list's lines, in area (over the rows): the sidebar's and the Inbox's (pickers.TreeList).
pub fn draw_tree(rows: &[TreeRow], area: &gtk::DrawingArea, cr: &gtk::cairo::Context) {
    const LINE_X: f32 = 5.0;
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut last_child: BTreeMap<usize, usize> = BTreeMap::new();
    for (idx, row) in rows.iter().enumerate() {
        let Some(depth) = row.depth else {
            stack.clear();
            continue;
        };
        while stack.last().is_some_and(|(d, _)| *d >= depth) {
            stack.pop();
        }
        if depth > 0
            && let Some(&(_, parent_idx)) = stack.last()
            && row.drawable
            && rows[parent_idx].drawable
        {
            last_child.insert(parent_idx, idx);
        }
        stack.push((depth, idx));
    }
    for (parent_idx, child_idx) in last_child {
        let (Some(p_anchor), Some(c_anchor)) = (&rows[parent_idx].anchor, &rows[child_idx].anchor) else {
            continue;
        };
        // (where they are in the drawing area's own space, the lines' own: the list's is offset by its padding, and the
        // corner met its row 6 px above its text's middle, BaudeInternal#659)
        let (Some(pb), Some(cb)) = (p_anchor.compute_bounds(area), c_anchor.compute_bounds(area)) else {
            continue;
        };
        let x = (pb.x() + LINE_X).round() as f64;
        let top = (pb.y() + pb.height() + 1.0).round() as f64;
        let mid = (cb.y() + cb.height() / 2.0).round() as f64;
        let end = (cb.x() - 4.0).round() as f64;
        if mid <= top || end <= x {
            continue;
        }
        // (in the ink of the row it reaches, not the list's: on a skin's card, white say, the list's light ink at a
        // third was all but invisible; the card's own text colour reads on the card)
        // (a sub-Bot's picture has its own ink, near white: its row's instead)
        let color = if c_anchor.is::<adw::Avatar>() {
            c_anchor.parent().map_or_else(|| c_anchor.color(), |p| p.color())
        } else {
            c_anchor.color()
        };
        cr.set_source_rgba(
            f64::from(color.red()),
            f64::from(color.green()),
            f64::from(color.blue()),
            f64::from(color.alpha()) * 0.35,
        );
        cr.rectangle(x, top, 1.0, mid - top + 1.0);
        cr.rectangle(x + 1.0, mid, end - x - 1.0, 1.0);
        let _ = cr.fill();
    }
}

/// The first label in a row (its name) with query's words shaded where they are, in the found.match tint, as Python's
/// shade_found; none, its shading gone.
fn shade_found(row: &gtk::Widget, query: &str) {
    let mut stack = vec![row.clone()];
    let label = loop {
        let Some(w) = stack.pop() else { return };
        if let Ok(label) = w.clone().downcast::<gtk::Label>() {
            break label;
        }
        // (a picture's initials aren't its name)
        if w.is::<adw::Avatar>() {
            continue;
        }
        let mut child = w.last_child();
        while let Some(c) = child {
            child = c.prev_sibling();
            stack.push(c);
        }
    };
    let found = if query.trim().is_empty() { Vec::new() } else { client_core::find::occurrences(&label.text(), query.trim()) };
    if found.is_empty() {
        label.set_attributes(None);
        return;
    }
    let [r, g, b, a] = crate::widgets::token_color("found.match").unwrap_or([0xff, 0xc8, 0x00, 89]);
    let attrs = gtk::pango::AttrList::new();
    for (start, end) in found {
        let mut bg = gtk::pango::AttrColor::new_background(u16::from(r) * 257, u16::from(g) * 257, u16::from(b) * 257);
        bg.set_start_index(start as u32);
        bg.set_end_index(end as u32);
        attrs.insert(bg);
        let mut alpha = gtk::pango::AttrInt::new_background_alpha(u16::from(a) * 257);
        alpha.set_start_index(start as u32);
        alpha.set_end_index(end as u32);
        attrs.insert(alpha);
    }
    label.set_attributes(Some(&attrs));
}

/// Title ··· [dot], one line; a chat another started, nested under it (SessionSidebar.session_row).
pub fn chat_row(
    title: &str,
    depth: usize,
    dot: Dot,
    dead: bool,
    asleep: bool,
) -> (gtk::ListBoxRow, gtk::Widget) {
    let line = gtk::Box::builder()
        .spacing(px("rows.gap"))
        .margin_start(px("rows.start") + depth as i32 * px("rows.indent"))
        .margin_end(px("rows.end"))
        .build();
    // (a title too long for the row fades out where it's cut: pickers.FadeLabel, never "…")
    let label = crate::fade_label::FadeLabel::new(title);
    if depth > 0 {
        label.add_css_class("fork-title");
    }
    line.append(&label);
    if dead {
        let cloud = gtk::Image::from_icon_name("baude-no-connection-symbolic");
        cloud.set_tooltip_text(Some(&say("sidebar.no_connection", &[])));
        cloud.add_css_class("dim-label");
        line.append(&cloud);
    }
    if asleep {
        // (greyed as a whole, title to dot, as the theme dims what's inactive)
        line.add_css_class("dim-label");
        line.append(&asleep_icon());
    }
    line.append(&status_dot(dot));
    let row = gtk::ListBoxRow::builder()
        .child(&line)
        .css_classes(["chat-row"])
        .build();
    if depth > 0 {
        row.add_css_class("sub-row");
    }
    (row, label.upcast())
}

/// A sub-bot, a Bot under another Bot (one promoted from its chat): a chat's row, indented with the tree's line to
/// it, its picture (its initials till it has one) small before its name.
pub fn sub_bot_row(
    title: &str,
    depth: usize,
    dot: Dot,
    dead: bool,
    asleep: bool,
) -> (gtk::ListBoxRow, gtk::Widget, adw::Avatar) {
    let (row, _label) = chat_row(title, depth, dot, dead, asleep);
    let avatar = adw::Avatar::builder().size(px("gap.sub-avatar")).text(title).show_initials(true).build();
    avatar.set_valign(gtk::Align::Center);
    if let Some(line) = row.child().and_downcast::<gtk::Box>() {
        line.prepend(&avatar);
    }
    row.add_css_class("sub-bot-row");
    // (its tree lines hang from its picture, and its parent's reaches it there: from its name, after the picture, the
    // line down to its own chats (indented less than that) would run backwards, and wasn't drawn)
    (row, avatar.clone().upcast(), avatar)
}

/// A chat a call goes on in (BaudeInternal#667): its waves in the accent before its dot, wherever the window's looking.
fn voice_mark(row: &gtk::ListBoxRow) {
    let waves = gtk::Image::from_icon_name("audio-volume-high-symbolic");
    waves.add_css_class("accent");
    waves.set_tooltip_text(Some(&say("voice.on_here_tip", &[])));
    // (the row's line: its last child its dot)
    let mut line = row.child();
    while let Some(w) = line.clone() {
        if let Some(b) = w.downcast_ref::<gtk::Box>()
            && b.orientation() == gtk::Orientation::Horizontal
        {
            b.insert_child_after(&waves, b.last_child().and_then(|d| d.prev_sibling()).as_ref());
            return;
        }
        line = w.first_child();
    }
}

/// The zzz of a chat whose subscription is disabled (BaudeInternal#625), muted with the row it's on.
fn asleep_icon() -> gtk::Image {
    let zzz = gtk::Image::from_icon_name("baude-sleeping-symbolic");
    zzz.set_tooltip_text(Some(&say("sidebar.subscription_disabled", &[])));
    zzz
}

/// A Bot: twice a chat's height, its picture (its initials till it has one) and its name (SessionSidebar.bot_row).
pub fn bot_row(name: &str, dot: Dot, asleep: bool) -> (gtk::ListBoxRow, adw::Avatar, gtk::Overlay) {
    let line = gtk::Box::builder()
        .spacing(px("gap.avatar-gap"))
        .margin_start(px("rows.bot-start"))
        .margin_end(px("rows.end"))
        .build();
    let avatar = adw::Avatar::builder()
        .size(px("gap.avatar"))
        .text(name)
        .show_initials(true)
        .build();
    // (the frame hugs the picture, so its shade sits on it: stretched to the row's height, it ringed it)
    let frame = gtk::Overlay::builder()
        .child(&avatar)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Start)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["picture-frame"])
        .build();
    let shade = gtk::Box::builder()
        .can_target(false)
        .css_classes(["picture-shade"])
        .build();
    frame.add_overlay(&shade);
    line.append(&frame);
    line.append(
        &{
            let l = crate::fade_label::FadeLabel::new(name);
            l.set_valign(gtk::Align::Center);
            l.label().add_css_class("bot-name");
            l
        },
    );
    if asleep {
        // (greyed as a whole, title to dot, as the theme dims what's inactive)
        line.add_css_class("dim-label");
        line.append(&asleep_icon());
    }
    line.append(&status_dot(dot));
    let row = gtk::ListBoxRow::builder()
        .child(&line)
        .css_classes(["chat-row", "bot-row"])
        .build();
    (row, avatar, frame)
}

/// A filter's list: a search over it, each item its icon and name, lit while it's picked. A click picks it alone;
/// Shift, Ctrl or ⌘ adds it (hostfilter.HostsFilter).
fn filter_popover(
    shell: &Rc<Shell>,
    items: Vec<(String, String, &str)>,
    search_text: &str,
    hosts: bool,
) -> gtk::Popover {
    let picked: Vec<String> = {
        let view = shell.view.borrow();
        if hosts { view.sidebar_hosts.iter().cloned().collect() } else { view.sidebar_groups.iter().cloned().collect() }
    };
    let weak = Rc::downgrade(shell);
    let on_pick: Rc<dyn Fn(String, bool)> = Rc::new(move |key, additive| {
        let Some(shell) = weak.upgrade() else { return };
        {
            let mut view = shell.view.borrow_mut();
            let picks = if hosts { &mut view.sidebar_hosts } else { &mut view.sidebar_groups };
            pick_filter(picks, &key, additive);
        }
        let menu = if hosts { &shell.sidebar.hosts_menu } else { &shell.sidebar.groups_menu };
        if !additive {
            menu.popdown();
        }
        shell.sidebar.refresh(&shell);
    });
    let items = items.into_iter().map(|(key, name, icon)| crate::host_list::Item { key, name, icon: icon.to_owned() }).collect();
    // (the one host list: the same as New session's and ☰'s hosts)
    // (a group's right-click: Rename Group…, Delete Group (sessionsidebar.group_menu))
    let on_menu: Option<crate::host_list::OnMenu> = (!hosts).then(|| {
        let weak = Rc::downgrade(shell);
        Rc::new(move |group: String, row: &gtk::Widget, x: f64, y: f64| {
            if let Some(shell) = weak.upgrade() {
                crate::row_menu::group_menu(&shell, &group, row, x, y);
            }
        }) as crate::host_list::OnMenu
    });
    let content = crate::host_list::list_with_menu(items, &picked, search_text, true, on_pick, on_menu);
    if !hosts {
        content.append(&gtk::Separator::builder().margin_top(4).build());
        content.append(
            &gtk::Label::builder()
                .label(say("sidebar.group_by", &[]))
                .xalign(0.0)
                .margin_top(4)
                .margin_start(4)
                .css_classes(["heading", "dim-label"])
                .build(),
        );
        let active_grouping = shell.view.borrow().sidebar_grouping;
        let mut first_radio: Option<gtk::CheckButton> = None;
        for (mode, label_key) in [
            (SidebarGrouping::Folder, "common.folder"),
            (SidebarGrouping::Created, "sidebar.created"),
            (SidebarGrouping::Updated, "sidebar.updated"),
        ] {
            let choice = gtk::CheckButton::builder()
                .label(say(label_key, &[]))
                .active(active_grouping == mode)
                .build();
            if let Some(group) = &first_radio {
                choice.set_group(Some(group));
            } else {
                first_radio = Some(choice.clone());
            }
            let weak = Rc::downgrade(shell);
            choice.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                let Some(shell) = weak.upgrade() else { return };
                if shell.view.borrow().sidebar_grouping == mode {
                    return;
                }
                shell.view.borrow_mut().sidebar_grouping = mode;
                crate::settings::save(&shell, |s| s.sidebar_group = Some(mode));
                shell.sidebar.groups_menu.popdown();
                shell.sidebar.refresh(&shell);
            });
            content.append(&choice);
        }
    }
    gtk::Popover::builder()
        .child(&content)
        .css_classes(["model-palette"])
        .build()
}


thread_local! {
    /// The working dots pulsing (widgets.Ticker's): one timer for them all, in the same frames.
    static PULSING: RefCell<Vec<glib::WeakRef<gtk::Image>>> = RefCell::default();
    static PULSE_TIMER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A working chat's dot pulsing (widgets.Ticker.pulse): its opacity eased between 1 and 0.25 over the theme's pulse
/// (motion.pulse), ten frames a second, held at 0.6 where the window isn't the one looked at; nothing ticks once no
/// dot's left pulsing.
fn pulse(dot: &gtk::Image) {
    PULSING.with_borrow_mut(|dots| dots.push(dot.downgrade()));
    if PULSE_TIMER.replace(true) {
        return;
    }
    let start = std::time::Instant::now();
    // (its level and rate client_core::desktop's, both heads': still while the window isn't the one in use)
    glib::timeout_add_local(std::time::Duration::from_millis(1000 / client_core::desktop::PULSE_FPS), move || {
        let left = PULSING.with_borrow_mut(|dots| {
            dots.retain(|d| d.upgrade().is_some_and(|d| d.parent().is_some()));
            for dot in dots.iter().filter_map(glib::WeakRef::upgrade) {
                let seen = dot.is_mapped() && dot.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_active());
                dot.set_opacity(f64::from(client_core::desktop::pulse(start.elapsed().as_secs_f64(), seen)));
            }
            !dots.is_empty()
        });
        if !left {
            PULSE_TIMER.set(false);
        }
        if left { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
    });
}

/// A host's icon, as the Hosts filter shows it (host_filter's).
fn host_icon(shell: &Rc<Shell>, key: &str) -> String {
    shell
        .network
        .read(|app| host_filter::host_list(app, host_filter::Listed::Reached))
        .into_iter()
        .find(|h| h.remote == key)
        .map_or_else(|| "computer-symbolic".to_owned(), |h| h.icon().to_owned())
}

/// Add Host…: another machine's host by where ssh goes, which runs Baude's host there; kept from then on, reached or
/// not (windowremote.ask_add_host, host_form).
pub(crate) fn ask_add_host(shell: &Rc<Shell>) {
    let dest = gtk::Entry::builder()
        .placeholder_text(say("new_session.host_placeholder", &[]))
        .activates_default(true)
        .width_chars(30)
        .build();
    let dialog = adw::AlertDialog::builder()
        .heading(say("new_session.add_host", &[]))
        .extra_child(&dest)
        .default_response("add")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("add", &say("common.add", &[]));
    dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("add", false);
    let d = dialog.downgrade();
    dest.connect_changed(move |entry| {
        if let Some(d) = d.upgrade() {
            d.set_response_enabled("add", client_core::hosts::ssh_where(&entry.text()).is_some());
        }
    });
    let (weak, entry) = (Rc::downgrade(shell), dest.clone());
    dialog.connect_response(None, move |_, response| {
        let Some(shell) = weak.upgrade() else { return };
        if response != "add" {
            return;
        }
        let text = entry.text().trim().to_owned();
        if let Some(address) = client_core::hosts::ssh_where(&text) {
            shell.network.add(address, true);
            crate::dialogs::toast(&shell.window, &say("hosts.looking_for_baude", &[("dest", text.as_str().into())]));
            shell.refresh();
        }
    });
    dialog.present(Some(&shell.window));
    dest.grab_focus();
}
