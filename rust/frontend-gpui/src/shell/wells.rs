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
    panes::PaneId,
    state::HostItem,
    wells::WellId,
};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ListAlignment,
    ListState, ParentElement, Styled, Window, div, px,
};
use gpui_kit::input::InputState;

use super::{Shell, chat_select, host_draft, palette, view::Metrics};

/// The window's own well (its chat's place when it isn't split).
pub(super) const MAIN: WellId = 0;

/// A splice only makes sense against the rows the well previously
/// displayed. A changed backing count invalidates the measured ranges.
pub(super) fn splice_rows(list: &ListState, old: usize, new: usize, head: usize, tail: usize) {
    if list.item_count() != old || (head == 0 && tail == 0) {
        list.reset(new);
    } else {
        list.splice(head..old - tail, new - tail - head);
    }
}

/// The rows of blocks as they were, those now: only what's changed between what's the same at the start and at the end
/// (by identity) spliced.
pub(super) fn reshape_rows(list: &ListState, old: &[Arc<ChatBlock>], new: &[Arc<ChatBlock>]) {
    let head = old.iter().zip(new).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
    splice_rows(list, old.len(), new.len(), head, tail);
}

/// Rows made anew by reshape, an earlier page come in front: what's in sight stays, the same block counted from the end at
/// the same place, unless the list's following its end. (The splice alone slips where the first block held changed, a run
/// of calls joined across the page's edge.)
pub(super) fn keep_in_sight(list: &ListState, reshape: impl FnOnce()) {
    let (old, top, following) = (list.item_count(), list.logical_scroll_top(), list.is_following_tail());
    reshape();
    if !following && old > 0 {
        let item_ix = list.item_count().saturating_sub(old.saturating_sub(top.item_ix));
        list.scroll_to(gpui::ListOffset { item_ix, offset_in_item: top.offset_in_item });
    }
}

/// Whether a transcript's scrolled near its top, or doesn't fill its view (its newest page short: it's still following
/// its end then): the page before what's held is wanted.
pub(super) fn near_top(list: &ListState) -> bool {
    let unfilled = list.viewport_bounds().size.height > px(1.) && f32::from(list.max_offset_for_scrollbar().y) <= 1.;
    unfilled || !list.is_following_tail() && list.logical_scroll_top().item_ix <= 2
}

/// A well's own state: what the window's fields hold while it's the active one.
pub(super) struct Well {
    /// Which well this is (MAIN, or a split's): moves with the slot, not the state.
    pub id: WellId,
    /// The frame window it's in (None: the Baude window's).
    pub frame: Option<u64>,
    selected_chat: Option<HostItem>,
    history: Rc<ChatHistory>,
    history_key: Option<HostItem>,
    reading_pages: Option<(HostItem, Rc<()>)>,
    list: ListState,
    collapse_room: Option<CollapseRoom>,
    arcs: Vec<Arc<ChatBlock>>,
    shown: Rc<Vec<Arc<ChatBlock>>>,
    shown_keys: Rc<Vec<usize>>,
    revert_targets: Rc<std::collections::BTreeMap<usize, String>>,
    pub(super) attached: Option<HostItem>,
    showing: Option<super::showing::Showing>,
    composer: Entity<InputState>,
    host_draft: Option<host_draft::HostDraft>,
    draft_put: Option<String>,
    draft_putting: Option<String>,
    draft_sent: Option<String>,
    pub(super) find: Option<Entity<frontend_gpui::chat_find::ChatFind>>,
    dots: RefCell<client_core::dots::DotsClock>,
    chat_sel: Option<chat_select::ChatSel>,
    at_list: Option<palette::AtList>,
    slash_list: Option<palette::SlashList>,
    fetching_older: BTreeSet<(HostItem, u64)>,
    continuing: Option<HostItem>,
    cancelling: Option<HostItem>,
    applied_code_max: Cell<Option<f32>>,
    applied_room: Cell<Option<f32>>,
    queued_seen: RefCell<(usize, Vec<(String, String)>)>,
    chat_focus: FocusHandle,
    /// Its chat as its host lists it (its state, model, folder, context), what's gone wrong under it, its mesh cards'
    /// lines, its questions' forms, and whether a send of its is going.
    current: Option<client_core::wire::types::Session>,
    failure: Option<String>,
    mesh_lines: Rc<std::collections::HashMap<String, client_core::mesh_card::Line>>,
    questions: std::collections::HashMap<String, Rc<super::tool_cards::QuestionForm>>,
    pending: bool,
    reverting: Option<super::revert::Reverting>,
}

