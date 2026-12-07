//! The sessions sidebar (sessionsidebar.SessionSidebar): New session and its host, Open folder, Inbox, Meta, Shared,
//! search, the Hosts and Groups filters, and every chat grouped as client-core's `sidebar_groups` lists them.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::Rc,
};

use client_core::{
    copy::say,
    desktop::{self, Dot, pick_filter},
    state::HostItem,
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};

use crate::{
    app::{Shell, clicked},
    widgets::px,
};

pub struct Sidebar {
    pub root: gtk::Box,
    new_btn: gtk::Button,
    new_host: gtk::DropDown,
    /// The new-session host picker's keys, in its list's order.
    new_hosts: RefCell<Vec<String>>,
    folder_btn: gtk::Button,
    inbox_row: gtk::Button,
    inbox_count: gtk::Label,
    meta_row: gtk::Button,
    shared_row: gtk::Button,
    pub search: gtk::SearchEntry,
    hosts_menu: gtk::MenuButton,
    groups_menu: gtk::MenuButton,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    /// Folded groups' keys (settings' collapsed_folders: Archived folded at first).
    folded: RefCell<BTreeSet<String>>,
    syncing: std::cell::Cell<bool>,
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
        let new_host = gtk::DropDown::builder()
            .tooltip_text(say("sidebar.host_picker_tip", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["choice", "flat", "new-host"])
            .build();
        let new_row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        new_row.append(&new_btn);
        new_row.append(&new_host);
        top.append(&new_row);
        let folder_btn = sidebar_action(
            "folder-open-symbolic",
            &say("feedback.open_folder", &[]),
            &say("sidebar.open_folder_tip", &[]),
        );
        top.append(&folder_btn);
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
        let filters = gtk::Box::builder().spacing(2).margin_top(2).build();
        let hosts_menu = filter_button(&say("subscriptions.hosts", &[]));
        let groups_menu = filter_button(&say("sidebar.groups_tip", &[]));
        filters.append(&hosts_menu);
        filters.append(&groups_menu);
        top.append(&filters);
        root.append(&top);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["navigation-sidebar"])
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        root.append(&scroller);
        Self {
            root,
            new_btn,
            new_host,
            new_hosts: RefCell::default(),
            folder_btn,
            inbox_row,
            inbox_count,
            meta_row,
            shared_row,
            search,
            hosts_menu,
            groups_menu,
            list,
            scroller,
            folded: RefCell::new(BTreeSet::from(["archived".to_owned()])),
            syncing: std::cell::Cell::new(false),
        }
    }

    pub fn connect(&self, shell: &Rc<Shell>) {
        clicked(&self.new_btn, shell, |shell| {
            shell.new_chat(shell.cwd.borrow().clone())
        });
        clicked(&self.folder_btn, shell, |shell| shell.choose_folder());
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
        let weak = Rc::downgrade(shell);
        self.new_host.connect_selected_notify(move |_| {
            if let Some(shell) = weak.upgrade()
                && !shell.sidebar.syncing.get()
            {
                shell.refresh();
            }
        });
        let weak = Rc::downgrade(shell);
        self.list.connect_row_activated(move |_, row| {
            let Some(shell) = weak.upgrade() else { return };
            let item = unsafe {
                row.data::<HostItem>("item")
                    .map(|item| item.as_ref().clone())
            };
            if let Some(item) = item {
                if item.id == desktop::DRAFT_ID {
                    shell.show_main("chat");
                    shell.chat.input.grab_focus();
                } else {
                    shell.open(item);
                }
            }
        });
    }

    /// The host New session makes its chat on, as picked (None: this machine's).
    /// The host a new chat goes to picked (the New session row's host picker).
    pub fn pick_new_host(&self, host: &str) {
        if let Some(at) = self.new_hosts.borrow().iter().position(|key| key == host) {
            self.new_host.set_selected(at as u32);
        }
    }

    pub fn groups_menu(&self) -> &gtk::MenuButton {
        &self.groups_menu
    }

    pub fn list(&self) -> &gtk::ListBox {
        &self.list
    }

    pub fn new_host(&self) -> Option<String> {
        self.new_hosts
            .borrow()
            .get(self.new_host.selected() as usize)
            .cloned()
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
        let hosts: Vec<(String, String)> = shell.network.read(|app| {
            let mut hosts: Vec<(String, String, bool)> = app
                .hosts
                .remotes
                .values()
                .filter(|remote| remote.alive() || remote.mine())
                .map(|remote| {
                    let name = if remote.mine() {
                        say("senders.local", &[])
                    } else {
                        remote.label().unwrap_or(&remote.key).to_owned()
                    };
                    (remote.key.clone(), name, remote.mine())
                })
                .collect();
            hosts.sort_by(|a, b| {
                b.2.cmp(&a.2)
                    .then(a.1.to_lowercase().cmp(&b.1.to_lowercase()))
            });
            hosts
                .into_iter()
                .map(|(key, name, _)| (key, name))
                .collect()
        });
        let keys: Vec<String> = hosts.iter().map(|(key, _)| key.clone()).collect();
        if *self.new_hosts.borrow() == keys {
            return;
        }
        let picked = self.new_host();
        self.syncing.set(true);
        let names: Vec<&str> = hosts.iter().map(|(_, name)| name.as_str()).collect();
        self.new_host.set_model(Some(&gtk::StringList::new(&names)));
        self.new_host.set_selected(
            picked
                .and_then(|picked| keys.iter().position(|key| *key == picked))
                .unwrap_or(0) as u32,
        );
        *self.new_hosts.borrow_mut() = keys;
        self.syncing.set(false);
    }

    /// The Hosts and Groups filters: click picks one, Shift/Ctrl/⌘-click adds, none picked is all.
    fn fill_filters(&self, shell: &Rc<Shell>) {
        let (hosts, groups) = shell.network.read(|app| {
            let hosts: Vec<(String, String, bool)> = app
                .hosts
                .remotes
                .values()
                .filter(|remote| remote.alive() || !remote.chats.is_empty())
                .map(|remote| {
                    let name = if remote.mine() {
                        say("senders.local", &[])
                    } else {
                        remote.label().unwrap_or(&remote.key).to_owned()
                    };
                    (remote.key.clone(), name, remote.mine())
                })
                .collect();
            // (the groups known: settings' made and assigned ones, and the hosts' and chats': #541)
            let settings = shell.settings().current();
            let chats = app.hosts.remotes.values().flat_map(|r| {
                let g = r.info.as_ref().and_then(|i| i.group.as_deref());
                r.chats.iter().map(move |c| (c, g))
            });
            (hosts, client_core::groups::known_groups(&settings, chats))
        });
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
        let group_names: BTreeMap<_, _> = groups.iter().cloned().collect();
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
            .map(|(key, label)| (key, label, "folder-symbolic"))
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
        // (not rebuilt under a row's open menu: #160)
        if shell.chrome.menu_open.get() {
            return;
        }
        let by = client_core::groups::GroupBy::from_settings(&shell.settings().current());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        let here = shell.here_folder();
        let view = shell.view.borrow();
        let folded = self.folded.borrow().clone();
        let searching = !view.sidebar_query.trim().is_empty();
        let disk = shell.disk.borrow();
        let draft_row = if shell.has_new_draft() {
            let host = shell
                .sidebar
                .new_host()
                .or_else(|| shell.here())
                .unwrap_or_default();
            let draft = shell.agent_draft.borrow().clone();
            let cwd = draft
                .as_ref()
                .and_then(|d| d.cwd.clone())
                .unwrap_or_else(|| shell.cwd.borrow().to_string_lossy().into_owned());
            let title = shell
                .draft()
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim().to_owned())
                .unwrap_or_else(|| say("sidebar.new_session", &[]));
            Some(desktop::DraftRow {
                host,
                title,
                cwd,
                spawned_by: draft.map(|d| d.parent),
            })
        } else {
            None
        };
        let mention_lit = shell.mention_lit.borrow().clone();
        let rows: Vec<Built> = shell.network.read(|app| {
            let mut groups = client_core::groups::regroup(
                desktop::sidebar_groups(app, &view, here.as_ref(), &disk),
                by,
                now,
            );
            if let Some(draft) = draft_row.as_ref() {
                let home = app
                    .hosts
                    .remotes
                    .get(&draft.host)
                    .and_then(|r| r.info.as_ref()?.home.as_deref());
                let local_host = app.hosts.here_alive().map(|r| r.key.as_str());
                let host_label = app
                    .hosts
                    .remotes
                    .get(&draft.host)
                    .map(|r| r.label().unwrap_or(&r.key));
                desktop::insert_draft(&mut groups, draft, home, local_host, host_label);
            }
            let mut built = Vec::new();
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
                    let item = row.item();
                    let is_bot = group.bots && row.depth == 0;
                    let has_pic = is_bot
                        && shell
                            .bot_pictures
                            .borrow()
                            .get(&(item.host.clone(), item.id.clone()))
                            .is_some_and(Option::is_some);
                    built.push(Built::Chat {
                        lit: mention_lit.as_ref() == Some(&item),
                        item,
                        title: desktop::chat_title(&row.chat),
                        bot: is_bot,
                        has_pic,
                        depth: row.depth,
                        dot: row.dot,
                        dead: row.dead,
                        tooltip: row.chat.cwd.clone().flatten().unwrap_or_default(),
                    });
                }
            }
            built
        });
        drop(disk);
        let selected = view.selected_chat.clone();
        drop(view);
        if !shell_changed(shell, "sidebar", (&rows, &selected)) {
            return;
        }
        let adjustment = self.scroller.vadjustment();
        let keep = adjustment.value();
        self.list.remove_all();
        let mut current = None;
        for built in rows {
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
                    self.list.append(&row);
                }
                Built::Chat {
                    item,
                    title,
                    bot,
                    has_pic: _,
                    lit,
                    depth,
                    dot,
                    dead,
                    tooltip,
                } => {
                    let row = if bot {
                        let pic = shell.bot_picture_texture(&item.host, &item.id);
                        bot_row(&title, dot, pic.as_ref())
                    } else {
                        chat_row(&title, depth, dot, dead)
                    };
                    if lit {
                        row.add_css_class("ref-lit");
                    }
                    if !tooltip.is_empty() {
                        row.set_tooltip_text(Some(&format!("{title}\n{tooltip}")));
                    }
                    if selected.as_ref() == Some(&item)
                        || (selected.is_none() && item.id == desktop::DRAFT_ID)
                    {
                        current = Some(row.clone());
                    }
                    unsafe { row.set_data("item", item) };
                    self.list.append(&row);
                }
            }
        }
        if let Some(row) = current {
            self.list.select_row(Some(&row));
        }
        adjustment.set_value(keep);
        glib::idle_add_local_once(move || adjustment.set_value(keep));
        let asks = shell.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .flat_map(|remote| remote.inbox.iter())
                .filter(|ask| {
                    serde_json::to_value(&ask.status)
                        .ok()
                        .and_then(|s| s.as_str().map(str::to_owned))
                        .as_deref()
                        == Some("waiting")
                })
                .count()
        });
        self.inbox_count.set_visible(asks > 0);
        self.inbox_count.set_text(&asks.to_string());
    }
}

