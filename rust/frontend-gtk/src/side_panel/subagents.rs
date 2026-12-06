//! The Subagents page (schema/ui/Subagents.panel.json). Placeholder until its builder draws it.

use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use super::PanelPage;
use crate::app::Shell;

pub struct View {
    root: gtk::Box,
}

impl View {
    pub fn new() -> Self {
        Self {
            root: gtk::Box::new(gtk::Orientation::Vertical, 0),
        }
    }
}

impl View {
    /// Whether a subagent of the open chat is running.
    pub fn running(&self, _shell: &Rc<Shell>) -> bool {
        false
    }
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn refresh(&self, _shell: &Rc<Shell>) {}
}
