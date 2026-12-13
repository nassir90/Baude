//! Pieces the side panel's pages share: a page's empty line, its list scrolled at its margins (sidepanel._empty,
//! _scrolled).

use client_core::side_panel::BackTo;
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

/// Every page's column of cards, inset alike from the panel's sides (the end clear of the scrollbar too): one width
/// for all the pages' cards and controls.
pub fn inset(widget: &impl IsA<gtk::Widget>) {
    widget.set_margin_start(10);
    widget.set_margin_end(inset_end());
}

/// The column's end inset: past the scrollbar.
pub fn inset_end() -> i32 {
    10 + crate::widgets::px("gap.inside")
}

/// child in the page's scroller, inset (sidepanel._scrolled), 10px in at the top and bottom.
pub fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    inset(child);
    child.set_margin_top(10);
    child.set_margin_bottom(10);
    child.set_valign(gtk::Align::Start);
    gtk::ScrolledWindow::builder()
        .child(child)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build()
}

/// A page's detail header (list to detail): a row's (status, title over its line, back at the end where the row's ›
/// was: sidepanel's agent, process and side question details) or a card's (back at the start, then the title: Git's
/// commit, Signal's name). Fill status (a row's), title and info; back is connected by the page.
pub struct DetailHeader {
    pub root: gtk::Box,
    pub status: gtk::Box,
    pub title: gtk::Label,
    pub info: gtk::Label,
    pub back: gtk::Button,
}

pub fn detail_header(to: BackTo) -> DetailHeader {
    let back = gtk::Button::builder()
        .icon_name("go-previous-symbolic")
        .tooltip_text(to.tip())
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    let title = gtk::Label::builder()
        .xalign(0.)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    let info = gtk::Label::builder()
        .xalign(0.)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(["dim-label", "caption"])
        .visible(false)
        .build();
    let status = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let root = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    root.set_margin_top(6);
    root.set_margin_bottom(6);
    if to.at_start() {
        root.set_margin_start(8);
        root.set_margin_end(8);
        title.set_hexpand(true);
        root.append(&back);
        root.append(&title);
    } else {
        root.set_margin_start(15);
        root.set_margin_end(12);
        let titles = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .margin_start(6)
            .build();
        titles.append(&title);
        titles.append(&info);
        root.append(&status);
        root.append(&titles);
        root.append(&back);
    }
    DetailHeader {
        root,
        status,
        title,
        info,
        back,
    }
}

/// Every row of list taken out (row by row: remove_all takes the list's placeholder with them).
pub fn clear(list: &gtk::ListBox) {
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
}