impl Well {
    /// An older page's fetch let go of (it failed after no well showed its chat any more).
    pub(super) fn forget_older(&mut self, key: &(HostItem, u64)) {
        self.fetching_older.remove(key);
    }
}

impl Shell {
    /// Inactive split panes retain their own measured item heights.
    pub(super) fn remeasure_wells(&self) {
        self.list.remeasure();
        for well in &self.wells {
            well.list.remeasure();
        }
    }

    /// Every pane's questions' forms, by the request that asked.
    pub(super) fn question_forms(&self) -> impl Iterator<Item = (&String, &Rc<super::tool_cards::QuestionForm>)> {
        self.questions.iter().chain(self.wells.iter().flat_map(|w| &w.questions))
    }

    /// The active well: its state the window's own.
    pub(super) fn active_well(&self) -> WellId {
        self.well_ids.active()
    }

    /// A well's state and the window's traded (the active one's in the window, the other's in the well).
    fn trade(&mut self, w: &mut Well) {
        use std::mem::swap;
        swap(&mut self.view.selected_chat, &mut w.selected_chat);
        swap(&mut self.history, &mut w.history);
        swap(&mut self.reading_pages, &mut w.reading_pages);
        swap(&mut self.history_key, &mut w.history_key);
        swap(&mut self.list, &mut w.list);
        swap(&mut self.collapse_room, &mut w.collapse_room);
        swap(&mut self.arcs, &mut w.arcs);
        swap(&mut self.shown, &mut w.shown);
        swap(&mut self.shown_keys, &mut w.shown_keys);
        swap(&mut self.revert_targets, &mut w.revert_targets);
        swap(&mut self.attached, &mut w.attached);
        swap(&mut self.showing, &mut w.showing);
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
        swap(&mut self.applied_room, &mut w.applied_room);
        swap(&mut self.queued_seen, &mut w.queued_seen);
        swap(&mut self.chat_focus, &mut w.chat_focus);
        swap(&mut self.frame.current, &mut w.current);
        swap(&mut self.failure, &mut w.failure);
        swap(&mut self.mesh_lines, &mut w.mesh_lines);
        swap(&mut self.questions, &mut w.questions);
        swap(&mut self.pending, &mut w.pending);
        swap(&mut self.reverting, &mut w.reverting);
    }

