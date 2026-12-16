//! Settings → Subscriptions (subscriptionpage.Page) drawn from client-core's subscriptions: Group By, Sort By, Add
//! Subscription and the Hosts filter on one wrapping line; then the ledger, a boxed list per group, a row per
//! subscription; usage read as the page is shown and every 30 s while it is and the window's in front.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    host_filter::{HostChoice, HostsKey},
    subscriptions::{
        self as subs, AddWords, Card, CardAction, Group, Heading, HostSubs, Lines, SignIn,
        SignInCard, SignInEvent, Source, View,
    },
    wire::types::{AccountKind, AccountProvider, Accounts, AccountsMethod, AccountsReply, EndpointsReply},
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use super::{HostsFilter, save, tokio_call, wide_page};
use crate::app::Shell;

struct Page {
    shell: std::rc::Weak<Shell>,
    page: adw::PreferencesPage,
    body: gtk::Box,
    sections: RefCell<Vec<HostSubs>>,
    filter: RefCell<Option<Rc<HostsFilter>>>,
    by_host: gtk::Button,
    by_provider: gtk::Button,
    sorts: Vec<(&'static str, gtk::Button)>,
    laid: RefCell<Option<Vec<Group>>>,
    timer: RefCell<Option<glib::SourceId>>,
    listed_at: Cell<Option<std::time::Instant>>,
}

pub fn page(shell: &Rc<Shell>, _dialog: &adw::PreferencesDialog) -> adw::PreferencesPage {
    let page = wide_page(&say("subscriptions.title", &[]), "system-users-symbolic");
    let top = adw::PreferencesGroup::new();
    let bar = adw::WrapBox::builder()
        .child_spacing(18)
        .line_spacing(8)
        .build();
    let by_host = gtk::Button::builder()
        .label(say("new_session.host", &[]))
        .valign(gtk::Align::Center)
        .build();
    let by_provider = gtk::Button::builder()
        .label(say("meta_settings.provider", &[]))
        .valign(gtk::Align::Center)
        .build();
    let views = gtk::Box::builder()
        .css_classes(["linked"])
        .valign(gtk::Align::Center)
        .build();
    views.append(&by_host);
    views.append(&by_provider);
    let sorts_box = gtk::Box::builder()
        .css_classes(["linked"])
        .valign(gtk::Align::Center)
        .build();
    let sorts: Vec<(&'static str, gtk::Button)> = subs::SORTS
        .iter()
        .map(|(key, _)| {
            (
                *key,
                gtk::Button::builder().valign(gtk::Align::Center).build(),
            )
        })
        .collect();
    for (_, button) in &sorts {
        sorts_box.append(button);
    }
    for (said, choice) in [
        ("subscriptions.group_by", &views),
        ("subscriptions.sort_by", &sorts_box),
    ] {
        let part = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        part.append(
            &gtk::Label::builder()
                .label(say(said, &[]))
                .css_classes(["dim-label"])
                .valign(gtk::Align::Center)
                .build(),
        );
        part.append(choice);
        bar.append(&part);
    }
    let add = gtk::Button::builder()
        .label(say("subscriptions.add_subscription", &[]))
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    let ends = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    ends.append(&add);
    bar.append(&ends);
    top.add(&bar);
    page.add(&top);
    let body_group = adw::PreferencesGroup::new();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    body_group.add(&body);
    page.add(&body_group);
    let this = Rc::new(Page {
        shell: Rc::downgrade(shell),
        page: page.clone(),
        body,
        sections: RefCell::default(),
        filter: RefCell::default(),
        by_host,
        by_provider,
        sorts,
        laid: RefCell::default(),
        timer: RefCell::default(),
        listed_at: Cell::new(None),
    });
    let weak = Rc::downgrade(&this);
    let filter = HostsFilter::new(shell, HostsKey::Subscriptions, move || {
        if let Some(page) = weak.upgrade() {
            page.show_sections();
        }
    });
    ends.append(&filter.button);
    *this.filter.borrow_mut() = Some(filter);
    // (the add-subscription scenes: Add Subscription's chooser, or its OpenRouter form on the first host, opened once
    // the hosts are in)
    if let Some(scene) = shell.scene.iter().find(|s| *s == "add-subscription" || *s == "add-openrouter").cloned() {
        let weak = Rc::downgrade(&this);
        glib::timeout_add_local_once(std::time::Duration::from_millis(2000), move || {
            let Some(page) = weak.upgrade() else { return };
            if scene == "add-openrouter" {
                let host = page.filter.borrow().as_ref().and_then(|f| f.hosts().first().cloned());
                if let Some(host) = host {
                    page.add_openrouter(&host);
                }
            } else {
                page.pick_kind();
            }
        });
    }
    for (button, view) in [
        (&this.by_host, View::Host),
        (&this.by_provider, View::Provider),
    ] {
        let weak = Rc::downgrade(&this);
        button.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade()
                && let Some(shell) = page.shell.upgrade()
            {
                let kept = subs::set_view(&shell.settings.current(), view);
                save(&shell, |s| s.subscription_view = Some(kept));
                page.sync_buttons();
                page.arrange();
            }
        });
    }
    for (key, button) in &this.sorts {
        let (weak, key) = (Rc::downgrade(&this), *key);
        button.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade()
                && let Some(shell) = page.shell.upgrade()
            {
                let kept = subs::set_sort(&shell.settings.current(), key);
                save(&shell, |s| s.subscription_sort = kept);
                page.sync_buttons();
                page.arrange();
            }
        });
    }
    let weak = Rc::downgrade(&this);
    add.connect_clicked(move |_| {
        if let Some(page) = weak.upgrade() {
            page.pick_kind();
        }
    });
    this.sync_buttons();
    this.show_sections();
    let weak = Rc::downgrade(&this);
    page.connect_map(move |_| {
        if let Some(page) = weak.upgrade() {
            page.shown_now();
        }
    });
    let weak = Rc::downgrade(&this);
    page.connect_unmap(move |_| {
        if let Some(page) = weak.upgrade()
            && let Some(timer) = page.timer.borrow_mut().take()
        {
            timer.remove();
        }
    });
    // (the page holds its state while it's up: its widgets' handlers hold only weak refs)
    unsafe {
        page.set_data("baude-subscriptions", this);
    }
    page
}

impl Page {
    fn shell(&self) -> Option<Rc<Shell>> {
        self.shell.upgrade()
    }

    fn sync_buttons(&self) {
        let Some(shell) = self.shell() else { return };
        let settings = shell.settings.current();
        let now = subs::view(&settings);
        for (button, view) in [
            (&self.by_host, View::Host),
            (&self.by_provider, View::Provider),
        ] {
            if view == now {
                button.add_css_class("sort-on");
            } else {
                button.remove_css_class("sort-on");
            }
        }
        for (key, button) in &self.sorts {
            let (label, on) = subs::sort_label(&settings, key);
            button.set_label(&label);
            if on {
                button.add_css_class("sort-on");
            } else {
                button.remove_css_class("sort-on");
            }
        }
    }

    /// A section for each host under the filter, each listed (and its usage read once shown).
    fn show_sections(self: &Rc<Self>) {
        let shown = self
            .filter
            .borrow()
            .as_ref()
            .map(|f| f.shown())
            .unwrap_or_default();
        *self.sections.borrow_mut() = shown.iter().cloned().map(HostSubs::new).collect();
        self.arrange();
        for host in shown {
            self.list(&host);
        }
    }

    fn client(&self, host: &HostChoice) -> Option<client_core::connection::Client> {
        self.shell()?.network.client(&host.remote)
    }

