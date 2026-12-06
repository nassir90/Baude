//! Pieces the side panel's pages share: a page's empty line, its list scrolled at its margins (sidepanel._empty,
//! _scrolled), a boxed list.

use gtk::prelude::*;
use gtk4 as gtk;

/// A page's empty-state line (sidepanel._empty).
pub fn empty(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .margin_top(24)
        .margin_bottom(24)
        .css_classes(["dim-label"])
        .build()
}

/// A boxed list with text as its empty state.
pub fn boxed_list(placeholder: &str) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    list.set_placeholder(Some(&empty(placeholder)));
    list
}

/// child in the page's scroller, 10px in on each side (sidepanel._scrolled).
pub fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    child.set_margin_start(10);
    child.set_margin_end(10);
    child.set_margin_top(10);
    child.set_margin_bottom(10);
    child.set_valign(gtk::Align::Start);
    gtk::ScrolledWindow::builder()
        .child(child)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build()
}

/// Every row of list taken out (row by row: remove_all takes the list's placeholder with them).
pub fn clear(list: &gtk::ListBox) {
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
}
