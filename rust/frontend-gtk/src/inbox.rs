//! The Inbox's page (inboxview.InboxPage) and an ask's tab (inboxview.AskPage): schema/ui Inbox.page, InboxAsk.page.

use std::{cell::RefCell, rc::Rc};

use gtk::prelude::*;
use gtk4 as gtk;

use crate::app::Shell;

pub struct InboxPage {
    pub root: gtk::Box,
    /// An ask's id to open in its tab once its host lists it (a launch's --page ask:<id>).
    open_when: RefCell<Option<String>>,
}

impl InboxPage {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);
        Self {
            root,
            open_when: RefCell::default(),
        }
    }

    pub fn open_when_listed(&self, id: &str) {
        self.open_when.replace(Some(id.to_owned()));
    }

    /// Its signals, once the window's made.
    pub fn connect(&self, _shell: &Rc<Shell>) {}

    /// Drawn again from the hosts' state; called on every change while the window's up.
    pub fn refresh(&self, _shell: &Rc<Shell>) {}
}