    /// The host's accounts asked for again; its cards drawn from the answer, and those not read yet, read.
    fn list(self: &Rc<Self>, host: &HostChoice) {
        let client = self.client(host);
        let (weak, host) = (Rc::downgrade(self), host.clone());
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, AccountsReply>(client, subs::list_msg()).await;
            if let Some(page) = weak.upgrade() {
                page.took(&host, reply.as_ref().map_err(String::as_str));
            }
        });
    }

    fn took(self: &Rc<Self>, host: &HostChoice, reply: Result<&AccountsReply, &str>) {
        let unread = {
            let mut sections = self.sections.borrow_mut();
            let Some(section) = sections.iter_mut().find(|s| s.host.as_ref() == Some(host)) else {
                return;
            };
            let unread = section.took(reply);
            if section.ag_pending {
                let (weak, host) = (Rc::downgrade(self), host.clone());
                glib::timeout_add_local_once(Duration::from_secs(subs::PENDING_S), move || {
                    if let Some(page) = weak.upgrade()
                        && page.page.is_mapped()
                    {
                        page.list(&host);
                    }
                });
            }
            unread
        };
        if self.page.is_mapped() {
            self.read_usage(host, unread);
        }
        self.arrange();
    }

    fn read_usage(self: &Rc<Self>, host: &HostChoice, keys: Vec<String>) {
        let keys = {
            let mut sections = self.sections.borrow_mut();
            let Some(section) = sections.iter_mut().find(|s| s.host.as_ref() == Some(host)) else {
                return;
            };
            section.to_read(keys)
        };
        for key in keys {
            let client = self.client(host);
            let (weak, host) = (Rc::downgrade(self), host.clone());
            glib::spawn_future_local(async move {
                let reply = tokio_call::<_, AccountsReply>(client, subs::usage_msg(&key)).await;
                let Some(page) = weak.upgrade() else { return };
                if let Some(section) = page
                    .sections
                    .borrow_mut()
                    .iter_mut()
                    .find(|s| s.host.as_ref() == Some(&host))
                {
                    section.read(&key, reply.as_ref().map_err(String::as_str));
                }
                page.arrange();
            });
        }
    }

    /// The page in front: usage read now and every USAGE_S while the window's active; listed again unless just now.
    fn shown_now(self: &Rc<Self>) {
        let hosts: Vec<HostChoice> = self
            .sections
            .borrow()
            .iter()
            .filter_map(|s| s.host.clone())
            .collect();
        let recent = self
            .listed_at
            .get()
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        self.listed_at.set(Some(std::time::Instant::now()));
        for host in &hosts {
            if !recent {
                self.list(host);
            }
            let ids = self
                .sections
                .borrow()
                .iter()
                .find(|s| s.host.as_ref() == Some(host))
                .map(HostSubs::usage_ids)
                .unwrap_or_default();
            self.read_usage(host, ids);
        }
        if self.timer.borrow().is_none() {
            let weak = Rc::downgrade(self);
            let timer = glib::timeout_add_seconds_local(subs::USAGE_S as u32, move || {
                let Some(page) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let active = page.shell().is_some_and(|s| s.window.is_active());
                if active && page.page.is_mapped() {
                    let hosts: Vec<HostChoice> = page
                        .sections
                        .borrow()
                        .iter()
                        .filter_map(|s| s.host.clone())
                        .collect();
                    for host in hosts {
                        let ids = page
                            .sections
                            .borrow()
                            .iter()
                            .find(|s| s.host.as_ref() == Some(&host))
                            .map(HostSubs::usage_ids)
                            .unwrap_or_default();
                        page.read_usage(&host, ids);
                    }
                }
                glib::ControlFlow::Continue
            });
            *self.timer.borrow_mut() = Some(timer);
        }
    }

    /// The rows laid out again where that's changed.
    fn arrange(self: &Rc<Self>) {
        let Some(shell) = self.shell() else { return };
        let settings = shell.settings.current();
        let sections = self.sections.borrow();
        let groups = subs::arrange(&sections, subs::view(&settings), subs::sort(&settings));
        if self.laid.borrow().as_ref() == Some(&groups) {
            return;
        }
        let shown = sections.len();
        drop(sections);
        while let Some(child) = self.body.first_child() {
            self.body.remove(&child);
        }
        for group in &groups {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
            if subs::heading_shown(&group.heading, shown) {
                match &group.heading {
                    Heading::Exhausted => column.append(
                        &gtk::Label::builder()
                            .label(say("subscriptions.exhausted", &[]))
                            .xalign(0.0)
                            .css_classes(["heading"])
                            .build(),
                    ),
                    Heading::Host(name) | Heading::Error(name) => column.append(
                        &gtk::Label::builder()
                            .label(name.as_str())
                            .xalign(0.0)
                            .css_classes(["title-4"])
                            .build(),
                    ),
                    Heading::Provider { title, logo, .. } => {
                        column.append(&provider_heading(title, logo))
                    }
                    Heading::All => {}
                }
            }
            let list = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .css_classes(["boxed-list"])
                .build();
            if let Some(error) = &group.error {
                list.append(
                    &adw::ActionRow::builder()
                        .title(glib::markup_escape_text(error).as_str())
                        .sensitive(false)
                        .build(),
                );
            }
            for (card, tag) in &group.cards {
                list.append(&self.card_row(card, *tag));
            }
            column.append(&list);
            self.body.append(&column);
        }
        *self.laid.borrow_mut() = Some(groups);
    }

    fn card_row(self: &Rc<Self>, card: &Card, tag: bool) -> adw::ActionRow {
        let row = adw::ActionRow::builder().activatable(false).build();
        let who = gtk::Box::builder()
            .spacing(8)
            .valign(gtk::Align::Start)
            .margin_top(12)
            .build();
        who.append(&gtk::Image::from_icon_name(&format!(
            "baude-model-{}-symbolic",
            subs::logo_of(&card.provider)
        )));
        who.append(
            &gtk::Label::builder()
                .label(card.name.as_str())
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build(),
        );
        if tag {
            who.append(&host_tag(&card.host));
        }
        if card.disabled {
            who.append(
                &gtk::Label::builder()
                    .label(say("subscriptions.disabled", &[]))
                    .css_classes(["dim-label"])
                    .build(),
            );
        }
        row.add_prefix(&who);
        if let Some(lines) = &card.lines {
            let grid = limit_grid(lines, 2, None);
            grid.set_opacity(if card.stale {
                subs::stale_opacity()
            } else {
                1.0
            });
            let holder = gtk::Box::builder()
                .width_request(subs::LEDGER_W as i32)
                .valign(gtk::Align::Center)
                .build();
            let said = matches!(lines, Lines::Said(_));
            grid.set_valign(if said {
                gtk::Align::Start
            } else {
                gtk::Align::Center
            });
            grid.set_margin_top(if said { 14 } else { 10 });
            grid.set_margin_bottom(if said { 14 } else { 10 });
            holder.append(&grid);
            row.add_suffix(&holder);
        }
        let more = self.card_menu(card);
        more.set_valign(gtk::Align::Start);
        more.set_margin_top(6);
        row.add_suffix(&more);
        row
    }

    fn card_menu(self: &Rc<Self>, card: &Card) -> gtk::MenuButton {
        let menu = gio_menu();
        let actions = gtk::gio::SimpleActionGroup::new();
        for section in card.menu() {
            let part = gtk::gio::Menu::new();
            for item in section {
                let name = format!("{:?}", item.action).to_lowercase();
                let action = match item.check {
                    Some(on) => gtk::gio::SimpleAction::new_stateful(&name, None, &on.to_variant()),
                    None => gtk::gio::SimpleAction::new(&name, None),
                };
                let (weak, card, which) = (Rc::downgrade(self), card.clone(), item.action);
                action.connect_activate(move |_, _| {
                    if let Some(page) = weak.upgrade() {
                        page.card_action(&card, which);
                    }
                });
                actions.add_action(&action);
                part.append(Some(&item.label), Some(&format!("account.{name}")));
            }
            menu.append_section(None, &part);
        }
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .menu_model(&menu)
            .valign(gtk::Align::Center)
            .tooltip_text(say("subscriptions.more_tip", &[]))
            .css_classes(["flat"])
            .build();
        more.insert_action_group("account", Some(&actions));
        more
    }

    fn host_of(&self, card: &Card) -> Option<HostChoice> {
        self.sections
            .borrow()
            .iter()
            .filter_map(|s| s.host.clone())
            .find(|h| h.key == card.host_key)
    }

    fn card_action(self: &Rc<Self>, card: &Card, action: CardAction) {
        let Some(host) = self.host_of(card) else {
            return;
        };
        match action {
            CardAction::Disable | CardAction::AutoDisable | CardAction::AutoResume => {
                let Some(msg) = card.switch(action) else {
                    return;
                };
                let client = self.client(&host);
                let weak = Rc::downgrade(self);
                glib::spawn_future_local(async move {
                    let reply = tokio_call::<_, AccountsReply>(client, msg).await;
                    if let Some(page) = weak.upgrade() {
                        if let Some(error) = reply
                            .as_ref()
                            .err()
                            .map(String::as_str)
                            .or_else(|| reply.as_ref().ok().and_then(|r| r.error.as_deref()))
                        {
                            crate::dialogs::toast(&page.page, error);
                        }
                        page.took(&host, reply.as_ref().map_err(String::as_str));
                    }
                });
            }
            CardAction::Rename => self.rename(&host, card),
            CardAction::SignInAgain => self.sign_in_again(&host, card),
            CardAction::Remove => self.remove(&host, card),
        }
    }

    /// Add Subscription…: the host, then which kind (by logo; one not installed on the host greyed, said so), then
    /// that kind's own Add.
    fn pick_kind(self: &Rc<Self>) {
        let Some(shell) = self.shell() else { return };
        let filter = self.filter.borrow().clone();
        let hosts = filter.as_ref().map(|f| f.hosts()).unwrap_or_default();
        let shown = filter.as_ref().map(|f| f.shown()).unwrap_or_default();
        let first = shown.first().cloned().or_else(|| hosts.first().cloned());
        let rows = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let names: Vec<&str> = hosts.iter().map(|h| h.name.as_str()).collect();
        let host_row = adw::ComboRow::builder()
            .title(say("new_session.host", &[]))
            .model(&gtk::StringList::new(&names))
            .build();
        if let Some(first) = &first
            && let Some(at) = hosts.iter().position(|h| h == first)
        {
            host_row.set_selected(at as u32);
        }
        rows.append(&host_row);
        let dialog = adw::AlertDialog::builder()
            .heading(say("subscriptions.add_heading", &[]))
            .extra_child(&rows)
            .close_response("cancel")
            .default_response("cancel")
            .build();
        dialog.add_response("cancel", &say("common.cancel", &[]));
        let kinds: Rc<Vec<(String, adw::ActionRow, gtk::Image)>> = Rc::new(
            subs::PROVIDERS
                .iter()
                .map(|(provider, title, logo)| {
                    let row = adw::ActionRow::builder().title(say(title, &[])).build();
                    row.add_prefix(&gtk::Image::from_icon_name(&format!(
                        "baude-model-{logo}-symbolic"
                    )));
                    let next = gtk::Image::from_icon_name("go-next-symbolic");
                    row.add_suffix(&next);
                    rows.append(&row);
                    ((*provider).to_owned(), row, next)
                })
                .collect(),
        );
        // (OpenRouter, BaudeInternal#655: an OpenAI-compatible endpoint added with its key, its models pi's)
        let openrouter = adw::ActionRow::builder()
            .title(say("subscriptions.openrouter", &[]))
            .activatable(true)
            .build();
        openrouter.add_prefix(&gtk::Image::from_icon_name("web-browser-symbolic"));
        openrouter.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        rows.append(&openrouter);
        let openrouter_for = {
            let (weak, hosts, row) = (Rc::downgrade(self), hosts.clone(), openrouter.downgrade());
            move |at: u32| {
                let (Some(page), Some(row)) = (weak.upgrade(), row.upgrade()) else { return };
                let Some(host) = hosts.get(at as usize) else {
                    row.set_visible(false);
                    return;
                };
                let (takes, on) = page.openrouter_state(host);
                row.set_visible(takes);
                row.set_subtitle(&glib::markup_escape_text(&if on {
                    say("subscriptions.openrouter_added", &[("host", host.name.clone().into())])
                } else {
                    say("subscriptions.openrouter_tip", &[])
                }));
            }
        };
        let openrouter_for = Rc::new(openrouter_for);
        openrouter_for(host_row.selected());
        let section_for = {
            let (weak, hosts) = (Rc::downgrade(self), hosts.clone());
            move |at: u32| -> Option<HostSubs> {
                let page = weak.upgrade()?;
                let host = hosts.get(at as usize)?.clone();
                let found = page
                    .sections
                    .borrow()
                    .iter()
                    .find(|s| s.host.as_ref() == Some(&host))
                    .cloned();
                Some(found.unwrap_or_else(|| HostSubs::new(host)))
            }
        };
        let grey = {
            let kinds = Rc::clone(&kinds);
            move |section: &HostSubs| {
                for ((_, _, _, missing), (_, row, next)) in
                    subs::kinds(section).iter().zip(kinds.iter())
                {
                    let off = missing.is_some();
                    row.set_activatable(!off);
                    row.set_sensitive(!off);
                    next.set_visible(!off);
                    row.set_subtitle(&glib::markup_escape_text(
                        missing.as_deref().unwrap_or_default(),
                    ));
                }
            }
        };
        let grey = Rc::new(grey);
        if let Some(section) = section_for(host_row.selected()) {
            grey(&section);
        }
        let section_for = Rc::new(section_for);
        {
            let (grey, section_for, weak) = (
                Rc::clone(&grey),
                Rc::clone(&section_for),
                Rc::downgrade(self),
            );
            let openrouter_for = Rc::clone(&openrouter_for);
            host_row.connect_selected_notify(move |row| {
                openrouter_for(row.selected());
                let Some(section) = section_for(row.selected()) else {
                    return;
                };
                grey(&section);
                let (Some(page), Some(host)) = (weak.upgrade(), section.host.clone()) else {
                    return;
                };
                let client = page.client(&host);
                let (grey, section_for, at, openrouter_for) = (
                    Rc::clone(&grey),
                    Rc::clone(&section_for),
                    row.selected(),
                    Rc::clone(&openrouter_for),
                );
                glib::spawn_future_local(async move {
                    let reply = tokio_call::<_, AccountsReply>(client, subs::list_msg()).await;
                    // (its hello may have come meanwhile: OpenRouter's row read again)
                    openrouter_for(at);
                    if let Some(mut section) = section_for(at) {
                        section.took(reply.as_ref().map_err(String::as_str));
                        grey(&section);
                    }
                });
            });
        }
        {
            let (weak, kinds, dialog_ref, section_for) = (
                Rc::downgrade(self),
                Rc::clone(&kinds),
                dialog.downgrade(),
                Rc::clone(&section_for),
            );
            let host_row = host_row.downgrade();
            let (openrouter, hosts) = (openrouter.downgrade(), hosts.clone());
            rows.connect_row_activated(move |_, row| {
                if openrouter.upgrade().is_some_and(|o| o.upcast_ref::<gtk::ListBoxRow>() == row) {
                    if let Some(dialog) = dialog_ref.upgrade() {
                        dialog.close();
                    }
                    if let (Some(page), Some(host_row)) = (weak.upgrade(), host_row.upgrade())
                        && let Some(host) = hosts.get(host_row.selected() as usize)
                    {
                        page.add_openrouter(host);
                    }
                    return;
                }
                let Some((provider, ..)) = kinds
                    .iter()
                    .find(|(_, r, _)| r.upcast_ref::<gtk::ListBoxRow>() == row)
                else {
                    return;
                };
                if !row.is_activatable() {
                    return;
                }
                if let Some(dialog) = dialog_ref.upgrade() {
                    dialog.close();
                }
                let (Some(page), Some(host_row)) = (weak.upgrade(), host_row.upgrade()) else {
                    return;
                };
                if let Some(section) = section_for(host_row.selected()) {
                    page.add_account(&section, provider);
                }
            });
        }
        dialog.present(Some(&shell.window));
    }

    /// A form dialog over the page that stays open till what's sent is done (Close its only response).
    fn form(
        &self,
        heading: &str,
        submit: &str,
    ) -> (adw::AlertDialog, gtk::Box, gtk::Label, gtk::Button) {
        let dialog = adw::AlertDialog::builder()
            .heading(heading)
            .close_response("cancel")
            .build();
        let form = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .width_request(360)
            .build();
        let status = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .selectable(true)
            .visible(false)
            .build();
        let button = gtk::Button::builder()
            .label(submit)
            .css_classes(["suggested-action"])
            .build();
        dialog.set_extra_child(Some(&form));
        dialog.add_response("cancel", &say("common.close", &[]));
        (dialog, form, status, button)
    }

    /// msg sent from a dialog: closed once done, else why not said in it.
    fn send(
        self: &Rc<Self>,
        host: &HostChoice,
        dialog: &adw::AlertDialog,
        status: &gtk::Label,
        inputs: Vec<gtk::Widget>,
        msg: Accounts,
    ) {
        for w in &inputs {
            w.set_sensitive(false);
        }
        let client = self.client(host);
        let (weak, host, dialog, status) = (
            Rc::downgrade(self),
            host.clone(),
            dialog.downgrade(),
            status.downgrade(),
        );
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, AccountsReply>(client, msg).await;
            let Some(page) = weak.upgrade() else { return };
            page.took(&host, reply.as_ref().map_err(String::as_str));
            let failed = reply
                .as_ref()
                .err()
                .map(String::as_str)
                .or_else(|| reply.as_ref().ok().and_then(|r| r.error.as_deref()));
            match failed {
                Some(error) => {
                    if let Some(status) = status.upgrade() {
                        status.set_text(error);
                        status.set_visible(true);
                    }
                    for w in &inputs {
                        w.set_sensitive(true);
                    }
                }
                None => {
                    if let Some(dialog) = dialog.upgrade() {
                        dialog.close();
                    }
                }
            }
        });
    }

    fn add_account(self: &Rc<Self>, section: &HostSubs, provider: &str) {
        let Some(host) = section.host.clone() else {
            return;
        };
        let words = Rc::new(subs::add_words(provider, section.claude_cli));
        let (dialog, form, status, submit) =
            self.form(&words.heading, words.button(words.sources[0]));
        let name = gtk::Entry::builder()
            .placeholder_text(say("subscriptions.name_hint", &[]))
            .build();
        form.append(&name);
        let source = Rc::new(Cell::new(words.sources[0]));
        let tabs = gtk::Box::builder()
            .css_classes(["linked"])
            .homogeneous(true)
            .build();
        let token = gtk::PasswordEntry::builder()
            .placeholder_text(&words.token_hint)
            .show_peek_icon(true)
            .visible(words.sources[0] == Source::Token)
            .build();
        let folder = gtk::Entry::builder()
            .placeholder_text(&words.folder_hint)
            .visible(false)
            .build();
        let card = SignInView::new(self, &host, &dialog, &submit);
        let mut group: Option<gtk::ToggleButton> = None;
        if words.sources.len() > 1 {
            for s in &words.sources {
                let tab = gtk::ToggleButton::builder()
                    .label(AddWords::tab(*s))
                    .active(*s == words.sources[0])
                    .build();
                if let Some(first) = &group {
                    tab.set_group(Some(first));
                } else {
                    group = Some(tab.clone());
                }
                let (source, token, folder, submit, words, s, card) = (
                    Rc::clone(&source),
                    token.clone(),
                    folder.clone(),
                    submit.clone(),
                    Rc::clone(&words),
                    *s,
                    Rc::clone(&card),
                );
                tab.connect_toggled(move |tab| {
                    if !tab.is_active() {
                        return;
                    }
                    source.set(s);
                    card.dismiss();
                    token.set_visible(s == Source::Token);
                    folder.set_visible(s == Source::Folder);
                    submit.set_label(words.button(s));
                    submit.set_sensitive(s != Source::Token || !token.text().trim().is_empty());
                    if s == Source::Token {
                        token.grab_focus();
                    } else if s == Source::Folder {
                        folder.grab_focus();
                    }
                });
                tabs.append(&tab);
            }
            form.append(&tabs);
        }
        form.append(&token);
        form.append(&folder);
        form.append(&card.root);
        form.append(&status);
        form.append(&submit);
        if words.sources[0] == Source::Token {
            submit.set_sensitive(false);
        }
        {
            let (submit, source) = (submit.clone(), Rc::clone(&source));
            token.connect_changed(move |t| {
                if source.get() == Source::Token {
                    submit.set_sensitive(!t.text().trim().is_empty());
                }
            });
        }
        let save = {
            let (weak, host, provider) = (Rc::downgrade(self), host.clone(), provider.to_owned());
            let (name, token, folder, status, dialog, tabs, card, source) = (
                name.clone(),
                token.clone(),
                folder.clone(),
                status.clone(),
                dialog.clone(),
                tabs.clone(),
                Rc::clone(&card),
                Rc::clone(&source),
            );
            move || {
                let Some(page) = weak.upgrade() else { return };
                let label = name.text().trim().to_owned();
                if label.is_empty() {
                    name.grab_focus();
                    return;
                }
                let text = match source.get() {
                    Source::Token => token.text().trim().to_owned(),
                    Source::Folder => folder.text().trim().to_owned(),
                    Source::Login => String::new(),
                };
                if source.get() != Source::Login && text.is_empty() {
                    if source.get() == Source::Token {
                        token.grab_focus();
                    } else {
                        folder.grab_focus();
                    }
                    return;
                }
                let msg = subs::add_msg(&provider, source.get(), &label, &text);
                status.set_visible(false);
                let inputs: Vec<gtk::Widget> = vec![
                    name.clone().upcast(),
                    tabs.clone().upcast(),
                    token.clone().upcast(),
                    folder.clone().upcast(),
                ];
                if source.get() == Source::Login {
                    let signing = if provider == "antigravity" {
                        "subscriptions.antigravity_signing_in"
                    } else {
                        "sign_in.signing_in"
                    };
                    card.start(msg, provider == "codex", signing, inputs);
                } else {
                    card.cancelled();
                    page.send(&host, &dialog, &status, inputs, msg);
                }
            }
        };
        let save = Rc::new(save);
        {
            let save = Rc::clone(&save);
            submit.connect_clicked(move |_| save());
        }
        *card.again.borrow_mut() = Some(Box::new({
            let save = Rc::clone(&save);
            move || save()
        }));
        for entry in [
            name.upcast_ref::<gtk::Widget>(),
            folder.upcast_ref(),
            token.upcast_ref(),
        ] {
            let save = Rc::clone(&save);
            if let Some(e) = entry.downcast_ref::<gtk::Entry>() {
                e.connect_activate(move |_| save());
            } else if let Some(e) = entry.downcast_ref::<gtk::PasswordEntry>() {
                e.connect_activate(move |_| save());
            }
        }
        let card_stop = Rc::clone(&card);
        dialog.connect_response(None, move |_, _| card_stop.stop());
        // (Tab: the name, the picked box, the button, then the switcher: BaudeInternal#529)
        crate::dialogs::tab_order(
            &dialog,
            vec![
                name.clone().upcast(),
                token.clone().upcast(),
                folder.clone().upcast(),
                submit.clone().upcast(),
                tabs.clone().upcast(),
            ],
        );
        if let Some(shell) = self.shell() {
            dialog.present(Some(&shell.window));
        }
        name.grab_focus();
    }

    /// Whether host takes Add OpenRouter, and whether it has it (its models listed).
    fn openrouter_state(&self, host: &HostChoice) -> (bool, bool) {
        let Some(shell) = self.shell() else { return (false, false) };
        shell
            .network
            .read(|app| {
                let info = app.hosts.remotes.get(&host.remote)?.info.clone()?;
                Some((subs::takes_openrouter(&info), subs::openrouter_on(&info)))
            })
            .unwrap_or((false, false))
    }

    /// Add OpenRouter on host (BaudeInternal#655): its API key, or $NAME for one in the host's environment, sent as
    /// endpoint_add; where it's there already, its key replaced, or it removed (endpoint_remove). The host lists its
    /// models again at once.
    fn add_openrouter(self: &Rc<Self>, host: &HostChoice) {
        let (_, on) = self.openrouter_state(host);
        let (dialog, form, status, submit) = self.form(
            &say("subscriptions.openrouter_heading", &[("host", host.name.clone().into())]),
            &say(
                if on {
                    "subscriptions.openrouter_replace"
                } else {
                    "subscriptions.openrouter_add"
                },
                &[],
            ),
        );
        let key = gtk::PasswordEntry::builder()
            .placeholder_text(say("subscriptions.openrouter_key_hint", &[]))
            .show_peek_icon(true)
            .build();
        form.append(&key);
        form.append(&status);
        form.append(&submit);
        submit.set_sensitive(false);
        let remove = gtk::Button::builder()
            .label(say("subscriptions.openrouter_remove", &[]))
            .css_classes(["destructive-action"])
            .visible(on)
            .build();
        form.append(&remove);
        {
            let submit = submit.clone();
            key.connect_changed(move |k| submit.set_sensitive(!k.text().trim().is_empty()));
        }
        // (sent: the dialog closed once the host has it, else its refusal said in it)
        let ask = {
            let (weak, host, dialog, status) =
                (Rc::downgrade(self), host.clone(), dialog.downgrade(), status.downgrade());
            // (weak: the widgets hold this closure, which mustn't hold them back)
            let inputs: Vec<glib::WeakRef<gtk::Widget>> = [
                key.clone().upcast::<gtk::Widget>(),
                submit.clone().upcast(),
                remove.clone().upcast(),
            ]
            .iter()
            .map(|w| w.downgrade())
            .collect();
            move |add: Option<String>| {
                let Some(page) = weak.upgrade() else { return };
                for w in inputs.iter().filter_map(|w| w.upgrade()) {
                    w.set_sensitive(false);
                }
                let client = page.client(&host);
                let (dialog, status, inputs) = (dialog.clone(), status.clone(), inputs.clone());
                glib::spawn_future_local(async move {
                    let reply = match add {
                        Some(key) => {
                            tokio_call::<_, EndpointsReply>(client, subs::openrouter_add(&key)).await
                        }
                        None => tokio_call::<_, EndpointsReply>(client, subs::openrouter_remove()).await,
                    };
                    match reply {
                        Ok(_) => {
                            if let Some(dialog) = dialog.upgrade() {
                                dialog.close();
                            }
                        }
                        Err(error) => {
                            if let Some(status) = status.upgrade() {
                                status.set_text(&error);
                                status.set_visible(true);
                            }
                            for w in inputs.iter().filter_map(|w| w.upgrade()) {
                                w.set_sensitive(true);
                            }
                        }
                    }
                });
            }
        };
        let ask = Rc::new(ask);
        let send = {
            let (ask, key) = (Rc::clone(&ask), key.downgrade());
            move || {
                let Some(key) = key.upgrade() else { return };
                let text = key.text().trim().to_owned();
                if !text.is_empty() {
                    ask(Some(text));
                }
            }
        };
        let send = Rc::new(send);
        {
            let send = Rc::clone(&send);
            submit.connect_clicked(move |_| send());
        }
        {
            let send = Rc::clone(&send);
            key.connect_activate(move |_| send());
        }
        remove.connect_clicked(move |_| ask(None));
        if let Some(shell) = self.shell() {
            dialog.present(Some(&shell.window));
        }
        key.grab_focus();
    }

    fn rename(self: &Rc<Self>, host: &HostChoice, card: &Card) {
        let (dialog, form, status, submit) = self.form(
            &say(
                "subscriptions.rename_heading",
                &[("name", card.name.clone().into())],
            ),
            &say("common.rename", &[]),
        );
        let name = gtk::Entry::builder()
            .text(card.name.as_str())
            .placeholder_text(say("subscriptions.name_hint", &[]))
            .build();
        form.append(&name);
        form.append(&status);
        form.append(&submit);
        let save = {
            let (weak, host, id, name, dialog, status) = (
                Rc::downgrade(self),
                host.clone(),
                card.account_id().to_owned(),
                name.clone(),
                dialog.clone(),
                status.clone(),
            );
            Rc::new(move || {
                let text = name.text().trim().to_owned();
                if let (Some(page), false) = (weak.upgrade(), text.is_empty()) {
                    page.send(
                        &host,
                        &dialog,
                        &status,
                        vec![name.clone().upcast()],
                        subs::rename_msg(&id, &text),
                    );
                }
            })
        };
        let s = Rc::clone(&save);
        submit.connect_clicked(move |_| s());
        name.connect_activate(move |_| save());
        if let Some(shell) = self.shell() {
            dialog.present(Some(&shell.window));
        }
        crate::widgets::focus_all(&name);
    }

    fn sign_in_again(self: &Rc<Self>, host: &HostChoice, card: &Card) {
        let Some(account) = card.account.clone() else {
            return;
        };
        if account.kind == AccountKind::Token {
            let (dialog, form, status, submit) = self.form(
                &say(
                    "subscriptions.replace_heading",
                    &[("name", card.name.clone().into())],
                ),
                &say("common.save", &[]),
            );
            let token = gtk::PasswordEntry::builder()
                .placeholder_text(say("subscriptions.token_hint", &[]))
                .show_peek_icon(true)
                .build();
            form.append(&token);
            form.append(&status);
            form.append(&submit);
            let save = {
                let (weak, host, id, token, dialog, status) = (
                    Rc::downgrade(self),
                    host.clone(),
                    card.account_id().to_owned(),
                    token.clone(),
                    dialog.clone(),
                    status.clone(),
                );
                Rc::new(move || {
                    if let Some(page) = weak.upgrade() {
                        let text = token.text().trim().to_owned();
                        page.send(
                            &host,
                            &dialog,
                            &status,
                            vec![token.clone().upcast()],
                            subs::token_msg(&id, &text),
                        );
                    }
                })
            };
            let s = Rc::clone(&save);
            submit.connect_clicked(move |_| s());
            token.connect_activate(move |_| save());
            if let Some(shell) = self.shell() {
                dialog.present(Some(&shell.window));
            }
            token.grab_focus();
            return;
        }
        let (dialog, form, status, submit) = self.form(
            &say(
                "subscriptions.sign_in_heading",
                &[("name", card.name.clone().into())],
            ),
            &say("sign_in.sign_in", &[]),
        );
        let missing = self
            .sections
            .borrow()
            .iter()
            .find(|s| s.host.as_ref() == Some(host))
            .and_then(|s| s.missing.get("codex").cloned());
        if account.provider == AccountProvider::Codex
            && let Some(dep) = missing
        {
            let rows = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .css_classes(["boxed-list"])
                .build();
            rows.append(&super::deps::dep_row(
                &dep,
                Some(&client_core::deps_page::title(
                    &dep,
                    &subs::title_of("codex"),
                )),
                &self.page,
            ));
            form.set_size_request(480, -1);
            form.append(&rows);
            if let Some(shell) = self.shell() {
                dialog.present(Some(&shell.window));
            }
            return;
        }
        let view = SignInView::new(self, host, &dialog, &submit);
        form.append(&view.root);
        form.append(&status);
        form.append(&submit);
        let codex = account.provider == AccountProvider::Codex;
        let signing = if account.provider == AccountProvider::Antigravity {
            "subscriptions.antigravity_signing_in"
        } else {
            "sign_in.signing_in"
        };
        let start = {
            let (view, account) = (Rc::clone(&view), account.clone());
            Rc::new(move || view.start(subs::sign_in_again_msg(&account), codex, signing, vec![]))
        };
        *view.again.borrow_mut() = Some(Box::new({
            let start = Rc::clone(&start);
            move || start()
        }));
        let s = Rc::clone(&start);
        submit.connect_clicked(move |_| s());
        let v = Rc::clone(&view);
        dialog.connect_response(None, move |_, _| v.stop());
        if let Some(shell) = self.shell() {
            dialog.present(Some(&shell.window));
        }
        start();
    }

    fn remove(self: &Rc<Self>, host: &HostChoice, card: &Card) {
        let dialog = adw::AlertDialog::builder()
            .heading(say(
                "subscriptions.remove_heading",
                &[("name", card.name.clone().into())],
            ))
            .default_response("cancel")
            .close_response("cancel")
            .build();
        dialog.add_response("cancel", &say("common.cancel", &[]));
        dialog.add_response("remove", &say("common.remove", &[]));
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        let (weak, host, id) = (
            Rc::downgrade(self),
            host.clone(),
            card.account_id().to_owned(),
        );
        dialog.connect_response(Some("remove"), move |_, _| {
            let Some(page) = weak.upgrade() else { return };
            let client = page.client(&host);
            let (weak, host, id) = (Rc::downgrade(&page), host.clone(), id.clone());
            glib::spawn_future_local(async move {
                let reply = tokio_call::<_, AccountsReply>(client, subs::remove_msg(&id)).await;
                if let Some(page) = weak.upgrade() {
                    if let Some(error) = reply
                        .as_ref()
                        .err()
                        .map(String::as_str)
                        .or_else(|| reply.as_ref().ok().and_then(|r| r.error.as_deref()))
                    {
                        crate::dialogs::toast(&page.page, error);
                    }
                    page.took(&host, reply.as_ref().map_err(String::as_str));
                }
            });
        });
        if let Some(shell) = self.shell() {
            dialog.present(Some(&shell.window));
        }
    }
}

