//! Settings → Access (accessview.Page) and a chat's Access… (accessview.chat_dialog), from client-core's
//! access_rules: the Hosts filter, then for each host a row per capability, each rule an email-To field (members as
//! pills with ×, Everybody an accent pill, none Nobody), changed as it's picked; its Host Groups under them.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use client_core::{
    access_rules::{self as ar, State},
    copy::say,
    host_filter::{HostChoice, HostsKey},
    wire::types::{AccessReply, AccessRule, AccessSet, AccessSetReply},
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use super::{HostsFilter, tokio_call, wide_page};
use crate::app::Shell;

/// Where a field's changes go: send(rule name, rule) → the host's answer.
type Send = Rc<dyn Fn(String, Option<AccessRule>, Box<dyn FnOnce(Result<State, String>)>)>;

/// One rule's field, as an email's To.
struct Field {
    root: gtk::Box,
    pills: adw::WrapBox,
    text: gtk::Text,
    pop: gtk::Popover,
    list: gtk::ListBox,
    rule: String,
    chat: bool,
    keys: RefCell<Vec<String>>,
    members: RefCell<Vec<(String, String)>>,
    editable: std::cell::Cell<bool>,
    sent: std::cell::Cell<u32>,
    open: std::cell::Cell<bool>,
    last: RefCell<Option<State>>,
    send: Send,
    done: RefCell<Option<Rc<dyn Fn(Result<State, String>)>>>,
}

