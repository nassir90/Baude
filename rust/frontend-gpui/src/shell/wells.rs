//! The chat well, more than once in a window (owner, 2026-12-13: "simply allowing the main well to exist in multiple
//! places in a single window", in place of the chat panes' parallel implementation): each pane a real chat well
//! (transcript, box with attachments and voice, status line with its working dots and context, end lines, sign-in),
//! one of them active. The active well's state is the window's own (Shell's fields, as ever: the top bar, the right
//! panel and the left bar's highlight follow it); every other well keeps its state here, and is drawn and refreshed by
//! the same code with its state swapped in for the while (draw_well, with_well), focus-only work (marking seen,
//! telling the desktop, the host's draft) skipped. Clicking or focusing a well makes it the active one.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
    sync::Arc,
};

use client_core::{
    history::{ChatBlock, ChatHistory},
    state::HostItem,
};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ListAlignment,
    ListState, ParentElement, Styled, Window, div, px,
};
use gpui_kit::input::InputState;

use super::{Shell, chat_select, find, host_draft, markdown_input, palette, view::Metrics};

/// The window's own well (its chat's place when it isn't split).
pub(super) const MAIN: usize = 0;

/// A well's own state: what the window's fields hold while it's the active one.
pub(super) struct Well {
    /// Which well this is (MAIN, or a split's): moves with the slot, not the state.
    pub id: usize,
    /// The frame window it's in (None: the Baude window's).
    pub frame: Option<u64>,
    selected_chat: Option<HostItem>,
    history: Rc<ChatHistory>,
    history_key: Option<HostItem>,
    list: ListState,
    arcs: Vec<Arc<ChatBlock>>,
    shown: Rc<Vec<Arc<ChatBlock>>>,
    shown_keys: Rc<Vec<usize>>,
    attached: Option<HostItem>,
    composer: Entity<InputState>,
    host_draft: Option<host_draft::HostDraft>,
    draft_put: Option<String>,
    draft_putting: Option<String>,
    draft_sent: Option<String>,
    find: Option<find::Find>,
    dots: RefCell<client_core::dots::DotsClock>,
    chat_sel: Option<chat_select::ChatSel>,
    at_list: Option<palette::AtList>,
    slash_list: Option<palette::SlashList>,
    fetching_older: BTreeSet<(HostItem, u64)>,
    continuing: Option<HostItem>,
    cancelling: Option<HostItem>,
    applied_code_max: Cell<Option<f32>>,
    queued_seen: RefCell<(usize, Vec<(String, String)>)>,
    chat_focus: FocusHandle,
}

impl Shell {
    /// A well's state and the window's traded (the active one's in the window, the other's in the well).
    fn trade(&mut self, w: &mut Well) {
        use std::mem::swap;
        swap(&mut self.view.selected_chat, &mut w.selected_chat);
        swap(&mut self.history, &mut w.history);
        swap(&mut self.history_key, &mut w.history_key);
        swap(&mut self.list, &mut w.list);
        swap(&mut self.arcs, &mut w.arcs);
        swap(&mut self.shown, &mut w.shown);
        swap(&mut self.shown_keys, &mut w.shown_keys);
        swap(&mut self.attached, &mut w.attached);
        swap(&mut self.composer, &mut w.composer);
        swap(&mut self.host_draft, &mut w.host_draft);
        swap(&mut self.draft_put, &mut w.draft_put);
        swap(&mut self.draft_putting, &mut w.draft_putting);
        swap(&mut self.draft_sent, &mut w.draft_sent);
        swap(&mut self.find, &mut w.find);
        swap(&mut self.dots, &mut w.dots);
        swap(&mut self.chat_sel, &mut w.chat_sel);
        swap(&mut self.at_list, &mut w.at_list);
        swap(&mut self.slash_list, &mut w.slash_list);
        swap(&mut self.fetching_older, &mut w.fetching_older);
        swap(&mut self.continuing, &mut w.continuing);
        swap(&mut self.cancelling, &mut w.cancelling);
        swap(&mut self.applied_code_max, &mut w.applied_code_max);
        swap(&mut self.queued_seen, &mut w.queued_seen);
        swap(&mut self.chat_focus, &mut w.chat_focus);
    }

    /// f run with well id's state in the window's place (the active one's: as it is), then traded back.
    pub(super) fn with_well<R>(&mut self, id: usize, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        if id == self.active_well {
            return Some(f(self));
        }
        let at = self.wells.iter().position(|w| w.id == id)?;
        let mut well = self.wells.remove(at);
        self.trade(&mut well);
        let inactive = std::mem::replace(&mut self.drawing_inactive, true);
        let done = f(self);
        self.drawing_inactive = inactive;
        self.trade(&mut well);
        self.wells.insert(at, well);
        Some(done)
    }

    /// The chat a well's to show: named (its session id, or a title it contains), else the window's own.
    pub(super) fn chat_named(&self, named: Option<&str>) -> Result<HostItem, String> {
        let selected = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
        self.network.read(|app| client_core::chat_tiles::named(app, selected.as_ref(), named))
    }

    /// The chat a well shows (the active one's: the window's).
    pub(super) fn well_chat(&self, id: usize) -> Option<HostItem> {
        if id == self.active_well {
            return self.view.selected_chat.clone();
        }
        self.wells.iter().find(|w| w.id == id).and_then(|w| w.selected_chat.clone())
    }

