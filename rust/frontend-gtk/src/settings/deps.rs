//! Settings → Dependencies (depsview.Page): the Hosts filter, then each host's dependencies under what needs them,
//! as its deps op says them (under the host's name when more than one is shown); Deciders last, the first host's.
//! Asked again each time the page is shown.

use std::{cell::RefCell, rc::Rc, time::Instant};

use adw::prelude::*;
use client_core::{
    copy::say,
    deps_page::{self, DepEnd},
    host_filter::{HostChoice, HostsKey},
    wire::types::{Decider, Deciders as DecidersReq, DecidersReply, DecidersReplyWhat, Dep, DepsReply},
};
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

use super::{HostsFilter, tokio_call, wide_page};
use crate::app::Shell;

struct Page {
    shell: std::rc::Weak<Shell>,
    page: adw::PreferencesPage,
    filter: RefCell<Option<Rc<HostsFilter>>>,
    /// The groups drawn, made again each time an answer comes.
    groups: RefCell<Vec<(HostChoice, Vec<adw::PreferencesGroup>)>>,
    heads: RefCell<Vec<adw::PreferencesGroup>>,
    deciders: RefCell<Option<Deciders>>,
    asked: RefCell<Option<Instant>>,
}

pub fn page(shell: &Rc<Shell>, _dialog: &adw::PreferencesDialog) -> adw::PreferencesPage {
    let page = wide_page(&say("deps.title", &[]), "package-x-generic-symbolic");
    let top = adw::PreferencesGroup::new();
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.append(&gtk::Box::builder().hexpand(true).build());
    top.add(&bar);
    page.add(&top);
    let this = Rc::new(Page {
        shell: Rc::downgrade(shell),
        page: page.clone(),
        filter: RefCell::default(),
        groups: RefCell::default(),
        heads: RefCell::default(),
        deciders: RefCell::default(),
        asked: RefCell::default(),
    });
    let weak = Rc::downgrade(&this);
    let filter = HostsFilter::new(shell, HostsKey::Deps, move || {
        if let Some(page) = weak.upgrade() {
            page.show_hosts();
        }
    });
    bar.append(&filter.button);
    *this.filter.borrow_mut() = Some(filter);
    this.show_hosts();
    let weak = Rc::downgrade(&this);
    page.connect_map(move |_| {
        if let Some(page) = weak.upgrade() {
            page.look();
        }
    });
    unsafe {
        page.set_data("baude-deps", this);
    }
    page
}

impl Page {
    fn show_hosts(self: &Rc<Self>) {
        for group in self.heads.borrow_mut().drain(..) {
            self.page.remove(&group);
        }
        for (_, groups) in self.groups.borrow_mut().drain(..) {
            for group in groups {
                self.page.remove(&group);
            }
        }
        if let Some(deciders) = self.deciders.borrow_mut().take() {
            self.page.remove(&deciders.group);
        }
        let shown = self
            .filter
            .borrow()
            .as_ref()
            .map(|f| f.shown())
            .unwrap_or_default();
        for host in &shown {
            let head = adw::PreferencesGroup::builder()
                .title(glib::markup_escape_text(&host.name).as_str())
                .visible(shown.len() > 1)
                .build();
            self.page.add(&head);
            self.heads.borrow_mut().push(head);
            self.groups.borrow_mut().push((host.clone(), vec![]));
        }
        if let (Some(first), Some(shell)) = (shown.first(), self.shell.upgrade()) {
            let deciders = Deciders::new(&shell, first, &self.page);
            self.page.add(&deciders.group);
            *self.deciders.borrow_mut() = Some(deciders);
        }
        *self.asked.borrow_mut() = None;
        self.look();
    }