impl Field {
    fn new(rule: &str, chat: bool, send: Send) -> Rc<Self> {
        let root = gtk::Box::builder()
            .css_classes(["access-field"])
            .hexpand(true)
            .valign(gtk::Align::Center)
            .sensitive(false)
            .build();
        let pills = adw::WrapBox::builder()
            .child_spacing(4)
            .line_spacing(4)
            .hexpand(true)
            .build();
        let text = gtk::Text::builder()
            .hexpand(true)
            .width_chars(4)
            .valign(gtk::Align::Center)
            .build();
        root.append(&pills);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .activate_on_single_click(true)
            .can_focus(false)
            .css_classes(["access-list"])
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(320)
            .build();
        let pop = gtk::Popover::builder()
            .autohide(false)
            .has_arrow(false)
            .can_focus(false)
            .position(gtk::PositionType::Bottom)
            .halign(gtk::Align::Start)
            .css_classes(["access-pop"])
            .child(&scroller)
            .build();
        pop.set_parent(&root);
        let field = Rc::new(Self {
            root,
            pills,
            text,
            pop,
            list,
            rule: rule.to_owned(),
            chat,
            keys: RefCell::default(),
            members: RefCell::default(),
            editable: std::cell::Cell::new(false),
            sent: std::cell::Cell::new(0),
            open: std::cell::Cell::new(false),
            last: RefCell::default(),
            send,
            done: RefCell::default(),
        });
        let weak = Rc::downgrade(&field);
        field.text.connect_changed(move |_| {
            if let Some(f) = weak.upgrade() {
                f.listing();
            }
        });
        let keys = gtk::EventControllerKey::builder()
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let weak = Rc::downgrade(&field);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(f) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            f.key(key)
        });
        field.text.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(&field);
        focus.connect_enter(move |_| {
            if let Some(f) = weak.upgrade() {
                f.listing();
            }
        });
        let weak = Rc::downgrade(&field);
        focus.connect_leave(move |_| {
            if let Some(f) = weak.upgrade()
                && !f.text.has_focus()
            {
                f.pop.popdown();
                f.open.set(false);
                f.drawn();
            }
        });
        field.root.add_controller(focus);
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(&field);
        click.connect_released(move |_, _, _, _| {
            if let Some(f) = weak.upgrade()
                && f.editable.get()
            {
                f.text.grab_focus();
            }
        });
        field.root.add_controller(click);
        let weak = Rc::downgrade(&field);
        field.list.connect_row_activated(move |_, row| {
            if let Some(f) = weak.upgrade() {
                let key = row.widget_name().to_string();
                if !key.is_empty() {
                    f.add(&key);
                }
            }
        });
        field
    }

    /// As the host has it; while a change of its own is on its way, what it shows stays as changed.
    fn show(self: &Rc<Self>, state: &State) {
        *self.last.borrow_mut() = Some(state.clone());
        *self.members.borrow_mut() = state.members.clone();
        self.editable.set(state.editable);
        if self.sent.get() == 0 {
            *self.keys.borrow_mut() = state.keys(&self.rule, self.chat);
            self.drawn();
        }
        self.root.set_sensitive(state.editable);
    }

    fn again(self: &Rc<Self>) {
        self.sent.set(0);
        if let Some(state) = self.last.borrow().clone() {
            self.show(&state);
        }
    }

    fn drawn(self: &Rc<Self>) {
        while let Some(child) = self.pills.first_child() {
            self.pills.remove(&child);
        }
        let keys = self.keys.borrow().clone();
        let members = self.members.borrow().clone();
        // (closed: the pills that fit on one line, then "<n> more"; open: every pill, wrapped)
        let room = self.root.width().max(0);
        let mut used = 0;
        let mut shown = 0;
        for key in &keys {
            let pill = self.pill(key, &ar::pill_name(key, &members));
            let (_, natural, _, _) = pill.measure(gtk::Orientation::Horizontal, -1);
            if !self.open.get() && room > 0 && shown > 0 && used + natural + 120 > room {
                break;
            }
            used += natural + 4;
            shown += 1;
            self.pills.append(&pill);
        }
        if shown < keys.len() {
            let more = gtk::Button::builder()
                .child(&gtk::Label::new(Some(&ar::n_more(keys.len() - shown))))
                .css_classes(["access-more"])
                .can_focus(false)
                .valign(gtk::Align::Center)
                .build();
            let weak = Rc::downgrade(self);
            more.connect_clicked(move |_| {
                if let Some(f) = weak.upgrade() {
                    f.open.set(true);
                    f.drawn();
                    f.text.grab_focus();
                }
            });
            self.pills.append(&more);
        }
        let nobody = say("access.nobody", &[]);
        self.text
            .set_placeholder_text(if keys.is_empty() { Some(&nobody) } else { None });
        self.text
            .set_visible(self.editable.get() || keys.is_empty());
        if self.text.parent().is_some() {
            self.text.unparent();
        }
        self.pills.append(&self.text);
        if self.pop.is_visible() {
            self.listing();
        }
    }

    fn pill(self: &Rc<Self>, key: &str, name: &str) -> gtk::Box {
        let pill = gtk::Box::builder()
            .spacing(4)
            .css_classes(["access-pill"])
            .valign(gtk::Align::Center)
            .build();
        if key == ar::EVERYBODY || key == ar::SAME {
            pill.add_css_class("access-all");
            pill.append(&gtk::Image::from_icon_name(if key == ar::EVERYBODY {
                "system-users-symbolic"
            } else {
                "network-server-symbolic"
            }));
        } else {
            pill.append(
                &adw::Avatar::builder()
                    .size(18)
                    .text(name)
                    .show_initials(true)
                    .build(),
            );
        }
        pill.append(
            &gtk::Label::builder()
                .label(name)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .max_width_chars(24)
                .build(),
        );
        if !self.editable.get() {
            pill.add_css_class("fixed");
        }
        if self.editable.get() {
            let x = gtk::Button::builder()
                .icon_name("window-close-symbolic")
                .css_classes(["flat", "circular"])
                .can_focus(false)
                .valign(gtk::Align::Center)
                .tooltip_text(say("common.remove", &[]))
                .build();
            let (weak, key) = (Rc::downgrade(self), key.to_owned());
            x.connect_clicked(move |_| {
                if let Some(f) = weak.upgrade() {
                    let keys = ar::remove(&f.keys.borrow(), &key);
                    f.changed(keys);
                }
            });
            pill.append(&x);
        }
        pill
    }

    fn listing(self: &Rc<Self>) {
        if !self.editable.get() || !self.text.has_focus() {
            return;
        }
        while let Some(row) = self.list.row_at_index(0) {
            self.list.remove(&row);
        }
        let members = self.members.borrow().clone();
        let typed = self.text.text().to_string();
        let found = ar::offered(&self.keys.borrow(), &members, self.chat, &typed);
        for (key, name) in &found {
            let line = gtk::Box::builder()
                .spacing(8)
                .margin_start(4)
                .margin_end(8)
                .margin_top(3)
                .margin_bottom(3)
                .build();
            if key == ar::EVERYBODY || key == ar::SAME {
                line.append(
                    &gtk::Image::builder()
                        .icon_name(if key == ar::EVERYBODY {
                            "system-users-symbolic"
                        } else {
                            "network-server-symbolic"
                        })
                        .pixel_size(16)
                        .width_request(24)
                        .height_request(24)
                        .build(),
                );
            } else {
                line.append(
                    &adw::Avatar::builder()
                        .size(24)
                        .text(name.as_str())
                        .show_initials(true)
                        .build(),
                );
            }
            line.append(
                &gtk::Label::builder()
                    .label(name.as_str())
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build(),
            );
            let row = gtk::ListBoxRow::builder()
                .child(&line)
                .can_focus(false)
                .name(key.as_str())
                .build();
            self.list.append(&row);
        }
        if found.is_empty() && members.is_empty() && typed.is_empty() {
            let none = gtk::ListBoxRow::builder()
                .child(
                    &gtk::Label::builder()
                        .label(say("access.no_members", &[]))
                        .xalign(0.0)
                        .margin_start(8)
                        .margin_end(8)
                        .margin_top(4)
                        .margin_bottom(4)
                        .css_classes(["dim-label"])
                        .build(),
                )
                .activatable(false)
                .selectable(false)
                .build();
            self.list.append(&none);
        }
        let first = (!found.is_empty() && !typed.trim().is_empty())
            .then(|| self.list.row_at_index(0))
            .flatten();
        self.list.select_row(first.as_ref());
        if let Some(child) = self.pop.child() {
            child.set_size_request(self.root.width().clamp(240, 360), -1);
        }
        if !found.is_empty() || members.is_empty() {
            self.pop.popup();
        } else {
            self.pop.popdown();
        }
    }

    fn key(self: &Rc<Self>, key: gdk::Key) -> glib::Propagation {
        let up = key == gdk::Key::Up;
        if (up || key == gdk::Key::Down) && self.pop.is_visible() {
            let at = self.list.selected_row().map_or(-1, |r| r.index()) + if up { -1 } else { 1 };
            if let Some(to) = self.list.row_at_index(at.max(0))
                && !to.widget_name().is_empty()
            {
                self.list.select_row(Some(&to));
            }
            return glib::Propagation::Stop;
        }
        if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab)
            && self.pop.is_visible()
        {
            if let Some(row) = self.list.selected_row()
                && !row.widget_name().is_empty()
            {
                self.add(&row.widget_name());
                return glib::Propagation::Stop;
            }
            return if key == gdk::Key::Tab {
                glib::Propagation::Proceed
            } else {
                glib::Propagation::Stop
            };
        }
        if key == gdk::Key::Escape && self.pop.is_visible() {
            self.pop.popdown();
            return glib::Propagation::Stop;
        }
        if key == gdk::Key::BackSpace && self.text.text().is_empty() {
            let last = self.keys.borrow().last().cloned();
            if let Some(last) = last {
                let keys = ar::remove(&self.keys.borrow(), &last);
                self.changed(keys);
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    }

    fn add(self: &Rc<Self>, key: &str) {
        self.text.set_text("");
        let keys = ar::add(&self.keys.borrow(), key);
        self.changed(keys);
    }

    fn changed(self: &Rc<Self>, keys: Vec<String>) {
        let rule = ar::rule_of(&keys);
        *self.keys.borrow_mut() = keys;
        self.drawn();
        self.sent.set(self.sent.get() + 1);
        let weak = Rc::downgrade(self);
        (self.send)(
            self.rule.clone(),
            rule,
            Box::new(move |reply| {
                if let Some(f) = weak.upgrade() {
                    f.sent.set(f.sent.get().saturating_sub(1));
                    if let Some(done) = f.done.borrow().clone() {
                        done(reply);
                    }
                }
            }),
        );
    }
}

