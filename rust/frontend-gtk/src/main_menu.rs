//! Baude's ☰ (baudewindow's menu) drawn from client-core's main_menu: its sections, the views over the window as
//! splits (the name opens on the active host, a caret on another: menufamily.FamilyRow), the chat's subscription's
//! usage row (subscriptionpage.MenuUsage), and the window actions every item names, with their keys.

use std::{cell::RefCell, rc::Rc};

use client_core::{
    copy::say,
    host_filter,
    main_menu::{self, Action, Section, UsageRow, UsageTarget},
    prefs::{Flag, GeneralSettings},
    wire::types::AccountsReply,
};
use gtk::{gio, glib};
use gtk4 as gtk;
use libadwaita::prelude::*;

use crate::{app::Shell, settings::tokio_call};

/// A view over the window opened on a host (None: the active one): Kubernetes, Docker, Databases, Terminal,
/// Browser. The pages that own them register here.
pub type ViewOpener = Rc<dyn Fn(&Rc<Shell>, Option<String>)>;

thread_local! {
    static VIEWS: RefCell<Vec<(Action, ViewOpener)>> = const { RefCell::new(Vec::new()) };
}

/// How a view over the window is opened (its page's own code registers it).
pub fn register_view(action: Action, open: ViewOpener) {
    VIEWS.with(|v| v.borrow_mut().push((action, open)));
}

fn open_view(shell: &Rc<Shell>, action: Action, host: Option<String>) {
    if matches!(action,Action::Docker|Action::Kubernetes) {
        let kind=if action==Action::Docker{"docker"}else{"kubernetes"};
        if let Err(e)=crate::frames::open(shell,kind,host){crate::dialogs::toast(&shell.window,&e)}
        return;
    }
    if action == Action::Browser && let Some(remote) = &host && Some(remote) != shell.here().as_ref() {
        crate::side_panel::browser::remote_profile(shell, remote.clone());
        return;
    }
    let found = VIEWS.with(|v| {
        v.borrow()
            .iter()
            .find(|(a, _)| *a == action)
            .map(|(_, f)| Rc::clone(f))
    });
    match found {
        Some(open) => open(shell, host),
        // (☰ → Browser on this machine: Emission's window brought to the front, else started: menufamily.open_browser)
        None if client_core::main_menu::browser_here(
            action,
            host.as_deref(),
            shell.here().as_deref(),
        ) =>
        {
            let client = shell.here().and_then(|k| shell.network.client(&k));
            let weak = Rc::downgrade(shell);
            browser_here(client, move |e| {
                if let Some(shell) = weak.upgrade() {
                    crate::dialogs::toast(&shell.window, e);
                }
            });
        }
        None => crate::dialogs::toast(&shell.window, &action.label()),
    }
}

/// ☰'s model: its sections, the views' rows and the usage row as custom items.
pub fn model() -> gio::Menu {
    let menu = gio::Menu::new();
    for section in main_menu::sections() {
        let part = gio::Menu::new();
        match section {
            Section::Items(items) => {
                for action in items {
                    let item = if action.family() {
                        let item = gio::MenuItem::new(None, None);
                        item.set_attribute_value("custom", Some(&action.name().to_variant()));
                        item
                    } else {
                        gio::MenuItem::new(
                            Some(&action.label()),
                            Some(&format!("win.{}", action.name())),
                        )
                    };
                    if let Some(accel) = action.accel() {
                        item.set_attribute_value("accel", Some(&crate::widgets::accel(accel).to_variant()));
                    }
                    part.append_item(&item);
                }
            }
            Section::Usage => {
                let item = gio::MenuItem::new(None, None);
                item.set_attribute_value("custom", Some(&"usage".to_variant()));
                part.append_item(&item);
            }
        }
        menu.append_section(None, &part);
    }
    menu
}