#[derive(Hash)]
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
        has_pic: bool,
        lit: bool,
        depth: usize,
        dot: Dot,
        dead: bool,
        tooltip: String,
    },
}

use std::hash::Hash;

fn shell_changed(shell: &Shell, part: &'static str, what: impl Hash) -> bool {
    shell.changed(part, what)
}

/// A group's heading: its name small and faint (the window's folder's in the accent), an arrow beside it that folds
/// it, shown while the pointer's near or while it's folded (markdownview.group_header).
fn group_header(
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
fn status_dot(dot: Dot) -> gtk::Image {
    let image = gtk::Image::builder()
        .icon_name("baude-dot-symbolic")
        .valign(gtk::Align::Center)
        .css_classes(["status-dot", dot.css()])
        .visible(dot != Dot::Inactive)
        .build();
    image.set_tooltip_text(Some(&match dot {
        Dot::Working => say("common.working", &[]),
        Dot::Waiting => say("asks.waiting", &[]),
        Dot::Done => say("sidebar.finished", &[]),
        Dot::Inactive => "Inactive".into(),
    }));
    image
}

/// Title ··· [dot], one line; a chat another started, nested under it (SessionSidebar.session_row).
fn chat_row(title: &str, depth: usize, dot: Dot, dead: bool) -> gtk::ListBoxRow {
    let line = gtk::Box::builder()
        .spacing(px("rows.gap"))
        .margin_start(px("rows.start") + depth as i32 * 18)
        .margin_end(px("rows.end"))
        .build();
    let label = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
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
    line.append(&status_dot(dot));
    let row = gtk::ListBoxRow::builder()
        .child(&line)
        .css_classes(["chat-row"])
        .build();
    if depth > 0 {
        row.add_css_class("sub-row");
    }
    row
}

/// A Bot: twice a chat's height, its picture (its initials till it has one) and its name (SessionSidebar.bot_row).
fn bot_row(name: &str, dot: Dot, picture: Option<&gtk::gdk::Texture>) -> gtk::ListBoxRow {
    let line = gtk::Box::builder()
        .spacing(px("gap.avatar-gap"))
        .margin_start(px("rows.bot-start"))
        .margin_end(px("rows.end"))
        .build();
    let avatar = adw::Avatar::builder()
        .size(px("gap.avatar"))
        .text(name)
        .show_initials(true)
        .valign(gtk::Align::Center)
        .build();
    if let Some(tex) = picture {
        avatar.set_custom_image(Some(tex));
    }
    let frame = gtk::Overlay::builder()
        .child(&avatar)
        .css_classes(["picture-frame"])
        .build();
    let shade = gtk::Box::builder()
        .can_target(false)
        .css_classes(["picture-shade"])
        .build();
    frame.add_overlay(&shade);
    line.append(&frame);
    line.append(
        &gtk::Label::builder()
            .label(name)
            .xalign(0.0)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["bot-name"])
            .build(),
    );
    line.append(&status_dot(dot));
    gtk::ListBoxRow::builder()
        .child(&line)
        .css_classes(["chat-row", "bot-row"])
        .build()
}

