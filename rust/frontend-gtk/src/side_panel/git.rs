//! The Git page (schema/ui/Git.panel.json). Placeholder until its builder draws it.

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
    /// A link to a commit or branch under the pointer (rev, sha): its row lit while it's there, None: unlit
    /// (windowsignal.hover_link). The Git page's builder fills this in.
    pub fn hover(&self, _rev: Option<&str>, _sha: Option<&str>) {}

    /// The Git page showing a branch's history (rev) or a commit highlighted (sha), another repository's (folder)
    /// (windowsignal.show_git). The Git page's builder fills this in.
    pub fn focus(&self, _rev: Option<&str>, _sha: Option<&str>, _folder: Option<&str>) {}
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn refresh(&self, _shell: &Rc<Shell>) {}
}