/// A capability's row: its name, then its fields (split: Read and Write lines); a chat's, the name over them.
pub struct RuleRow {
    pub row: adw::PreferencesRow,
    fields: Vec<Rc<Field>>,
    cap: String,
}

impl RuleRow {
    fn new(
        cap: &str,
        send: Send,
        chat: bool,
        columns: Option<&(gtk::SizeGroup, gtk::SizeGroup)>,
    ) -> Rc<Self> {
        let named = ar::named(cap);
        let row = adw::PreferencesRow::builder()
            .title(named.as_str())
            .activatable(false)
            .build();
        let body = gtk::Box::builder()
            .spacing(12)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(12)
            .margin_end(8)
            .orientation(if chat {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            })
            .build();
        let heading = gtk::Label::builder()
            .label(glib::markup_escape_text(&named).as_str())
            .use_markup(true)
            .xalign(0.0)
            .valign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .margin_top(if chat { 0 } else { 8 })
            .width_chars(named.chars().count().min(24) as i32)
            .build();
        body.append(&heading);
        let lines = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .hexpand(true)
            .build();
        let split = ar::split(cap);
        let mut fields = vec![];
        for rule in ar::rules_of(cap) {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let side = gtk::Label::builder()
                .label(ar::side(&rule))
                .xalign(0.0)
                .css_classes(["dim-label"])
                .build();
            if split || columns.is_some() {
                line.append(&side);
            }
            if let Some((_, sides)) = columns {
                sides.add_widget(&side);
            }
            let field = Field::new(&rule, chat, Rc::clone(&send));
            line.append(&field.root);
            lines.append(&line);
            fields.push(field);
        }
        body.append(&lines);
        if let Some((names, _)) = columns {
            names.add_widget(&heading);
        }
        row.set_child(Some(&body));
        let this = Rc::new(Self {
            row,
            fields,
            cap: cap.to_owned(),
        });
        for f in &this.fields {
            let weak = Rc::downgrade(&this);
            *f.done.borrow_mut() = Some(Rc::new(move |reply| {
                if let Some(r) = weak.upgrade() {
                    r.answered(reply);
                }
            }));
        }
        this
    }