    /// What each host has, asked again: not if it was asked just now.
    fn look(self: &Rc<Self>) {
        if self
            .asked
            .borrow()
            .is_some_and(|at| at.elapsed().as_secs() < deps_page::ASKED_S)
        {
            return;
        }
        *self.asked.borrow_mut() = Some(Instant::now());
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let hosts: Vec<HostChoice> = self
            .groups
            .borrow()
            .iter()
            .map(|(h, _)| h.clone())
            .collect();
        for host in hosts {
            let client = shell.network.client(&host.remote);
            let weak = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                let mut reply = tokio_call::<_, DepsReply>(client, deps_page::deps_msg()).await;
                if host.local() && let Ok(reply) = &mut reply {
                    baude_voice::dependencies::append(reply);
                }
                if let Some(page) = weak.upgrade() {
                    page.took(&host, reply.as_ref().map_err(String::as_str));
                }
            });
        }
    }

    fn took(&self, host: &HostChoice, reply: Result<&DepsReply, &str>) {
        // (the groups go in order: everything after this host's taken out and put back after its new ones)
        let mut all = self.groups.borrow_mut();
        let Some(at) = all.iter().position(|(h, _)| h == host) else {
            return;
        };
        let mut made = vec![];
        match reply {
            Err(error) => {
                let group = adw::PreferencesGroup::new();
                group.add(
                    &adw::ActionRow::builder()
                        .title(glib::markup_escape_text(error).as_str())
                        .sensitive(false)
                        .build(),
                );
                made.push(group);
            }
            Ok(reply) => {
                for (title, deps) in deps_page::grouped(reply, host.local()) {
                    let group = adw::PreferencesGroup::builder()
                        .title(glib::markup_escape_text(&title).as_str())
                        .build();
                    for dep in &deps {
                        group.add(&dep_row(dep, None, &self.page));
                    }
                    made.push(group);
                }
            }
        }
        for group in all[at].1.drain(..) {
            self.page.remove(&group);
        }
        all[at].1 = made;
        // (re-placed in order: each host's head then its groups, then Deciders)
        let heads = self.heads.borrow();
        let deciders = self.deciders.borrow();
        for (i, (_, groups)) in all.iter().enumerate() {
            if let Some(head) = heads.get(i) {
                self.page.remove(head);
                self.page.add(head);
            }
            for group in groups {
                if group.parent().is_some() {
                    self.page.remove(group);
                }
                self.page.add(group);
            }
        }
        if let Some(d) = deciders.as_ref() {
            self.page.remove(&d.group);
            self.page.add(&d.group);
        }
    }
}

/// A dependency's row (depsview.row): its name (or title), then Installed / what's said, or its fix with Copy, or
/// its install page.
pub fn dep_row(
    dep: &Dep,
    title: Option<&str>,
    toaster: &impl IsA<gtk::Widget>,
) -> adw::ActionRow {
    let name = title.unwrap_or(dep.name.as_str());
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(name).as_str())
        .build();
    // (where it was found: selectable, to copy)
    if let Some(path) = deps_page::dep_path(dep) {
        row.set_subtitle(glib::markup_escape_text(&path).as_str());
        row.set_subtitle_selectable(true);
        row.add_css_class("dep-path");
    }
    match deps_page::dep_end(dep) {
        DepEnd::Said(text) => row.add_suffix(
            &gtk::Label::builder()
                .label(text.as_str())
                .css_classes(["dim-label"])
                .build(),
        ),
        DepEnd::Fix(fix) => {
            row.add_suffix(
                &gtk::Label::builder()
                    .label(fix.as_str())
                    .selectable(true)
                    .ellipsize(gtk::pango::EllipsizeMode::Start)
                    .css_classes(["mono"])
                    .build(),
            );
            let copy = gtk::Button::builder()
                .icon_name("edit-copy-symbolic")
                .tooltip_text(say("common.copy", &[]))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let (dep, toaster) = (dep.clone(), toaster.as_ref().downgrade());
            copy.connect_clicked(move |button| {
                button.clipboard().set_text(&fix);
                if let Some(toaster) = toaster.upgrade() {
                    crate::dialogs::toast(&toaster, &deps_page::copied(&dep));
                }
            });
            row.add_suffix(&copy);
        }
        DepEnd::Link(link) => row.add_suffix(
            &gtk::LinkButton::builder()
                .uri(link.as_str())
                .valign(gtk::Align::Center)
                .label(say("deps.install_page", &[]))
                .build(),
        ),
        DepEnd::Nothing => {}
    }
    row
}

/// Dependencies' Deciders group (decidersview.Group): the host's deciders, each with whether it answers, Test and
/// Remove; then Name, URL and Add Decider.
struct Deciders {
    group: adw::PreferencesGroup,
}

