//! The Processes page (schema/ui/Processes.panel.json): the open chat's background commands.

use std::rc::Rc;

use adw::prelude::*;
use client_core::copy::say;
use gtk4 as gtk;
use libadwaita as adw;

use super::{PanelPage, widgets};
use crate::app::Shell;

pub struct View {
    root: gtk::ScrolledWindow,
    pub list: gtk::ListBox,
}

impl View {
    pub fn new() -> Self {
        let list = widgets::boxed_list(&say("side_panel.no_processes", &[]));
        Self {
            root: widgets::scrolled(&list),
            list,
        }
    }
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        let commands: Vec<(String, String)> = shell
            .current_chat()
            .and_then(|chat| chat.commands)
            .unwrap_or_default()
            .into_iter()
            .map(|command| {
                let value = serde_json::to_value(&command).unwrap_or_default();
                (
                    value["what"].as_str().unwrap_or("").to_owned(),
                    value["command"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect();
        if !shell.changed("processes", &commands) {
            return;
        }
        widgets::clear(&self.list);
        for (what, command) in commands {
            let (title, subtitle) = if what.is_empty() {
                (command.as_str(), "")
            } else {
                (what.as_str(), command.as_str())
            };
            let row = adw::ActionRow::builder()
                .title(title)
                .subtitle(subtitle)
                .use_markup(false)
                .css_classes(["process-row"])
                .build();
            row.add_prefix(&gtk::Spinner::builder().spinning(true).build());
            self.list.append(&row);
        }
    }
}