    /// A new well showing chat (in frame, or the Baude window's panes): its id. Its box holds the chat's draft;
    /// attached and read as the window refreshes.
    pub(super) fn new_well(&mut self, chat: Option<HostItem>, frame: Option<u64>, window: &mut Window, cx: &mut Context<Self>) -> usize {
        self.well_seq += 1;
        let id = self.well_seq;
        let composer = self.make_composer(window, cx);
        if let Some(draft) = chat.as_ref().and_then(|c| self.drafts.get(c)).cloned() {
            composer.update(cx, |input, cx| input.set_value(draft, window, cx));
        }
        self.wells.push(Well {
            id,
            frame,
            selected_chat: chat,
            history: Rc::new(ChatHistory::default()),
            history_key: None,
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            arcs: Vec::new(),
            shown: Rc::default(),
            shown_keys: Rc::default(),
            attached: None,
            composer,
            host_draft: None,
            draft_put: None,
            draft_putting: None,
            draft_sent: None,
            find: None,
            dots: RefCell::default(),
            chat_sel: None,
            at_list: None,
            slash_list: None,
            fetching_older: BTreeSet::new(),
            continuing: None,
            cancelling: None,
            applied_code_max: Cell::new(None),
            queued_seen: RefCell::default(),
            chat_focus: cx.focus_handle(),
        });
        self.refresh(cx);
        id
    }

    /// The message box a well writes in: Enter a new line, ⌘↵ sends, typing kept by the chat's host (only the active
    /// well's box acts: another's is the active one's once it's clicked).
    pub(super) fn make_composer(&self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let composer = cx.new(|cx| InputState::new(window, cx).auto_grow(1, 10).styled(markdown_input::styler()));
        Self::watch_composer(&composer, window, cx);
        composer
    }

    /// Well id made the active one: its chat the window's open chat (the top bar, the right panel and the left bar's
    /// highlight following it). Its box given the cursor if focus is true.
    pub(super) fn activate_well(&mut self, id: usize, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if id == self.active_well {
            return;
        }
        let Some(at) = self.wells.iter().position(|w| w.id == id) else { return };
        // (the one left: its box kept by its host now, as a chat left is)
        self.leave_draft(cx);
        let mut well = self.wells.remove(at);
        let (left_id, left_frame) = (self.active_well, self.active_frame);
        self.trade(&mut well);
        self.active_frame = well.frame;
        self.active_well = id;
        well.id = left_id;
        well.frame = left_frame;
        self.wells.insert(at, well);
        // (what belonged to the chat left: a page over it, its pictures stepped through, an error said under it)
        self.aside = None;
        self.view.inbox_open = false;
        self.lightbox = None;
        self.failure = None;
        if focus {
            self.focus_box = true;
        }
        self.refresh(cx);
        let _ = window;
        cx.notify();
    }

    /// Every other well's chat read as the window's is (its transcript taken in, kept attached).
    pub(super) fn refresh_wells(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<usize> = self.wells.iter().map(|w| w.id).collect();
        for id in ids {
            self.with_well(id, |this| {
                this.take_history();
                this.keep_attached(cx);
            });
        }
    }

    /// The wells in frame (None: the Baude window's), the window's own (MAIN) left out.
    pub(super) fn wells_in(&self, frame: Option<u64>) -> Vec<usize> {
        let mut ids: Vec<usize> = self.wells.iter().filter(|w| w.frame == frame && w.id != MAIN).map(|w| w.id).collect();
        if self.active_frame == frame && self.active_well != MAIN {
            ids.push(self.active_well);
        }
        ids
    }

    /// A well gone (its pane closed, its frame closed): its chat let go of (detached once no well has it).
    pub(super) fn drop_well(&mut self, id: usize, cx: &mut Context<Self>) {
        if id == MAIN {
            return;
        }
        if id == self.active_well {
            // (the active one closed: the window's own well active again)
            if let Some(at) = self.wells.iter().position(|w| w.id == MAIN) {
                let mut well = self.wells.remove(at);
                self.leave_draft(cx);
                self.trade(&mut well);
                self.active_well = MAIN;
                self.active_frame = None;
                well.id = id;
                self.wells.insert(at, well);
            }
        }
        let Some(at) = self.wells.iter().position(|w| w.id == id) else { return };
        let mut well = self.wells.remove(at);
        if let Some(chat) = well.attached.take()
            && super::held_attach(&chat, -1) == 0
            && let Some(client) = self.network.client(&chat.host)
        {
            self.runtime.spawn(async move {
                let _ = client.detach_chat(&chat.id).await;
            });
        }
        self.refresh(cx);
    }

    /// A well drawn: the active one as the window's chat is, another with its state swapped in (the same code), each
    /// made the active one by a press in it.
    pub(super) fn draw_well(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = Rc::clone(&self.skin);
        let metrics = Metrics::of(&self.package);
        let drawn = self
            .with_well(id, |this| this.chat(&skin, metrics, window, cx).into_any_element())
            .unwrap_or_else(|| div().into_any_element());
        div()
            .id(("well", id))
            .flex()
            .flex_1()
            .min_h_0()
            .min_w(px(MIN_WIDTH))
            .size_full()
            .capture_any_mouse_down(cx.listener(move |this, _, window, cx| this.activate_well(id, true, window, cx)))
            .child(drawn)
            .into_any_element()
    }
}

/// A well's narrowest: its box's buttons' width, about 116 px (as GTK's: not none, its other parts clip at its edge
/// rather than hold it open).
pub(super) const MIN_WIDTH: f32 = 116.;