    /// The host's answer to access or access_set: each rule as it has it (all of a capability's or the row hidden);
    /// an error said in a toast, the fields as they were.
    fn answered(&self, reply: Result<State, String>) {
        match reply {
            Err(why) => {
                crate::dialogs::toast(&self.row, &ar::failed(&why));
                for f in &self.fields {
                    f.again();
                }
            }
            Ok(state) => self.show(&state),
        }
    }

    fn show(&self, state: &State) {
        let has = state.has(&self.cap);
        self.row.set_visible(has);
        if has {
            for f in &self.fields {
                f.show(state);
            }
        }
    }
}

struct Page {
    shell: std::rc::Weak<Shell>,
    page: adw::PreferencesPage,
    filter: RefCell<Option<Rc<HostsFilter>>>,
    sections: RefCell<Vec<Rc<HostAccess>>>,
}

pub fn page(shell: &Rc<Shell>, _dialog: &adw::PreferencesDialog) -> adw::PreferencesPage {
    let page = wide_page(&say("access.title", &[]), "dialog-password-symbolic");
    let top = adw::PreferencesGroup::new();
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.append(&gtk::Box::builder().hexpand(true).build());
    top.add(&bar);
    page.add(&top);
    let this = Rc::new(Page {
        shell: Rc::downgrade(shell),
        page: page.clone(),
        filter: RefCell::default(),
        sections: RefCell::default(),
    });
    let weak = Rc::downgrade(&this);
    let filter = HostsFilter::new(shell, HostsKey::Access, move || {
        if let Some(page) = weak.upgrade() {
            page.show_hosts();
        }
    });
    bar.append(&filter.button);
    *this.filter.borrow_mut() = Some(filter);
    this.show_hosts();
    unsafe {
        page.set_data("baude-access", this);
    }
    page
}

impl Page {
    fn show_hosts(self: &Rc<Self>) {
        for s in self.sections.borrow_mut().drain(..) {
            for g in [&s.head, &s.group, &s.groups_group] {
                self.page.remove(g);
            }
        }
        let shown = self
            .filter
            .borrow()
            .as_ref()
            .map(|f| f.shown())
            .unwrap_or_default();
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let many = shown.len() > 1;
        for host in shown {
            let section = HostAccess::new(&shell, &self.page, host, many);
            self.sections.borrow_mut().push(section);
        }
    }
}

