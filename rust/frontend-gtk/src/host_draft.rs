//! The open chat's box kept by its host (boxdraft.py's BoxDraft, client_core::boxdraft: the same on every head that
//! shows it, on any machine, as GPUI's, the Python app's and the phone's are): what's typed saved to the host a moment
//! after typing stops, at once as a send empties the box and as the chat's left; another head's typing put in as it
//! comes. client_core::boxdraft decides all of that; this gives it GTK's box, the chat's host and glib's timers.

use std::{cell::Cell, rc::Rc, time::Duration};

use client_core::{
    boxdraft::{BoxDraft, Draft, Flight, Io},
    state::HostItem,
    wire::types::{DraftSave, DraftSaved},
};
use gtk::{glib, prelude::*};
use gtk4 as gtk;

use crate::app::Shell;

/// The open chat's box's draft.
pub struct HostDraft {
    item: HostItem,
    /// Which opening this is (each its own): a save's answer or a timer of an earlier one finds it changed.
    id: u64,
    draft: BoxDraft,
    /// The host's draft as last seen: one that's changed came from another head (BoxDraft::came).
    seen: Option<Draft>,
    /// Whether its host could keep it as last looked: one that's back has what was typed meanwhile (reattached).
    hosted: bool,
    timer: Option<glib::SourceId>,
    retry: Option<glib::SourceId>,
}

thread_local! {
    /// Text being put in the box by BoxDraft (or a send emptying it): not typing.
    static PUTTING: Cell<bool> = const { Cell::new(false) };
    static OPENINGS: Cell<u64> = const { Cell::new(0) };
    static SENDS: Cell<u64> = const { Cell::new(0) };
    /// Typed in the open chat's box before its host kept it (the chat not attached yet): saved to it as it opens,
    /// not replaced by its draft.
    static TYPED_UNKEPT: Cell<bool> = const { Cell::new(false) };
}

/// What BoxDraft asks of the box and its host while it has them, done once it's let go of them.
struct Effects {
    buffer: gtk::TextBuffer,
    hosted: bool,
    saves: Vec<(DraftSave, Flight)>,
    timers: Vec<(bool, Option<u32>)>,
}

impl Io for Effects {
    fn read(&self) -> String {
        // (its Markdown: the box's bullets "-" again, as every head and the phone keep it)
        client_core::markdown_box::to_markdown(&self.buffer.text(&self.buffer.start_iter(), &self.buffer.end_iter(), true))
    }

    fn caret(&self) -> [usize; 2] {
        let (a, b) = self.buffer.selection_bounds().unwrap_or_else(|| {
            let at = self.buffer.iter_at_mark(&self.buffer.get_insert());
            (at, at)
        });
        [a.offset().max(0) as usize, b.offset().max(0) as usize]
    }

    fn put(&mut self, text: &str, caret: Option<[usize; 2]>) {
        let was = PUTTING.replace(true);
        self.buffer.set_text(text);
        PUTTING.set(was);
        let end = text.chars().count();
        let [a, b] = caret.unwrap_or([end, end]).map(|c| c.min(end) as i32);
        let (a, b) = (self.buffer.iter_at_offset(a), self.buffer.iter_at_offset(b));
        self.buffer.select_range(&a, &b);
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

/// The host's draft of a chat's box, as the network has it now.
fn hosted_draft(shell: &Shell, item: &HostItem) -> Option<Draft> {
    shell.network.read(|app| {
        let kept = app.hosts.remotes.get(&item.host)?.chat_drafts.get(&item.id).cloned().flatten()?;
        Some(Draft::from_wire(&kept))
    })
}

/// BoxDraft given the box and its host, then what it asked for done: saves sent, timers started.
fn with_draft(shell: &Rc<Shell>, act: impl FnOnce(&mut BoxDraft, &mut Effects)) {
    let mut act = Some(act);
    with_draft_dyn(shell, &mut |draft, io| {
        if let Some(act) = act.take() {
            act(draft, io)
        }
    });
}

/// with_draft's body, not generic: its answers and timers call with_draft again, each with a closure of its own.
fn with_draft_dyn(shell: &Rc<Shell>, act: &mut dyn FnMut(&mut BoxDraft, &mut Effects)) {
    let mut slot = shell.host_draft.borrow_mut();
    let Some(hd) = slot.as_mut() else { return };
    let (item, id) = (hd.item.clone(), hd.id);
    let mut io = Effects {
        buffer: shell.chat().input.buffer(),
        hosted: shell.network.client(&item.host).is_some(),
        saves: Vec::new(),
        timers: Vec::new(),
    };
    act(&mut hd.draft, &mut io);
    let Effects { saves, timers, .. } = io;
    for (retry, ms) in timers {
        let old = if retry { hd.retry.take() } else { hd.timer.take() };
        if let Some(old) = old {
            old.remove();
        }
        let Some(ms) = ms else { continue };
        let weak = Rc::downgrade(shell);
        let source = glib::timeout_add_local_once(Duration::from_millis(ms.into()), move || {
            let Some(shell) = weak.upgrade() else { return };
            {
                let mut slot = shell.host_draft.borrow_mut();
                let Some(hd) = slot.as_mut().filter(|hd| hd.id == id) else { return };
                // (fired: its id spent, not removed again)
                if retry {
                    hd.retry = None;
                } else {
                    hd.timer = None;
                }
            }
            with_draft(&shell, |draft, io| if retry { draft.retry_due(io) } else { draft.due(io) });
        });
        if retry {
            hd.retry = Some(source);
        } else {
            hd.timer = Some(source);
        }
    }
    drop(slot);
    for (message, flight) in saves {
        // (its host gone meanwhile: answered as one that couldn't be given, so the draft isn't left waiting on it)
        let Some(client) = shell.network.client(&item.host) else {
            let shell = shell.clone();
            glib::idle_add_local_once(move || {
                if current(&shell, id) {
                    with_draft(&shell, move |draft, io| draft.done(io, flight, None));
                }
            });
            continue;
        };
        let task = tokio::spawn(async move { client.call_or_error::<DraftSave, DraftSaved>(&message).await });
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            let reply = task.await.ok().and_then(Result::ok);
            let Some(shell) = weak.upgrade() else { return };
            if current(&shell, id) {
                with_draft(&shell, |draft, io| draft.done(io, flight, reply.as_ref()));
            }
        });
    }
}