impl Deciders {
    fn new(shell: &Rc<Shell>, host: &HostChoice, page: &adw::PreferencesPage) -> Self {
        let group = adw::PreferencesGroup::builder()
            .title(say("deciders.title", &[]))
            .build();
        let name = adw::EntryRow::builder()
            .title(say("common.name", &[]))
            .build();
        let url = adw::EntryRow::builder()
            .title(say("deciders.url", &[]))
            .text(deps_page::DECIDER_URL)
            .build();
        let adding = adw::ButtonRow::builder()
            .title(say("deciders.add", &[]))
            .start_icon_name("list-add-symbolic")
            .build();
        group.add(&name);
        group.add(&url);
        group.add(&adding);
        let rows: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::default();
        let client = shell.network.client(&host.remote);
        let loaded = Rc::new(std::cell::Cell::new(false));
        let ask: Rc<dyn Fn(DecidersReq)> = {
            let (group, name, rows, page, loaded) = (
                group.downgrade(),
                name.downgrade(),
                Rc::clone(&rows),
                page.downgrade(),
                Rc::clone(&loaded),
            );
            let ask_ref: Rc<RefCell<Option<Rc<dyn Fn(DecidersReq)>>>> = Rc::default();
            let me = Rc::clone(&ask_ref);
            let f: Rc<dyn Fn(DecidersReq)> = Rc::new(move |msg: DecidersReq| {
                let (client, group, name, rows, page, loaded, me) = (
                    client.clone(),
                    group.clone(),
                    name.clone(),
                    Rc::clone(&rows),
                    page.clone(),
                    Rc::clone(&loaded),
                    Rc::clone(&me),
                );
                glib::spawn_future_local(async move {
                    let reply = tokio_call::<_, DecidersReply>(client, msg).await;
                    let (Some(group), Some(name)) = (group.upgrade(), name.upgrade()) else {
                        return;
                    };
                    if let Err(err) = &reply
                        && loaded.get()
                    {
                        if let Some(page) = page.upgrade() {
                            crate::dialogs::toast(&page, err);
                        }
                        return;
                    }
                    loaded.set(reply.is_ok());
                    for row in rows.borrow_mut().drain(..) {
                        group.remove(&row);
                    }
                    let mut made = vec![];
                    match &reply {
                        Err(err) => {
                            made.push(
                                adw::ActionRow::builder()
                                    .title(glib::markup_escape_text(err).as_str())
                                    .sensitive(false)
                                    .build(),
                            );
                        }
                        Ok(reply) => {
                            if let Some(error) = reply.error.as_deref() {
                                if let Some(page) = page.upgrade() {
                                    crate::dialogs::toast(&page, error);
                                }
                            } else if reply.what == Some(DecidersReplyWhat::Add) {
                                name.set_text("");
                            }
                            let ask = me.borrow().clone();
                            for d in deps_page::deciders(reply) {
                                made.push(decider_row(&d, ask.clone()));
                            }
                        }
                    }
                    // (put in over Name, which with URL stays where it is)
                    let parent = name.parent().and_downcast::<gtk::ListBox>();
                    for (i, row) in made.iter().enumerate() {
                        match &parent {
                            Some(list) => list.insert(row, i as i32),
                            None => group.add(row),
                        }
                    }
                    *rows.borrow_mut() = made;
                });
            });
            *ask_ref.borrow_mut() = Some(Rc::clone(&f));
            f
        };
        {
            let (ask, name, url, url2) = (Rc::clone(&ask), name.clone(), url.clone(), url.clone());
            let add = move || {
                ask(deps_page::decider_add(
                    name.text().trim(),
                    url2.text().trim(),
                ))
            };
            let add = Rc::new(add);
            let a = Rc::clone(&add);
            adding.connect_activated(move |_| a());
            url.connect_entry_activated(move |_| add());
        }
        ask(deps_page::deciders_msg());
        Self { group }
    }
}

fn decider_row(d: &Decider, ask: Option<Rc<dyn Fn(DecidersReq)>>) -> adw::ActionRow {
    let id = d.id.clone();
    let row = adw::ActionRow::builder()
        .title(
            glib::markup_escape_text(d.name.as_deref().unwrap_or(&id)).as_str(),
        )
        .build();
    let status = gtk::Label::builder()
        .label(deps_page::decider_status(d))
        .css_classes(["dim-label"])
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .max_width_chars(48)
        .build();
    if let Some(model) = d.model.as_ref().and_then(Option::as_deref) {
        status.set_tooltip_text(Some(model));
    }
    row.add_suffix(&status);
    for (icon, tip, msg) in [
        (
            "view-refresh-symbolic",
            say("deciders.test", &[]),
            deps_page::decider_test(&id),
        ),
        (
            "user-trash-symbolic",
            say("common.remove", &[]),
            deps_page::decider_remove(&id),
        ),
    ] {
        let button = gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(tip)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let ask = ask.clone();
        button.connect_clicked(move |_| {
            if let Some(ask) = &ask {
                ask(msg.clone());
            }
        });
        row.add_suffix(&button);
    }
    row
}