/// One host's capability rows and Host Groups.
struct HostAccess {
    shell: std::rc::Weak<Shell>,
    host: HostChoice,
    head: adw::PreferencesGroup,
    group: adw::PreferencesGroup,
    groups_group: adw::PreferencesGroup,
    rows: Vec<Rc<RuleRow>>,
    group_rows: RefCell<Vec<gtk::Widget>>,
    state: RefCell<Option<State>>,
    error: RefCell<Option<adw::ActionRow>>,
}

impl HostAccess {
    fn new(
        shell: &Rc<Shell>,
        page: &adw::PreferencesPage,
        host: HostChoice,
        named: bool,
    ) -> Rc<Self> {
        let head = adw::PreferencesGroup::builder()
            .title(glib::markup_escape_text(&host.name).as_str())
            .visible(named)
            .build();
        page.add(&head);
        let group = adw::PreferencesGroup::new();
        let columns = (
            gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
        );
        let client = shell.network.client(&host.remote);
        let send: Send = Rc::new(move |rule, value, done| {
            let client = client.clone();
            glib::spawn_future_local(async move {
                let res = tokio_call::<_, AccessSetReply>(client, ar::set_msg(&rule, value))
                    .await
                    .map(|r| ar::state_from_set(&r));
                done(res);
            });
        });
        let rows: Vec<Rc<RuleRow>> = ar::capabilities()
            .into_iter()
            .map(|cap| RuleRow::new(cap, Rc::clone(&send), false, Some(&columns)))
            .collect();
        for r in &rows {
            group.add(&r.row);
        }
        page.add(&group);
        let groups_group = adw::PreferencesGroup::builder()
            .title(say("access.groups", &[]))
            .build();
        page.add(&groups_group);
        let this = Rc::new(Self {
            shell: Rc::downgrade(shell),
            host,
            head,
            group,
            groups_group,
            rows,
            group_rows: RefCell::default(),
            state: RefCell::default(),
            error: RefCell::default(),
        });
        this.load();
        this
    }