fn current(shell: &Shell, id: u64) -> bool {
    shell.host_draft.borrow().as_ref().is_some_and(|hd| hd.id == id)
}

/// The open chat's box kept by its host: opened as the chat's open on its host and attached (its draft put in, or
/// what's in the box saved to it), the last one's saved and let go of; another head's draft taken in as it comes.
/// Called as the window's state is read.
pub fn keep(shell: &Rc<Shell>) {
    let open = shell.view.borrow().selected_chat.clone().filter(|c| !c.host.is_empty());
    let kept = shell.host_draft.borrow().as_ref().map(|hd| hd.item.clone());
    if kept != open {
        leave(shell);
        let Some(item) = open else { return };
        // (opened once the chat's attached: its host's draft known by then, not taken for none and the box's text
        // saved over it)
        if !shell.network.read(|app| app.hosts.remotes.get(&item.host).is_some_and(|r| r.attached.contains_key(&item.id))) {
            return;
        }
        let seen = hosted_draft(shell, &item);
        let id = OPENINGS.replace(OPENINGS.get() + 1);
        let hosted = shell.network.client(&item.host).is_some();
        *shell.host_draft.borrow_mut() =
            Some(HostDraft { draft: BoxDraft::new("session", item.id.clone()), item, id, seen: seen.clone(), hosted, timer: None, retry: None });
        let dirty = TYPED_UNKEPT.replace(false);
        with_draft(shell, |draft, io| draft.open(io, seen, dirty, 0, ""));
        return;
    }
    // (another head's save: put in, unless what's typed here hasn't been taken yet)
    let Some(item) = open else { return };
    let now = hosted_draft(shell, &item);
    let hosted = shell.network.client(&item.host).is_some();
    let (back, changed) = {
        let mut slot = shell.host_draft.borrow_mut();
        let Some(hd) = slot.as_mut() else { return };
        let back = hosted && !hd.hosted;
        hd.hosted = hosted;
        let changed = hd.seen != now;
        hd.seen = now.clone();
        (back, changed)
    };
    if back {
        // (its host back: what was typed while it was away saved to it, else its draft if it's had a write since)
        with_draft(shell, |draft, io| draft.reattached(io, now));
    } else if changed {
        with_draft(shell, |draft, io| draft.came(io, now));
    }
}

/// The open chat's box let go of: what's typed in it saved now (before the box holds another chat's text).
pub fn leave(shell: &Rc<Shell>) {
    if shell.host_draft.borrow().is_none() {
        return;
    }
    with_draft(shell, |draft, io| {
        draft.flush(io);
        draft.close(io);
    });
    if let Some(hd) = shell.host_draft.borrow_mut().take() {
        for source in [hd.timer, hd.retry].into_iter().flatten() {
            source.remove();
        }
    }
}

/// The box's text changed: typing, unless BoxDraft put it there.
pub fn changed(shell: &Rc<Shell>) {
    if PUTTING.get() {
        return;
    }
    if shell.host_draft.borrow().is_none() {
        TYPED_UNKEPT.set(true);
        return;
    }
    with_draft(shell, |draft, io| draft.typed(io, None));
}

/// The box given another chat's text (its own kept here, or none): not typing, nothing for its host yet.
pub fn shown(shell: &Rc<Shell>, text: &str) {
    let was = PUTTING.replace(true);
    shell.chat().input.buffer().set_text(text);
    PUTTING.set(was);
    TYPED_UNKEPT.set(false);
}

/// The box emptied by a send: its host's draft emptied too, and the draft's next epoch started.
pub fn sent(shell: &Rc<Shell>) {
    let was = PUTTING.replace(true);
    shell.chat().input.buffer().set_text("");
    PUTTING.set(was);
    TYPED_UNKEPT.set(false);
    let id = send_id();
    with_draft(shell, |draft, io| draft.typed(io, Some(&id)));
}

fn send_id() -> String {
    let n = SENDS.replace(SENDS.get() + 1);
    format!("{}-{}-{n}", std::process::id(), glib::monotonic_time())
}

/// A send of a chat that's been left since (its box let go of, what was typed saved as it was): its host's draft
/// emptied by the send all the same, and its next epoch started, so the message doesn't come back in its box.
pub fn sent_away(shell: &Rc<Shell>, item: &HostItem) {
    let Some(client) = shell.network.client(&item.host) else { return };
    let epoch = hosted_draft(shell, item).map_or(0, |d| d.epoch);
    let message = DraftSave {
        op: client_core::wire::types::DraftSaveOp::Value,
        req: None,
        trace: None,
        session: Some(item.id.clone()),
        ask: None,
        text: String::new(),
        epoch: epoch.into(),
        sent: Some(Some(send_id())),
        head: Some(Some(format!("gtk-{}", std::process::id()))),
    };
    tokio::spawn(async move {
        let _ = client.call_or_error::<DraftSave, DraftSaved>(&message).await;
    });
}
