//! The Shared docs' page in the main area (shareddocs.py): the Shared row under Meta. The notebook read from the host
//! that keeps it (client_core::shared), its pages beside the page shown, as a Bot's Memory page shows a Bot's docs.
//! Read here: writing and reviewing come with the Memory page's editor (#595), which this page will hold.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use client_core::{
    shared::{self, Notebook},
    state::MainPage,
};
use gtk::{glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

use crate::{app::Shell, chat, widgets::*};

pub struct SharedPage {
    pub root: gtk::Box,
    pages: gtk::ListBox,
    page: gtk::Box,
    shown: Cell<bool>,
    notebook: RefCell<Option<Notebook>>,
    picked: RefCell<String>,
}

impl SharedPage {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);
        let pages = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
        let side = gtk::ScrolledWindow::builder()
            .child(&pages)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .width_request(220)
            .build();
        let page = column(6);
        page.set_margin_top(18);
        page.set_margin_bottom(18);
        page.set_margin_start(18);
        page.set_margin_end(18);
        let clamp = adw::Clamp::builder().child(&page).maximum_size(px("gap.chat-max")).build();
        let main = gtk::ScrolledWindow::builder().child(&clamp).hexpand(true).vexpand(true).build();
        let paned = gtk::Paned::builder()
            .start_child(&side)
            .end_child(&main)
            .shrink_start_child(false)
            .resize_start_child(false)
            .vexpand(true)
            .build();
        root.append(&paned);
        Self {
            root,
            pages,
            page,
            shown: Cell::new(false),
            notebook: RefCell::default(),
            picked: RefCell::new(shared::HOME.to_owned()),
        }
    }

    /// Its signals, once the window's made.
    pub fn connect(&self, shell: &Rc<Shell>) {
        let weak = Rc::downgrade(shell);
        self.pages.connect_row_activated(move |_, row| {
            let Some(shell) = weak.upgrade() else { return };
            let page = row.widget_name().to_string();
            shell.shared.picked.replace(page);
            shell.shared.read(&shell);
        });
    }

    /// Drawn again from the hosts' state; called on every change while the window's up. Read from its keeper each
    /// time it's opened.
    pub fn refresh(&self, shell: &Rc<Shell>) {
        let shown = shell.view.borrow().main == MainPage::Shared;
        if shown && !self.shown.get() {
            self.look(shell);
        }
        self.shown.set(shown);
    }

    /// Its keeper looked for (this machine's host first), its pages listed, the page picked read.
    fn look(&self, shell: &Rc<Shell>) {
        let here = shell.here();
        let mut hosts: Vec<(String, client_core::connection::Client)> = shell.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .filter(|r| r.alive())
                .filter_map(|r| Some((r.key.clone(), r.client.clone()?)))
                .collect()
        });
        hosts.sort_by_key(|(key, _)| Some(key) != here.as_ref());
        let task = tokio::spawn(shared::keeper(hosts));
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            let Ok(found) = task.await else { return };
            let Some(shell) = weak.upgrade() else { return };
            shell.shared.notebook.replace(found);
            shell.shared.draw_pages();
            shell.shared.read(&shell);
        });
    }

    fn draw_pages(&self) {
        while let Some(row) = self.pages.first_child() {
            self.pages.remove(&row);
        }
        let notebook = self.notebook.borrow();
        let mut pages = notebook.as_ref().map(|n| n.pages.clone()).unwrap_or_default();
        // (Home first, whether it's written yet or not)
        pages.retain(|p| p != shared::HOME);
        pages.insert(0, shared::HOME.to_owned());
        let picked = self.picked.borrow().clone();
        for page in pages {
            let depth = page.matches(':').count() as i32;
            let label = gtk::Label::builder()
                .label(page.rsplit(':').next().unwrap_or(&page))
                .xalign(0.)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .margin_start(6 + 14 * depth)
                .build();
            let row = gtk::ListBoxRow::builder().child(&label).name(page.as_str()).build();
            self.pages.append(&row);
            if page == picked {
                self.pages.select_row(Some(&row));
            }
        }
    }

    /// The picked page read from the keeper and drawn.
    fn read(&self, shell: &Rc<Shell>) {
        let Some(host) = self.notebook.borrow().as_ref().map(|n| n.host.clone()) else { return };
        let Some(client) = shell.network.client(&host) else { return };
        let page = self.picked.borrow().clone();
        let task = tokio::spawn(async move { shared::read(&client, &page).await });
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            let Ok(read) = task.await else { return };
            let Some(shell) = weak.upgrade() else { return };
            let this = &shell.shared;
            while let Some(child) = this.page.first_child() {
                this.page.remove(&child);
            }
            match read {
                Ok(text) => this.page.append(&chat::markdown(&text)),
                Err(error) => shell.toast(&error),
            }
        });
    }
}