    fn load(self: &Rc<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let client = shell.network.client(&self.host.remote);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let res = tokio_call::<_, AccessReply>(client, ar::access_msg())
                .await
                .map(|r| ar::state_from_access(&r));
            if let Some(s) = weak.upgrade() {
                s.took(res);
            }
        });
    }

    fn ask_set(self: &Rc<Self>, msg: AccessSet) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let client = shell.network.client(&self.host.remote);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let res = tokio_call::<_, AccessSetReply>(client, msg)
                .await
                .map(|r| ar::state_from_set(&r));
            if let Some(s) = weak.upgrade() {
                s.took(res);
            }
        });
    }

    fn took(self: &Rc<Self>, reply: Result<State, String>) {
        if self.group.parent().is_none() {
            return;
        }
        match reply {
            Err(why) => {
                if self.state.borrow().is_some() {
                    crate::dialogs::toast(&self.group, &ar::failed(&why));
                    return;
                }
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&why).as_str())
                    .sensitive(false)
                    .build();
                self.group.add(&row);
                *self.error.borrow_mut() = Some(row);
            }
            Ok(state) => {
                for r in &self.rows {
                    r.show(&state);
                }
                self.show_groups(&state);
                *self.state.borrow_mut() = Some(state);
            }
        }
    }

    fn show_groups(self: &Rc<Self>, state: &State) {
        for r in self.group_rows.borrow_mut().drain(..) {
            self.groups_group.remove(&r);
        }
        let mut made: Vec<gtk::Widget> = vec![];
        for name in state.groups.keys() {
            let r = adw::ActionRow::builder()
                .title(glib::markup_escape_text(name).as_str())
                .activatable(state.editable)
                .subtitle(glib::markup_escape_text(&state.group_line(name)).as_str())
                .build();
            if state.editable {
                r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                let (weak, name) = (Rc::downgrade(self), name.clone());
                r.connect_activated(move |_| {
                    if let Some(s) = weak.upgrade() {
                        s.edit_group(Some(&name));
                    }
                });
            }
            made.push(r.upcast());
        }
        if state.editable {
            let add = adw::ButtonRow::builder()
                .title(say("access.new_group", &[]))
                .end_icon_name("list-add-symbolic")
                .build();
            let weak = Rc::downgrade(self);
            add.connect_activated(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.edit_group(None);
                }
            });
            made.push(add.upcast());
        }
        for r in &made {
            self.groups_group.add(r);
        }
        *self.group_rows.borrow_mut() = made;
    }

    fn edit_group(self: &Rc<Self>, name: Option<&str>) {
        let Some(state) = self.state.borrow().clone() else {
            return;
        };
        let entry = adw::EntryRow::builder()
            .title(say("access.group_name", &[]))
            .text(name.unwrap_or_default())
            .build();
        let rows = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        rows.append(&entry);
        let current: Vec<String> = name
            .and_then(|n| state.groups.get(n))
            .cloned()
            .unwrap_or_default();
        let mut checks = vec![];
        for (id, host) in &state.hosts {
            let check = gtk::CheckButton::builder()
                .active(current.contains(id))
                .valign(gtk::Align::Center)
                .build();
            let r = adw::ActionRow::builder()
                .title(glib::markup_escape_text(host).as_str())
                .activatable_widget(&check)
                .build();
            r.add_prefix(&check);
            rows.append(&r);
            checks.push((id.clone(), check));
        }
        let dialog = adw::AlertDialog::builder()
            .heading(say("access.groups", &[]))
            .extra_child(&rows)
            .close_response("cancel")
            .default_response("save")
            .build();
        dialog.add_response("cancel", &say("common.cancel", &[]));
        if name.is_some() {
            dialog.add_response("remove", &say("common.remove", &[]));
            dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        }
        dialog.add_response("save", &say("common.save", &[]));
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        let (weak, old) = (Rc::downgrade(self), name.map(str::to_owned));
        dialog.connect_response(None, move |_, response| {
            if response != "save" && response != "remove" {
                return;
            }
            let Some(s) = weak.upgrade() else { return };
            let picked: Vec<String> = checks
                .iter()
                .filter(|(_, c)| c.is_active())
                .map(|(id, _)| id.clone())
                .collect();
            let text = entry.text().trim().to_owned();
            let save = (response == "save").then(|| (text.as_str(), picked));
            let groups = ar::edited_groups(&state.groups, old.as_deref(), save);
            s.ask_set(ar::groups_msg(groups));
        });
        if let Some(shell) = self.shell.upgrade() {
            dialog.present(Some(&shell.window));
        }
    }
}

/// A chat's Access…: its own rules for managing it, read and write (Same as Host first), on its host, changed as
/// they're picked; Close.
pub fn chat_dialog(shell: &Rc<Shell>, host: &str, session: &str, title: &str) {
    let client = shell.network.client(host);
    let session_send = session.to_owned();
    let send_client = client.clone();
    let send: Send = Rc::new(move |rule, value, done| {
        let (client, session) = (send_client.clone(), session_send.clone());
        glib::spawn_future_local(async move {
            let res = tokio_call::<_, AccessSetReply>(client, ar::chat_set_msg(&session, &rule, value))
                .await
                .map(|r| ar::state_from_set(&r));
            done(res);
        });
    });
    let group = adw::PreferencesGroup::new();
    let rules = RuleRow::new("manage", send, true, None);
    group.add(&rules.row);
    let dialog = adw::AlertDialog::builder()
        .heading(say("access.chat_access", &[]))
        .body(glib::markup_escape_text(title).as_str())
        .extra_child(&group)
        .close_response("close")
        .build();
    dialog.add_response("close", &say("common.close", &[]));
    dialog.set_size_request(420, -1);
    let session = session.to_owned();
    let weak = Rc::downgrade(&rules);
    glib::spawn_future_local(async move {
        let res = tokio_call::<_, AccessReply>(client, ar::chat_msg(&session))
            .await
            .map(|r| ar::state_from_access(&r));
        if let Some(rules) = weak.upgrade() {
            rules.answered(res);
        }
    });
    unsafe {
        dialog.set_data("baude-rules", rules);
    }
    dialog.present(Some(&shell.window));
}
