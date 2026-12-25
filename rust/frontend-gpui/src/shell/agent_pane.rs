//! A subagent's transcript in a pane of its own (client_core::panes: PaneId::Subagent), whichever chat it's in, open or
//! not: read and drawn as the side panel's Subagents page does one's (agent_talk). A subagent that's ended stays till its pane's closed.

use client_core::{
    copy::say,
    desktop::chat_title,
    panes::PaneId,
    side_panel::{rows::Mark, work::AgentPage},
    state::HostItem,
    wire::types::Session,
};
use frontend_gpui::chat_find::{ChatFind, Scroller};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, Styled, Window, px,
};

use super::{
    Shell,
    agent_talk::{AgentTalk, Place},
    view::{Metrics, clamp_width, column},
};

/// Its blocks' keys (agent_talk_list's salt) start here, a pane's this many past the last one's: none the
/// chats' or the side panel's.
const KEYS: usize = 100_000_000;
const KEYS_EACH: usize = 1_000_000;

pub(super) struct AgentPane {
    pub chat: HostItem,
    /// Its Agent call's id.
    pub call: String,
    /// Its task's, once that's known (kept as it ends): its transcript's file is named by it.
    task: Option<String>,
    pub(super) talk: AgentTalk,
    /// What it was started for, as last listed.
    what: Option<String>,
    focus: gpui::FocusHandle,
    find: Option<Entity<ChatFind>>,
}

impl AgentPane {
    fn new(chat: HostItem, call: String, cx: &mut Context<Shell>) -> Self {
        Self {
            chat,
            call,
            task: None,
            talk: AgentTalk::default(),
            what: None,
            focus: cx.focus_handle(),
            find: None,
        }
    }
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
            Some(q) => q.agents.iter().map(|(n, p)| (*n, p.chat.clone())).collect(),
            None => return,
        };
        let network = self.network.clone();
        for (n, chat) in panes {
            let Some(listing) = self.agent_listing(&chat) else { continue };
            let Some(pane) = self.quad.as_mut().and_then(|q| q.agents.get_mut(&n)) else { continue };
            let running = listing.running_subagents.iter().flatten().find(|a| a.id == pane.call);
            if let Some(what) = running.and_then(|a| a.what.clone()).filter(|w| !w.is_empty()) {
                pane.what = Some(what);
            }
            if let Some(task) = running.and_then(|a| a.task.clone()) {
                pane.task = Some(task);
            }
            // (what it's done isn't said here)
            pane.talk.show(Some(AgentPage { call: &pane.call, task: pane.task.as_deref(), counted: false }), &network);
            self.agent_talk_read(Place::Pane(n), &chat, listing.subagents.as_ref().map(ToString::to_string), cx);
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
        match pane.talk.files.told(&pane.call)?.finished {
            true => Some(Mark::Done),
            false => listing.as_ref()?.running_subagents.is_some().then_some(Mark::Interrupted),
        }
    }

    /// A subagent's pane as its bar says it: how it's going, what it was started for, and the chat it's in.
    pub(super) fn agent_pane_said(&self, n: u32) -> Option<(Option<Mark>, String, String)> {
        let pane = self.quad.as_ref()?.agents.get(&n)?;
        let title = pane.what.clone().or_else(|| pane.talk.files.told(&pane.call)?.description);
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
        let (n, open, scroller) = (*n, pane.find.clone(), Scroller::List(pane.talk.list.clone()));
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
        let (focus, find, chat) = (pane.focus.clone(), pane.find.clone(), pane.chat.clone());
        let mut metrics = Metrics::of(&self.package).with_text_scale(&self.area.settings);
        metrics.chat_max = clamp_width(width, metrics.chat_max, metrics.chat_tighten);
        let zoom = {
            use client_core::prefs::GeneralSettings;
            self.scene_zoom.unwrap_or_else(|| self.area.settings.zoom()) as f32
        };
        let transcript = self.agent_talk_list(&Place::Pane(n), &chat, find.clone(), KEYS + n as usize * KEYS_EACH, metrics.zoomed(zoom), window, cx);
        column()
            .size_full()
            .track_focus(&focus)
            .children(find)
            .child(transcript.py(px(8.)))
            .into_any_element()
    }
}