/// ☰'s actions on the window, its custom rows, and the keys (Ctrl+, / ⌘, Settings; Ctrl+. / ⌘. Send Feedback).
pub fn install(shell: &Rc<Shell>) {
    let window = &shell.window;
    let simple = |name: &str, f: Box<dyn Fn(&Rc<Shell>)>| {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(shell);
        action.connect_activate(move |_, _| {
            if let Some(shell) = weak.upgrade() {
                f(&shell);
            }
        });
        window.add_action(&action);
    };
    simple(
        "settings",
        Box::new(|s| {
            crate::settings::open(s, None);
        }),
    );
    simple(
        "changelog",
        Box::new(|s| crate::dialogs::changelog(s, None)),
    );
    simple("mesh", Box::new(crate::dialogs::mesh));
    simple(
        "feedback",
        Box::new(|s| {
            let pending = s.window.visible_dialog().is_none() && capture_pending();
            if pending {
                crate::dialogs::take_capture(s);
            } else {
                crate::dialogs::open_feedback(s);
            }
        }),
    );
    simple("fixes", Box::new(|s| s.show_main("fixes")));
    simple("restart", Box::new(crate::dialogs::restart_app));
    simple("restartdaemon", Box::new(crate::dialogs::restart_daemon));
    simple("quitall", Box::new(|s| crate::dialogs::quit(s, false)));
    simple("copyreport", Box::new(crate::dialogs::copy_transcript));
    simple("record", Box::new(crate::dialogs::open_record));
    simple("maximise", Box::new(maximise));
    for action in [
        Action::Kubernetes,
        Action::Docker,
        Action::Databases,
        Action::Terminal,
        Action::Browser,
    ]
    .into_iter()
    .filter(|a| cfg!(not(windows)) || !matches!(a, Action::Terminal))
    {
        simple(action.name(), Box::new(move |s| open_view(s, action, None)));
    }
    // (the check items: settings.json's, so Settings' rows and other apps agree)
    for (name, key) in [("fullwidth", Flag::FullWidth), ("codewrap", Flag::CodeWrap)] {
        let on = shell.settings.current().flag(key);
        let action = gio::SimpleAction::new_stateful(name, None, &on.to_variant());
        let weak = Rc::downgrade(shell);
        action.connect_change_state(move |a, value| {
            if let (Some(shell), Some(on)) = (weak.upgrade(), value.and_then(|v| v.get::<bool>())) {
                a.set_state(&on.to_variant());
                crate::settings::save(&shell, |s| key.set(s, on));
            }
        });
        window.add_action(&action);
        let a = action.downgrade();
        crate::settings::follow(shell, window, Rc::default(), move |settings| {
            if let Some(a) = a.upgrade() {
                a.set_state(&settings.flag(key).to_variant());
            }
        });
    }
    let readonly = gio::SimpleAction::new_stateful("readonly", None, &false.to_variant());
    let weak = Rc::downgrade(shell);
    readonly.connect_change_state(move |_, value| {
        if let (Some(shell), Some(on)) = (weak.upgrade(), value.and_then(|v| v.get::<bool>())) {
            crate::dialogs::set_read_only(&shell, on);
        }
    });
    window.add_action(&readonly);
    let keys = gtk::ShortcutController::new();
    keys.set_scope(gtk::ShortcutScope::Global);
    for (trigger, action) in [
        (client_core::main_menu::Action::Settings, "win.settings"),
        (client_core::main_menu::Action::Feedback, "win.feedback"),
    ] {
        let Some(trigger) = trigger.accel() else { continue };
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string(&crate::widgets::accel(trigger)),
            Some(gtk::NamedAction::new(action)),
        ));
    }
    // (Maximise's key, Ctrl+Shift+Enter, is caught before the focused box: side_panel's SidePanel::connect)
    window.add_controller(keys);
    let weak = Rc::downgrade(shell);
    window.connect_is_active_notify(move |_| {
        if let Some(shell) = weak.upgrade() {
            crate::dialogs::telemetry_look(&shell);
        }
    });
    // (the menu button's popover: its custom rows put in)
    if let Some(button) = find_menu_button(window.upcast_ref())
        && let Some(popover) = button.popover().and_downcast::<gtk::PopoverMenu>()
    {
        for action in [
            Action::Kubernetes,
            Action::Docker,
            Action::Databases,
            Action::Terminal,
            Action::Browser,
        ]
        .into_iter()
        // (Windows has no VTE: no terminals there)
        .filter(|a| cfg!(not(windows)) || !matches!(a, Action::Terminal))
        {
            popover.add_child(&family_row(shell, &popover, action), action.name());
        }
        let usage = UsageView::new(shell, &popover);
        popover.add_child(&usage.button, "usage");
        // (kept alive by its own window's menu: each window has its own)
        popover.connect_show(move |_| usage.refresh());
    }
    let weak = Rc::downgrade(shell);
    let mut changes = shell.network.changes();
    glib::spawn_future_local(async move {
        while changes.changed().await.is_ok() {
            let Some(shell) = weak.upgrade() else { break };
            crate::dialogs::apply_read_only(&shell);
            crate::dialogs::telemetry_look(&shell);
            glib::timeout_future(std::time::Duration::from_millis(250)).await;
        }
    });
}

