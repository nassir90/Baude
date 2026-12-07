//! The Artifacts page (schema/ui/Artifacts.panel.json): every artifact published or linked in the open chat, newest
//! first, rows as wide and tall as Subagents' (toolcards.ArtifactChip): its icon (the one its publisher named, else a
//! globe), its title over its version once there's more than one, Open (its link the tooltip) and Copy link; a click
//! anywhere on it opens it; its description on hover.

use std::rc::Rc;

use adw::prelude::*;
use client_core::{copy::say, side_panel::artifacts::Artifact};
use gtk4 as gtk;
use libadwaita as adw;

use super::{PanelPage, lists};
use crate::{app::Shell, widgets::themed_icon};

pub struct View {
    root: adw::ToastOverlay,
    list: gtk::ListBox,
}

impl View {
    pub fn new() -> Self {
        let list = lists::list(Some(&say("side_panel.no_artifacts", &[])));
        let scroll = lists::scrolled(&list);
        list.set_margin_start(0);
        list.set_margin_end(crate::widgets::px("gap.inside"));
        // (Copy link's "Link copied" toasted over the page)
        let root = adw::ToastOverlay::new();
        root.set_child(Some(&scroll));
        Self { root, list }
    }

    fn row(&self, artifact: &Artifact) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .title(artifact.title())
            .subtitle(artifact.line())
            .use_markup(false)
            .activatable(true)
            .title_lines(1)
            .subtitle_lines(1)
            .tooltip_text(artifact.tooltip())
            .css_classes(["artifact-chip"])
            .build();
        let icon = gtk::Image::from_icon_name(
            artifact
                .icon_name()
                .unwrap_or_else(|| themed_icon("globe-symbolic", "web-browser-symbolic")),
        );
        icon.add_css_class("artifact-icon");
        row.add_prefix(&icon);
        let open = gtk::Button::builder()
            .label(say("common.open", &[]))
            .valign(gtk::Align::Center)
            .tooltip_text(&artifact.url)
            .build();
        let copy = gtk::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text(say("artifacts.copy_link", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        row.add_suffix(&open);
        row.add_suffix(&copy);
        row.set_cursor_from_name(Some("pointer"));
        let url = artifact.url.clone();
        let launch = move |widget: &gtk::Widget| {
            gtk::UriLauncher::new(&url).launch(
                widget.root().and_downcast_ref::<gtk::Window>(),
                gtk::gio::Cancellable::NONE,
                |_| {},
            );
        };
        let open_it = launch.clone();
        open.connect_clicked(move |b| open_it(b.upcast_ref()));
        row.connect_activated(move |r| launch(r.upcast_ref()));
        let (url, toasts) = (artifact.url.clone(), self.root.clone());
        copy.connect_clicked(move |b| {
            b.clipboard().set_text(&url);
            toasts.add_toast(
                adw::Toast::builder()
                    .title(say("tabs.link_copied", &[]))
                    .timeout(2)
                    .build(),
            );
        });
        row
    }
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        let artifacts =
            lists::with(shell, |chat, _, _| chat.work.artifacts.list.clone()).unwrap_or_default();
        if !shell.changed("artifacts", &artifacts) {
            return;
        }
        lists::clear(&self.list);
        for artifact in &artifacts {
            self.list.append(&self.row(artifact));
        }
    }
}
