//! The one host list (hostfilter.HostsFilter's, as the sidebar's "All hosts" filter has it): a search over the hosts,
//! each row its icon and name, lit while it's picked. A click picks one; where several may be picked (a filter),
//! Shift, Ctrl or ⌘ adds it. The Hosts filter, New session's host and ☰'s Terminal, Browser… hosts all use it, so they
//! never drift apart.

use std::rc::Rc;

use gtk::{gdk, prelude::*};
use gtk4 as gtk;

/// The popover a list goes in, as the Hosts filter's is (its background, its padding).
pub fn popover() -> gtk::Popover {
    gtk::Popover::builder().css_classes(["model-palette"]).build()
}

/// One host (or a filter's item): its key, its name, its icon.
pub struct Item {
    pub key: String,
    pub name: String,
    pub icon: String,
}

/// The list, for a popover: items, those picked (lit), the search's placeholder, whether several may be picked, and
/// what a pick does (its key, and whether it was added to the others: then the popover stays open).
pub fn list(items: Vec<Item>, picked: &[String], search_text: &str, several: bool, on_pick: Rc<dyn Fn(String, bool)>) -> gtk::Box {
    list_with_menu(items, picked, search_text, several, on_pick, None)
}

/// What a row's right-click opens: its key, the row, and where it was clicked on it.
pub type OnMenu = Rc<dyn Fn(String, &gtk::Widget, f64, f64)>;

/// The list, each row's right-click given to on_menu (the Groups filter's: Rename Group…, Delete Group).
pub fn list_with_menu(
    items: Vec<Item>,
    picked: &[String],
    search_text: &str,
    several: bool,
    on_pick: Rc<dyn Fn(String, bool)>,
    on_menu: Option<OnMenu>,
) -> gtk::Box {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        // (its text the size the Hosts filter's is, wherever it's opened from)
        .css_classes(["host-list"])
        .build();
    let search = gtk::SearchEntry::builder().placeholder_text(search_text).margin_bottom(4).build();
    content.append(&search);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Multiple)
        .activate_on_single_click(false)
        .css_classes(["model-list"])
        .build();
    if !several {
        // SearchEntry delays search-changed. Match its current text even on a fast Return.
        let candidates: Vec<_> = items.iter().map(|i| (i.name.to_lowercase(), i.key.clone())).collect();
        let choose = on_pick.clone();
        search.connect_activate(move |entry| {
            let query = entry.text().trim().to_lowercase();
            if query.is_empty() { return; }
            let mut matches = candidates.iter().filter(|(name, _)| name.contains(&query));
            if let Some((_, key)) = matches.next() && matches.next().is_none() {
                choose(key.clone(), false);
            }
        });
    }
    for item in items {
        let line = gtk::Box::builder().spacing(8).margin_top(4).margin_bottom(4).margin_start(4).margin_end(8).build();
        // (a filter's values have none)
        if !item.icon.is_empty() {
            line.append(&gtk::Image::from_icon_name(&item.icon));
        }
        line.append(&gtk::Label::builder().label(&item.name).xalign(0.0).hexpand(true).build());
        let row = gtk::ListBoxRow::builder().child(&line).build();
        list.append(&row);
        if picked.contains(&item.key) {
            list.select_row(Some(&row));
        }
        let press = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        let (on_pick, key) = (on_pick.clone(), item.key.clone());
        press.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let additive = several
                && gesture
                    .current_event_state()
                    .intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
            on_pick(key.clone(), additive);
        });
        row.add_controller(press);
        if let Some(on_menu) = on_menu.clone() {
            let menu = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
            let key = item.key.clone();
            menu.connect_pressed(move |gesture, _, x, y| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                if let Some(row) = gesture.widget() {
                    on_menu(key.clone(), &row, x, y);
                }
            });
            row.add_controller(menu);
        }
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
    content
}

/// Resolve the choices on open, so a newly linked node is available immediately.
pub fn picker(
    button: &gtk::MenuButton,
    choices: impl Fn() -> (Vec<Item>, String) + 'static,
    pick: impl Fn(String) + 'static,
) {
    let pick = Rc::new(pick);
    button.set_create_popup_func(move |button| {
        let (items, selected) = choices();
        let popup = popover();
        popup.set_halign(gtk::Align::End);
        let weak = popup.downgrade();
        let pick = pick.clone();
        let content = list(items, &[selected], &client_core::copy::say("subscriptions.search_hosts", &[]), false,
            Rc::new(move |key, _| {
                if let Some(popup) = weak.upgrade() { popup.popdown(); }
                pick(key);
            }));
        popup.set_child(Some(&content));
        button.set_popover(Some(&popup));
    });
}
