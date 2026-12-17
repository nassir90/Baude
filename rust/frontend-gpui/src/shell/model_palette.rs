//! Baude's model palettes (frontend_gpui::model_palette): the header's for a chat, its entries and what a pick there
//! does; Settings → Meta's and Circumvent's over the same palette.

use client_core::copy::say;
use gpui::{AnyElement, Context};

use super::Shell;

pub(super) use frontend_gpui::model_palette::{model_row, Entry, Ink};

/// What a pick does (the palette's closed by it).
pub(super) type Pick = frontend_gpui::model_palette::Pick<Shell>;

impl Shell {
    /// The palette over entries, filtered by the shared model search (frontend_gpui::model_palette::palette).
    pub(super) fn model_palette(
        &self,
        prefix: &str,
        entries: &[Entry],
        picked: Option<&str>,
        ink: Ink,
        pick: Pick,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        frontend_gpui::model_palette::palette(&self.model_search, prefix, entries, picked, ink, pick, cx)
    }

    /// The header's entries: every model the hosts offer, the chat's own first (frame.models: offered, its host
    /// first); in a chat already going, one that runs on another program than its own greyed (its host won't carry
    /// the conversation on with it). Not in a Bot: its host rotates it onto the model picked, its conversation kept
    /// as a past thread.
    pub(super) fn header_model_entries(&self) -> Vec<Entry> {
        let going = self.chat_going() && !client_core::side_panel::is_bot(self.current());
        // (a going chat's own model, or the default it runs: never one picked earlier for a new session)
        let own = if going {
            self.current().and_then(|c| c.model.clone().flatten()).or_else(|| self.frame.models.default.clone())
        } else {
            self.model_value()
        };
        let own = client_core::models::runs_on(&own.unwrap_or_default());
        self.frame
            .models
            .models
            .iter()
            // (picked by its key: two models of one name told apart by their digests (P194-1))
            .map(|m| Entry {
                value: m.key.clone(),
                label: m.label.clone(),
                not_here: (going && client_core::models::runs_on(&m.value) != own)
                    .then(|| say("host_errors.other_model", &[])),
            })
            .collect()
    }

    /// The open chat's going (sent to at least once: not a new session's draft; one not listed yet counts as going).
    fn chat_going(&self) -> bool {
        self.view.selected_chat.is_some() && self.current().is_none_or(|c| c.draft != Some(true))
    }

    /// A model picked in the header: the chat's (a new session's on a host that offers it, this one if it does).
    pub(super) fn pick_header_model(&mut self, key: String, cx: &mut Context<Self>) {
        let value = self.frame.models.models.iter().find(|m| m.key == key).map_or_else(|| key.clone(), |m| m.value.clone());
        if !self.chat_going() {
            // (where it'd start: the open draft's host, else the one beside New session)
            let draft = self.view.selected_chat.clone();
            let here = draft.as_ref().map(|d| d.host.clone()).or_else(|| self.host_for_new());
            let hosts = self
                .network
                .read(|app| client_core::models::ModelChoices::hosts_with_key(app, &key, here.as_deref()));
            if let Some(there) = hosts.first().filter(|h| Some(h.as_str()) != here.as_deref()) {
                self.new_host = Some(there.clone());
                if draft.is_some() {
                    // (a draft already on a host that doesn't offer it: begun again on one that does, with it,
                    // what's typed carried over)
                    self.menu = None;
                    self.draft_options.model = Some(value);
                    let typed = self.composer.read(cx).value().to_string();
                    self.start(self.cwd.clone(), None, cx);
                    self.draft_put = Some(typed);
                    cx.notify();
                    return;
                }
            }
        }
        self.setting(client_core::chat::ChatSetting::Model(value), cx);
    }
}
