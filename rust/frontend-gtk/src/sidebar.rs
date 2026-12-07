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
    state::{HostItem, SidebarGroupBy},
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};

use crate::{
    app::{Shell, clicked},
    fade::FadeLabel,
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
    search: gtk::SearchEntry,
    hosts_menu: gtk::MenuButton,
    groups_menu: gtk::MenuButton,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    /// Folded groups' keys (settings' collapsed_folders: Archived folded at first).
    folded: RefCell<BTreeSet<String>>,
    syncing: std::cell::Cell<bool>,
    /// Bots' pictures as their hosts sent them, by (session id, picture version): None, none or not got yet; a
    /// key there while it's asked for (sessionlist.BOT_PICTURES).
    pictures: Rc<RefCell<BTreeMap<(String, String), Option<gdk::Texture>>>>,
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
            pictures: Rc::default(),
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
        // right-click (or press and hold) New session's host: its host menu (sessionsidebar.host_menu)
        let right = gtk::GestureClick::builder().button(3).build();
        let weak = Rc::downgrade(shell);
        right.connect_pressed(move |g, _, x, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            if let (Some(shell), Some(w)) = (weak.upgrade(), g.widget()) {
                shell.host_menu(&w, x, y);
            }
        });
        self.new_host.add_controller(right);
        let hold = gtk::GestureLongPress::new();
        let weak = Rc::downgrade(shell);
        hold.connect_pressed(move |g, x, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            if let (Some(shell), Some(w)) = (weak.upgrade(), g.widget()) {
                shell.host_menu(&w, x, y);
            }
        });
        self.new_host.add_controller(hold);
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

    /// The host New session makes its chat on, as picked (None: this machine's).
    /// The host a new chat goes to picked (the New session row's host picker).
    pub fn pick_new_host(&self, host: &str) {
        if let Some(at) = self.new_hosts.borrow().iter().position(|key| key == host) {
            self.new_host.set_selected(at as u32);
        }
    }

    /// New session's host picker (the host menu's anchor in screenshots' scenes).
    /// The Groups filter's menu opened (a screenshot's scene).
    pub fn popup_groups(&self) {
        self.groups_menu.popup();
    }

    pub fn new_host_widget(&self) -> gtk::Widget {
        self.new_host.clone().upcast()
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
                .filter(|remote| remote.alive() || remote.mine() || remote.deactivated)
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
            (hosts, desktop::group_names(app, &shell.settings.current()))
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
            .map(|(key, name)| (key, name, "folder-symbolic"))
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
        let settings = shell.settings.current();
        shell.view.borrow_mut().sidebar_group_by = desktop::group_by(&settings);
        let view = shell.view.borrow();
        let folded = self.folded.borrow().clone();
        let searching = !view.sidebar_query.trim().is_empty();
        let disk = Rc::clone(&shell.disk.borrow());
        let rows: Vec<Built> = shell.network.read(|app| {
            let mut built = Vec::new();
            for group in desktop::sidebar_groups(app, &view, here.as_ref(), &disk) {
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
                    built.push(Built::Chat {
                        item: row.item(),
                        title: desktop::chat_title(&row.chat),
                        bot: row.is_bot,
                        picture: desktop::bot_picture_key(&row.chat).filter(|_| row.is_bot),
                        depth: row.depth,
                        dot: row.dot,
                        dead: row.dead,
                        greyed: row.archived_open,
                        // (a Bot's says only its name: P387)
                        tooltip: if row.is_bot {
                            String::new()
                        } else {
                            row.chat.cwd.clone().flatten().unwrap_or_default()
                        },
                    });
                }
            }
            built
        });
        let selected = view.selected_chat.clone();
        let marks: Marks = (desktop::query_words(&view.sidebar_query), shell.token_color("found.match"));
        drop(view);
        if !shell_changed(shell, "sidebar", (&rows, &selected, &marks.0)) {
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
                    picture,
                    depth,
                    dot,
                    dead,
                    greyed,
                    tooltip,
                } => {
                    let row = if bot {
                        let (row, avatar) = bot_row(&title, dot, dead, &marks);
                        if let Some(key) = picture {
                            self.show_picture(shell, &item.host, key, &avatar);
                        }
                        row
                    } else {
                        chat_row(&title, depth, dot, dead, &marks)
                    };
                    if greyed {
                        // (the open chat archived, and its archived agents: where they were, greyed: P698)
                        row.add_css_class("dim-label");
                    }
                    if !tooltip.is_empty() {
                        row.set_tooltip_text(Some(&format!("{title}\n{tooltip}")));
                    }
                    if selected.as_ref() == Some(&item) {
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

impl Sidebar {
    /// A Bot's picture into its avatar: as kept, or asked of its host once (whoever wants it meanwhile waits on
    /// that); one arriving after its row's gone is dropped (sessionlist.bot_picture, P733).
    fn show_picture(&self, shell: &Rc<Shell>, host: &str, key: (String, String), avatar: &adw::Avatar) {
        if let Some(got) = self.pictures.borrow().get(&key) {
            if let Some(texture) = got {
                avatar.set_custom_image(Some(texture));
            }
            if got.is_some() || self.asking(&key) {
                return;
            }
        }
        let Some(client) = shell.network.client(host) else { return };
        self.pictures.borrow_mut().insert(key.clone(), None);
        let session = key.0.clone();
        let task = tokio::spawn(async move { client.bot_picture(&session).await });
        let pictures = Rc::clone(&self.pictures);
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            let texture = match task.await {
                Ok(Ok(Some(png))) => gdk::Texture::from_bytes(&glib::Bytes::from_owned(png)).ok(),
                _ => None,
            };
            match texture {
                Some(texture) => {
                    pictures.borrow_mut().insert(key, Some(texture));
                    // (drawn again, each row a Bot's asking: the kept picture set on those still there)
                    if let Some(shell) = weak.upgrade() {
                        shell.redraw("sidebar");
                        shell.sidebar.fill(&shell);
                    }
                }
                // (none, or it couldn't be got: asked again next time)
                None => {
                    pictures.borrow_mut().remove(&key);
                }
            }
        });
    }

    /// Whether a picture's being asked for now (kept as None till it comes).
    fn asking(&self, key: &(String, String)) -> bool {
        self.pictures.borrow().get(key).is_some_and(Option::is_none)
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
        picture: Option<(String, String)>,
        depth: usize,
        dot: Dot,
        dead: bool,
        greyed: bool,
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

/// The sidebar search's words, and the find highlight they're shaded with.
type Marks = (Vec<String>, Option<gtk::gdk::RGBA>);

/// Title ··· [dot], one line; a chat another started, nested under it (SessionSidebar.session_row).
fn chat_row(title: &str, depth: usize, dot: Dot, dead: bool, marks: &Marks) -> gtk::ListBoxRow {
    let line = gtk::Box::builder()
        .spacing(px("rows.gap"))
        .margin_start(px("rows.start") + depth as i32 * 18)
        .margin_end(px("rows.end"))
        .build();
    // (a title too long for the row fades out where it's cut; what's searched for shaded: B-42, P780)
    let label = FadeLabel::new(title, &desktop::find_spans(title, &marks.0), marks.1);
    if depth > 0 {
        label.label().add_css_class("fork-title");
    }
    line.append(&label);
    if dead {
        line.append(&no_connection());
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
fn bot_row(name: &str, dot: Dot, dead: bool, marks: &Marks) -> (gtk::ListBoxRow, adw::Avatar) {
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
    let frame = gtk::Overlay::builder()
        .child(&avatar)
        .valign(gtk::Align::Center)
        .css_classes(["picture-frame"])
        .build();
    let shade = gtk::Box::builder()
        .can_target(false)
        .css_classes(["picture-shade"])
        .build();
    frame.add_overlay(&shade);
    line.append(&frame);
    let title = FadeLabel::new(name, &desktop::find_spans(name, &marks.0), marks.1);
    title.set_valign(gtk::Align::Center);
    title.label().add_css_class("bot-name");
    line.append(&title);
    if dead {
        line.append(&no_connection());
    }
    line.append(&status_dot(dot));
    let row = gtk::ListBoxRow::builder()
        .child(&line)
        .css_classes(["chat-row", "bot-row"])
        .build();
    (row, avatar)
}

/// A chat whose host can't be reached: the crossed-out cloud, "No connection" (P384).
fn no_connection() -> gtk::Image {
    let cloud = gtk::Image::from_icon_name("baude-no-connection-symbolic");
    cloud.set_tooltip_text(Some(&say("sidebar.no_connection", &[])));
    cloud.add_css_class("dim-label");
    cloud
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
    let popover = gtk::Popover::builder()
        .child(&content)
        .css_classes(["model-palette"])
        .build();
    if !hosts {
        group_by_section(shell, &content, &popover);
    }
    popover
}

/// The Groups menu's foot: Group by (Folder, Created, Updated), kept in settings.json, and New Group… (P870).
fn group_by_section(shell: &Rc<Shell>, content: &gtk::Box, popover: &gtk::Popover) {
    content.append(&gtk::Separator::builder().margin_top(4).build());
    content.append(
        &gtk::Label::builder()
            .label(say("sidebar.group_by", &[]))
            .xalign(0.0)
            .margin_top(4)
            .css_classes(["heading", "dim-label"])
            .build(),
    );
    let now = desktop::group_by(&shell.settings.current());
    let mut first: Option<gtk::CheckButton> = None;
    for (by, label) in [
        (SidebarGroupBy::Folder, "common.folder"),
        (SidebarGroupBy::Created, "sidebar.created"),
        (SidebarGroupBy::Updated, "sidebar.updated"),
    ] {
        let choice = gtk::CheckButton::builder()
            .label(say(label, &[]))
            .active(by == now)
            .build();
        choice.set_group(first.as_ref());
        first.get_or_insert_with(|| choice.clone());
        let weak = Rc::downgrade(shell);
        choice.connect_toggled(move |choice| {
            if let (true, Some(shell)) = (choice.is_active(), weak.upgrade()) {
                let changes = serde_json::Map::from_iter([(
                    "sidebar_group".to_owned(),
                    desktop::group_by_value(by),
                )]);
                if let Err(error) = shell.settings.update(changes) {
                    shell.toast(&error.to_string());
                }
                shell.sidebar.fill(&shell);
            }
        });
        content.append(&choice);
    }
    let new_group = gtk::Button::builder()
        .label(say("sidebar.new_group_ellipsis", &[]))
        .css_classes(["flat"])
        .build();
    if let Some(label) = new_group.child().and_downcast::<gtk::Label>() {
        label.set_xalign(0.0);
        label.add_css_class("body");
    }
    let weak = Rc::downgrade(shell);
    let menu = popover.downgrade();
    new_group.connect_clicked(move |_| {
        if let Some(menu) = menu.upgrade() {
            menu.popdown();
        }
        if let Some(shell) = weak.upgrade() {
            ask_new_group(&shell);
        }
    });
    content.append(&new_group);
}

/// New Group…: a name asked for; the group made, listed in the Groups menu, empty or not (SessionSidebar.ask_new_group).
fn ask_new_group(shell: &Rc<Shell>) {
    let entry = gtk::Entry::builder().activates_default(true).build();
    let dialog = adw::AlertDialog::builder()
        .heading(say("new_session.new_group", &[]))
        .extra_child(&entry)
        .default_response("ok")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("ok", &say("common.create", &[]));
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    let weak = Rc::downgrade(shell);
    dialog.connect_response(None, move |_, response| {
        let Some(shell) = weak.upgrade() else { return };
        if response != "ok" {
            return;
        }
        if let Some((_, names)) = desktop::make_group(&shell.settings.current(), &entry.text()) {
            let changes = serde_json::Map::from_iter([("group_names".to_owned(), names)]);
            if let Err(error) = shell.settings.update(changes) {
                shell.toast(&error.to_string());
            }
            shell.sidebar.refresh(&shell);
        }
    });
    dialog.present(Some(&shell.window));
}
