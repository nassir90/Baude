//! The open chat's box kept by its host (client_core::boxdraft: the same on every head that
//! shows it, on any machine, the phone too): what's typed saved to the host a moment after
//! typing stops, at once as a send empties the box and as the chat's left; another head's typing put in as it comes.
//! client_core::boxdraft decides all of that; this gives it GPUI's box, the chat's host and timers.

use std::time::Duration;

use client_core::{
    boxdraft::{BoxDraft, Draft, Flight, Io},
    state::HostItem,
    wire::types::{DraftSave, DraftSaved},
};
use gpui::{Context, Window};

use super::Shell;

/// The open chat's box's draft.
pub(super) struct HostDraft {
    item: HostItem,
    /// Which opening this is (each its own): a save's answer or a timer of an earlier one finds it changed.
    id: u64,
    draft: BoxDraft,
    /// The host's draft as last seen: one that's changed came from another head (BoxDraft::came).
    seen: Option<Draft>,
    /// Bumped each time a timer's set or cancelled: one that fires after finds it changed and does nothing.
    timer: u64,
    retry: u64,
}

/// What BoxDraft asks of the box and its host while it has them, done once it's let go of them.
struct Effects {
    text: String,
    hosted: bool,
    put: Option<String>,
    saves: Vec<(DraftSave, Flight)>,
    timers: Vec<(bool, Option<u32>)>,
}

impl Io for Effects {
    fn read(&self) -> String {
        self.put.clone().unwrap_or_else(|| self.text.clone())
    }

    fn caret(&self) -> [usize; 2] {
        let end = self.read().chars().count();
        [end, end]
    }

    fn put(&mut self, text: &str, _caret: Option<[usize; 2]>) {
        self.put = Some(text.to_owned());
    }

    fn hosted(&self) -> bool {
        self.hosted
    }

    fn save(&mut self, message: DraftSave, flight: Flight) {
        self.saves.push((message, flight));
    }

    fn timer(&mut self, ms: Option<u32>) {
        self.timers.push((false, ms));
    }

    fn retry(&mut self, ms: Option<u32>) {
        self.timers.push((true, ms));
    }
}

impl Shell {
    pub(super) fn pending_restart(&self) -> Option<(i64, String)> {
        self.host_draft.as_ref()?.draft.pending_restart()
    }

    /// A chat's draft as its host last told it: its epoch and text, what's typed since is told from.
    pub(super) fn draft_seen(&self, item: &HostItem) -> (i64, String) {
        self.hosted_draft(item).map(|d| (d.epoch, d.text)).unwrap_or_default()
    }

    /// The host's draft of a chat's box, as the network has it now.
    fn hosted_draft(&self, item: &HostItem) -> Option<Draft> {
        self.network.read(|app| {
            let kept = app.hosts.remotes.get(&item.host)?.chat_drafts.get(&item.id).cloned().flatten()?;
            Some(Draft::from_wire(&kept))
        })
    }

