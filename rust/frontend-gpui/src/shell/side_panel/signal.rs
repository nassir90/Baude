//! Signal in Baude's window: frontend_gpui::signal_ui's (Record's reader's too), the window its host: its chat shown,
//! the side panel's Git, Files and Signal pages, the chat's list laid out again as links change, md_links' links.

use std::ops::Range;

use client_core::{side_panel::Page, state::HostItem};
use gpui::{App, Context, Entity, WeakEntity};

pub use frontend_gpui::signal_ui::*;

use super::super::Shell;

impl SignalHost for Shell {
    fn signal_state(&mut self) -> &mut State {
        &mut self.side.signal
    }

    fn signal_chat(&self) -> Option<HostItem> {
        self.view.selected_chat.clone()
    }

    fn signal_cwd(&self) -> Option<String> {
        self.current().and_then(|c| c.cwd.clone().flatten()).or_else(|| self.cwd.clone())
    }

    fn has_signal_page(&self) -> bool { true }

    fn signal_place(&self) -> Option<client_core::side_panel::signal::glossary::Place> {
        self.side.signal.picked_place.clone()
    }

    fn signal_history_len(&self) -> usize {
        self.history.blocks.len()
    }

    fn signal_events(&self) -> Vec<client_core::side_panel::signal::reader::Event> {
        chat_events(&self.history.blocks)
    }

    fn signal_scene(&self) -> Vec<String> {
        self.side.scene.clone()
    }

    fn signal_client(&self, host: &str) -> Option<client_core::connection::Client> {
        self.network.client(host)
    }

    fn signal_runtime(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    fn signal_git(&self) -> Option<Entity<frontend_gpui::side_pages::git::GitPage>> {
        Some(self.side.git.clone())
    }

    fn signal_files(&self) -> Option<Entity<frontend_gpui::side_pages::files::FilesPage>> {
        Some(self.side.files.clone())
    }

    fn signal_show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.show_page(page, cx);
    }

    fn signal_relink(&mut self) {
        let n = self.shown.len();
        // (measured again where they are: a reset forgot where the chat was scrolled to and, till it was drawn again,
        // where each block is, a press to select dropped (chat_sel_down))
        if self.list.item_count() == n {
            self.list.remeasure_items(0..n);
        } else {
            self.list.reset(n);
        }
    }

    fn signal_open_code(&mut self, path: &str, line: Option<i64>, cx: &mut Context<Self>) {
        super::views::open_code(self, path, line, cx);
    }

    fn signal_find_links(text: &str) -> Vec<(Range<usize>, String)> {
        super::super::md_links::find_in_chat(text)
    }

    fn signal_open_url(this: &WeakEntity<Self>, url: &str, cx: &mut App) {
        super::super::md_links::open(this, url, cx);
    }

    fn signal_link_menu(this: &WeakEntity<Self>, link: frontend_gpui::signal_ui::LinkAt, at: gpui::Point<gpui::Pixels>, window: &mut gpui::Window, cx: &mut App) {
        super::super::md_links::signal_menu(this, link, at, window.window_handle(), cx);
    }
}