fn gio_menu() -> gtk::gio::Menu {
    gtk::gio::Menu::new()
}

/// A provider's heading: its logo and name.
pub fn provider_heading(title: &str, logo: &str) -> gtk::Box {
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    heading.append(&gtk::Image::from_icon_name(&format!(
        "baude-model-{logo}-symbolic"
    )));
    heading.append(
        &gtk::Label::builder()
            .label(title)
            .hexpand(true)
            .xalign(0.0)
            .css_classes(["heading"])
            .build(),
    );
    heading
}

/// A host's name in a faint rounded box (widgets.host_tag, apart).
pub fn host_tag(name: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(name)
        .valign(gtk::Align::Center)
        .css_classes(["host-tag", "chat-host", "mono", "apart"])
        .build()
}

/// A card's usage drawn (subscriptionparts.limit_lines): cells two to a line, headings, notes; or one line said.
pub fn limit_grid(lines: &Lines, columns: usize, narrow: Option<i32>) -> gtk::Grid {
    let grid = gtk::Grid::builder()
        .column_spacing(20)
        .row_spacing(8)
        .column_homogeneous(true)
        .build();
    match lines {
        Lines::Said(text) => {
            let label = gtk::Label::builder()
                .label(text.as_str())
                .xalign(0.0)
                .halign(gtk::Align::Start)
                .css_classes(["dim-label"])
                .build();
            match narrow {
                Some(chars) => {
                    label.set_wrap(true);
                    label.set_max_width_chars(chars);
                }
                None => label.set_ellipsize(gtk::pango::EllipsizeMode::End),
            }
            grid.attach(&label, 0, 0, columns as i32, 1);
        }
        Lines::Bars { groups, notes } => {
            let mut y = 0;
            for (heading, cells) in groups {
                if let Some(heading) = heading {
                    grid.attach(
                        &gtk::Label::builder()
                            .label(heading.as_str())
                            .xalign(0.0)
                            .css_classes(["caption-heading"])
                            .build(),
                        0,
                        y,
                        columns as i32,
                        1,
                    );
                    y += 1;
                }
                for (i, cell) in cells.iter().enumerate() {
                    let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
                    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                    let name = gtk::Label::builder()
                        .label(cell.name.as_str())
                        .xalign(0.0)
                        .hexpand(true)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .css_classes(["caption"])
                        .build();
                    if narrow.is_some() {
                        name.set_max_width_chars(1);
                    }
                    line.append(&name);
                    if let Some(resets) = &cell.resets {
                        line.append(
                            &gtk::Label::builder()
                                .label(resets.as_str())
                                .css_classes(["caption", "dim-label"])
                                .tooltip_text(cell.tip.as_str())
                                .build(),
                        );
                    }
                    column.append(&line);
                    column.append(&usage_meter(cell.fraction, &cell.percent));
                    let at = i as i32;
                    let c = columns as i32;
                    grid.attach(
                        &column,
                        at % c,
                        y + at / c,
                        if cell.lone { c } else { 1 },
                        1,
                    );
                }
                y += cells.len().div_ceil(columns) as i32;
            }
            for note in notes {
                let label = gtk::Label::builder()
                    .label(note.as_str())
                    .xalign(0.0)
                    .wrap(true)
                    .css_classes(["dim-label", "caption"])
                    .build();
                if let Some(chars) = narrow {
                    label.set_max_width_chars(chars);
                }
                grid.attach(&label, 0, y, columns as i32, 1);
                y += 1;
            }
        }
    }
    grid
}