fn capture_pending() -> bool {
    false
}

/// ☰'s button.
pub fn menu_button(root: &gtk::Widget) -> Option<gtk::MenuButton> {
    find_menu_button(root)
}

fn find_menu_button(root: &gtk::Widget) -> Option<gtk::MenuButton> {
    let mut stack = vec![root.clone()];
    while let Some(w) = stack.pop() {
        if let Some(b) = w.downcast_ref::<gtk::MenuButton>()
            && b.icon_name().as_deref() == Some("open-menu-symbolic")
        {
            return Some(b.clone());
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
    None
}

/// Maximise the Chat: both bars slid away, and back to exactly what was shown (#523): the side panel's slide.
fn maximise(shell: &Rc<Shell>) {
    shell.panel.toggle_maximised();
}

/// ☰ → Browser on this machine: its host asked to bring Emission's window to the front, else start it
/// (menufamily.open_browser); what went wrong said by `failed`.
pub fn browser_here(client: Option<client_core::connection::Client>, failed: impl Fn(&str) + 'static) {
    glib::spawn_future_local(async move {
        let reply = crate::settings::tokio_call::<_, client_core::wire::types::BrowserOpened>(
            client,
            client_core::host_ask::browser_open_msg(),
        )
        .await;
        if let Err(e) = reply {
            failed(&e);
        }
    });
}

/// A view's split row: its name (opens on the active host), and a caret listing the hosts (another one).
fn family_row(shell: &Rc<Shell>, popover: &gtk::PopoverMenu, action: Action) -> gtk::Box {
    let weak = Rc::downgrade(shell);
    family_row_on(
        &shell.network,
        popover,
        action,
        Rc::new(move |host| {
            if let Some(shell) = weak.upgrade() {
                open_view(&shell, action, host);
            }
        }),
    )
}

/// A view's split row in any app's ☰ (Baude's, Record's: C-781): its name opens it on the active host (`open(None)`),
/// its caret lists the network's hosts and opens it on the one picked.
pub fn family_row_on(
    network: &client_core::network::Network,
    popover: &gtk::PopoverMenu,
    action: Action,
    open: Rc<dyn Fn(Option<String>)>,
) -> gtk::Box {
    // (menufamily.FamilyRow's classes: theming.py's CSS lays them out as the Python menu's)
    let row = gtk::Box::builder()
        .hexpand(true)
        .css_classes(["baude-family-row"])
        .build();
    let name = gtk::Button::builder()
        .child(
            &gtk::Label::builder()
                .label(action.label())
                .xalign(0.0)
                .build(),
        )
        .hexpand(true)
        .css_classes(["flat", "baude-family-main"])
        .build();
    let (opener, pop) = (Rc::clone(&open), popover.downgrade());
    name.connect_clicked(move |_| {
        if let Some(p) = pop.upgrade() {
            p.popdown();
        }
        opener(None);
    });
    // (its hosts: the one host list (host_list), as the Hosts filter's and New session's, made as it opens; a pick
    // opens it there)
    let caret_pop = gtk::Popover::new();
    let caret = gtk::MenuButton::builder()
        .icon_name("pan-down-symbolic")
        .popover(&caret_pop)
        .css_classes(["flat", "baude-family-hosts"])
        .has_frame(false)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    let (network, pop) = (network.clone(), popover.downgrade());
    caret_pop.connect_show(move |cp| {
        let items = network
            .read(host_filter::hosts_here)
            .into_iter()
            .map(|host| crate::host_list::Item { icon: host.icon().to_owned(), key: host.remote.clone(), name: host.name.clone() })
            .collect();
        let (open, pop, cp_w) = (Rc::clone(&open), pop.clone(), cp.downgrade());
        let on_pick: Rc<dyn Fn(String, bool)> = Rc::new(move |key, _| {
            if let Some(cp) = cp_w.upgrade() {
                cp.popdown();
            }
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            open(Some(key));
        });
        cp.set_child(Some(&crate::host_list::list(items, &[], &say("subscriptions.search_hosts", &[]), false, on_pick)));
    });
    row.append(&name);
    row.append(&caret);
    row
}

/// ☰'s usage row: the chat's subscription, its limits one to a line; a click opens Settings → Subscriptions.
/// Whose usage the row shows, asked each time ☰ opens (Baude: the open chat's subscription; Record: the chat shown).
pub type UsageWhose = Box<dyn Fn() -> Option<UsageTarget>>;

pub struct UsageView {
    network: client_core::network::Network,
    whose: UsageWhose,
    pub button: gtk::Button,
    name: gtk::Label,
    bars: gtk::Box,
    popover: glib::WeakRef<gtk::PopoverMenu>,
    target: RefCell<Option<UsageTarget>>,
    read_at: RefCell<Option<std::time::Instant>>,
    ticket: std::cell::Cell<u64>,
}

impl UsageView {
    fn new(shell: &Rc<Shell>, popover: &gtk::PopoverMenu) -> Rc<Self> {
        let weak = Rc::downgrade(shell);
        let whose: UsageWhose = Box::new(move || Self::whose_in(&weak.upgrade()?));
        let weak = Rc::downgrade(shell);
        let open: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(shell) = weak.upgrade() {
                crate::settings::open(&shell, Some("subscriptions"));
            }
        });
        Self::new_on(&shell.network, popover, whose, Some(open))
    }

    /// The usage row in any app's ☰ (Record's: C-781): `whose` picks the subscription; a click (where `open` is
    /// given) shows its page.
    pub fn new_on(
        network: &client_core::network::Network,
        popover: &gtk::PopoverMenu,
        whose: UsageWhose,
        open: Option<Rc<dyn Fn()>>,
    ) -> Rc<Self> {
        let inside = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        let name = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(1)
            .css_classes(["heading"])
            .build();
        let bars = gtk::Box::new(gtk::Orientation::Vertical, 0);
        inside.append(&name);
        inside.append(&bars);
        let button = gtk::Button::builder()
            .child(&inside)
            .css_classes(["flat", "baude-menu-usage"])
            .hexpand(true)
            .width_request(main_menu::min_width() as i32)
            .visible(false)
            .build();
        if open.is_none() {
            // (nowhere to go: a row to read, not a button)
            button.set_can_target(false);
        }
        let this = Rc::new(Self {
            network: network.clone(),
            whose,
            button,
            name,
            bars,
            popover: popover.downgrade(),
            target: RefCell::default(),
            read_at: RefCell::default(),
            ticket: std::cell::Cell::new(0),
        });
        let weak = Rc::downgrade(&this);
        this.button.connect_clicked(move |_| {
            let Some(view) = weak.upgrade() else { return };
            if let Some(p) = view.popover.upgrade() {
                p.popdown();
            }
            if let Some(open) = &open {
                open();
            }
        });
        this
    }

    /// A chat's subscription: its model's provider and the account it runs under, on its host (None: not listed).
    pub fn chat_target(network: &client_core::network::Network, host: &str, id: &str) -> Option<UsageTarget> {
        network.read(|app| {
            let s = app.hosts.remotes.get(host)?.chats.iter().find(|c| c.id == id)?;
            let model = s.model.as_ref().and_then(Option::as_deref).unwrap_or_default();
            let provider = match client_core::models::program(model) {
                "codex" => "codex",
                "antigravity" => "antigravity",
                _ => "claude",
            };
            Some(UsageTarget {
                host: host.to_owned(),
                provider: provider.into(),
                account: s.account.as_ref().and_then(Option::as_ref).map(|a| a.id.clone()),
            })
        })
    }

    /// Claude's on the host by key (where no chat says otherwise).
    pub fn claude_on(host: String) -> UsageTarget {
        UsageTarget { host, provider: "claude".into(), account: None }
    }

    /// Whose usage: the open chat's subscription (its model's provider, the account it runs under, on its host),
    /// else Claude's on this machine's host.
    fn whose_in(shell: &Rc<Shell>) -> Option<UsageTarget> {
        let item = shell.view.borrow().selected_chat.clone();
        if let Some(item) = item
            && let Some(found) = Self::chat_target(&shell.network, &item.host, &item.id)
        {
            return Some(found);
        }
        Some(Self::claude_on(shell.here()?))
    }

    pub fn refresh(self: &Rc<Self>) {
        let Some(target) = (self.whose)() else {
            self.button.set_visible(false);
            return;
        };
        let changed = self.target.borrow().as_ref() != Some(&target);
        if changed {
            *self.target.borrow_mut() = Some(target.clone());
            *self.read_at.borrow_mut() = None;
            self.show(&UsageRow::Placeholder);
        }
        if self
            .read_at
            .borrow()
            .is_some_and(|at| at.elapsed().as_secs() < client_core::subscriptions::USAGE_S)
        {
            return;
        }
        *self.read_at.borrow_mut() = Some(std::time::Instant::now());
        self.ticket.set(self.ticket.get() + 1);
        let ticket = self.ticket.get();
        let client = self.network.client(&target.host);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply =
                tokio_call::<_, AccountsReply>(client.clone(), client_core::subscriptions::list_msg())
                    .await;
            let Some(view) = weak.upgrade() else { return };
            if view.ticket.get() != ticket {
                return;
            }
            let row = main_menu::listed(&target, reply.as_ref().map_err(String::as_str));
            view.show(&row);
            if let UsageRow::Shown {
                read: Some(read), ..
            } = row
            {
                let reply = tokio_call::<_, AccountsReply>(client, read).await;
                if let Some(view) = weak.upgrade()
                    && view.ticket.get() == ticket
                {
                    let lines = main_menu::read(reply.as_ref().map_err(String::as_str));
                    view.bars_from(&lines, false);
                }
            }
        });
    }

    fn show(&self, row: &UsageRow) {
        match row {
            UsageRow::None => self.button.set_visible(false),
            UsageRow::Placeholder => {
                self.name.set_label(&say("subscriptions.checking", &[]));
                self.name.set_visible(true);
                self.bars_from(
                    &client_core::subscriptions::Lines::Bars {
                        groups: vec![],
                        notes: vec![],
                    },
                    true,
                );
                self.button.set_visible(true);
            }
            UsageRow::Shown {
                name, lines, stale, ..
            } => {
                self.name.set_label(name);
                self.name.set_visible(!name.is_empty());
                self.bars_from(lines, *stale);
                self.button.set_visible(true);
            }
        }
    }

    fn bars_from(&self, lines: &client_core::subscriptions::Lines, stale: bool) {
        while let Some(c) = self.bars.first_child() {
            self.bars.remove(&c);
        }
        let chars = (main_menu::min_width() / 8.0) as i32;
        // (four windows or more (Antigravity's): two by two, as Settings → Subscriptions has them (BaudeInternal#703))
        let columns = match lines {
            client_core::subscriptions::Lines::Bars { groups, .. }
                if groups.iter().any(|(_, cells)| cells.len() >= 4) =>
            {
                2
            }
            _ => 1,
        };
        let grid = crate::settings::limit_grid(lines, columns, Some(chars));
        grid.set_opacity(if stale {
            client_core::subscriptions::stale_opacity()
        } else {
            1.0
        });
        self.bars.append(&grid);
    }
}

#[allow(dead_code)]
fn label_of(action: Action) -> String {
    action.label()
}
