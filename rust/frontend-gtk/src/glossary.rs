//! The Glossary dialog (⌘K / Ctrl+K; refpopovers.RefPalette): every name for the open chat's folder and every chat,
//! searched as it's typed, drawn as the @ list's rows, "<matched> out of <total>" and the working dots under them; a
//! click, or Enter on the picked row, closes it and opens that name. From client-core's glossary.

use std::{cell::RefCell, rc::Rc, time::Duration};

use adw::prelude::*;
use client_core::{
    copy::say,
    glossary::{self, Glossary},
};
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

use crate::app::Shell;
use crate::composer::pick::{ref_row, show_row};

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

struct Dialog {
    dialog: adw::Dialog,
    list: gtk::ListBox,
    count: gtk::Label,
    dots: gtk::Spinner,
    state: RefCell<Glossary>,
    shell: std::rc::Weak<Shell>,
}

impl Dialog {
    fn draw(&self) {
        while let Some(row) = self.list.row_at_index(0) {
            self.list.remove(&row);
        }
        let g = self.state.borrow();
        for r in g.rows() {
            let row = ref_row();
            row.set_margin_top(4);
            row.set_margin_bottom(4);
            row.set_margin_start(6);
            row.set_margin_end(6);
            show_row(&row, &r);
            self.list.append(&row);
        }
        if let Some(p) = g.picked {
            self.list.select_row(self.list.row_at_index(p as i32).as_ref());
        }
        self.count.set_label(&g.count());
        self.dots.set_visible(g.busy);
        self.dots.set_spinning(g.busy);
    }

    fn pick(&self, by: i32) {
        self.state.borrow_mut().step(by);
        if let Some(p) = self.state.borrow().picked
            && let Some(row) = self.list.row_at_index(p as i32)
        {
            self.list.select_row(Some(&row));
            row.grab_focus();
        }
    }

    /// Row opened: the dialog closed, the name opened as its link is.
    fn open(&self, row: usize) {
        let Some(name) = self.state.borrow().name(row).cloned() else { return };
        self.dialog.close();
        if let Some(shell) = self.shell.upgrade() {
            shell.open_name(&name);
        }
    }
}

/// The dialog shown over the window, its search field focused.
pub fn show(shell: &Rc<Shell>) {
    let dialog = adw::Dialog::builder()
        .title(say("glossary.title", &[]))
        .content_width(760)
        .content_height(520)
        .build();
    let search = gtk::SearchEntry::builder().placeholder_text(say("common.search", &[])).hexpand(true).build();
    let list = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let foot = gtk::Box::builder().spacing(8).margin_start(12).margin_end(12).margin_bottom(8).build();
    let dots = gtk::Spinner::builder().visible(false).build();
    let count = gtk::Label::builder().xalign(1.0).hexpand(true).css_classes(["dim-label", "caption"]).build();
    foot.append(&dots);
    foot.append(&count);
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(6)
        .margin_start(12)
        .margin_end(12)
        .build();
    body.append(&search);
    body.append(&scroller);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&body));
    view.add_bottom_bar(&foot);
    dialog.set_child(Some(&view));
    let (host, cwd) = shell.glossary_place();
    let chats = shell.network.read(|app| glossary::chats(app, &[], now()));
    let me = Rc::new(Dialog {
        dialog: dialog.clone(),
        list: list.clone(),
        count,
        dots,
        state: RefCell::new(Glossary::new(chats.clone(), host.clone(), host.is_some(), now())),
        shell: Rc::downgrade(shell),
    });
    me.draw();
    {
        let me = Rc::clone(&me);
        search.connect_search_changed(move |s| {
            me.state.borrow_mut().search(&s.text(), now());
            me.draw();
        });
    }
    {
        let me = Rc::clone(&me);
        search.connect_activate(move |_| {
            if let Some(p) = me.state.borrow().picked {
                me.open(p);
            }
        });
    }
    {
        let dialog = dialog.clone();
        search.connect_stop_search(move |_| {
            dialog.close();
        });
    }
    let keys = gtk::EventControllerKey::new();
    {
        let (me, search) = (Rc::clone(&me), search.clone());
        keys.connect_key_pressed(move |_, key, _, _| {
            let by = match key {
                gtk::gdk::Key::Down => 1,
                gtk::gdk::Key::Up => -1,
                gtk::gdk::Key::Page_Down => 10,
                gtk::gdk::Key::Page_Up => -10,
                _ => return glib::Propagation::Proceed,
            };
            me.pick(by);
            search.grab_focus();
            search.set_position(-1);
            glib::Propagation::Stop
        });
    }
    search.add_controller(keys);
    {
        let me = Rc::clone(&me);
        list.connect_row_activated(move |_, row| me.open(row.index() as usize));
    }
    dialog.present(Some(&shell.window));
    search.grab_focus();
    // (the folder's names from its host's catalogue, asked again while it's still finding them)
    if let Some(host) = host {
        fetch(Rc::downgrade(&me), chats, host, cwd);
    }
}

fn fetch(me: std::rc::Weak<Dialog>, chats: Vec<glossary::Name>, host: String, cwd: String) {
    let Some(dialog) = me.upgrade() else { return };
    let Some(shell) = dialog.shell.upgrade() else { return };
    let Some(client) = shell.network.client(&host) else { return };
    let path = cwd.clone();
    let task = tokio::spawn(async move { glossary::catalogue(&client, &path).await });
    glib::spawn_future_local(async move {
        let Ok(Ok((names, busy))) = task.await else { return };
        let Some(dialog) = me.upgrade() else { return };
        if !dialog.dialog.is_mapped() && dialog.dialog.parent().is_none() {
            return;
        }
        let mut all = chats.clone();
        all.extend(names);
        dialog.state.borrow_mut().refill(all, busy, now());
        dialog.draw();
        if busy {
            glib::timeout_add_local_once(Duration::from_secs(1), move || fetch(me, chats, host, cwd));
        }
    });
}