    /// f run with well id's state in the window's place (the active one's: as it is), then traded back.
    pub(super) fn with_well<R>(&mut self, id: WellId, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        if id == self.active_well() {
            let was = std::mem::replace(&mut self.drawing_well, id);
            let done = f(self);
            self.drawing_well = was;
            return Some(done);
        }
        let at = self.wells.iter().position(|w| w.id == id)?;
        let mut well = self.wells.remove(at);
        self.trade(&mut well);
        let inactive = std::mem::replace(&mut self.drawing_inactive, true);
        let was = std::mem::replace(&mut self.drawing_well, id);
        let done = f(self);
        self.drawing_well = was;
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

    /// f run with the state of the well that shows chat (the active one first), if one does.
    pub(super) fn with_chat_well<R>(&mut self, chat: &HostItem, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let id = self.well_for_chat(chat)?;
        self.with_well(id, f)
    }

    pub(super) fn well_for_chat(&self, chat: &HostItem) -> Option<WellId> {
        if self.view.selected_chat.as_ref() == Some(chat) {
            return Some(self.active_well());
        }
        self.wells.iter().find(|w| w.selected_chat.as_ref() == Some(chat)).map(|w| w.id)
    }

    /// chat's history as each well that shows it has it.
    pub(super) fn histories_of(&self, chat: &HostItem) -> impl Iterator<Item = &ChatHistory> {
        self.wells.iter().filter(move |w| w.selected_chat.as_ref() == Some(chat)).map(|w| w.history.as_ref())
            .chain((self.view.selected_chat.as_ref() == Some(chat)).then(|| self.history.as_ref()))
    }

    /// Whether chat's being cut back: what's sent to it waits (revert.rs).
    pub(super) fn revert_going(&self, chat: &HostItem) -> bool {
        self.cutting.iter().any(|(c, _)| c == chat)
    }

    /// The revert by this message over, made or refused: no longer waited for, nor shown in any well.
    pub(super) fn revert_over(&mut self, uuid: &Rc<str>) {
        self.cutting.retain(|(_, u)| !Rc::ptr_eq(u, uuid));
        for r in self.wells.iter_mut().map(|w| &mut w.reverting).chain([&mut self.reverting]) {
            if r.as_ref().is_some_and(|r| Rc::ptr_eq(&r.uuid, uuid)) { *r = None; }
        }
    }

    pub(super) fn has_well(&self, id: WellId) -> bool {
        id == self.active_well() || self.wells.iter().any(|w| w.id == id)
    }

    /// The chat a well shows (the active one's: the window's).
    pub(super) fn well_chat(&self, id: WellId) -> Option<HostItem> {
        if id == self.active_well() {
            return self.view.selected_chat.clone();
        }
        self.wells.iter().find(|w| w.id == id).and_then(|w| w.selected_chat.clone())
    }

    /// A new well showing chat (in frame, or the Baude window's panes): its id. Its box holds the chat's draft;
    /// attached and read as the window refreshes.
    pub(super) fn new_well(&mut self, chat: Option<HostItem>, frame: Option<u64>, window: &mut Window, cx: &mut Context<Self>) -> WellId {
        let id = self.well_ids.add();
        let composer = self.make_composer(window, cx);
        if let Some(draft) = chat.as_ref().and_then(|c| self.drafts.get(c)).cloned() {
            composer.update(cx, |input, cx| input.set_value(draft, window, cx));
        }
        Self::activate_on_focus(&composer, id, window, cx);
        // (its context usage asked of its host, as the open chat's is: its status line's meter)
        if let Some(item) = chat.clone()
            && let Some(client) = self.network.client(&item.host)
        {
            self.runtime.spawn(async move {
                let _ = client.control(&item.id, &client_core::chat::ControlRequest::GetContextUsage).await;
            });
        }
        self.wells.push(Well {
            id,
            frame,
            selected_chat: chat,
            history: Rc::new(ChatHistory::default()),
            history_key: None,
            reading_pages: None,
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            collapse_room: None,
            arcs: Vec::new(),
            shown: Rc::default(),
            shown_keys: Rc::default(),
            revert_targets: Rc::default(),
            attached: None,
            showing: None,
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
            applied_room: Cell::new(None),
            queued_seen: RefCell::default(),
            chat_focus: cx.focus_handle(),
            current: None,
            failure: None,
            mesh_lines: Rc::default(),
            questions: Default::default(),
            pending: false,
            reverting: None,
        });
        self.refresh(cx);
        id
    }

    /// The message box a well writes in: Enter a new line, ⌘↵ sends, typing kept by the chat's host (only the active
    /// well's box acts: another's is the active one's once it's clicked).
    pub(super) fn make_composer(&self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let composer = cx.new(|cx| frontend_gpui::message_box::dress(InputState::new(window, cx), 10));
        Self::watch_composer(&composer, window, cx);
        composer
    }

    /// A well's box focused however (a press, Tab, a shortcut): its well made the active one.
    pub(super) fn activate_on_focus(composer: &Entity<InputState>, id: WellId, window: &mut Window, cx: &mut Context<Self>) {
        let handle = gpui::Focusable::focus_handle(composer.read(cx), cx);
        cx.on_focus_in(&handle, window, move |this, window, cx| this.activate_well(id, false, window, cx)).detach();
    }

    /// Well id made the active one: its chat the window's open chat (the top bar, the right panel and the left bar's
    /// highlight following it). Its box given the cursor if focus is true.
    pub(super) fn activate_well(&mut self, id: WellId, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        // (its pane the one with the keys, whichever had them: a terminal's, a browser's; its box given them if focus)
        let other = self.quad.as_ref().is_some_and(|q| q.active != PaneId::Chat(id));
        self.pane_active(PaneId::Chat(id), cx);
        if id == self.active_well() {
            self.focus_box |= focus && other;
            return;
        }
        let Some(at) = self.wells.iter().position(|w| w.id == id) else { return };
        self.cancel_jump(cx);
        // (the one left: its box kept by its host now, and as its chat's draft, as a chat left is)
        self.leave_draft(cx);
        if let Some(chat) = self.view.selected_chat.clone() {
            let text = self.composer.read(cx).value();
            self.drafts.insert(chat, text);
        }
        // (what the window measured for the chat left, asked again for this one's)
        self.known_agents.clear();
        let mut well = self.wells.remove(at);
        let (left_id, left_frame) = (self.active_well(), self.active_frame);
        self.trade(&mut well);
        self.active_frame = well.frame;
        // (a press that took the focus from the box of the chat left, or another's: not given back to it)
        let box_focus = gpui::Focusable::focus_handle(self.composer.read(cx), cx).downgrade();
        self.pressed_from.take_if(|f| *f != box_focus);
        self.well_ids.activate(id);
        well.id = left_id;
        well.frame = left_frame;
        self.wells.insert(at, well);
        // (in the Baude window: what was over the chat left goes (a page, its pictures stepped through), its box given
        // the cursor; a frame's well leaves the Baude window as it is)
        if self.active_frame.is_none() {
            self.aside = None;
            self.view.inbox_open = false;
            self.lightbox_left(None);
            if focus {
                self.focus_box = true;
            }
        }
        self.refresh(cx);
        let _ = window;
        cx.notify();
    }

    /// Every other well's chat read as the window's is (its transcript taken in, kept attached).
    pub(super) fn refresh_wells(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<WellId> = self.wells.iter().map(|w| w.id).collect();
        for id in ids {
            self.with_well(id, |this| {
                // (watched for its turns' news, as the open chat is: said as the window's own are)
                if let Some(item) = this.view.selected_chat.clone() {
                    let watch = &mut this.turn_watch;
                    this.network.read(|app| watch.watch(app, &item));
                }
                // (its chat as its host lists it, as refresh finds the window's)
                this.frame.current = this.view.selected_chat.clone().and_then(|chat| {
                    this.network.read(|state| {
                        let remote = state.hosts.remotes.get(&chat.host)?;
                        remote.chats.iter().find(|row| row.id == chat.id).cloned().or_else(|| remote.attached.get(&chat.id)?.session.clone())
                    })
                });
                this.follow_end_lines();
                this.take_history(id, cx);
                this.keep_attached(cx);
                this.follow_lost(cx);
            });
        }
    }

    /// The wells in frame (None: the Baude window's), the window's own (MAIN) left out.
    pub(super) fn wells_in(&self, frame: Option<u64>) -> Vec<WellId> {
        let mut ids: Vec<WellId> = self.wells.iter().filter(|w| w.frame == frame && w.id != MAIN).map(|w| w.id).collect();
        if self.active_frame == frame && self.active_well() != MAIN {
            ids.push(self.active_well());
        }
        ids
    }

    /// A well gone (its pane closed, its frame closed): its chat let go of (detached once no well has it).
    pub(super) fn drop_well(&mut self, id: WellId, cx: &mut Context<Self>) {
        if id == MAIN {
            return;
        }
        if id == self.active_well() {
            // (the active one closed: the window's own well active again)
            if let Some(at) = self.wells.iter().position(|w| w.id == MAIN) {
                let mut well = self.wells.remove(at);
                self.leave_draft(cx);
                self.trade(&mut well);
                self.well_ids.activate(MAIN);
                let frame = self.active_frame.take();
                self.aside = None;
                self.lightbox_left(frame);
                well.id = id;
                self.wells.insert(at, well);
            }
        }
        let Some(at) = self.wells.iter().position(|w| w.id == id) else { return };
        let mut well = self.wells.remove(at);
        let _ = self.well_ids.remove(id);
        if let Some(chat) = well.attached.take() {
            super::leave_chat(&chat, &self.network, self.runtime.handle());
        }
        self.refresh(cx);
    }

    /// A well drawn: the active one as the window's chat is, another with its state swapped in (the same code), each
    /// made the active one by a press in it.
    pub(super) fn draw_well(&mut self, id: WellId, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = Rc::clone(&self.skin);
        let metrics = Metrics::of(&self.package).with_text_scale(&self.area.settings);
        let drawn = self
            .with_well(id, |this| {
                let drawn = this.chat(&skin, metrics, window, cx).into_any_element();
                // (another well's older pages fetched as it's scrolled to its top, as the window's are as it's drawn)
                if this.drawing_inactive {
                    this.older_if_near_top(cx);
                }
                drawn
            })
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

/// The chat held where it is after something in it closed near its end: nothing above may slide down to fill the space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CollapseRoom {
    /// Padding kept under the last row, a whole number of px once measured (never less than what's needed).
    pub room: f32,
    /// How far the chat was scrolled as it closed: a reader above it since has left the end.
    pub from: f32,
    /// How far it's been scrolled since, the furthest up.
    pub anchor: f32,
    /// Measured since something last opened or closed: what grows from here on is new text.
    pub settled: bool,
}

/// What becomes of the held chat now it's laid out.
#[derive(Debug, PartialEq)]
pub(super) enum Held {
    Still(CollapseRoom),
    /// New text has used the space up with the reader still at the end: followed again.
    Follow,
    Done,
}

impl CollapseRoom {
    /// top: how far it's scrolled now. gap: from the last row's foot to the window's, less the list's own inset (None:
    /// the last row isn't laid out).
    pub fn next(self, top: f32, gap: Option<f32>) -> Held {
        if top <= 0. {
            return Held::Done;
        }
        // (a px down at most: the room's rounding up)
        let grown = if self.settled && top > self.from - 0.5 { Held::Follow } else { Held::Done };
        // (the last row pushed out of sight: more than the window's worth came)
        let Some(gap) = gap else { return grown };
        let left = gap - (top - self.anchor).max(0.);
        // (within a px of the end still counts as at it, as GPUI has it: let go there, GPUI would snap to the end)
        if left > -1. {
            return Held::Still(Self { room: left.max(0.).ceil(), anchor: top.min(self.anchor), settled: true, ..self });
        }
        grown
    }
}

#[cfg(test)]
mod room_tests {
    use super::*;

    #[test]
    fn a_part_of_a_px_at_the_end_is_held_till_text_comes() {
        let closed = CollapseRoom { room: 200., from: 500., anchor: 500., settled: false };
        for gap in [0.3, 0.7, -0.6, 40.2] {
            let Held::Still(held) = closed.next(500., Some(gap)) else { panic!("let go with {gap} left") };
            assert!(held.room >= gap && held.room.fract() == 0.);
            // (and stays as it is, frame after frame)
            assert_eq!(held.next(500., Some(gap)), Held::Still(held));
            assert_eq!(held.next(500., Some(gap - 60.)), Held::Follow);
            // (scrolled down into the rounding; more than a window's worth come at once)
            assert_eq!(held.next(500.9, Some(gap - 60.)), Held::Follow);
            assert_eq!(held.next(500., None), Held::Follow);
        }
    }

    #[test]
    fn a_reader_elsewhere_is_left_alone() {
        let closed = CollapseRoom { room: 200., from: 500., anchor: 500., settled: false };
        // (closed far from the end; scrolled up from it; something opened since; the last row out of sight)
        assert_eq!(closed.next(500., Some(-300.)), Held::Done);
        let held = CollapseRoom { room: 1., settled: true, ..closed };
        // (scrolled up a part of the space under it: held there, then left there as text comes)
        let Held::Still(up) = closed.next(500., Some(200.)) else { panic!("let go") };
        let Held::Still(up) = up.next(470., Some(170.)) else { panic!("let go as it's scrolled") };
        assert_eq!(up.next(470., Some(-130.)), Held::Done);
        assert_eq!(up.next(470., None), Held::Done);
        assert_eq!(held.next(470., Some(-29.7)), Held::Done);
        assert_eq!(CollapseRoom { settled: false, ..held }.next(500., Some(-60.)), Held::Done);
        assert_eq!(closed.next(500., None), Held::Done);
        assert_eq!(held.next(0., Some(3.)), Held::Done);
    }
}

#[cfg(test)]
mod row_tests {
    use super::*;

    #[test]
    fn well_rows_preserve_the_tail_across_paging_and_recover_a_stale_count() {
        let list = ListState::new(4, ListAlignment::Top, px(800.));
        list.scroll_to(gpui::ListOffset { item_ix: 2, offset_in_item: px(3.) });
        splice_rows(&list, 4, 16, 0, 4);
        assert_eq!(list.item_count(), 16);
        assert_eq!(list.logical_scroll_top().item_ix, 14);
        splice_rows(&list, 16, 15, 14, 1);
        assert_eq!(list.item_count(), 15);
        list.scroll_to(gpui::ListOffset { item_ix: 0, offset_in_item: px(0.) });
        list.scroll_to(gpui::ListOffset { item_ix: 14, offset_in_item: px(0.) });
        assert_eq!(list.logical_scroll_top().item_ix, 14);
        // The pane's source now has fewer rows than GPUI measured.
        splice_rows(&list, 3, 4, 2, 0);
        assert_eq!(list.item_count(), 4);
        splice_rows(&list, 12, 2, 0, 2);
        assert_eq!(list.item_count(), 2);
    }

    #[test]
    fn a_page_come_in_front_leaves_whats_in_sight_where_it_is() {
        let said = |text: &str| Arc::new(ChatBlock::Reply(text.into()));
        let (first, kept) = (said("cut in two"), [said("b"), said("c")]);
        let old: Vec<_> = [first].into_iter().chain(kept.clone()).collect();
        let new: Vec<_> = (0..5).map(|n| said(&n.to_string())).chain([said("whole")]).chain(kept).collect();
        // (at the block that changed, its other half come with the page)
        let list = ListState::new(3, ListAlignment::Top, px(800.));
        list.scroll_to(gpui::ListOffset { item_ix: 0, offset_in_item: px(7.) });
        keep_in_sight(&list, || reshape_rows(&list, &old, &new));
        let top = list.logical_scroll_top();
        assert_eq!((list.item_count(), top.item_ix, top.offset_in_item), (8, 5, px(7.)));
    }
}
