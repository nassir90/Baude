//! Baude's model palettes (frontend_gpui::model_palette): the header's for a chat, its entries and what a pick there
//! does; Settings → Meta's and Circumvent's over the same palette.

use client_core::copy::say;
use gpui::{AnyElement, AppContext, Context};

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
        self.view.selected_chat.as_ref().is_some_and(|chat| {
            self.current().map_or_else(|| self.child_drafts.parent(chat).is_none(), |c| c.draft != Some(true))
        })
    }

    /// A model picked in the header: the chat's (a new session's on a host that offers it, this one if it does).
    pub(super) fn pick_header_model(&mut self, key: String, cx: &mut Context<Self>) {
        if self.pending { return; }
        let value = self.frame.models.models.iter().find(|m| m.key == key).map_or_else(|| key.clone(), |m| m.value.clone());
        if !self.chat_going() {
            // (where it'd start: the open draft's host, else the one beside New session)
            let draft = self.view.selected_chat.clone();
            let here = draft.as_ref().map(|d| d.host.clone()).or_else(|| self.host_for_new());
            let hosts = self
                .network
                .read(|app| client_core::models::ModelChoices::hosts_with_key(app, &key, here.as_deref()));
            if let Some(there) = hosts.first().filter(|h| Some(h.as_str()) != here.as_deref()) {
                if let Some((parent, next)) = draft.as_ref().and_then(|chat| self.child_drafts.replacement(chat, value.clone())) {
                    self.menu = None;
                    return self.replace_child(parent, next, there.clone(), cx);
                }
                self.new_host = Some(there.clone());
                if draft.is_some() {
                    // (a draft already on a host that doesn't offer it: begun again on one that does, with it,
                    // what's typed carried over)
                    self.menu = None;
                    self.draft_options.model = Some(value);
                    let typed = self.composer.read(cx).value().to_string();
                    self.start(self.cwd.clone(), cx);
                    self.draft_put = Some(typed);
                    cx.notify();
                    return;
                }
            }
        }
        self.setting(client_core::chat::ChatSetting::Model(value), cx);
    }

    /// A different host, or a draft its host expired after the last viewer left.
    /// Keep the original usable until the destination accepts the start.
    pub(super) fn replace_child(
        &mut self,
        parent: client_core::state::HostItem,
        mut next: client_core::chat::ChildDraft,
        host: String,
        cx: &mut Context<Self>,
    ) {
        if self.pending { return; }
        let Some(client) = self.network.client(&host) else { return };
        let from = self.view.selected_chat.clone();
        let fallback = self.remote_cwd.get(&host).cloned();
        let request = next.clone();
        self.pending = true;
        self.failure = None;
        let window = self.window.clone();
        let task = self.runtime.spawn(async move {
            let result = client.start_chat_of(request.cwd.as_deref(), &request.options, "", None, Some(&request.child)).await;
            // Hosts may have different home directories. Only a folder refusal
            // proves the start never happened and is safe to retry.
            if request.cwd.is_some() && request.cwd != fallback
                && result.as_ref().is_err_and(|e| e.to_string().starts_with("not a folder here: "))
            {
                return client.start_chat_of(fallback.as_deref(), &request.options, "", None, Some(&request.child)).await;
            }
            result
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.pending = false;
                    this.pump(&client_core::outbox::To::New, cx);
                    cx.notify();
                    let session = match result {
                        Ok(Ok(session)) => session,
                        Ok(Err(e)) => { this.failure = Some(e.to_string()); return; }
                        Err(e) => { this.failure = Some(e.to_string()); return; }
                    };
                    let old = next.chat.clone();
                    if this.child_drafts.parent(&old).as_ref() != Some(&parent) { return; }
                    let chat = client_core::state::HostItem { host, id: session.id };
                    let text = if this.view.selected_chat.as_ref() == Some(&old) {
                        this.draft_put.clone().map(Into::into).unwrap_or_else(|| this.composer.read(cx).value())
                    } else {
                        this.drafts.get(&old).cloned().unwrap_or_default()
                    };
                    this.carried_children.remove(&old);
                    this.carried_children.insert(chat.clone());
                    next.chat = chat.clone();
                    this.child_drafts.remember(parent.clone(), next);
                    client_core::chat::transfer_draft(&mut this.drafts, &mut this.attachments, &old, &chat, text);
                    if this.view.selected_chat == from {
                        this.pending_parent = Some(parent);
                        this.pending_chat = Some(chat.clone());
                        this.open_chat(chat, window, cx);
                        this.drafts.remove(&old);
                    }
                });
            });
        }).detach();
        cx.notify();
    }
}