/// A filter's list: a search over it, each item its icon and name, lit while it's picked. A click picks it alone;
/// Shift, Ctrl or ⌘ adds it (hostfilter.HostsFilter).
fn filter_popover(
    shell: &Rc<Shell>,
    items: Vec<(String, String, &str)>,
    search_text: &str,
    hosts: bool,
) -> gtk::Popover {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text(search_text)
        .margin_bottom(4)
        .build();
    content.append(&search);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Multiple)
        .activate_on_single_click(false)
        .css_classes(["model-list"])
        .build();
    let popover = gtk::Popover::builder()
        .css_classes(["model-palette"])
        .build();
    let picked = {
        let view = shell.view.borrow();
        if hosts {
            view.sidebar_hosts.clone()
        } else {
            view.sidebar_groups.clone()
        }
    };
    for (key, name, icon) in items {
        let line = gtk::Box::builder()
            .spacing(8)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(4)
            .margin_end(8)
            .build();
        line.append(&gtk::Image::from_icon_name(icon));
        line.append(
            &gtk::Label::builder()
                .label(&name)
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        let row = gtk::ListBoxRow::builder().child(&line).build();
        list.append(&row);
        if !hosts {
            crate::chrome_menus::group_row_menu(shell, &row, &key, &popover);
        }
        if picked.contains(&key) {
            list.select_row(Some(&row));
        }
        let press = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let weak = Rc::downgrade(shell);
        press.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let Some(shell) = weak.upgrade() else { return };
            let additive = gesture.current_event_state().intersects(
                gdk::ModifierType::SHIFT_MASK
                    | gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::META_MASK,
            );
            {
                let mut view = shell.view.borrow_mut();
                let picks = if hosts {
                    &mut view.sidebar_hosts
                } else {
                    &mut view.sidebar_groups
                };
                pick_filter(picks, &key, additive);
            }
            let menu = if hosts {
                &shell.sidebar.hosts_menu
            } else {
                &shell.sidebar.groups_menu
            };
            if !hosts {
                crate::chrome_menus::groups_picked(&shell);
            }
            if !additive {
                menu.popdown();
            }
            shell.sidebar.refresh(&shell);
        });
        row.add_controller(press);
    }
    let filter_list = list.clone();
    search.connect_search_changed(move |search| {
        let query = search.text().to_lowercase();
        let mut child = filter_list.first_child();
        while let Some(row) = child {
            let text = row
                .first_child()
                .and_then(|line| line.last_child())
                .and_downcast::<gtk::Label>()
                .map(|label| label.text().to_lowercase())
                .unwrap_or_default();
            row.set_visible(query.is_empty() || text.contains(&query));
            child = row.next_sibling();
        }
    });
    content.append(&list);
    if !hosts {
        content.append(&crate::chrome_menus::groups_extra(shell, &popover));
    }
    popover.set_child(Some(&content));
    popover
}
