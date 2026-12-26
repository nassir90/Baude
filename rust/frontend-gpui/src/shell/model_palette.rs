//! Baude's model palettes (frontend_gpui::model_palette): the header's for a chat, its entries and what a pick there
//! does; Settings → Meta's and Circumvent's over the same palette.

use client_core::copy::say;
use client_core::state::HostItem;
use gpui::{AppContext, Context, Window};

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
    ) -> frontend_gpui::pick_list::PickList {
        frontend_gpui::model_palette::palette(&self.model_search, prefix, entries, picked, ink, pick, cx)
    }

    /// The header's entries: every model the hosts offer, the chat's own first (frame.models: offered, its host
    /// first); in a chat already going, one that runs on another program than its own greyed (its host won't carry
    /// the conversation on with it); one whose first message still waits for its subscription isn't. Not in a Bot: its host rotates it onto the model picked, its conversation kept
    /// as a past thread.
    pub(super) fn header_model_entries(&self) -> Vec<Entry> {
        let going = self.chat_going()
            && !client_core::side_panel::is_bot(self.current())
            && !self.current().is_some_and(client_core::chat::untold);
        // (a going chat's own model, or the default it runs: never one picked earlier for a new session)
        let own = if going {
            self.current().and_then(|c| c.model.clone().flatten()).or_else(|| self.frame.models.default.clone())
        } else {
            self.model_value()
        };
        let own = client_core::models::runs_on(&own.unwrap_or_default());
        let held = self.held();
        self.frame
            .models
            .models
            .iter()
            // (picked by its key: two models of one name told apart by their digests (P194-1))
            .map(|m| Entry {
                value: m.key.clone(),
                label: m.label.clone(),
                slug: m.slug().to_owned(),
                not_here: (going && client_core::models::runs_on(&m.value) != own)
                    .then(|| say("host_errors.other_model", &[]))
                    .or_else(|| held.then(|| client_core::access::model_barred(&m.value)).flatten()),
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
        let listed = self.frame.models.models.iter().find(|m| m.key == key);
        let (value, kind) = listed.map_or_else(|| (key.clone(), Default::default()), |m| (m.value.clone(), m.kind()));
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
                    // what's typed and attached carried over)
                    self.menu = None;
                    self.draft_options.model = Some(value.clone());
                    let mut options = self.moved_options();
                    options.apply(client_core::chat::ChatSetting::Model(value));
                    options.mode = Some(options.mode_or_default());
                    return self.replace_draft(None, self.new_chat_cwd(there, self.cwd.clone()), options, there.clone(), cx);
                }
            }
        }
        // (one the chat's host hasn't: run on the first host of its mesh that has, the chat staying where it is)
        let here = self.view.selected_chat.as_ref().map(|c| c.host.clone()).or_else(|| self.host_for_new());
        let value = self.network.read(|app| {
            let info = here.and_then(|h| app.hosts.remotes.get(&h)).and_then(|r| r.info.as_ref());
            info.map_or_else(|| value.clone(), |info| client_core::provider_picker::routed(info, &value, &kind))
        });
        self.setting(client_core::chat::ChatSetting::Model(value), cx);
    }

    /// The open New session begun again on host, as it's set up, what's typed and attached carried over.
    pub(super) fn move_draft(&mut self, host: String, cx: &mut Context<Self>) {
        let Some(chat) = self.view.selected_chat.clone() else { return };
        if let Some((parent, next)) = self.child_drafts.moved(&chat) {
            return self.replace_child(parent, next, host, cx);
        }
        let (cwd, mut options) = (self.new_chat_cwd(&host, self.cwd.clone()), self.moved_options());
        // (its model by what the new host runs it as)
        options.model = options.model.map(|value| {
            self.network.read(|app| {
                let info = |host: &str| app.hosts.remotes.get(host).and_then(|r| r.info.as_ref());
                match (info(&chat.host), info(&host)) {
                    (Some(from), Some(to)) => client_core::provider_picker::moved(from, to, &value),
                    _ => value.clone(),
                }
            })
        });
        self.replace_draft(None, cwd, options, host, cx);
    }

    /// The options of the open New session, as its host has them, for one begun again elsewhere.
    fn moved_options(&self) -> client_core::chat::ChatOptions {
        let mut options = self.new_chat_options();
        if let Some(chat) = self.current() {
            options.model = chat.model.clone().flatten();
            options.effort = chat.effort.clone().flatten();
            options.mode = chat.mode.clone().flatten().or(options.mode);
            options.fast = chat.fast == Some(true);
        }
        options
    }

    /// A different host, or a draft its host expired after the last viewer left.
    pub(super) fn replace_child(
        &mut self,
        parent: client_core::state::HostItem,
        next: client_core::chat::ChildDraft,
        host: String,
        cx: &mut Context<Self>,
    ) {
        let (cwd, options) = (next.cwd.clone(), next.options.clone());
        self.replace_draft(Some((parent, next)), cwd, options, host, cx);
    }

    /// The draft open (or child's, one under its parent) begun again on host.
    /// Keep the original usable until the destination accepts the start.
    pub(super) fn replace_draft(
        &mut self,
        child: Option<(client_core::state::HostItem, client_core::chat::ChildDraft)>,
        cwd: Option<String>,
        options: client_core::chat::ChatOptions,
        host: String,
        cx: &mut Context<Self>,
    ) {
        if self.pending { return; }
        let from = self.view.selected_chat.clone();
        let Some(old) = child.as_ref().map(|(_, next)| next.chat.clone()).or_else(|| from.clone()) else { return };
        let fallback = self.remote_cwd.get(&host).cloned();
        let start = |cwd: Option<&str>| client_core::chat::start_request(cwd, &options, "", None, child.as_ref().map(|(_, c)| &c.child));
        let (request, at_home) = (start(cwd.as_deref()), start(fallback.as_deref()));
        let (network, to, named) = (self.network.clone(), host.clone(), self.new_host_name(&host));
        self.pending = true;
        self.failure = None;
        // (moved for another reason, a model's say: no longer to the host picked for it)
        self.draft_to.take_if(|p| p.state != super::Moving::Going);
        let well = if self.drawing_inactive { self.drawing_well } else { self.active_well() };
        let window = self.window.clone();
        let task = self.runtime.spawn(async move {
            let retry = request.cwd.is_some() && request.cwd != at_home.cwd;
            let result = network.start_session(&to, &named, request).await;
            // Hosts may have different home directories. Only a folder refusal
            // proves the start never happened and is safe to retry.
            if retry && result.as_ref().is_err_and(|e| e.to_string().starts_with("not a folder here: "))
            {
                return network.start_session(&to, &named, at_home).await;
            }
            result
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let _ = this.with_well(well, |this| this.pending = false);
                    let pick = this.draft_to.take_if(|p| p.state == super::Moving::Going);
                    this.draft_replaced(well, child, old, from, host, pick, result.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string())), window, cx);
                    this.pump(&client_core::outbox::To::New, cx);
                    cx.notify();
                });
            });
        }).detach();
        cx.notify();
    }

    /// What came of replace_draft, in the well it was asked for in: the draft there now the new one, with what was
    /// typed, attached and said in it; or why it couldn't be, the old one as it was.
    #[allow(clippy::too_many_arguments)]
    fn draft_replaced(
        &mut self,
        well: client_core::wells::WellId,
        child: Option<(HostItem, client_core::chat::ChildDraft)>,
        old: HostItem,
        from: Option<HostItem>,
        host: String,
        pick: Option<super::DraftTo>,
        result: Result<client_core::wire::types::Session, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = match result {
            Ok(session) => session,
            Err(why) => {
                let _ = self.with_well(well, |this| this.failure = Some(why));
                match pick {
                    Some(pick) => self.draft_to = Some(super::DraftTo { state: super::Moving::Failed, send: false, ..pick }),
                    // (another picked meanwhile: that one's tried)
                    None => { self.bind_pick(&old); self.follow_pick(cx); }
                }
                return;
            }
        };
        if let Some((parent, _)) = &child && self.child_drafts.parent(&old).as_ref() != Some(parent) { return; }
        // (something sent in it meanwhile, by a call say: it stays)
        if self.outbox.iter().any(|m| matches!(&m.to, client_core::outbox::To::Chat(c) if *c == old))
            || self.network.read(|app| app.hosts.remotes.get(&old.host)
                .and_then(|r| r.chats.iter().find(|c| c.id == old.id)).is_some_and(|c| c.draft != Some(true)))
        {
            return;
        }
        let chat = HostItem { host, id: session.id };
        self.bind_pick(&chat);
        let text = self.with_chat_well(&old, |this| {
            this.draft_put.clone().map(Into::into).unwrap_or_else(|| this.composer.read(cx).value())
        }).unwrap_or_else(|| self.drafts.get(&old).cloned().unwrap_or_default());
        self.carried_children.remove(&old);
        self.carried_children.insert(chat.clone());
        let parent = child.map(|(parent, mut next)| {
            next.chat = chat.clone();
            self.child_drafts.remember(parent.clone(), next);
            parent
        });
        client_core::chat::transfer_draft(&mut self.drafts, &mut self.attachments, &old, &chat, text);
        self.voice.moved(&old, &chat);
        if well != self.active_well() {
            // (another well clicked meanwhile: this one's chat changed where it is, its box as it stands)
            let _ = self.with_well(well, |this| {
                if this.view.selected_chat != from { return; }
                this.leave_draft(cx);
                this.view.selected_chat = Some(chat.clone());
                this.history = std::rc::Rc::new(client_core::history::ChatHistory::default());
                this.history_key = None;
                this.reshape(None);
            });
            self.drafts.remove(&old);
            return self.refresh(cx);
        }
        if self.view.selected_chat == from {
            if parent.is_some() {
                self.pending_parent = parent;
                self.pending_chat = Some(chat.clone());
            }
            // (the chat open moved: a page over it, the Inbox or an aside, stays)
            let over = (from.as_ref() == Some(&old)).then(|| (self.view.inbox_open, self.aside));
            self.open_chat(chat, window, cx);
            if let Some(over) = over { (self.view.inbox_open, self.aside) = over; }
            self.drafts.remove(&old);
            if pick.is_some_and(|p| p.send) { self.send(window, cx); }
        }
    }
}