    /// BoxDraft given the box and its host, then what it asked for done: text it put in the box (put there as the
    /// window's next drawn: setting a box's text wants the window), saves sent, timers started.
    fn with_draft(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut BoxDraft, &mut Effects)) {
        let mut act = Some(act);
        self.with_draft_dyn(cx, &mut |draft, io| {
            if let Some(act) = act.take() {
                act(draft, io)
            }
        });
    }

    /// with_draft's body, not generic: its answers and timers call with_draft again, each with a closure of its own.
    fn with_draft_dyn(&mut self, cx: &mut Context<Self>, act: &mut dyn FnMut(&mut BoxDraft, &mut Effects)) {
        let Some(hd) = self.host_draft.as_mut() else { return };
        let (item, id) = (hd.item.clone(), hd.id);
        let text = self.draft_put.clone().unwrap_or_else(|| self.composer.read(cx).value().to_string());
        let mut io = Effects {
            text,
            hosted: !self.scene_no_draft && self.network.client(&item.host).is_some(),
            put: None,
            saves: Vec::new(),
            timers: Vec::new(),
        };
        act(&mut hd.draft, &mut io);
        let Effects { put, saves, timers, .. } = io;
        if let Some(put) = put {
            self.draft_put = Some(put);
            cx.notify();
        }
        for (message, flight) in saves {
            // (its host gone meanwhile: answered as one that couldn't be given, so the draft isn't left waiting on it)
            let Some(client) = self.network.client(&item.host) else {
                self.with_draft(cx, move |draft, io| draft.done(io, flight, None));
                continue;
            };
            let task = self.runtime.spawn(async move { client.call_or_error::<DraftSave, DraftSaved>(&message).await });
            cx.spawn(async move |weak, cx| {
                let reply = task.await.ok().and_then(Result::ok);
                let _ = weak.update(cx, |this, cx| {
                    if this.host_draft.as_ref().is_some_and(|hd| hd.id == id) {
                        this.with_draft(cx, |draft, io| draft.done(io, flight, reply.as_ref()));
                    }
                });
            })
            .detach();
        }
        for (retry, ms) in timers {
            let Some(hd) = self.host_draft.as_mut() else { break };
            let slot = if retry { &mut hd.retry } else { &mut hd.timer };
            *slot += 1;
            let generation = *slot;
            let Some(ms) = ms else { continue };
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(Duration::from_millis(ms.into())).await;
                let _ = weak.update(cx, |this, cx| {
                    let now = this.host_draft.as_ref().filter(|hd| hd.id == id).map(|hd| {
                        if retry { hd.retry } else { hd.timer }
                    });
                    if now == Some(generation) {
                        this.with_draft(cx, |draft, io| if retry { draft.retry_due(io) } else { draft.due(io) });
                    }
                });
            })
            .detach();
        }
    }

    /// The open chat's box kept by its host: opened as the chat's open on its host (its draft put in), the last
    /// one's saved and let go of; another head's draft taken in as it comes. Called as the window's state is read.
    pub(super) fn keep_draft(&mut self, cx: &mut Context<Self>) {
        let open = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
        if self.host_draft.as_ref().map(|hd| &hd.item) != open.as_ref() {
            self.leave_draft(cx);
            let Some(item) = open else { return };
            // (opened once the chat's attached: its host's draft known by then, not taken for none and the box's
            // text saved over it)
            if !self.network.read(|app| app.hosts.remotes.get(&item.host).is_some_and(|r| r.attached.contains_key(&item.id))) {
                return;
            }
            let seen = self.hosted_draft(&item);
            static OPENINGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = OPENINGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let carried = self.carried_children.remove(&item);
            let pending = super::app_dialogs::take_pending(&item);
            let dirty = carried || pending.is_some();
            let (epoch, base) = pending.unwrap_or_else(|| (seen.as_ref().map_or(0, |d| d.epoch), String::new()));
            self.host_draft = Some(HostDraft { draft: BoxDraft::new("session", item.id.clone()), item, id, seen: seen.clone(), timer: 0, retry: 0 });
            self.with_draft(cx, |draft, io| draft.open(io, seen, dirty, epoch, &base));
            return;
        }
        // (another head's save: put in, unless what's typed here hasn't been taken yet)
        let Some(item) = open else { return };
        let now = self.hosted_draft(&item);
        if self.host_draft.as_ref().is_some_and(|hd| hd.seen != now) {
            if let Some(hd) = self.host_draft.as_mut() {
                hd.seen = now.clone();
            }
            self.with_draft(cx, |draft, io| draft.came(io, now));
        }
    }

    /// The well's box is new's: the same chat, its host known by another id. What's unsaved in it still is.
    pub(super) fn draft_renamed(&mut self, old: &HostItem, new: &HostItem) {
        if let Some(hd) = self.host_draft.as_mut().filter(|hd| hd.item == *old) {
            hd.item = new.clone();
        }
    }

    /// The open chat's box let go of: what's typed in it saved now (before the box holds another chat's text).
    pub(super) fn leave_draft(&mut self, cx: &mut Context<Self>) {
        // Cancel even if the user switches back before formatting completes.
        self.report_copy = None;
        if self.host_draft.is_some() {
            self.with_draft(cx, |draft, io| {
                draft.flush(io);
                draft.close(io);
            });
            // (its text was this chat's: none of it put in the next one's box)
            self.draft_put = None;
        }
        self.host_draft = None;
    }

    /// Whether the open chat's box is kept by its host now.
    pub(super) fn host_draft_open(&self) -> bool {
        self.host_draft.is_some()
    }

    /// Something typed in the box (sent: the words a send just took out of it).
    pub(super) fn draft_typed(&mut self, sent: Option<&str>, cx: &mut Context<Self>) {
        self.with_draft(cx, |draft, io| draft.typed(io, sent));
    }

    /// Text BoxDraft put in the box, put there now the window's here; not counted as typed.
    pub(super) fn put_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.draft_put.take() else { return };
        if self.composer.read(cx).value() != text.as_str() {
            // (its change event, when it comes, known as this put, not typing)
            self.draft_putting = Some(text.clone());
            let composer = self.composer.clone();
            composer.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }
}
