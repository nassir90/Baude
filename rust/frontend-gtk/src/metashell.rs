//! Meta shell (metashell.MetaShell): Ctrl+/ opens a one-line minibuffer under the main area to ask Meta.
//! schema/ui MetaShell.region.

use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use crate::app::Shell;

pub struct MetaShell {
    pub root: gtk::Box,
}

impl MetaShell {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_visible(false);
        Self { root }
    }

    pub fn connect(&self, _shell: &Rc<Shell>) {}

    pub fn refresh(&self, _shell: &Rc<Shell>) {}
}