/// A limit as the context bar: its used fraction, its percentage at its start (over the fill in the window's
/// background colour, after it in the text colour), the accent however full (chatparts.ContextMeter, start).
pub fn usage_meter(fraction: f64, text: &str) -> gtk::Overlay {
    let bar = gtk::LevelBar::builder()
        .min_value(0.0)
        .max_value(1.0)
        .value(fraction)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .width_request(110)
        .css_classes(["context-meter"])
        .build();
    for name in ["low", "high", "full"] {
        bar.remove_offset_value(Some(name));
    }
    for (name, at) in [("ctx-low", 0.6), ("ctx-mid", 0.85), ("ctx-high", 1.0)] {
        bar.add_offset_value(name, at);
    }
    let words = gtk::DrawingArea::builder().can_target(false).build();
    let text_said = text.to_owned();
    let text = text.to_owned();
    let bar_ref = bar.downgrade();
    words.set_draw_func(move |area, cr, width, height| {
        let Some(bar) = bar_ref.upgrade() else { return };
        let layout = area.create_pango_layout(Some(&text));
        let attrs = gtk::pango::AttrList::new();
        attrs.insert(gtk::pango::AttrFloat::new_scale(0.8));
        attrs.insert(gtk::pango::AttrFontFeatures::new("tnum"));
        layout.set_attributes(Some(&attrs));
        layout.set_ellipsize(gtk::pango::EllipsizeMode::End);
        layout.set_width((width - 6).max(1) * gtk::pango::SCALE);
        let (_, text_h) = layout.pixel_size();
        let fill = (f64::from(width) * bar.value()).floor();
        let fg = area.color();
        #[allow(deprecated)]
        let bg = area
            .style_context()
            .lookup_color("window_bg_color")
            .unwrap_or(gdk::RGBA::WHITE);
        for (x0, x1, colour) in [(0.0, fill, bg), (fill, f64::from(width), fg)] {
            if x1 <= x0 {
                continue;
            }
            cr.save().ok();
            cr.rectangle(x0, 0.0, x1 - x0, f64::from(height));
            cr.clip();
            cr.set_source_rgba(
                colour.red().into(),
                colour.green().into(),
                colour.blue().into(),
                colour.alpha().into(),
            );
            cr.move_to(5.0, (f64::from(height) - f64::from(text_h)) / 2.0);
            pangocairo::functions::show_layout(cr, &layout);
            cr.restore().ok();
        }
    });
    let meter = gtk::Overlay::builder().child(&bar).hexpand(true).build();
    meter.add_overlay(&words);
    meter.update_property(&[gtk::accessible::Property::Description(&text_said)]);
    meter
}

