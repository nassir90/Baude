//! A filter's menu (hostfilter.HostsFilter), the sidebar's and the Inbox's alike: a search over its list, each item its
//! face and name, lit while it's picked. A click picks it alone (and closes the menu); Shift, Ctrl or ⌘ adds it or
//! takes it out. None picked: all of them.

use std::collections::BTreeSet;

use gtk::{gdk, prelude::*};
use gtk4 as gtk;

/// The menu's button's label: all, or the names picked.
pub fn label(picked: &BTreeSet<String>, names: &[(String, String)], all: &str) -> String {
    if picked.is_empty() {
        return all.to_owned();
    }
    let said: Vec<String> = picked
        .iter()
        .map(|k| {
            names
                .iter()
                .find(|(key, _)| key == k)
                .map_or_else(|| k.clone(), |(_, n)| n.clone())
        })
        .collect();
    said.join(", ")
}

/// The menu: items (key, name, face), picked lit; on_pick(key, additive) as one's clicked.
pub fn popover(
    items: Vec<(String, String, gtk::Widget)>,
    search_text: &str,
    picked: &BTreeSet<String>,
    on_pick: impl Fn(&str, bool) + 'static,
) -> gtk::Popover {
    let on_pick = std::rc::Rc::new(on_pick);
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
        .child(&content)
        .css_classes(["model-palette"])
        .build();
    for (key, name, face) in items {
        let line = gtk::Box::builder()
            .spacing(8)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(4)
            .margin_end(8)
            .build();
        line.append(&face);
        line.append(&gtk::Label::builder().label(&name).xalign(0.0).hexpand(true).build());
        let row = gtk::ListBoxRow::builder().child(&line).build();
        list.append(&row);
        if picked.contains(&key) {
            list.select_row(Some(&row));
        }
        let press = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let on_pick = std::rc::Rc::clone(&on_pick);
        let pop = popover.downgrade();
        press.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let additive = gesture.current_event_state().intersects(
                gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK,
            );
            if !additive && let Some(pop) = pop.upgrade() {
                pop.popdown();
            }
            on_pick(&key, additive);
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
    popover
}
