//! A subagent's transcript in a pane of its own (client_core::panes: PaneId::Subagent), whichever chat it's in, open or
//! not: read from its chat's host as the side panel's Subagents page reads one's (side_panel::work::Subagents), its
//! newest kept in sight till it's scrolled up. A subagent that's ended stays till its pane's closed.

use std::{
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    copy::say,
    desktop::chat_title,
    history::ChatBlock,
    panes::PaneId,
    side_panel::{rows::Mark, work::{self, Subagents}},
    state::HostItem,
    wire::types::Session,
};
use frontend_gpui::chat_find::{ChatFind, Scroller};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ListAlignment, ListState, ParentElement, Styled, Window,
    list, px,
};

use super::{
    Shell, md_links,
    view::{Metrics, clamp_width, column, transcript_item},
};

/// Its blocks' keys (what's opened in them is kept by) start here, a pane's this many past the last one's: none the
/// chats' or the side panel's.
const KEYS: usize = 100_000_000;
const KEYS_EACH: usize = 1_000_000;

pub(super) struct AgentPane {
    pub chat: HostItem,
    /// Its Agent call's id.
    pub call: String,
    /// Its task's, once that's known (kept as it ends): its transcript's file is named by it.
    task: Option<String>,
    files: Subagents,
    fetching: bool,
    /// How many reads have failed since one came, and when to ask again.
    failed: u32,
    again: Option<Instant>,
    /// What it was started for, as last listed.
    what: Option<String>,
    shown: Rc<Vec<Arc<ChatBlock>>>,
    list: ListState,
    focus: gpui::FocusHandle,
    find: Option<Entity<ChatFind>>,
}

impl AgentPane {
    fn new(chat: HostItem, call: String, cx: &mut Context<Shell>) -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(800.));
        list.set_follow_mode(gpui::FollowMode::Tail);
        Self {
            chat,
            call,
            task: None,
            files: Subagents::default(),
            fetching: false,
            failed: 0,
            again: None,
            what: None,
            shown: Rc::default(),
            list,
            focus: cx.focus_handle(),
            find: None,
        }
    }

    /// Its transcript as it's been read now: the rows that are as they were kept, from its start.
    fn reshape(&mut self) {
        let now = self.files.blocks();
        let same = self.shown.iter().zip(now).take_while(|(a, b)| a == b).count();
        let old = self.shown.len();
        if same == old && old == now.len() {
            return;
        }
        super::wells::splice_rows(&self.list, old, now.len(), same, 0);
        self.shown = Rc::new(now.to_vec());
    }
}

/// How long till a read that failed is asked for again, failed others having before it.
fn again_in(failed: u32) -> Duration {
    Duration::from_secs(2 << failed.min(4))
}

impl Shell {
    fn agent_listing(&self, chat: &HostItem) -> Option<Session> {
        self.network.read(|app| app.session(chat).cloned())
    }

    /// A subagent's pane made, not laid out yet: its id.
    pub(super) fn agent_pane_open(&mut self, chat: HostItem, call: String, cx: &mut Context<Self>) -> Result<PaneId, String> {
        let n = self.next_pane();
        let listing = self.agent_listing(&chat);
        let mut pane = AgentPane::new(chat, call, cx);
        pane.what = listing
            .and_then(|l| l.running_subagents.into_iter().flatten().find(|a| a.id == pane.call))
            .and_then(|a| a.what);
        self.quad.as_mut().ok_or("No panes here")?.agents.insert(n, pane);
        // (asked for once it's laid out: a pane whose layout fails asks for nothing)
        let weak = cx.entity().downgrade();
        cx.defer(move |cx| drop(weak.update(cx, |this, cx| this.agent_panes_read(cx))));
        Ok(PaneId::Subagent(n))
    }

