//! Ongoing Feedback's page (fixview.FixesPage): schema/ui OngoingFeedback.page.

use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use crate::app::Shell;

pub struct FeedbackPage {
    pub root: gtk::Box,
}

impl FeedbackPage {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);
        Self { root }
    }

    /// Its signals, once the window's made.
    pub fn connect(&self, _shell: &Rc<Shell>) {}

    /// Drawn again from the hosts' state; called on every change while the window's up.
    pub fn refresh(&self, _shell: &Rc<Shell>) {}
}