/// A sign-in's card in a dialog's form (subscriptionpage._ClaudeLogin / CodexLogin), drawn from client-core's
/// SignInCard as the host says the sign-in goes.
pub struct SignInView {
    pub root: gtk::Box,
    page: std::rc::Weak<Page>,
    host: HostChoice,
    dialog: glib::WeakRef<adw::AlertDialog>,
    submit: gtk::Button,
    title: gtk::Label,
    body: gtk::Label,
    code_row: gtk::Box,
    code: gtk::Entry,
    go: gtk::Button,
    device_row: gtk::Box,
    device_code: gtk::Label,
    copy: gtk::Button,
    address_row: gtk::Box,
    address: gtk::Entry,
    address_go: gtk::Button,
    note: gtk::Label,
    buttons: gtk::Box,
    cancel: gtk::Button,
    again_button: gtk::Button,
    device: gtk::Button,
    state: RefCell<SignInCard>,
    running: RefCell<Option<std::sync::Arc<tokio::sync::Mutex<SignIn>>>>,
    inputs: RefCell<Vec<gtk::Widget>>,
    msg: RefCell<Option<(Accounts, bool, &'static str)>>,
    pub again: RefCell<Option<Box<dyn Fn()>>>,
    relay: RefCell<Option<client_core::codex_relay::Relay>>,
}

impl SignInView {
    fn new(
        page: &Rc<Page>,
        host: &HostChoice,
        dialog: &adw::AlertDialog,
        submit: &gtk::Button,
    ) -> Rc<Self> {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .visible(false)
            .css_classes(["perm-card"])
            .build();
        let label = |visible: bool| {
            gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .selectable(true)
                .visible(visible)
                .build()
        };
        let title = label(true);
        let body = label(false);
        let code = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(say("sign_in.code_hint", &[]))
            .build();
        let go = gtk::Button::builder()
            .label(say("common.continue", &[]))
            .sensitive(false)
            .css_classes(["suggested-action"])
            .build();
        let code_row = gtk::Box::builder().spacing(6).visible(false).build();
        code_row.append(&code);
        code_row.append(&go);
        let device_code = gtk::Label::builder()
            .xalign(0.0)
            .selectable(true)
            .hexpand(true)
            .css_classes(["device-code"])
            .build();
        let copy = gtk::Button::builder()
            .label(say("common.copy", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["suggested-action"])
            .build();
        let device_row = gtk::Box::builder().spacing(12).visible(false).build();
        device_row.append(&device_code);
        device_row.append(&copy);
        let address = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(say("subscriptions.address_hint", &[]))
            .build();
        let address_go = gtk::Button::builder()
            .label(say("common.continue", &[]))
            .sensitive(false)
            .css_classes(["suggested-action"])
            .build();
        let address_row = gtk::Box::builder().spacing(6).visible(false).build();
        address_row.append(&address);
        address_row.append(&address_go);
        let note = label(false);
        let cancel = gtk::Button::builder()
            .label(say("common.cancel", &[]))
            .build();
        let again_button = gtk::Button::builder()
            .label(say("common.try_again", &[]))
            .visible(false)
            .css_classes(["suggested-action"])
            .build();
        let device = gtk::Button::builder()
            .label(say("subscriptions.device_instead", &[]))
            .visible(false)
            .build();
        let buttons = gtk::Box::builder()
            .spacing(6)
            .halign(gtk::Align::Start)
            .build();
        buttons.append(&again_button);
        buttons.append(&device);
        buttons.append(&cancel);
        for w in [
            title.upcast_ref::<gtk::Widget>(),
            body.upcast_ref(),
            code_row.upcast_ref(),
            device_row.upcast_ref(),
            address_row.upcast_ref(),
            note.upcast_ref(),
            buttons.upcast_ref(),
        ] {
            root.append(w);
        }
        let view = Rc::new(Self {
            root,
            page: Rc::downgrade(page),
            host: host.clone(),
            dialog: dialog.downgrade(),
            submit: submit.clone(),
            title,
            body,
            code_row,
            code,
            go,
            device_row,
            device_code,
            copy,
            address_row,
            address,
            address_go,
            note,
            buttons,
            cancel,
            again_button,
            device,
            state: RefCell::default(),
            running: RefCell::default(),
            inputs: RefCell::default(),
            msg: RefCell::default(),
            again: RefCell::default(),
            relay: RefCell::default(),
        });
        {
            let go = view.go.clone();
            view.code
                .connect_changed(move |e| go.set_sensitive(!e.text().trim().is_empty()));
        }
        {
            let go = view.address_go.clone();
            view.address
                .connect_changed(move |e| go.set_sensitive(!e.text().trim().is_empty()));
        }
        let weak = Rc::downgrade(&view);
        let paste = move || {
            if let Some(view) = weak.upgrade() {
                view.paste_code();
            }
        };
        let p = paste.clone();
        view.go.connect_clicked(move |_| p());
        view.code.connect_activate(move |_| paste());
        let weak = Rc::downgrade(&view);
        let send_address = move || {
            if let Some(view) = weak.upgrade() {
                view.paste_address();
            }
        };
        let s = send_address.clone();
        view.address_go.connect_clicked(move |_| s());
        view.address.connect_activate(move |_| send_address());
        let weak = Rc::downgrade(&view);
        view.cancel.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.cancelled();
            }
        });
        let weak = Rc::downgrade(&view);
        view.again_button.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade()
                && let Some(again) = view.again.borrow().as_ref()
            {
                again();
            }
        });
        let weak = Rc::downgrade(&view);
        view.device.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade()
                && let Some((msg, codex, signing)) = view.msg.borrow().clone()
            {
                let msg = subs::as_device(msg);
                let inputs = view.inputs.borrow().clone();
                view.start(msg, codex, signing, inputs);
            }
        });
        let weak = Rc::downgrade(&view);
        view.copy.connect_clicked(move |button| {
            if let Some(view) = weak.upgrade() {
                button.clipboard().set_text(&view.device_code.text());
                button.set_label(&say("subscriptions.code_copied", &[]));
            }
        });
        view
    }

    fn start(
        self: &Rc<Self>,
        msg: Accounts,
        codex: bool,
        signing: &'static str,
        inputs: Vec<gtk::Widget>,
    ) {
        self.stop();
        let device = msg.method == Some(AccountsMethod::Device);
        *self.msg.borrow_mut() = Some((msg.clone(), codex, signing));
        self.submit.set_visible(false);
        for w in &inputs {
            w.set_sensitive(false);
        }
        *self.inputs.borrow_mut() = inputs;
        self.root.set_visible(true);
        self.code.set_text("");
        self.address.set_text("");
        *self.state.borrow_mut() = if codex {
            SignInCard::codex(self.host.local(), device)
        } else {
            SignInCard::code(signing)
        };
        self.draw();
        let Some(page) = self.page.upgrade() else {
            return;
        };
        let Some(shell) = page.shell() else { return };
        let Some(address) = shell.network.read(|app| {
            app.hosts
                .remotes
                .get(&self.host.remote)
                .map(|r| r.address.clone())
        }) else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let started = tokio::spawn(SignIn::start(address, msg, tx)).await;
            let Some(view) = weak.upgrade() else { return };
            match started {
                Ok(Ok(sign_in)) => {
                    *view.running.borrow_mut() =
                        Some(std::sync::Arc::new(tokio::sync::Mutex::new(sign_in)))
                }
                Ok(Err(error)) => {
                    view.ended(Err(&error));
                    return;
                }
                Err(error) => {
                    let msg = error.to_string();
                    view.ended(Err(&msg));
                    return;
                }
            }
            drop(view);
            while let Some(event) = rx.recv().await {
                let Some(view) = weak.upgrade() else { return };
                match event {
                    SignInEvent::Line(line) => view.state.borrow_mut().heard(&line),
                    SignInEvent::Login(login) => view.state.borrow_mut().login(&login),
                    SignInEvent::Page(m) => {
                        if view.state.borrow_mut().pasted(&m) {
                            view.address.set_text("");
                        }
                        if let Some(relay) = view.relay.borrow().as_ref() {
                            relay.answer(&m);
                        }
                    }
                    SignInEvent::End(reply) => {
                        view.ended(reply.as_ref().map_err(String::as_str));
                        return;
                    }
                }
                view.draw();
            }
        });
    }

    fn ended(self: &Rc<Self>, reply: Result<&AccountsReply, &str>) {
        *self.running.borrow_mut() = None;
        if let Some(page) = self.page.upgrade() {
            page.took(&self.host, reply);
        }
        let close = self.state.borrow_mut().ended(reply);
        if close {
            if let Some(dialog) = self.dialog.upgrade() {
                dialog.close();
            }
            return;
        }
        if !self.state.borrow().done {
            for w in self.inputs.borrow().iter() {
                w.set_sensitive(true);
            }
        }
        self.draw();
    }

    fn draw(self: &Rc<Self>) {
        let state = self.state.borrow().clone();
        self.title.set_markup(&format!(
            "<b>{}</b>",
            glib::markup_escape_text(&state.title)
        ));
        match &state.body {
            Some((before, link, after)) => {
                let link = link
                    .as_ref()
                    .map(|(label, url)| {
                        format!(
                            "<a href=\"{}\">{}</a>",
                            glib::markup_escape_text(url),
                            glib::markup_escape_text(label)
                        )
                    })
                    .unwrap_or_default();
                let text = format!(
                    "{}{link}{}",
                    glib::markup_escape_text(before),
                    glib::markup_escape_text(after)
                );
                let text = if state.dim && !text.is_empty() {
                    format!("<span alpha='60%'>{text}</span>")
                } else {
                    text
                };
                self.body.set_markup(&text);
                self.body.set_visible(
                    !before.is_empty()
                        || !after.is_empty()
                        || state.body.as_ref().is_some_and(|b| b.1.is_some()),
                );
            }
            None => self.body.set_visible(false),
        }
        self.code_row.set_visible(state.code_box);
        if state.code_box {
            self.code.grab_focus();
        }
        self.device_row.set_visible(state.device_code.is_some());
        self.device_code
            .set_text(state.device_code.as_deref().unwrap_or_default());
        self.address_row.set_visible(state.address_box);
        match &state.note {
            Some(note) => {
                self.note.set_markup(&format!(
                    "<span alpha='60%'>{}</span>",
                    glib::markup_escape_text(note)
                ));
                self.note.set_visible(true);
            }
            None => self.note.set_visible(false),
        }
        self.cancel.set_visible(state.cancel);
        self.again_button.set_visible(state.again);
        self.device.set_visible(state.codex && state.device);
        // (Cancel beside Continue while there's a code to paste, else on its own line: BaudeInternal#390)
        let home: gtk::Box = if state.code_box {
            self.code_row.clone()
        } else {
            self.buttons.clone()
        };
        if self.cancel.parent().as_ref() != Some(home.upcast_ref()) {
            if let Some(parent) = self.cancel.parent().and_downcast::<gtk::Box>() {
                parent.remove(&self.cancel);
            }
            home.append(&self.cancel);
        }
        if let Some(url) = self.state.borrow_mut().open.take()
            && let Some(page) = self.page.upgrade()
            && let Some(shell) = page.shell()
        {
            gtk::UriLauncher::new(&url).launch(
                Some(&shell.window),
                gtk::gio::Cancellable::NONE,
                |_| {},
            );
        }
        match state.relay_port {
            Some(port) if self.relay.borrow().is_none() => {
                let weak = Rc::downgrade(self);
                let (tx, mut rx) =
                    tokio::sync::mpsc::unbounded_channel::<client_core::codex_relay::Asked>();
                match client_core::codex_relay::Relay::start(port, tx) {
                    Some(relay) => *self.relay.borrow_mut() = Some(relay),
                    None => {
                        self.state.borrow_mut().note = Some(say("subscriptions.relay_busy", &[]));
                    }
                }
                glib::spawn_future_local(async move {
                    while let Some((path, waiter)) = rx.recv().await {
                        let Some(view) = weak.upgrade() else { return };
                        let Some(sign_in) = view.sign_in() else {
                            continue;
                        };
                        let cb =
                            tokio::spawn(async move { sign_in.lock().await.callback(&path).await })
                                .await
                                .ok()
                                .flatten();
                        match (cb, view.relay.borrow().as_ref()) {
                            (Some(cb), Some(relay)) => relay.wait(cb, waiter),
                            _ => {
                                let _ = waiter.send(Err(say(
                                    "host_status.connection_dropped",
                                    &[],
                                )));
                            }
                        }
                    }
                });
            }
            None => {
                self.relay.borrow_mut().take();
            }
            _ => {}
        }
    }

    fn sign_in(&self) -> Option<std::sync::Arc<tokio::sync::Mutex<SignIn>>> {
        self.running.borrow().clone()
    }

    fn paste_code(self: &Rc<Self>) {
        let code = self.code.text().trim().to_owned();
        let Some(sign_in) = self.sign_in() else {
            return;
        };
        if code.is_empty() {
            return;
        }
        self.code.set_text("");
        self.state.borrow_mut().code_sent();
        self.draw();
        glib::spawn_future_local(async move {
            let _ = tokio::spawn(async move { sign_in.lock().await.code(&code).await }).await;
        });
    }

    fn paste_address(self: &Rc<Self>) {
        let address = self.address.text().trim().to_owned();
        if address.is_empty() || self.state.borrow().checking {
            return;
        }
        self.state.borrow_mut().address_sent();
        self.address_go.set_sensitive(false);
        self.draw();
        self.callback(address);
    }

    fn callback(self: &Rc<Self>, url: String) {
        let Some(sign_in) = self.sign_in() else {
            return;
        };
        glib::spawn_future_local(async move {
            let _ = tokio::spawn(async move { sign_in.lock().await.callback(&url).await }).await;
        });
    }

    fn cancelled(&self) {
        self.stop();
        self.root.set_visible(false);
        self.submit.set_visible(true);
        for w in self.inputs.borrow().iter() {
            w.set_sensitive(true);
        }
    }

    /// A finished sign-in's card let go of, the dialog's own button back.
    fn dismiss(&self) {
        if self.running.borrow().is_none() && self.root.is_visible() {
            self.cancelled();
        }
    }

    fn stop(&self) {
        self.relay.borrow_mut().take();
        self.running.borrow_mut().take();
    }
}
