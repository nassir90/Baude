//! The Memory page (schema/ui/Memory.panel.json): the open chat's Bot's docs (a Bot's own, or a Bot's chat's Bot's:
//! client_core::side_panel::memory::memory_of), in the docs pane (docs_pane.rs) any notebook of docs is shown in.

use std::{cell::RefCell, rc::Rc};

use client_core::{
    docs::DocsTarget,
    side_panel::memory::{full_width, memory_of, working},
};
use gtk::prelude::*;
use gtk4 as gtk;

use super::PanelPage;
use crate::{app::Shell, docs_pane::DocsPane};

pub struct View {
    pane: Rc<DocsPane>,
    /// Whose docs are shown, and whether its agent was at work (its turn's end: read again).
    shown: RefCell<(Option<DocsTarget>, bool)>,
}

impl View {
    pub fn new() -> Self {
        Self {
            pane: DocsPane::new(),
            shown: RefCell::default(),
        }
    }
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.pane.root.clone().upcast()
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        let item = shell.view.borrow().selected_chat.clone();
        let chat = shell.current_chat();
        let target = match (&item, &chat) {
            (Some(item), Some(chat)) => shell.network.read(|app| memory_of(app, item, chat)),
            _ => None,
        };
        let busy = chat.as_ref().is_some_and(working);
        self.pane
            .set_full_width(full_width(&shell.settings.current()));
        let (was, was_busy) = self.shown.borrow().clone();
        if was != target {
            if was.is_none() {
                self.pane.set_scene(&shell.scene);
            }
            self.pane.show(&shell.network, target.clone());
        } else if was_busy && !busy {
            self.pane.refresh();
        }
        *self.shown.borrow_mut() = (target, busy);
    }
}
