//! The Side questions page (schema/ui/SideQuestions.panel.json). Placeholder until its builder draws it.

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

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn refresh(&self, _shell: &Rc<Shell>) {}
}