    /// What's new of each subagent in a pane asked of its chat's host (as the window refreshes: its listing says when
    /// there is anything).
    pub(super) fn agent_panes_read(&mut self, cx: &mut Context<Self>) {
        let panes: Vec<(u32, HostItem)> = match &self.quad {
            Some(q) => q.agents.iter().filter(|(_, p)| !p.fetching && p.again.is_none_or(|at| Instant::now() >= at)).map(|(n, p)| (*n, p.chat.clone())).collect(),
            None => return,
        };
        for (n, chat) in panes {
            let (Some(listing), Some(client)) = (self.agent_listing(&chat), self.network.client(&chat.host)) else { continue };
            let Some(pane) = self.quad.as_mut().and_then(|q| q.agents.get_mut(&n)) else { continue };
            let running = listing.running_subagents.iter().flatten().find(|a| a.id == pane.call);
            if let Some(what) = running.and_then(|a| a.what.clone()).filter(|w| !w.is_empty()) {
                pane.what = Some(what);
            }
            if let Some(task) = running.and_then(|a| a.task.clone()) {
                pane.task = Some(task);
            }
            pane.files.show(Some((&pane.call, pane.task.as_deref())));
            let stamp = listing.subagents.as_ref().map(ToString::to_string);
            let Some(ask) = pane.files.ask(stamp.as_deref()) else { continue };
            pane.fetching = true;
            let task = self.runtime.spawn(async move { work::fetch_subagents(&client, &chat.id, ask).await });
            cx.spawn(async move |weak, cx| {
                let got = task.await;
                let _ = weak.update(cx, |this, cx| {
                    let Some(pane) = this.quad.as_mut().and_then(|q| q.agents.get_mut(&n)) else { return };
                    pane.fetching = false;
                    (pane.again, pane.failed) = match &got {
                        Ok(Ok(_)) => (None, 0),
                        _ => (Some(Instant::now() + again_in(pane.failed)), pane.failed + 1),
                    };
                    match got {
                        Ok(Ok(got)) => {
                            pane.files.take(got);
                            pane.reshape();
                            this.agent_panes_read(cx);
                        }
                        // (it won't: asked again only once there's more)
                        Ok(Err(client_core::connection::Error::Refused { .. })) => pane.again = None,
                        // (its host lost on the way: asked again in a while)
                        _ => {
                            pane.files.unasked();
                            let wait = again_in(pane.failed - 1);
                            cx.spawn(async move |weak, cx| {
                                cx.background_executor().timer(wait).await;
                                let _ = weak.update(cx, |this, cx| this.agent_panes_read(cx));
                            })
                            .detach();
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Whether a subagent's running, done, stopped short or failed: as its chat's listing has it, else as the chat's own
    /// transcript told the side panel, else as its file says.
    fn agent_mark(&self, pane: &AgentPane) -> Option<Mark> {
        let listing = self.agent_listing(&pane.chat);
        if listing.as_ref()?.running_subagents.iter().flatten().any(|a| a.id == pane.call) {
            return Some(Mark::Running);
        }
        let work = self.side.lists.chats.get(&pane.chat).map(|c| &c.work);
        if let Some((work, task)) = work.and_then(|w| Some((w, w.agent(&pane.call)?))) {
            return Some(Mark::of(work.status(task, listing.as_ref())));
        }
        // (a host too old to list them: said only once it's over)
        match pane.files.told(&pane.call)?.finished {
            true => Some(Mark::Done),
            false => listing.as_ref()?.running_subagents.is_some().then_some(Mark::Interrupted),
        }
    }

    /// A subagent's pane as its bar says it: how it's going, what it was started for, and the chat it's in.
    pub(super) fn agent_pane_said(&self, n: u32) -> Option<(Option<Mark>, String, String)> {
        let pane = self.quad.as_ref()?.agents.get(&n)?;
        let title = pane.what.clone().or_else(|| pane.files.told(&pane.call)?.description);
        let chat = self.agent_listing(&pane.chat).map(|c| chat_title(&c)).filter(|t| !t.is_empty());
        Some((
            self.agent_mark(pane),
            title.filter(|t| !t.is_empty()).unwrap_or_else(|| say("side_panel.subagent", &[])),
            chat.unwrap_or_else(|| say("common.untitled", &[])),
        ))
    }

    /// The subagent page's button: the subagent in a pane, beside the chat (the next one under the last), or the pane it's
    /// in already given the keys.
    pub(super) fn agent_to_pane(&mut self, chat: HostItem, call: String, task: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let there = self.quad.as_ref().and_then(|q| q.agents.iter().find(|(_, p)| p.chat == chat && p.call == call)).map(|(n, _)| *n);
        if let Some(n) = there {
            self.pane_active(PaneId::Subagent(n), cx);
            return self.agent_pane_focus(n, window, cx);
        }
        let last = self.quad.as_ref().and_then(|q| q.agents.keys().next_back().copied());
        let (beside, side) = match last {
            Some(n) => (PaneId::Subagent(n), client_core::panes::Side::Below),
            None => (PaneId::Chat(self.active_well()), client_core::panes::Side::Right),
        };
        match self.agent_beside(chat, call, beside, side, cx) {
            Ok(PaneId::Subagent(n)) => {
                if let Some(pane) = self.quad.as_mut().and_then(|q| q.agents.get_mut(&n)) {
                    pane.task = task;
                }
                self.agent_pane_focus(n, window, cx);
            }
            Ok(_) => {}
            Err(why) => self.toast(why, cx),
        }
    }

    /// The keys given to a subagent's pane.
    pub(super) fn agent_pane_focus(&self, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.quad.as_ref().and_then(|q| q.agents.get(&n)) {
            pane.focus.focus(window, cx);
        }
    }

    /// ⌘F in a subagent's pane: its find bar opened. false: none has the keys.
    pub(super) fn agent_pane_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((n, pane)) = self.quad.as_ref().and_then(|q| q.agents.iter().find(|(_, p)| p.focus.contains_focused(window, cx))) else { return false };
        let selected = gpui_kit::text::selected_text_view(window.window_handle().window_id(), cx).map(|(_, text)| text);
        let (n, open, scroller) = (*n, pane.find.clone(), Scroller::List(pane.list.clone()));
        let find = ChatFind::open(open.as_ref(), scroller, selected, window, cx, |shell: &mut Shell, gone| {
            for pane in shell.quad.iter_mut().flat_map(|q| q.agents.values_mut()) {
                pane.find.take_if(|f| f == gone);
            }
        });
        if let Some(pane) = self.quad.as_mut().and_then(|q| q.agents.get_mut(&n)) {
            pane.find = Some(find);
        }
        true
    }

    /// Esc in a subagent's pane: its find bar closed. false: none has the keys, or it has no find open.
    pub(super) fn agent_pane_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let find = self.quad.as_ref().and_then(|q| q.agents.values().find(|p| p.focus.contains_focused(window, cx))?.find.clone());
        let Some(find) = find else { return false };
        find.update(cx, |find, cx| find.close(window, cx));
        true
    }

    /// A subagent's pane drawn, width wide: its transcript as the chat's is, its find bar over it.
    pub(super) fn agent_pane_body(&mut self, n: u32, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(pane) = self.quad.as_ref().and_then(|q| q.agents.get(&n)) else { return column().into_any_element() };
        let (shown, rows, focus, find, chat) = (Rc::clone(&pane.shown), pane.list.clone(), pane.focus.clone(), pane.find.clone(), pane.chat.clone());
        let folder = self.agent_listing(&chat).and_then(|c| c.cwd.flatten());
        let base = self.link_base_of(&chat, folder.clone().map(Into::into));
        let place = folder.map(|f| (chat.host.clone(), f));
        let mut metrics = Metrics::of(&self.package).with_text_scale(&self.area.settings);
        metrics.chat_max = clamp_width(width, metrics.chat_max, metrics.chat_tighten);
        let zoom = {
            use client_core::prefs::GeneralSettings;
            self.scene_zoom.unwrap_or_else(|| self.area.settings.zoom()) as f32
        };
        let metrics = metrics.zoomed(zoom);
        if let Some(find) = &find {
            let said = shown.iter().map(|block| super::find::said(block, &self.disclosed));
            find.update(cx, |find, cx| find.read(Scroller::List(rows.clone()), said, false, window, cx));
        }
        let (skin, disclosed, entity) = (Rc::clone(&self.skin), self.disclosed.clone(), cx.entity().downgrade());
        let (dark, marks, asks) = (gpui_kit::ActiveTheme::theme(&**cx).mode.is_dark(), find.clone(), super::tool_cards::Asks::default());
        let keys = KEYS + n as usize * KEYS_EACH;
        let transcript = list(rows, move |index, window, cx| {
            md_links::set_base(base.clone());
            frontend_gpui::link_pills::set_place(place.clone());
            let Some(block) = shown.get(index) else { return column().into_any_element() };
            let item = transcript_item(&skin, block, keys + index, keys + index, &disclosed, &asks, &entity, metrics, dark, window, cx);
            match &marks {
                Some(find) => find.read(cx).mark(index, item, cx),
                None => item,
            }
        });
        column()
            .size_full()
            .track_focus(&focus)
            .children(find)
            .child(transcript.flex_1().min_h_0().w_full().py(px(8.)))
            .into_any_element()
    }
}
