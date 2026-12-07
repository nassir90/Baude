//! The Hosts filter button Settings' pages share (hostfilter.HostsFilter), drawn as the model picker is: a search,
//! the hosts picked first, a rule, then the rest; a click picks one alone and closes, Shift/Ctrl/⌘ adds or takes out.

use std::rc::Rc;

use client_core::{
    copy::say,
    host_filter::{self, HostChoice, Picked},
};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;

use crate::app::Shell;

pub struct HostsFilter {
    pub button: gtk::MenuButton,
    setting: &'static str,
    shell: std::rc::Weak<Shell>,
}

impl HostsFilter {
    /// The filter for the pick kept under setting; changed() after each pick.
    pub fn new(shell: &Rc<Shell>, setting: &'static str, changed: impl Fn() + 'static) -> Rc<Self> {
        let button = gtk::MenuButton::builder()
            .valign(gtk::Align::Center)
            .tooltip_text(say("subscriptions.hosts", &[]))
            .build();
        let filter = Rc::new(Self {
            button,
            setting,
            shell: Rc::downgrade(shell),
        });
        let changed: Rc<dyn Fn()> = Rc::new(changed);
        let popover = gtk::Popover::builder()
            .css_classes(["model-palette"])
            .build();
        filter.button.set_popover(Some(&popover));
        let weak = Rc::downgrade(&filter);
        popover.connect_show(move |popover| {
            if let Some(filter) = weak.upgrade() {
                filter.fill(popover, Rc::clone(&changed));
            }
        });
        filter.sync_label();
        filter
    }

    pub fn hosts(&self) -> Vec<HostChoice> {
        self.shell
            .upgrade()
            .map(|shell| shell.network.read(host_filter::hosts_here))
            .unwrap_or_default()
    }

    /// The host picked beside New session (the sidebar's), as the filter's key.
    fn default_key(&self) -> String {
        let Some(shell) = self.shell.upgrade() else {
            return "local".into();
        };
        let here = shell.here();
        match shell.sidebar.new_host() {
            Some(key) if Some(&key) != here.as_ref() => key,
            _ => "local".into(),
        }
    }

    pub fn picked(&self) -> Picked {
        let Some(shell) = self.shell.upgrade() else {
            return Picked::All;
        };
        host_filter::picked(
            &shell.settings.current(),
            self.setting,
            &self.default_key(),
            false,
        )
    }

    /// The hosts shown under the pick.
    pub fn shown(&self) -> Vec<HostChoice> {
        host_filter::shown(&self.hosts(), &self.picked())
    }

    pub fn sync_label(&self) {
        self.button
            .set_label(&host_filter::label(&self.hosts(), &self.picked()));
    }

    fn fill(self: &Rc<Self>, popover: &gtk::Popover, changed: Rc<dyn Fn()>) {
        let hosts = self.hosts();
        let picked = self.picked();
        let (order, rule) = host_filter::menu_order(&hosts, &picked);
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        let search = gtk::SearchEntry::builder()
            .placeholder_text(say("subscriptions.search_hosts", &[]))
            .margin_bottom(4)
            .build();
        content.append(&search);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Multiple)
            .activate_on_single_click(false)
            .css_classes(["model-list"])
            .build();
        let mut rows = vec![];
        for (i, host) in order.iter().enumerate() {
            let line = gtk::Box::builder()
                .spacing(8)
                .margin_top(4)
                .margin_bottom(4)
                .margin_start(4)
                .margin_end(8)
                .build();
            line.append(&gtk::Image::from_icon_name(host.icon()));
            line.append(
                &gtk::Label::builder()
                    .label(&host.name)
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
            );
            let row = gtk::ListBoxRow::builder().child(&line).build();
            if rule == Some(i) {
                row.set_header(Some(
                    &gtk::Separator::builder()
                        .margin_top(4)
                        .margin_bottom(4)
                        .build(),
                ));
            }
            list.append(&row);
            if matches!(picked, Picked::Keys(_)) && picked.has(&host.key) {
                list.select_row(Some(&row));
            }
            let press = gtk::GestureClick::builder()
                .button(gdk::BUTTON_PRIMARY)
                .propagation_phase(gtk::PropagationPhase::Capture)
                .build();
            let (weak, key, changed, pop, row_ref, list_ref) = (
                Rc::downgrade(self),
                host.key.clone(),
                Rc::clone(&changed),
                popover.downgrade(),
                row.downgrade(),
                list.downgrade(),
            );
            press.connect_pressed(move |gesture, _, _, _| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                let Some(filter) = weak.upgrade() else { return };
                let additive = gesture.current_event_state().intersects(
                    gdk::ModifierType::SHIFT_MASK
                        | gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::META_MASK,
                );
                let keep = host_filter::click(&filter.hosts(), &filter.picked(), &key, additive);
                if let Some(shell) = filter.shell.upgrade() {
                    super::save(&shell, filter.setting, keep);
                }
                filter.sync_label();
                changed();
                if additive {
                    // (lit or not as it's picked now; nothing moves under the pointer till it's opened again)
                    if let (Some(row), Some(list)) = (row_ref.upgrade(), list_ref.upgrade()) {
                        if filter.picked() != Picked::All && filter.picked().has(&key) {
                            list.select_row(Some(&row));
                        } else {
                            list.unselect_row(&row);
                        }
                    }
                } else if let Some(pop) = pop.upgrade() {
                    glib::idle_add_local_once(move || pop.popdown());
                }
            });
            row.add_controller(press);
            rows.push((row, host.name.to_lowercase()));
        }
        search.connect_search_changed(move |search| {
            let q = search.text().to_lowercase();
            for (row, name) in &rows {
                row.set_visible(q.is_empty() || name.contains(&q));
            }
        });
        content.append(&list);
        popover.set_child(Some(&content));
    }
}
