//! The model palette (pickers.ModelPicker), one for every model picker: the header's for a chat and Settings → Meta's.
//! A search over the models, grouped under their family, each with its mark and a tick on the one picked; one that
//! can't be picked here (another kind of model than a chat's own) greyed, why said as its tooltip.

use std::rc::Rc;

use client_core::{copy::say, meta_settings, prefs};
use gtk::prelude::*;
use gtk4 as gtk;

/// A model as the palette lists it.
pub struct Entry {
    pub value: String,
    pub label: String,
    /// Why it can't be picked here; None: it can.
    pub not_here: Option<String>,
}

/// The palette over entries, picked's ticked; pick(value) as one's clicked (the palette closed first).
pub fn palette(entries: &[Entry], picked: Option<&str>, pick: Rc<dyn Fn(String)>) -> gtk::Popover {
    let (popover, search, list, none) = widgets();
    // (each family once, in the order its first model comes)
    let mut families: Vec<(String, Vec<&Entry>)> = vec![];
    for e in entries {
        let fam = client_core::models::family(&e.value, &e.label)
            .map(prefs::accent_label)
            .unwrap_or_else(|| say("common.other", &[]));
        match families.iter_mut().find(|(f, _)| *f == fam) {
            Some((_, list)) => list.push(e),
            None => families.push((fam, vec![e])),
        }
    }
    let mut rows: Vec<(gtk::ListBoxRow, String)> = vec![];
    for (fam, members) in &families {
        let head_row = heading(fam);
        list.append(&head_row);
        rows.push((head_row, format!("\u{0}{}", fam.to_lowercase())));
        for e in members {
            let (row, line) = model_row(
                client_core::models::icon(&e.value, &e.label).as_deref(),
                &e.label,
                Some(e.value.as_str()) == picked,
            );
            let tip = match (&e.not_here, e.label.chars().count() > 40) {
                (Some(why), true) => Some(format!("{}\n{why}", e.label)),
                (Some(why), false) => Some(why.clone()),
                (None, true) => Some(e.label.clone()),
                (None, false) => None,
            };
            row.set_tooltip_text(tip.as_deref());
            list.append(&row);
            rows.push((
                row.clone(),
                format!("{} {} {}", e.label, e.value, fam).to_lowercase(),
            ));
            if e.not_here.is_some() {
                // (greyed but still there to hover: its tooltip says why)
                line.add_css_class("dim-label");
                row.set_activatable(false);
                continue;
            }
            row.set_cursor_from_name(Some("pointer"));
            let (value, pop, pick) = (e.value.clone(), popover.downgrade(), Rc::clone(&pick));
            let click = gtk::GestureClick::new();
            click.connect_released(move |_, _, _, _| {
                if let Some(pop) = pop.upgrade() {
                    pop.popdown();
                }
                pick(value.clone());
            });
            row.add_controller(click);
        }
    }
    let rows = Rc::new(rows);
    search.connect_search_changed(move |search| {
        let words: Vec<String> = search
            .text()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let mut any = false;
        for (row, text) in rows.iter() {
            let heading = text.starts_with('\u{0}');
            let hit = heading || words.iter().all(|w| text.contains(w.as_str()));
            row.set_visible(if heading { words.is_empty() } else { hit });
            any |= hit && !heading;
        }
        none.set_visible(!any);
    });
    // (typed into at once as it opens)
    let s = search.clone();
    popover.connect_show(move |_| {
        s.set_text("");
        s.grab_focus();
    });
    popover
}

pub(crate) fn widgets() -> (gtk::Popover, gtk::SearchEntry, gtk::ListBox, gtk::Label) {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text(say("model_picker.search", &[]))
        .build();
    content.append(&search);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["model-list"])
        .build();
    let none = gtk::Label::builder()
        .label(say("model_picker.none", &[]))
        .css_classes(["dim-label"])
        .visible(false)
        .margin_top(8)
        .margin_bottom(8)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(420)
        .min_content_width(280)
        .build();
    content.append(&scroller);
    content.append(&none);
    let popover = gtk::Popover::builder()
        .child(&content)
        .css_classes(["model-palette"])
        .build();
    (popover, search, list, none)
}
pub(crate) fn heading(title: &str) -> gtk::ListBoxRow {
    let head = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .css_classes(["dim-label", "caption-heading"])
        .margin_top(6)
        .build();
    gtk::ListBoxRow::builder()
        .child(&head)
        .activatable(false)
        .selectable(false)
        .build()
}
pub(crate) fn model_row(
    icon: Option<&str>,
    name: &str,
    checked: bool,
) -> (gtk::ListBoxRow, gtk::Box) {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    match icon {
        Some(icon) => line.append(&gtk::Image::builder().icon_name(icon).pixel_size(16).build()),
        None => line.append(&gtk::Box::builder().width_request(16).build()),
    }
    let label = gtk::Label::builder()
        .label(meta_settings::ellipsize(name, 40))
        .xalign(0.0)
        .hexpand(true)
        .build();
    line.append(&label);
    let tick = gtk::Image::from_icon_name("object-select-symbolic");
    tick.set_opacity(if checked { 1.0 } else { 0.0 });
    line.append(&tick);
    let row = gtk::ListBoxRow::builder()
        .child(&line)
        .css_classes(["model-row"])
        .build();
    (row, line)
}
